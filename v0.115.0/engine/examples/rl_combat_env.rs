//! High-throughput Rust RL trajectory collector and fast 0-search evaluator
//! for hidden-information STS2 combat policies (#4540, Track 1).
//!
//! Standalone example binary — does not touch `ismcts.rs` or `engine/`.
//!
//! Subcommands:
//! - `rollout`: Plays real A10/A10D fights across all 6 characters + Dread under
//!   strict hidden-information observations (randomized draw/RNG worlds) and
//!   emits compact `RL01` binary trajectory shards with `(obs_features,
//!   legal_action_features, chosen_action, old_log_prob, rl_utility,
//!   ismcts_reward, won, final_hp_frac, search_q, optional
//!   privileged_critic_features)`.
//!   Supports actors: `rollout-head`, `neural`, `mcts-lw1`, `mcts-hybrid`, `heuristic`.
//! - `eval-fast`: Fast 0-search evaluator for `rollout-head` and `neural` policies
//!   reporting overall, non-Dread, Dread, per-character, and `human_0pot` metrics.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Deserialize;
use serde_json::json;
use sts_sim::boundary::HotBoundary;
use sts_sim::canonical::CanonicalStateV2;
use sts_sim::catalog::Catalog;
use sts_sim::engine::{self, Action, BattlewornObjective, Event, LegalActionBuffer};
use sts_sim::hidden::{self, DrawKnowledge, PolicyRng};
use sts_sim::hot::{HotState, PileId};
use sts_sim::ids::RelicId;
use sts_sim::ismcts::{
    self, Information, IsmctsParams, PotionHoldback, RootSearchMode, SearchBudget,
};
use sts_sim::ismcts_policy::{
    ACTION_DENSE_DIM, CatalogSummary, EncodedAction, EncodedState, HeuristicConfig,
    HeuristicPolicy, NeuralConfig, NeuralPolicy, NeuralRolloutKind, NeuralWeights, ROLLOUT_CTX_DIM,
    RolloutHead, encode_observation_v7_with_holdback,
};

const RL_MAGIC: u32 = 0x524C_3031; // "RL01" LE
const PRIV_DENSE_DIM: usize = 32;
const MAX_ACTIONS: usize = 64;

const FLAG_DREAD: u8 = 1 << 0;
const FLAG_PRIVILEGED: u8 = 1 << 1;
const FLAG_MCTS_POLICY: u8 = 1 << 2;
const FLAG_EPISODE_DONE: u8 = 1 << 3;

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
struct FightSpec {
    id: String,
    root: String,
    #[serde(default)]
    node_type: Option<String>,
    #[serde(default)]
    encounter: Option<String>,
    #[serde(default)]
    character: Option<String>,
    #[serde(default)]
    dread: Option<bool>,
    #[serde(default)]
    source_tag: Option<String>,
    #[serde(default)]
    human_won: Option<bool>,
    #[serde(default)]
    human_hp: Option<i32>,
    #[serde(default)]
    human_potions_used: Option<u32>,
}

struct LoadedFight {
    doc: CanonicalStateV2,
    root: HotState,
    catalog: Catalog,
    dread: bool,
    room_tier: u8, // 0=hallway, 1=elite, 2=boss
}

fn room_tier_of(node_type: Option<&str>) -> u8 {
    match node_type.unwrap_or("monster").to_ascii_lowercase().as_str() {
        "boss" => 2,
        "elite" => 1,
        _ => 0,
    }
}

fn migrate_v113_to_v114(doc: &mut CanonicalStateV2) {
    if doc.game_build.as_deref() == Some("v0.113.1") {
        doc.game_build = Some("v0.114.0".to_string());
        for pile in doc.piles.values_mut() {
            for card in pile.iter_mut() {
                if card.id == "RAPID_SHOT" {
                    card.id = "TWIN_SHOT".to_string();
                }
            }
        }
    }
}

fn load_fight(spec: &FightSpec) -> Result<LoadedFight, String> {
    let bytes = fs::read(&spec.root).map_err(|e| format!("{}: {e}", spec.root))?;
    let mut doc: CanonicalStateV2 =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: parse: {e}", spec.root))?;
    migrate_v113_to_v114(&mut doc);
    let exact_catalog = HotBoundary::catalog_from_canonical(&doc)
        .map_err(|e| format!("{}: catalog: {e:?}", spec.id))?;
    let exact_root = HotBoundary::from_canonical(&doc, &exact_catalog)
        .map_err(|e| format!("{}: root: {e:?}", spec.id))?;
    engine::admit(&doc, &exact_root, &exact_catalog)
        .map_err(|e| format!("{}: admit: {e:?}", spec.id))?;
    let (catalog, root) = if exact_catalog.has_seeded_generation_preview() {
        let wide_catalog = HotBoundary::catalog_from_canonical_for_hidden(&doc)
            .map_err(|e| format!("{}: hidden catalog: {e:?}", spec.id))?;
        let wide_root = HotBoundary::from_canonical(&doc, &wide_catalog)
            .map_err(|e| format!("{}: hidden root: {e:?}", spec.id))?;
        (wide_catalog, wide_root)
    } else {
        (exact_catalog, exact_root)
    };
    let dread = catalog.dread_run() || spec.dread.unwrap_or(false);
    let room_tier = room_tier_of(spec.node_type.as_deref());
    Ok(LoadedFight {
        doc,
        root,
        catalog,
        dread,
        room_tier,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActorKind {
    RolloutHead = 0,
    Neural = 1,
    MctsLw1 = 2,
    MctsHybrid = 3,
    Heuristic = 4,
}

struct CliArgs {
    subcmd: String,
    manifest: String,
    out: Option<String>,
    weights: Option<String>,
    actor: String,
    sample_roots: Option<usize>,
    episodes_per_root: usize,
    group_size: usize,
    worlds: u64,
    workers: usize,
    seed: u64,
    temp: f64,
    eps_floor: f64,
    holdback: String,
    augment_roots: bool,
    privileged: bool,
    hp_w_hallway: f64,
    hp_w_elite: f64,
    hp_w_boss: f64,
    potion_hp_cost: f64,
    iters: u64,
    leaf_weight: f64,
    puct_c: f64,
    fpu: f64,
    rollout_temp: f64,
    target_q_beta: f64,
    explore_temp: f64,
    v114_weight: f64,
    dread_weight: f64,
    boss_weight: f64,
    elite_weight: f64,
    hallway_weight: f64,
}

fn parse_args() -> CliArgs {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: rl_combat_env <rollout|eval-fast> --manifest M.json ...");
        std::process::exit(2);
    }
    let mut out = CliArgs {
        subcmd: args[0].clone(),
        manifest: String::new(),
        out: None,
        weights: None,
        actor: "rollout-head".to_string(),
        sample_roots: None,
        episodes_per_root: 1,
        group_size: 1,
        worlds: 8,
        workers: 4,
        seed: 4540,
        temp: 1.0,
        eps_floor: 0.02,
        holdback: "site-mix".to_string(),
        augment_roots: false,
        privileged: true,
        hp_w_hallway: 0.65,
        hp_w_elite: 0.50,
        hp_w_boss: 0.40,
        potion_hp_cost: 4.0,
        iters: 200,
        leaf_weight: 0.50,
        puct_c: 1.5,
        fpu: 0.25,
        rollout_temp: 0.50,
        target_q_beta: 4.0,
        explore_temp: 0.35,
        v114_weight: 3.0,
        dread_weight: 2.0,
        boss_weight: 2.0,
        elite_weight: 1.4,
        hallway_weight: 1.0,
    };
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--manifest" => {
                i += 1;
                out.manifest = args[i].clone();
            }
            "--out" => {
                i += 1;
                out.out = Some(args[i].clone());
            }
            "--weights" => {
                i += 1;
                out.weights = Some(args[i].clone());
            }
            "--actor" => {
                i += 1;
                out.actor = args[i].clone();
            }
            "--sample-roots" => {
                i += 1;
                out.sample_roots = Some(args[i].parse().expect("sample-roots"));
            }
            "--episodes-per-root" => {
                i += 1;
                out.episodes_per_root = args[i].parse().expect("episodes-per-root");
            }
            "--group-size" => {
                i += 1;
                out.group_size = args[i].parse().expect("group-size");
            }
            "--worlds" => {
                i += 1;
                out.worlds = args[i].parse().expect("worlds");
            }
            "--workers" => {
                i += 1;
                out.workers = args[i].parse().expect("workers");
            }
            "--seed" => {
                i += 1;
                out.seed = args[i].parse().expect("seed");
            }
            "--temp" => {
                i += 1;
                out.temp = args[i].parse().expect("temp");
            }
            "--eps-floor" => {
                i += 1;
                out.eps_floor = args[i].parse().expect("eps-floor");
            }
            "--holdback" => {
                i += 1;
                out.holdback = args[i].clone();
            }
            "--augment-roots" => {
                out.augment_roots = true;
            }
            "--no-privileged" => {
                out.privileged = false;
            }
            "--hp-w-hallway" => {
                i += 1;
                out.hp_w_hallway = args[i].parse().expect("hp-w-hallway");
            }
            "--hp-w-elite" => {
                i += 1;
                out.hp_w_elite = args[i].parse().expect("hp-w-elite");
            }
            "--hp-w-boss" => {
                i += 1;
                out.hp_w_boss = args[i].parse().expect("hp-w-boss");
            }
            "--potion-hp-cost" => {
                i += 1;
                out.potion_hp_cost = args[i].parse().expect("potion-hp-cost");
            }
            "--iters" => {
                i += 1;
                out.iters = args[i].parse().expect("iters");
            }
            "--leaf-weight" => {
                i += 1;
                out.leaf_weight = args[i].parse().expect("leaf-weight");
            }
            "--puct-c" => {
                i += 1;
                out.puct_c = args[i].parse().expect("puct-c");
            }
            "--fpu" => {
                i += 1;
                out.fpu = args[i].parse().expect("fpu");
            }
            "--rollout-temp" => {
                i += 1;
                out.rollout_temp = args[i].parse().expect("rollout-temp");
            }
            "--target-q-beta" => {
                i += 1;
                out.target_q_beta = args[i].parse().expect("target-q-beta");
            }
            "--explore-temp" => {
                i += 1;
                out.explore_temp = args[i].parse().expect("explore-temp");
            }
            "--v114-weight" => {
                i += 1;
                out.v114_weight = args[i].parse().expect("v114-weight");
            }
            "--dread-weight" => {
                i += 1;
                out.dread_weight = args[i].parse().expect("dread-weight");
            }
            "--boss-weight" => {
                i += 1;
                out.boss_weight = args[i].parse().expect("boss-weight");
            }
            "--elite-weight" => {
                i += 1;
                out.elite_weight = args[i].parse().expect("elite-weight");
            }
            "--hallway-weight" => {
                i += 1;
                out.hallway_weight = args[i].parse().expect("hallway-weight");
            }
            other => {
                eprintln!("unknown arg: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    out
}

fn parse_actor_kind(s: &str) -> ActorKind {
    match s {
        "rollout-head" | "fast-learned" => ActorKind::RolloutHead,
        "neural" => ActorKind::Neural,
        "mcts-lw1" => ActorKind::MctsLw1,
        "mcts-hybrid" => ActorKind::MctsHybrid,
        "heuristic" => ActorKind::Heuristic,
        other => panic!("unknown --actor: {other}"),
    }
}

fn episode_max_drinks(mode: &str, episode_key: u64) -> Option<u32> {
    match mode {
        "none" | "unlimited" => None,
        "no-potions" | "zero" => Some(0),
        "max-1" => Some(1),
        "mix" => match episode_key % 10 {
            0 | 1 => Some(0),
            2 => Some(1),
            _ => None,
        },
        "site-mix" => match episode_key % 10 {
            0..=4 => Some(0),
            5 | 6 => Some(1),
            _ => None,
        },
        other => {
            eprintln!("unknown --holdback mode: {other}");
            std::process::exit(2);
        }
    }
}

fn remaining_holdback(max_drinks: Option<u32>, drinks_used: u32) -> PotionHoldback {
    match max_drinks {
        None => PotionHoldback::unlimited(),
        Some(cap) => PotionHoldback {
            max_drinks: Some(cap.saturating_sub(drinks_used)),
            held_slots: 0,
        },
    }
}

fn doc_fairy_count(doc: &CanonicalStateV2) -> u32 {
    let Some(serde_json::Value::Array(slots)) = doc.player.get("potion_slots") else {
        return 0;
    };
    slots
        .iter()
        .filter(|v| {
            v.as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("FAIRY_IN_A_BOTTLE"))
        })
        .count() as u32
}

fn doc_occupied_potion_mask(doc: &CanonicalStateV2) -> u64 {
    let Some(serde_json::Value::Array(slots)) = doc.player.get("potion_slots") else {
        return 0;
    };
    let mut mask = 0u64;
    for (i, slot) in slots.iter().enumerate().take(64) {
        if !slot.is_null() {
            mask |= 1u64 << i;
        }
    }
    mask
}

fn doc_lizard_tail_used(doc: &CanonicalStateV2) -> bool {
    doc.player
        .get("lizard_tail_used")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn count_revives_in_step(events: &[Event], next: &HotState, max_possible: u32) -> u32 {
    if max_possible == 0 || next.hp <= 0 {
        return 0;
    }
    let fatal_hits = events
        .iter()
        .filter(|e| matches!(e, Event::PlayerDamaged { hp, .. } if *hp <= 0))
        .count() as u32;
    fatal_hits.min(max_possible)
}

/// Exact `ismcts.rs` `win_reward_from_hp` formula for calibrated value-head targets.
fn ismcts_win_reward(effective_hp: f64, max_hp: i32, revives: u32) -> f64 {
    let denom = f64::from(max_hp.max(1));
    let frac = effective_hp / denom;
    if revives == 0 {
        let linear = 0.5 + 0.5 * frac;
        if linear >= 0.05 {
            linear.min(1.0)
        } else {
            let excess = 0.05 - linear;
            0.05 / (1.0 + excess * 2.0)
        }
    } else {
        let shift = revives.min(20);
        let width = 0.40 / f64::from(1u32 << shift);
        let bottom = -0.45 + width;
        let sub = if frac >= 0.0 {
            0.1 + 0.9 * frac.min(1.0)
        } else {
            0.1 / (1.0 - frac)
        };
        bottom + width * sub
    }
}

/// Compute `(rl_utility, ismcts_reward, won_f, hp_frac)` for an ended episode.
#[allow(clippy::too_many_arguments)]
fn compute_rewards(
    state: &HotState,
    init_enemy_hp: i32,
    bw: BattlewornObjective,
    revives: u32,
    root_potions_drunk: u32,
    room_tier: u8,
    cli: &CliArgs,
) -> (f32, f32, f32, f32) {
    let won = state.history.over && state.hp > 0 && state.monsters.iter().all(|m| m.hp <= 0);
    let hp_frac = if won {
        (f64::from(state.hp) / f64::from(state.max_hp.max(1))).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rem_enemy_frac = (f64::from(state.monsters.iter().map(|m| m.hp.max(0)).sum::<i32>())
        / f64::from(init_enemy_hp.max(1)))
    .clamp(0.0, 1.0);

    // 1. Exact ismcts.rs calibrated reward in [-1, 1] (for value head)
    let ismcts_r = if bw.timed_out(state) {
        if revives == 0 {
            0.25 * hp_frac
        } else {
            -0.475 + 0.025 * hp_frac
        }
    } else if won {
        ismcts_win_reward(f64::from(state.hp), state.max_hp, revives)
    } else {
        -0.5 - 0.5 * rem_enemy_frac
    };

    // 2. Room-tier HP + potion + revive combat utility (for policy gradient)
    let hp_w = match room_tier {
        0 => cli.hp_w_hallway,
        1 => cli.hp_w_elite,
        _ => cli.hp_w_boss,
    }
    .clamp(0.1, 0.85);
    let pot_cost = f64::from(root_potions_drunk) * cli.potion_hp_cost;
    let rl_u = if bw.timed_out(state) {
        if revives == 0 {
            0.25 * ((f64::from(state.hp) - pot_cost) / f64::from(state.max_hp.max(1)))
                .clamp(0.0, 1.0)
        } else {
            -0.475
        }
    } else if won {
        if revives == 0 {
            let eff_frac = (f64::from(state.hp) - pot_cost) / f64::from(state.max_hp.max(1));
            let lin = (1.0 - hp_w) + hp_w * eff_frac;
            if lin >= 0.05 {
                lin.min(1.0)
            } else {
                0.05 / (1.0 + (0.05 - lin) * 2.0)
            }
        } else {
            ismcts_win_reward(f64::from(state.hp) - pot_cost, state.max_hp, revives)
        }
    } else {
        -(1.0 - hp_w) - hp_w * rem_enemy_frac
    };

    (
        rl_u as f32,
        ismcts_r as f32,
        if won { 1.0 } else { 0.0 },
        hp_frac as f32,
    )
}

/// Extract exact 18-dim `RolloutHead` context from `EncodedState::dense`
/// (bit-identical to `ismcts_policy.rs::fast_learned_rollout_action` and `train_combat_policy.py`).
fn rollout_ctx_from_dense(d: &[f32]) -> [f32; ROLLOUT_CTX_DIM] {
    let mut ctx = [0.0f32; ROLLOUT_CTX_DIM];
    ctx[0] = d[9]; // unblocked_dmg / 40
    ctx[1] = d[10]; // lethal_incoming
    ctx[2] = d[6]; // turn / 15
    ctx[3] = d[53]; // total_enemy_hp / 300
    ctx[4] = d[4]; // energy / 6
    ctx[5] = d[0]; // hp_frac
    ctx[6] = d[15]; // incoming_dmg == 0
    ctx[7] = if d[4] <= 0.0 { 1.0 } else { 0.0 }; // zero_energy
    ctx[8] = if d[6] <= (3.0 / 15.0 + 1e-4) {
        1.0
    } else {
        0.0
    }; // early_turn
    ctx[9] = d[52]; // alive_monsters / 5
    ctx[10] = d[16]; // hand_len / 10
    ctx[11] = d[66]; // player_str
    ctx[12..18].copy_from_slice(&d[82..88]); // character one-hot
    ctx
}

/// Score all encoded actions with `RolloutHead`, exact parity with `ismcts_policy.rs`.
fn score_rollout_head(
    rh: &RolloutHead,
    w: &NeuralWeights,
    enc_state: &EncodedState,
    enc_actions: &[EncodedAction],
) -> Vec<f64> {
    let ctx = rollout_ctx_from_dense(&enc_state.dense);
    let act_d = w.action_dense_dim;
    let mut w_eff = [0.0f32; ACTION_DENSE_DIM];
    w_eff[..act_d].copy_from_slice(&rh.w_base[..act_d]);
    for (k, &ck) in ctx.iter().enumerate() {
        if ck != 0.0 {
            let row = &rh.w_ctx[k * act_d..(k + 1) * act_d];
            for (dst, &val) in w_eff[..act_d].iter_mut().zip(row.iter()) {
                *dst += ck * val;
            }
        }
    }
    let urgent = ctx[0];
    let lethal = ctx[1];
    let early = ctx[8];
    let mut out = Vec::with_capacity(enc_actions.len());
    for ea in enc_actions {
        let mut s = 0.0f32;
        for (&w_j, &x_j) in w_eff[..act_d].iter().zip(ea.dense[..act_d].iter()) {
            s += w_j * x_j;
        }
        if ea.card_id >= 0 && (ea.card_id as usize) < w.card_vocab {
            let base = (ea.card_id as usize) * 3;
            s += rh.card_b[base] + rh.card_b[base + 1] * urgent + rh.card_b[base + 2] * early;
        }
        if ea.select_card_id >= 0 && (ea.select_card_id as usize) < w.card_vocab {
            s += rh.sel_b[ea.select_card_id as usize];
        }
        if ea.potion_id >= 0 && (ea.potion_id as usize) < w.potion_vocab {
            let base = (ea.potion_id as usize) * 3;
            s += rh.pot_b[base] + rh.pot_b[base + 1] * urgent + rh.pot_b[base + 2] * lethal;
        }
        if ea.target_monster_kind >= 0 && (ea.target_monster_kind as usize) < w.monster_vocab {
            s += rh.tgt_b[ea.target_monster_kind as usize];
        }
        out.push(f64::from(s));
    }
    out
}

fn softmax_with_floor(logits: &[f64], temp: f64, eps_floor: f64) -> Vec<f64> {
    let n = logits.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![1.0];
    }
    if temp <= 1e-4 {
        let mut best_i = 0;
        let mut best_v = logits[0];
        for (i, &v) in logits.iter().enumerate().skip(1) {
            if v > best_v {
                best_v = v;
                best_i = i;
            }
        }
        let mut p = vec![eps_floor / (n as f64); n];
        p[best_i] += 1.0 - eps_floor;
        return p;
    }
    let inv_t = 1.0 / temp;
    let max_l = logits.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut probs = Vec::with_capacity(n);
    let mut sum = 0.0f64;
    for &l in logits {
        let e = ((l - max_l) * inv_t).clamp(-40.0, 0.0).exp();
        probs.push(e);
        sum += e;
    }
    if sum <= 0.0 {
        return vec![1.0 / n as f64; n];
    }
    let eps = eps_floor.clamp(0.0, 0.5);
    let u = eps / (n as f64);
    for p in &mut probs {
        *p = (*p / sum) * (1.0 - eps) + u;
    }
    probs
}

fn sample_categorical(probs: &[f64], rng: &mut PolicyRng) -> usize {
    let mut r = rng.unit();
    for (i, &p) in probs.iter().enumerate() {
        r -= p;
        if r < 0.0 {
            return i;
        }
    }
    probs.len().saturating_sub(1)
}

/// Extract privileged hidden-state features for the TRAINING-ONLY asymmetric critic.
/// NEVER fed to the deployed actor or deployed observation-only value network.
#[allow(clippy::too_many_arguments)]
fn extract_privileged_features(
    state: &HotState,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    room_tier: u8,
    dread: bool,
    root_start_hp: i32,
    root_potions: usize,
    root_fairies: u32,
    root_lt_avail: bool,
    init_enemy_hp: i32,
    step_idx: u16,
    potions_used: u32,
    revives_so_far: u32,
) -> ([f32; PRIV_DENSE_DIM], [i32; 5]) {
    let mut p = [0.0f32; PRIV_DENSE_DIM];
    let mut top5 = [-1i32; 5];
    let draw = state.piles.get(PileId::Draw).as_slice();

    // [0..10] Exact top-5 upcoming draw-pile cards (next turn's hand!)
    let mut n1 = 0.0f32;
    let mut atk1 = 0.0f32;
    let mut skl1 = 0.0f32;
    let mut pwr1 = 0.0f32;
    let mut sts1 = 0.0f32;
    let mut cost1 = 0.0f32;
    let mut dmg1 = 0.0f32;
    let mut blk1 = 0.0f32;
    let mut drw1 = 0.0f32;
    let mut eng1 = 0.0f32;
    let mut scl1 = 0.0f32;

    for (k, card) in draw.iter().take(5).enumerate() {
        if let Some(spec) = catalog.spec(card.atom) {
            top5[k] = i32::from(spec.identity.id as u16);
            let sum = summaries.get(card.atom);
            n1 += 1.0;
            if spec.is_attack {
                atk1 += 1.0;
            }
            if spec.is_skill {
                skl1 += 1.0;
            }
            if spec.is_power {
                pwr1 += 1.0;
            }
            if spec.is_status_curse {
                sts1 += 1.0;
            }
            cost1 += spec.cost.clamp(0, 5) as f32;
            dmg1 += (sum.base_damage * sum.hits.max(1)) as f32;
            blk1 += sum.base_block as f32;
            drw1 += sum.draw as f32;
            eng1 += sum.energy as f32;
            if sum.scaling {
                scl1 += 1.0;
            }
        }
    }
    let d1 = n1.max(1.0);
    p[0] = atk1 / d1;
    p[1] = skl1 / d1;
    p[2] = pwr1 / d1;
    p[3] = sts1 / d1;
    p[4] = (cost1 / d1 / 3.0).clamp(0.0, 2.0);
    p[5] = (dmg1 / 40.0).clamp(0.0, 4.0);
    p[6] = (blk1 / 30.0).clamp(0.0, 4.0);
    p[7] = (drw1 / 4.0).clamp(0.0, 3.0);
    p[8] = (eng1 / 3.0).clamp(0.0, 3.0);
    p[9] = (scl1 / 3.0).clamp(0.0, 2.0);

    // [10..15] Cards [5..10] (two turns ahead!)
    let mut n2 = 0.0f32;
    let mut atk2 = 0.0f32;
    let mut blk2 = 0.0f32;
    let mut dmg2 = 0.0f32;
    let mut pwr2 = 0.0f32;
    let mut sts2 = 0.0f32;
    for card in draw.iter().skip(5).take(5) {
        if let Some(spec) = catalog.spec(card.atom) {
            let sum = summaries.get(card.atom);
            n2 += 1.0;
            if spec.is_attack {
                atk2 += 1.0;
            }
            if spec.is_power {
                pwr2 += 1.0;
            }
            if spec.is_status_curse {
                sts2 += 1.0;
            }
            blk2 += sum.base_block as f32;
            dmg2 += (sum.base_damage * sum.hits.max(1)) as f32;
        }
    }
    let d2 = n2.max(1.0);
    p[10] = atk2 / d2;
    p[11] = (blk2 / 30.0).clamp(0.0, 4.0);
    p[12] = (dmg2 / 40.0).clamp(0.0, 4.0);
    p[13] = (pwr2 / 3.0).clamp(0.0, 2.0);
    p[14] = (sts2 / 3.0).clamp(0.0, 2.0);

    // [15..18] Draw-pile positions of next Power, best Block, best Attack
    let mut next_pwr_pos: Option<usize> = None;
    let mut best_blk = 0i32;
    let mut best_blk_pos: Option<usize> = None;
    let mut best_dmg = 0i32;
    let mut best_dmg_pos: Option<usize> = None;
    for (idx, card) in draw.iter().enumerate() {
        if let Some(spec) = catalog.spec(card.atom) {
            let sum = summaries.get(card.atom);
            if next_pwr_pos.is_none() && (spec.is_power || sum.scaling) {
                next_pwr_pos = Some(idx);
            }
            if sum.base_block > best_blk {
                best_blk = sum.base_block;
                best_blk_pos = Some(idx);
            }
            let d = sum.base_damage * sum.hits.max(1);
            if d > best_dmg {
                best_dmg = d;
                best_dmg_pos = Some(idx);
            }
        }
    }
    p[15] = next_pwr_pos.map_or(0.0, |i| 1.0 / (1.0 + i as f32));
    p[16] = best_blk_pos.map_or(0.0, |i| 1.0 / (1.0 + i as f32));
    p[17] = best_dmg_pos.map_or(0.0, |i| 1.0 / (1.0 + i as f32));

    // [18..22] Room tier + Dread
    if room_tier == 0 {
        p[18] = 1.0;
    } else if room_tier == 1 {
        p[19] = 1.0;
    } else {
        p[20] = 1.0;
    }
    p[21] = if dread { 1.0 } else { 0.0 };

    // [22..26] Episode root entry context
    let max_hp = state.max_hp.max(1) as f32;
    p[22] = (root_start_hp as f32 / max_hp).clamp(0.0, 1.5);
    p[23] = (root_potions as f32 / 5.0).clamp(0.0, 2.0);
    p[24] = (root_fairies as f32 / 2.0).clamp(0.0, 2.0);
    p[25] = if root_lt_avail { 1.0 } else { 0.0 };

    // [26..32] Step & trajectory progress
    let cur_enemy_hp: i32 = state.monsters.iter().map(|m| m.hp.max(0)).sum();
    p[26] = (f32::from(step_idx) / 40.0).clamp(0.0, 3.0);
    p[27] = ((state.hp - root_start_hp) as f32 / max_hp).clamp(-1.5, 1.5);
    p[28] = ((init_enemy_hp - cur_enemy_hp) as f32 / init_enemy_hp.max(1) as f32).clamp(-0.5, 1.5);
    p[29] = (potions_used as f32 / 3.0).clamp(0.0, 2.0);
    p[30] = (revives_so_far as f32 / 2.0).clamp(0.0, 2.0);
    p[31] = (draw.len() as f32 / 20.0).clamp(0.0, 3.0);

    (p, top5)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StallVerdict {
    Continue,
    ForceEndTurn,
    AbortLoss,
}

struct StallGuard {
    cur_turn: i16,
    in_turn_counts: HashMap<u64, u8>,
    min_enemy_hp: i32,
    min_alive: usize,
    last_progress_turn: i16,
}

impl StallGuard {
    fn new(root: &HotState) -> Self {
        let e_hp: i32 = root.monsters.iter().map(|m| m.hp.max(0)).sum();
        let alive = root.monsters.iter().filter(|m| m.hp > 0).count();
        Self {
            cur_turn: root.turn,
            in_turn_counts: HashMap::new(),
            min_enemy_hp: e_hp,
            min_alive: alive,
            last_progress_turn: root.turn,
        }
    }

    fn check(&mut self, state: &HotState) -> StallVerdict {
        use std::hash::{Hash, Hasher};
        let e_hp: i32 = state.monsters.iter().map(|m| m.hp.max(0)).sum();
        let e_blk: i32 = state.monsters.iter().map(|m| m.block.max(0)).sum();
        let alive = state.monsters.iter().filter(|m| m.hp > 0).count();
        if e_hp < self.min_enemy_hp || alive < self.min_alive {
            self.min_enemy_hp = e_hp;
            self.min_alive = alive;
            self.last_progress_turn = state.turn;
        } else if state.turn - self.last_progress_turn >= 20 {
            return StallVerdict::AbortLoss;
        }
        if state.turn != self.cur_turn {
            self.cur_turn = state.turn;
            self.in_turn_counts.clear();
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        state.hp.hash(&mut h);
        state.block.hash(&mut h);
        state.energy.hash(&mut h);
        e_hp.hash(&mut h);
        e_blk.hash(&mut h);
        state.piles.get(PileId::Hand).len().hash(&mut h);
        state.piles.get(PileId::Draw).len().hash(&mut h);
        state.piles.get(PileId::Discard).len().hash(&mut h);
        state.pending.is_some().hash(&mut h);
        let fp = h.finish();
        let cnt = self.in_turn_counts.entry(fp).or_insert(0);
        *cnt = cnt.saturating_add(1);
        if *cnt >= 4 {
            StallVerdict::ForceEndTurn
        } else {
            StallVerdict::Continue
        }
    }
}

fn augment_loaded_fight(
    fight: &LoadedFight,
    rng: &mut PolicyRng,
) -> Option<(CanonicalStateV2, HotState, Catalog)> {
    let mut doc = fight.doc.clone();
    let orig_max_hp = doc
        .player
        .get("max_hp")
        .and_then(|v| v.as_i64())
        .unwrap_or(75);
    let delta_max = (rng.below(17) as i64) - 8;
    let new_max_hp = (orig_max_hp + delta_max).max(30);
    let min_hp = ((new_max_hp * 35) / 100).max(14).min(new_max_hp);
    let span = (new_max_hp - min_hp + 1).max(1) as usize;
    let new_hp = min_hp + (rng.below(span) as i64);
    doc.player.insert("max_hp".to_string(), json!(new_max_hp));
    doc.player.insert("hp".to_string(), json!(new_hp));

    if rng.unit() < 0.35
        && let Some(serde_json::Value::Array(slots)) = doc.player.get_mut("potion_slots")
    {
        let filled: Vec<usize> = slots
            .iter()
            .enumerate()
            .filter_map(|(idx, v)| (!v.is_null()).then_some(idx))
            .collect();
        if !filled.is_empty() {
            let drops = (1 + rng.below(2)).min(filled.len());
            for _ in 0..drops {
                let pick = filled[rng.below(filled.len())];
                slots[pick] = serde_json::Value::Null;
            }
        }
    }

    let catalog = HotBoundary::catalog_from_canonical(&doc).ok()?;
    let root = HotBoundary::from_canonical(&doc, &catalog).ok()?;
    engine::admit(&doc, &root, &catalog).ok()?;
    Some((doc, root, catalog))
}

struct PendingStep {
    enc_state: EncodedState,
    enc_actions: Vec<EncodedAction>,
    action_probs: Vec<f32>,
    chosen_idx: u16,
    old_log_prob: f32,
    search_q: f32,
    has_mcts_policy: bool,
    priv_dense: Option<([f32; PRIV_DENSE_DIM], [i32; 5])>,
}

fn write_u16(w: &mut impl Write, v: u16) -> std::io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
fn write_u32(w: &mut impl Write, v: u32) -> std::io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
fn write_i32(w: &mut impl Write, v: i32) -> std::io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
fn write_f32(w: &mut impl Write, v: f32) -> std::io::Result<()> {
    w.write_all(&v.to_le_bytes())
}

#[allow(clippy::too_many_arguments)]
fn write_rl_trajectory(
    w: &mut impl Write,
    actor_kind: ActorKind,
    room_tier: u8,
    dread: bool,
    episode_id: u32,
    group_id: u32,
    rl_utility: f32,
    ismcts_reward: f32,
    outcome_won: f32,
    outcome_hp_frac: f32,
    steps: &[PendingStep],
) -> std::io::Result<u64> {
    let n_steps = steps.len();
    let mut written = 0u64;
    for (si, step) in steps.iter().enumerate() {
        if step.enc_actions.is_empty() || step.enc_actions.len() > MAX_ACTIONS {
            continue;
        }
        let mut flags = 0u8;
        if dread {
            flags |= FLAG_DREAD;
        }
        if step.priv_dense.is_some() {
            flags |= FLAG_PRIVILEGED;
        }
        if step.has_mcts_policy {
            flags |= FLAG_MCTS_POLICY;
        }
        if si + 1 == n_steps {
            flags |= FLAG_EPISODE_DONE;
        }
        write_u32(w, RL_MAGIC)?;
        w.write_all(&[actor_kind as u8, room_tier, flags])?;
        write_u16(w, step.enc_actions.len() as u16)?;
        write_u32(w, episode_id)?;
        write_u32(w, group_id)?;
        write_u16(w, si as u16)?;
        write_u16(w, step.chosen_idx)?;
        write_f32(w, step.old_log_prob)?;
        write_f32(w, rl_utility)?;
        write_f32(w, ismcts_reward)?;
        write_f32(w, outcome_won)?;
        write_f32(w, outcome_hp_frac)?;
        write_f32(w, step.search_q)?;

        for &x in &step.enc_state.dense {
            write_f32(w, x)?;
        }
        for list in [
            &step.enc_state.hand_cards,
            &step.enc_state.draw_cards,
            &step.enc_state.discard_cards,
        ] {
            write_u16(w, list.len() as u16)?;
            for &id in list {
                write_u16(w, id)?;
            }
        }
        write_u16(w, step.enc_state.player_powers.len() as u16)?;
        for &(id, amt) in &step.enc_state.player_powers {
            write_u16(w, id)?;
            write_f32(w, amt)?;
        }
        write_u16(w, step.enc_state.monster_kinds.len() as u16)?;
        for &id in &step.enc_state.monster_kinds {
            write_u16(w, id)?;
        }
        write_u16(w, step.enc_state.monster_powers.len() as u16)?;
        for &(id, amt) in &step.enc_state.monster_powers {
            write_u16(w, id)?;
            write_f32(w, amt)?;
        }
        write_u16(w, step.enc_state.relics.len() as u16)?;
        for &id in &step.enc_state.relics {
            write_u16(w, id)?;
        }
        if let Some((ref pd, ref top5)) = step.priv_dense {
            for &x in pd {
                write_f32(w, x)?;
            }
            for &cid in top5 {
                write_i32(w, cid)?;
            }
        }
        for (ea, &p) in step.enc_actions.iter().zip(step.action_probs.iter()) {
            write_f32(w, p)?;
            write_i32(w, ea.card_id)?;
            write_i32(w, ea.select_card_id)?;
            write_i32(w, ea.potion_id)?;
            write_i32(w, ea.target_monster_kind)?;
            for &x in &ea.dense {
                write_f32(w, x)?;
            }
        }
        written += 1;
    }
    Ok(written)
}

fn select_weighted_roots(specs: &[FightSpec], cli: &CliArgs) -> Vec<FightSpec> {
    let Some(n_sample) = cli.sample_roots else {
        return specs.to_vec();
    };
    if n_sample >= specs.len() {
        return specs.to_vec();
    }
    // Weighted sampling without replacement (Efraimidis-Spirakis key = u^(1/w))
    // balancing characters, Dread Mode, v0.114.0 native, and room tiers!
    let mut char_counts: HashMap<String, usize> = HashMap::new();
    for s in specs {
        let ch = s
            .character
            .as_deref()
            .unwrap_or("UNKNOWN")
            .to_ascii_uppercase();
        *char_counts.entry(ch).or_insert(0) += 1;
    }
    let avg_char = (specs.len() as f64) / (char_counts.len().max(1) as f64);
    let mut rng = PolicyRng(cli.seed ^ 0x517c_c1b7_2722_0a95);
    let mut keyed: Vec<(f64, usize)> = Vec::with_capacity(specs.len());
    for (idx, s) in specs.iter().enumerate() {
        let ch = s
            .character
            .as_deref()
            .unwrap_or("UNKNOWN")
            .to_ascii_uppercase();
        let ch_bal = (avg_char / (*char_counts.get(&ch).unwrap_or(&1) as f64)).clamp(0.5, 2.5);
        let tier_w = match room_tier_of(s.node_type.as_deref()) {
            2 => cli.boss_weight,
            1 => cli.elite_weight,
            _ => cli.hallway_weight,
        };
        let dread_w = if s.dread.unwrap_or(false) {
            cli.dread_weight
        } else {
            1.0
        };
        let src_w = if s.source_tag.as_deref() == Some("v114") {
            cli.v114_weight
        } else {
            1.0
        };
        let w = (ch_bal * tier_w * dread_w * src_w).max(1e-4);
        let u = rng.unit().max(1e-12);
        let key = u.powf(1.0 / w);
        keyed.push((key, idx));
    }
    keyed.sort_by(|a, b| b.0.total_cmp(&a.0));
    keyed
        .into_iter()
        .take(n_sample)
        .map(|(_, i)| specs[i].clone())
        .collect()
}

struct SharedActor {
    kind: ActorKind,
    weights: Option<NeuralWeights>,
    neural_policy: Option<NeuralPolicy>,
    heuristic: HeuristicPolicy,
}

fn build_shared_actor(cli: &CliArgs) -> SharedActor {
    let kind = parse_actor_kind(&cli.actor);
    let (weights, neural_policy) = match kind {
        ActorKind::Heuristic => (None, None),
        _ => {
            let wpath = cli
                .weights
                .as_ref()
                .expect("--weights required for neural/rollout-head/mcts actors");
            let json_str = fs::read_to_string(wpath).expect("weights readable");
            let w: NeuralWeights = serde_json::from_str(&json_str).expect("valid weights json");
            w.validate().expect("valid neural weights");
            let cfg = NeuralConfig {
                puct_c: cli.puct_c,
                fpu_reduction: cli.fpu,
                prior_temp: 1.0,
                leaf_value_weight: if kind == ActorKind::MctsLw1 {
                    1.0
                } else {
                    cli.leaf_weight
                },
                rollout_kind: NeuralRolloutKind::FastLearned,
                rollout_temp: cli.rollout_temp,
            };
            let np = NeuralPolicy::new(w.clone(), cfg).expect("valid neural policy");
            (Some(w), Some(np))
        }
    };
    SharedActor {
        kind,
        weights,
        neural_policy,
        heuristic: HeuristicPolicy::new(HeuristicConfig {
            rollout_temp: cli.temp.max(0.05),
            ..HeuristicConfig::default()
        }),
    }
}

fn cmd_rollout(cli: &CliArgs) {
    let all_specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(&cli.manifest).expect("manifest")).expect("json");
    let specs = select_weighted_roots(&all_specs, cli);
    let out_path = cli.out.as_ref().expect("--out required");
    let writer = Arc::new(Mutex::new(BufWriter::new(
        File::create(out_path).expect("create out"),
    )));
    let actor = Arc::new(build_shared_actor(cli));
    let group_size = cli.group_size.max(1);
    let eps_per_root = cli.episodes_per_root.max(1);

    let mut jobs: Vec<(usize, usize)> = Vec::with_capacity(specs.len() * eps_per_root);
    for fi in 0..specs.len() {
        for ei in 0..eps_per_root {
            jobs.push((fi, ei));
        }
    }
    let next_job = Mutex::new(0usize);
    let next_ep_id = Mutex::new(0u32);
    // (steps, wins, losses, refused, rl_util_sum, ismcts_rew_sum, hp_frac_sum, dread_eps, dread_wins)
    let stats = Arc::new(Mutex::new((
        0u64, 0u64, 0u64, 0u64, 0.0f64, 0.0f64, 0.0f64, 0u64, 0u64,
    )));
    let workers = cli.workers.clamp(1, 4).min(jobs.len().max(1));
    let started = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let specs_ref = &specs;
            let jobs_ref = &jobs;
            let next_ref = &next_job;
            let ep_id_ref = &next_ep_id;
            let writer_ref = Arc::clone(&writer);
            let stats_ref = Arc::clone(&stats);
            let actor_ref = Arc::clone(&actor);
            scope.spawn(move || {
                let mut legal_buf = LegalActionBuffer::new();
                let mut events = Vec::new();
                loop {
                    let job_idx = {
                        let mut g = next_ref.lock().unwrap();
                        if *g >= jobs_ref.len() {
                            break;
                        }
                        let c = *g;
                        *g += 1;
                        c
                    };
                    let (fi, ei) = jobs_ref[job_idx];
                    let Ok(fight) = load_fight(&specs_ref[fi]) else {
                        stats_ref.lock().unwrap().3 += group_size as u64;
                        continue;
                    };
                    let mut root_rng = PolicyRng(
                        cli.seed
                            ^ (fi as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                            ^ ((ei as u64) + 1).wrapping_mul(0xbf58_476d_1ce4_e5b9),
                    );
                    let aug = if cli.augment_roots {
                        augment_loaded_fight(&fight, &mut root_rng)
                    } else {
                        None
                    };
                    let (doc_ref, root_ref, cat_ref) = match aug.as_ref() {
                        Some((d, r, c)) => (d, r, c),
                        None => (&fight.doc, &fight.root, &fight.catalog),
                    };
                    let summaries = CatalogSummary::build(cat_ref);
                    let init_enemy_hp = root_ref
                        .monsters
                        .iter()
                        .map(|m| m.hp.max(0))
                        .sum::<i32>()
                        .max(1);
                    let bw = BattlewornObjective::of_root(root_ref);
                    let root_start_hp = root_ref.hp;
                    let root_lt_used = doc_lizard_tail_used(doc_ref);
                    let root_lt_avail = !root_lt_used
                        && cat_ref.hooks().relics().contains(&RelicId::RelicLizardTail);
                    let root_fairies = doc_fairy_count(doc_ref);
                    let root_occ_mask = doc_occupied_potion_mask(doc_ref);
                    let root_potions = root_occ_mask.count_ones() as usize;

                    let shared_world =
                        hidden::sample_world(root_ref, &DrawKnowledge::none(), &mut root_rng);
                    let max_drinks = episode_max_drinks(&cli.holdback, (job_idx as u64) ^ cli.seed);
                    let group_id = job_idx as u32;

                    for gi in 0..group_size {
                        let ep_id = {
                            let mut g = ep_id_ref.lock().unwrap();
                            let id = *g;
                            *g += 1;
                            id
                        };
                        let mut rng = PolicyRng(
                            cli.seed
                                ^ (job_idx as u64).wrapping_mul(0x9e37_79b9)
                                ^ ((gi as u64) + 1).wrapping_mul(0x94d0_49bb_1331_11eb),
                        );
                        let mut state = if group_size > 1 {
                            shared_world.clone()
                        } else {
                            hidden::sample_world(root_ref, &DrawKnowledge::none(), &mut rng)
                        };
                        let mut know = DrawKnowledge::none();
                        let mut potions_used = 0u32;
                        let mut revives_used = 0u32;
                        let max_revives = root_fairies + u32::from(root_lt_avail);
                        let mut drunk_root_mask = 0u64;
                        let mut traj: Vec<PendingStep> = Vec::new();
                        let mut steps = 0u64;
                        let mut ok = true;
                        let mut stall = StallGuard::new(&state);

                        while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 300
                        {
                            let stall_v = stall.check(&state);
                            if stall_v == StallVerdict::AbortLoss {
                                break;
                            }
                            let holdback = remaining_holdback(max_drinks, potions_used);
                            let actions_vec: Vec<Action> = match engine::legal_actions_checked(
                                &state,
                                cat_ref,
                                &mut legal_buf,
                            ) {
                                Ok(actions) => actions
                                    .iter()
                                    .copied()
                                    .filter(|act| holdback.allows(act, 0))
                                    .collect(),
                                Err(_) => {
                                    ok = false;
                                    break;
                                }
                            };
                            if actions_vec.is_empty() {
                                break;
                            }

                            let chosen_act = if stall_v == StallVerdict::ForceEndTurn
                                && actions_vec.contains(&Action::EndTurn)
                            {
                                Action::EndTurn
                            } else if actions_vec.len() == 1 {
                                actions_vec[0]
                            } else if actions_vec.len() > MAX_ACTIONS {
                                actions_vec[rng.below(actions_vec.len())]
                            } else {
                                let (es, eas) = encode_observation_v7_with_holdback(
                                    &state,
                                    &know,
                                    cat_ref,
                                    &summaries,
                                    &actions_vec,
                                    init_enemy_hp,
                                    holdback,
                                    0,
                                );
                                let priv_dense = if cli.privileged {
                                    Some(extract_privileged_features(
                                        &state,
                                        cat_ref,
                                        &summaries,
                                        fight.room_tier,
                                        fight.dread,
                                        root_start_hp,
                                        root_potions,
                                        root_fairies,
                                        root_lt_avail,
                                        init_enemy_hp,
                                        traj.len() as u16,
                                        potions_used,
                                        revives_used,
                                    ))
                                } else {
                                    None
                                };

                                match actor_ref.kind {
                                    ActorKind::RolloutHead => {
                                        let w = actor_ref.weights.as_ref().unwrap();
                                        let rh = w
                                            .rollout_head
                                            .as_ref()
                                            .expect("weights missing rollout_head");
                                        let logits = score_rollout_head(rh, w, &es, &eas);
                                        let probs =
                                            softmax_with_floor(&logits, cli.temp, cli.eps_floor);
                                        let pick = sample_categorical(&probs, &mut rng);
                                        let lp = probs[pick].max(1e-8).ln() as f32;
                                        let mut ap = vec![0.0f32; actions_vec.len()];
                                        ap[pick] = probs[pick] as f32;
                                        traj.push(PendingStep {
                                            enc_state: es,
                                            enc_actions: eas,
                                            action_probs: ap,
                                            chosen_idx: pick as u16,
                                            old_log_prob: lp,
                                            search_q: 0.0,
                                            has_mcts_policy: false,
                                            priv_dense,
                                        });
                                        actions_vec[pick]
                                    }
                                    ActorKind::Neural => {
                                        let np = actor_ref.neural_policy.as_ref().unwrap();
                                        let (_, _, _, logits) = np.forward(&es, &eas);
                                        let probs =
                                            softmax_with_floor(&logits, cli.temp, cli.eps_floor);
                                        let pick = sample_categorical(&probs, &mut rng);
                                        let lp = probs[pick].max(1e-8).ln() as f32;
                                        let mut ap = vec![0.0f32; actions_vec.len()];
                                        ap[pick] = probs[pick] as f32;
                                        traj.push(PendingStep {
                                            enc_state: es,
                                            enc_actions: eas,
                                            action_probs: ap,
                                            chosen_idx: pick as u16,
                                            old_log_prob: lp,
                                            search_q: 0.0,
                                            has_mcts_policy: false,
                                            priv_dense,
                                        });
                                        actions_vec[pick]
                                    }
                                    ActorKind::MctsLw1 | ActorKind::MctsHybrid => {
                                        let np = actor_ref.neural_policy.as_ref().unwrap();
                                        let mut params = IsmctsParams::new(
                                            Information::Hidden,
                                            cli.iters,
                                            rng.next_u64(),
                                        );
                                        params.threads = 1;
                                        params.holdback = holdback;
                                        params.root_mode = RootSearchMode::CompletedQ {
                                            c_visit: 50.0,
                                            c_scale: 0.25,
                                            q_shrink: 8.0,
                                        };
                                        let Ok(res) = ismcts::search_with_policy_budget(
                                            &state,
                                            &know,
                                            cat_ref,
                                            &params,
                                            np,
                                            SearchBudget::flat_millis(Some(250)),
                                        ) else {
                                            ok = false;
                                            break;
                                        };
                                        let total_v: u64 = res.root.iter().map(|s| s.visits).sum();
                                        if total_v == 0 || res.recommended.is_none() {
                                            ok = false;
                                            break;
                                        }
                                        // Build Completed-Q improved target distribution
                                        let q_root: f64 = res
                                            .root
                                            .iter()
                                            .map(|s| s.mean * (s.visits as f64))
                                            .sum::<f64>()
                                            / (total_v as f64);
                                        let k_shrink = 8.0f64;
                                        let mut raw_w = vec![0.0f64; actions_vec.len()];
                                        let mut w_sum = 0.0f64;
                                        for st in &res.root {
                                            if let Some(pos) =
                                                actions_vec.iter().position(|a| *a == st.action)
                                            {
                                                let vf = st.visits as f64;
                                                let qh = (vf * st.mean + k_shrink * q_root)
                                                    / (vf + k_shrink);
                                                let w = if cli.target_q_beta > 0.0 {
                                                    (vf / total_v as f64)
                                                        * (cli.target_q_beta * (qh - q_root))
                                                            .clamp(-20.0, 20.0)
                                                            .exp()
                                                } else {
                                                    vf / total_v as f64
                                                };
                                                raw_w[pos] = w;
                                                w_sum += w;
                                            }
                                        }
                                        let mut ap = vec![0.0f32; actions_vec.len()];
                                        if w_sum > 0.0 {
                                            for (dst, &w) in ap.iter_mut().zip(raw_w.iter()) {
                                                *dst = (w / w_sum) as f32;
                                            }
                                        }
                                        let rec = res.recommended.unwrap();
                                        let root_q = res
                                            .root
                                            .iter()
                                            .find(|s| s.action == rec)
                                            .map_or(q_root, |s| s.mean)
                                            as f32;
                                        // Pick action: slight exploration on early turns, else recommended
                                        let picked_act = if cli.explore_temp > 0.0
                                            && state.turn <= 3
                                            && res.root.len() > 1
                                        {
                                            let inv_t = 1.0 / cli.explore_temp;
                                            let ws: Vec<f64> = res
                                                .root
                                                .iter()
                                                .map(|s| (s.visits as f64).powf(inv_t))
                                                .collect();
                                            let ws_sum: f64 = ws.iter().sum();
                                            let mut r = rng.unit() * ws_sum;
                                            let mut pick_a = rec;
                                            for (s, &w) in res.root.iter().zip(ws.iter()) {
                                                r -= w;
                                                if r < 0.0 {
                                                    pick_a = s.action;
                                                    break;
                                                }
                                            }
                                            pick_a
                                        } else {
                                            rec
                                        };
                                        let pick_idx = actions_vec
                                            .iter()
                                            .position(|a| *a == picked_act)
                                            .unwrap_or(0);
                                        let lp = f64::from(ap[pick_idx].max(1e-6)).ln() as f32;
                                        traj.push(PendingStep {
                                            enc_state: es,
                                            enc_actions: eas,
                                            action_probs: ap,
                                            chosen_idx: pick_idx as u16,
                                            old_log_prob: lp,
                                            search_q: root_q,
                                            has_mcts_policy: true,
                                            priv_dense,
                                        });
                                        picked_act
                                    }
                                    ActorKind::Heuristic => {
                                        let act = actor_ref.heuristic.greedy_action(
                                            &state,
                                            cat_ref,
                                            &actions_vec,
                                        );
                                        let pick =
                                            actions_vec.iter().position(|a| *a == act).unwrap_or(0);
                                        let mut ap = vec![0.0f32; actions_vec.len()];
                                        ap[pick] = 1.0;
                                        traj.push(PendingStep {
                                            enc_state: es,
                                            enc_actions: eas,
                                            action_probs: ap,
                                            chosen_idx: pick as u16,
                                            old_log_prob: 0.0,
                                            search_q: 0.0,
                                            has_mcts_policy: false,
                                            priv_dense,
                                        });
                                        act
                                    }
                                }
                            };

                            if let Action::UsePotion { slot, .. } = chosen_act {
                                potions_used += 1;
                                if slot < 64 {
                                    let bit = 1u64 << slot;
                                    if root_occ_mask & bit != 0 {
                                        drunk_root_mask |= bit;
                                    }
                                }
                            }
                            let Ok(next) = engine::apply_action_into(
                                &state,
                                cat_ref,
                                &chosen_act,
                                &mut events,
                            ) else {
                                ok = false;
                                break;
                            };
                            revives_used = revives_used.saturating_add(count_revives_in_step(
                                &events,
                                &next,
                                max_revives.saturating_sub(revives_used),
                            ));
                            let Ok(nk) =
                                hidden::observe_step(cat_ref, &state, &know, &next, &events)
                            else {
                                ok = false;
                                break;
                            };
                            state = next;
                            know = nk;
                            steps += 1;
                        }

                        if ok {
                            let revives = revives_used;
                            let root_pots_drunk = drunk_root_mask.count_ones();
                            let (rl_u, ismcts_r, won_f, hp_f) = compute_rewards(
                                &state,
                                init_enemy_hp,
                                bw,
                                revives,
                                root_pots_drunk,
                                fight.room_tier,
                                cli,
                            );
                            let written = if !traj.is_empty() {
                                let mut w = writer_ref.lock().unwrap();
                                write_rl_trajectory(
                                    &mut *w,
                                    actor_ref.kind,
                                    fight.room_tier,
                                    fight.dread,
                                    ep_id,
                                    group_id,
                                    rl_u,
                                    ismcts_r,
                                    won_f,
                                    hp_f,
                                    &traj,
                                )
                                .expect("write rl trajectory")
                            } else {
                                0
                            };
                            let mut st = stats_ref.lock().unwrap();
                            st.0 += written;
                            if won_f > 0.5 {
                                st.1 += 1;
                            } else {
                                st.2 += 1;
                            }
                            st.4 += f64::from(rl_u);
                            st.5 += f64::from(ismcts_r);
                            st.6 += f64::from(hp_f);
                            if fight.dread {
                                st.7 += 1;
                                if won_f > 0.5 {
                                    st.8 += 1;
                                }
                            }
                        } else {
                            stats_ref.lock().unwrap().3 += 1;
                        }
                    }
                }
            });
        }
    });

    writer.lock().unwrap().flush().unwrap();
    let st = *stats.lock().unwrap();
    let total_eps = (st.1 + st.2).max(1) as f64;
    let secs = started.elapsed().as_secs_f64();
    println!(
        "{}",
        json!({
            "out": out_path,
            "actor": cli.actor,
            "roots_sampled": specs.len(),
            "steps": st.0,
            "episodes": st.1 + st.2,
            "wins": st.1,
            "losses": st.2,
            "refused": st.3,
            "win_rate": st.1 as f64 / total_eps,
            "mean_rl_utility": st.4 / total_eps,
            "mean_ismcts_reward": st.5 / total_eps,
            "mean_hp_frac": st.6 / total_eps,
            "dread_episodes": st.7,
            "dread_win_rate": if st.7 > 0 { st.8 as f64 / st.7 as f64 } else { 0.0 },
            "episodes_per_sec": (st.1 + st.2) as f64 / secs.max(1e-6),
            "steps_per_sec": st.0 as f64 / secs.max(1e-6),
            "seconds": secs,
        })
    );
}

fn sample_world_for_index(root: &HotState, index: u64) -> HotState {
    if index == 0 {
        root.clone()
    } else {
        hidden::sample_world(
            root,
            &DrawKnowledge::none(),
            &mut PolicyRng(0x574f_524c_4400_0000 ^ index),
        )
    }
}

/// Fast 0-search evaluator for `rollout-head` or `neural` (greedy or stochastic).
fn cmd_eval_fast(cli: &CliArgs) {
    let specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(&cli.manifest).expect("manifest")).expect("json");
    let fights: Vec<Arc<LoadedFight>> = specs
        .iter()
        .filter_map(|s| load_fight(s).ok().map(Arc::new))
        .collect();
    let actor = Arc::new(build_shared_actor(cli));
    let mut jobs: Vec<(usize, u64)> = Vec::new();
    for fi in 0..fights.len() {
        for wi in 0..cli.worlds {
            jobs.push((fi, wi));
        }
    }
    let next_job = Mutex::new(0usize);
    type FastEvalRow = (usize, u64, bool, bool, i32, u32);
    let outcomes: Mutex<Vec<FastEvalRow>> = Mutex::new(Vec::with_capacity(jobs.len()));
    let workers = cli.workers.clamp(1, 4).min(jobs.len().max(1));
    let started = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let fights_ref = &fights;
            let jobs_ref = &jobs;
            let next_ref = &next_job;
            let out_ref = &outcomes;
            let actor_ref = Arc::clone(&actor);
            scope.spawn(move || {
                let mut legal_buf = LegalActionBuffer::new();
                let mut events = Vec::new();
                loop {
                    let job_idx = {
                        let mut g = next_ref.lock().unwrap();
                        if *g >= jobs_ref.len() {
                            break;
                        }
                        let c = *g;
                        *g += 1;
                        c
                    };
                    let (fi, wi) = jobs_ref[job_idx];
                    let fight = &fights_ref[fi];
                    let summaries = CatalogSummary::build(&fight.catalog);
                    let init_enemy_hp = fight
                        .root
                        .monsters
                        .iter()
                        .map(|m| m.hp.max(0))
                        .sum::<i32>()
                        .max(1);
                    let mut state = sample_world_for_index(&fight.root, wi);
                    let mut know = DrawKnowledge::none();
                    let max_drinks = episode_max_drinks(&cli.holdback, wi);
                    let mut potions_used = 0u32;
                    let mut steps = 0u64;
                    let mut ok = true;
                    let mut stall = StallGuard::new(&state);
                    let mut rng = PolicyRng(
                        cli.seed ^ (fi as u64).wrapping_mul(10007) ^ wi.wrapping_mul(0x9e37_79b9),
                    );

                    while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 400 {
                        let stall_v = stall.check(&state);
                        if stall_v == StallVerdict::AbortLoss {
                            break;
                        }
                        let holdback = remaining_holdback(max_drinks, potions_used);
                        let actions_vec: Vec<Action> = match engine::legal_actions_checked(
                            &state,
                            &fight.catalog,
                            &mut legal_buf,
                        ) {
                            Ok(actions) => actions
                                .iter()
                                .copied()
                                .filter(|act| holdback.allows(act, 0))
                                .collect(),
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        };
                        if actions_vec.is_empty() {
                            break;
                        }
                        let chosen = if stall_v == StallVerdict::ForceEndTurn
                            && actions_vec.contains(&Action::EndTurn)
                        {
                            Action::EndTurn
                        } else if actions_vec.len() == 1 || actions_vec.len() > MAX_ACTIONS {
                            actions_vec[0]
                        } else {
                            let (es, eas) = encode_observation_v7_with_holdback(
                                &state,
                                &know,
                                &fight.catalog,
                                &summaries,
                                &actions_vec,
                                init_enemy_hp,
                                holdback,
                                0,
                            );
                            let logits = match actor_ref.kind {
                                ActorKind::RolloutHead => {
                                    let w = actor_ref.weights.as_ref().unwrap();
                                    let rh = w.rollout_head.as_ref().expect("rollout_head");
                                    score_rollout_head(rh, w, &es, &eas)
                                }
                                ActorKind::Neural => {
                                    let np = actor_ref.neural_policy.as_ref().unwrap();
                                    let (_, _, _, l) = np.forward(&es, &eas);
                                    l
                                }
                                _ => {
                                    let act = actor_ref.heuristic.greedy_action(
                                        &state,
                                        &fight.catalog,
                                        &actions_vec,
                                    );
                                    let mut l = vec![-1.0; actions_vec.len()];
                                    if let Some(p) = actions_vec.iter().position(|a| *a == act) {
                                        l[p] = 1.0;
                                    }
                                    l
                                }
                            };
                            let pick = if cli.temp <= 1e-4 {
                                logits
                                    .iter()
                                    .enumerate()
                                    .max_by(|a, b| a.1.total_cmp(b.1))
                                    .map_or(0, |(i, _)| i)
                            } else {
                                let probs = softmax_with_floor(&logits, cli.temp, 0.0);
                                sample_categorical(&probs, &mut rng)
                            };
                            actions_vec[pick]
                        };
                        if matches!(chosen, Action::UsePotion { .. }) {
                            potions_used += 1;
                        }
                        let Ok(next) =
                            engine::apply_action_into(&state, &fight.catalog, &chosen, &mut events)
                        else {
                            ok = false;
                            break;
                        };
                        let Ok(nk) =
                            hidden::observe_step(&fight.catalog, &state, &know, &next, &events)
                        else {
                            ok = false;
                            break;
                        };
                        state = next;
                        know = nk;
                        steps += 1;
                    }
                    let won = ok
                        && state.history.over
                        && state.hp > 0
                        && state.monsters.iter().all(|m| m.hp <= 0);
                    out_ref.lock().unwrap().push((
                        fi,
                        wi,
                        ok,
                        won,
                        if won { state.hp } else { 0 },
                        potions_used,
                    ));
                }
            });
        }
    });

    let rows = outcomes.into_inner().unwrap();
    let played: Vec<_> = rows.iter().filter(|r| r.2).collect();
    let n = played.len() as f64;
    let wins = played.iter().filter(|r| r.3).count();
    let mean_hp = played.iter().map(|r| f64::from(r.4)).sum::<f64>() / n.max(1.0);
    let won_hp = if wins > 0 {
        played
            .iter()
            .filter(|r| r.3)
            .map(|r| f64::from(r.4))
            .sum::<f64>()
            / wins as f64
    } else {
        0.0
    };
    let dread_rows: Vec<_> = played.iter().filter(|r| fights[r.0].dread).collect();
    let non_dread_rows: Vec<_> = played.iter().filter(|r| !fights[r.0].dread).collect();
    let dr_wins = dread_rows.iter().filter(|r| r.3).count();
    let dr_hp =
        dread_rows.iter().map(|r| f64::from(r.4)).sum::<f64>() / (dread_rows.len().max(1) as f64);
    let nd_wins = non_dread_rows.iter().filter(|r| r.3).count();
    let nd_hp = non_dread_rows.iter().map(|r| f64::from(r.4)).sum::<f64>()
        / (non_dread_rows.len().max(1) as f64);

    println!(
        "{}",
        json!({
            "actor": cli.actor,
            "weights": cli.weights,
            "holdback": cli.holdback,
            "temp": cli.temp,
            "played": played.len(),
            "total": rows.len(),
            "wins": wins,
            "win_rate": wins as f64 / n.max(1.0),
            "mean_final_hp": mean_hp,
            "mean_hp_if_won": won_hp,
            "non_dread": {
                "played": non_dread_rows.len(),
                "wins": nd_wins,
                "win_rate": nd_wins as f64 / non_dread_rows.len().max(1) as f64,
                "mean_final_hp": nd_hp,
            },
            "dread": {
                "played": dread_rows.len(),
                "wins": dr_wins,
                "win_rate": dr_wins as f64 / dread_rows.len().max(1) as f64,
                "mean_final_hp": dr_hp,
            },
            "seconds": started.elapsed().as_secs_f64(),
        })
    );
}

fn main() {
    let cli = parse_args();
    match cli.subcmd.as_str() {
        "rollout" => cmd_rollout(&cli),
        "eval-fast" => cmd_eval_fast(&cli),
        other => {
            eprintln!("unknown subcommand: {other}");
            std::process::exit(2);
        }
    }
}

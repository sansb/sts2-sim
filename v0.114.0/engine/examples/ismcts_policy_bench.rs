//! Benchmark, signal-scanner, and training-data generator for observation-only
//! hidden-information ISMCTS combat policies (#4355).
//!
//! Subcommands:
//! - `eval --manifest M.json --policy P ...`
//!   Closed-loop hidden-info evaluation on common random worlds at equal
//!   wall-clock budget (or iteration cap) per decision.
//! - `scan-signal --manifest M.json --policy P ...`
//!   Single-step Phase-1 rollout win-rate signal & same-turn commutative
//!   ordering false-positive check on recorded fights.
//! - `gen-bc --manifest M.json --out DATA.bin [--heuristic-rollouts K] [--workers W] [--seed S]`
//!   Generate supervised behavioral-cloning + balanced heuristic-playout value
//!   records from recorded training fights.
//! - `gen-mcts --manifest M.json --policy P --out DATA.bin [--worlds K] [--iters N] [--budget-ms MS] [--workers W] [--seed S]`
//!   Generate AlphaZero-lite ISMCTS self-play / expert-iteration training data.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Deserialize;
use serde_json::json;
use sts_sim::boundary::HotBoundary;
use sts_sim::canonical::CanonicalStateV2;
use sts_sim::catalog::Catalog;
use sts_sim::engine::{self, Action, BattlewornObjective, LegalActionBuffer};
use sts_sim::entity_policy::{
    EntityPolicyConfig, EntityTransformerPolicy, EntityTransformerWeights, MAX_ACTIONS,
    RootHybridPolicy, encode_entity_observation,
};
use sts_sim::hidden::{self, DrawKnowledge, PolicyRng};
use sts_sim::hot::HotState;
use sts_sim::ismcts::{
    self, Information, IsmctsParams, LeafValueAnneal, PotionHoldback, RootSearchMode, SearchBudget,
};
use sts_sim::ismcts_policy::{
    CatalogSummary, EncodedAction, EncodedState, HeuristicConfig, HeuristicPolicy, IsmctsPolicy,
    NeuralConfig, NeuralPolicy, NeuralRolloutKind, NeuralWeights, PerCharacterNeuralPolicy,
    UniformPolicy, encode_observation, encode_observation_v7_with_holdback,
    encode_observation_with_holdback,
};
use sts_sim::mcr;
use sts_sim::recorded;

const RECORD_MAGIC: u32 = 0x5354_5335;
const RECORD_MAGIC_V7: u32 = 0x5354_5337;

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
struct FightSpec {
    id: String,
    root: String,
    #[serde(default)]
    mcr: Option<String>,
    #[serde(default)]
    node_type: Option<String>,
    #[serde(default)]
    encounter: Option<String>,
    #[serde(default)]
    character: Option<String>,
    #[serde(default)]
    human_won: Option<bool>,
    #[serde(default)]
    human_hp: Option<i32>,
}

struct LoadedFight {
    spec: FightSpec,
    doc: CanonicalStateV2,
    root: HotState,
    catalog: Catalog,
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
    Ok(LoadedFight {
        spec: spec.clone(),
        doc,
        root,
        catalog,
    })
}

enum PolicyKind {
    Uniform,
    HeuristicGreedy,
    HeuristicRollout,
    HeuristicPuct,
    NeuralGreedy,
    NeuralPuct,
}

struct CliArgs {
    subcmd: String,
    manifest: String,
    policy: String,
    weights: Option<String>,
    entity_weights: Option<String>,
    hybrid_et_evals: usize,
    char_weights_dir: Option<String>,
    character_filter: Option<String>,
    out: Option<String>,
    budget_ms: Option<u64>,
    min_iters: u64,
    hard_budget_ms: Option<u64>,
    max_iters: u64,
    worlds: u64,
    seed: u64,
    threads: usize,
    workers: usize,
    leaf_weight: Option<f64>,
    puct_c: Option<f64>,
    prior_temp: Option<f64>,
    fpu: Option<f64>,
    rollout_temp: Option<f64>,
    rollout_kind: String,
    heuristic_rollouts: u64,
    explore_temp: f64,
    max_fights: Option<usize>,
    holdback: String,
    root_mode: String,
    sh_m: usize,
    sh_c_visit: f64,
    sh_c_scale: f64,
    cq_shrink: f64,
    gumbel_scale: f64,
    leaf_weight_final: Option<f64>,
    leaf_anneal_start: u64,
    leaf_anneal_end: u64,
    hp_reward_weight: f64,
    hallway_hp_weight: Option<f64>,
    root_crn: bool,
    dedup_actions: bool,
    detect_lethal: bool,
    prune_dominated: bool,
    target_q_beta: f64,
    augment_roots: bool,
    v7: bool,
}

fn parse_args() -> CliArgs {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!(
            "usage: ismcts_policy_bench <eval|scan-signal|gen-bc|gen-mcts|gen-rl> --manifest ..."
        );
        std::process::exit(2);
    }
    let mut out = CliArgs {
        subcmd: args[0].clone(),
        manifest: String::new(),
        policy: "uniform".to_string(),
        weights: None,
        entity_weights: None,
        hybrid_et_evals: 1,
        char_weights_dir: None,
        character_filter: None,
        out: None,
        budget_ms: None,
        min_iters: 0,
        hard_budget_ms: None,
        max_iters: 100_000,
        worlds: 8,
        seed: 4355,
        threads: 1,
        workers: 4,
        leaf_weight: None,
        puct_c: None,
        prior_temp: None,
        fpu: None,
        rollout_temp: None,
        rollout_kind: "heuristic".to_string(),
        heuristic_rollouts: 4,
        explore_temp: 0.0,
        max_fights: None,
        holdback: "none".to_string(),
        root_mode: "standard".to_string(),
        sh_m: 8,
        sh_c_visit: 50.0,
        sh_c_scale: 0.5,
        cq_shrink: 0.0,
        gumbel_scale: 0.0,
        leaf_weight_final: None,
        leaf_anneal_start: 500,
        leaf_anneal_end: 1200,
        hp_reward_weight: 0.5,
        hallway_hp_weight: None,
        root_crn: false,
        dedup_actions: false,
        detect_lethal: false,
        prune_dominated: false,
        target_q_beta: 0.0,
        augment_roots: false,
        v7: false,
    };
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--manifest" => {
                i += 1;
                out.manifest = args[i].clone();
            }
            "--policy" => {
                i += 1;
                out.policy = args[i].clone();
            }
            "--weights" => {
                i += 1;
                out.weights = Some(args[i].clone());
            }
            "--entity-weights" => {
                i += 1;
                out.entity_weights = Some(args[i].clone());
            }
            "--hybrid-et-evals" => {
                i += 1;
                out.hybrid_et_evals = args[i].parse().expect("hybrid-et-evals");
            }
            "--char-weights-dir" => {
                i += 1;
                out.char_weights_dir = Some(args[i].clone());
            }
            "--character" => {
                i += 1;
                out.character_filter = Some(args[i].clone());
            }
            "--out" => {
                i += 1;
                out.out = Some(args[i].clone());
            }
            "--budget-ms" => {
                i += 1;
                let v: u64 = args[i].parse().expect("budget-ms");
                out.budget_ms = if v > 0 { Some(v) } else { None };
            }
            "--min-iters" => {
                i += 1;
                out.min_iters = args[i].parse().expect("min-iters");
            }
            "--hard-budget-ms" => {
                i += 1;
                let v: u64 = args[i].parse().expect("hard-budget-ms");
                out.hard_budget_ms = if v > 0 { Some(v) } else { None };
            }
            "--max-iters" | "--iters" => {
                i += 1;
                out.max_iters = args[i].parse().expect("max-iters");
            }
            "--worlds" => {
                i += 1;
                out.worlds = args[i].parse().expect("worlds");
            }
            "--seed" => {
                i += 1;
                out.seed = args[i].parse().expect("seed");
            }
            "--threads" => {
                i += 1;
                out.threads = args[i].parse().expect("threads");
            }
            "--workers" => {
                i += 1;
                out.workers = args[i].parse().expect("workers");
            }
            "--leaf-weight" => {
                i += 1;
                out.leaf_weight = Some(args[i].parse().expect("leaf-weight"));
            }
            "--puct-c" => {
                i += 1;
                out.puct_c = Some(args[i].parse().expect("puct-c"));
            }
            "--prior-temp" => {
                i += 1;
                out.prior_temp = Some(args[i].parse().expect("prior-temp"));
            }
            "--fpu" => {
                i += 1;
                out.fpu = Some(args[i].parse().expect("fpu"));
            }
            "--rollout-temp" => {
                i += 1;
                out.rollout_temp = Some(args[i].parse().expect("rollout-temp"));
            }
            "--neural-rollout" => {
                out.rollout_kind = "neural".to_string();
            }
            "--rollout-kind" => {
                i += 1;
                out.rollout_kind = args[i].clone();
            }
            "--heuristic-rollouts" => {
                i += 1;
                out.heuristic_rollouts = args[i].parse().expect("heuristic-rollouts");
            }
            "--explore-temp" => {
                i += 1;
                out.explore_temp = args[i].parse().expect("explore-temp");
            }
            "--max-fights" => {
                i += 1;
                out.max_fights = Some(args[i].parse().expect("max-fights"));
            }
            "--holdback" => {
                i += 1;
                out.holdback = args[i].clone();
            }
            "--root-mode" => {
                i += 1;
                out.root_mode = args[i].clone();
            }
            "--sh-m" => {
                i += 1;
                out.sh_m = args[i].parse().expect("sh-m");
            }
            "--sh-c-visit" => {
                i += 1;
                out.sh_c_visit = args[i].parse().expect("sh-c-visit");
            }
            "--sh-c-scale" => {
                i += 1;
                out.sh_c_scale = args[i].parse().expect("sh-c-scale");
            }
            "--cq-shrink" => {
                i += 1;
                out.cq_shrink = args[i].parse().expect("cq-shrink");
            }
            "--gumbel-scale" => {
                i += 1;
                out.gumbel_scale = args[i].parse().expect("gumbel-scale");
            }
            "--leaf-weight-final" => {
                i += 1;
                out.leaf_weight_final = Some(args[i].parse().expect("leaf-weight-final"));
            }
            "--leaf-anneal-start" => {
                i += 1;
                out.leaf_anneal_start = args[i].parse().expect("leaf-anneal-start");
            }
            "--leaf-anneal-end" => {
                i += 1;
                out.leaf_anneal_end = args[i].parse().expect("leaf-anneal-end");
            }
            "--hp-reward-weight" => {
                i += 1;
                out.hp_reward_weight = args[i].parse().expect("hp-reward-weight");
            }
            "--hallway-hp-weight" => {
                i += 1;
                out.hallway_hp_weight = Some(args[i].parse().expect("hallway-hp-weight"));
            }
            "--root-crn" => {
                out.root_crn = true;
            }
            "--dedup-actions" => {
                out.dedup_actions = true;
            }
            "--detect-lethal" => {
                out.detect_lethal = true;
            }
            "--prune-dominated" => {
                out.prune_dominated = true;
            }
            "--target-q-beta" => {
                i += 1;
                out.target_q_beta = args[i].parse().expect("target-q-beta");
            }
            "--augment-roots" => {
                out.augment_roots = true;
            }
            "--v7" => {
                out.v7 = true;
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

enum BuiltPolicy {
    Uniform(UniformPolicy),
    Heuristic(HeuristicPolicy, bool), // (policy, greedy_only)
    Neural(Box<PerCharacterNeuralPolicy>, bool), // (policy, greedy_only)
    Hybrid(RootHybridPolicy),
}

enum WorkerPolicy<'a> {
    Borrowed(&'a dyn IsmctsPolicy),
    Hybrid(RootHybridPolicy),
}

impl WorkerPolicy<'_> {
    fn as_ismcts(&self) -> &dyn IsmctsPolicy {
        match self {
            WorkerPolicy::Borrowed(p) => *p,
            WorkerPolicy::Hybrid(h) => h,
        }
    }
}

impl BuiltPolicy {
    fn as_ismcts(&self) -> &dyn IsmctsPolicy {
        match self {
            BuiltPolicy::Uniform(p) => p,
            BuiltPolicy::Heuristic(p, _) => p,
            BuiltPolicy::Neural(p, _) => p.as_ref(),
            BuiltPolicy::Hybrid(h) => h,
        }
    }

    fn for_worker(&self) -> WorkerPolicy<'_> {
        match self {
            BuiltPolicy::Hybrid(h) => WorkerPolicy::Hybrid(h.clone_fresh()),
            other => WorkerPolicy::Borrowed(other.as_ismcts()),
        }
    }

    fn is_greedy_only(&self) -> bool {
        match self {
            BuiltPolicy::Uniform(_) | BuiltPolicy::Hybrid(_) => false,
            BuiltPolicy::Heuristic(_, g) | BuiltPolicy::Neural(_, g) => *g,
        }
    }
}

fn build_policy(cli: &CliArgs) -> BuiltPolicy {
    let kind = match cli.policy.as_str() {
        "uniform" => PolicyKind::Uniform,
        "heuristic-greedy" => PolicyKind::HeuristicGreedy,
        "heuristic-rollout" => PolicyKind::HeuristicRollout,
        "heuristic-puct" => PolicyKind::HeuristicPuct,
        "neural-greedy" => PolicyKind::NeuralGreedy,
        "neural" | "neural-puct" => PolicyKind::NeuralPuct,
        other => panic!("unknown policy: {other}"),
    };
    match kind {
        PolicyKind::Uniform => BuiltPolicy::Uniform(UniformPolicy),
        PolicyKind::HeuristicGreedy => {
            BuiltPolicy::Heuristic(HeuristicPolicy::rollout_only(), true)
        }
        PolicyKind::HeuristicRollout => {
            let mut cfg = HeuristicConfig {
                use_puct: false,
                ..HeuristicConfig::default()
            };
            if let Some(t) = cli.rollout_temp {
                cfg.rollout_temp = t;
            }
            BuiltPolicy::Heuristic(HeuristicPolicy::new(cfg), false)
        }
        PolicyKind::HeuristicPuct => {
            let mut cfg = HeuristicConfig {
                use_puct: true,
                ..HeuristicConfig::default()
            };
            if let Some(t) = cli.rollout_temp {
                cfg.rollout_temp = t;
            }
            if let Some(t) = cli.prior_temp {
                cfg.prior_temp = t;
            }
            if let Some(c) = cli.puct_c {
                cfg.puct_c = c;
            }
            if let Some(f) = cli.fpu {
                cfg.fpu_reduction = f;
            }
            if let Some(w) = cli.leaf_weight {
                cfg.leaf_value_weight = w;
            }
            BuiltPolicy::Heuristic(HeuristicPolicy::new(cfg), false)
        }
        PolicyKind::NeuralGreedy | PolicyKind::NeuralPuct => {
            let wpath = cli.weights.as_ref().expect("--weights required for neural");
            let json_str = fs::read_to_string(wpath).expect("weights readable");
            let mut cfg = NeuralConfig::default();
            if let Some(w) = cli.leaf_weight {
                cfg.leaf_value_weight = w;
            }
            if let Some(c) = cli.puct_c {
                cfg.puct_c = c;
            }
            if let Some(t) = cli.prior_temp {
                cfg.prior_temp = t;
            }
            if let Some(f) = cli.fpu {
                cfg.fpu_reduction = f;
            }
            if let Some(t) = cli.rollout_temp {
                cfg.rollout_temp = t;
            }
            cfg.rollout_kind = match cli.rollout_kind.as_str() {
                "uniform" => NeuralRolloutKind::Uniform,
                "heuristic" => NeuralRolloutKind::Heuristic,
                "fast-learned" | "learned" => NeuralRolloutKind::FastLearned,
                "neural" => NeuralRolloutKind::Neural,
                other => panic!("unknown rollout-kind: {other}"),
            };
            let nw_parsed: NeuralWeights =
                serde_json::from_str(&json_str).expect("valid neural weights json");
            let rollout_w = if nw_parsed.rollout_head.is_some()
                && matches!(cfg.rollout_kind, NeuralRolloutKind::FastLearned)
            {
                Some(Arc::new(nw_parsed.clone()))
            } else {
                None
            };
            let nn = NeuralPolicy::new(nw_parsed, cfg.clone()).expect("valid neural weights");
            if let Some(et_path) = &cli.entity_weights
                && cli.hybrid_et_evals > 0
                && !matches!(kind, PolicyKind::NeuralGreedy)
            {
                let et_bytes = fs::read(et_path).expect("entity weights readable");
                let et_w = EntityTransformerWeights::from_bytes_f32(&et_bytes)
                    .expect("valid ETW1 entity weights");
                let et_cfg = EntityPolicyConfig {
                    puct_c: cfg.puct_c,
                    fpu_reduction: cfg.fpu_reduction,
                    prior_temp: cfg.prior_temp,
                    leaf_value_weight: cfg.leaf_value_weight,
                    rollout_temp: cfg.rollout_temp,
                    ..EntityPolicyConfig::default()
                };
                let et_pol = Arc::new(EntityTransformerPolicy::new(
                    Arc::new(et_w),
                    et_cfg,
                    rollout_w,
                ));
                return BuiltPolicy::Hybrid(RootHybridPolicy::new(
                    et_pol,
                    Arc::new(nn),
                    cli.hybrid_et_evals,
                ));
            }
            let mut bundle = PerCharacterNeuralPolicy::new(nn);
            if let Some(dir) = &cli.char_weights_dir {
                for name in [
                    "ironclad",
                    "silent",
                    "defect",
                    "necrobinder",
                    "regent",
                    "fool",
                ] {
                    let path = std::path::Path::new(dir).join(format!("{name}.json"));
                    if path.is_file() {
                        let cjson = fs::read_to_string(&path).expect("char weights readable");
                        let cnn = NeuralPolicy::from_json_str(&cjson, cfg.clone())
                            .expect("valid char weights");
                        let pool = PerCharacterNeuralPolicy::parse_character(name).unwrap();
                        bundle.set_character(pool, cnn);
                    }
                }
            }
            BuiltPolicy::Neural(Box::new(bundle), matches!(kind, PolicyKind::NeuralGreedy))
        }
    }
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

#[allow(dead_code)]
struct WorldOutcome {
    fight_id: String,
    world_index: u64,
    status: &'static str,
    won: bool,
    final_hp: i32,
    max_hp: i32,
    turns: i16,
    potions_used: u32,
    decisions: u64,
    non_forced_decisions: u64,
    iterations: u64,
    transitions: u64,
    seconds: f64,
    detail: Option<String>,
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

fn apply_search_cli(params: &mut IsmctsParams, cli: &CliArgs, allow_gumbel: bool) {
    let gumbel_scale = if allow_gumbel { cli.gumbel_scale } else { 0.0 };
    params.root_mode = match cli.root_mode.as_str() {
        "standard" => RootSearchMode::Standard,
        "seq-halving" | "sh" => RootSearchMode::SequentialHalving {
            max_considered: cli.sh_m,
            c_visit: cli.sh_c_visit,
            c_scale: cli.sh_c_scale,
            gumbel_scale,
        },
        "completed-q" | "cq" => RootSearchMode::CompletedQ {
            c_visit: cli.sh_c_visit,
            c_scale: cli.sh_c_scale,
            q_shrink: cli.cq_shrink,
        },
        other => panic!("unknown --root-mode: {other}"),
    };
    params.leaf_value_anneal = cli.leaf_weight_final.map(|end_weight| LeafValueAnneal {
        end_weight,
        start_iter: cli.leaf_anneal_start,
        end_iter: cli.leaf_anneal_end,
    });
    params.hp_reward_weight = cli.hp_reward_weight;
    params.root_crn = cli.root_crn;
    params.dedup_actions = cli.dedup_actions;
    params.detect_lethal = cli.detect_lethal;
    params.prune_dominated_order = cli.prune_dominated;
}

/// Deterministic infinite-loop / stall guard (#4443, modeled after AlphaDefect §3.1):
/// 1. If the exact same in-turn state fingerprint occurs 4 times in one turn,
///    force `Action::EndTurn` (if legal).
/// 2. If 20 consecutive turns elapse with no new low in total enemy HP and no
///    enemy death, abort the episode as a non-win.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StallVerdict {
    Continue,
    ForceEndTurn,
    AbortLoss,
}

struct StallGuard {
    cur_turn: i16,
    in_turn_counts: std::collections::HashMap<u64, u8>,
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
            in_turn_counts: std::collections::HashMap::new(),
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
        state
            .piles
            .get(sts_sim::hot::PileId::Hand)
            .len()
            .hash(&mut h);
        state
            .piles
            .get(sts_sim::hot::PileId::Draw)
            .len()
            .hash(&mut h);
        state
            .piles
            .get(sts_sim::hot::PileId::Discard)
            .len()
            .hash(&mut h);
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

fn play_eval_world(
    fight: &LoadedFight,
    world_index: u64,
    policy: &BuiltPolicy,
    cli: &CliArgs,
) -> WorldOutcome {
    let mut state = sample_world_for_index(&fight.root, world_index);
    let mut know = DrawKnowledge::none();
    let mut events = Vec::new();
    let mut legal_buf = LegalActionBuffer::new();
    let init_enemy_hp = state
        .monsters
        .iter()
        .map(|m| m.hp.max(0))
        .sum::<i32>()
        .max(1);
    let mut decisions = 0u64;
    let mut non_forced = 0u64;
    let mut total_iters = 0u64;
    let mut total_trans = 0u64;
    let max_drinks = episode_max_drinks(&cli.holdback, world_index);
    let mut potions_used = 0u32;
    let mut stall = StallGuard::new(&state);
    let worker_policy = policy.for_worker();
    let started = Instant::now();

    while !state.history.over && state.hp > 0 && state.turn <= 30 && decisions < 400 {
        let stall_v = stall.check(&state);
        if stall_v == StallVerdict::AbortLoss {
            break;
        }
        let holdback = remaining_holdback(max_drinks, potions_used);
        let actions: Vec<Action> =
            match engine::legal_actions_checked(&state, &fight.catalog, &mut legal_buf) {
                Ok(a) => a
                    .iter()
                    .copied()
                    .filter(|act| holdback.allows(act, 0))
                    .collect(),
                Err(e) => {
                    return WorldOutcome {
                        fight_id: fight.spec.id.clone(),
                        world_index,
                        status: "refused",
                        won: false,
                        final_hp: 0,
                        max_hp: fight.root.max_hp,
                        turns: state.turn,
                        potions_used,
                        decisions,
                        non_forced_decisions: non_forced,
                        iterations: total_iters,
                        transitions: total_trans,
                        seconds: started.elapsed().as_secs_f64(),
                        detail: Some(format!("enum: {e:?}")),
                    };
                }
            };
        if actions.is_empty() {
            break;
        }
        let action = if stall_v == StallVerdict::ForceEndTurn && actions.contains(&Action::EndTurn)
        {
            Action::EndTurn
        } else if actions.len() == 1 {
            actions[0]
        } else {
            non_forced += 1;
            if policy.is_greedy_only() {
                match policy {
                    BuiltPolicy::Heuristic(h, true) => {
                        h.greedy_action(&state, &fight.catalog, &actions)
                    }
                    BuiltPolicy::Neural(nn, true) => {
                        nn.greedy_action(&state, &know, &fight.catalog, &actions, init_enemy_hp)
                    }
                    _ => unreachable!(),
                }
            } else {
                let mut params = IsmctsParams::new(
                    Information::Hidden,
                    cli.max_iters,
                    cli.seed ^ (world_index.wrapping_mul(10007)) ^ decisions,
                );
                params.threads = cli.threads;
                params.holdback = holdback;
                apply_search_cli(&mut params, cli, false);
                if let Some(hw) = cli.hallway_hp_weight
                    && fight.spec.node_type.as_deref() == Some("monster")
                {
                    params.hp_reward_weight = hw;
                }
                let budget = if cli.min_iters > 0 {
                    SearchBudget::adaptive(
                        cli.min_iters,
                        cli.budget_ms,
                        cli.hard_budget_ms
                            .or_else(|| cli.budget_ms.map(|ms| ms.saturating_mul(4))),
                    )
                } else {
                    SearchBudget::flat_millis(cli.budget_ms)
                };
                let res = match ismcts::search_with_policy_budget(
                    &state,
                    &know,
                    &fight.catalog,
                    &params,
                    worker_policy.as_ismcts(),
                    budget,
                ) {
                    Ok(r) => r,
                    Err(e) => {
                        return WorldOutcome {
                            fight_id: fight.spec.id.clone(),
                            world_index,
                            status: "refused",
                            won: false,
                            final_hp: 0,
                            max_hp: fight.root.max_hp,
                            turns: state.turn,
                            potions_used,
                            decisions,
                            non_forced_decisions: non_forced,
                            iterations: total_iters,
                            transitions: total_trans,
                            seconds: started.elapsed().as_secs_f64(),
                            detail: Some(format!("search: {e:?}")),
                        };
                    }
                };
                total_iters += res.iterations;
                total_trans += res.transitions;
                match res.recommended {
                    Some(a) => a,
                    None => {
                        return WorldOutcome {
                            fight_id: fight.spec.id.clone(),
                            world_index,
                            status: "refused",
                            won: false,
                            final_hp: 0,
                            max_hp: fight.root.max_hp,
                            turns: state.turn,
                            potions_used,
                            decisions,
                            non_forced_decisions: non_forced,
                            iterations: total_iters,
                            transitions: total_trans,
                            seconds: started.elapsed().as_secs_f64(),
                            detail: Some(format!("no rec: {:?}", res.refusals)),
                        };
                    }
                }
            }
        };
        if matches!(action, Action::UsePotion { .. }) {
            potions_used += 1;
        }
        let next = match engine::apply_action_into(&state, &fight.catalog, &action, &mut events) {
            Ok(n) => n,
            Err(e) => {
                return WorldOutcome {
                    fight_id: fight.spec.id.clone(),
                    world_index,
                    status: "refused",
                    won: false,
                    final_hp: 0,
                    max_hp: fight.root.max_hp,
                    turns: state.turn,
                    potions_used,
                    decisions,
                    non_forced_decisions: non_forced,
                    iterations: total_iters,
                    transitions: total_trans,
                    seconds: started.elapsed().as_secs_f64(),
                    detail: Some(format!("step: {e:?}")),
                };
            }
        };
        know = match hidden::observe_step(&fight.catalog, &state, &know, &next, &events) {
            Ok(k) => k,
            Err(e) => {
                return WorldOutcome {
                    fight_id: fight.spec.id.clone(),
                    world_index,
                    status: "refused",
                    won: false,
                    final_hp: 0,
                    max_hp: fight.root.max_hp,
                    turns: state.turn,
                    potions_used,
                    decisions,
                    non_forced_decisions: non_forced,
                    iterations: total_iters,
                    transitions: total_trans,
                    seconds: started.elapsed().as_secs_f64(),
                    detail: Some(format!("observe: {e:?}")),
                };
            }
        };
        state = next;
        decisions += 1;
    }

    let won = state.history.over && state.hp > 0 && state.monsters.iter().all(|m| m.hp <= 0);
    WorldOutcome {
        fight_id: fight.spec.id.clone(),
        world_index,
        status: "played",
        won,
        final_hp: if won { state.hp } else { 0 },
        max_hp: fight.root.max_hp,
        turns: state.turn,
        potions_used,
        decisions,
        non_forced_decisions: non_forced,
        iterations: total_iters,
        transitions: total_trans,
        seconds: started.elapsed().as_secs_f64(),
        detail: None,
    }
}

fn cmd_eval(cli: &CliArgs) {
    let mut specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(&cli.manifest).expect("manifest")).expect("json");
    if let Some(max) = cli.max_fights {
        specs.truncate(max);
    }
    let mut skipped_admit = 0usize;
    let fights: Vec<Arc<LoadedFight>> = specs
        .iter()
        .filter_map(|s| match load_fight(s) {
            Ok(f) => Some(Arc::new(f)),
            Err(e) => {
                skipped_admit += 1;
                eprintln!("[eval] skipping unadmitted fight {}: {e}", s.id);
                None
            }
        })
        .collect();
    if skipped_admit > 0 {
        eprintln!(
            "[eval] admitted {} of {} fights ({} skipped)",
            fights.len(),
            specs.len(),
            skipped_admit
        );
    }
    let policy = Arc::new(build_policy(cli));
    let mut jobs: Vec<(usize, u64)> = Vec::new();
    for fi in 0..fights.len() {
        for wi in 0..cli.worlds {
            jobs.push((fi, wi));
        }
    }
    let wall_start = Instant::now();
    let next_job = Mutex::new(0usize);
    let results: Mutex<Vec<WorldOutcome>> = Mutex::new(Vec::with_capacity(jobs.len()));
    let workers = cli.workers.max(1).min(jobs.len().max(1));

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let fights_ref = &fights;
            let jobs_ref = &jobs;
            let next_ref = &next_job;
            let res_ref = &results;
            let pol_ref = Arc::clone(&policy);
            scope.spawn(move || {
                loop {
                    let job_idx = {
                        let mut guard = next_ref.lock().unwrap();
                        if *guard >= jobs_ref.len() {
                            break;
                        }
                        let cur = *guard;
                        *guard += 1;
                        cur
                    };
                    let (fi, wi) = jobs_ref[job_idx];
                    let outcome = play_eval_world(&fights_ref[fi], wi, &pol_ref, cli);
                    res_ref.lock().unwrap().push(outcome);
                }
            });
        }
    });

    let mut outcomes = results.into_inner().unwrap();
    outcomes.sort_by(|a, b| {
        a.fight_id
            .cmp(&b.fight_id)
            .then(a.world_index.cmp(&b.world_index))
    });

    let played: Vec<&WorldOutcome> = outcomes.iter().filter(|o| o.status == "played").collect();
    let n = played.len() as f64;
    let wins = played.iter().filter(|o| o.won).count();
    let mean_hp = played.iter().map(|o| f64::from(o.final_hp)).sum::<f64>() / n.max(1.0);
    let var_hp = played
        .iter()
        .map(|o| (f64::from(o.final_hp) - mean_hp).powi(2))
        .sum::<f64>()
        / (n - 1.0).max(1.0);
    let ci95_hp = 1.96 * (var_hp / n.max(1.0)).sqrt();
    let mean_hp_if_won = if wins > 0 {
        played
            .iter()
            .filter(|o| o.won)
            .map(|o| f64::from(o.final_hp))
            .sum::<f64>()
            / wins as f64
    } else {
        0.0
    };
    let total_non_forced: u64 = played.iter().map(|o| o.non_forced_decisions).sum();
    let total_iters: u64 = played.iter().map(|o| o.iterations).sum();
    let total_trans: u64 = played.iter().map(|o| o.transitions).sum();
    let total_cpu_secs: f64 = played.iter().map(|o| o.seconds).sum();
    let mean_potions = played
        .iter()
        .map(|o| f64::from(o.potions_used))
        .sum::<f64>()
        / n.max(1.0);
    let mean_turns = played.iter().map(|o| f64::from(o.turns)).sum::<f64>() / n.max(1.0);

    // Per-fight summary
    let mut per_fight = Vec::new();
    for f in &fights {
        let f_out: Vec<&WorldOutcome> = played
            .iter()
            .copied()
            .filter(|o| o.fight_id == f.spec.id)
            .collect();
        let fn_len = f_out.len() as f64;
        let fwins = f_out.iter().filter(|o| o.won).count();
        let fhp = f_out.iter().map(|o| f64::from(o.final_hp)).sum::<f64>() / fn_len.max(1.0);
        let fiters = f_out.iter().map(|o| o.iterations).sum::<u64>() as f64
            / f_out
                .iter()
                .map(|o| o.non_forced_decisions)
                .sum::<u64>()
                .max(1) as f64;
        per_fight.push(json!({
            "id": f.spec.id,
            "node_type": f.spec.node_type,
            "encounter": f.spec.encounter,
            "character": f.spec.character,
            "human_won": f.spec.human_won,
            "human_hp": f.spec.human_hp,
            "played": f_out.len(),
            "refused": cli.worlds as usize - f_out.len(),
            "win_rate": fwins as f64 / fn_len.max(1.0),
            "mean_final_hp": fhp,
            "mean_iters_per_decision": fiters,
        }));
    }

    let mut by_room = serde_json::Map::new();
    for tier in ["monster", "elite", "boss"] {
        let tier_ids: std::collections::HashSet<&str> = fights
            .iter()
            .filter(|f| f.spec.node_type.as_deref() == Some(tier))
            .map(|f| f.spec.id.as_str())
            .collect();
        if tier_ids.is_empty() {
            continue;
        }
        let sub: Vec<&WorldOutcome> = played
            .iter()
            .copied()
            .filter(|o| tier_ids.contains(o.fight_id.as_str()))
            .collect();
        let sn = sub.len() as f64;
        let swins = sub.iter().filter(|o| o.won).count();
        let shp = sub.iter().map(|o| f64::from(o.final_hp)).sum::<f64>() / sn.max(1.0);
        let shp_won = if swins > 0 {
            sub.iter()
                .filter(|o| o.won)
                .map(|o| f64::from(o.final_hp))
                .sum::<f64>()
                / swins as f64
        } else {
            0.0
        };
        by_room.insert(
            tier.to_string(),
            json!({
                "played": sub.len(),
                "wins": swins,
                "win_rate": swins as f64 / sn.max(1.0),
                "mean_final_hp": shp,
                "mean_hp_if_won": shp_won,
            }),
        );
    }

    let report = json!({
        "policy": cli.policy,
        "weights": cli.weights,
        "budget_ms": cli.budget_ms,
        "max_iters": cli.max_iters,
        "leaf_weight": cli.leaf_weight,
        "puct_c": cli.puct_c,
        "prior_temp": cli.prior_temp,
        "detect_lethal": cli.detect_lethal,
        "prune_dominated": cli.prune_dominated,
        "hp_reward_weight": cli.hp_reward_weight,
        "hallway_hp_weight": cli.hallway_hp_weight,
        "worlds_per_fight": cli.worlds,
        "total_worlds": outcomes.len(),
        "played": played.len(),
        "refused": outcomes.len() - played.len(),
        "win_rate": wins as f64 / n.max(1.0),
        "wins": wins,
        "mean_final_hp": mean_hp,
        "ci95_final_hp": ci95_hp,
        "mean_hp_if_won": mean_hp_if_won,
        "mean_turns": mean_turns,
        "mean_potions_used": mean_potions,
        "mean_iters_per_decision": total_iters as f64 / total_non_forced.max(1) as f64,
        "transitions_per_sec": total_trans as f64 / total_cpu_secs.max(1e-6),
        "wall_seconds": wall_start.elapsed().as_secs_f64(),
        "by_room": by_room,
        "per_fight": per_fight,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

fn cmd_scan_signal(cli: &CliArgs) {
    let mut specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(&cli.manifest).expect("manifest")).expect("json");
    if let Some(max) = cli.max_fights {
        specs.truncate(max);
    }
    let policy = build_policy(cli);
    let mut total_steps = 0u64;
    let mut best_win_rate_sum = 0.0f64;
    let mut mean_val_sum = 0.0f64;
    let mut top1_agree = 0u64;
    let mut top2_agree = 0u64;
    let mut same_turn_order_fp = 0u64;
    let mut high_z_flags = 0u64;
    let mut high_z_same_turn_fp = 0u64;
    let mut total_iters = 0u64;
    let mut fight_rows = Vec::new();

    for spec in &specs {
        let Some(mcr_path) = &spec.mcr else { continue };
        let Ok(fight) = load_fight(spec) else {
            continue;
        };
        let Ok(mcr_bytes) = fs::read(mcr_path) else {
            continue;
        };
        let Ok(replay) = mcr::decode(&mcr_bytes) else {
            continue;
        };
        let Ok(rec) = recorded::recorded_line(&fight.doc, &replay) else {
            continue;
        };
        let human_actions: Vec<Action> = rec
            .actions
            .iter()
            .filter_map(|a| Action::try_from(a.clone()).ok())
            .collect();

        // Pre-compute turn index for every human action so we can detect
        // same-turn commutative-order recommendations.
        let mut state = fight.root.clone();
        let mut know = DrawKnowledge::none();
        let mut events = Vec::new();
        let mut legal_buf = LegalActionBuffer::new();
        let mut step_turns = Vec::with_capacity(human_actions.len());
        {
            let mut s_tmp = fight.root.clone();
            let mut ev_tmp = Vec::new();
            for act in &human_actions {
                step_turns.push(s_tmp.turn);
                if let Ok(n) = engine::apply_action_into(&s_tmp, &fight.catalog, act, &mut ev_tmp) {
                    s_tmp = n;
                } else {
                    break;
                }
            }
        }
        if step_turns.len() != human_actions.len() {
            continue;
        }

        let mut f_steps = 0u64;
        let mut f_best_wr = 0.0f64;
        let mut f_fp = 0u64;
        let mut f_high_z = 0u64;
        let mut f_high_z_fp = 0u64;

        for (idx, &human_act) in human_actions.iter().enumerate() {
            let Ok(actions) = engine::legal_actions_checked(&state, &fight.catalog, &mut legal_buf)
            else {
                break;
            };
            if actions.len() > 1 {
                let mut params =
                    IsmctsParams::new(Information::Hidden, cli.max_iters, cli.seed ^ (idx as u64));
                params.threads = cli.threads;
                apply_search_cli(&mut params, cli, false);
                if let Some(hw) = cli.hallway_hp_weight
                    && spec.node_type.as_deref() == Some("monster")
                {
                    params.hp_reward_weight = hw;
                }
                if let Ok(res) = ismcts::search_with_policy(
                    &state,
                    &know,
                    &fight.catalog,
                    &params,
                    policy.as_ismcts(),
                    cli.budget_ms,
                ) && let Some(best) = res.root.first()
                {
                    total_steps += 1;
                    f_steps += 1;
                    total_iters += res.iterations;
                    best_win_rate_sum += best.win_rate;
                    f_best_wr += best.win_rate;
                    mean_val_sum += best.mean;
                    if best.action == human_act {
                        top1_agree += 1;
                        top2_agree += 1;
                    } else {
                        if res.root.get(1).is_some_and(|s| s.action == human_act) {
                            top2_agree += 1;
                        }
                        // Check if best.action was actually played later in the SAME turn!
                        let cur_turn = step_turns[idx];
                        let played_later_same_turn = (idx + 1..human_actions.len())
                            .take_while(|&j| step_turns[j] == cur_turn)
                            .any(|j| human_actions[j] == best.action);
                        if played_later_same_turn {
                            same_turn_order_fp += 1;
                            f_fp += 1;
                        }
                        if let Some(p_stat) = res.root.iter().find(|s| s.action == human_act) {
                            let dm = best.mean - p_stat.mean;
                            let se_b = best.ci95 / 1.96;
                            let se_p = p_stat.ci95 / 1.96;
                            let denom = (se_b * se_b + se_p * se_p).sqrt();
                            let z = if denom > 1e-12 { dm / denom } else { 0.0 };
                            if z >= 3.0 {
                                high_z_flags += 1;
                                f_high_z += 1;
                                if played_later_same_turn {
                                    high_z_same_turn_fp += 1;
                                    f_high_z_fp += 1;
                                }
                            }
                        }
                    }
                }
            }
            let Ok(next) =
                engine::apply_action_into(&state, &fight.catalog, &human_act, &mut events)
            else {
                break;
            };
            let Ok(nk) = hidden::observe_step(&fight.catalog, &state, &know, &next, &events) else {
                break;
            };
            state = next;
            know = nk;
        }
        fight_rows.push(json!({
            "id": spec.id,
            "encounter": spec.encounter,
            "steps": f_steps,
            "mean_best_win_rate_signal": f_best_wr / f_steps.max(1) as f64,
            "same_turn_order_fp": f_fp,
            "high_z_flags": f_high_z,
            "high_z_same_turn_fp": f_high_z_fp,
        }));
    }

    let report = json!({
        "policy": cli.policy,
        "budget_ms": cli.budget_ms,
        "max_iters": cli.max_iters,
        "total_steps": total_steps,
        "mean_iters_per_step": total_iters as f64 / total_steps.max(1) as f64,
        "mean_best_win_rate_signal": best_win_rate_sum / total_steps.max(1) as f64,
        "mean_best_value": mean_val_sum / total_steps.max(1) as f64,
        "human_top1_agree": top1_agree as f64 / total_steps.max(1) as f64,
        "human_top2_agree": top2_agree as f64 / total_steps.max(1) as f64,
        "same_turn_order_fp_rate": same_turn_order_fp as f64 / total_steps.max(1) as f64,
        "high_z_flags": high_z_flags,
        "high_z_same_turn_fp": high_z_same_turn_fp,
        "high_z_same_turn_fp_share": high_z_same_turn_fp as f64 / high_z_flags.max(1) as f64,
        "fights": fight_rows,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

// ============================================================================
// Binary Training Record Writer
// ============================================================================

struct PendingSample {
    source_kind: u8,
    enc_state: EncodedState,
    enc_actions: Vec<EncodedAction>,
    policy_targets: Vec<f32>,
    search_q: f32,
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

fn write_record_magic(
    w: &mut impl Write,
    magic: u32,
    sample: &PendingSample,
    outcome_reward: f32,
    outcome_won: f32,
    outcome_hp_frac: f32,
) -> std::io::Result<()> {
    if sample.enc_actions.is_empty() || sample.enc_actions.len() > 256 {
        return Ok(());
    }
    write_u32(w, magic)?;
    w.write_all(&[sample.source_kind])?;
    write_u16(w, sample.enc_actions.len() as u16)?;
    write_f32(w, outcome_reward)?;
    write_f32(w, outcome_won)?;
    write_f32(w, outcome_hp_frac)?;
    write_f32(w, sample.search_q)?;
    for &x in &sample.enc_state.dense {
        write_f32(w, x)?;
    }
    for list in [
        &sample.enc_state.hand_cards,
        &sample.enc_state.draw_cards,
        &sample.enc_state.discard_cards,
    ] {
        write_u16(w, list.len() as u16)?;
        for &id in list {
            write_u16(w, id)?;
        }
    }
    write_u16(w, sample.enc_state.player_powers.len() as u16)?;
    for &(id, amt) in &sample.enc_state.player_powers {
        write_u16(w, id)?;
        write_f32(w, amt)?;
    }
    write_u16(w, sample.enc_state.monster_kinds.len() as u16)?;
    for &id in &sample.enc_state.monster_kinds {
        write_u16(w, id)?;
    }
    write_u16(w, sample.enc_state.monster_powers.len() as u16)?;
    for &(id, amt) in &sample.enc_state.monster_powers {
        write_u16(w, id)?;
        write_f32(w, amt)?;
    }
    write_u16(w, sample.enc_state.relics.len() as u16)?;
    for &id in &sample.enc_state.relics {
        write_u16(w, id)?;
    }
    for (ea, &p) in sample.enc_actions.iter().zip(sample.policy_targets.iter()) {
        write_f32(w, p)?;
        write_i32(w, ea.card_id)?;
        write_i32(w, ea.select_card_id)?;
        write_i32(w, ea.potion_id)?;
        write_i32(w, ea.target_monster_kind)?;
        for &x in &ea.dense {
            write_f32(w, x)?;
        }
    }
    Ok(())
}

fn compute_terminal_targets(
    state: &HotState,
    initial_enemy_hp: i32,
    battleworn: BattlewornObjective,
) -> (f32, f32, f32) {
    let won = state.history.over && state.hp > 0 && state.monsters.iter().all(|m| m.hp <= 0);
    let hp_frac = if won {
        (f64::from(state.hp) / f64::from(state.max_hp.max(1))).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let reward = if battleworn.timed_out(state) {
        0.25 * hp_frac
    } else if won {
        0.5 + 0.5 * hp_frac
    } else {
        let rem_e: i32 = state.monsters.iter().map(|m| m.hp.max(0)).sum();
        -0.5 - 0.5 * (f64::from(rem_e) / f64::from(initial_enemy_hp.max(1))).clamp(0.0, 1.0)
    };
    (reward as f32, if won { 1.0 } else { 0.0 }, hp_frac as f32)
}

fn cmd_gen_bc(cli: &CliArgs) {
    let specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(&cli.manifest).expect("manifest")).expect("json");
    let out_path = cli.out.as_ref().expect("--out required");
    let writer = Arc::new(Mutex::new(BufWriter::new(
        File::create(out_path).expect("create out"),
    )));
    let next_idx = Mutex::new(0usize);
    let counts = Arc::new(Mutex::new((0u64, 0u64, 0u64, 0u64))); // (bc_samples, roll_samples, roll_wins, roll_losses)
    let heuristic = Arc::new(HeuristicPolicy::new(HeuristicConfig {
        rollout_temp: cli.rollout_temp.unwrap_or(0.65),
        ..HeuristicConfig::default()
    }));
    let workers = cli.workers.max(1).min(specs.len().max(1));

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let specs_ref = &specs;
            let next_ref = &next_idx;
            let writer_ref = Arc::clone(&writer);
            let counts_ref = Arc::clone(&counts);
            let heur_ref = Arc::clone(&heuristic);
            scope.spawn(move || {
                let mut legal_buf = LegalActionBuffer::new();
                let mut events = Vec::new();
                loop {
                    let idx = {
                        let mut g = next_ref.lock().unwrap();
                        if *g >= specs_ref.len() {
                            break;
                        }
                        let c = *g;
                        *g += 1;
                        c
                    };
                    let spec = &specs_ref[idx];
                    let Ok(fight) = load_fight(spec) else {
                        continue;
                    };
                    let summaries = CatalogSummary::build(&fight.catalog);
                    let init_enemy_hp = fight
                        .root
                        .monsters
                        .iter()
                        .map(|m| m.hp.max(0))
                        .sum::<i32>()
                        .max(1);
                    let bw = BattlewornObjective::of_root(&fight.root);

                    let mut local_records: Vec<(PendingSample, f32, f32, f32)> = Vec::new();
                    let mut local_bc = 0u64;
                    let mut local_roll = 0u64;
                    let mut local_rwins = 0u64;
                    let mut local_rlosses = 0u64;

                    // 1. Human BC trajectory from .mcr
                    if let Some(mcr_path) = &spec.mcr
                        && let Ok(bytes) = fs::read(mcr_path)
                        && let Ok(replay) = mcr::decode(&bytes)
                        && let Ok(rec) = recorded::recorded_line(&fight.doc, &replay)
                    {
                        let mut parsed_acts = Vec::with_capacity(rec.actions.len());
                        let mut human_used_potion = false;
                        let mut ok = true;
                        for act_v1 in &rec.actions {
                            let Ok(act) = Action::try_from(act_v1.clone()) else {
                                ok = false;
                                break;
                            };
                            if matches!(act, Action::UsePotion { .. }) {
                                human_used_potion = true;
                            }
                            parsed_acts.push(act);
                        }
                        let bc_holdback = if cli.holdback == "no-potions" {
                            if human_used_potion {
                                ok = false;
                            }
                            PotionHoldback::no_potions()
                        } else if cli.holdback == "site-mix" && !human_used_potion && idx % 2 == 1 {
                            PotionHoldback::no_potions()
                        } else {
                            PotionHoldback::unlimited()
                        };
                        let mut state = fight.root.clone();
                        let mut know = DrawKnowledge::none();
                        let mut traj = Vec::new();
                        if ok {
                            for act in &parsed_acts {
                                let Ok(actions) = engine::legal_actions_checked(
                                    &state,
                                    &fight.catalog,
                                    &mut legal_buf,
                                ) else {
                                    ok = false;
                                    break;
                                };
                                if actions.len() > 1
                                    && actions.len() <= 256
                                    && let Some(pos) = actions.iter().position(|a| a == act)
                                {
                                    let (es, eas) = if cli.v7 {
                                        encode_observation_v7_with_holdback(
                                            &state,
                                            &know,
                                            &fight.catalog,
                                            &summaries,
                                            actions,
                                            init_enemy_hp,
                                            bc_holdback,
                                            0,
                                        )
                                    } else {
                                        encode_observation_with_holdback(
                                            &state,
                                            &know,
                                            &fight.catalog,
                                            &summaries,
                                            actions,
                                            init_enemy_hp,
                                            bc_holdback,
                                            0,
                                        )
                                    };
                                    let mut pt = vec![0.0f32; actions.len()];
                                    pt[pos] = 1.0;
                                    traj.push(PendingSample {
                                        source_kind: 0,
                                        enc_state: es,
                                        enc_actions: eas,
                                        policy_targets: pt,
                                        search_q: 0.0,
                                    });
                                }
                                let Ok(next) = engine::apply_action_into(
                                    &state,
                                    &fight.catalog,
                                    act,
                                    &mut events,
                                ) else {
                                    ok = false;
                                    break;
                                };
                                let Ok(nk) = hidden::observe_step(
                                    &fight.catalog,
                                    &state,
                                    &know,
                                    &next,
                                    &events,
                                ) else {
                                    ok = false;
                                    break;
                                };
                                state = next;
                                know = nk;
                            }
                        }
                        if ok && state.history.over {
                            let (rew, won_f, hp_f) =
                                compute_terminal_targets(&state, init_enemy_hp, bw);
                            for mut s in traj {
                                s.search_q = rew;
                                local_records.push((s, rew, won_f, hp_f));
                                local_bc += 1;
                            }
                        }
                    }

                    // 2. Balanced heuristic playouts on freshly sampled hidden worlds (for value calibration!)
                    let mut rng = PolicyRng(cli.seed ^ (idx as u64).wrapping_mul(0x9e37_79b9));
                    for r in 0..cli.heuristic_rollouts {
                        let mut state =
                            hidden::sample_world(&fight.root, &DrawKnowledge::none(), &mut rng);
                        let mut know = DrawKnowledge::none();
                        let mut traj = Vec::new();
                        let mut steps = 0usize;
                        let mut ok = true;
                        while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 300
                        {
                            let Ok(actions) = engine::legal_actions_checked(
                                &state,
                                &fight.catalog,
                                &mut legal_buf,
                            ) else {
                                ok = false;
                                break;
                            };
                            if actions.is_empty() {
                                break;
                            }
                            let actions_vec = actions.to_vec();
                            let act = if actions_vec.len() == 1 {
                                actions_vec[0]
                            } else {
                                heur_ref.rollout_action(
                                    &state,
                                    &fight.catalog,
                                    &actions_vec,
                                    0.05,
                                    &mut rng,
                                )
                            };
                            // Subsample every 2nd non-forced step on heuristic rollouts to keep size compact
                            if actions_vec.len() > 1
                                && actions_vec.len() <= 256
                                && (steps + r as usize).is_multiple_of(2)
                                && let Some(pos) = actions_vec.iter().position(|a| *a == act)
                            {
                                let (es, eas) = encode_observation(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &summaries,
                                    &actions_vec,
                                    init_enemy_hp,
                                );
                                let mut pt = vec![0.0f32; actions_vec.len()];
                                pt[pos] = 1.0;
                                traj.push(PendingSample {
                                    source_kind: 1,
                                    enc_state: es,
                                    enc_actions: eas,
                                    policy_targets: pt,
                                    search_q: 0.0,
                                });
                            }
                            let Ok(next) = engine::apply_action_into(
                                &state,
                                &fight.catalog,
                                &act,
                                &mut events,
                            ) else {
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
                        if ok {
                            let (rew, won_f, hp_f) =
                                compute_terminal_targets(&state, init_enemy_hp, bw);
                            if won_f > 0.5 {
                                local_rwins += 1;
                            } else {
                                local_rlosses += 1;
                            }
                            for mut s in traj {
                                s.search_q = rew;
                                local_records.push((s, rew, won_f, hp_f));
                                local_roll += 1;
                            }
                        }
                    }

                    if !local_records.is_empty() {
                        let mut w = writer_ref.lock().unwrap();
                        let magic = if cli.v7 {
                            RECORD_MAGIC_V7
                        } else {
                            RECORD_MAGIC
                        };
                        for (s, rew, won_f, hp_f) in &local_records {
                            write_record_magic(&mut *w, magic, s, *rew, *won_f, *hp_f)
                                .expect("write");
                        }
                    }
                    let mut c = counts_ref.lock().unwrap();
                    c.0 += local_bc;
                    c.1 += local_roll;
                    c.2 += local_rwins;
                    c.3 += local_rlosses;
                }
            });
        }
    });

    writer.lock().unwrap().flush().unwrap();
    let c = *counts.lock().unwrap();
    println!(
        "{}",
        json!({
            "out": out_path,
            "bc_samples": c.0,
            "heuristic_rollout_samples": c.1,
            "heuristic_rollout_wins": c.2,
            "heuristic_rollout_losses": c.3,
        })
    );
}

/// Create a game-legal perturbed combat root from a real fight (`#4434`) to
/// multiply unique combat states without leaking synthetic illegal decks.
/// Perturbs player max_hp (±8), entry hp (35%..100% of max_hp), potion belt
/// (randomly drops 0..2 potions), and optionally upgrades 1–2 basic Strike/Defend
/// cards or removes 1 Strike/Defend in draw pile, then verifies `engine::admit`.
fn augment_loaded_fight(fight: &LoadedFight, rng: &mut PolicyRng) -> Option<(HotState, Catalog)> {
    let mut doc = fight.doc.clone();
    let orig_max_hp = doc
        .player
        .get("max_hp")
        .and_then(|v| v.as_i64())
        .unwrap_or(75);
    let delta_max = (rng.below(17) as i64) - 8; // [-8, +8]
    let new_max_hp = (orig_max_hp + delta_max).max(30);
    let min_hp = ((new_max_hp * 35) / 100).max(14).min(new_max_hp);
    let span = (new_max_hp - min_hp + 1).max(1) as usize;
    let new_hp = min_hp + (rng.below(span) as i64);
    doc.player.insert("max_hp".to_string(), json!(new_max_hp));
    doc.player.insert("hp".to_string(), json!(new_hp));

    // Randomly drop 1-2 potions on 35% of augmented roots to vary potion belt.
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

    // Light basic-card perturbation in draw pile (upgrade 1-2 Strike/Defend or remove 1).
    if let Some(draw) = doc.piles.get_mut("draw") {
        let r = rng.unit();
        if r < 0.45 {
            let mut upgraded = 0usize;
            let target_n = 1 + rng.below(2);
            for card in draw.iter_mut() {
                if upgraded >= target_n {
                    break;
                }
                if card.upgrade == 0
                    && (card.id.starts_with("STRIKE_") || card.id.starts_with("DEFEND_"))
                    && rng.unit() < 0.5
                {
                    card.upgrade = 1;
                    upgraded += 1;
                }
            }
        } else if r < 0.65
            && draw.len() > 8
            && let Some(pos) = draw
                .iter()
                .position(|c| c.id.starts_with("STRIKE_") || c.id.starts_with("DEFEND_"))
        {
            draw.remove(pos);
        }
    }

    let catalog = HotBoundary::catalog_from_canonical(&doc).ok()?;
    let root = HotBoundary::from_canonical(&doc, &catalog).ok()?;
    engine::admit(&doc, &root, &catalog).ok()?;
    Some((root, catalog))
}

fn cmd_gen_mcts(cli: &CliArgs) {
    let mut specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(&cli.manifest).expect("manifest")).expect("json");
    if let Some(ref filter) = cli.character_filter {
        let allowed: Vec<String> = filter
            .split(',')
            .map(|s| s.trim().to_ascii_uppercase())
            .collect();
        specs.retain(|s| {
            s.character
                .as_deref()
                .is_some_and(|c| allowed.iter().any(|a| a.eq_ignore_ascii_case(c)))
        });
    }
    if let Some(max) = cli.max_fights {
        specs.truncate(max);
    }
    let out_path = cli.out.as_ref().expect("--out required");
    let writer = Arc::new(Mutex::new(BufWriter::new(
        File::create(out_path).expect("create out"),
    )));
    let policy = Arc::new(build_policy(cli));

    let mut jobs: Vec<(usize, u64)> = Vec::new();
    for fi in 0..specs.len() {
        for wi in 0..cli.worlds {
            jobs.push((fi, wi));
        }
    }
    let next_job = Mutex::new(0usize);
    let stats = Arc::new(Mutex::new((0u64, 0u64, 0u64, 0u64))); // (samples, wins, losses, refused)
    let workers = cli.workers.max(1).min(jobs.len().max(1));
    let started = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let specs_ref = &specs;
            let jobs_ref = &jobs;
            let next_ref = &next_job;
            let writer_ref = Arc::clone(&writer);
            let stats_ref = Arc::clone(&stats);
            let pol_ref = Arc::clone(&policy);
            scope.spawn(move || {
                let mut legal_buf = LegalActionBuffer::new();
                let mut events = Vec::new();
                let worker_pol = pol_ref.for_worker();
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
                    let spec = &specs_ref[fi];
                    let Ok(fight) = load_fight(spec) else {
                        continue;
                    };
                    let mut rng = PolicyRng(
                        cli.seed
                            ^ (fi as u64).wrapping_mul(0x9e37_79b9)
                            ^ (wi + 1).wrapping_mul(0xbf58_476d),
                    );
                    let aug = if cli.augment_roots {
                        augment_loaded_fight(&fight, &mut rng)
                    } else {
                        None
                    };
                    let (root_ref, cat_ref) = match aug.as_ref() {
                        Some((r, c)) => (r, c),
                        None => (&fight.root, &fight.catalog),
                    };
                    let summaries = CatalogSummary::build(cat_ref);
                    let init_enemy_hp = root_ref
                        .monsters
                        .iter()
                        .map(|m| m.hp.max(0))
                        .sum::<i32>()
                        .max(1);
                    let bw = BattlewornObjective::of_root(root_ref);

                    let mut state =
                        hidden::sample_world(root_ref, &DrawKnowledge::none(), &mut rng);
                    let mut know = DrawKnowledge::none();
                    let max_drinks = episode_max_drinks(&cli.holdback, job_idx as u64);
                    let mut potions_used = 0u32;
                    let mut traj = Vec::new();
                    let mut steps = 0u64;
                    let mut ok = true;
                    let mut stall = StallGuard::new(&state);

                    while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 350 {
                        let stall_v = stall.check(&state);
                        if stall_v == StallVerdict::AbortLoss {
                            break;
                        }
                        let holdback = remaining_holdback(max_drinks, potions_used);
                        let actions_vec: Vec<Action> =
                            match engine::legal_actions_checked(&state, cat_ref, &mut legal_buf) {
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
                        } else {
                            let mut params = IsmctsParams::new(
                                Information::Hidden,
                                cli.max_iters,
                                rng.next_u64(),
                            );
                            params.threads = cli.threads;
                            params.holdback = holdback;
                            apply_search_cli(&mut params, cli, true);
                            let budget = if cli.min_iters > 0 {
                                SearchBudget::adaptive(
                                    cli.min_iters,
                                    cli.budget_ms,
                                    cli.hard_budget_ms
                                        .or_else(|| cli.budget_ms.map(|ms| ms.saturating_mul(4))),
                                )
                            } else {
                                SearchBudget::flat_millis(cli.budget_ms)
                            };
                            let Ok(res) = ismcts::search_with_policy_budget(
                                &state,
                                &know,
                                cat_ref,
                                &params,
                                worker_pol.as_ismcts(),
                                budget,
                            ) else {
                                ok = false;
                                break;
                            };
                            let total_v: u64 = res.root.iter().map(|s| s.visits).sum();
                            if total_v == 0 || res.recommended.is_none() {
                                ok = false;
                                break;
                            }
                            if actions_vec.len() <= 256 {
                                let (es, eas) = if cli.v7 {
                                    encode_observation_v7_with_holdback(
                                        &state,
                                        &know,
                                        cat_ref,
                                        &summaries,
                                        &actions_vec,
                                        init_enemy_hp,
                                        holdback,
                                        0,
                                    )
                                } else {
                                    encode_observation_with_holdback(
                                        &state,
                                        &know,
                                        cat_ref,
                                        &summaries,
                                        &actions_vec,
                                        init_enemy_hp,
                                        holdback,
                                        0,
                                    )
                                };
                                let mut pt = vec![0.0f32; actions_vec.len()];
                                if cli.target_q_beta > 0.0 {
                                    // Completed-Q improved-policy target (#4434):
                                    // w(a) = (visits_a / total_v) * exp(beta * (q_hat(a) - q_root))
                                    let q_root: f64 = res
                                        .root
                                        .iter()
                                        .map(|s| s.mean * (s.visits as f64))
                                        .sum::<f64>()
                                        / (total_v as f64);
                                    let k = cli.cq_shrink.max(4.0);
                                    let mut raw_w = vec![0.0f64; actions_vec.len()];
                                    let mut w_sum = 0.0f64;
                                    for st in &res.root {
                                        if let Some(pos) =
                                            actions_vec.iter().position(|a| *a == st.action)
                                        {
                                            let v_f = st.visits as f64;
                                            let q_hat = (v_f * st.mean + k * q_root) / (v_f + k);
                                            let w = (v_f / total_v as f64)
                                                * (cli.target_q_beta * (q_hat - q_root))
                                                    .clamp(-20.0, 20.0)
                                                    .exp();
                                            raw_w[pos] = w;
                                            w_sum += w;
                                        }
                                    }
                                    if w_sum > 0.0 {
                                        for (dst, &w) in pt.iter_mut().zip(raw_w.iter()) {
                                            *dst = (w / w_sum) as f32;
                                        }
                                    }
                                } else {
                                    for st in &res.root {
                                        if let Some(pos) =
                                            actions_vec.iter().position(|a| *a == st.action)
                                        {
                                            pt[pos] = (st.visits as f64 / total_v as f64) as f32;
                                        }
                                    }
                                }
                                // Use recommended action's mean (matches CompletedQ when active).
                                let rec = res.recommended.unwrap();
                                let root_q = res
                                    .root
                                    .iter()
                                    .find(|s| s.action == rec)
                                    .map_or(res.root[0].mean, |s| s.mean)
                                    as f32;
                                traj.push(PendingSample {
                                    source_kind: 2,
                                    enc_state: es,
                                    enc_actions: eas,
                                    policy_targets: pt,
                                    search_q: root_q,
                                });
                            }
                            // Optional temperature sampling on early turns for state diversity
                            if cli.explore_temp > 0.0 && state.turn <= 3 && res.root.len() > 1 {
                                let inv_t = 1.0 / cli.explore_temp;
                                let weights: Vec<f64> = res
                                    .root
                                    .iter()
                                    .map(|s| (s.visits as f64).powf(inv_t))
                                    .collect();
                                let sum: f64 = weights.iter().sum();
                                let mut r = rng.unit() * sum;
                                let mut picked = res.root[0].action;
                                for (s, &w) in res.root.iter().zip(weights.iter()) {
                                    r -= w;
                                    if r < 0.0 {
                                        picked = s.action;
                                        break;
                                    }
                                }
                                picked
                            } else {
                                res.recommended.unwrap()
                            }
                        };

                        if matches!(chosen_act, Action::UsePotion { .. }) {
                            potions_used += 1;
                        }
                        let Ok(next) =
                            engine::apply_action_into(&state, cat_ref, &chosen_act, &mut events)
                        else {
                            ok = false;
                            break;
                        };
                        let Ok(nk) = hidden::observe_step(cat_ref, &state, &know, &next, &events)
                        else {
                            ok = false;
                            break;
                        };
                        state = next;
                        know = nk;
                        steps += 1;
                    }

                    if ok {
                        let (rew, won_f, hp_f) =
                            compute_terminal_targets(&state, init_enemy_hp, bw);
                        if !traj.is_empty() {
                            let mut w = writer_ref.lock().unwrap();
                            let magic = if cli.v7 {
                                RECORD_MAGIC_V7
                            } else {
                                RECORD_MAGIC
                            };
                            for s in &traj {
                                write_record_magic(&mut *w, magic, s, rew, won_f, hp_f)
                                    .expect("write");
                            }
                        }
                        let mut st = stats_ref.lock().unwrap();
                        st.0 += traj.len() as u64;
                        if won_f > 0.5 {
                            st.1 += 1;
                        } else {
                            st.2 += 1;
                        }
                    } else {
                        stats_ref.lock().unwrap().3 += 1;
                    }
                }
            });
        }
    });

    writer.lock().unwrap().flush().unwrap();
    let st = *stats.lock().unwrap();
    println!(
        "{}",
        json!({
            "out": out_path,
            "policy": cli.policy,
            "samples": st.0,
            "wins": st.1,
            "losses": st.2,
            "refused": st.3,
            "seconds": started.elapsed().as_secs_f64(),
        })
    );
}

/// Fast GRPO (Group Relative Policy Optimization) on-policy rollout generator (#4434).
///
/// For each fight root in `--manifest`, samples one shared determinized world (CRN
/// within the group so reward differences isolate policy decisions from draw-order
/// luck!) and plays `G = --worlds` stochastic trajectories directly from the neural
/// policy head (no MCTS tree search). Writes standard `STS5` records with:
/// - `source_kind = 3` (GRPO on-policy rollout)
/// - `policy_targets[chosen_idx] = old_prob` (exact sampling probability, 0 elsewhere)
/// - `search_q = group_normalized_advantage` `((R_i - mean_G) / (std_G + 0.05)).clamp(-3, 3)`
fn cmd_gen_rl(cli: &CliArgs) {
    let mut specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(&cli.manifest).expect("manifest")).expect("json");
    if let Some(ref filter) = cli.character_filter {
        let allowed: Vec<String> = filter
            .split(',')
            .map(|s| s.trim().to_ascii_uppercase())
            .collect();
        specs.retain(|s| {
            s.character
                .as_deref()
                .is_some_and(|c| allowed.iter().any(|a| a.eq_ignore_ascii_case(c)))
        });
    }
    if let Some(max) = cli.max_fights {
        specs.truncate(max);
    }
    let out_path = cli.out.as_ref().expect("--out required");
    let writer = Arc::new(Mutex::new(BufWriter::new(
        File::create(out_path).expect("create out"),
    )));
    let policy = Arc::new(build_policy(cli));
    let group_size = cli.worlds.max(2) as usize;
    let next_fi = Mutex::new(0usize);
    // (samples, wins, losses, refused, nonzero_adv_groups, total_groups, reward_sum_x1000)
    let stats = Arc::new(Mutex::new((0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0.0f64)));
    let workers = cli.workers.max(1).min(specs.len().max(1));
    let started = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let specs_ref = &specs;
            let next_ref = &next_fi;
            let writer_ref = Arc::clone(&writer);
            let stats_ref = Arc::clone(&stats);
            let pol_ref = Arc::clone(&policy);
            scope.spawn(move || {
                let mut legal_buf = LegalActionBuffer::new();
                let mut events = Vec::new();
                loop {
                    let fi = {
                        let mut g = next_ref.lock().unwrap();
                        if *g >= specs_ref.len() {
                            break;
                        }
                        let c = *g;
                        *g += 1;
                        c
                    };
                    let spec = &specs_ref[fi];
                    let Ok(fight) = load_fight(spec) else {
                        continue;
                    };
                    let mut root_rng = PolicyRng(
                        cli.seed
                            ^ (fi as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                            ^ 0x243f_6a88_85a3_08d3,
                    );
                    let aug = if cli.augment_roots {
                        augment_loaded_fight(&fight, &mut root_rng)
                    } else {
                        None
                    };
                    let (root_ref, cat_ref) = match aug.as_ref() {
                        Some((r, c)) => (r, c),
                        None => (&fight.root, &fight.catalog),
                    };
                    let summaries = CatalogSummary::build(cat_ref);
                    let init_enemy_hp = root_ref
                        .monsters
                        .iter()
                        .map(|m| m.hp.max(0))
                        .sum::<i32>()
                        .max(1);
                    let bw = BattlewornObjective::of_root(root_ref);
                    // Shared determinized world + shared holdback across the GRPO group (CRN!).
                    let shared_world =
                        hidden::sample_world(root_ref, &DrawKnowledge::none(), &mut root_rng);
                    let max_drinks = episode_max_drinks(&cli.holdback, fi as u64 ^ cli.seed);

                    let mut group_trajs: Vec<(Vec<PendingSample>, f32, f32, f32)> =
                        Vec::with_capacity(group_size);
                    let mut refused_here = 0u64;

                    for gi in 0..group_size {
                        let mut rng = PolicyRng(
                            cli.seed
                                ^ (fi as u64).wrapping_mul(0x9e37_79b9)
                                ^ ((gi as u64) + 1).wrapping_mul(0xbf58_476d_1ce4_e5b9),
                        );
                        let mut state = shared_world.clone();
                        let mut know = DrawKnowledge::none();
                        let mut potions_used = 0u32;
                        let mut traj = Vec::new();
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
                            } else if actions_vec.len() > 48 {
                                actions_vec[rng.below(actions_vec.len())]
                            } else {
                                let Some(eval) = pol_ref.as_ismcts().evaluate_with_holdback(
                                    &state,
                                    &know,
                                    cat_ref,
                                    &actions_vec,
                                    init_enemy_hp,
                                    holdback,
                                    0,
                                ) else {
                                    ok = false;
                                    break;
                                };
                                // Sample from exact policy priors (with optional explore_temp)
                                let mut probs: Vec<f64> = eval
                                    .priors
                                    .iter()
                                    .map(|&p| f64::from(p.max(1e-8)))
                                    .collect();
                                if cli.explore_temp > 0.0 && (cli.explore_temp - 1.0).abs() > 1e-4 {
                                    let inv_t = 1.0 / cli.explore_temp;
                                    for p in &mut probs {
                                        *p = p.powf(inv_t);
                                    }
                                }
                                let psum: f64 = probs.iter().sum();
                                let mut r = rng.unit() * psum;
                                let mut pick_idx = probs.len() - 1;
                                for (idx, &p) in probs.iter().enumerate() {
                                    r -= p;
                                    if r < 0.0 {
                                        pick_idx = idx;
                                        break;
                                    }
                                }
                                let old_prob = (probs[pick_idx] / psum.max(1e-12)) as f32;
                                let (es, eas) = encode_observation_with_holdback(
                                    &state,
                                    &know,
                                    cat_ref,
                                    &summaries,
                                    &actions_vec,
                                    init_enemy_hp,
                                    holdback,
                                    0,
                                );
                                let mut pt = vec![0.0f32; actions_vec.len()];
                                pt[pick_idx] = old_prob;
                                traj.push(PendingSample {
                                    source_kind: 3,
                                    enc_state: es,
                                    enc_actions: eas,
                                    policy_targets: pt,
                                    search_q: 0.0, // filled with GRPO advantage after group finishes
                                });
                                actions_vec[pick_idx]
                            };

                            if matches!(chosen_act, Action::UsePotion { .. }) {
                                potions_used += 1;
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
                            let (rew, won_f, hp_f) =
                                compute_terminal_targets(&state, init_enemy_hp, bw);
                            group_trajs.push((traj, rew, won_f, hp_f));
                        } else {
                            refused_here += 1;
                        }
                    }

                    if group_trajs.is_empty() {
                        stats_ref.lock().unwrap().3 += refused_here;
                        continue;
                    }
                    let g_n = group_trajs.len() as f64;
                    let mean_r: f64 = group_trajs
                        .iter()
                        .map(|(_, r, _, _)| f64::from(*r))
                        .sum::<f64>()
                        / g_n;
                    let var_r: f64 = group_trajs
                        .iter()
                        .map(|(_, r, _, _)| {
                            let d = f64::from(*r) - mean_r;
                            d * d
                        })
                        .sum::<f64>()
                        / g_n;
                    let std_r = var_r.sqrt();
                    let nonzero_grp = u64::from(std_r > 1e-4);

                    let mut written = 0u64;
                    let mut wins_here = 0u64;
                    let mut losses_here = 0u64;
                    let mut rew_sum = 0.0f64;
                    {
                        let mut w = writer_ref.lock().unwrap();
                        for (mut traj, rew, won_f, hp_f) in group_trajs {
                            let adv = if std_r > 1e-4 {
                                ((f64::from(rew) - mean_r) / (std_r + 0.05)).clamp(-3.0, 3.0) as f32
                            } else {
                                0.0
                            };
                            let magic = if cli.v7 {
                                RECORD_MAGIC_V7
                            } else {
                                RECORD_MAGIC
                            };
                            for s in &mut traj {
                                s.search_q = adv;
                                write_record_magic(&mut *w, magic, s, rew, won_f, hp_f)
                                    .expect("write");
                                written += 1;
                            }
                            if won_f > 0.5 {
                                wins_here += 1;
                            } else {
                                losses_here += 1;
                            }
                            rew_sum += f64::from(rew);
                        }
                    }
                    let mut st = stats_ref.lock().unwrap();
                    st.0 += written;
                    st.1 += wins_here;
                    st.2 += losses_here;
                    st.3 += refused_here;
                    st.4 += nonzero_grp;
                    st.5 += 1;
                    st.6 += rew_sum;
                }
            });
        }
    });

    writer.lock().unwrap().flush().unwrap();
    let st = *stats.lock().unwrap();
    let total_eps = (st.1 + st.2).max(1) as f64;
    println!(
        "{}",
        json!({
            "out": out_path,
            "samples": st.0,
            "wins": st.1,
            "losses": st.2,
            "win_rate": st.1 as f64 / total_eps,
            "mean_reward": st.6 / total_eps,
            "refused": st.3,
            "nonzero_adv_groups": st.4,
            "total_groups": st.5,
            "seconds": started.elapsed().as_secs_f64(),
        })
    );
}

/// Distill a strong `ETW1` Entity Transformer teacher directly into `RECORD_MAGIC_V7` (`STS7`)
/// shards for fast inner-tree + `RolloutHead` student training (`v8`).
///
/// Plays hidden-information combat rollouts from the teacher (`--entity-weights`), emitting at
/// every non-forced decision:
/// - `enc_state` / `enc_actions`: exact `v7` (`120`-dim state / `48`-dim action) features
/// - `policy_targets`: teacher soft policy `softmax(logits / prior_temp)`
/// - `search_q`: teacher calibrated `v_ismcts`
/// - `outcome_reward`, `outcome_won`, `outcome_hp`: exact terminal combat outcomes
fn cmd_distill_v7(cli: &CliArgs) {
    let mut specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(&cli.manifest).expect("manifest")).expect("json");
    if let Some(ref filter) = cli.character_filter {
        let allowed: Vec<String> = filter
            .split(',')
            .map(|s| s.trim().to_ascii_uppercase())
            .collect();
        specs.retain(|s| {
            s.character
                .as_deref()
                .is_some_and(|c| allowed.iter().any(|a| a.eq_ignore_ascii_case(c)))
        });
    }
    if let Some(max) = cli.max_fights {
        specs.truncate(max);
    }
    let out_path = cli.out.as_ref().expect("--out required");
    let et_path = cli
        .entity_weights
        .as_ref()
        .expect("--entity-weights required for distill-v7");
    let et_bytes = fs::read(et_path).expect("entity weights readable");
    let et_w = Arc::new(
        EntityTransformerWeights::from_bytes_f32(&et_bytes).expect("valid ETW1 entity weights"),
    );
    let writer = Arc::new(Mutex::new(BufWriter::new(
        File::create(out_path).expect("create out"),
    )));
    let prior_temp = cli.prior_temp.unwrap_or(1.0).max(0.05);

    let mut jobs: Vec<(usize, u64)> = Vec::new();
    for fi in 0..specs.len() {
        for wi in 0..cli.worlds {
            jobs.push((fi, wi));
        }
    }
    let next_job = Mutex::new(0usize);
    let stats = Arc::new(Mutex::new((0u64, 0u64, 0u64, 0u64))); // (samples, wins, losses, refused)
    let workers = cli.workers.max(1).min(jobs.len().max(1));
    let started = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let specs_ref = &specs;
            let jobs_ref = &jobs;
            let next_ref = &next_job;
            let writer_ref = Arc::clone(&writer);
            let stats_ref = Arc::clone(&stats);
            let et_ref = Arc::clone(&et_w);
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
                    let spec = &specs_ref[fi];
                    let Ok(fight) = load_fight(spec) else {
                        continue;
                    };
                    let mut rng = PolicyRng(
                        cli.seed
                            ^ (fi as u64).wrapping_mul(0x9e37_79b9)
                            ^ (wi + 1).wrapping_mul(0xbf58_476d),
                    );
                    let aug = if cli.augment_roots {
                        augment_loaded_fight(&fight, &mut rng)
                    } else {
                        None
                    };
                    let (root_ref, cat_ref) = match aug.as_ref() {
                        Some((r, c)) => (r, c),
                        None => (&fight.root, &fight.catalog),
                    };
                    let summaries = CatalogSummary::build(cat_ref);
                    let init_enemy_hp = root_ref
                        .monsters
                        .iter()
                        .map(|m| m.hp.max(0))
                        .sum::<i32>()
                        .max(1);
                    let bw = BattlewornObjective::of_root(root_ref);

                    let mut state =
                        hidden::sample_world(root_ref, &DrawKnowledge::none(), &mut rng);
                    let mut know = DrawKnowledge::none();
                    let max_drinks = episode_max_drinks(&cli.holdback, job_idx as u64);
                    let mut potions_used = 0u32;
                    let mut traj = Vec::new();
                    let mut steps = 0u64;
                    let mut ok = true;
                    let mut stall = StallGuard::new(&state);

                    while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 350 {
                        let stall_v = stall.check(&state);
                        if stall_v == StallVerdict::AbortLoss {
                            break;
                        }
                        let holdback = remaining_holdback(max_drinks, potions_used);
                        let actions_vec: Vec<Action> =
                            match engine::legal_actions_checked(&state, cat_ref, &mut legal_buf) {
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
                        } else {
                            let n_cap = actions_vec.len().min(MAX_ACTIONS);
                            let eobs = encode_entity_observation(
                                &state,
                                &know,
                                cat_ref,
                                &summaries,
                                &actions_vec[..n_cap],
                                init_enemy_hp,
                                holdback,
                                0,
                            );
                            let (v_et, _w_logit, _hp_logit, logits) = et_ref.forward(&eobs);
                            // Soft teacher target distribution at prior_temp
                            let inv_pt = 1.0 / prior_temp;
                            let mut max_l = f64::NEG_INFINITY;
                            for &l in logits.iter().take(n_cap) {
                                if l > max_l {
                                    max_l = l;
                                }
                            }
                            let mut pt = vec![0.0f32; n_cap];
                            let mut sum_p = 0.0f64;
                            for (dst, &l) in pt.iter_mut().zip(logits.iter().take(n_cap)) {
                                let p = ((l - max_l) * inv_pt).clamp(-40.0, 0.0).exp();
                                *dst = p as f32;
                                sum_p += p;
                            }
                            if sum_p > 0.0 {
                                let inv_s = (1.0 / sum_p) as f32;
                                for p in &mut pt {
                                    *p *= inv_s;
                                }
                            }
                            if actions_vec.len() <= MAX_ACTIONS {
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
                                traj.push(PendingSample {
                                    source_kind: 2,
                                    enc_state: es,
                                    enc_actions: eas,
                                    policy_targets: pt,
                                    search_q: v_et as f32,
                                });
                            }
                            // Action execution: stochastic at explore_temp on early turns (and 0.35x later) for state diversity
                            let exec_temp = if cli.explore_temp > 0.0 {
                                if state.turn <= 3 {
                                    cli.explore_temp
                                } else {
                                    cli.explore_temp * 0.35
                                }
                            } else {
                                0.0
                            };
                            if exec_temp > 0.02 {
                                let inv_et = 1.0 / exec_temp;
                                let mut w_sum = 0.0f64;
                                let mut ws = Vec::with_capacity(n_cap);
                                for &l in logits.iter().take(n_cap) {
                                    let w = ((l - max_l) * inv_et).clamp(-40.0, 0.0).exp();
                                    ws.push(w);
                                    w_sum += w;
                                }
                                let mut r = rng.unit() * w_sum;
                                let mut picked_idx = 0usize;
                                for (idx, &w) in ws.iter().enumerate() {
                                    r -= w;
                                    if r <= 0.0 {
                                        picked_idx = idx;
                                        break;
                                    }
                                }
                                actions_vec[picked_idx]
                            } else {
                                let mut best_idx = 0usize;
                                let mut best_l = f64::NEG_INFINITY;
                                for (idx, &l) in logits.iter().take(n_cap).enumerate() {
                                    if l > best_l {
                                        best_l = l;
                                        best_idx = idx;
                                    }
                                }
                                actions_vec[best_idx]
                            }
                        };

                        if matches!(chosen_act, Action::UsePotion { .. }) {
                            potions_used += 1;
                        }
                        let Ok(next) =
                            engine::apply_action_into(&state, cat_ref, &chosen_act, &mut events)
                        else {
                            ok = false;
                            break;
                        };
                        let Ok(nk) = hidden::observe_step(cat_ref, &state, &know, &next, &events)
                        else {
                            ok = false;
                            break;
                        };
                        state = next;
                        know = nk;
                        steps += 1;
                    }

                    if ok {
                        let (rew, won_f, hp_f) =
                            compute_terminal_targets(&state, init_enemy_hp, bw);
                        if !traj.is_empty() {
                            let mut w = writer_ref.lock().unwrap();
                            for s in &traj {
                                write_record_magic(&mut *w, RECORD_MAGIC_V7, s, rew, won_f, hp_f)
                                    .expect("write");
                            }
                        }
                        let mut st = stats_ref.lock().unwrap();
                        st.0 += traj.len() as u64;
                        if won_f > 0.5 {
                            st.1 += 1;
                        } else {
                            st.2 += 1;
                        }
                    } else {
                        stats_ref.lock().unwrap().3 += 1;
                    }
                }
            });
        }
    });

    writer.lock().unwrap().flush().unwrap();
    let st = *stats.lock().unwrap();
    let total_eps = (st.1 + st.2).max(1) as f64;
    println!(
        "{}",
        json!({
            "out": out_path,
            "entity_weights": et_path,
            "samples": st.0,
            "wins": st.1,
            "losses": st.2,
            "win_rate": st.1 as f64 / total_eps,
            "refused": st.3,
            "seconds": started.elapsed().as_secs_f64(),
        })
    );
}

fn main() {
    let cli = parse_args();
    match cli.subcmd.as_str() {
        "eval" => cmd_eval(&cli),
        "scan-signal" => cmd_scan_signal(&cli),
        "gen-bc" => cmd_gen_bc(&cli),
        "gen-mcts" => cmd_gen_mcts(&cli),
        "gen-rl" => cmd_gen_rl(&cli),
        "distill-v7" => cmd_distill_v7(&cli),
        other => {
            eprintln!("unknown subcommand: {other}");
            std::process::exit(2);
        }
    }
}

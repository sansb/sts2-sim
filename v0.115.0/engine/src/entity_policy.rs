//! Strictly observation-only Entity Token encoder and compact Entity Transformer
//! policy+value inference for hidden-information STS2 combat ISMCTS (#4540 Track 2, #4435).
//!
//! # Hidden-information contract
//!
//! [`encode_entity_observation`] reads ONLY player-visible state (`hand`,
//! `discard`, `exhaust`, `play`, draw-pile **multiset** plus [`DrawKnowledge`]
//! known top/bottom cards, player vitals/powers/orbs/stars/potions/relics,
//! per-monster HP/block/intents/powers, and legal actions). It never reads hidden
//! draw-pile order or any RNG stream word. Draw/discard unique tokens and pooled
//! bags are sorted canonically so any permutation of unknown draw-pile cards
//! yields bit-exact identical [`EntityObs`] and [`NodeEvaluation`].

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::catalog::{CardSpec, Catalog};
use crate::engine::{self, Action, SelectionAnswer};
use crate::hidden::{DrawKnowledge, PolicyRng};
use crate::hot::{HotCard, HotState, PileId};
use crate::ids::{CardId, EnchantmentId, MonsterKind, PotionId, PowerId, RelicId};
use crate::ismcts::PotionHoldback;
use crate::ismcts_policy::{
    ACTION_DENSE_DIM, CardSummary, CatalogSummary, HeuristicPolicy, IsmctsPolicy, NeuralPolicy,
    NeuralWeights, NodeEvaluation, ROLLOUT_CTX_DIM, RolloutHead, STATE_DENSE_DIM, action_sort_key,
    encode_observation_v7_with_holdback,
};

pub const ETW_MAGIC: u32 = 0x3157_5445; // "ETW1" LE
pub const ETW2_MAGIC: u32 = 0x3257_5445; // "ETW2" LE

pub const GLOBAL_DENSE_DIM_V1: usize = 128;
pub const GLOBAL_DENSE_DIM: usize = 160;
pub const TOK_DENSE_DIM: usize = 32;
pub const MAX_TOKENS_V1: usize = 48;
pub const MAX_TOKENS: usize = 56;
pub const TOK_TYPES_V1: usize = 9;
pub const TOK_TYPES: usize = 11;
pub const MAX_HAND_TOKS: usize = 10;
pub const MAX_MONSTER_TOKS: usize = 6;
pub const MAX_DRAW_UNIQ_TOKS: usize = 10;
pub const MAX_DISC_UNIQ_TOKS: usize = 6;
pub const MAX_RELIC_TOKS_V1: usize = 8;
pub const MAX_RELIC_TOKS: usize = 11;
pub const MAX_POTION_TOKS: usize = 5;
pub const MAX_EXH_UNIQ_TOKS: usize = 4;
pub const MAX_ACTIONS: usize = 64;
pub const MAX_PLAYER_POWS: usize = 16;
pub const MAX_MON_POWS: usize = 8;
pub const MAX_GLOBAL_RELICS: usize = 24;
pub const MAX_BAG_CARDS: usize = 40;
/// Default number of categorical remaining-HP histogram bins in `ETW2` (HL-Gauss cross-entropy).
pub const DEFAULT_HIST_BINS: usize = 41;
pub const MAX_HIST_BINS: usize = 128;

pub const HAND_TOK_OFFSET: usize = 1;
pub const MONSTER_TOK_OFFSET: usize = 11;
pub const DRAW_UNIQ_TOK_OFFSET: usize = 17;
pub const DRAW_SUM_TOK_IDX: usize = 27;
pub const DISC_UNIQ_TOK_OFFSET: usize = 28;
pub const DISC_SUM_TOK_IDX: usize = 34;
pub const RELIC_TOK_OFFSET: usize = 35;
pub const POTION_TOK_OFFSET: usize = 46;
pub const EXH_UNIQ_TOK_OFFSET: usize = 51;
pub const EXH_SUM_TOK_IDX: usize = 55;

pub const E_CARD_DIM: usize = 64;
pub const E_POWER_DIM: usize = 48;
pub const E_MONSTER_DIM: usize = 48;
pub const E_RELIC_DIM: usize = 48;
pub const E_POTION_DIM: usize = 32;
pub const E_ENCHANT_DIM: usize = 16;

pub const GLOB_IN_DIM_V1: usize =
    GLOBAL_DENSE_DIM_V1 + E_POWER_DIM + E_RELIC_DIM + E_CARD_DIM + E_CARD_DIM; // 352
pub const GLOB_IN_DIM: usize =
    GLOBAL_DENSE_DIM + E_POWER_DIM + E_RELIC_DIM + E_CARD_DIM + E_CARD_DIM + E_CARD_DIM; // 448
pub const CARD_IN_DIM: usize = TOK_DENSE_DIM + E_CARD_DIM + E_ENCHANT_DIM; // 112
pub const MON_IN_DIM: usize = TOK_DENSE_DIM + E_MONSTER_DIM + E_POWER_DIM; // 128
pub const PILE_IN_DIM: usize = TOK_DENSE_DIM + E_CARD_DIM; // 96
pub const REL_IN_DIM: usize = TOK_DENSE_DIM + E_RELIC_DIM; // 80
pub const POT_IN_DIM: usize = TOK_DENSE_DIM + E_POTION_DIM; // 64
pub const ACT_IN_DIM: usize =
    ACTION_DENSE_DIM + E_CARD_DIM + E_CARD_DIM + E_POTION_DIM + E_MONSTER_DIM; // 256

/// Empirically calibrated act death penalties in HP-equivalent units (`hp_value.rs`).
pub const DEFAULT_DEATH_PENALTIES: [f32; 3] = [42.0, 72.0, 164.0];
/// Act-calibrated Max HP weights (`hp_value.rs`).
pub const MAX_HP_ACT_WEIGHTS: [f32; 3] = [1.5, 1.0, 0.6];
/// Micro per-completed-card-play HP tie-breaker (`0.5 / 9 / 10 ~= 0.00556 HP`, `hp_value.rs`).
pub const CARD_PLAY_HP_COST: f64 = 0.5 / 9.0 / 10.0;
/// Held Regen Potion HP-equivalent value (`15.0 - 0.5 = 14.5 HP`, `hp_value.rs`).
pub const REGEN_POTION_HP: f32 = 14.5;
/// Insurance probability multiplier for Fairy / Lizard Tail revive pricing (`hp_value.rs`).
pub const REVIVE_NEED_PROBABILITY: f32 = 0.30;
/// Defeat forfeit HP offset added to death penalty for revive insurance (`hp_value.rs`).
pub const DEFEAT_FORFEIT_HP: f32 = 15.0;

/// Fixed-layout strictly observable combat state + legal-action pointers (`ET02`).
/// Shared verbatim between Rust single-state inference and vectorized `mmap` RL.
#[repr(C)]
#[derive(Clone, Debug)]
pub struct EntityObs {
    pub global_dense: [f32; GLOBAL_DENSE_DIM],
    pub pp_ids: [i16; MAX_PLAYER_POWS],
    pub pp_ws: [f32; MAX_PLAYER_POWS],
    pub glob_rel_ids: [i16; MAX_GLOBAL_RELICS],
    pub glob_draw_ids: [i16; MAX_BAG_CARDS],
    pub glob_disc_ids: [i16; MAX_BAG_CARDS],
    pub glob_exh_ids: [i16; MAX_BAG_CARDS],

    pub tok_mask: [u8; MAX_TOKENS],
    pub tok_type: [u8; MAX_TOKENS],
    pub tok_id: [i16; MAX_TOKENS],
    pub tok_aux: [i16; MAX_TOKENS],
    pub tok_dense: [[f32; TOK_DENSE_DIM]; MAX_TOKENS],

    pub mon_pow_ids: [[i16; MAX_MON_POWS]; MAX_MONSTER_TOKS],
    pub mon_pow_ws: [[f32; MAX_MON_POWS]; MAX_MONSTER_TOKS],

    pub n_act: u16,
    pub _pad0: u16,
    pub act_dense: [[f32; ACTION_DENSE_DIM]; MAX_ACTIONS],
    pub act_ids: [[i16; 4]; MAX_ACTIONS], // [card_id, sel_card_id, potion_id, tgt_mon_kind]
    pub act_ptrs: [[i8; 4]; MAX_ACTIONS], // [ptr_hand, ptr_mon, ptr_pot, ptr_sel] in 0..MAX_TOKENS or -1
}

const _: () = assert!(std::mem::size_of::<EntityObs>() == 21_876);

impl Default for EntityObs {
    fn default() -> Self {
        Self {
            global_dense: [0.0; GLOBAL_DENSE_DIM],
            pp_ids: [-1; MAX_PLAYER_POWS],
            pp_ws: [0.0; MAX_PLAYER_POWS],
            glob_rel_ids: [-1; MAX_GLOBAL_RELICS],
            glob_draw_ids: [-1; MAX_BAG_CARDS],
            glob_disc_ids: [-1; MAX_BAG_CARDS],
            glob_exh_ids: [-1; MAX_BAG_CARDS],
            tok_mask: [0; MAX_TOKENS],
            tok_type: [0; MAX_TOKENS],
            tok_id: [-1; MAX_TOKENS],
            tok_aux: [-1; MAX_TOKENS],
            tok_dense: [[0.0; TOK_DENSE_DIM]; MAX_TOKENS],
            mon_pow_ids: [[-1; MAX_MON_POWS]; MAX_MONSTER_TOKS],
            mon_pow_ws: [[0.0; MAX_MON_POWS]; MAX_MONSTER_TOKS],
            n_act: 0,
            _pad0: 0,
            act_dense: [[0.0; ACTION_DENSE_DIM]; MAX_ACTIONS],
            act_ids: [[-1; 4]; MAX_ACTIONS],
            act_ptrs: [[-1; 4]; MAX_ACTIONS],
        }
    }
}

/// Median shop price in gold for a potion based on native `CHARACTER_POTION_POOL_ROWS` rarity
/// (`1` = Common `50g`, `2` = Uncommon `75g`, `3` = Rare `100g`).
#[must_use]
pub fn potion_base_shop_price(pid: PotionId) -> f32 {
    for &(_, rows) in &crate::content_tables::CHARACTER_POTION_POOL_ROWS {
        for &(id, rarity, _) in rows {
            if id == pid {
                return match rarity {
                    1 => 50.0,
                    2 => 75.0,
                    3 => 100.0,
                    _ => 75.0,
                };
            }
        }
    }
    match pid {
        PotionId::Ambergris => 100.0,
        PotionId::FoulPotion | PotionId::PotionShapedRock => 25.0,
        _ => 75.0,
    }
}

/// Per-potion HP-equivalent value (`hp_value.rs` parity):
/// - Final combat zeroes all future potion / revive insurance value (`0.0`).
/// - Blood Potion: at least its full heal (`20%` of `max_hp`).
/// - Ambergris: full heal plus rare potion shop price (`10.0 HP`) for its extra turn.
/// - Regen Potion: `14.5 HP` (`15 - 0.5`).
/// - Fairy in a Bottle: revive HP (`30%` `max_hp`) plus compounding revive insurance.
/// - Default: `median_shop_price * 0.1 HP/gold` (`5.0` / `7.5` / `10.0 HP`).
#[must_use]
pub fn potion_hp_value(
    pid: PotionId,
    max_hp: i32,
    death_penalty_hp: f32,
    is_final_combat: bool,
    revive_rank: u32,
) -> f32 {
    if is_final_combat {
        return 0.0;
    }
    let mhp = max_hp.max(1) as f32;
    let base = potion_base_shop_price(pid) * 0.1;
    match pid {
        PotionId::BloodPotion => base.max((0.20 * mhp).max(1.0)),
        PotionId::Ambergris => (0.25 * mhp).max(10.0) + 10.0,
        PotionId::RegenPotion => REGEN_POTION_HP,
        PotionId::FairyInABottle => {
            let revive_hp = (0.30 * mhp).max(1.0);
            let prob = REVIVE_NEED_PROBABILITY.powi((revive_rank.min(6) as i32) + 1);
            revive_hp + prob * (death_penalty_hp.max(10.0) + DEFEAT_FORFEIT_HP)
        }
        _ => base,
    }
}

/// Smooth win-probability-gated Boss HP weight (`ismcts-combat-policy-experiments.md` §18.4):
/// stays conservative (`<= 0.45`) on lethal Bosses (`wp <= 0.70`) and ramps smoothly toward
/// `0.75` only on safely-won Bosses (`wp >= 0.92`).
#[must_use]
pub fn win_prob_gated_boss_hp_weight(base_s: f64, win_prob: f64) -> f64 {
    let low = base_s.clamp(0.20, 0.45);
    let high = 0.75f64.max(base_s.min(0.85));
    let t = ((win_prob - 0.70) / 0.22).clamp(0.0, 1.0);
    let smooth = t * t * (3.0 - 2.0 * t);
    low + (high - low) * smooth
}

/// Infer `(act_index, room_tier)` from player-visible monster kinds (`0=Act1, 1=Act2, 2=Act3`;
/// `0=normal, 1=elite, 2=boss`). Used when caller does not supply explicit run metadata (e.g. WASM).
#[must_use]
pub fn infer_act_and_tier_from_monsters(state: &HotState) -> (i8, u8) {
    let mut act = -1i8;
    let mut tier = 0u8;
    for m in state.monsters.iter() {
        let (ma, mt) = match m.kind {
            // Act 1 Bosses
            MonsterKind::CeremonialBeast
            | MonsterKind::LagavulinMatriarch
            | MonsterKind::SoulFysh
            | MonsterKind::Vantom
            | MonsterKind::WaterfallGiant
            | MonsterKind::KinPriest
            | MonsterKind::KinFollower => (0, 2),
            // Act 2 Bosses
            MonsterKind::Crusher
            | MonsterKind::Rocket
            | MonsterKind::KnowledgeDemon
            | MonsterKind::TheInsatiable => (1, 2),
            // Act 3 Bosses
            MonsterKind::Aeonglass | MonsterKind::Queen | MonsterKind::TestSubject => (2, 2),
            // Act 1 Elites
            MonsterKind::Byrdonis
            | MonsterKind::PhrogParasite
            | MonsterKind::Wriggler
            | MonsterKind::SkulkingColony => (0, 1),
            // Act 2 Elites
            MonsterKind::BygoneEffigy
            | MonsterKind::DecimillipedeSegment
            | MonsterKind::Entomancer
            | MonsterKind::InfestedPrism
            | MonsterKind::PhantasmalGardener
            | MonsterKind::TerrorEel => (1, 1),
            // Act 3 Elites
            MonsterKind::MechaKnight | MonsterKind::SoulNexus => (2, 1),
            // Act 1 Normals
            MonsterKind::ShrinkerBeetle
            | MonsterKind::FuzzyWurmCrawler
            | MonsterKind::Nibbit
            | MonsterKind::LeafSlimeM
            | MonsterKind::LeafSlimeS
            | MonsterKind::TwigSlimeM
            | MonsterKind::TwigSlimeS
            | MonsterKind::Toadpole
            | MonsterKind::CorpseSlug
            | MonsterKind::Mawler
            | MonsterKind::Seapunk
            | MonsterKind::SewerClam
            | MonsterKind::FrogKnight
            | MonsterKind::SpinyToad
            | MonsterKind::SnappingJaxfruit
            | MonsterKind::Flyconid
            | MonsterKind::Fogmog
            | MonsterKind::FossilStalker
            | MonsterKind::LivingFog
            | MonsterKind::VineShambler
            | MonsterKind::GremlinMerc
            | MonsterKind::FatGremlin
            | MonsterKind::SneakyGremlin
            | MonsterKind::AssassinRubyRaider
            | MonsterKind::AxeRubyRaider
            | MonsterKind::BruteRubyRaider
            | MonsterKind::CrossbowRubyRaider
            | MonsterKind::TrackerRubyRaider
            | MonsterKind::BattleFriendV1 => (0, 0),
            // Act 2 Normals
            MonsterKind::Tunneler
            | MonsterKind::SlumberingBeetle
            | MonsterKind::BowlbugEgg
            | MonsterKind::BowlbugNectar
            | MonsterKind::BowlbugRock
            | MonsterKind::BowlbugSilk
            | MonsterKind::DevotedSculptor
            | MonsterKind::TheObscura
            | MonsterKind::TheLost
            | MonsterKind::TheForgotten
            | MonsterKind::Ovicopter
            | MonsterKind::Chomper
            | MonsterKind::Exoskeleton
            | MonsterKind::HunterKiller
            | MonsterKind::LouseProgenitor
            | MonsterKind::Myte
            | MonsterKind::SlitheringStrangler
            | MonsterKind::SludgeSpinner
            | MonsterKind::SlimedBerserker
            | MonsterKind::ThievingHopper
            | MonsterKind::TorchHeadAmalgam
            | MonsterKind::ToughEgg
            | MonsterKind::TwoTailedRat
            | MonsterKind::HauntedShip
            | MonsterKind::CalcifiedCultist
            | MonsterKind::DampCultist
            | MonsterKind::BattleFriendV2
            | MonsterKind::FakeMerchantMonster => (1, 0),
            // Act 3 Normals
            MonsterKind::Axebot
            | MonsterKind::CubexConstruct
            | MonsterKind::Fabricator
            | MonsterKind::Guardbot
            | MonsterKind::Noisebot
            | MonsterKind::PunchConstruct
            | MonsterKind::Stabbot
            | MonsterKind::TurretOperator
            | MonsterKind::Zapbot
            | MonsterKind::FlailKnight
            | MonsterKind::MagiKnight
            | MonsterKind::MysteriousKnight
            | MonsterKind::SpectralKnight
            | MonsterKind::ScrollOfBiting
            | MonsterKind::OwlMagistrate
            | MonsterKind::Parafright
            | MonsterKind::GlobeHead
            | MonsterKind::EyeWithTeeth
            | MonsterKind::GasBomb
            | MonsterKind::Inklet
            | MonsterKind::LivingShield
            | MonsterKind::BattleFriendV3 => (2, 0),
        };
        if mt > tier {
            tier = mt;
        }
        if ma >= 0 && act < 0 {
            act = ma;
        }
    }
    (act, tier)
}

/// Valuation conditioning parameters fed identically into `EntityObs` and reward/search backups.
#[derive(Clone, Debug)]
pub struct ValuationContext {
    pub death_penalty_hp: f32,
    pub act_index: i8,
    pub room_tier: u8,
    pub is_final_combat: bool,
    pub potion_hp_costs: [f32; MAX_POTION_TOKS],
    pub has_valuation: bool,
    pub is_turn0_predraw: bool,
}

impl Default for ValuationContext {
    fn default() -> Self {
        Self {
            death_penalty_hp: DEFAULT_DEATH_PENALTIES[1],
            act_index: -1,
            room_tier: 0,
            is_final_combat: false,
            potion_hp_costs: [0.0; MAX_POTION_TOKS],
            has_valuation: false,
            is_turn0_predraw: false,
        }
    }
}

impl ValuationContext {
    /// Build a complete `ValuationContext` from visible state + optional explicit hints/overrides.
    #[must_use]
    pub fn infer_from_state(
        state: &HotState,
        catalog: &Catalog,
        potion_hp_costs_override: &[f32],
        act_hint: Option<i8>,
        room_tier_hint: Option<u8>,
        is_final_hint: Option<bool>,
    ) -> Self {
        let (inf_act, inf_tier) = infer_act_and_tier_from_monsters(state);
        let floor_act = state.fanouts.total_floor().map(|f| {
            if f <= 16 {
                0i8
            } else if f <= 32 {
                1i8
            } else {
                2i8
            }
        });
        let act_index = act_hint
            .filter(|&a| (0..=2).contains(&a))
            .or(floor_act)
            .unwrap_or(inf_act);
        let room_tier = room_tier_hint.unwrap_or(inf_tier).min(2);
        let act_clamped = act_index.clamp(0, 2) as usize;
        let death_penalty_hp = DEFAULT_DEATH_PENALTIES[act_clamped];
        let is_final_combat = is_final_hint.unwrap_or_else(|| {
            if room_tier == 2 && act_index >= 2 {
                if let Some(f) = state.fanouts.total_floor() {
                    if catalog.ascension() >= 10 {
                        f >= 48
                    } else {
                        true
                    }
                } else {
                    catalog.ascension() < 10
                }
            } else {
                false
            }
        });
        let has_valuation =
            act_index >= 0 || room_tier_hint.is_some() || !potion_hp_costs_override.is_empty();

        let mut potion_hp_costs = [0.0f32; MAX_POTION_TOKS];
        let belt = state.fanouts.potion_slots();
        let mut fairy_rank =
            u32::from(state.fanouts.lizard_tail_owned() && !state.fanouts.lizard_tail_used());
        let mut pot_tok_i = 0usize;
        for (si, opt_pid) in belt.iter().enumerate() {
            let Some(&pid) = opt_pid.as_ref() else {
                continue;
            };
            if pot_tok_i >= MAX_POTION_TOKS {
                break;
            }
            let cost = if si < potion_hp_costs_override.len() && potion_hp_costs_override[si] >= 0.0
            {
                if is_final_combat {
                    0.0
                } else {
                    potion_hp_costs_override[si]
                }
            } else {
                let c = potion_hp_value(
                    pid,
                    state.max_hp,
                    death_penalty_hp,
                    is_final_combat,
                    fairy_rank,
                );
                if pid == PotionId::FairyInABottle {
                    fairy_rank += 1;
                }
                c
            };
            potion_hp_costs[pot_tok_i] = cost;
            pot_tok_i += 1;
        }

        Self {
            death_penalty_hp,
            act_index,
            room_tier,
            is_final_combat,
            potion_hp_costs,
            has_valuation,
            is_turn0_predraw: false,
        }
    }
}

/// Compute per-belt-slot HP-equivalent potion costs (`hp_value.rs` parity) for a combat root.
/// Empty slots get `0.0`; all slots get `0.0` on `val.is_final_combat`.
#[must_use]
pub fn compute_root_potion_slot_costs(root: &HotState, val: &ValuationContext) -> Vec<f32> {
    let belt = root.fanouts.potion_slots();
    let mut costs = vec![0.0f32; belt.len()];
    let mut fairy_rank =
        u32::from(root.fanouts.lizard_tail_owned() && !root.fanouts.lizard_tail_used());
    for (si, opt_pid) in belt.iter().enumerate() {
        let Some(&pid) = opt_pid.as_ref() else {
            continue;
        };
        costs[si] = potion_hp_value(
            pid,
            root.max_hp,
            val.death_penalty_hp,
            val.is_final_combat,
            fairy_rank,
        );
        if pid == PotionId::FairyInABottle {
            fairy_rank += 1;
        }
    }
    costs
}

/// Compute HP-equivalent cost of consumed revives (Lizard Tail + Fairy in a Bottle,
/// compounding down by `REVIVE_NEED_PROBABILITY` per revive ahead).
/// On `val.is_final_combat`, future insurance premiums drop to `0.0` (only the spent
/// revive HP itself was already reflected in remaining combat HP).
#[must_use]
pub fn compute_revive_hp_cost(root: &HotState, revives_used: u32, val: &ValuationContext) -> f64 {
    if revives_used == 0 || val.is_final_combat {
        return 0.0;
    }
    let mut revives: Vec<f64> = Vec::new();
    // Lizard Tail fires before Fairy in a Bottle in STS2.
    if root.fanouts.lizard_tail_owned() && !root.fanouts.lizard_tail_used() {
        let rev_hp = 0.50 * f64::from(root.max_hp.max(1));
        let ins = f64::from(REVIVE_NEED_PROBABILITY)
            * (f64::from(val.death_penalty_hp) + f64::from(DEFEAT_FORFEIT_HP));
        revives.push(rev_hp + ins);
    }
    let mut fairy_rank = revives.len() as u32;
    for opt_pid in root.fanouts.potion_slots() {
        if *opt_pid == Some(PotionId::FairyInABottle) {
            let cost = f64::from(potion_hp_value(
                PotionId::FairyInABottle,
                root.max_hp,
                val.death_penalty_hp,
                false,
                fairy_rank,
            ));
            revives.push(cost);
            fairy_rank += 1;
        }
    }
    let mut total = 0.0f64;
    for idx in 0..(revives_used as usize) {
        if let Some(&c) = revives.get(idx) {
            total += c;
        } else {
            total += 0.30 * f64::from(root.max_hp.max(1));
        }
    }
    total
}

/// Compute HP-equivalent persistent run-resource delta between combat `root` and `terminal`
/// (`hp_value.rs` parity):
/// - Max HP delta * `MAX_HP_ACT_WEIGHTS[act]`
/// - Gold delta * `0.1 HP/gold`
/// - Persistent relic counter setup deltas (Nunchaku, Pen Nib, Happy Flower, Pendulum,
///   Pollinous Core, Joss Paper)
/// - Permanent card growth deltas (`0.5 HP`/block on Genetic Algorithm & Goopy;
///   `0.2 HP`/damage on The Scythe)
///
/// Returns `0.0` on `val.is_final_combat` (final-combat override).
#[must_use]
pub fn compute_persistent_hp_delta(
    root: &HotState,
    terminal: &HotState,
    catalog: &Catalog,
    val: &ValuationContext,
) -> f64 {
    if val.is_final_combat {
        return 0.0;
    }
    let act_clamped = val.act_index.clamp(0, 2) as usize;
    let mut delta = 0.0f64;

    // 1. Max HP delta
    let d_max_hp = terminal.max_hp - root.max_hp;
    if d_max_hp != 0 {
        delta += f64::from(d_max_hp) * f64::from(MAX_HP_ACT_WEIGHTS[act_clamped]);
    }

    // 2. Gold delta (0.1 HP/gold)
    let d_gold = terminal.gold - root.gold;
    if d_gold != 0 {
        delta += f64::from(d_gold) * 0.1;
    }

    // 3. Persistent relic counter deltas
    for &rid in catalog.hooks().relics() {
        match rid {
            RelicId::RelicNunchaku => {
                delta += f64::from(i32::from(terminal.nunchaku()) - i32::from(root.nunchaku()))
                    * (0.5 / 9.0);
            }
            RelicId::RelicPenNib => {
                delta += f64::from(
                    i32::from(terminal.fanouts.pen_nib()) - i32::from(root.fanouts.pen_nib()),
                ) * (1.0 / 9.0);
            }
            RelicId::RelicHappyFlower => {
                delta += f64::from(terminal.flower().max(0) - root.flower().max(0)) * (0.6 / 2.0);
            }
            RelicId::RelicPendulum => {
                delta +=
                    f64::from(terminal.pendulum().max(0) - root.pendulum().max(0)) * (0.5 / 2.0);
            }
            RelicId::RelicPollinousCore => {
                delta += f64::from(terminal.pollinous_core().max(0) - root.pollinous_core().max(0))
                    * (0.5 / 3.0);
            }
            RelicId::RelicJossPaper => {
                delta += f64::from(
                    terminal.fanouts.joss_paper_cards_exhausted().max(0)
                        - root.fanouts.joss_paper_cards_exhausted().max(0),
                ) * (0.4 / 4.0);
            }
            _ => {}
        }
    }

    // 4. Permanent card growth deltas (linked deck cards only)
    for &(uid, _) in terminal.card_states.goopy_deck_links() {
        let t_amt = terminal
            .card_states
            .get_ref(uid)
            .and_then(|c| c.enchantment_state.get())
            .unwrap_or(0);
        let r_amt = root
            .card_states
            .get_ref(uid)
            .and_then(|c| c.enchantment_state.get())
            .unwrap_or(0);
        if t_amt > r_amt {
            delta += f64::from(t_amt - r_amt) * 0.5;
        }
    }
    for &(uid, _) in terminal.card_states.scythe_deck_links() {
        let t_dmg = terminal
            .card_states
            .get_ref(uid)
            .map_or(0, |c| c.damage_growth);
        let r_dmg = root.card_states.get_ref(uid).map_or(0, |c| c.damage_growth);
        if t_dmg > r_dmg {
            delta += f64::from(t_dmg - r_dmg) * 0.2;
        }
    }
    // Genetic Algorithm permanent block growth on cards linked to a deck row
    for (uid, t_st) in terminal.card_states.as_slice() {
        if t_st.genetic_algorithm.deck_row().is_some() {
            let t_g = t_st.genetic_algorithm.growth();
            let r_g = root
                .card_states
                .get_ref(*uid)
                .map_or(0, |c| c.genetic_algorithm.growth());
            if t_g > r_g {
                delta += f64::from(t_g - r_g) * 0.5;
            }
        }
    }

    delta
}

/// Strictly player-visible live relic counter / latch features:
/// `(has_counter, norm_value, progress_to_trigger, is_primed)`.
#[must_use]
fn relic_counter_features(state: &HotState, rid: RelicId) -> (bool, f32, f32, f32) {
    match rid {
        RelicId::RelicNunchaku => {
            let v = f32::from(state.nunchaku());
            (
                true,
                v / 10.0,
                v / 9.0,
                if state.nunchaku() >= 9 { 1.0 } else { 0.0 },
            )
        }
        RelicId::RelicPenNib => {
            let v = f32::from(state.fanouts.pen_nib());
            (
                true,
                v / 10.0,
                v / 9.0,
                if state.fanouts.pen_nib() >= 9 {
                    1.0
                } else {
                    0.0
                },
            )
        }
        RelicId::RelicKunai => {
            let v = f32::from(state.kunai());
            (
                true,
                v / 3.0,
                v / 2.0,
                if state.kunai() >= 2 { 1.0 } else { 0.0 },
            )
        }
        RelicId::RelicShuriken => {
            let v = f32::from(state.shuriken());
            (
                true,
                v / 3.0,
                v / 2.0,
                if state.shuriken() >= 2 { 1.0 } else { 0.0 },
            )
        }
        RelicId::RelicOrnamentalFan => {
            let v = f32::from(state.ornamental_fan());
            (
                true,
                v / 3.0,
                v / 2.0,
                if state.ornamental_fan() >= 2 {
                    1.0
                } else {
                    0.0
                },
            )
        }
        RelicId::RelicHappyFlower => {
            let v = state.flower().max(0) as f32;
            (
                true,
                v / 3.0,
                v / 2.0,
                if state.flower() >= 2 { 1.0 } else { 0.0 },
            )
        }
        RelicId::RelicFakeHappyFlower => {
            let v = state.fake_flower().max(0) as f32;
            (
                true,
                v / 5.0,
                v / 4.0,
                if state.fake_flower() >= 4 { 1.0 } else { 0.0 },
            )
        }
        RelicId::RelicPendulum => {
            let v = state.pendulum().max(0) as f32;
            (
                true,
                v / 3.0,
                v / 2.0,
                if state.pendulum() >= 2 { 1.0 } else { 0.0 },
            )
        }
        RelicId::RelicPollinousCore => {
            let v = state.pollinous_core().max(0) as f32;
            (
                true,
                v / 4.0,
                (v / 3.0).clamp(0.0, 1.0),
                if state.pollinous_core() >= 3 {
                    1.0
                } else {
                    0.0
                },
            )
        }
        RelicId::RelicEmberTea => {
            let v = state.ember_tea_combats_left().max(0) as f32;
            (
                true,
                v / 5.0,
                (v / 5.0).clamp(0.0, 1.0),
                if state.ember_tea_combats_left() > 0 {
                    1.0
                } else {
                    0.0
                },
            )
        }
        RelicId::RelicBoneTea => {
            let v = f32::from(state.fanouts.bone_tea_combats_left());
            (true, v, v, if v > 0.0 { 1.0 } else { 0.0 })
        }
        RelicId::RelicPocketwatch => {
            let v = state.pocketwatch_last_plays().max(0) as f32;
            let primed = if state.history.owner_card_plays_finished_this_turn <= 3 {
                1.0
            } else {
                0.0
            };
            (
                true,
                (v / 6.0).clamp(0.0, 2.0),
                (f32::from(state.history.owner_card_plays_finished_this_turn) / 3.0)
                    .clamp(0.0, 2.0),
                primed,
            )
        }
        RelicId::RelicArtOfWar => {
            let atk = if state.art_of_war_current_attack() {
                1.0
            } else {
                0.0
            };
            let primed = if !state.art_of_war_current_attack() {
                1.0
            } else {
                0.0
            };
            (
                true,
                atk,
                if state.art_of_war_last_attack() {
                    1.0
                } else {
                    0.0
                },
                primed,
            )
        }
        RelicId::RelicLizardTail => {
            let avail = if !state.fanouts.lizard_tail_used() {
                1.0
            } else {
                0.0
            };
            (true, avail, avail, avail)
        }
        RelicId::RelicJossPaper => {
            let v = state.fanouts.joss_paper_cards_exhausted().max(0) as f32;
            (
                true,
                (v / 5.0).clamp(0.0, 2.0),
                (v / 4.0).clamp(0.0, 1.0),
                if v >= 4.0 { 1.0 } else { 0.0 },
            )
        }
        RelicId::RelicGalacticDust => {
            let v = f32::from(state.fanouts.galactic_dust());
            (
                true,
                v / 10.0,
                v / 9.0,
                if state.fanouts.galactic_dust() >= 9 {
                    1.0
                } else {
                    0.0
                },
            )
        }
        RelicId::RelicIronClub => {
            let v = f32::from(state.fanouts.iron_club_cards());
            (
                true,
                v / 4.0,
                v / 3.0,
                if state.fanouts.iron_club_cards() >= 3 {
                    1.0
                } else {
                    0.0
                },
            )
        }
        RelicId::RelicKusarigama => {
            let v = f32::from(state.fanouts.kusarigama());
            (
                true,
                v / 3.0,
                v / 2.0,
                if state.fanouts.kusarigama() >= 2 {
                    1.0
                } else {
                    0.0
                },
            )
        }
        RelicId::RelicTuningFork => {
            let v = (state.fanouts.tuning_fork_skills().max(0) % 10) as f32;
            (true, v / 10.0, v / 9.0, if v >= 9.0 { 1.0 } else { 0.0 })
        }
        RelicId::RelicMetronome => {
            let v = f32::from(state.metronome());
            (
                true,
                v / 7.0,
                (v / 6.0).clamp(0.0, 1.0),
                if state.metronome() >= 6 { 1.0 } else { 0.0 },
            )
        }
        RelicId::RelicRainbowRing => {
            let v = state.rainbow_ring_types_this_turn().count_ones() as f32;
            (true, v / 3.0, v / 3.0, if v >= 2.0 { 1.0 } else { 0.0 })
        }
        RelicId::RelicCentennialPuzzle => {
            let a = if state.fanouts.puzzle_armed() {
                1.0
            } else {
                0.0
            };
            (true, a, a, a)
        }
        RelicId::RelicThrowingAxe => {
            let a = if state.fanouts.throwing_axe_available() {
                1.0
            } else {
                0.0
            };
            (true, a, a, a)
        }
        RelicId::RelicVambrace => {
            let a = if state.fanouts.vambrace_available() {
                1.0
            } else {
                0.0
            };
            (true, a, a, a)
        }
        RelicId::RelicBurningSticks => {
            let a = if !state.fanouts.burning_sticks_used() {
                1.0
            } else {
                0.0
            };
            (true, a, a, a)
        }
        RelicId::RelicMiniRegent => {
            let a = if !state.fanouts.mini_regent_used() {
                1.0
            } else {
                0.0
            };
            (true, a, a, a)
        }
        RelicId::RelicMusicBox => {
            let a = if !state.fanouts.music_box_used_this_turn() {
                1.0
            } else {
                0.0
            };
            (true, a, a, a)
        }
        RelicId::RelicPermafrost => {
            let a = if state.permafrost_armed() { 1.0 } else { 0.0 };
            (true, a, a, a)
        }
        RelicId::RelicEmotionChip => {
            let a = if state.emotion_damage_previous_turn() {
                1.0
            } else {
                0.0
            };
            let c = if state.emotion_damage_current_turn() {
                1.0
            } else {
                0.0
            };
            (true, c, a, a)
        }
        _ => (false, 0.0, 0.0, 0.0),
    }
}

#[inline]
fn signed_log(v: i32) -> f32 {
    if v == 0 {
        0.0
    } else {
        (v.signum() as f32) * (1.0 + (v.abs() as f32)).ln()
    }
}

#[inline]
fn card_priority_bucket(spec: &CardSpec, sum: CardSummary) -> u8 {
    if spec.is_power || sum.scaling {
        3
    } else if sum.draw > 0 || sum.energy > 0 || spec.is_attack || sum.base_block > 0 {
        2
    } else if !spec.is_status_curse {
        1
    } else {
        0
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_card_common_dense(
    dst: &mut [f32; TOK_DENSE_DIM],
    spec: &CardSpec,
    sum: CardSummary,
    live_cost: i32,
    is_playable_now: bool,
    exact_dmg: i32,
    exact_blk: i32,
    growth: i32,
) {
    dst[0] = (live_cost.clamp(0, 6) as f32) / 4.0;
    dst[1] = if live_cost == 0 && !spec.x_cost {
        1.0
    } else {
        0.0
    };
    dst[2] = if spec.x_cost { 1.0 } else { 0.0 };
    dst[3] = if is_playable_now { 1.0 } else { 0.0 };
    dst[4] = if spec.identity.upgrade > 0 { 1.0 } else { 0.0 };
    dst[5] = (f32::from(spec.identity.upgrade) / 3.0).clamp(0.0, 2.0);
    if let Some(ench) = spec.identity.enchantment {
        dst[6] = 1.0;
        dst[7] = (ench.amount as f32 / 5.0).clamp(-2.0, 4.0);
    }
    dst[8] = if spec.is_attack { 1.0 } else { 0.0 };
    dst[9] = if spec.is_skill { 1.0 } else { 0.0 };
    dst[10] = if spec.is_power { 1.0 } else { 0.0 };
    dst[11] = if spec.is_status_curse { 1.0 } else { 0.0 };
    dst[12] = if spec.exhausts { 1.0 } else { 0.0 };
    dst[13] = if spec.ethereal { 1.0 } else { 0.0 };
    dst[14] = if spec.retain { 1.0 } else { 0.0 };
    dst[15] = if spec.innate { 1.0 } else { 0.0 };
    dst[16] = if spec.sly { 1.0 } else { 0.0 };
    dst[17] = if sum.is_aoe { 1.0 } else { 0.0 };
    dst[18] = if sum.is_random_attack { 1.0 } else { 0.0 };
    dst[19] = if spec.targeted { 1.0 } else { 0.0 };
    dst[20] = (exact_dmg as f32 / 30.0).clamp(0.0, 5.0);
    dst[21] = (sum.hits as f32 / 5.0).clamp(0.0, 3.0);
    dst[22] = (exact_blk as f32 / 25.0).clamp(0.0, 4.0);
    dst[23] = (sum.draw as f32 / 4.0).clamp(0.0, 3.0);
    dst[24] = (sum.energy as f32 / 3.0).clamp(0.0, 3.0);
    dst[25] = if sum.scaling { 1.0 } else { 0.0 };
    dst[26] = (sum.weak as f32 / 3.0).clamp(0.0, 2.0);
    dst[27] = (sum.vulnerable as f32 / 3.0).clamp(0.0, 2.0);
    dst[28] = (sum.poison_doom as f32 / 15.0).clamp(0.0, 3.0);
    dst[29] = if sum.channels_orb || sum.evokes_orb {
        1.0
    } else {
        0.0
    };
    dst[30] = (sum.gains_stars as f32 / 3.0).clamp(0.0, 3.0);
    dst[31] = (growth as f32 / 40.0).clamp(0.0, 4.0);
}

#[allow(clippy::too_many_arguments)]
fn estimate_hand_card_output(
    state: &HotState,
    card: HotCard,
    spec: &CardSpec,
    sum: CardSummary,
    player_str: i32,
    player_dex: i32,
    player_vigor: i32,
    player_aim: i32,
    player_weak: bool,
    player_frail: bool,
    double_damage: bool,
    no_block: bool,
    alive_monsters: i32,
) -> (i32, i32, i32) {
    let growth = state
        .card_states
        .get_ref(card.uid)
        .map_or(0, |cs| cs.damage_growth.max(0));
    let base_dmg = if spec.identity.id == CardId::SovereignBlade && growth > 0 {
        growth
    } else {
        sum.base_damage.saturating_add(growth)
    };
    let dmg = if base_dmg <= 0 {
        0
    } else {
        let aim_bonus = if sum.is_shoot {
            player_aim.saturating_mul(sum.aim_multiplier.max(1))
        } else {
            0
        };
        let mut per_hit = (base_dmg + player_str + player_vigor + aim_bonus).max(0) as f64;
        if player_weak {
            per_hit *= 0.75;
        }
        if double_damage {
            per_hit *= 2.0;
        }
        let hits = if spec.x_cost {
            i32::from(state.energy.max(0))
        } else {
            sum.hits.max(1)
        };
        let mult = if sum.is_aoe { alive_monsters.max(1) } else { 1 };
        (per_hit.floor() as i32)
            .max(0)
            .saturating_mul(hits)
            .saturating_mul(mult)
    };
    let blk = if no_block {
        0
    } else {
        let ga = state
            .card_states
            .get_ref(card.uid)
            .map_or(0, |cs| cs.genetic_algorithm.growth().max(0));
        let base_blk = if ga > 0 { ga } else { sum.base_block };
        if base_blk <= 0 {
            0
        } else {
            let mut b = (base_blk + player_dex).max(0) as f64;
            if player_frail {
                b *= 0.75;
            }
            (b.floor() as i32).max(0)
        }
    };
    (dmg, blk, growth)
}

#[derive(Clone, Copy)]
struct PileGroup {
    card_id: u16,
    enchant_id: i16,
    priority: u8,
    count: u16,
    upgraded_cnt: u16,
    known_top: bool,
    known_bottom: bool,
    sample_atom: u16,
}

#[allow(clippy::too_many_arguments)]
fn encode_pile_tokens(
    obs: &mut EntityObs,
    cards: &[HotCard],
    catalog: &Catalog,
    summaries: &CatalogSummary,
    know: Option<&DrawKnowledge>,
    uniq_offset: usize,
    max_uniq: usize,
    uniq_tok_type: u8,
    sum_tok_idx: usize,
    sum_tok_type: u8,
) {
    if cards.is_empty() {
        return;
    }
    let mut groups: Vec<PileGroup> = Vec::with_capacity(cards.len().min(32));
    let mut atk = 0.0f32;
    let mut skl = 0.0f32;
    let mut pwr = 0.0f32;
    let mut sts = 0.0f32;
    let mut cost_sum = 0.0f32;
    let mut dmg_sum = 0.0f32;
    let mut blk_sum = 0.0f32;
    let mut draw_sum = 0.0f32;
    let mut eng_sum = 0.0f32;
    let mut scl_sum = 0.0f32;
    let mut upg_sum = 0.0f32;
    let mut exh_sum = 0.0f32;
    let mut eth_sum = 0.0f32;

    for card in cards {
        let Some(spec) = catalog.spec(card.atom) else {
            continue;
        };
        let cid = spec.identity.id as u16;
        let sum = summaries.get(card.atom);
        let is_top = know.is_some_and(|k| k.top.contains(&card.uid));
        let is_bot = know.is_some_and(|k| k.bottom.contains(&card.uid));
        let ench = spec
            .identity
            .enchantment
            .map_or(-1i16, |e| e.id as u16 as i16);
        let prio = card_priority_bucket(spec, sum);

        if spec.is_attack {
            atk += 1.0;
        } else if spec.is_skill {
            skl += 1.0;
        } else if spec.is_power {
            pwr += 1.0;
        }
        if spec.is_status_curse {
            sts += 1.0;
        }
        if spec.identity.upgrade > 0 {
            upg_sum += 1.0;
        }
        if spec.exhausts {
            exh_sum += 1.0;
        }
        if spec.ethereal {
            eth_sum += 1.0;
        }
        cost_sum += spec.cost.clamp(0, 5) as f32;
        dmg_sum += (sum.base_damage * sum.hits.max(1)) as f32;
        blk_sum += sum.base_block as f32;
        draw_sum += sum.draw as f32;
        eng_sum += sum.energy as f32;
        if sum.scaling {
            scl_sum += 1.0;
        }

        if let Some(g) = groups.iter_mut().find(|g| g.card_id == cid) {
            g.count += 1;
            if spec.identity.upgrade > 0 {
                g.upgraded_cnt += 1;
            }
            if is_top {
                g.known_top = true;
            }
            if is_bot {
                g.known_bottom = true;
            }
            // Canonical tie-break for enchant/atom independent of draw order:
            if ench >= 0 && (g.enchant_id < 0 || ench < g.enchant_id) {
                g.enchant_id = ench;
            }
            if spec.identity.upgrade > 0 {
                g.sample_atom = g.sample_atom.min(card.atom);
            }
        } else {
            groups.push(PileGroup {
                card_id: cid,
                enchant_id: ench,
                priority: prio,
                count: 1,
                upgraded_cnt: u16::from(spec.identity.upgrade > 0),
                known_top: is_top,
                known_bottom: is_bot,
                sample_atom: card.atom,
            });
        }
    }

    // Strict canonical order — 100% independent of unknown draw-pile permutation!
    groups.sort_unstable_by(|a, b| {
        b.known_top
            .cmp(&a.known_top)
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.card_id.cmp(&b.card_id))
    });

    let total_f = cards.len().max(1) as f32;
    for (i, g) in groups.iter().take(max_uniq).enumerate() {
        let slot = uniq_offset + i;
        obs.tok_mask[slot] = 1;
        obs.tok_type[slot] = uniq_tok_type;
        obs.tok_id[slot] = g.card_id as i16;
        obs.tok_aux[slot] = g.enchant_id;
        if let Some(spec) = catalog.spec(g.sample_atom) {
            let sum = summaries.get(g.sample_atom);
            fill_card_common_dense(
                &mut obs.tok_dense[slot],
                spec,
                sum,
                spec.cost.clamp(0, 6) as i32,
                false,
                sum.base_damage * sum.hits.max(1),
                sum.base_block,
                0,
            );
            // Repurpose hand-only slots [3, 5, 6, 7, 31] for pile-group stats:
            obs.tok_dense[slot][3] = (f32::from(g.count) / 4.0).clamp(0.0, 3.0);
            obs.tok_dense[slot][4] = f32::from(g.upgraded_cnt) / f32::from(g.count.max(1));
            obs.tok_dense[slot][5] = f32::from(g.count) / total_f;
            obs.tok_dense[slot][6] = if g.known_top { 1.0 } else { 0.0 };
            obs.tok_dense[slot][7] = if g.known_bottom { 1.0 } else { 0.0 };
        }
    }

    // Pile aggregate summary token (covers entire multiset with zero drops!)
    obs.tok_mask[sum_tok_idx] = 1;
    obs.tok_type[sum_tok_idx] = sum_tok_type;
    let sd = &mut obs.tok_dense[sum_tok_idx];
    sd[0] = (total_f / 30.0).clamp(0.0, 3.0);
    sd[1] = (groups.len() as f32 / 20.0).clamp(0.0, 3.0);
    sd[2] = atk / total_f;
    sd[3] = skl / total_f;
    sd[4] = pwr / total_f;
    sd[5] = sts / total_f;
    sd[6] = (cost_sum / total_f / 3.0).clamp(0.0, 2.0);
    sd[7] = (dmg_sum / 150.0).clamp(0.0, 5.0);
    sd[8] = (blk_sum / 100.0).clamp(0.0, 5.0);
    sd[9] = (draw_sum / 15.0).clamp(0.0, 4.0);
    sd[10] = (eng_sum / 10.0).clamp(0.0, 4.0);
    sd[11] = (scl_sum / 6.0).clamp(0.0, 3.0);
    sd[12] = upg_sum / total_f;
    sd[13] = exh_sum / total_f;
    sd[14] = eth_sum / total_f;
    if let Some(k) = know {
        sd[15] = (k.top.len() as f32 / 5.0).clamp(0.0, 2.0);
        sd[16] = (k.bottom.len() as f32 / 5.0).clamp(0.0, 2.0);
    }
}

/// Encode a Turn-0 pre-draw combat-entry observation (`PilotMode::Turn0Value`):
/// hand is empty, all cards in hand + draw pile are merged into the unordered draw-pile
/// multiset (`DrawKnowledge::none()`), `actions = &[]` (`n_act = 0`), and
/// `valuation.is_turn0_predraw = true` (`global_dense[139] = 1.0`).
///
/// Guaranteed bit-exact invariant across any opening hand draw or deck shuffle order.
#[must_use]
pub fn encode_turn0_predraw_observation(
    state: &HotState,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    initial_enemy_hp: i32,
    holdback: PotionHoldback,
    valuation: &ValuationContext,
) -> EntityObs {
    let mut pre = state.clone();
    let hand_cards = pre.piles.get(PileId::Hand).as_slice();
    if !hand_cards.is_empty() {
        let mut draw_cards = pre.piles.get(PileId::Draw).as_slice().to_vec();
        draw_cards.extend_from_slice(hand_cards);
        pre.piles
            .set(PileId::Draw, crate::hot::HotPile::from_cards(draw_cards));
        pre.piles.set(PileId::Hand, crate::hot::HotPile::new());
    }
    let mut val_t0 = valuation.clone();
    val_t0.is_turn0_predraw = true;
    encode_entity_observation_with_valuation(
        &pre,
        &DrawKnowledge::none(),
        catalog,
        summaries,
        &[],
        initial_enemy_hp,
        holdback,
        0,
        &val_t0,
    )
}

/// Turn-0 pre-draw combat forecast emitted by `EntityTransformerWeights::predict_turn0_value`.
#[derive(Clone, Debug)]
pub struct Turn0Forecast {
    pub v_ismcts: f64,
    pub win_prob: f64,
    pub hp_frac: f64,
    pub expected_hp_frac_hist: Option<f64>,
    pub hp_hist_probs: Vec<f32>,
}

/// Expected remaining-HP fraction `sum_k ((k + 0.5) / K) * p_k` from a categorical HP histogram.
#[must_use]
pub fn expected_hp_frac_from_hist(probs: &[f32]) -> f64 {
    if probs.is_empty() {
        return 0.0;
    }
    let k = probs.len() as f64;
    let mut acc = 0.0f64;
    for (i, &p) in probs.iter().enumerate() {
        acc += ((i as f64 + 0.5) / k) * f64::from(p);
    }
    acc.clamp(0.0, 1.0)
}

/// Encode a combat state and legal actions into a strictly player-visible [`EntityObs`] (`ET02`)
/// using inferred `ValuationContext` defaults (act/tier inferred from monster roster, per-potion
/// `hp_value.rs` pricing). Guaranteed bit-exact invariant across any permutation of unknown
/// draw-pile cards.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn encode_entity_observation(
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    actions: &[Action],
    initial_enemy_hp: i32,
    holdback: PotionHoldback,
    drinks_used: u32,
) -> EntityObs {
    let val_ctx = ValuationContext::infer_from_state(state, catalog, &[], None, None, None);
    encode_entity_observation_with_valuation(
        state,
        know,
        catalog,
        summaries,
        actions,
        initial_enemy_hp,
        holdback,
        drinks_used,
        &val_ctx,
    )
}

/// Encode a combat state and legal actions into a strictly player-visible [`EntityObs`] (`ET02`)
/// conditioned on explicit [`ValuationContext`] (`potion_hp_costs`, `death_penalty_hp`,
/// `act_index`, `room_tier`, `is_final_combat`, `is_turn0_predraw`).
/// Guaranteed bit-exact invariant across any permutation of unknown draw-pile cards.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn encode_entity_observation_with_valuation(
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    actions: &[Action],
    initial_enemy_hp: i32,
    holdback: PotionHoldback,
    drinks_used: u32,
    valuation: &ValuationContext,
) -> EntityObs {
    let mut obs = EntityObs::default();
    let (v7_state, v7_actions) = encode_observation_v7_with_holdback(
        state,
        know,
        catalog,
        summaries,
        actions,
        initial_enemy_hp,
        holdback,
        drinks_used,
    );

    // 0. Global token [CLS]
    obs.tok_mask[0] = 1;
    obs.tok_type[0] = 0;
    obs.global_dense[..STATE_DENSE_DIM].copy_from_slice(&v7_state.dense);
    let hand = state.piles.get(PileId::Hand).as_slice();
    let draw = state.piles.get(PileId::Draw).as_slice();
    let discard = state.piles.get(PileId::Discard).as_slice();
    let exhaust = state.piles.get(PileId::Exhaust).as_slice();
    let alive_monsters = state.monsters.iter().filter(|m| m.hp > 0).count() as i32;
    let mut alive_non_dot = 0i32;
    for m in state.monsters.iter() {
        if m.hp > 0 {
            let dot = m.powers.value(PowerId::Poison).max(0) + m.powers.value(PowerId::Doom).max(0);
            if dot < m.hp {
                alive_non_dot += 1;
            }
        }
    }
    obs.global_dense[120] = f32::from(catalog.ascension()) / 10.0;
    obs.global_dense[121] = (initial_enemy_hp as f32 / 300.0).clamp(0.0, 4.0);
    obs.global_dense[122] = (alive_non_dot as f32 / 5.0).clamp(0.0, 2.0);
    obs.global_dense[123] = ((draw.len() + discard.len()) as f32 / 40.0).clamp(0.0, 3.0);
    obs.global_dense[124] = (state.cards_drawn_combat as f32 / 40.0).clamp(0.0, 4.0);
    obs.global_dense[125] = if state.pending.is_some() { 1.0 } else { 0.0 };
    obs.global_dense[126] = (v7_actions.len() as f32 / 20.0).clamp(0.0, 3.0);
    obs.global_dense[127] =
        (state.history.card_plays_finished_combat as f32 / 20.0).clamp(0.0, 3.0);

    // ET02 valuation context (global_dense[128..140])
    let pending_life_hp = crate::search::pending_lifecycle_enemy_hp(state);
    let has_death_cont = crate::search::has_pending_death_continuation(state);
    let total_pot_val: f32 = valuation.potion_hp_costs.iter().copied().sum();
    obs.global_dense[128] = (valuation.death_penalty_hp / 100.0).clamp(0.0, 4.0);
    obs.global_dense[129] = if valuation.act_index >= 0 {
        (f32::from(valuation.act_index) / 3.0).clamp(0.0, 1.5)
    } else {
        0.0
    };
    obs.global_dense[130] = if valuation.has_valuation { 1.0 } else { 0.0 };
    obs.global_dense[131] = if valuation.room_tier == 0 { 1.0 } else { 0.0 };
    obs.global_dense[132] = if valuation.room_tier == 1 { 1.0 } else { 0.0 };
    obs.global_dense[133] = if valuation.room_tier >= 2 { 1.0 } else { 0.0 };
    obs.global_dense[134] = if valuation.is_final_combat { 1.0 } else { 0.0 };
    obs.global_dense[135] = (pending_life_hp as f32 / 300.0).clamp(0.0, 4.0);
    obs.global_dense[136] =
        (pending_life_hp as f32 / initial_enemy_hp.max(1) as f32).clamp(0.0, 2.0);
    obs.global_dense[137] = if has_death_cont { 1.0 } else { 0.0 };
    obs.global_dense[138] = (total_pot_val / 50.0).clamp(0.0, 3.0);
    obs.global_dense[139] = if valuation.is_turn0_predraw { 1.0 } else { 0.0 };

    // ET02 missing public per-turn / per-combat counters & exhaust summary (global_dense[140..156])
    let mut exhaust_card_ids: Vec<u16> = Vec::with_capacity(exhaust.len());
    let mut exhaust_shivs = 0u32;
    for card in exhaust {
        if let Some(spec) = catalog.spec(card.atom) {
            let cid = spec.identity.id as u16;
            exhaust_card_ids.push(cid);
            if spec.identity.id == CardId::Shiv {
                exhaust_shivs += 1;
            }
        }
    }
    exhaust_card_ids.sort_unstable();
    let extra_multi_claw = state
        .monsters
        .iter()
        .map(|m| m.test_subject_extra_multi_claw_count().max(0))
        .max()
        .unwrap_or(0);
    let act_w = if valuation.is_final_combat {
        0.0
    } else {
        MAX_HP_ACT_WEIGHTS[valuation.act_index.clamp(0, 2) as usize]
    };
    obs.global_dense[140] = if state.history.player_unblocked_damage_this_turn {
        1.0
    } else {
        0.0
    };
    obs.global_dense[141] =
        (state.history.player_unblocked_damage_results_combat as f32 / 10.0).clamp(0.0, 4.0);
    obs.global_dense[142] =
        (state.history.owner_cards_exhausted_combat as f32 / 15.0).clamp(0.0, 4.0);
    obs.global_dense[143] = if state.history.owner_card_exhausted_this_turn {
        1.0
    } else {
        0.0
    };
    obs.global_dense[144] =
        (f32::from(state.history.discarded_cards_this_turn) / 6.0).clamp(0.0, 4.0);
    obs.global_dense[145] =
        (state.history.owner_generated_cards_combat as f32 / 15.0).clamp(0.0, 4.0);
    obs.global_dense[146] = (f32::from(state.history.card_block_gains) / 6.0).clamp(0.0, 4.0);
    obs.global_dense[147] = (exhaust.len() as f32 / 15.0).clamp(0.0, 4.0);
    obs.global_dense[148] = (exhaust_shivs as f32 / 8.0).clamp(0.0, 4.0);
    obs.global_dense[149] = (state.gold.max(0) as f32 / 300.0).clamp(0.0, 4.0);
    obs.global_dense[150] =
        (f32::from(state.history.shiv_plays_finished_this_turn) / 6.0).clamp(0.0, 3.0);
    obs.global_dense[151] =
        (f32::from(state.history.non_hand_draws_this_turn) / 6.0).clamp(0.0, 3.0);
    obs.global_dense[152] = (f32::from(state.history.status_draws_this_turn) / 4.0).clamp(0.0, 3.0);
    obs.global_dense[153] = (state.fanouts.regen().max(0) as f32 / 10.0).clamp(0.0, 3.0);
    obs.global_dense[154] = act_w;
    obs.global_dense[155] = (extra_multi_claw as f32 / 5.0).clamp(0.0, 3.0);

    // Global bags (all already sorted / canonical)
    for (i, &(pid, w)) in v7_state
        .player_powers
        .iter()
        .take(MAX_PLAYER_POWS)
        .enumerate()
    {
        obs.pp_ids[i] = pid as i16;
        obs.pp_ws[i] = w;
    }
    let mut sorted_relics = v7_state.relics.clone();
    sorted_relics.sort_unstable();
    for (i, &rid) in sorted_relics.iter().take(MAX_GLOBAL_RELICS).enumerate() {
        obs.glob_rel_ids[i] = rid as i16;
    }
    for (i, &cid) in v7_state.draw_cards.iter().take(MAX_BAG_CARDS).enumerate() {
        obs.glob_draw_ids[i] = cid as i16;
    }
    for (i, &cid) in v7_state
        .discard_cards
        .iter()
        .take(MAX_BAG_CARDS)
        .enumerate()
    {
        obs.glob_disc_ids[i] = cid as i16;
    }
    for (i, &cid) in exhaust_card_ids.iter().take(MAX_BAG_CARDS).enumerate() {
        obs.glob_exh_ids[i] = cid as i16;
    }

    // 1. Hand Card tokens (slots 1..11) + uid -> token index map
    let play_ctx = engine::play::EnergyCostContext::build(state);
    let player_str = state.powers.value(PowerId::Strength) + state.temp_strength;
    let player_dex =
        state.powers.value(PowerId::Dexterity) + state.powers.value(PowerId::TempDexterity);
    let player_vigor = state.powers.value(PowerId::Vigor);
    let player_aim = state.powers.value(PowerId::Aim).max(0);
    let player_weak = state.powers.value(PowerId::PlayerWeak) > 0
        || state.powers.value(PowerId::PlayerWeakFresh) > 0
        || state.powers.value(PowerId::Weak) > 0;
    let player_frail = state.powers.value(PowerId::PlayerFrail) > 0
        || state.powers.value(PowerId::PlayerFrailFresh) > 0;
    let double_damage = state.powers.value(PowerId::DoubleDamage) > 0;
    let no_block = state.powers.value(PowerId::NoBlock) > 0;

    let mut hand_uid_to_tok: [(u32, i8); MAX_HAND_TOKS] = [(0, -1); MAX_HAND_TOKS];
    let mut hand_mapped = 0usize;
    for (hi, &card) in hand.iter().take(MAX_HAND_TOKS).enumerate() {
        let Some(spec) = catalog.spec(card.atom) else {
            continue;
        };
        let slot = HAND_TOK_OFFSET + hi;
        obs.tok_mask[slot] = 1;
        obs.tok_type[slot] = 1;
        obs.tok_id[slot] = spec.identity.id as u16 as i16;
        obs.tok_aux[slot] = spec
            .identity
            .enchantment
            .map_or(-1i16, |e| e.id as u16 as i16);
        let sum = summaries.get(card.atom);
        let live_cost = engine::play::resolved_energy_cost_with_ctx(state, card, spec, &play_ctx)
            .clamp(0, 6) as i32;
        let is_playable = spec.playable && (spec.x_cost || live_cost <= i32::from(state.energy));
        let (dmg, blk, growth) = estimate_hand_card_output(
            state,
            card,
            spec,
            sum,
            player_str,
            player_dex,
            player_vigor,
            player_aim,
            player_weak,
            player_frail,
            double_damage,
            no_block,
            alive_monsters,
        );
        fill_card_common_dense(
            &mut obs.tok_dense[slot],
            spec,
            sum,
            live_cost,
            is_playable,
            dmg,
            blk,
            growth,
        );
        hand_uid_to_tok[hand_mapped] = (card.uid, slot as i8);
        hand_mapped += 1;
    }

    // 2. Alive Monster tokens (slots 11..17) with bound HP/block/intent/powers!
    let total_enemy_hp: i32 = state
        .monsters
        .iter()
        .map(|m| m.hp.max(0))
        .sum::<i32>()
        .max(1);
    let player_hp_f = state.hp.max(1) as f32;
    let mut monster_roster_to_tok = [-1i8; 16];
    let mut mon_slot = 0usize;
    for (roster_idx, m) in state.monsters.iter().enumerate() {
        if m.hp <= 0 || mon_slot >= MAX_MONSTER_TOKS {
            continue;
        }
        let tok_idx = MONSTER_TOK_OFFSET + mon_slot;
        if roster_idx < monster_roster_to_tok.len() {
            monster_roster_to_tok[roster_idx] = tok_idx as i8;
        }
        obs.tok_mask[tok_idx] = 1;
        obs.tok_type[tok_idx] = 2;
        obs.tok_id[tok_idx] = m.kind as u16 as i16;
        obs.tok_aux[tok_idx] = -1;

        let intent = engine::turn::monster_intent(state, catalog, m);
        let mut is_attack = false;
        let mut dmg_per_hit = 0i32;
        let mut hits = 0i32;
        if let (Some(d), Some(h)) = (intent.damage, intent.hits)
            && d > 0
            && h > 0
        {
            is_attack = true;
            dmg_per_hit = d.min(999) as i32;
            hits = h.min(99) as i32;
        } else if engine::turn::monster_intends_to_attack(state, catalog, roster_idx)
            .unwrap_or(false)
        {
            is_attack = true;
            let base = 10 + (m.max_hp / 22).clamp(0, 22) + m.powers.value(PowerId::Strength).max(0);
            let s1 = if state.powers.value(PowerId::Vulnerable) > 0 {
                (base * 3) / 2
            } else {
                base
            };
            let s2 = if m.powers.value(PowerId::Weak) > 0 {
                (s1 * 3) / 4
            } else {
                s1
            };
            dmg_per_hit = s2.max(4);
            hits = 1;
        }
        let total_inc = dmg_per_hit.saturating_mul(hits);
        let intent_str = intent.intent.unwrap_or("");
        let is_stunned = intent_str.contains("STUN")
            || intent_str.contains("SLEEP")
            || intent_str.contains("SNORE")
            || intent_str.contains("DIZZY")
            || m.spawn_noop;
        let is_escape = intent_str.contains("ESCAPE");

        let poison = m.powers.value(PowerId::Poison).max(0);
        let doom = m.powers.value(PowerId::Doom).max(0);
        let poison_dead = poison >= m.hp;
        let dot_dead = poison_dead || (poison + doom >= m.hp);

        let md = &mut obs.tok_dense[tok_idx];
        md[0] = (m.hp as f32 / 200.0).clamp(0.0, 4.0);
        md[1] = (m.hp as f32 / m.max_hp.max(1) as f32).clamp(0.0, 1.5);
        md[2] = (m.hp as f32 / total_enemy_hp as f32).clamp(0.0, 1.0);
        md[3] = (m.max_hp as f32 / 300.0).clamp(0.0, 4.0);
        md[4] = (m.block.max(0) as f32 / 30.0).clamp(0.0, 4.0);
        md[5] = if is_attack { 1.0 } else { 0.0 };
        md[6] = (dmg_per_hit as f32 / 30.0).clamp(0.0, 5.0);
        md[7] = (hits as f32 / 5.0).clamp(0.0, 3.0);
        md[8] = (total_inc as f32 / 40.0).clamp(0.0, 5.0);
        md[9] = (total_inc as f32 / player_hp_f).clamp(0.0, 3.0);
        md[10] = if intent.intent.is_some() { 1.0 } else { 0.0 };
        md[11] = if is_stunned { 1.0 } else { 0.0 };
        md[12] = if !is_attack && !is_stunned && intent.intent.is_some() {
            1.0
        } else {
            0.0
        };
        md[13] = signed_log(m.powers.value(PowerId::Strength)) / 3.0;
        md[14] = if m.powers.value(PowerId::Vulnerable) > 0 || m.powers.value(PowerId::Vuln) > 0 {
            1.0
        } else {
            0.0
        };
        md[15] = if m.powers.value(PowerId::Weak) > 0 {
            1.0
        } else {
            0.0
        };
        md[16] = (poison as f32 / 30.0).clamp(0.0, 4.0);
        md[17] = (doom as f32 / 30.0).clamp(0.0, 4.0);
        md[18] = (m.powers.value(PowerId::Artifact).max(0) as f32 / 3.0).clamp(0.0, 3.0);
        md[19] = if m.powers.value(PowerId::Intangible) > 0 {
            1.0
        } else {
            0.0
        };
        md[20] = (m.powers.value(PowerId::Thorns).max(0) as f32 / 5.0).clamp(0.0, 3.0);
        md[21] = (m.powers.value(PowerId::Ritual).max(0) as f32 / 5.0).clamp(0.0, 3.0);
        md[22] = ((m.powers.value(PowerId::Plating).max(0)
            + m.powers.value(PowerId::Mplating).max(0)) as f32
            / 15.0)
            .clamp(0.0, 3.0);
        md[23] = if m.powers.value(PowerId::Soar) > 0 || m.powers.value(PowerId::Flutter) > 0 {
            1.0
        } else {
            0.0
        };
        md[24] = (m.powers.value(PowerId::HardToKill).max(0) as f32 / 20.0).clamp(0.0, 3.0);
        md[25] = (m.powers.value(PowerId::Slippery).max(0) as f32 / 5.0).clamp(0.0, 3.0);
        md[26] = (m.powers.value(PowerId::CurlUp).max(0) as f32 / 15.0).clamp(0.0, 3.0);
        md[27] = if poison_dead { 1.0 } else { 0.0 };
        md[28] = if dot_dead { 1.0 } else { 0.0 };
        md[29] = if m.powers.value(PowerId::Asleep) > 0 || m.powers.value(PowerId::Slumber) > 0 {
            1.0
        } else {
            0.0
        };
        md[30] = if is_escape { 1.0 } else { 0.0 };
        md[31] = (mon_slot as f32) / (MAX_MONSTER_TOKS as f32);

        // Bind THIS monster's active powers directly to this monster slot!
        let mut p_idx = 0usize;
        for slot in m.powers.as_slice() {
            if slot.value != 0 && p_idx < MAX_MON_POWS {
                obs.mon_pow_ids[mon_slot][p_idx] = slot.key as u16 as i16;
                obs.mon_pow_ws[mon_slot][p_idx] = signed_log(slot.value) / 3.0;
                p_idx += 1;
            }
        }
        // Bygone Effigy stores its Slow cards-played counter in `bygone_effigy_slow()`
        // rather than `m.powers` (`PowerId::Slow` is absent from `IMPLEMENTED_POWERS`).
        if m.kind == MonsterKind::BygoneEffigy && p_idx < MAX_MON_POWS {
            let slow = m.bygone_effigy_slow();
            if slow > 0 {
                obs.mon_pow_ids[mon_slot][p_idx] = PowerId::Slow as u16 as i16;
                obs.mon_pow_ws[mon_slot][p_idx] = signed_log(slow) / 3.0;
            }
        }
        mon_slot += 1;
    }

    // 3. Draw & Discard Pile Tokens (strictly order-invariant!)
    encode_pile_tokens(
        &mut obs,
        draw,
        catalog,
        summaries,
        Some(know),
        DRAW_UNIQ_TOK_OFFSET,
        MAX_DRAW_UNIQ_TOKS,
        3,
        DRAW_SUM_TOK_IDX,
        4,
    );
    encode_pile_tokens(
        &mut obs,
        discard,
        catalog,
        summaries,
        None,
        DISC_UNIQ_TOK_OFFSET,
        MAX_DISC_UNIQ_TOKS,
        5,
        DISC_SUM_TOK_IDX,
        6,
    );

    // 3b. Exhaust Pile Tokens (slots 51..56, strictly order-invariant!)
    encode_pile_tokens(
        &mut obs,
        exhaust,
        catalog,
        summaries,
        None,
        EXH_UNIQ_TOK_OFFSET,
        MAX_EXH_UNIQ_TOKS,
        9,
        EXH_SUM_TOK_IDX,
        10,
    );

    // 4. Individual Relic tokens (slots 35..46, canonical sorted order; slots 0..8 exact for ETW1,
    // overflow slots 8..11 prioritize any remaining counter-bearing relics first!)
    let mut relic_slots: Vec<u16> = Vec::with_capacity(MAX_RELIC_TOKS);
    for &rid in sorted_relics.iter().take(MAX_RELIC_TOKS_V1) {
        relic_slots.push(rid);
    }
    if sorted_relics.len() > MAX_RELIC_TOKS_V1 {
        let rem = &sorted_relics[MAX_RELIC_TOKS_V1..];
        let mut rem_with_ctr: Vec<(bool, u16)> = rem
            .iter()
            .map(|&rid| {
                let has_ctr = RelicId::ALL
                    .get(rid as usize)
                    .is_some_and(|&r| relic_counter_features(state, r).0);
                (has_ctr, rid)
            })
            .collect();
        rem_with_ctr.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (_, rid) in rem_with_ctr
            .into_iter()
            .take(MAX_RELIC_TOKS - MAX_RELIC_TOKS_V1)
        {
            relic_slots.push(rid);
        }
    }
    for (ri, &rid) in relic_slots.iter().enumerate() {
        let slot = RELIC_TOK_OFFSET + ri;
        obs.tok_mask[slot] = 1;
        obs.tok_type[slot] = 7;
        obs.tok_id[slot] = rid as i16;
        obs.tok_dense[slot][0] = 1.0;
        obs.tok_dense[slot][1] = (ri as f32) / (MAX_RELIC_TOKS_V1 as f32);
        obs.tok_dense[slot][2] = (sorted_relics.len() as f32 / 15.0).clamp(0.0, 2.0);
        if let Some(&relic_enum) = RelicId::ALL.get(rid as usize) {
            let (has_ctr, norm_v, prog, primed) = relic_counter_features(state, relic_enum);
            if has_ctr {
                obs.tok_dense[slot][3] = 1.0;
                obs.tok_dense[slot][4] = norm_v;
                obs.tok_dense[slot][5] = prog;
                obs.tok_dense[slot][6] = primed;
            }
        }
    }

    // 5. Potion Slot tokens (slots 46..51) + per-slot potion_hp_cost in pd[6..11]
    let belt = state.fanouts.potion_slots();
    let drinks_rem = holdback
        .max_drinks
        .map_or(u32::MAX, |max| max.saturating_sub(drinks_used));
    let mut potion_slot_to_tok = [-1i8; 8];
    let mut pot_tok_i = 0usize;
    let potions_filled = belt.iter().filter(|p| p.is_some()).count() as f32;
    for (si, opt_pid) in belt.iter().enumerate() {
        let Some(pid) = opt_pid else {
            continue;
        };
        if pot_tok_i >= MAX_POTION_TOKS {
            break;
        }
        let tok_idx = POTION_TOK_OFFSET + pot_tok_i;
        if si < potion_slot_to_tok.len() {
            potion_slot_to_tok[si] = tok_idx as i8;
        }
        let held = (holdback.held_slots & (1u64 << si.min(63))) != 0;
        let allowed = drinks_rem > 0 && !held;
        obs.tok_mask[tok_idx] = 1;
        obs.tok_type[tok_idx] = 8;
        obs.tok_id[tok_idx] = *pid as u16 as i16;
        let slot_hp_cost = valuation.potion_hp_costs[pot_tok_i].max(0.0);
        let pd = &mut obs.tok_dense[tok_idx];
        pd[0] = (si as f32) / 5.0;
        pd[1] = if allowed { 1.0 } else { 0.0 };
        pd[2] = if held { 1.0 } else { 0.0 };
        pd[3] = if *pid == PotionId::FairyInABottle {
            1.0
        } else {
            0.0
        };
        pd[4] = match holdback.max_drinks {
            None => 1.0,
            Some(_) => (drinks_rem as f32 / 3.0).clamp(0.0, 1.0),
        };
        pd[5] = (potions_filled / 5.0).clamp(0.0, 2.0);
        // ET02 per-slot valuation features in previously zero-padded slots 6..11
        pd[6] = (slot_hp_cost / 20.0).clamp(0.0, 4.0);
        pd[7] = if slot_hp_cost > 0.0 { 1.0 } else { 0.0 };
        pd[8] = (slot_hp_cost / valuation.death_penalty_hp.max(10.0)).clamp(0.0, 1.5);
        pd[9] = if matches!(
            *pid,
            PotionId::BloodPotion | PotionId::RegenPotion | PotionId::Ambergris
        ) {
            1.0
        } else {
            0.0
        };
        pd[10] = if valuation.is_final_combat { 1.0 } else { 0.0 };
        pot_tok_i += 1;
    }

    // 6. Legal actions + exact entity pointers into H[0..48]
    let n_act = actions.len().min(MAX_ACTIONS);
    obs.n_act = n_act as u16;
    let find_hand_tok = |uid: u32| -> i8 {
        for &(u, t) in &hand_uid_to_tok[..hand_mapped] {
            if u == uid {
                return t;
            }
        }
        -1
    };
    let mut sel_ptr_cache = engine::SelectionPolicyCache::default();
    for (ai, (&act, ea)) in actions
        .iter()
        .zip(v7_actions.iter())
        .take(n_act)
        .enumerate()
    {
        obs.act_dense[ai] = ea.dense;
        obs.act_ids[ai] = [
            ea.card_id as i16,
            ea.select_card_id as i16,
            ea.potion_id as i16,
            ea.target_monster_kind as i16,
        ];
        let mut ptrs = [-1i8; 4]; // [ptr_hand, ptr_mon, ptr_pot, ptr_sel]
        match act {
            Action::Play {
                uid,
                target,
                selection,
            } => {
                ptrs[0] = find_hand_tok(uid);
                if let Some(t) = target
                    && (t as usize) < monster_roster_to_tok.len()
                {
                    ptrs[1] = monster_roster_to_tok[t as usize];
                }
                if let Some(sel_uid) = selection.get() {
                    ptrs[3] = find_hand_tok(sel_uid);
                }
            }
            Action::UsePotion { slot, target } => {
                if (slot as usize) < potion_slot_to_tok.len() {
                    ptrs[2] = potion_slot_to_tok[slot as usize];
                }
                if let Some(t) = target
                    && (t as usize) < monster_roster_to_tok.len()
                {
                    ptrs[1] = monster_roster_to_tok[t as usize];
                }
            }
            Action::Select {
                answer: SelectionAnswer::CardUid(uid),
            } => {
                ptrs[0] = find_hand_tok(uid);
            }
            Action::Select {
                answer: answer @ SelectionAnswer::OptionIndex(_),
            } => {
                // Populate hand-token pointers for Hand-pile `OptionIndex`
                // selections (`GamblingChip`, `Guards`, `ToastyMittens`,
                // `Prepared+`, `Purity`, `Ashwater`, `GamblersBrew`,
                // `TurnStartHandChoice`, `Glimmer`, `HandCap`, `Program` on
                // Hand) so the Entity Transformer can cross-attend directly to
                // the selected Hand card token(s) without changing wire dims.
                if let Some(opt) = engine::selection_policy_cards_cached(
                    state,
                    catalog,
                    answer,
                    &mut sel_ptr_cache,
                ) && opt.pile == PileId::Hand
                    && opt.len > 0
                {
                    let cards = opt.as_slice();
                    ptrs[0] = find_hand_tok(cards[0].uid);
                    if cards.len() >= 2 {
                        ptrs[3] = find_hand_tok(cards[1].uid);
                    }
                }
            }
            Action::EndTurn => {}
        }
        obs.act_ptrs[ai] = ptrs;
    }

    obs
}

// ============================================================================
// Pure-Rust Compact Entity Transformer Inference (f32 + per-row int8, SIMD)
// ============================================================================

/// Linear matrix stored either in `f32` or per-row symmetric `i8` (`scale[r] * q[r, c]`).
#[derive(Clone, Debug)]
pub enum WeightMatrix {
    F32 {
        rows: usize,
        cols: usize,
        data: Vec<f32>,
    },
    I8 {
        rows: usize,
        cols: usize,
        data: Vec<i8>,
        scales: Vec<f32>,
    },
}

impl WeightMatrix {
    #[inline]
    pub fn rows(&self) -> usize {
        match self {
            Self::F32 { rows, .. } | Self::I8 { rows, .. } => *rows,
        }
    }
    #[inline]
    pub fn cols(&self) -> usize {
        match self {
            Self::F32 { cols, .. } | Self::I8 { cols, .. } => *cols,
        }
    }

    /// Quantize an `F32` weight matrix to per-row symmetric `I8` (`[-127, 127]`).
    #[must_use]
    pub fn to_i8(&self) -> Self {
        match self {
            Self::I8 { .. } => self.clone(),
            Self::F32 { rows, cols, data } => {
                let mut q = vec![0i8; rows * cols];
                let mut scales = vec![0.0f32; *rows];
                for r in 0..*rows {
                    let row = &data[r * cols..(r + 1) * cols];
                    let max_abs = row.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
                    let scale = if max_abs > 1e-12 {
                        max_abs / 127.0
                    } else {
                        0.0
                    };
                    scales[r] = scale;
                    if scale > 0.0 {
                        let inv = 1.0 / scale;
                        let dst = &mut q[r * cols..(r + 1) * cols];
                        for (d, &v) in dst.iter_mut().zip(row.iter()) {
                            *d = (v * inv).round().clamp(-127.0, 127.0) as i8;
                        }
                    }
                }
                Self::I8 {
                    rows: *rows,
                    cols: *cols,
                    data: q,
                    scales,
                }
            }
        }
    }

    /// Add embedding row `row_idx * weight` into `dst` (`dst.len() == cols`).
    #[inline]
    pub fn add_scaled_row(&self, row_idx: usize, scale_mult: f32, dst: &mut [f32]) {
        match self {
            Self::F32 { rows, cols, data } => {
                if row_idx >= *rows {
                    return;
                }
                let src = &data[row_idx * cols..(row_idx + 1) * cols];
                for (d, &s) in dst.iter_mut().zip(src.iter()) {
                    *d += s * scale_mult;
                }
            }
            Self::I8 {
                rows,
                cols,
                data,
                scales,
            } => {
                if row_idx >= *rows {
                    return;
                }
                let eff = scales[row_idx] * scale_mult;
                let src = &data[row_idx * cols..(row_idx + 1) * cols];
                for (d, &s) in dst.iter_mut().zip(src.iter()) {
                    *d += f32::from(s) * eff;
                }
            }
        }
    }

    /// Compute `out[r] = dot(W[r], x) + bias[r]` (or `out[r] += dot(W[r], x)` when `accumulate`).
    #[inline]
    pub fn matvec(&self, x: &[f32], bias: Option<&[f32]>, out: &mut [f32], accumulate: bool) {
        match self {
            Self::F32 { rows, cols, data } => {
                debug_assert_eq!(x.len(), *cols);
                debug_assert_eq!(out.len(), *rows);
                let mut r = 0usize;
                while r + 4 <= *rows {
                    let r0 = &data[r * cols..(r + 1) * cols];
                    let r1 = &data[(r + 1) * cols..(r + 2) * cols];
                    let r2 = &data[(r + 2) * cols..(r + 3) * cols];
                    let r3 = &data[(r + 3) * cols..(r + 4) * cols];
                    let [d0, d1, d2, d3] = dot4_f32(r0, r1, r2, r3, x);
                    if accumulate {
                        out[r] += d0;
                        out[r + 1] += d1;
                        out[r + 2] += d2;
                        out[r + 3] += d3;
                    } else if let Some(b) = bias {
                        out[r] = d0 + b[r];
                        out[r + 1] = d1 + b[r + 1];
                        out[r + 2] = d2 + b[r + 2];
                        out[r + 3] = d3 + b[r + 3];
                    } else {
                        out[r] = d0;
                        out[r + 1] = d1;
                        out[r + 2] = d2;
                        out[r + 3] = d3;
                    }
                    r += 4;
                }
                while r < *rows {
                    let d = dot_f32(&data[r * cols..(r + 1) * cols], x);
                    if accumulate {
                        out[r] += d;
                    } else if let Some(b) = bias {
                        out[r] = d + b[r];
                    } else {
                        out[r] = d;
                    }
                    r += 1;
                }
            }
            Self::I8 {
                rows,
                cols,
                data,
                scales,
            } => {
                debug_assert_eq!(x.len(), *cols);
                debug_assert_eq!(out.len(), *rows);
                let mut r = 0usize;
                while r + 4 <= *rows {
                    let r0 = &data[r * cols..(r + 1) * cols];
                    let r1 = &data[(r + 1) * cols..(r + 2) * cols];
                    let r2 = &data[(r + 2) * cols..(r + 3) * cols];
                    let r3 = &data[(r + 3) * cols..(r + 4) * cols];
                    let [d0, d1, d2, d3] = dot4_i8_f32(r0, r1, r2, r3, x);
                    let v0 = d0 * scales[r];
                    let v1 = d1 * scales[r + 1];
                    let v2 = d2 * scales[r + 2];
                    let v3 = d3 * scales[r + 3];
                    if accumulate {
                        out[r] += v0;
                        out[r + 1] += v1;
                        out[r + 2] += v2;
                        out[r + 3] += v3;
                    } else if let Some(b) = bias {
                        out[r] = v0 + b[r];
                        out[r + 1] = v1 + b[r + 1];
                        out[r + 2] = v2 + b[r + 2];
                        out[r + 3] = v3 + b[r + 3];
                    } else {
                        out[r] = v0;
                        out[r + 1] = v1;
                        out[r + 2] = v2;
                        out[r + 3] = v3;
                    }
                    r += 4;
                }
                while r < *rows {
                    let v = dot_i8_f32(&data[r * cols..(r + 1) * cols], x) * scales[r];
                    if accumulate {
                        out[r] += v;
                    } else if let Some(b) = bias {
                        out[r] = v + b[r];
                    } else {
                        out[r] = v;
                    }
                    r += 1;
                }
            }
        }
    }
}

#[inline(always)]
fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    let mut s = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        s += x * y;
    }
    s
}

#[inline(always)]
fn dot4_f32(r0: &[f32], r1: &[f32], r2: &[f32], r3: &[f32], x: &[f32]) -> [f32; 4] {
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    unsafe {
        use std::arch::aarch64::{vaddq_f32, vaddvq_f32, vdupq_n_f32, vfmaq_f32, vld1q_f32};
        let n = x.len();
        let chunks8 = n / 8;
        let mut a0 = vdupq_n_f32(0.0);
        let mut a1 = vdupq_n_f32(0.0);
        let mut a2 = vdupq_n_f32(0.0);
        let mut a3 = vdupq_n_f32(0.0);
        let mut b0 = vdupq_n_f32(0.0);
        let mut b1 = vdupq_n_f32(0.0);
        let mut b2 = vdupq_n_f32(0.0);
        let mut b3 = vdupq_n_f32(0.0);
        let px = x.as_ptr();
        let p0 = r0.as_ptr();
        let p1 = r1.as_ptr();
        let p2 = r2.as_ptr();
        let p3 = r3.as_ptr();
        for c in 0..chunks8 {
            let off = c * 8;
            let vx0 = vld1q_f32(px.add(off));
            let vx1 = vld1q_f32(px.add(off + 4));
            a0 = vfmaq_f32(a0, vld1q_f32(p0.add(off)), vx0);
            b0 = vfmaq_f32(b0, vld1q_f32(p0.add(off + 4)), vx1);
            a1 = vfmaq_f32(a1, vld1q_f32(p1.add(off)), vx0);
            b1 = vfmaq_f32(b1, vld1q_f32(p1.add(off + 4)), vx1);
            a2 = vfmaq_f32(a2, vld1q_f32(p2.add(off)), vx0);
            b2 = vfmaq_f32(b2, vld1q_f32(p2.add(off + 4)), vx1);
            a3 = vfmaq_f32(a3, vld1q_f32(p3.add(off)), vx0);
            b3 = vfmaq_f32(b3, vld1q_f32(p3.add(off + 4)), vx1);
        }
        let mut out = [
            vaddvq_f32(vaddq_f32(a0, b0)),
            vaddvq_f32(vaddq_f32(a1, b1)),
            vaddvq_f32(vaddq_f32(a2, b2)),
            vaddvq_f32(vaddq_f32(a3, b3)),
        ];
        for i in (chunks8 * 8)..n {
            let xi = *px.add(i);
            out[0] += *p0.add(i) * xi;
            out[1] += *p1.add(i) * xi;
            out[2] += *p2.add(i) * xi;
            out[3] += *p3.add(i) * xi;
        }
        out
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    unsafe {
        use std::arch::wasm32::{f32x4_add, f32x4_extract_lane, f32x4_mul, f32x4_splat, v128_load};
        let n = x.len();
        let chunks = n / 4;
        let mut a0 = f32x4_splat(0.0);
        let mut a1 = f32x4_splat(0.0);
        let mut a2 = f32x4_splat(0.0);
        let mut a3 = f32x4_splat(0.0);
        let px = x.as_ptr();
        let p0 = r0.as_ptr();
        let p1 = r1.as_ptr();
        let p2 = r2.as_ptr();
        let p3 = r3.as_ptr();
        for c in 0..chunks {
            let off = c * 4;
            let vx = v128_load(px.add(off).cast());
            a0 = f32x4_add(a0, f32x4_mul(v128_load(p0.add(off).cast()), vx));
            a1 = f32x4_add(a1, f32x4_mul(v128_load(p1.add(off).cast()), vx));
            a2 = f32x4_add(a2, f32x4_mul(v128_load(p2.add(off).cast()), vx));
            a3 = f32x4_add(a3, f32x4_mul(v128_load(p3.add(off).cast()), vx));
        }
        let hsum = |v| {
            (f32x4_extract_lane::<0>(v) + f32x4_extract_lane::<1>(v))
                + (f32x4_extract_lane::<2>(v) + f32x4_extract_lane::<3>(v))
        };
        let mut out = [hsum(a0), hsum(a1), hsum(a2), hsum(a3)];
        for i in (chunks * 4)..n {
            let xi = *px.add(i);
            out[0] += *p0.add(i) * xi;
            out[1] += *p1.add(i) * xi;
            out[2] += *p2.add(i) * xi;
            out[3] += *p3.add(i) * xi;
        }
        out
    }
    #[cfg(not(any(
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128")
    )))]
    {
        let mut s = [0.0f32; 4];
        for i in 0..x.len() {
            let xi = x[i];
            s[0] += r0[i] * xi;
            s[1] += r1[i] * xi;
            s[2] += r2[i] * xi;
            s[3] += r3[i] * xi;
        }
        s
    }
}

#[inline(always)]
fn dot_i8_f32(a: &[i8], b: &[f32]) -> f32 {
    let mut s = 0.0f32;
    for (&q, &y) in a.iter().zip(b.iter()) {
        s += f32::from(q) * y;
    }
    s
}

#[inline(always)]
fn dot4_i8_f32(r0: &[i8], r1: &[i8], r2: &[i8], r3: &[i8], x: &[f32]) -> [f32; 4] {
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    unsafe {
        use std::arch::aarch64::{
            vaddvq_f32, vcvtq_f32_s32, vdupq_n_f32, vfmaq_f32, vget_high_s16, vget_low_s16,
            vld1_s8, vld1q_f32, vmovl_s8, vmovl_s16,
        };
        let n = x.len();
        let chunks = n / 8;
        let mut a0 = vdupq_n_f32(0.0);
        let mut a1 = vdupq_n_f32(0.0);
        let mut a2 = vdupq_n_f32(0.0);
        let mut a3 = vdupq_n_f32(0.0);
        let px = x.as_ptr();
        let p0 = r0.as_ptr();
        let p1 = r1.as_ptr();
        let p2 = r2.as_ptr();
        let p3 = r3.as_ptr();
        for c in 0..chunks {
            let off = c * 8;
            let vx0 = vld1q_f32(px.add(off));
            let vx1 = vld1q_f32(px.add(off + 4));
            let q0 = vmovl_s8(vld1_s8(p0.add(off)));
            a0 = vfmaq_f32(a0, vcvtq_f32_s32(vmovl_s16(vget_low_s16(q0))), vx0);
            a0 = vfmaq_f32(a0, vcvtq_f32_s32(vmovl_s16(vget_high_s16(q0))), vx1);
            let q1 = vmovl_s8(vld1_s8(p1.add(off)));
            a1 = vfmaq_f32(a1, vcvtq_f32_s32(vmovl_s16(vget_low_s16(q1))), vx0);
            a1 = vfmaq_f32(a1, vcvtq_f32_s32(vmovl_s16(vget_high_s16(q1))), vx1);
            let q2 = vmovl_s8(vld1_s8(p2.add(off)));
            a2 = vfmaq_f32(a2, vcvtq_f32_s32(vmovl_s16(vget_low_s16(q2))), vx0);
            a2 = vfmaq_f32(a2, vcvtq_f32_s32(vmovl_s16(vget_high_s16(q2))), vx1);
            let q3 = vmovl_s8(vld1_s8(p3.add(off)));
            a3 = vfmaq_f32(a3, vcvtq_f32_s32(vmovl_s16(vget_low_s16(q3))), vx0);
            a3 = vfmaq_f32(a3, vcvtq_f32_s32(vmovl_s16(vget_high_s16(q3))), vx1);
        }
        let mut out = [
            vaddvq_f32(a0),
            vaddvq_f32(a1),
            vaddvq_f32(a2),
            vaddvq_f32(a3),
        ];
        for i in (chunks * 8)..n {
            let xi = *px.add(i);
            out[0] += f32::from(*p0.add(i)) * xi;
            out[1] += f32::from(*p1.add(i)) * xi;
            out[2] += f32::from(*p2.add(i)) * xi;
            out[3] += f32::from(*p3.add(i)) * xi;
        }
        out
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    unsafe {
        use std::arch::wasm32::{
            f32x4_add, f32x4_convert_i32x4, f32x4_extract_lane, f32x4_mul, f32x4_splat,
            i16x8_extend_high_i8x16, i16x8_extend_low_i8x16, i32x4_extend_high_i16x8,
            i32x4_extend_low_i16x8, v128_load,
        };
        let n = x.len();
        let chunks = n / 16;
        let mut a0 = f32x4_splat(0.0);
        let mut a1 = f32x4_splat(0.0);
        let mut a2 = f32x4_splat(0.0);
        let mut a3 = f32x4_splat(0.0);
        let px = x.as_ptr();
        let p0 = r0.as_ptr();
        let p1 = r1.as_ptr();
        let p2 = r2.as_ptr();
        let p3 = r3.as_ptr();
        for c in 0..chunks {
            let off = c * 16;
            let vx0 = v128_load(px.add(off).cast());
            let vx1 = v128_load(px.add(off + 4).cast());
            let vx2 = v128_load(px.add(off + 8).cast());
            let vx3 = v128_load(px.add(off + 12).cast());
            macro_rules! accum16 {
                ($acc:ident, $ptr:ident) => {{
                    let raw = v128_load($ptr.add(off).cast());
                    let lo16 = i16x8_extend_low_i8x16(raw);
                    let hi16 = i16x8_extend_high_i8x16(raw);
                    $acc = f32x4_add(
                        $acc,
                        f32x4_mul(f32x4_convert_i32x4(i32x4_extend_low_i16x8(lo16)), vx0),
                    );
                    $acc = f32x4_add(
                        $acc,
                        f32x4_mul(f32x4_convert_i32x4(i32x4_extend_high_i16x8(lo16)), vx1),
                    );
                    $acc = f32x4_add(
                        $acc,
                        f32x4_mul(f32x4_convert_i32x4(i32x4_extend_low_i16x8(hi16)), vx2),
                    );
                    $acc = f32x4_add(
                        $acc,
                        f32x4_mul(f32x4_convert_i32x4(i32x4_extend_high_i16x8(hi16)), vx3),
                    );
                }};
            }
            accum16!(a0, p0);
            accum16!(a1, p1);
            accum16!(a2, p2);
            accum16!(a3, p3);
        }
        let hsum = |v| {
            (f32x4_extract_lane::<0>(v) + f32x4_extract_lane::<1>(v))
                + (f32x4_extract_lane::<2>(v) + f32x4_extract_lane::<3>(v))
        };
        let mut out = [hsum(a0), hsum(a1), hsum(a2), hsum(a3)];
        for i in (chunks * 16)..n {
            let xi = *px.add(i);
            out[0] += f32::from(*p0.add(i)) * xi;
            out[1] += f32::from(*p1.add(i)) * xi;
            out[2] += f32::from(*p2.add(i)) * xi;
            out[3] += f32::from(*p3.add(i)) * xi;
        }
        out
    }
    #[cfg(not(any(
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "wasm32", target_feature = "simd128")
    )))]
    {
        let mut s = [0.0f32; 4];
        for i in 0..x.len() {
            let xi = x[i];
            s[0] += f32::from(r0[i]) * xi;
            s[1] += f32::from(r1[i]) * xi;
            s[2] += f32::from(r2[i]) * xi;
            s[3] += f32::from(r3[i]) * xi;
        }
        s
    }
}

#[derive(Clone, Debug)]
pub struct TransformerBlockWeights {
    pub ln1_g: Vec<f32>,      // [d_model]
    pub w_qkv: WeightMatrix,  // [3*d_model, d_model]
    pub w_o: WeightMatrix,    // [d_model, d_model]
    pub ln2_g: Vec<f32>,      // [d_model]
    pub w_ff12: WeightMatrix, // [2*ff_dim, d_model]
    pub w_ff3: WeightMatrix,  // [d_model, ff_dim]
}

/// Complete deployed Entity Transformer weights (strictly observation-only, zero privileged params).
/// Supports both legacy `ETW1` (`schema_version == 1`) and `ETW2` (`schema_version == 2`).
#[derive(Clone, Debug)]
pub struct EntityTransformerWeights {
    pub schema_version: u32,
    pub d_model: usize,
    pub n_layers: usize,
    pub n_heads: usize,
    pub ff_dim: usize,
    pub val_hidden: usize,
    pub card_vocab: usize,
    pub power_vocab: usize,
    pub monster_vocab: usize,
    pub relic_vocab: usize,
    pub potion_vocab: usize,
    pub enchant_vocab: usize,

    // Shared embeddings
    pub e_card: WeightMatrix,    // [card_vocab, 64]
    pub e_power: WeightMatrix,   // [power_vocab, 48]
    pub e_monster: WeightMatrix, // [monster_vocab, 48]
    pub e_relic: WeightMatrix,   // [relic_vocab, 48]
    pub e_potion: WeightMatrix,  // [potion_vocab, 32]
    pub e_enchant: WeightMatrix, // [enchant_vocab, 16]
    pub e_tok_type: Vec<f32>,    // [TOK_TYPES * d_model]

    // Token input projections
    pub w_glob: WeightMatrix, // [d_model, GLOB_IN_DIM=352]
    pub b_glob: Vec<f32>,     // [d_model]
    pub w_card: WeightMatrix, // [d_model, CARD_IN_DIM=112]
    pub b_card: Vec<f32>,     // [d_model]
    pub w_mon: WeightMatrix,  // [d_model, MON_IN_DIM=128]
    pub b_mon: Vec<f32>,      // [d_model]
    pub w_pile: WeightMatrix, // [d_model, PILE_IN_DIM=96]
    pub b_pile: Vec<f32>,     // [d_model]
    pub w_rel: WeightMatrix,  // [d_model, REL_IN_DIM=80]
    pub b_rel: Vec<f32>,      // [d_model]
    pub w_pot: WeightMatrix,  // [d_model, POT_IN_DIM=64]
    pub b_pot: Vec<f32>,      // [d_model]

    // Transformer blocks + final norm
    pub blocks: Vec<TransformerBlockWeights>,
    pub ln_final_g: Vec<f32>, // [d_model]

    // Action pointer + cross-attention + DeepSets policy head
    pub w_act_in: WeightMatrix,   // [d_model, ACT_IN_DIM=256]
    pub b_act_in: Vec<f32>,       // [d_model]
    pub w_act_cls: WeightMatrix,  // [d_model, d_model]
    pub w_ptr_hand: WeightMatrix, // [d_model, d_model]
    pub w_ptr_mon: WeightMatrix,  // [d_model, d_model]
    pub w_ptr_pot: WeightMatrix,  // [d_model, d_model]
    pub w_ptr_sel: WeightMatrix,  // [d_model, d_model]
    pub act_ln_g: Vec<f32>,       // [d_model]
    pub w_ca_q: WeightMatrix,     // [d_model, d_model]
    pub w_ca_k: WeightMatrix,     // [d_model, d_model]
    pub w_ca_v: WeightMatrix,     // [d_model, d_model]
    pub w_ca_o: WeightMatrix,     // [d_model, d_model]
    pub w_act_ctx: WeightMatrix,  // [d_model, 2*d_model]
    pub act_ln2_g: Vec<f32>,      // [d_model]
    pub w_pol12: WeightMatrix,    // [2*d_model, d_model]
    pub w_pol_out: Vec<f32>,      // [d_model]
    pub b_pol_out: f32,

    // Observation-only calibrated value head
    pub val_ln_g: Vec<f32>,    // [4*d_model]
    pub w_val12: WeightMatrix, // [2*val_hidden, 4*d_model]
    pub b_val12: Vec<f32>,     // [2*val_hidden]
    pub w_val_out: Vec<f32>,   // [3 * val_hidden]
    pub b_val_out: [f32; 3],

    // Optional ETW2 categorical remaining-HP histogram head (HL-Gauss cross-entropy, 41 bins)
    pub hist_bins: usize,
    pub w_hist_out: Vec<f32>, // [hist_bins * val_hidden]
    pub b_hist_out: Vec<f32>, // [hist_bins]
}

struct BinReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn read_u32(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.buf.len() {
            return Err("unexpected EOF reading u32".into());
        }
        let v = u32::from_le_bytes(self.buf[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(v)
    }
    fn read_u8(&mut self) -> Result<u8, String> {
        if self.pos >= self.buf.len() {
            return Err("unexpected EOF reading u8".into());
        }
        let v = self.buf[self.pos];
        self.pos += 1;
        Ok(v)
    }
    fn read_f32_vec(&mut self, n: usize) -> Result<Vec<f32>, String> {
        let bytes = n
            .checked_mul(4)
            .ok_or_else(|| format!("overflow reading {n} f32s"))?;
        if self.pos.saturating_add(bytes) > self.buf.len() {
            return Err(format!("unexpected EOF reading {n} f32s"));
        }
        let mut out = Vec::with_capacity(n);
        for chunk in self.buf[self.pos..self.pos + bytes].chunks_exact(4) {
            out.push(f32::from_le_bytes(chunk.try_into().unwrap()));
        }
        self.pos += bytes;
        Ok(out)
    }
    fn read_matrix(
        &mut self,
        rows: usize,
        cols: usize,
        dequant_f32: bool,
    ) -> Result<WeightMatrix, String> {
        let kind = self.read_u8()?;
        let r = self.read_u32()? as usize;
        let c = self.read_u32()? as usize;
        if r != rows || c != cols {
            return Err(format!(
                "matrix shape mismatch: got ({r},{c}), expected ({rows},{cols})"
            ));
        }
        let n = rows
            .checked_mul(cols)
            .ok_or_else(|| format!("matrix size overflow ({rows},{cols})"))?;
        match kind {
            0 => {
                let data = self.read_f32_vec(n)?;
                Ok(WeightMatrix::F32 { rows, cols, data })
            }
            1 => {
                let scales = self.read_f32_vec(rows)?;
                if self.pos.saturating_add(n) > self.buf.len() {
                    return Err("unexpected EOF reading i8 matrix".into());
                }
                let raw = &self.buf[self.pos..self.pos + n];
                self.pos += n;
                if dequant_f32 {
                    let mut data = Vec::with_capacity(n);
                    for (r_idx, &scale) in scales.iter().enumerate() {
                        let row = &raw[r_idx * cols..(r_idx + 1) * cols];
                        for &b in row {
                            data.push(f32::from(b as i8) * scale);
                        }
                    }
                    Ok(WeightMatrix::F32 { rows, cols, data })
                } else {
                    let data: Vec<i8> = raw.iter().map(|&b| b as i8).collect();
                    Ok(WeightMatrix::I8 {
                        rows,
                        cols,
                        data,
                        scales,
                    })
                }
            }
            other => Err(format!("unknown matrix kind {other}")),
        }
    }
}

fn write_u32_le(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn write_f32_slice_le(out: &mut Vec<u8>, vals: &[f32]) {
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn write_matrix_le(out: &mut Vec<u8>, m: &WeightMatrix) {
    match m {
        WeightMatrix::F32 { rows, cols, data } => {
            out.push(0);
            write_u32_le(out, *rows as u32);
            write_u32_le(out, *cols as u32);
            write_f32_slice_le(out, data);
        }
        WeightMatrix::I8 {
            rows,
            cols,
            data,
            scales,
        } => {
            out.push(1);
            write_u32_le(out, *rows as u32);
            write_u32_le(out, *cols as u32);
            write_f32_slice_le(out, scales);
            out.extend(data.iter().map(|&v| v as u8));
        }
    }
}

impl EntityTransformerWeights {
    /// Load binary `ETW1` weights, preserving `f32` or per-row symmetric `i8` storage.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Self::from_bytes_inner(bytes, false)
    }

    /// Load binary `ETW1` weights, dequantizing any per-row symmetric `i8`
    /// matrices directly into `f32` on load (#4435: unlocks the `1.095 ms/eval`
    /// V8 WASM `+simd128` fast path from a `1.11 MiB` gz `i8` download without
    /// double-allocating `i8` and `f32` buffers).
    pub fn from_bytes_f32(bytes: &[u8]) -> Result<Self, String> {
        Self::from_bytes_inner(bytes, true)
    }

    fn from_bytes_inner(bytes: &[u8], dequant_f32: bool) -> Result<Self, String> {
        let mut r = BinReader::new(bytes);
        let magic = r.read_u32()?;
        let version = r.read_u32()?;
        let schema_version = match (magic, version) {
            (ETW_MAGIC, 1) => 1,
            (ETW2_MAGIC, 2) | (ETW_MAGIC, 2) => 2,
            _ => {
                return Err(format!(
                    "unsupported ETW header: magic={magic:#x} version={version}"
                ));
            }
        };
        let tok_types = if schema_version == 1 {
            TOK_TYPES_V1
        } else {
            TOK_TYPES
        };
        let glob_in_dim = if schema_version == 1 {
            GLOB_IN_DIM_V1
        } else {
            GLOB_IN_DIM
        };
        let d_model = r.read_u32()? as usize;
        let n_layers = r.read_u32()? as usize;
        let n_heads = r.read_u32()? as usize;
        let ff_dim = r.read_u32()? as usize;
        let val_hidden = r.read_u32()? as usize;
        let card_vocab = r.read_u32()? as usize;
        let power_vocab = r.read_u32()? as usize;
        let monster_vocab = r.read_u32()? as usize;
        let relic_vocab = r.read_u32()? as usize;
        let potion_vocab = r.read_u32()? as usize;
        let enchant_vocab = r.read_u32()? as usize;
        if d_model == 0
            || d_model > 1024
            || !d_model.is_multiple_of(8)
            || n_heads == 0
            || !d_model.is_multiple_of(n_heads)
            || n_layers == 0
            || n_layers > 32
            || ff_dim == 0
            || ff_dim > 4096
            || !ff_dim.is_multiple_of(8)
            || val_hidden == 0
            || val_hidden > 2048
            || !val_hidden.is_multiple_of(8)
            || card_vocab > 16_384
            || power_vocab > 16_384
            || monster_vocab > 16_384
            || relic_vocab > 16_384
            || potion_vocab > 16_384
            || enchant_vocab > 16_384
        {
            return Err(format!(
                "invalid ETW{schema_version} dimensions: d_model={d_model} n_layers={n_layers} n_heads={n_heads} ff_dim={ff_dim} val_hidden={val_hidden}"
            ));
        }

        let e_card = r.read_matrix(card_vocab, E_CARD_DIM, dequant_f32)?;
        let e_power = r.read_matrix(power_vocab, E_POWER_DIM, dequant_f32)?;
        let e_monster = r.read_matrix(monster_vocab, E_MONSTER_DIM, dequant_f32)?;
        let e_relic = r.read_matrix(relic_vocab, E_RELIC_DIM, dequant_f32)?;
        let e_potion = r.read_matrix(potion_vocab, E_POTION_DIM, dequant_f32)?;
        let e_enchant = r.read_matrix(enchant_vocab, E_ENCHANT_DIM, dequant_f32)?;
        let e_tok_type = r.read_f32_vec(tok_types * d_model)?;

        let w_glob = r.read_matrix(d_model, glob_in_dim, dequant_f32)?;
        let b_glob = r.read_f32_vec(d_model)?;
        let w_card = r.read_matrix(d_model, CARD_IN_DIM, dequant_f32)?;
        let b_card = r.read_f32_vec(d_model)?;
        let w_mon = r.read_matrix(d_model, MON_IN_DIM, dequant_f32)?;
        let b_mon = r.read_f32_vec(d_model)?;
        let w_pile = r.read_matrix(d_model, PILE_IN_DIM, dequant_f32)?;
        let b_pile = r.read_f32_vec(d_model)?;
        let w_rel = r.read_matrix(d_model, REL_IN_DIM, dequant_f32)?;
        let b_rel = r.read_f32_vec(d_model)?;
        let w_pot = r.read_matrix(d_model, POT_IN_DIM, dequant_f32)?;
        let b_pot = r.read_f32_vec(d_model)?;

        let mut blocks = Vec::with_capacity(n_layers);
        for _ in 0..n_layers {
            let ln1_g = r.read_f32_vec(d_model)?;
            let w_qkv = r.read_matrix(3 * d_model, d_model, dequant_f32)?;
            let w_o = r.read_matrix(d_model, d_model, dequant_f32)?;
            let ln2_g = r.read_f32_vec(d_model)?;
            let w_ff12 = r.read_matrix(2 * ff_dim, d_model, dequant_f32)?;
            let w_ff3 = r.read_matrix(d_model, ff_dim, dequant_f32)?;
            blocks.push(TransformerBlockWeights {
                ln1_g,
                w_qkv,
                w_o,
                ln2_g,
                w_ff12,
                w_ff3,
            });
        }
        let ln_final_g = r.read_f32_vec(d_model)?;

        let w_act_in = r.read_matrix(d_model, ACT_IN_DIM, dequant_f32)?;
        let b_act_in = r.read_f32_vec(d_model)?;
        let w_act_cls = r.read_matrix(d_model, d_model, dequant_f32)?;
        let w_ptr_hand = r.read_matrix(d_model, d_model, dequant_f32)?;
        let w_ptr_mon = r.read_matrix(d_model, d_model, dequant_f32)?;
        let w_ptr_pot = r.read_matrix(d_model, d_model, dequant_f32)?;
        let w_ptr_sel = r.read_matrix(d_model, d_model, dequant_f32)?;
        let act_ln_g = r.read_f32_vec(d_model)?;
        let w_ca_q = r.read_matrix(d_model, d_model, dequant_f32)?;
        let w_ca_k = r.read_matrix(d_model, d_model, dequant_f32)?;
        let w_ca_v = r.read_matrix(d_model, d_model, dequant_f32)?;
        let w_ca_o = r.read_matrix(d_model, d_model, dequant_f32)?;
        let w_act_ctx = r.read_matrix(d_model, 2 * d_model, dequant_f32)?;
        let act_ln2_g = r.read_f32_vec(d_model)?;
        let w_pol12 = r.read_matrix(2 * d_model, d_model, dequant_f32)?;
        let w_pol_out = r.read_f32_vec(d_model)?;
        let b_pol_out_v = r.read_f32_vec(1)?;

        let val_ln_g = r.read_f32_vec(4 * d_model)?;
        let w_val12 = r.read_matrix(2 * val_hidden, 4 * d_model, dequant_f32)?;
        let b_val12 = r.read_f32_vec(2 * val_hidden)?;
        let w_val_out = r.read_f32_vec(3 * val_hidden)?;
        let b_val_out_v = r.read_f32_vec(3)?;

        // Optional trailing ETW2 categorical HP histogram head (backward-compatible with hist_bins=0)
        let (hist_bins, w_hist_out, b_hist_out) = if schema_version >= 2 && r.pos < r.buf.len() {
            let hb = r.read_u32()? as usize;
            if hb > MAX_HIST_BINS {
                return Err(format!("invalid hist_bins={hb} (max {MAX_HIST_BINS})"));
            }
            if hb > 0 {
                let wh = r.read_f32_vec(hb * val_hidden)?;
                let bh = r.read_f32_vec(hb)?;
                (hb, wh, bh)
            } else {
                (0, Vec::new(), Vec::new())
            }
        } else {
            (0, Vec::new(), Vec::new())
        };

        Ok(Self {
            schema_version,
            d_model,
            n_layers,
            n_heads,
            ff_dim,
            val_hidden,
            card_vocab,
            power_vocab,
            monster_vocab,
            relic_vocab,
            potion_vocab,
            enchant_vocab,
            e_card,
            e_power,
            e_monster,
            e_relic,
            e_potion,
            e_enchant,
            e_tok_type,
            w_glob,
            b_glob,
            w_card,
            b_card,
            w_mon,
            b_mon,
            w_pile,
            b_pile,
            w_rel,
            b_rel,
            w_pot,
            b_pot,
            blocks,
            ln_final_g,
            w_act_in,
            b_act_in,
            w_act_cls,
            w_ptr_hand,
            w_ptr_mon,
            w_ptr_pot,
            w_ptr_sel,
            act_ln_g,
            w_ca_q,
            w_ca_k,
            w_ca_v,
            w_ca_o,
            w_act_ctx,
            act_ln2_g,
            w_pol12,
            w_pol_out,
            b_pol_out: b_pol_out_v[0],
            val_ln_g,
            w_val12,
            b_val12,
            w_val_out,
            b_val_out: [b_val_out_v[0], b_val_out_v[1], b_val_out_v[2]],
            hist_bins,
            w_hist_out,
            b_hist_out,
        })
    }

    /// Serialize weights to `ETW1` (`schema_version == 1`) or `ETW2` (`schema_version == 2`) binary wire format.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.schema_version == 1 {
            write_u32_le(&mut out, ETW_MAGIC);
            write_u32_le(&mut out, 1);
        } else {
            write_u32_le(&mut out, ETW2_MAGIC);
            write_u32_le(&mut out, 2);
        }
        write_u32_le(&mut out, self.d_model as u32);
        write_u32_le(&mut out, self.n_layers as u32);
        write_u32_le(&mut out, self.n_heads as u32);
        write_u32_le(&mut out, self.ff_dim as u32);
        write_u32_le(&mut out, self.val_hidden as u32);
        write_u32_le(&mut out, self.card_vocab as u32);
        write_u32_le(&mut out, self.power_vocab as u32);
        write_u32_le(&mut out, self.monster_vocab as u32);
        write_u32_le(&mut out, self.relic_vocab as u32);
        write_u32_le(&mut out, self.potion_vocab as u32);
        write_u32_le(&mut out, self.enchant_vocab as u32);

        write_matrix_le(&mut out, &self.e_card);
        write_matrix_le(&mut out, &self.e_power);
        write_matrix_le(&mut out, &self.e_monster);
        write_matrix_le(&mut out, &self.e_relic);
        write_matrix_le(&mut out, &self.e_potion);
        write_matrix_le(&mut out, &self.e_enchant);
        write_f32_slice_le(&mut out, &self.e_tok_type);

        write_matrix_le(&mut out, &self.w_glob);
        write_f32_slice_le(&mut out, &self.b_glob);
        write_matrix_le(&mut out, &self.w_card);
        write_f32_slice_le(&mut out, &self.b_card);
        write_matrix_le(&mut out, &self.w_mon);
        write_f32_slice_le(&mut out, &self.b_mon);
        write_matrix_le(&mut out, &self.w_pile);
        write_f32_slice_le(&mut out, &self.b_pile);
        write_matrix_le(&mut out, &self.w_rel);
        write_f32_slice_le(&mut out, &self.b_rel);
        write_matrix_le(&mut out, &self.w_pot);
        write_f32_slice_le(&mut out, &self.b_pot);

        for b in &self.blocks {
            write_f32_slice_le(&mut out, &b.ln1_g);
            write_matrix_le(&mut out, &b.w_qkv);
            write_matrix_le(&mut out, &b.w_o);
            write_f32_slice_le(&mut out, &b.ln2_g);
            write_matrix_le(&mut out, &b.w_ff12);
            write_matrix_le(&mut out, &b.w_ff3);
        }
        write_f32_slice_le(&mut out, &self.ln_final_g);

        write_matrix_le(&mut out, &self.w_act_in);
        write_f32_slice_le(&mut out, &self.b_act_in);
        write_matrix_le(&mut out, &self.w_act_cls);
        write_matrix_le(&mut out, &self.w_ptr_hand);
        write_matrix_le(&mut out, &self.w_ptr_mon);
        write_matrix_le(&mut out, &self.w_ptr_pot);
        write_matrix_le(&mut out, &self.w_ptr_sel);
        write_f32_slice_le(&mut out, &self.act_ln_g);
        write_matrix_le(&mut out, &self.w_ca_q);
        write_matrix_le(&mut out, &self.w_ca_k);
        write_matrix_le(&mut out, &self.w_ca_v);
        write_matrix_le(&mut out, &self.w_ca_o);
        write_matrix_le(&mut out, &self.w_act_ctx);
        write_f32_slice_le(&mut out, &self.act_ln2_g);
        write_matrix_le(&mut out, &self.w_pol12);
        write_f32_slice_le(&mut out, &self.w_pol_out);
        write_f32_slice_le(&mut out, &[self.b_pol_out]);

        write_f32_slice_le(&mut out, &self.val_ln_g);
        write_matrix_le(&mut out, &self.w_val12);
        write_f32_slice_le(&mut out, &self.b_val12);
        write_f32_slice_le(&mut out, &self.w_val_out);
        write_f32_slice_le(&mut out, &self.b_val_out);
        if self.schema_version >= 2 && self.hist_bins > 0 {
            write_u32_le(&mut out, self.hist_bins as u32);
            write_f32_slice_le(&mut out, &self.w_hist_out);
            write_f32_slice_le(&mut out, &self.b_hist_out);
        }
        out
    }

    /// Quantize all linear & embedding weight matrices to per-row symmetric `i8`.
    #[must_use]
    pub fn quantize_i8(&self) -> Self {
        Self {
            schema_version: self.schema_version,
            d_model: self.d_model,
            n_layers: self.n_layers,
            n_heads: self.n_heads,
            ff_dim: self.ff_dim,
            val_hidden: self.val_hidden,
            card_vocab: self.card_vocab,
            power_vocab: self.power_vocab,
            monster_vocab: self.monster_vocab,
            relic_vocab: self.relic_vocab,
            potion_vocab: self.potion_vocab,
            enchant_vocab: self.enchant_vocab,
            e_card: self.e_card.to_i8(),
            e_power: self.e_power.to_i8(),
            e_monster: self.e_monster.to_i8(),
            e_relic: self.e_relic.to_i8(),
            e_potion: self.e_potion.to_i8(),
            e_enchant: self.e_enchant.to_i8(),
            e_tok_type: self.e_tok_type.clone(),
            w_glob: self.w_glob.to_i8(),
            b_glob: self.b_glob.clone(),
            w_card: self.w_card.to_i8(),
            b_card: self.b_card.clone(),
            w_mon: self.w_mon.to_i8(),
            b_mon: self.b_mon.clone(),
            w_pile: self.w_pile.to_i8(),
            b_pile: self.b_pile.clone(),
            w_rel: self.w_rel.to_i8(),
            b_rel: self.b_rel.clone(),
            w_pot: self.w_pot.to_i8(),
            b_pot: self.b_pot.clone(),
            blocks: self
                .blocks
                .iter()
                .map(|b| TransformerBlockWeights {
                    ln1_g: b.ln1_g.clone(),
                    w_qkv: b.w_qkv.to_i8(),
                    w_o: b.w_o.to_i8(),
                    ln2_g: b.ln2_g.clone(),
                    w_ff12: b.w_ff12.to_i8(),
                    w_ff3: b.w_ff3.to_i8(),
                })
                .collect(),
            ln_final_g: self.ln_final_g.clone(),
            w_act_in: self.w_act_in.to_i8(),
            b_act_in: self.b_act_in.clone(),
            w_act_cls: self.w_act_cls.to_i8(),
            w_ptr_hand: self.w_ptr_hand.to_i8(),
            w_ptr_mon: self.w_ptr_mon.to_i8(),
            w_ptr_pot: self.w_ptr_pot.to_i8(),
            w_ptr_sel: self.w_ptr_sel.to_i8(),
            act_ln_g: self.act_ln_g.clone(),
            w_ca_q: self.w_ca_q.to_i8(),
            w_ca_k: self.w_ca_k.to_i8(),
            w_ca_v: self.w_ca_v.to_i8(),
            w_ca_o: self.w_ca_o.to_i8(),
            w_act_ctx: self.w_act_ctx.to_i8(),
            act_ln2_g: self.act_ln2_g.clone(),
            w_pol12: self.w_pol12.to_i8(),
            w_pol_out: self.w_pol_out.clone(),
            b_pol_out: self.b_pol_out,
            val_ln_g: self.val_ln_g.clone(),
            w_val12: self.w_val12.to_i8(),
            b_val12: self.b_val12.clone(),
            w_val_out: self.w_val_out.clone(),
            b_val_out: self.b_val_out,
            hist_bins: self.hist_bins,
            w_hist_out: self.w_hist_out.clone(),
            b_hist_out: self.b_hist_out.clone(),
        }
    }

    /// Count total scalar parameters in this model.
    #[must_use]
    pub fn param_count(&self) -> usize {
        let msz = |m: &WeightMatrix| m.rows() * m.cols();
        let mut n = msz(&self.e_card)
            + msz(&self.e_power)
            + msz(&self.e_monster)
            + msz(&self.e_relic)
            + msz(&self.e_potion)
            + msz(&self.e_enchant)
            + self.e_tok_type.len()
            + msz(&self.w_glob)
            + self.b_glob.len()
            + msz(&self.w_card)
            + self.b_card.len()
            + msz(&self.w_mon)
            + self.b_mon.len()
            + msz(&self.w_pile)
            + self.b_pile.len()
            + msz(&self.w_rel)
            + self.b_rel.len()
            + msz(&self.w_pot)
            + self.b_pot.len()
            + self.ln_final_g.len()
            + msz(&self.w_act_in)
            + self.b_act_in.len()
            + msz(&self.w_act_cls)
            + msz(&self.w_ptr_hand)
            + msz(&self.w_ptr_mon)
            + msz(&self.w_ptr_pot)
            + msz(&self.w_ptr_sel)
            + self.act_ln_g.len()
            + msz(&self.w_ca_q)
            + msz(&self.w_ca_k)
            + msz(&self.w_ca_v)
            + msz(&self.w_ca_o)
            + msz(&self.w_act_ctx)
            + self.act_ln2_g.len()
            + msz(&self.w_pol12)
            + self.w_pol_out.len()
            + 1
            + self.val_ln_g.len()
            + msz(&self.w_val12)
            + self.b_val12.len()
            + self.w_val_out.len()
            + 3
            + self.w_hist_out.len()
            + self.b_hist_out.len();
        for b in &self.blocks {
            n += b.ln1_g.len()
                + msz(&b.w_qkv)
                + msz(&b.w_o)
                + b.ln2_g.len()
                + msz(&b.w_ff12)
                + msz(&b.w_ff3);
        }
        n
    }

    /// Create small deterministic random-like `ETW2` weights for unit tests & microbenchmarks.
    #[must_use]
    pub fn deterministic_test_weights(
        d_model: usize,
        n_layers: usize,
        n_heads: usize,
        ff_dim: usize,
    ) -> Self {
        Self::deterministic_test_weights_version(2, d_model, n_layers, n_heads, ff_dim)
    }

    /// Create small deterministic random-like `ETW1` weights for backward-compatibility tests.
    #[must_use]
    pub fn deterministic_test_weights_v1(
        d_model: usize,
        n_layers: usize,
        n_heads: usize,
        ff_dim: usize,
    ) -> Self {
        Self::deterministic_test_weights_version(1, d_model, n_layers, n_heads, ff_dim)
    }

    fn deterministic_test_weights_version(
        schema_version: u32,
        d_model: usize,
        n_layers: usize,
        n_heads: usize,
        ff_dim: usize,
    ) -> Self {
        let mut seed = 0x1234_5678_9abc_def0u64;
        fn next_f(seed: &mut u64, scale: f32) -> f32 {
            *seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let u = ((*seed >> 33) as f32) / (u32::MAX as f32) - 0.25;
            u * scale
        }
        fn mat(seed: &mut u64, rows: usize, cols: usize, scale: f32) -> WeightMatrix {
            let mut data = Vec::with_capacity(rows * cols);
            for _ in 0..(rows * cols) {
                data.push(next_f(seed, scale));
            }
            WeightMatrix::F32 { rows, cols, data }
        }
        fn vec_f(seed: &mut u64, n: usize, scale: f32) -> Vec<f32> {
            (0..n).map(|_| next_f(seed, scale)).collect()
        }
        let val_hidden = 2 * d_model;
        let tok_types = if schema_version == 1 {
            TOK_TYPES_V1
        } else {
            TOK_TYPES
        };
        let glob_in_dim = if schema_version == 1 {
            GLOB_IN_DIM_V1
        } else {
            GLOB_IN_DIM
        };
        let mut blocks = Vec::with_capacity(n_layers);
        for _ in 0..n_layers {
            blocks.push(TransformerBlockWeights {
                ln1_g: vec![1.0; d_model],
                w_qkv: mat(&mut seed, 3 * d_model, d_model, 0.05),
                w_o: mat(&mut seed, d_model, d_model, 0.05),
                ln2_g: vec![1.0; d_model],
                w_ff12: mat(&mut seed, 2 * ff_dim, d_model, 0.05),
                w_ff3: mat(&mut seed, d_model, ff_dim, 0.05),
            });
        }
        Self {
            schema_version,
            d_model,
            n_layers,
            n_heads,
            ff_dim,
            val_hidden,
            card_vocab: CardId::COUNT,
            power_vocab: PowerId::COUNT,
            monster_vocab: MonsterKind::COUNT,
            relic_vocab: RelicId::COUNT,
            potion_vocab: PotionId::COUNT,
            enchant_vocab: EnchantmentId::COUNT,
            e_card: mat(&mut seed, CardId::COUNT, E_CARD_DIM, 0.05),
            e_power: mat(&mut seed, PowerId::COUNT, E_POWER_DIM, 0.05),
            e_monster: mat(&mut seed, MonsterKind::COUNT, E_MONSTER_DIM, 0.05),
            e_relic: mat(&mut seed, RelicId::COUNT, E_RELIC_DIM, 0.05),
            e_potion: mat(&mut seed, PotionId::COUNT, E_POTION_DIM, 0.05),
            e_enchant: mat(&mut seed, EnchantmentId::COUNT, E_ENCHANT_DIM, 0.05),
            e_tok_type: vec_f(&mut seed, tok_types * d_model, 0.05),
            w_glob: mat(&mut seed, d_model, glob_in_dim, 0.05),
            b_glob: vec_f(&mut seed, d_model, 0.01),
            w_card: mat(&mut seed, d_model, CARD_IN_DIM, 0.05),
            b_card: vec_f(&mut seed, d_model, 0.01),
            w_mon: mat(&mut seed, d_model, MON_IN_DIM, 0.05),
            b_mon: vec_f(&mut seed, d_model, 0.01),
            w_pile: mat(&mut seed, d_model, PILE_IN_DIM, 0.05),
            b_pile: vec_f(&mut seed, d_model, 0.01),
            w_rel: mat(&mut seed, d_model, REL_IN_DIM, 0.05),
            b_rel: vec_f(&mut seed, d_model, 0.01),
            w_pot: mat(&mut seed, d_model, POT_IN_DIM, 0.05),
            b_pot: vec_f(&mut seed, d_model, 0.01),
            blocks,
            ln_final_g: vec![1.0; d_model],
            w_act_in: mat(&mut seed, d_model, ACT_IN_DIM, 0.05),
            b_act_in: vec_f(&mut seed, d_model, 0.01),
            w_act_cls: mat(&mut seed, d_model, d_model, 0.05),
            w_ptr_hand: mat(&mut seed, d_model, d_model, 0.05),
            w_ptr_mon: mat(&mut seed, d_model, d_model, 0.05),
            w_ptr_pot: mat(&mut seed, d_model, d_model, 0.05),
            w_ptr_sel: mat(&mut seed, d_model, d_model, 0.05),
            act_ln_g: vec![1.0; d_model],
            w_ca_q: mat(&mut seed, d_model, d_model, 0.05),
            w_ca_k: mat(&mut seed, d_model, d_model, 0.05),
            w_ca_v: mat(&mut seed, d_model, d_model, 0.05),
            w_ca_o: mat(&mut seed, d_model, d_model, 0.05),
            w_act_ctx: mat(&mut seed, d_model, 2 * d_model, 0.05),
            act_ln2_g: vec![1.0; d_model],
            w_pol12: mat(&mut seed, 2 * d_model, d_model, 0.05),
            w_pol_out: vec_f(&mut seed, d_model, 0.05),
            b_pol_out: 0.0,
            val_ln_g: vec![1.0; 4 * d_model],
            w_val12: mat(&mut seed, 2 * val_hidden, 4 * d_model, 0.05),
            b_val12: vec_f(&mut seed, 2 * val_hidden, 0.01),
            w_val_out: vec_f(&mut seed, 3 * val_hidden, 0.05),
            b_val_out: [0.0; 3],
            hist_bins: if schema_version >= 2 {
                DEFAULT_HIST_BINS
            } else {
                0
            },
            w_hist_out: if schema_version >= 2 {
                vec_f(&mut seed, DEFAULT_HIST_BINS * val_hidden, 0.05)
            } else {
                Vec::new()
            },
            b_hist_out: if schema_version >= 2 {
                vec![0.0; DEFAULT_HIST_BINS]
            } else {
                Vec::new()
            },
        }
    }

    /// Run exact compacted single-state forward pass over active tokens only.
    /// Returns `(v_ismcts, win_prob, final_hp_frac, logits[0..n_act])`.
    #[must_use]
    pub fn forward(&self, obs: &EntityObs) -> (f64, f64, f64, Vec<f64>) {
        let (v, wp, hp, logits, _) = self.forward_with_hist(obs);
        (v, wp, hp, logits)
    }

    /// Evaluate a combat root in Turn-0 pre-draw mode (`PilotMode::Turn0Value`),
    /// returning win probability, scalar value, and the optional 41-bin HP histogram.
    #[must_use]
    pub fn predict_turn0_value(
        &self,
        state: &HotState,
        catalog: &Catalog,
        summaries: &CatalogSummary,
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        valuation: &ValuationContext,
    ) -> Turn0Forecast {
        let obs = encode_turn0_predraw_observation(
            state,
            catalog,
            summaries,
            initial_enemy_hp,
            holdback,
            valuation,
        );
        let (v_ismcts, win_prob, hp_frac, _, hp_hist_probs) = self.forward_with_hist(&obs);
        let expected_hp_frac_hist = if hp_hist_probs.is_empty() {
            None
        } else {
            Some(expected_hp_frac_from_hist(&hp_hist_probs))
        };
        Turn0Forecast {
            v_ismcts,
            win_prob,
            hp_frac,
            expected_hp_frac_hist,
            hp_hist_probs,
        }
    }

    /// Run exact compacted single-state forward pass over active tokens only,
    /// returning `(v_ismcts, win_prob, final_hp_frac, logits[0..n_act], hp_hist_probs)`.
    #[must_use]
    pub fn forward_with_hist(&self, obs: &EntityObs) -> (f64, f64, f64, Vec<f64>, Vec<f32>) {
        let d = self.d_model;
        let nh = self.n_heads;
        let hd = d / nh;
        let scale = 1.0f32 / (hd as f32).sqrt();

        // 1. Compute global pooled bags once
        let mut pp_bag = [0.0f32; E_POWER_DIM];
        for i in 0..MAX_PLAYER_POWS {
            let pid = obs.pp_ids[i];
            if pid >= 0 {
                self.e_power
                    .add_scaled_row(pid as usize, obs.pp_ws[i], &mut pp_bag);
            }
        }
        let mut rel_bag = [0.0f32; E_RELIC_DIM];
        let mut rel_cnt = 0usize;
        for &rid in &obs.glob_rel_ids {
            if rid >= 0 {
                self.e_relic.add_scaled_row(rid as usize, 1.0, &mut rel_bag);
                rel_cnt += 1;
            }
        }
        if rel_cnt > 1 {
            let inv = 1.0 / rel_cnt as f32;
            for v in &mut rel_bag {
                *v *= inv;
            }
        }
        let mut draw_bag = [0.0f32; E_CARD_DIM];
        let mut draw_cnt = 0usize;
        for &cid in &obs.glob_draw_ids {
            if cid >= 0 {
                self.e_card.add_scaled_row(cid as usize, 1.0, &mut draw_bag);
                draw_cnt += 1;
            }
        }
        if draw_cnt > 1 {
            let inv = 1.0 / draw_cnt as f32;
            for v in &mut draw_bag {
                *v *= inv;
            }
        }
        let mut disc_bag = [0.0f32; E_CARD_DIM];
        let mut disc_cnt = 0usize;
        for &cid in &obs.glob_disc_ids {
            if cid >= 0 {
                self.e_card.add_scaled_row(cid as usize, 1.0, &mut disc_bag);
                disc_cnt += 1;
            }
        }
        if disc_cnt > 1 {
            let inv = 1.0 / disc_cnt as f32;
            for v in &mut disc_bag {
                *v *= inv;
            }
        }

        let mut exh_bag = [0.0f32; E_CARD_DIM];
        if self.schema_version >= 2 {
            let mut exh_cnt = 0usize;
            for &cid in &obs.glob_exh_ids {
                if cid >= 0 {
                    self.e_card.add_scaled_row(cid as usize, 1.0, &mut exh_bag);
                    exh_cnt += 1;
                }
            }
            if exh_cnt > 1 {
                let inv = 1.0 / exh_cnt as f32;
                for v in &mut exh_bag {
                    *v *= inv;
                }
            }
        }

        // 2. Compact only active tokens (tok_mask[t] == 1) and record slot -> compact index map.
        // Legacy ETW1 checkpoints strictly ignore ET02-only tokens (tok_type >= 9 and relics >= 8)
        // so live ETW1 weights run bit-exact identically on ET02 EntityObs!
        let is_v1 = self.schema_version == 1;
        let mut slot_to_compact = [-1i16; MAX_TOKENS];
        let mut active_slots = [0usize; MAX_TOKENS];
        let mut n_tok = 0usize;
        for (t, dst_slot) in slot_to_compact.iter_mut().enumerate().take(MAX_TOKENS) {
            if obs.tok_mask[t] != 0 {
                let tt = usize::from(obs.tok_type[t]);
                if is_v1
                    && (tt >= TOK_TYPES_V1
                        || t >= EXH_UNIQ_TOK_OFFSET
                        || (RELIC_TOK_OFFSET + MAX_RELIC_TOKS_V1..POTION_TOK_OFFSET).contains(&t))
                {
                    continue;
                }
                *dst_slot = n_tok as i16;
                active_slots[n_tok] = t;
                n_tok += 1;
            }
        }
        debug_assert!(n_tok >= 1 && active_slots[0] == 0);

        let mut x = vec![0.0f32; n_tok * d];
        for ci in 0..n_tok {
            let t = active_slots[ci];
            let tt = usize::from(obs.tok_type[t]);
            let dst = &mut x[ci * d..(ci + 1) * d];
            match tt {
                0 => {
                    if is_v1 {
                        let mut inp = [0.0f32; GLOB_IN_DIM_V1];
                        inp[..GLOBAL_DENSE_DIM_V1]
                            .copy_from_slice(&obs.global_dense[..GLOBAL_DENSE_DIM_V1]);
                        let mut o = GLOBAL_DENSE_DIM_V1;
                        inp[o..o + E_POWER_DIM].copy_from_slice(&pp_bag);
                        o += E_POWER_DIM;
                        inp[o..o + E_RELIC_DIM].copy_from_slice(&rel_bag);
                        o += E_RELIC_DIM;
                        inp[o..o + E_CARD_DIM].copy_from_slice(&draw_bag);
                        o += E_CARD_DIM;
                        inp[o..o + E_CARD_DIM].copy_from_slice(&disc_bag);
                        self.w_glob.matvec(&inp, Some(&self.b_glob), dst, false);
                    } else {
                        let mut inp = [0.0f32; GLOB_IN_DIM];
                        inp[..GLOBAL_DENSE_DIM].copy_from_slice(&obs.global_dense);
                        let mut o = GLOBAL_DENSE_DIM;
                        inp[o..o + E_POWER_DIM].copy_from_slice(&pp_bag);
                        o += E_POWER_DIM;
                        inp[o..o + E_RELIC_DIM].copy_from_slice(&rel_bag);
                        o += E_RELIC_DIM;
                        inp[o..o + E_CARD_DIM].copy_from_slice(&draw_bag);
                        o += E_CARD_DIM;
                        inp[o..o + E_CARD_DIM].copy_from_slice(&disc_bag);
                        o += E_CARD_DIM;
                        inp[o..o + E_CARD_DIM].copy_from_slice(&exh_bag);
                        self.w_glob.matvec(&inp, Some(&self.b_glob), dst, false);
                    }
                }
                1 | 3 | 5 | 9 => {
                    let mut inp = [0.0f32; CARD_IN_DIM];
                    inp[..TOK_DENSE_DIM].copy_from_slice(&obs.tok_dense[t]);
                    if obs.tok_id[t] >= 0 {
                        self.e_card.add_scaled_row(
                            obs.tok_id[t] as usize,
                            1.0,
                            &mut inp[TOK_DENSE_DIM..TOK_DENSE_DIM + E_CARD_DIM],
                        );
                    }
                    if obs.tok_aux[t] >= 0 {
                        self.e_enchant.add_scaled_row(
                            obs.tok_aux[t] as usize,
                            1.0,
                            &mut inp[TOK_DENSE_DIM + E_CARD_DIM..CARD_IN_DIM],
                        );
                    }
                    self.w_card.matvec(&inp, Some(&self.b_card), dst, false);
                }
                2 => {
                    let ms = t - MONSTER_TOK_OFFSET;
                    let mut inp = [0.0f32; MON_IN_DIM];
                    inp[..TOK_DENSE_DIM].copy_from_slice(&obs.tok_dense[t]);
                    if obs.tok_id[t] >= 0 {
                        self.e_monster.add_scaled_row(
                            obs.tok_id[t] as usize,
                            1.0,
                            &mut inp[TOK_DENSE_DIM..TOK_DENSE_DIM + E_MONSTER_DIM],
                        );
                    }
                    let mp_dst = &mut inp[TOK_DENSE_DIM + E_MONSTER_DIM..MON_IN_DIM];
                    for k in 0..MAX_MON_POWS {
                        let pid = obs.mon_pow_ids[ms][k];
                        if pid >= 0 {
                            self.e_power.add_scaled_row(
                                pid as usize,
                                obs.mon_pow_ws[ms][k],
                                mp_dst,
                            );
                        }
                    }
                    self.w_mon.matvec(&inp, Some(&self.b_mon), dst, false);
                }
                4 | 6 | 10 => {
                    let mut inp = [0.0f32; PILE_IN_DIM];
                    inp[..TOK_DENSE_DIM].copy_from_slice(&obs.tok_dense[t]);
                    if tt == 4 {
                        inp[TOK_DENSE_DIM..PILE_IN_DIM].copy_from_slice(&draw_bag);
                    } else if tt == 6 {
                        inp[TOK_DENSE_DIM..PILE_IN_DIM].copy_from_slice(&disc_bag);
                    } else {
                        inp[TOK_DENSE_DIM..PILE_IN_DIM].copy_from_slice(&exh_bag);
                    }
                    self.w_pile.matvec(&inp, Some(&self.b_pile), dst, false);
                }
                7 => {
                    let mut inp = [0.0f32; REL_IN_DIM];
                    if is_v1 {
                        inp[..3].copy_from_slice(&obs.tok_dense[t][..3]);
                    } else {
                        inp[..TOK_DENSE_DIM].copy_from_slice(&obs.tok_dense[t]);
                    }
                    if obs.tok_id[t] >= 0 {
                        self.e_relic.add_scaled_row(
                            obs.tok_id[t] as usize,
                            1.0,
                            &mut inp[TOK_DENSE_DIM..REL_IN_DIM],
                        );
                    }
                    self.w_rel.matvec(&inp, Some(&self.b_rel), dst, false);
                }
                8 => {
                    let mut inp = [0.0f32; POT_IN_DIM];
                    if is_v1 {
                        inp[..6].copy_from_slice(&obs.tok_dense[t][..6]);
                    } else {
                        inp[..TOK_DENSE_DIM].copy_from_slice(&obs.tok_dense[t]);
                    }
                    if obs.tok_id[t] >= 0 {
                        self.e_potion.add_scaled_row(
                            obs.tok_id[t] as usize,
                            1.0,
                            &mut inp[TOK_DENSE_DIM..POT_IN_DIM],
                        );
                    }
                    self.w_pot.matvec(&inp, Some(&self.b_pot), dst, false);
                }
                _ => {}
            }
            let type_emb = &self.e_tok_type[tt * d..(tt + 1) * d];
            for (dv, &te) in dst.iter_mut().zip(type_emb.iter()) {
                *dv += te;
            }
        }

        // 3. Pre-Norm RMSNorm + Multi-Head Self-Attention + SwiGLU Transformer Blocks
        let mut h_norm = vec![0.0f32; d];
        let mut qkv = vec![0.0f32; n_tok * 3 * d];
        let mut attn_out = vec![0.0f32; d];
        let mut scores = vec![0.0f32; n_tok];
        let mut ff_buf = vec![0.0f32; 2 * self.ff_dim];
        let mut ff_act = vec![0.0f32; self.ff_dim];

        for blk in &self.blocks {
            // QKV projection for all active tokens
            for t in 0..n_tok {
                rmsnorm(&x[t * d..(t + 1) * d], &blk.ln1_g, &mut h_norm);
                blk.w_qkv
                    .matvec(&h_norm, None, &mut qkv[t * 3 * d..(t + 1) * 3 * d], false);
            }
            // Multi-head attention + output projection residual
            for t in 0..n_tok {
                attn_out.fill(0.0);
                for head in 0..nh {
                    let q_slice = &qkv[t * 3 * d + head * hd..t * 3 * d + (head + 1) * hd];
                    let mut max_s = f32::NEG_INFINITY;
                    for s in 0..n_tok {
                        let k_slice =
                            &qkv[s * 3 * d + d + head * hd..s * 3 * d + d + (head + 1) * hd];
                        let sc = dot_f32(q_slice, k_slice) * scale;
                        scores[s] = sc;
                        if sc > max_s {
                            max_s = sc;
                        }
                    }
                    let mut sum_e = 0.0f32;
                    for sc in scores.iter_mut().take(n_tok) {
                        *sc = (*sc - max_s).exp();
                        sum_e += *sc;
                    }
                    let inv = if sum_e > 0.0 { 1.0 / sum_e } else { 0.0 };
                    let dst_h = &mut attn_out[head * hd..(head + 1) * hd];
                    for (s, &w) in scores.iter().take(n_tok).enumerate() {
                        let p = w * inv;
                        let v_slice = &qkv
                            [s * 3 * d + 2 * d + head * hd..s * 3 * d + 2 * d + (head + 1) * hd];
                        for (dv, &vv) in dst_h.iter_mut().zip(v_slice.iter()) {
                            *dv += p * vv;
                        }
                    }
                }
                blk.w_o
                    .matvec(&attn_out, None, &mut x[t * d..(t + 1) * d], true);
            }
            // SwiGLU FFN residual
            for t in 0..n_tok {
                rmsnorm(&x[t * d..(t + 1) * d], &blk.ln2_g, &mut h_norm);
                blk.w_ff12.matvec(&h_norm, None, &mut ff_buf, false);
                for i in 0..self.ff_dim {
                    let g = ff_buf[i];
                    let u = ff_buf[self.ff_dim + i];
                    ff_act[i] = silu(g) * u;
                }
                blk.w_ff3
                    .matvec(&ff_act, None, &mut x[t * d..(t + 1) * d], true);
            }
        }

        // Final RMSNorm -> H
        let mut h_all = vec![0.0f32; n_tok * d];
        for t in 0..n_tok {
            rmsnorm(
                &x[t * d..(t + 1) * d],
                &self.ln_final_g,
                &mut h_all[t * d..(t + 1) * d],
            );
        }

        // 4. Legal-Action Pointer + Cross-Attention + ActionSetPool Policy Head
        let n_act = usize::from(obs.n_act).min(MAX_ACTIONS);
        let mut cls_act = vec![0.0f32; d];
        self.w_act_cls
            .matvec(&h_all[0..d], None, &mut cls_act, false);

        // Precompute cross-attention K, V for all active entity tokens once
        let mut ca_k = vec![0.0f32; n_tok * d];
        let mut ca_v = vec![0.0f32; n_tok * d];
        for t in 0..n_tok {
            let ht = &h_all[t * d..(t + 1) * d];
            self.w_ca_k
                .matvec(ht, None, &mut ca_k[t * d..(t + 1) * d], false);
            self.w_ca_v
                .matvec(ht, None, &mut ca_v[t * d..(t + 1) * d], false);
        }

        let mut u_all = vec![0.0f32; n_act * d];
        let mut ca_q = vec![0.0f32; d];
        let mut ca_out = vec![0.0f32; d];
        for a in 0..n_act {
            let mut inp = [0.0f32; ACT_IN_DIM];
            inp[..ACTION_DENSE_DIM].copy_from_slice(&obs.act_dense[a]);
            let mut o = ACTION_DENSE_DIM;
            let [cid, sid, pid, tid] = obs.act_ids[a];
            if cid >= 0 {
                self.e_card
                    .add_scaled_row(cid as usize, 1.0, &mut inp[o..o + E_CARD_DIM]);
            }
            o += E_CARD_DIM;
            if sid >= 0 {
                self.e_card
                    .add_scaled_row(sid as usize, 1.0, &mut inp[o..o + E_CARD_DIM]);
            }
            o += E_CARD_DIM;
            if pid >= 0 {
                self.e_potion
                    .add_scaled_row(pid as usize, 1.0, &mut inp[o..o + E_POTION_DIM]);
            }
            o += E_POTION_DIM;
            if tid >= 0 {
                self.e_monster
                    .add_scaled_row(tid as usize, 1.0, &mut inp[o..o + E_MONSTER_DIM]);
            }

            let ua = &mut u_all[a * d..(a + 1) * d];
            self.w_act_in.matvec(&inp, Some(&self.b_act_in), ua, false);
            for (dst, &c) in ua.iter_mut().zip(cls_act.iter()) {
                *dst += c;
            }
            let [ph, pm, pp, ps] = obs.act_ptrs[a];
            if ph >= 0 {
                let ci = slot_to_compact[ph as usize];
                if ci >= 0 {
                    let ci = ci as usize;
                    self.w_ptr_hand
                        .matvec(&h_all[ci * d..(ci + 1) * d], None, ua, true);
                }
            }
            if pm >= 0 {
                let ci = slot_to_compact[pm as usize];
                if ci >= 0 {
                    let ci = ci as usize;
                    self.w_ptr_mon
                        .matvec(&h_all[ci * d..(ci + 1) * d], None, ua, true);
                }
            }
            if pp >= 0 {
                let ci = slot_to_compact[pp as usize];
                if ci >= 0 {
                    let ci = ci as usize;
                    self.w_ptr_pot
                        .matvec(&h_all[ci * d..(ci + 1) * d], None, ua, true);
                }
            }
            if ps >= 0 {
                let ci = slot_to_compact[ps as usize];
                if ci >= 0 {
                    let ci = ci as usize;
                    self.w_ptr_sel
                        .matvec(&h_all[ci * d..(ci + 1) * d], None, ua, true);
                }
            }
            rmsnorm(ua, &self.act_ln_g, &mut h_norm);
            ua.copy_from_slice(&h_norm);

            // Multi-head cross-attention from action query over all active entity tokens
            self.w_ca_q.matvec(ua, None, &mut ca_q, false);
            ca_out.fill(0.0);
            for head in 0..nh {
                let q_slice = &ca_q[head * hd..(head + 1) * hd];
                let mut max_s = f32::NEG_INFINITY;
                for s in 0..n_tok {
                    let k_slice = &ca_k[s * d + head * hd..s * d + (head + 1) * hd];
                    let sc = dot_f32(q_slice, k_slice) * scale;
                    scores[s] = sc;
                    if sc > max_s {
                        max_s = sc;
                    }
                }
                let mut sum_e = 0.0f32;
                for sc in scores.iter_mut().take(n_tok) {
                    *sc = (*sc - max_s).exp();
                    sum_e += *sc;
                }
                let inv = if sum_e > 0.0 { 1.0 / sum_e } else { 0.0 };
                let dst_h = &mut ca_out[head * hd..(head + 1) * hd];
                for (s, &w) in scores.iter().take(n_tok).enumerate() {
                    let p = w * inv;
                    let v_slice = &ca_v[s * d + head * hd..s * d + (head + 1) * hd];
                    for (dv, &vv) in dst_h.iter_mut().zip(v_slice.iter()) {
                        *dv += p * vv;
                    }
                }
            }
            self.w_ca_o.matvec(&ca_out, None, ua, true);
        }

        // Action-to-action DeepSets [mean, max] pooling + SwiGLU logit head
        let mut act_ctx_in = vec![0.0f32; 2 * d];
        let mut u_act_max = vec![0.0f32; d];
        if n_act > 0 {
            let inv_a = 1.0 / (n_act as f32);
            u_act_max.copy_from_slice(&u_all[0..d]);
            for a in 0..n_act {
                let ua = &u_all[a * d..(a + 1) * d];
                for i in 0..d {
                    act_ctx_in[i] += ua[i] * inv_a;
                    if ua[i] > u_act_max[i] {
                        u_act_max[i] = ua[i];
                    }
                }
            }
            act_ctx_in[d..2 * d].copy_from_slice(&u_act_max);
        }
        let mut act_ctx = vec![0.0f32; d];
        self.w_act_ctx
            .matvec(&act_ctx_in, None, &mut act_ctx, false);

        let mut logits = Vec::with_capacity(n_act);
        let mut pol_buf = vec![0.0f32; 2 * d];
        let mut pol_h = vec![0.0f32; d];
        for a in 0..n_act {
            let ua = &u_all[a * d..(a + 1) * d];
            for i in 0..d {
                pol_h[i] = ua[i] + act_ctx[i];
            }
            rmsnorm(&pol_h, &self.act_ln2_g, &mut h_norm);
            self.w_pol12.matvec(&h_norm, None, &mut pol_buf, false);
            let mut s = self.b_pol_out;
            for i in 0..d {
                s += (silu(pol_buf[i]) * pol_buf[d + i]) * self.w_pol_out[i];
            }
            logits.push(f64::from(s));
        }

        // 5. Observation-Only Value Head
        let mut v_cat = vec![0.0f32; 4 * d];
        v_cat[0..d].copy_from_slice(&h_all[0..d]);
        let inv_t = 1.0 / (n_tok as f32);
        for t in 0..n_tok {
            let ht = &h_all[t * d..(t + 1) * d];
            for i in 0..d {
                v_cat[d + i] += ht[i] * inv_t;
            }
        }
        let mut has_mon = false;
        for t in 0..n_tok {
            if obs.tok_type[active_slots[t]] == 2 {
                let ht = &h_all[t * d..(t + 1) * d];
                if !has_mon {
                    v_cat[2 * d..3 * d].copy_from_slice(ht);
                    has_mon = true;
                } else {
                    for i in 0..d {
                        if ht[i] > v_cat[2 * d + i] {
                            v_cat[2 * d + i] = ht[i];
                        }
                    }
                }
            }
        }
        v_cat[3 * d..4 * d].copy_from_slice(&u_act_max);

        let mut v_norm = vec![0.0f32; 4 * d];
        rmsnorm(&v_cat, &self.val_ln_g, &mut v_norm);
        let vh = self.val_hidden;
        let mut v_buf = vec![0.0f32; 2 * vh];
        self.w_val12
            .matvec(&v_norm, Some(&self.b_val12), &mut v_buf, false);
        let mut v_act = vec![0.0f32; vh];
        for i in 0..vh {
            v_act[i] = silu(v_buf[i]) * v_buf[vh + i];
        }
        let o0 = dot_f32(&self.w_val_out[0..vh], &v_act) + self.b_val_out[0];
        let o1 = dot_f32(&self.w_val_out[vh..2 * vh], &v_act) + self.b_val_out[1];
        let o2 = dot_f32(&self.w_val_out[2 * vh..3 * vh], &v_act) + self.b_val_out[2];

        let v_ismcts = f64::from(o0).tanh();
        let win_prob = sigmoid_f64(f64::from(o1));
        let hp_frac = sigmoid_f64(f64::from(o2));
        let hp_hist_probs = if self.hist_bins > 0 && self.w_hist_out.len() == self.hist_bins * vh {
            let mut h_logits = vec![0.0f32; self.hist_bins];
            let mut max_l = f32::NEG_INFINITY;
            for (k, slot) in h_logits.iter_mut().enumerate() {
                let s =
                    dot_f32(&self.w_hist_out[k * vh..(k + 1) * vh], &v_act) + self.b_hist_out[k];
                *slot = s;
                if s > max_l {
                    max_l = s;
                }
            }
            let mut sum_e = 0.0f32;
            for v in &mut h_logits {
                *v = (*v - max_l).exp();
                sum_e += *v;
            }
            let inv = if sum_e > 0.0 { 1.0 / sum_e } else { 0.0 };
            for v in &mut h_logits {
                *v *= inv;
            }
            h_logits
        } else {
            Vec::new()
        };
        (v_ismcts, win_prob, hp_frac, logits, hp_hist_probs)
    }
}

#[inline(always)]
fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
}

#[inline(always)]
fn sigmoid_f64(x: f64) -> f64 {
    1.0 / (1.0 + (-x.clamp(-30.0, 30.0)).exp())
}

#[inline(always)]
fn rmsnorm(x: &[f32], g: &[f32], out: &mut [f32]) {
    let mut ss = 0.0f32;
    for &v in x {
        ss += v * v;
    }
    let inv = 1.0 / (ss / (x.len() as f32) + 1e-6).sqrt();
    for ((dst, &v), &gi) in out.iter_mut().zip(x.iter()).zip(g.iter()) {
        *dst = v * inv * gi;
    }
}

/// Configuration for plugging [`EntityTransformerPolicy`] into `v0.114.0` ISMCTS.
#[derive(Clone, Debug)]
pub struct EntityPolicyConfig {
    pub puct_c: f64,
    pub prior_temp: f64,
    pub fpu_reduction: f64,
    pub leaf_value_weight: f64,
    pub rollout_temp: f64,
    /// Optional value-only temperature / calibration scale (`1.0` = raw `v_ismcts`).
    pub value_scale: f64,
}

impl Default for EntityPolicyConfig {
    fn default() -> Self {
        Self {
            puct_c: 1.5,
            prior_temp: 1.0,
            fpu_reduction: 0.25,
            leaf_value_weight: 1.0,
            rollout_temp: 0.50,
            value_scale: 1.0,
        }
    }
}

/// Pluggable observation-only Entity Transformer policy implementing [`IsmctsPolicy`].
///
/// Uses the Entity Transformer for PUCT priors and calibrated leaf value, and
/// optionally pairs with a fast `v7` [`RolloutHead`] (or [`HeuristicPolicy`])
/// for high-speed rollouts when `leaf_value_weight < 1.0`.
pub struct EntityTransformerPolicy {
    weights: Arc<EntityTransformerWeights>,
    config: EntityPolicyConfig,
    rollout_weights: Option<Arc<NeuralWeights>>,
    fallback_heuristic: HeuristicPolicy,
    /// Optional per-decision potion HP costs supplied by ISMCTS (`on_search_start_with_costs`).
    potion_hp_costs: Mutex<Vec<f32>>,
    /// Optional inner-tree fast `v7` neural policy for root-only / hybrid-depth testing (#4435).
    /// When `Some`, nodes where `state.turn > root_turn_gate` or secondary nodes can delegate,
    /// controlled explicitly by caller. Default `None` = full-tree Entity Transformer.
    _inner_v7: Option<Arc<NeuralPolicy>>,
}

impl EntityTransformerPolicy {
    #[must_use]
    pub fn new(
        weights: Arc<EntityTransformerWeights>,
        config: EntityPolicyConfig,
        rollout_weights: Option<Arc<NeuralWeights>>,
    ) -> Self {
        Self {
            weights,
            config,
            rollout_weights,
            fallback_heuristic: HeuristicPolicy::rollout_only(),
            potion_hp_costs: Mutex::new(Vec::new()),
            _inner_v7: None,
        }
    }

    /// Update per-slot potion HP costs for the current search decision.
    pub fn set_potion_hp_costs(&self, costs: &[f32]) {
        if let Ok(mut guard) = self.potion_hp_costs.lock() {
            guard.clear();
            guard.extend_from_slice(costs);
        }
    }

    #[must_use]
    pub fn weights(&self) -> &EntityTransformerWeights {
        &self.weights
    }

    /// Evaluate directly into `(v_ismcts, win_prob, hp_frac, logits)`.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn forward_state(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        drinks_used: u32,
    ) -> (f64, f64, f64, Vec<f64>) {
        let costs_override = self
            .potion_hp_costs
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let val_ctx =
            ValuationContext::infer_from_state(state, catalog, &costs_override, None, None, None);
        let obs = encode_entity_observation_with_valuation(
            state,
            know,
            catalog,
            catalog.policy_summary(),
            actions,
            initial_enemy_hp,
            holdback,
            drinks_used,
            &val_ctx,
        );
        self.weights.forward(&obs)
    }

    /// Pure 0-search greedy action choice (exact canonical tie-breaking).
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    /// Greedy action selection + value prediction using an explicit [`ValuationContext`]
    /// (lock-free across multi-threaded evaluators such as `rl_entity_env eval-fast`).
    #[allow(clippy::too_many_arguments)]
    pub fn greedy_action_with_valuation(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        summaries: &CatalogSummary,
        actions: &[Action],
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        drinks_used: u32,
        val: &ValuationContext,
    ) -> (Action, f64, f64, f64) {
        let obs = encode_entity_observation_with_valuation(
            state,
            know,
            catalog,
            summaries,
            actions,
            initial_enemy_hp,
            holdback,
            drinks_used,
            val,
        );
        let (v, wp, hp, logits) = self.weights.forward(&obs);
        if actions.len() == 1 {
            return (actions[0], v, wp, hp);
        }
        let mut best_i = 0usize;
        let mut best_l = f64::NEG_INFINITY;
        for (i, &l) in logits.iter().enumerate() {
            if l > best_l {
                best_l = l;
                best_i = i;
            }
        }
        (actions[best_i], v, wp, hp)
    }

    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn greedy_action(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        drinks_used: u32,
    ) -> (Action, f64, f64, f64) {
        if actions.len() == 1 {
            let (v, wp, hp, _) = self.forward_state(
                state,
                know,
                catalog,
                actions,
                initial_enemy_hp,
                holdback,
                drinks_used,
            );
            return (actions[0], v, wp, hp);
        }
        let (v, wp, hp, logits) = self.forward_state(
            state,
            know,
            catalog,
            actions,
            initial_enemy_hp,
            holdback,
            drinks_used,
        );
        let n = logits.len();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_unstable_by_key(|&i| action_sort_key(&actions[i]));
        let best = order
            .into_iter()
            .max_by(|&a, &b| logits[a].total_cmp(&logits[b]))
            .unwrap_or(0);
        (actions[best], v, wp, hp)
    }
}

pub fn canonical_softmax_actions(actions: &[Action], logits: &[f64], temperature: f64) -> Vec<f32> {
    let n = actions.len();
    if n == 0 {
        return Vec::new();
    }
    let m = logits.len().min(n);
    let inv_t = 1.0 / temperature.max(1e-4);
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_unstable_by_key(|&i| action_sort_key(&actions[i]));
    let max_l = order
        .iter()
        .map(|&i| logits[i])
        .fold(f64::NEG_INFINITY, f64::max);
    let mut exps = vec![0.0f64; n];
    let mut sum = 0.0f64;
    for &i in &order {
        let e = ((logits[i] - max_l) * inv_t).clamp(-40.0, 0.0).exp();
        exps[i] = e;
        sum += e;
    }
    let inv_sum = if sum > 0.0 { 1.0 / sum } else { 1.0 / n as f64 };
    exps.into_iter().map(|e| (e * inv_sum) as f32).collect()
}

fn score_rollout_head_fast(
    rh: &RolloutHead,
    w: &NeuralWeights,
    d: &[f32],
    eas: &[crate::ismcts_policy::EncodedAction],
) -> Vec<f64> {
    let mut ctx = [0.0f32; ROLLOUT_CTX_DIM];
    ctx[0] = d[9];
    ctx[1] = d[10];
    ctx[2] = d[6];
    ctx[3] = d[53];
    ctx[4] = d[4];
    ctx[5] = d[0];
    ctx[6] = d[15];
    ctx[7] = if d[4] <= 0.0 { 1.0 } else { 0.0 };
    ctx[8] = if d[6] <= (3.0 / 15.0 + 1e-4) {
        1.0
    } else {
        0.0
    };
    ctx[9] = d[52];
    ctx[10] = d[16];
    ctx[11] = d[66];
    ctx[12..18].copy_from_slice(&d[82..88]);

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
    let mut out = Vec::with_capacity(eas.len());
    for ea in eas {
        let mut s = 0.0f32;
        for (&wj, &xj) in w_eff[..act_d].iter().zip(ea.dense[..act_d].iter()) {
            s += wj * xj;
        }
        if ea.multi_card_len > 1 && !ea.multi_is_negative {
            let mut sum_b = 0.0f32;
            let mut cnt = 0u32;
            for &cid in &ea.multi_card_ids[..ea.multi_card_len as usize] {
                let idx = usize::from(cid);
                if idx < w.card_vocab {
                    let base = idx * 3;
                    sum_b += rh.card_b[base]
                        + rh.card_b[base + 1] * urgent
                        + rh.card_b[base + 2] * early;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                s += sum_b / (cnt as f32);
            }
        } else if ea.card_id >= 0 && (ea.card_id as usize) < w.card_vocab {
            let base = (ea.card_id as usize) * 3;
            s += rh.card_b[base] + rh.card_b[base + 1] * urgent + rh.card_b[base + 2] * early;
        }
        if ea.multi_card_len > 1 && ea.multi_is_negative {
            let mut sum_b = 0.0f32;
            let mut cnt = 0u32;
            for &cid in &ea.multi_card_ids[..ea.multi_card_len as usize] {
                let idx = usize::from(cid);
                if idx < w.card_vocab {
                    sum_b += rh.sel_b[idx];
                    cnt += 1;
                }
            }
            if cnt > 0 {
                s += sum_b / (cnt as f32);
            }
        } else if ea.select_card_id >= 0 && (ea.select_card_id as usize) < w.card_vocab {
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

/// Fast rollout action helper shared by [`EntityTransformerPolicy`] and
/// GPU-batched IPC policies: uses optional `RolloutHead` weights when supplied,
/// falling back to [`HeuristicPolicy`].
#[allow(clippy::too_many_arguments)]
pub fn rollout_action_with_optional_head(
    rollout_weights: Option<&NeuralWeights>,
    fallback_heuristic: &HeuristicPolicy,
    rollout_temp: f64,
    state: &HotState,
    catalog: &Catalog,
    actions: &[Action],
    end_weight: f64,
    rng: &mut PolicyRng,
) -> Action {
    if actions.len() == 1 {
        return actions[0];
    }
    if let Some(rw) = rollout_weights
        && let Some(ref rh) = rw.rollout_head
    {
        let summaries = catalog.policy_summary();
        let (es, eas) = encode_observation_v7_with_holdback(
            state,
            &DrawKnowledge::none(),
            catalog,
            summaries,
            actions,
            100,
            PotionHoldback::unlimited(),
            0,
        );
        let logits = score_rollout_head_fast(rh, rw, &es.dense, &eas);
        let probs = canonical_softmax_actions(actions, &logits, rollout_temp);
        let mut r = rng.unit() as f32;
        for (act, &p) in actions.iter().zip(probs.iter()) {
            r -= p;
            if r < 0.0 {
                return *act;
            }
        }
        return *actions.last().unwrap();
    }
    fallback_heuristic.rollout_action(state, catalog, actions, end_weight, rng)
}

impl IsmctsPolicy for EntityTransformerPolicy {
    fn uses_puct(&self) -> bool {
        true
    }
    fn puct_c(&self) -> f64 {
        self.config.puct_c
    }
    fn fpu_reduction(&self) -> f64 {
        self.config.fpu_reduction
    }
    fn leaf_value_weight(&self) -> f64 {
        self.config.leaf_value_weight
    }

    fn on_search_start_with_costs(&self, potion_hp_costs: &[f32]) {
        self.set_potion_hp_costs(potion_hp_costs);
    }

    fn evaluate(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
    ) -> Option<NodeEvaluation> {
        self.evaluate_with_holdback(
            state,
            know,
            catalog,
            actions,
            initial_enemy_hp,
            PotionHoldback::unlimited(),
            0,
        )
    }

    fn evaluate_with_holdback(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        drinks_used: u32,
    ) -> Option<NodeEvaluation> {
        if actions.is_empty() {
            return None;
        }
        let (v, wp, hp, logits) = self.forward_state(
            state,
            know,
            catalog,
            actions,
            initial_enemy_hp,
            holdback,
            drinks_used,
        );
        let priors = canonical_softmax_actions(actions, &logits, self.config.prior_temp);
        let value = (v * self.config.value_scale).clamp(-1.0, 1.0);
        Some(NodeEvaluation {
            priors,
            value: Some(value),
            win_prob: Some(wp),
            final_hp_frac: Some(hp),
        })
    }

    fn rollout_action(
        &self,
        state: &HotState,
        catalog: &Catalog,
        actions: &[Action],
        end_weight: f64,
        rng: &mut PolicyRng,
    ) -> Action {
        rollout_action_with_optional_head(
            self.rollout_weights.as_deref(),
            &self.fallback_heuristic,
            self.config.rollout_temp,
            state,
            catalog,
            actions,
            end_weight,
            rng,
        )
    }
}

/// Encode a strictly observable [`EntityObs`] leaf using `catalog`'s cached
/// [`CatalogSummary`] and inferred [`ValuationContext`] with optional
/// caller-supplied `potion_hp_costs`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn encode_entity_leaf_with_costs(
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    actions: &[Action],
    initial_enemy_hp: i32,
    holdback: PotionHoldback,
    drinks_used: u32,
    potion_hp_costs: &[f32],
) -> EntityObs {
    let val_ctx =
        ValuationContext::infer_from_state(state, catalog, potion_hp_costs, None, None, None);
    encode_entity_observation_with_valuation(
        state,
        know,
        catalog,
        catalog.policy_summary(),
        actions,
        initial_enemy_hp,
        holdback,
        drinks_used,
        &val_ctx,
    )
}

#[cfg(not(target_arch = "wasm32"))]
impl crate::ismcts::BatchedLeafPolicy for EntityTransformerPolicy {
    fn encode_leaf(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        drinks_used: u32,
    ) -> EntityObs {
        let costs_override = self
            .potion_hp_costs
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        encode_entity_leaf_with_costs(
            state,
            know,
            catalog,
            actions,
            initial_enemy_hp,
            holdback,
            drinks_used,
            &costs_override,
        )
    }

    fn evaluate_batch(&self, leaves: &[EntityObs]) -> Vec<crate::ismcts::LeafEval> {
        leaves
            .iter()
            .map(|obs| {
                let (value, win_prob, final_hp_frac, logits) = self.weights.forward(obs);
                crate::ismcts::LeafEval {
                    value,
                    win_prob,
                    final_hp_frac,
                    logits,
                }
            })
            .collect()
    }

    fn leaf_to_node_eval(
        &self,
        actions: &[Action],
        leaf: &crate::ismcts::LeafEval,
    ) -> NodeEvaluation {
        let priors = canonical_softmax_actions(actions, &leaf.logits, self.config.prior_temp);
        let value = (leaf.value * self.config.value_scale).clamp(-1.0, 1.0);
        NodeEvaluation {
            priors,
            value: Some(value),
            win_prob: Some(leaf.win_prob),
            final_hp_frac: Some(leaf.final_hp_frac),
        }
    }
}

/// Decoupled Root-Only / Top-K Hybrid ISMCTS policy (#4435).
///
/// Evaluates the compact [`EntityTransformerPolicy`] on the first
/// `max_et_evals` node expansions per decision (`1` = Root-Only `+1.09 ms`
/// WASM, `4..=16` = Top-K depth-1 hybrid) and delegates deeper tree nodes and
/// fast rollouts to the `v7` [`NeuralPolicy`].
///
/// Resets its per-decision counter automatically via
/// [`IsmctsPolicy::on_search_start`] whenever [`crate::ismcts::search_with_policy_budget`]
/// begins a new search — keeping `ismcts`, `play_hidden`, and multi-step
/// `review_hidden` consistent without caller-side bookkeeping.
pub struct RootHybridPolicy {
    root_pol: Arc<EntityTransformerPolicy>,
    inner_v7: Arc<NeuralPolicy>,
    max_et_evals: usize,
    eval_counter: AtomicUsize,
}

impl RootHybridPolicy {
    /// Construct a new hybrid policy delegating the first `max_et_evals`
    /// expansions per search to `root_pol` and the remainder + rollouts to
    /// `inner_v7`.
    #[must_use]
    pub fn new(
        root_pol: Arc<EntityTransformerPolicy>,
        inner_v7: Arc<NeuralPolicy>,
        max_et_evals: usize,
    ) -> Self {
        Self {
            root_pol,
            inner_v7,
            max_et_evals,
            eval_counter: AtomicUsize::new(0),
        }
    }

    /// Clone with a fresh zeroed evaluation counter (sharing the underlying
    /// `Arc` weights) for concurrent worker threads.
    #[must_use]
    pub fn clone_fresh(&self) -> Self {
        Self {
            root_pol: Arc::clone(&self.root_pol),
            inner_v7: Arc::clone(&self.inner_v7),
            max_et_evals: self.max_et_evals,
            eval_counter: AtomicUsize::new(0),
        }
    }

    /// Reset the per-decision Entity Transformer evaluation counter to zero.
    pub fn reset_decision(&self) {
        self.eval_counter.store(0, Ordering::Relaxed);
    }

    /// Configured maximum Entity Transformer evaluations per search decision.
    #[must_use]
    pub fn max_et_evals(&self) -> usize {
        self.max_et_evals
    }

    /// Number of node evaluations performed since the last reset.
    #[must_use]
    pub fn eval_count(&self) -> usize {
        self.eval_counter.load(Ordering::Relaxed)
    }
}

impl IsmctsPolicy for RootHybridPolicy {
    fn uses_puct(&self) -> bool {
        true
    }

    fn puct_c(&self) -> f64 {
        self.inner_v7.puct_c()
    }

    fn fpu_reduction(&self) -> f64 {
        self.inner_v7.fpu_reduction()
    }

    fn leaf_value_weight(&self) -> f64 {
        self.inner_v7.leaf_value_weight()
    }

    fn on_search_start(&self) {
        self.reset_decision();
    }

    fn on_search_start_with_costs(&self, potion_hp_costs: &[f32]) {
        self.reset_decision();
        self.root_pol.set_potion_hp_costs(potion_hp_costs);
    }

    fn evaluate(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
    ) -> Option<NodeEvaluation> {
        let c = self.eval_counter.fetch_add(1, Ordering::Relaxed);
        if c < self.max_et_evals {
            self.root_pol
                .evaluate(state, know, catalog, actions, initial_enemy_hp)
        } else {
            self.inner_v7
                .evaluate(state, know, catalog, actions, initial_enemy_hp)
        }
    }

    fn evaluate_with_holdback(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        drinks_used: u32,
    ) -> Option<NodeEvaluation> {
        let c = self.eval_counter.fetch_add(1, Ordering::Relaxed);
        if c < self.max_et_evals {
            self.root_pol.evaluate_with_holdback(
                state,
                know,
                catalog,
                actions,
                initial_enemy_hp,
                holdback,
                drinks_used,
            )
        } else {
            self.inner_v7.evaluate_with_holdback(
                state,
                know,
                catalog,
                actions,
                initial_enemy_hp,
                holdback,
                drinks_used,
            )
        }
    }

    fn rollout_action(
        &self,
        state: &HotState,
        catalog: &Catalog,
        actions: &[Action],
        end_weight: f64,
        rng: &mut PolicyRng,
    ) -> Action {
        self.inner_v7
            .rollout_action(state, catalog, actions, end_weight, rng)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{CardIdentity, CatalogBuilder};
    use crate::engine::{self, LegalActionBuffer};
    use crate::hot::{HotMonster, HotPile, HotPiles};
    use crate::powers::SlotWire;

    fn build_test_combat() -> (HotState, Catalog) {
        let mut b = CatalogBuilder::new();
        let strike = b
            .intern(CardIdentity {
                id: CardId::StrikeIronclad,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        let defend = b
            .intern(CardIdentity {
                id: CardId::DefendIronclad,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        let bash = b
            .intern(CardIdentity {
                id: CardId::Bash,
                upgrade: 1,
                enchantment: None,
            })
            .unwrap();
        let inflame = b
            .intern(CardIdentity {
                id: CardId::Inflame,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        b.intern_monster(MonsterKind::Nibbit).unwrap();
        b.set_relics(&[RelicId::RelicBurningBlood, RelicId::RelicVajra])
            .unwrap();
        let catalog = b.build();

        let mut state = HotState::at_defaults();
        state.hp = 68;
        state.max_hp = 80;
        state.energy = 3;
        state.turn = 1;
        state.piles = HotPiles::default();
        state.piles.set(
            PileId::Hand,
            HotPile::from_cards(vec![
                HotCard {
                    uid: 1,
                    atom: strike,
                    flags: 0,
                },
                HotCard {
                    uid: 2,
                    atom: defend,
                    flags: 0,
                },
                HotCard {
                    uid: 3,
                    atom: bash,
                    flags: 0,
                },
            ]),
        );
        state.piles.set(
            PileId::Draw,
            HotPile::from_cards(vec![
                HotCard {
                    uid: 4,
                    atom: strike,
                    flags: 0,
                },
                HotCard {
                    uid: 5,
                    atom: inflame,
                    flags: 0,
                },
                HotCard {
                    uid: 6,
                    atom: defend,
                    flags: 0,
                },
            ]),
        );
        let mut m0 = HotMonster::new(MonsterKind::Nibbit, 42);
        m0.uid = 10;
        m0.max_hp = 42;
        m0.powers.set(PowerId::Vulnerable, SlotWire::Int, 2);
        let mut m1 = HotMonster::new(MonsterKind::Nibbit, 18);
        m1.uid = 11;
        m1.max_hp = 42;
        m1.powers.set(PowerId::Strength, SlotWire::Int, 3);
        state.monsters = Arc::new(vec![m0, m1]);
        (state, catalog)
    }

    #[test]
    fn entity_obs_is_bit_exact_hidden_info_invariant() {
        let (state_a, catalog) = build_test_combat();
        // Reverse hidden draw pile order AND perturb all RNG streams via sample_world!
        let mut state_b =
            crate::hidden::sample_world(&state_a, &DrawKnowledge::none(), &mut PolicyRng(9999));
        let mut rev_draw = state_b.piles.get(PileId::Draw).as_slice().to_vec();
        rev_draw.reverse();
        state_b
            .piles
            .set(PileId::Draw, HotPile::from_cards(rev_draw));

        let mut buf = LegalActionBuffer::new();
        let actions: Vec<Action> = engine::legal_actions_checked(&state_a, &catalog, &mut buf)
            .unwrap()
            .to_vec();
        let know = DrawKnowledge::none();
        let obs_a = encode_entity_observation(
            &state_a,
            &know,
            &catalog,
            catalog.policy_summary(),
            &actions,
            84,
            PotionHoldback::unlimited(),
            0,
        );
        let obs_b = encode_entity_observation(
            &state_b,
            &know,
            &catalog,
            catalog.policy_summary(),
            &actions,
            84,
            PotionHoldback::unlimited(),
            0,
        );
        assert_eq!(obs_a.global_dense, obs_b.global_dense);
        assert_eq!(obs_a.tok_mask, obs_b.tok_mask);
        assert_eq!(obs_a.tok_type, obs_b.tok_type);
        assert_eq!(obs_a.tok_id, obs_b.tok_id);
        assert_eq!(obs_a.tok_dense, obs_b.tok_dense);
        assert_eq!(obs_a.mon_pow_ids, obs_b.mon_pow_ids);
        assert_eq!(obs_a.mon_pow_ws, obs_b.mon_pow_ws);
        assert_eq!(obs_a.act_dense, obs_b.act_dense);
        assert_eq!(obs_a.act_ptrs, obs_b.act_ptrs);

        // Verify per-monster power binding actually distinguishes Monster 0 vs Monster 1!
        assert_ne!(obs_a.mon_pow_ids[0], obs_a.mon_pow_ids[1]);
        assert_ne!(
            obs_a.tok_dense[MONSTER_TOK_OFFSET],
            obs_a.tok_dense[MONSTER_TOK_OFFSET + 1]
        );

        let w = Arc::new(EntityTransformerWeights::deterministic_test_weights(
            128, 2, 4, 256,
        ));
        let pol = EntityTransformerPolicy::new(Arc::clone(&w), EntityPolicyConfig::default(), None);
        let ea = pol
            .evaluate_with_holdback(
                &state_a,
                &know,
                &catalog,
                &actions,
                84,
                PotionHoldback::unlimited(),
                0,
            )
            .unwrap();
        let eb = pol
            .evaluate_with_holdback(
                &state_b,
                &know,
                &catalog,
                &actions,
                84,
                PotionHoldback::unlimited(),
                0,
            )
            .unwrap();
        assert_eq!(ea.priors, eb.priors);
        assert_eq!(ea.value, eb.value);

        // Verify i8 quantization stays close to f32
        let w_i8 = w.quantize_i8();
        let (v_f32, wp_f32, hp_f32, l_f32) = w.forward(&obs_a);
        let (v_i8, wp_i8, hp_i8, l_i8) = w_i8.forward(&obs_a);
        assert!((v_f32 - v_i8).abs() < 0.05, "v diff: {v_f32} vs {v_i8}");
        assert!((wp_f32 - wp_i8).abs() < 0.05);
        assert!((hp_f32 - hp_i8).abs() < 0.05);
        for (a, b) in l_f32.iter().zip(l_i8.iter()) {
            assert!((a - b).abs() < 0.1, "logit diff: {a} vs {b}");
        }
    }

    #[test]
    fn etw1_i8_dequant_load_matches_i8_exactly_and_rejects_malformed() {
        let (state, catalog) = build_test_combat();
        let mut buf = LegalActionBuffer::new();
        let actions: Vec<Action> = engine::legal_actions_checked(&state, &catalog, &mut buf)
            .unwrap()
            .to_vec();
        let obs = encode_entity_observation(
            &state,
            &DrawKnowledge::none(),
            &catalog,
            catalog.policy_summary(),
            &actions,
            84,
            PotionHoldback::unlimited(),
            0,
        );

        let w_f32 = EntityTransformerWeights::deterministic_test_weights(64, 1, 4, 128);
        let w_i8 = w_f32.quantize_i8();
        let bytes_i8 = w_i8.to_bytes();

        // Reload as I8 vs load directly dequantized to F32: must match within float precision.
        let reloaded_i8 = EntityTransformerWeights::from_bytes(&bytes_i8).unwrap();
        let dequant_f32 = EntityTransformerWeights::from_bytes_f32(&bytes_i8).unwrap();
        assert!(matches!(reloaded_i8.e_card, WeightMatrix::I8 { .. }));
        assert!(matches!(dequant_f32.e_card, WeightMatrix::F32 { .. }));

        let (v1, wp1, hp1, l1) = reloaded_i8.forward(&obs);
        let (v2, wp2, hp2, l2) = dequant_f32.forward(&obs);
        assert!((v1 - v2).abs() < 1e-5, "v diff: {v1} vs {v2}");
        assert!((wp1 - wp2).abs() < 1e-5);
        assert!((hp1 - hp2).abs() < 1e-5);
        for (a, b) in l1.iter().zip(l2.iter()) {
            assert!((a - b).abs() < 1e-5, "logit diff: {a} vs {b}");
        }

        // Malformed / truncated inputs fail cleanly without panicking.
        assert!(EntityTransformerWeights::from_bytes_f32(b"NOT_ETW").is_err());
        assert!(EntityTransformerWeights::from_bytes_f32(&bytes_i8[..64]).is_err());
    }

    #[test]
    fn root_hybrid_policy_switches_after_k_and_resets_on_search_start() {
        use crate::ismcts_policy::{NeuralConfig, NeuralRolloutKind};

        let (state, catalog) = build_test_combat();
        let mut buf = LegalActionBuffer::new();
        let actions: Vec<Action> = engine::legal_actions_checked(&state, &catalog, &mut buf)
            .unwrap()
            .to_vec();
        let know = DrawKnowledge::none();

        let et_w = Arc::new(EntityTransformerWeights::deterministic_test_weights(
            64, 1, 4, 128,
        ));
        let et_pol = Arc::new(EntityTransformerPolicy::new(
            et_w,
            EntityPolicyConfig {
                leaf_value_weight: 0.50,
                ..EntityPolicyConfig::default()
            },
            None,
        ));
        let v7_w = NeuralWeights::dummy_for_test();
        let v7_pol = Arc::new(
            NeuralPolicy::new(
                v7_w,
                NeuralConfig {
                    puct_c: 1.6,
                    fpu_reduction: 0.15,
                    prior_temp: 1.0,
                    leaf_value_weight: 0.50,
                    rollout_kind: NeuralRolloutKind::Heuristic,
                    rollout_temp: 1.0,
                },
            )
            .unwrap(),
        );
        let hybrid = RootHybridPolicy::new(Arc::clone(&et_pol), Arc::clone(&v7_pol), 2);
        let et_ref = et_pol
            .evaluate_with_holdback(
                &state,
                &know,
                &catalog,
                &actions,
                84,
                PotionHoldback::unlimited(),
                0,
            )
            .unwrap();
        let v7_ref = v7_pol
            .evaluate_with_holdback(
                &state,
                &know,
                &catalog,
                &actions,
                84,
                PotionHoldback::unlimited(),
                0,
            )
            .unwrap();

        // First 2 evaluations use ET; 3rd uses v7.
        let e0 = hybrid
            .evaluate_with_holdback(
                &state,
                &know,
                &catalog,
                &actions,
                84,
                PotionHoldback::unlimited(),
                0,
            )
            .unwrap();
        let e1 = hybrid
            .evaluate_with_holdback(
                &state,
                &know,
                &catalog,
                &actions,
                84,
                PotionHoldback::unlimited(),
                0,
            )
            .unwrap();
        let e2 = hybrid
            .evaluate_with_holdback(
                &state,
                &know,
                &catalog,
                &actions,
                84,
                PotionHoldback::unlimited(),
                0,
            )
            .unwrap();
        assert_eq!(e0.priors, et_ref.priors);
        assert_eq!(e1.priors, et_ref.priors);
        assert_eq!(e2.priors, v7_ref.priors);
        assert_eq!(hybrid.eval_count(), 3);

        // `on_search_start` resets the counter so the next decision uses ET again.
        hybrid.on_search_start();
        assert_eq!(hybrid.eval_count(), 0);
        let e_next = hybrid
            .evaluate_with_holdback(
                &state,
                &know,
                &catalog,
                &actions,
                84,
                PotionHoldback::unlimited(),
                0,
            )
            .unwrap();
        assert_eq!(e_next.priors, et_ref.priors);
    }

    #[test]
    fn et02_valuation_exhaust_counters_and_etw1_backward_compat() {
        let (mut state, catalog) = build_test_combat();
        let mut draw_cards = state.piles.get(PileId::Draw).as_slice().to_vec();
        if let Some(card) = draw_cards.pop() {
            state
                .piles
                .set(PileId::Draw, crate::hot::HotPile::from_cards(draw_cards));
            state
                .piles
                .set(PileId::Exhaust, crate::hot::HotPile::from_cards(vec![card]));
        }
        state.history.player_unblocked_damage_results_combat = 2;
        state.history.owner_cards_exhausted_combat = 1;
        state.history.owner_card_exhausted_this_turn = true;
        state.history.discarded_cards_this_turn = 3;
        state.history.owner_generated_cards_combat = 4;
        state.history.card_block_gains = 2;

        let mut buf = LegalActionBuffer::new();
        let actions: Vec<Action> = engine::legal_actions_checked(&state, &catalog, &mut buf)
            .unwrap()
            .to_vec();
        let val = ValuationContext {
            death_penalty_hp: DEFAULT_DEATH_PENALTIES[2],
            act_index: 2,
            room_tier: 2,
            is_final_combat: true,
            potion_hp_costs: [0.0; MAX_POTION_TOKS],
            has_valuation: true,
            is_turn0_predraw: false,
        };
        let obs = encode_entity_observation_with_valuation(
            &state,
            &DrawKnowledge::none(),
            &catalog,
            catalog.policy_summary(),
            &actions,
            84,
            PotionHoldback::unlimited(),
            0,
            &val,
        );
        assert!((obs.global_dense[128] - DEFAULT_DEATH_PENALTIES[2] / 100.0).abs() < 1e-5);
        assert!((obs.global_dense[129] - 2.0 / 3.0).abs() < 1e-5); // Act 3
        assert_eq!(obs.global_dense[130], 1.0); // has_valuation
        assert_eq!(obs.global_dense[133], 1.0); // Boss one-hot
        assert_eq!(obs.global_dense[134], 1.0); // is_final_combat
        assert!(obs.global_dense[141] > 0.0); // unblocked_hits_this_combat
        assert!(obs.global_dense[142] > 0.0); // cards_exhausted_this_combat
        assert_eq!(obs.global_dense[143], 1.0); // cards_exhausted_this_turn
        assert!(obs.global_dense[144] > 0.0); // discards_this_turn
        assert!(obs.global_dense[145] > 0.0); // cards_generated_this_combat
        assert!(obs.global_dense[146] > 0.0); // card_block_gains
        assert!(obs.global_dense[147] > 0.0); // exhaust pile size
        assert_eq!(obs.tok_mask[EXH_UNIQ_TOK_OFFSET], 1);
        assert_eq!(obs.tok_mask[EXH_SUM_TOK_IDX], 1);
        assert!(obs.glob_exh_ids[0] >= 0);

        // ETW2 f32 <-> i8 round-trip
        let w2 = EntityTransformerWeights::deterministic_test_weights(64, 1, 4, 128);
        assert_eq!(w2.schema_version, 2);
        let raw2 = w2.to_bytes();
        assert_eq!(
            u32::from_le_bytes(raw2[0..4].try_into().unwrap()),
            ETW2_MAGIC
        );
        let w2_re = EntityTransformerWeights::from_bytes(&raw2).unwrap();
        let (v2a, wp2a, hp2a, l2a) = w2.forward(&obs);
        let (v2b, wp2b, hp2b, l2b) = w2_re.forward(&obs);
        assert!((v2a - v2b).abs() < 1e-6);
        assert!((wp2a - wp2b).abs() < 1e-6);
        assert!((hp2a - hp2b).abs() < 1e-6);
        assert_eq!(l2a, l2b);

        // Legacy ETW1 model loads and is strictly invariant to ET02-only fields
        let mut w1 = w2.clone();
        w1.schema_version = 1;
        w1.e_tok_type.truncate(TOK_TYPES_V1 * w1.d_model);
        let (rows, data) = match &w2.w_glob {
            WeightMatrix::F32 { rows, data, .. } => (*rows, data),
            WeightMatrix::I8 { .. } => unreachable!(),
        };
        let mut w1_glob = Vec::with_capacity(rows * GLOB_IN_DIM_V1);
        for r in 0..rows {
            w1_glob.extend_from_slice(&data[r * GLOB_IN_DIM..r * GLOB_IN_DIM + GLOB_IN_DIM_V1]);
        }
        w1.w_glob = WeightMatrix::F32 {
            rows,
            cols: GLOB_IN_DIM_V1,
            data: w1_glob,
        };
        let raw1 = w1.to_bytes();
        assert_eq!(
            u32::from_le_bytes(raw1[0..4].try_into().unwrap()),
            ETW_MAGIC
        );
        let w1_re = EntityTransformerWeights::from_bytes(&raw1).unwrap();
        assert_eq!(w1_re.schema_version, 1);

        let mut obs_pert = obs.clone();
        for x in &mut obs_pert.global_dense[128..] {
            *x = 9.0;
        }
        obs_pert.glob_exh_ids = [10; MAX_BAG_CARDS];
        for s in EXH_UNIQ_TOK_OFFSET..MAX_TOKENS {
            obs_pert.tok_mask[s] = 1;
            obs_pert.tok_type[s] = if s == EXH_SUM_TOK_IDX { 10 } else { 9 };
            obs_pert.tok_dense[s] = [3.0; TOK_DENSE_DIM];
        }
        for s in RELIC_TOK_OFFSET..RELIC_TOK_OFFSET + MAX_RELIC_TOKS_V1 {
            for x in &mut obs_pert.tok_dense[s][3..] {
                *x = 7.0;
            }
        }
        for s in POTION_TOK_OFFSET..POTION_TOK_OFFSET + MAX_POTION_TOKS {
            for x in &mut obs_pert.tok_dense[s][6..] {
                *x = 5.0;
            }
        }
        let (v1a, wp1a, hp1a, l1a) = w1_re.forward(&obs);
        let (v1b, wp1b, hp1b, l1b) = w1_re.forward(&obs_pert);
        assert!((v1a - v1b).abs() < 1e-6);
        assert!((wp1a - wp1b).abs() < 1e-6);
        assert!((hp1a - hp1b).abs() < 1e-6);
        for (a, b) in l1a.iter().zip(l1b.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn hp_value_potion_pricing_boss_gate_and_final_combat_zeroing() {
        let blood = potion_hp_value(PotionId::BloodPotion, 80, 72.0, false, 0);
        assert!(blood >= 16.0, "blood={blood}");
        let regen = potion_hp_value(PotionId::RegenPotion, 80, 72.0, false, 0);
        assert!((regen - REGEN_POTION_HP).abs() < 1e-5);
        let f0 = potion_hp_value(PotionId::FairyInABottle, 80, 164.0, false, 0);
        let f1 = potion_hp_value(PotionId::FairyInABottle, 80, 164.0, false, 1);
        assert!(f0 > f1 && f1 > 24.0, "f0={f0} f1={f1}");
        assert_eq!(
            potion_hp_value(PotionId::BloodPotion, 80, 164.0, true, 0),
            0.0
        );
        assert_eq!(
            potion_hp_value(PotionId::FairyInABottle, 80, 164.0, true, 0),
            0.0
        );
        assert_eq!(
            potion_hp_value(PotionId::RegenPotion, 80, 164.0, true, 0),
            0.0
        );
        let w_low = win_prob_gated_boss_hp_weight(0.5, 0.50);
        let w_high = win_prob_gated_boss_hp_weight(0.5, 0.99);
        assert!(w_high > w_low, "w_low={w_low} w_high={w_high}");
    }

    #[test]
    fn etw2_41bin_histogram_roundtrip_and_turn0_shuffle_invariance() {
        let (state, catalog) = build_test_combat();
        let val = ValuationContext::infer_from_state(
            &state,
            &catalog,
            &[],
            Some(1),
            Some(0),
            Some(false),
        );
        let obs_a = encode_turn0_predraw_observation(
            &state,
            &catalog,
            catalog.policy_summary(),
            84,
            PotionHoldback::unlimited(),
            &val,
        );
        // Empty hand, n_act == 0, is_turn0_predraw == 1.0, draw pile contains full deck
        assert_eq!(obs_a.n_act, 0);
        assert_eq!(obs_a.global_dense[139], 1.0);
        for h in HAND_TOK_OFFSET..HAND_TOK_OFFSET + MAX_HAND_TOKS {
            assert_eq!(
                obs_a.tok_mask[h], 0,
                "Turn-0 hand slot {h} must be masked off"
            );
        }

        // Permute which cards are in Hand vs Draw: Turn-0 pre-draw obs MUST be bit-exact identical!
        let mut alt = state.clone();
        let mut all_cards = alt.piles.get(PileId::Draw).as_slice().to_vec();
        all_cards.extend_from_slice(alt.piles.get(PileId::Hand).as_slice());
        all_cards.reverse();
        let split = all_cards.len().min(3);
        let new_hand = all_cards.split_off(all_cards.len() - split);
        alt.piles
            .set(PileId::Draw, crate::hot::HotPile::from_cards(all_cards));
        alt.piles
            .set(PileId::Hand, crate::hot::HotPile::from_cards(new_hand));
        let obs_b = encode_turn0_predraw_observation(
            &alt,
            &catalog,
            catalog.policy_summary(),
            84,
            PotionHoldback::unlimited(),
            &val,
        );
        let bytes_a = unsafe {
            std::slice::from_raw_parts(
                (&obs_a as *const EntityObs).cast::<u8>(),
                std::mem::size_of::<EntityObs>(),
            )
        };
        let bytes_b = unsafe {
            std::slice::from_raw_parts(
                (&obs_b as *const EntityObs).cast::<u8>(),
                std::mem::size_of::<EntityObs>(),
            )
        };
        assert_eq!(
            bytes_a, bytes_b,
            "Turn-0 pre-draw obs must be bit-exact invariant to hand/draw split"
        );

        // 41-bin histogram head round-trip (f32 + i8) and valid probability simplex
        let w2 = EntityTransformerWeights::deterministic_test_weights(64, 1, 4, 128);
        assert_eq!(w2.hist_bins, DEFAULT_HIST_BINS);
        let raw = w2.to_bytes();
        let w2_re = EntityTransformerWeights::from_bytes(&raw).unwrap();
        assert_eq!(w2_re.hist_bins, DEFAULT_HIST_BINS);
        let fc_a = w2.predict_turn0_value(
            &state,
            &catalog,
            catalog.policy_summary(),
            84,
            PotionHoldback::unlimited(),
            &val,
        );
        let fc_b = w2_re.predict_turn0_value(
            &alt,
            &catalog,
            catalog.policy_summary(),
            84,
            PotionHoldback::unlimited(),
            &val,
        );
        assert_eq!(fc_a.hp_hist_probs.len(), DEFAULT_HIST_BINS);
        let sum_p: f32 = fc_a.hp_hist_probs.iter().sum();
        assert!(
            (sum_p - 1.0).abs() < 1e-5,
            "hist probs must sum to 1, got {sum_p}"
        );
        assert!((fc_a.win_prob - fc_b.win_prob).abs() < 1e-6);
        assert!(
            (fc_a.expected_hp_frac_hist.unwrap() - fc_b.expected_hp_frac_hist.unwrap()).abs()
                < 1e-6
        );
    }

    /// Sweep 2 action & selection feature-blindness audit:
    /// verifies that across `EndTurn`, `Play` (distinct cards & targets),
    /// `UsePotion` (distinct potions & targets), `Select(CardUid)`, and
    /// `Select(OptionIndex)` (Generation potion modal, multi-card Hand
    /// selection, single-card Hand selection, generated card modal, and
    /// Draw-pile selection), distinct legal actions never collapse to
    /// identical or all-zero `EntityObs` action representations, while
    /// keeping the `21,876`-byte `ET02` wire layout intact.
    #[test]
    fn audit_distinct_legal_actions_have_distinct_nonzero_entity_obs_features() {
        use crate::boundary::HotBoundary;
        use crate::canonical::{
            CanonicalCardV2, CanonicalRngV2, CanonicalStateV2, STATE_SCHEMA_V2,
        };
        use crate::ids::CardId;
        use serde_json::{Value, json};
        use std::collections::BTreeMap;

        assert_eq!(std::mem::size_of::<EntityObs>(), 21_876);

        let mk_card = |id: &str, uid: u64| -> CanonicalCardV2 {
            serde_json::from_value(json!({ "id": id, "uid": uid, "upgrade": 0 })).unwrap()
        };
        let make_doc = |hand: Vec<CanonicalCardV2>,
                        draw: Vec<CanonicalCardV2>,
                        relics: Vec<&str>,
                        potions: Vec<&str>,
                        n_monsters: usize|
         -> CanonicalStateV2 {
            let mut player: BTreeMap<String, Value> = BTreeMap::new();
            player.insert("hp".into(), json!(70));
            player.insert("max_hp".into(), json!(80));
            player.insert(
                "player_phase".into(),
                json!(crate::engine::admission::PHASE_ORDINARY_ACTIONS),
            );
            player.insert("next_card_uid".into(), json!(50));
            player.insert("reward_card_pool".into(), json!("Ironclad"));
            player.insert("entropy_card_pool".into(), json!("ironclad"));
            player.insert(
                "splash_unlock_epochs".into(),
                json!(crate::content_tables::UNLOCK_EPOCH_UNIVERSE_V1101.as_slice()),
            );
            if !relics.is_empty() {
                player.insert("relics_entering".into(), json!(relics));
            }
            if !potions.is_empty() {
                player.insert("potions".into(), json!(potions));
                player.insert("potion_slots".into(), json!(potions));
            }
            let monsters: Vec<BTreeMap<String, Value>> = (0..n_monsters)
                .map(|i| {
                    let mut m: BTreeMap<String, Value> = BTreeMap::new();
                    m.insert("kind".into(), json!("NIBBIT"));
                    m.insert("hp".into(), json!(30 + i * 15));
                    m.insert("max_hp".into(), json!(30 + i * 15));
                    m
                })
                .collect();
            let mut piles = BTreeMap::new();
            piles.insert("hand".into(), hand);
            piles.insert("draw".into(), draw);
            piles.insert("discard".into(), Vec::new());
            let mut rng = BTreeMap::new();
            for stream in ["ai", "rng", "sel", "targets", "niche", "generation"] {
                rng.insert(
                    stream.into(),
                    CanonicalRngV2 {
                        words: [17, 29, 43, 61],
                        counter: 0,
                    },
                );
            }
            CanonicalStateV2 {
                schema: STATE_SCHEMA_V2.into(),
                game_build: Some("v0.115.0".into()),
                player,
                monsters,
                piles,
                rng,
                continuations: Vec::new(),
                refusal: None,
            }
        };

        let act_key = |obs: &EntityObs, i: usize| -> ([u32; 48], [i16; 4], [i8; 4]) {
            let mut bits = [0u32; 48];
            for (k, &v) in obs.act_dense[i].iter().enumerate() {
                bits[k] = v.to_bits();
            }
            (bits, obs.act_ids[i], obs.act_ptrs[i])
        };
        let dense_nonzero =
            |obs: &EntityObs, i: usize| -> bool { obs.act_dense[i].iter().any(|&v| v != 0.0) };
        let encode = |state: &HotState, catalog: &Catalog, actions: &[Action]| -> EntityObs {
            encode_entity_observation(
                state,
                &DrawKnowledge::none(),
                catalog,
                catalog.policy_summary(),
                actions,
                75,
                PotionHoldback::unlimited(),
                0,
            )
        };

        // 1. Play (distinct cards & targets) + UsePotion (distinct potions & targets) + EndTurn
        {
            let doc = make_doc(
                vec![
                    mk_card("STRIKE_IRONCLAD", 1),
                    mk_card("BASH", 2),
                    mk_card("DEFEND_IRONCLAD", 3),
                ],
                vec![mk_card("INFLAME", 4)],
                vec![],
                vec!["FIRE_POTION", "BLOCK_POTION"],
                2,
            );
            let cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
            let st = HotBoundary::from_canonical(&doc, &cat).unwrap();
            let acts = engine::legal_actions(&st, &cat);
            assert!(acts.len() >= 8);
            let obs = encode(&st, &cat, &acts);
            for i in 0..acts.len() {
                assert!(
                    dense_nonzero(&obs, i),
                    "action {i} ({:?}) all-zero",
                    acts[i]
                );
                for j in (i + 1)..acts.len() {
                    assert_ne!(
                        act_key(&obs, i),
                        act_key(&obs, j),
                        "distinct actions {:?} and {:?} collided",
                        acts[i],
                        acts[j]
                    );
                }
            }
        }

        // 2. Generation potion modal (`AttackPotion`): 3 offered cards + Skip
        {
            let doc = make_doc(
                vec![mk_card("STRIKE_IRONCLAD", 1)],
                vec![mk_card("DEFEND_IRONCLAD", 2)],
                vec![],
                vec!["ATTACK_POTION"],
                1,
            );
            let cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
            let st = HotBoundary::from_canonical(&doc, &cat).unwrap();
            let mut ev = Vec::new();
            let parked = engine::apply_action_into(
                &st,
                &cat,
                &Action::UsePotion {
                    slot: 0,
                    target: None,
                },
                &mut ev,
            )
            .unwrap();
            let acts = engine::legal_actions(&parked, &cat);
            assert_eq!(acts.len(), 4, "AttackPotion offers 3 cards + Skip");
            let obs = encode(&parked, &cat, &acts);
            for i in 0..3 {
                assert!(dense_nonzero(&obs, i));
                assert_eq!(
                    obs.act_dense[i][3], 1.0,
                    "card offer {i} must set Select flag"
                );
                assert_eq!(
                    obs.act_dense[i][39], 1.0,
                    "card offer {i} must set Positive polarity"
                );
                assert!(
                    obs.act_ids[i][0] >= 0,
                    "card offer {i} must populate card_id"
                );
            }
            // Skip option (index 3) is distinct from all 3 offers.
            assert_eq!(
                obs.act_dense[3][4], 1.0,
                "Skip must set OptionIndex fallback flag"
            );
            for i in 0..4 {
                for j in (i + 1)..4 {
                    assert_ne!(
                        act_key(&obs, i),
                        act_key(&obs, j),
                        "AttackPotion offers {i} and {j} collided"
                    );
                }
            }
        }

        // 3. Multi-card Hand selection (`GamblingChip`):
        //    Skip `[]` vs `{Defend}` vs `{Defend, Defend}` vs `{Inflame, ShrugItOff}` vs `{Inflame, Defend}`
        {
            let mut doc = make_doc(
                vec![
                    mk_card("INFLAME", 1),
                    mk_card("SHRUG_IT_OFF", 2),
                    mk_card("DEFEND_IRONCLAD", 3),
                    mk_card("DEFEND_IRONCLAD", 4),
                ],
                vec![
                    mk_card("STRIKE_IRONCLAD", 5),
                    mk_card("STRIKE_IRONCLAD", 6),
                    mk_card("STRIKE_IRONCLAD", 7),
                    mk_card("STRIKE_IRONCLAD", 8),
                ],
                vec!["RELIC.GAMBLING_CHIP"],
                vec![],
                1,
            );
            doc.player.insert("gambling_chip".into(), json!(true));
            let cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
            let mut st = HotBoundary::from_canonical(&doc, &cat).unwrap();
            st.turn = 1;
            // Park GamblingChip directly over the 4-card Hand.
            let entries: Vec<crate::hot::FrozenAutoBatchEntry> = st
                .piles
                .get(PileId::Hand)
                .as_slice()
                .iter()
                .copied()
                .map(|card| crate::hot::FrozenAutoBatchEntry {
                    card,
                    state: crate::hot::CardInstanceState::default(),
                })
                .collect();
            st.fanouts
                .set_batch_nine_relic_pending(Some(crate::hot::RelicPendingRecord {
                    kind: crate::hot::RelicPendingKind::GamblingChip,
                    entries,
                }));
            st.pending = Some(std::sync::Arc::new(
                crate::hot::PendingSelection::relic_selection(),
            ));

            let find_ord = |uids: &[u32]| -> Action {
                let ans = engine::recorded_selection_answer(&st, &cat, uids)
                    .unwrap()
                    .unwrap_or_else(|| panic!("expected GamblingChip answer for {uids:?}"));
                Action::Select { answer: ans }
            };
            let probed = vec![
                find_ord(&[]),
                find_ord(&[3]),
                find_ord(&[3, 4]),
                find_ord(&[1, 2]),
                find_ord(&[1, 3]),
            ];
            let obs = encode(&st, &cat, &probed);
            // Non-empty Hand selections populate `act_ptrs[0]` (and `act_ptrs[3]` for 2+ cards).
            assert_eq!(
                obs.act_ptrs[0],
                [-1, -1, -1, -1],
                "empty discard has no hand ptr"
            );
            assert!(obs.act_ptrs[1][0] >= 0, "1-card discard must set ptr_hand");
            assert!(
                obs.act_ptrs[2][0] >= 0 && obs.act_ptrs[2][3] >= 0,
                "2-card discard must set ptr_hand and ptr_sel"
            );
            assert!(
                obs.act_ptrs[3][0] >= 0 && obs.act_ptrs[3][3] >= 0,
                "{{Inflame, Shrug}} must set ptr_hand and ptr_sel"
            );
            // Even WITHOUT `act_ptrs`, `(act_dense, act_ids)` alone must distinguish
            // all 5 options (`[]`, `{Defend}`, `{Defend, Defend}`, `{Inflame, Shrug}`, `{Inflame, Defend}`).
            for i in 0..probed.len() {
                assert!(dense_nonzero(&obs, i));
                for j in (i + 1)..probed.len() {
                    let (bi, idi, _) = act_key(&obs, i);
                    let (bj, idj, _) = act_key(&obs, j);
                    assert_ne!(
                        (bi, idi),
                        (bj, idj),
                        "GamblingChip options {i} and {j} had identical (act_dense, act_ids)"
                    );
                }
            }
        }

        // 4. Single-card Hand selection (`TrueGrit+`) & `Select(CardUid)`
        {
            let mut doc = make_doc(
                vec![
                    mk_card("TRUE_GRIT", 1),
                    mk_card("STRIKE_IRONCLAD", 2),
                    mk_card("DEFEND_IRONCLAD", 3),
                ],
                vec![mk_card("INFLAME", 4)],
                vec![],
                vec![],
                1,
            );
            doc.piles.get_mut("hand").unwrap()[0].upgrade = 1;
            let cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
            let st = HotBoundary::from_canonical(&doc, &cat).unwrap();
            let mut ev = Vec::new();
            let parked = engine::apply_action_into(
                &st,
                &cat,
                &Action::Play {
                    uid: 1,
                    target: None,
                    selection: crate::engine::SelectionRef::NONE,
                },
                &mut ev,
            )
            .unwrap();
            let acts = engine::legal_actions(&parked, &cat);
            assert_eq!(acts.len(), 2);
            let obs = encode(&parked, &cat, &acts);
            assert!(obs.act_ptrs[0][0] >= 0 && obs.act_ptrs[1][0] >= 0);
            assert_ne!(obs.act_ptrs[0][0], obs.act_ptrs[1][0]);
            assert_ne!(act_key(&obs, 0), act_key(&obs, 1));
        }

        // 5. Generated card modal (`Discovery`): 3 offers + Skip
        {
            let doc = make_doc(
                vec![mk_card("DISCOVERY", 1)],
                vec![mk_card("STRIKE_IRONCLAD", 2)],
                vec![],
                vec![],
                1,
            );
            let cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
            let st = HotBoundary::from_canonical(&doc, &cat).unwrap();
            let mut ev = Vec::new();
            let parked = engine::apply_action_into(
                &st,
                &cat,
                &Action::Play {
                    uid: 1,
                    target: None,
                    selection: crate::engine::SelectionRef::NONE,
                },
                &mut ev,
            )
            .unwrap();
            let acts = engine::legal_actions(&parked, &cat);
            assert_eq!(acts.len(), 4);
            let obs = encode(&parked, &cat, &acts);
            for i in 0..4 {
                assert!(dense_nonzero(&obs, i));
                for j in (i + 1)..4 {
                    assert_ne!(act_key(&obs, i), act_key(&obs, j));
                }
            }
            assert_ne!(
                obs.act_ids[0][0],
                i16::try_from(CardId::Discovery as u16).unwrap()
            );
        }
    }

    #[test]
    fn fool_aim_slumber_and_missing_monster_kinds_in_entity_obs() {
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::hot::{HotCard, HotMonster, HotPile, HotState, PileId};
        use crate::ids::{CardId, MonsterKind, PowerId};

        assert_eq!(std::mem::size_of::<EntityObs>(), 21_876);

        // All 9 newly mapped MonsterKinds resolve to valid acts (never -1).
        for (kind, expected_act) in [
            (MonsterKind::AssassinRubyRaider, 0),
            (MonsterKind::AxeRubyRaider, 0),
            (MonsterKind::BruteRubyRaider, 0),
            (MonsterKind::CrossbowRubyRaider, 0),
            (MonsterKind::TrackerRubyRaider, 0),
            (MonsterKind::BattleFriendV1, 0),
            (MonsterKind::BattleFriendV2, 1),
            (MonsterKind::FakeMerchantMonster, 1),
            (MonsterKind::BattleFriendV3, 2),
        ] {
            let mut s = HotState::at_defaults();
            s.monsters_mut().push(HotMonster::new(kind, 30));
            let (act, _tier) = infer_act_and_tier_from_monsters(&s);
            assert_eq!(act, expected_act, "{kind:?} expected act {expected_act}");
        }

        // SlumberingBeetle with PowerId::Slumber > 0 sets monster token md[29] == 1.0,
        // and HeavyShot with PowerId::Aim = 5 reflects Aim-boosted damage in hand token.
        let mut builder = CatalogBuilder::new();
        let heavy = builder
            .intern_reachable(CardIdentity {
                id: CardId::HeavyShot,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        builder
            .intern_monster(MonsterKind::SlumberingBeetle)
            .unwrap();
        let catalog = builder.build();
        let mut state = HotState::at_defaults();
        state.hp = 60;
        state.max_hp = 70;
        state.energy = 3;
        state
            .powers
            .set(PowerId::Aim, crate::powers::SlotWire::Int, 5);
        state.piles.set(
            PileId::Hand,
            HotPile::from_cards(vec![HotCard {
                uid: 1,
                atom: heavy,
                flags: 0,
            }]),
        );
        let mut m = HotMonster::new(MonsterKind::SlumberingBeetle, 80);
        m.max_hp = 80;
        m.powers
            .set(PowerId::Slumber, crate::powers::SlotWire::Int, 3);
        state.monsters_mut().push(m);

        let obs = encode_entity_observation(
            &state,
            &DrawKnowledge::none(),
            &catalog,
            catalog.policy_summary(),
            &[Action::EndTurn],
            80,
            PotionHoldback::unlimited(),
            0,
        );
        // Monster token slot 0 (`MONSTER_TOK_OFFSET`) has md[29] == 1.0 for PowerId::Slumber.
        assert_eq!(obs.tok_dense[MONSTER_TOK_OFFSET][29], 1.0);
        // Hand token slot 0 (`HAND_TOK_OFFSET`) reflects 16 + 5*3 = 31 damage (31/30 > 1.0),
        // whereas without Aim it would be 16/30 = 0.533.
        assert!(
            (obs.tok_dense[HAND_TOK_OFFSET][20] - 31.0 / 30.0).abs() < 1e-4,
            "expected HeavyShot hand dmg 31/30, got {}",
            obs.tok_dense[HAND_TOK_OFFSET][20]
        );
    }

    #[test]
    fn bygone_effigy_slow_bound_to_entity_monster_power_bag() {
        let mut builder = CatalogBuilder::new();
        let sow = builder
            .intern_reachable(CardIdentity {
                id: CardId::Sow,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        builder.intern_monster(MonsterKind::BygoneEffigy).unwrap();
        let catalog = builder.build();

        let mut state = HotState::at_defaults();
        state.hp = 60;
        state.max_hp = 70;
        state.energy = 3;
        state.piles.set(
            PileId::Hand,
            HotPile::from_cards(vec![HotCard {
                uid: 1,
                atom: sow,
                flags: 0,
            }]),
        );
        let mut effigy = HotMonster::new(MonsterKind::BygoneEffigy, 127);
        effigy.max_hp = 127;
        state.monsters_mut().push(effigy);
        let actions = [
            Action::Play {
                uid: 1,
                target: None,
                selection: crate::engine::SelectionRef::NONE,
            },
            Action::EndTurn,
        ];

        // Slow == 0: PowerId::Slow not bound, Sow exact_dmg == 12/30.
        let obs0 = encode_entity_observation(
            &state,
            &DrawKnowledge::none(),
            &catalog,
            catalog.policy_summary(),
            &actions,
            127,
            PotionHoldback::unlimited(),
            0,
        );
        assert!(
            !obs0.mon_pow_ids[0].contains(&(PowerId::Slow as u16 as i16)),
            "Slow=0 should not populate mon_pow_ids"
        );
        assert!((obs0.act_dense[0][40] - 12.0 / 30.0).abs() < 1e-5);

        // Slow == 2: PowerId::Slow bound with signed_log(2)/3.0, Sow exact_dmg == 14/30.
        assert!(state.monsters_mut()[0].set_bygone_effigy_slow(2));
        let obs2 = encode_entity_observation(
            &state,
            &DrawKnowledge::none(),
            &catalog,
            catalog.policy_summary(),
            &actions,
            127,
            PotionHoldback::unlimited(),
            0,
        );
        let slot = obs2.mon_pow_ids[0]
            .iter()
            .position(|&pid| pid == PowerId::Slow as u16 as i16);
        assert!(
            slot.is_some(),
            "expected PowerId::Slow in BygoneEffigy mon_pow_ids: {:?}",
            obs2.mon_pow_ids[0]
        );
        let expected_w = signed_log(2) / 3.0;
        assert!(
            (obs2.mon_pow_ws[0][slot.unwrap()] - expected_w).abs() < 1e-5,
            "expected Slow weight {expected_w}, got {}",
            obs2.mon_pow_ws[0][slot.unwrap()]
        );
        assert!((obs2.act_dense[0][40] - 14.0 / 30.0).abs() < 1e-5);
    }
}

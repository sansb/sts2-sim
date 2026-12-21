//! Two-phase hidden-information ISMCTS turning-point analyzer (#4354).
//!
//! Given a fight's root state and the player's recorded action sequence, this
//! module identifies genuine decision turning points without peeking at hidden
//! draw order or RNG streams:
//!
//! 1. **Phase 1 (Candidate scan):** Replays the player's exact recorded line,
//!    tracking [`DrawKnowledge`] via [`hidden::observe_step`] and matching the
//!    player's remaining potion restraint from each step onward. At each
//!    non-forced decision point, runs observation-only ISMCTS and collects
//!    steps where the policy genuinely prefers an observationally distinct
//!    action over the player's move.
//! 2. **Phase 2 (Paired common-random-numbers counterfactuals):** At the top
//!    `max_candidates` divergent decisions, constructs `phase2_worlds` hidden
//!    worlds consistent with the player's observation at step `k` (World 0 =
//!    true remaining draws/RNG, still hidden from the continuation policy;
//!    Worlds `1..W` = determinized resamples). On every world, runs paired
//!    closed-loop continuations after taking the player's action (Branch H)
//!    versus the policy's alternative (Branch B) under the exact same
//!    remaining potion holdback and continuation seed schedule.
//! 3. **Weak-policy self-check & honesty contract:** Compares the continuation
//!    policy's World-0 performance against what the human actually achieved in
//!    the fight. If the human won yet the continuation policy lost on World 0
//!    from both branches (or significantly underperformed the human's actual
//!    outcome without a clear multi-world edge), the candidate is flagged with
//!    `weak_policy_warning` and downgraded so weak-policy noise is never
//!    presented as coaching advice.

#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

use serde::Serialize;

use crate::catalog::Catalog;
use crate::engine::{self, Action, LegalActionBuffer, SelectionAnswer};
use crate::exact_solve_v1::ExactSolveActionV1;
use crate::hidden::{self, DrawKnowledge, PolicyRng};
use crate::hot::{HotState, PileId};
use crate::ismcts::{
    self, Information, IsmctsParams, LeafValueAnneal, PotionHoldback, RootSearchMode, SearchBudget,
};
use crate::ismcts_policy::IsmctsPolicy;
use crate::search::{fairy_count, revives_consumed, win_reward_from_hp};
#[cfg(target_arch = "wasm32")]
use crate::wasm_clock::Instant;

/// Maximum number of Phase-2 candidates admitted by [`ReviewConfig`].
pub const MAX_REVIEW_CANDIDATES: usize = 16;
/// Maximum number of paired Phase-2 hidden worlds admitted by [`ReviewConfig`].
pub const MAX_REVIEW_WORLDS: u32 = 32;
/// Maximum continuation actions preserved on World 0 for each counterfactual branch.
const MAX_PREVIEW_ACTIONS: usize = 8;
/// Safety ceiling on closed-loop decisions per continuation world.
const MAX_CONTINUATION_DECISIONS: u64 = 400;

/// How potion usage is constrained during counterfactual comparisons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HoldbackMode {
    /// At step `k`, permit at most the number of potions the player actually
    /// drinks at steps `>= k`, and hold every occupied belt slot present at
    /// step `k` that the player never drinks at steps `>= k`.
    #[default]
    MatchPlayerRemaining,
    /// Apply a fixed [`PotionHoldback`] from the root state onward (decremented
    /// by potions already drunk before step `k`).
    Fixed(PotionHoldback),
}

/// Configuration for [`review_hidden`].
#[derive(Clone, Debug)]
pub struct ReviewConfig {
    /// Phase-1 scan iteration cap per human decision.
    pub phase1_iterations: u64,
    /// Minimum Phase-1 iterations before `phase1_max_millis` may stop the scan
    /// (prevents Act-3 boss starvation; bounded by `phase1_iterations` and a
    /// hard 4x/150ms safety ceiling).
    pub phase1_min_iterations: u64,
    /// Optional wall-clock cap in milliseconds per Phase-1 decision scan.
    pub phase1_max_millis: Option<u64>,
    /// Maximum divergent decision candidates promoted to Phase 2 (`1..=16`).
    pub max_candidates: usize,
    /// Paired common-random-numbers hidden worlds per Phase-2 candidate (`1..=32`).
    pub phase2_worlds: u32,
    /// Phase-2 closed-loop continuation iteration cap per move.
    pub phase2_iterations: u64,
    /// Minimum Phase-2 iterations per move before `phase2_max_millis` may stop
    /// the search (prevents Act-3 boss starvation; bounded by `phase2_iterations`
    /// and a hard 4x/180ms safety ceiling).
    pub phase2_min_iterations: u64,
    /// Optional wall-clock cap in milliseconds per Phase-2 continuation move.
    pub phase2_max_millis: Option<u64>,
    /// Turn cutoff past which a fight counts as a non-win.
    pub horizon: i16,
    /// Base deterministic RNG seed.
    pub seed: u64,
    /// Potion holdback discipline for Phase 1 and Phase 2.
    pub holdback: HoldbackMode,
    /// Minimum Phase-1 visit-share gap (`bot_share - human_share`) to consider
    /// a divergent decision as a candidate.
    pub min_phase1_visit_gap: f64,
}

impl Default for ReviewConfig {
    fn default() -> Self {
        Self {
            phase1_iterations: 100_000,
            phase1_min_iterations: 96,
            phase1_max_millis: Some(40),
            max_candidates: 5,
            phase2_worlds: 6,
            phase2_iterations: 100_000,
            phase2_min_iterations: 160,
            phase2_max_millis: Some(60),
            horizon: 20,
            seed: 2,
            holdback: HoldbackMode::MatchPlayerRemaining,
            min_phase1_visit_gap: 0.05,
        }
    }
}

fn adaptive_budget(min_iters: u64, max_millis: Option<u64>, min_hard_ms: u64) -> SearchBudget {
    if min_iters == 0 {
        SearchBudget::flat_millis(max_millis)
    } else {
        SearchBudget::adaptive(
            min_iters,
            max_millis,
            max_millis.map(|ms| ms.saturating_mul(4).max(min_hard_ms)),
        )
    }
}

/// Why a hidden-information turning-point review refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewRefusal {
    /// Request parameters out of valid range.
    InvalidConfig(String),
    /// The recorded human action list was empty.
    EmptyReplay,
    /// Recorded action at `step` is illegal or refused by the engine.
    IllegalHumanAction { step: usize, detail: String },
    /// Observation tracking refused at `step` (I5: never approximate draw knowledge).
    HiddenStep { step: usize, detail: String },
    /// ISMCTS refused at `step`.
    Ismcts { step: usize, detail: String },
}

/// Grounded confidence classification of a Phase-2 counterfactual turning point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TurningPointVerdict {
    /// Positive paired counterfactual gain exceeding 1 SE with majority worlds
    /// improved and passing the World-0 weak-policy check.
    Confirmed,
    /// Positive paired edge with smaller magnitude, higher variance, or a
    /// World-0 weak-policy caveat despite a strong multi-world win-rate gain.
    Suggestive,
    /// Negligible or commutative difference (`|delta_hp| < 2` and `delta_win == 0`).
    Tied,
    /// Closed-loop continuation actually favored the player's move over Phase 1's pick.
    Reversed,
    /// Continuation policy underperformed the human's actual World-0 outcome
    /// without a strong multi-world edge; suppressed from coaching claims.
    WeakPolicy,
}

impl TurningPointVerdict {
    /// Machine-stable snake_case name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Suggestive => "suggestive",
            Self::Tied => "tied",
            Self::Reversed => "reversed",
            Self::WeakPolicy => "weak_policy",
        }
    }
}

/// Observable enemy summary at a decision step.
#[derive(Clone, Debug, Serialize)]
pub struct EnemySnapshot {
    pub slot: usize,
    pub kind: String,
    pub hp: i32,
    pub max_hp: i32,
    pub block: i32,
    pub alive: bool,
    pub intent: Option<String>,
    pub intent_damage: Option<i32>,
    pub intent_hits: Option<i32>,
}

/// Observable board summary at one decision step (zero hidden draw/RNG data).
#[derive(Clone, Debug, Serialize)]
pub struct StepSnapshot {
    pub step: usize,
    pub turn: i16,
    pub player_hp: i32,
    pub player_max_hp: i32,
    pub player_block: i32,
    pub energy: i16,
    pub hand: Vec<String>,
    pub enemies: Vec<EnemySnapshot>,
    pub remaining_potions_allowed: Option<u32>,
}

/// One top action from Phase 1's root statistics.
#[derive(Clone, Debug, Serialize)]
pub struct Phase1RootEntry {
    pub action: ExactSolveActionV1,
    pub label: String,
    pub visits: u64,
    pub visit_share: f64,
    pub win_rate: f64,
    pub mean_final_hp: f64,
    pub rollout_mean: f64,
}

/// Outcome of one closed-loop continuation branch on one hidden world.
#[derive(Clone, Debug, Serialize)]
pub struct BranchOutcome {
    pub played: bool,
    pub refusal: Option<String>,
    pub won: bool,
    pub final_hp: i32,
    pub turns: i16,
    pub potions_used: u32,
    /// One-time revive resources (Lizard Tail / Fairy in a Bottle) consumed on this branch (#4411).
    pub revives_used: u32,
    pub decisions: u64,
}

/// Paired Branch-H (human move) vs Branch-B (alternative move) outcome on one
/// common hidden world.
#[derive(Clone, Debug, Serialize)]
pub struct PairedWorldOutcome {
    pub world: u32,
    pub human_branch: BranchOutcome,
    pub bot_branch: BranchOutcome,
    /// `bot.won - human.won` (`+1`, `0`, or `-1`).
    pub delta_win: i8,
    /// `bot.final_hp - human.final_hp`.
    pub delta_hp: i32,
    /// `bot.revives_used - human.revives_used` (positive = bot spent more revives = worse).
    pub delta_revives: i32,
}

/// One fully evaluated Phase-2 turning point with grounded telemetry.
#[derive(Clone, Debug, Serialize)]
pub struct TurningPoint {
    pub step: usize,
    pub turn: i16,
    /// Decision index within `turn` (0-based among recorded actions on that turn),
    /// matching RelayTheSpire's decision URL grammar (`turn / k`).
    pub turn_action_index: usize,
    pub state: StepSnapshot,
    pub human_action: ExactSolveActionV1,
    pub human_label: String,
    pub bot_action: ExactSolveActionV1,
    pub bot_label: String,
    pub phase1_priority: f64,
    pub phase1_human_visits: u64,
    pub phase1_bot_visits: u64,
    pub phase1_total_visits: u64,
    pub phase1_top_actions: Vec<Phase1RootEntry>,
    pub paired_worlds: u32,
    pub human_win_rate: f64,
    pub bot_win_rate: f64,
    pub paired_delta_win: f64,
    pub paired_delta_win_se: f64,
    pub human_mean_hp: f64,
    pub bot_mean_hp: f64,
    pub human_median_hp: f64,
    pub bot_median_hp: f64,
    pub paired_delta_hp: f64,
    pub paired_delta_hp_se: f64,
    /// Mean `bot.revives_used - human.revives_used` across paired worlds (#4411).
    pub paired_delta_revives: f64,
    pub bot_better_worlds: u32,
    pub tied_worlds: u32,
    pub human_better_worlds: u32,
    pub weak_policy_warning: bool,
    pub verdict: TurningPointVerdict,
    pub verdict_reason: String,
    /// First up to 8 continuation actions on World 0 after taking `human_action`.
    pub world0_human_continuation: Vec<String>,
    /// First up to 8 continuation actions on World 0 after taking `bot_action`.
    pub world0_bot_continuation: Vec<String>,
    pub worlds: Vec<PairedWorldOutcome>,
}

/// Complete output of [`review_hidden`].
#[derive(Clone, Debug, Serialize)]
pub struct ReviewReport {
    pub policy: String,
    pub start_hp: i32,
    pub human_won: bool,
    pub human_final_hp: i32,
    pub human_turns: i16,
    pub human_potions_used: u32,
    /// One-time revive resources (Lizard Tail / Fairy in a Bottle) consumed on the player's line (#4411).
    pub human_revives_used: u32,
    pub total_steps: usize,
    pub scanned_decisions: usize,
    pub divergent_decisions: usize,
    pub turning_points: Vec<TurningPoint>,
    pub phase1_elapsed_ms: u64,
    pub phase2_elapsed_ms: u64,
    pub total_elapsed_ms: u64,
}

/// Whether two post-action combat states are identical up to discard/exhaust
/// pile ordering (which is shuffled before recycle and strategically
/// unobservable). Every other field — HP, Block, Energy, Stars, Monsters,
/// Powers, Hand, Draw Pile, CardStates, Orbs, Fanouts, RNG, Relic counters,
/// and Turn History — must match strictly.
#[must_use]
fn states_equal_modulo_discard_order(a: &HotState, b: &HotState) -> bool {
    if a.hp != b.hp
        || a.block != b.block
        || a.energy != b.energy
        || a.stars != b.stars
        || a.turn != b.turn
        || a.monsters != b.monsters
        || a.powers != b.powers
        || a.piles.get(PileId::Hand) != b.piles.get(PileId::Hand)
        || a.piles.get(PileId::Draw) != b.piles.get(PileId::Draw)
    {
        return false;
    }
    let mut a_canon = a.clone();
    let mut b_canon = b.clone();
    for pile in [PileId::Discard, PileId::Exhaust] {
        a_canon
            .piles
            .get_mut(pile)
            .make_mut()
            .sort_unstable_by_key(|c| c.uid);
        b_canon
            .piles
            .get_mut(pile)
            .make_mut()
            .sort_unstable_by_key(|c| c.uid);
    }
    a_canon == b_canon
}

/// Whether choosing `bot_action` at `replayed[idx]` is a strictly commutative
/// same-turn reordering of moves the player already executed on that turn.
///
/// Finds the earliest subsequent step `j` on the same turn where the player
/// took an action observationally identical to `bot_action`, replays
/// `[h[j], h[0], ..., h[j-1]]` through the engine, and returns `true` only if
/// the resulting state equals the player's actual post-`h[j]` state modulo
/// discard/exhaust ordering. Any order-dependent trigger (Vulnerable, Weak,
/// Vigor, energy discount, card draw, Sharp Hide, Pen Nib, etc.) produces a
/// distinct state and returns `false`.
fn is_commutative_same_turn_reorder(
    replayed: &[ReplayedStep],
    idx: usize,
    bot_action: Action,
    final_state: &HotState,
    catalog: &Catalog,
) -> bool {
    if !matches!(bot_action, Action::Play { .. } | Action::UsePotion { .. }) {
        return false;
    }
    let turn = replayed[idx].turn;
    let max_j = (idx + 8).min(replayed.len().saturating_sub(1));
    let mut match_j = None;
    for j in (idx + 1)..=max_j {
        if replayed[j].turn != turn || matches!(replayed[j].human_action, Action::EndTurn) {
            break;
        }
        if actions_observationally_identical(
            &replayed[idx].state_before,
            replayed[j].human_action,
            bot_action,
        ) {
            match_j = Some(j);
            break;
        }
    }
    let Some(j) = match_j else {
        return false;
    };
    let mut events = Vec::new();
    let Ok(mut reordered) = engine::apply_action_into(
        &replayed[idx].state_before,
        catalog,
        &replayed[j].human_action,
        &mut events,
    ) else {
        return false;
    };
    for step in replayed.iter().take(j).skip(idx) {
        let Ok(next) =
            engine::apply_action_into(&reordered, catalog, &step.human_action, &mut events)
        else {
            return false;
        };
        reordered = next;
    }
    let actual_after = if j + 1 < replayed.len() {
        &replayed[j + 1].state_before
    } else {
        final_state
    };
    states_equal_modulo_discard_order(&reordered, actual_after)
}

/// Whether two legal actions at `state` are observationally identical
/// (e.g., playing either of two identical unupgraded Strikes on the same
/// target, with identical per-instance card state).
#[must_use]
pub fn actions_observationally_identical(state: &HotState, a: Action, b: Action) -> bool {
    if a == b {
        return true;
    }
    let (
        Action::Play {
            uid: u1,
            target: t1,
            selection: s1,
        },
        Action::Play {
            uid: u2,
            target: t2,
            selection: s2,
        },
    ) = (a, b)
    else {
        return false;
    };
    if t1 != t2 || s1 != s2 {
        return false;
    }
    let hand = state.piles.get(PileId::Hand).as_slice();
    let Some(c1) = hand.iter().find(|c| c.uid == u1) else {
        return false;
    };
    let Some(c2) = hand.iter().find(|c| c.uid == u2) else {
        return false;
    };
    c1.atom == c2.atom
        && c1.flags == c2.flags
        && state.card_states.get(u1) == state.card_states.get(u2)
}

/// Compute the potion holdback matching the player's actual remaining potion
/// usage from `step` onward: at most the number of potions the player drinks
/// at `human_actions[step..]`, holding every occupied belt slot present in
/// `state` that the player never drinks from `step` onward.
#[must_use]
pub fn remaining_holdback_at(
    state: &HotState,
    human_actions: &[Action],
    step: usize,
) -> PotionHoldback {
    let mut remaining_drinks = 0u32;
    let mut drunk_slots = 0u64;
    for action in human_actions.get(step..).unwrap_or(&[]) {
        if let Action::UsePotion { slot, .. } = *action {
            remaining_drinks = remaining_drinks.saturating_add(1);
            if slot < 64 {
                drunk_slots |= 1u64 << slot;
            }
        }
    }
    let mut holdback = PotionHoldback {
        max_drinks: Some(remaining_drinks),
        held_slots: 0,
    };
    for (slot_idx, potion) in state.fanouts.potion_slots().iter().enumerate() {
        if potion.is_some() && slot_idx < 64 {
            let bit = 1u64 << slot_idx;
            if drunk_slots & bit == 0 {
                holdback.held_slots |= bit;
            }
        }
    }
    holdback
}

fn holdback_for_step(
    mode: HoldbackMode,
    state: &HotState,
    human_actions: &[Action],
    step: usize,
    potions_drunk_so_far: u32,
) -> PotionHoldback {
    match mode {
        HoldbackMode::MatchPlayerRemaining => remaining_holdback_at(state, human_actions, step),
        HoldbackMode::Fixed(mut hb) => {
            if let Some(max) = hb.max_drinks {
                hb.max_drinks = Some(max.saturating_sub(potions_drunk_so_far));
            }
            // Only keep held slots that are currently occupied on this step's belt.
            let mut valid_slots = 0u64;
            for (slot_idx, potion) in state.fanouts.potion_slots().iter().enumerate() {
                if potion.is_some() && slot_idx < 64 {
                    let bit = 1u64 << slot_idx;
                    if hb.held_slots & bit != 0 {
                        valid_slots |= bit;
                    }
                }
            }
            hb.held_slots = valid_slots;
            hb
        }
    }
}

fn card_label(catalog: &Catalog, atom: u16) -> String {
    let Some(spec) = catalog.spec(atom) else {
        return format!("CARD#{atom}");
    };
    let mut out = spec.identity.id.as_str().to_string();
    if spec.identity.upgrade > 0 {
        out.push('+');
    }
    if let Some(ench) = spec.identity.enchantment {
        out.push_str(&format!(" [{} {}]", ench.id.as_str(), ench.amount));
    }
    out
}

/// Human-readable label for a legal action in `state`.
#[must_use]
pub fn describe_action(state: &HotState, catalog: &Catalog, action: Action) -> String {
    let target_name = |slot: usize| -> String {
        let Some(m) = state.monsters.get(slot) else {
            return format!("enemy#{slot}");
        };
        let same_kind = state
            .monsters
            .iter()
            .filter(|other| other.kind == m.kind)
            .count();
        if same_kind > 1 {
            let ordinal = state
                .monsters
                .iter()
                .take(slot + 1)
                .filter(|other| other.kind == m.kind)
                .count();
            format!("{}{}", m.kind.as_str(), ordinal)
        } else {
            m.kind.as_str().to_string()
        }
    };
    match action {
        Action::EndTurn => "End Turn".to_string(),
        Action::UsePotion { slot, target } => {
            let potion = state
                .fanouts
                .potion_slots()
                .get(usize::from(slot))
                .copied()
                .flatten()
                .map_or_else(|| format!("Potion#{slot}"), |p| p.as_str().to_string());
            match target {
                Some(t) => format!("Use {potion} -> {}", target_name(usize::from(t))),
                None => format!("Use {potion}"),
            }
        }
        Action::Play { uid, target, .. } => {
            let card = state
                .piles
                .get(PileId::Hand)
                .as_slice()
                .iter()
                .find(|c| c.uid == uid)
                .map_or_else(|| format!("Card#{uid}"), |c| card_label(catalog, c.atom));
            match target {
                Some(t) => format!("Play {card} -> {}", target_name(usize::from(t))),
                None => format!("Play {card}"),
            }
        }
        Action::Select { answer } => {
            let card_name = |uid: u32| -> String {
                [
                    PileId::Hand,
                    PileId::Draw,
                    PileId::Discard,
                    PileId::Exhaust,
                    PileId::Play,
                ]
                .into_iter()
                .find_map(|pile| {
                    state
                        .piles
                        .get(pile)
                        .as_slice()
                        .iter()
                        .find(|c| c.uid == uid)
                        .map(|c| card_label(catalog, c.atom))
                })
                .unwrap_or_else(|| format!("card#{uid}"))
            };
            if let Ok(Some(uids)) = engine::selected_card_uids(state, catalog, answer) {
                if uids.is_empty() {
                    "Select none".to_string()
                } else {
                    let names: Vec<String> = uids.into_iter().map(card_name).collect();
                    format!("Select {}", names.join(", "))
                }
            } else {
                match answer {
                    SelectionAnswer::CardUid(uid) => format!("Select {}", card_name(uid)),
                    SelectionAnswer::OptionIndex(idx) => format!("Select option {}", idx + 1),
                }
            }
        }
    }
}

fn snapshot_state(
    state: &HotState,
    catalog: &Catalog,
    step: usize,
    holdback: PotionHoldback,
) -> StepSnapshot {
    let hand = state
        .piles
        .get(PileId::Hand)
        .as_slice()
        .iter()
        .map(|c| card_label(catalog, c.atom))
        .collect();
    let intents = engine::turn::monster_intents(state, catalog);
    let enemies = state
        .monsters
        .iter()
        .enumerate()
        .map(|(slot, m)| {
            let intent_info = intents.get(slot);
            EnemySnapshot {
                slot,
                kind: m.kind.as_str().to_string(),
                hp: m.hp,
                max_hp: m.max_hp,
                block: m.block,
                alive: m.hp > 0,
                intent: intent_info.and_then(|i| i.intent).map(str::to_string),
                intent_damage: intent_info.and_then(|i| i.damage).map(|v| v as i32),
                intent_hits: intent_info.and_then(|i| i.hits).map(|v| v as i32),
            }
        })
        .collect();
    StepSnapshot {
        step,
        turn: state.turn,
        player_hp: state.hp,
        player_max_hp: state.max_hp,
        player_block: state.block,
        energy: state.energy,
        hand,
        enemies,
        remaining_potions_allowed: holdback.max_drinks,
    }
}

struct ReplayedStep {
    step: usize,
    turn: i16,
    turn_action_index: usize,
    state_before: HotState,
    know_before: DrawKnowledge,
    human_action: Action,
    holdback: PotionHoldback,
    forced: bool,
}

struct Phase1Candidate {
    step_idx: usize,
    bot_action: Action,
    priority: f64,
    human_visits: u64,
    bot_visits: u64,
    total_visits: u64,
    top_actions: Vec<Phase1RootEntry>,
}

struct ContinuationCtx<'a> {
    catalog: &'a Catalog,
    config: &'a ReviewConfig,
    policy: &'a dyn IsmctsPolicy,
}

fn play_continuation(
    ctx: &ContinuationCtx<'_>,
    start_state: &HotState,
    start_know: &DrawKnowledge,
    first_action: Action,
    start_holdback: PotionHoldback,
    seed_base: u64,
    record_preview: bool,
) -> (BranchOutcome, Vec<String>) {
    let catalog = ctx.catalog;
    let config = ctx.config;
    let policy = ctx.policy;
    let mut events = Vec::new();
    let mut legal_buf = LegalActionBuffer::new();
    let mut potions_used = u32::from(matches!(first_action, Action::UsePotion { .. }));
    let start_lizard_tail_used = start_state.fanouts.lizard_tail_used();
    let start_fairies = fairy_count(start_state);
    let mut preview = Vec::new();

    let next_state =
        match engine::apply_action_into(start_state, catalog, &first_action, &mut events) {
            Ok(s) => s,
            Err(err) => {
                return (
                    BranchOutcome {
                        played: false,
                        refusal: Some(format!("first_action: {err:?}")),
                        won: false,
                        final_hp: 0,
                        turns: start_state.turn,
                        potions_used,
                        revives_used: 0,
                        decisions: 0,
                    },
                    preview,
                );
            }
        };
    let mut know =
        match hidden::observe_step(catalog, start_state, start_know, &next_state, &events) {
            Ok(k) => k,
            Err(err) => {
                return (
                    BranchOutcome {
                        played: false,
                        refusal: Some(format!("observe_first: {err:?}")),
                        won: false,
                        final_hp: 0,
                        turns: next_state.turn,
                        potions_used,
                        revives_used: 0,
                        decisions: 0,
                    },
                    preview,
                );
            }
        };
    let mut state = next_state;
    let mut decisions = 0u64;

    while !state.history.over
        && state.hp > 0
        && state.turn <= config.horizon
        && decisions < MAX_CONTINUATION_DECISIONS
    {
        let mut step_holdback = start_holdback;
        if let Some(max) = step_holdback.max_drinks {
            step_holdback.max_drinks = Some(max.saturating_sub(potions_used));
        }
        // Drop held slots that became empty (defensive; held slots are never drunk).
        let mut valid_slots = 0u64;
        for (slot_idx, potion) in state.fanouts.potion_slots().iter().enumerate() {
            if potion.is_some() && slot_idx < 64 {
                let bit = 1u64 << slot_idx;
                if step_holdback.held_slots & bit != 0 {
                    valid_slots |= bit;
                }
            }
        }
        step_holdback.held_slots = valid_slots;

        let allowed: Vec<Action> = engine::legal_actions_into(&state, catalog, &mut legal_buf)
            .iter()
            .copied()
            .filter(|a| step_holdback.allows(a, 0))
            .collect();
        if allowed.is_empty() {
            return (
                BranchOutcome {
                    played: false,
                    refusal: Some("no allowed legal actions".to_string()),
                    won: false,
                    final_hp: 0,
                    turns: state.turn,
                    potions_used,
                    revives_used: 0,
                    decisions,
                },
                preview,
            );
        }
        let action = if allowed.len() == 1 {
            allowed[0]
        } else {
            let mut params = IsmctsParams::new(
                Information::Hidden,
                config.phase2_iterations,
                seed_base ^ decisions.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            );
            params.horizon = config.horizon;
            params.holdback = step_holdback;
            if policy.uses_puct() && policy.leaf_value_weight() > 0.35 {
                params.root_mode = RootSearchMode::CompletedQ {
                    c_visit: 50.0,
                    c_scale: 0.25,
                    q_shrink: 8.0,
                };
                params.leaf_value_anneal = Some(LeafValueAnneal {
                    end_weight: 0.25,
                    start_iter: 500,
                    end_iter: 1200,
                });
            }
            match ismcts::search_with_policy_budget(
                &state,
                &know,
                catalog,
                &params,
                policy,
                adaptive_budget(config.phase2_min_iterations, config.phase2_max_millis, 180),
            ) {
                Ok(res) => match res.recommended {
                    Some(a) => a,
                    None => {
                        return (
                            BranchOutcome {
                                played: false,
                                refusal: Some("no recommended action".to_string()),
                                won: false,
                                final_hp: 0,
                                turns: state.turn,
                                potions_used,
                                revives_used: 0,
                                decisions,
                            },
                            preview,
                        );
                    }
                },
                Err(err) => {
                    return (
                        BranchOutcome {
                            played: false,
                            refusal: Some(format!("ismcts: {err:?}")),
                            won: false,
                            final_hp: 0,
                            turns: state.turn,
                            potions_used,
                            revives_used: 0,
                            decisions,
                        },
                        preview,
                    );
                }
            }
        };
        if record_preview && preview.len() < MAX_PREVIEW_ACTIONS {
            preview.push(describe_action(&state, catalog, action));
        }
        if matches!(action, Action::UsePotion { .. }) {
            potions_used = potions_used.saturating_add(1);
        }
        let next = match engine::apply_action_into(&state, catalog, &action, &mut events) {
            Ok(s) => s,
            Err(err) => {
                return (
                    BranchOutcome {
                        played: false,
                        refusal: Some(format!("apply: {err:?}")),
                        won: false,
                        final_hp: 0,
                        turns: state.turn,
                        potions_used,
                        revives_used: 0,
                        decisions,
                    },
                    preview,
                );
            }
        };
        know = match hidden::observe_step(catalog, &state, &know, &next, &events) {
            Ok(k) => k,
            Err(err) => {
                return (
                    BranchOutcome {
                        played: false,
                        refusal: Some(format!("observe: {err:?}")),
                        won: false,
                        final_hp: 0,
                        turns: next.turn,
                        potions_used,
                        revives_used: 0,
                        decisions,
                    },
                    preview,
                );
            }
        };
        state = next;
        decisions += 1;
    }

    let won = state.history.over && state.hp > 0 && state.monsters.iter().all(|m| m.hp <= 0);
    let final_hp = if won { state.hp } else { 0 };
    let revives_used = revives_consumed(&state, start_lizard_tail_used, start_fairies);
    (
        BranchOutcome {
            played: true,
            refusal: None,
            won,
            final_hp,
            turns: state.turn,
            potions_used,
            revives_used,
            decisions,
        },
        preview,
    )
}

fn median_i32(values: &[i32]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        f64::from(sorted[mid])
    } else {
        f64::from(sorted[mid - 1] + sorted[mid]) / 2.0
    }
}

fn mean_and_se(values: &[f64]) -> (f64, f64) {
    let n = values.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    let mean = values.iter().sum::<f64>() / n as f64;
    if n <= 1 {
        return (mean, 0.0);
    }
    let var = values
        .iter()
        .map(|v| {
            let d = v - mean;
            d * d
        })
        .sum::<f64>()
        / (n - 1) as f64;
    (mean, (var / n as f64).sqrt())
}

/// Paired Phase-2 statistics passed to [`classify_turning_point`].
#[derive(Clone, Copy, Debug)]
pub struct PairedStats {
    pub delta_win: f64,
    pub delta_win_se: f64,
    pub delta_hp: f64,
    pub delta_hp_se: f64,
    /// Mean `bot.revives_used - human.revives_used` across paired worlds (#4411).
    pub delta_revives: f64,
    pub bot_better_worlds: u32,
    pub human_better_worlds: u32,
}

/// Evaluate the World-0 weak-policy self-check and assign an honest verdict.
#[must_use]
pub fn classify_turning_point(
    human_actual_won: bool,
    human_actual_hp: i32,
    human_actual_revives: u32,
    w0_human: Option<&BranchOutcome>,
    w0_bot: Option<&BranchOutcome>,
    stats: &PairedStats,
) -> (bool, TurningPointVerdict, String) {
    let paired_delta_win = stats.delta_win;
    let paired_delta_win_se = stats.delta_win_se;
    let paired_delta_hp = stats.delta_hp;
    let paired_delta_hp_se = stats.delta_hp_se;
    let paired_delta_revives = stats.delta_revives;
    let bot_better_worlds = stats.bot_better_worlds;
    let human_better_worlds = stats.human_better_worlds;
    let weak_policy_warning = match (w0_human, w0_bot) {
        (Some(h0), Some(b0)) if h0.played && b0.played && human_actual_won => {
            (!h0.won && !b0.won)
                || (h0.won
                    && b0.won
                    && human_actual_revives == 0
                    && h0.revives_used > 0
                    && b0.revives_used > 0
                    && paired_delta_win <= 0.0)
                || (h0.won
                    && b0.won
                    && (human_actual_hp - h0.final_hp) >= 15
                    && (human_actual_hp - b0.final_hp) >= 15
                    && paired_delta_win <= 0.0
                    && paired_delta_revives >= 0.0
                    && paired_delta_hp < 5.0)
        }
        _ => false,
    };

    if weak_policy_warning {
        if paired_delta_win >= 0.25 && bot_better_worlds > human_better_worlds {
            return (
                true,
                TurningPointVerdict::Suggestive,
                format!(
                    "Strong multi-world win-rate edge (+{:.0}%), but continuation bot underperformed your actual World-0 outcome",
                    paired_delta_win * 100.0
                ),
            );
        }
        return (
            true,
            TurningPointVerdict::WeakPolicy,
            "Continuation bot could not match your actual World-0 win/HP here; suppressed"
                .to_string(),
        );
    }

    // Burning a one-time revive resource (Lizard Tail / Fairy in a Bottle) is
    // strictly worse than winning without spending it (#4411).
    if paired_delta_win <= 0.0 && paired_delta_revives > 0.0 {
        return (
            false,
            TurningPointVerdict::Reversed,
            format!(
                "Closed-loop rollouts burned a revive resource (alt {:+.2} revives); favored your move",
                paired_delta_revives
            ),
        );
    }

    if paired_delta_win < 0.0
        || (paired_delta_win == 0.0 && paired_delta_revives == 0.0 && paired_delta_hp < -1.0)
    {
        return (
            false,
            TurningPointVerdict::Reversed,
            format!(
                "Closed-loop rollouts favored your move (alt {:+.0}% win, {:+.1} HP)",
                paired_delta_win * 100.0,
                paired_delta_hp
            ),
        );
    }

    if paired_delta_win == 0.0 && paired_delta_revives == 0.0 && paired_delta_hp.abs() < 2.0 {
        return (
            false,
            TurningPointVerdict::Tied,
            format!(
                "Negligible/commutative difference ({:+.1} HP across paired shuffles)",
                paired_delta_hp
            ),
        );
    }

    let significant_win = paired_delta_win >= 0.125 && paired_delta_win >= paired_delta_win_se;
    let significant_revive = paired_delta_win >= 0.0 && paired_delta_revives < 0.0;
    let significant_hp =
        paired_delta_win >= 0.0 && paired_delta_hp >= 4.0 && paired_delta_hp >= paired_delta_hp_se;
    if (significant_win || significant_revive || significant_hp)
        && bot_better_worlds > human_better_worlds
    {
        return (
            false,
            TurningPointVerdict::Confirmed,
            format!(
                "Paired counterfactual gain: {:+.0}% win, {:+.1} HP ({bot_better_worlds} better vs {human_better_worlds} worse)",
                paired_delta_win * 100.0,
                paired_delta_hp
            ),
        );
    }

    (
        false,
        TurningPointVerdict::Suggestive,
        format!(
            "Modest/noisy paired edge: {:+.0}% win, {:+.1} HP ({bot_better_worlds} better vs {human_better_worlds} worse)",
            paired_delta_win * 100.0,
            paired_delta_hp
        ),
    )
}

/// Run the two-phase hidden-information turning-point review on one fight.
///
/// # Errors
///
/// Returns [`ReviewRefusal`] if `config` is invalid, `human_actions` is empty
/// or contains an illegal move, or observation tracking / ISMCTS refuses.
pub fn review_hidden(
    root: &HotState,
    catalog: &Catalog,
    human_actions: &[Action],
    config: &ReviewConfig,
    policy: &dyn IsmctsPolicy,
    policy_name: &str,
) -> Result<ReviewReport, ReviewRefusal> {
    if human_actions.is_empty() {
        return Err(ReviewRefusal::EmptyReplay);
    }
    if config.phase1_iterations == 0 || config.phase2_iterations == 0 {
        return Err(ReviewRefusal::InvalidConfig(
            "phase1_iterations and phase2_iterations must be >= 1".to_string(),
        ));
    }
    if !(1..=MAX_REVIEW_CANDIDATES).contains(&config.max_candidates) {
        return Err(ReviewRefusal::InvalidConfig(format!(
            "max_candidates must be 1..={MAX_REVIEW_CANDIDATES}"
        )));
    }
    if !(1..=MAX_REVIEW_WORLDS).contains(&config.phase2_worlds) {
        return Err(ReviewRefusal::InvalidConfig(format!(
            "phase2_worlds must be 1..={MAX_REVIEW_WORLDS}"
        )));
    }

    let total_started = Instant::now();
    let start_hp = root.hp;

    // Step 0: Replay the player's exact recorded line and snapshot states + DrawKnowledge.
    let mut state = root.clone();
    let mut know = DrawKnowledge::none();
    let mut events = Vec::new();
    let mut legal_buf = LegalActionBuffer::new();
    let mut replayed = Vec::with_capacity(human_actions.len());
    let mut potions_drunk_so_far = 0u32;
    let mut last_turn = state.turn;
    let mut turn_action_index = 0usize;

    for (step, &action) in human_actions.iter().enumerate() {
        if state.turn != last_turn {
            last_turn = state.turn;
            turn_action_index = 0;
        }
        let holdback = holdback_for_step(
            config.holdback,
            &state,
            human_actions,
            step,
            potions_drunk_so_far,
        );
        // Note: `legal_actions_into` canonicalizes identical copies in hand to
        // one representative uid, whereas a recorded human replay may click
        // another identical copy (`nonrepresentative_uids`). Always let
        // `apply_action_into` be the legality authority instead of requiring
        // `legal.contains(&action)`.
        let allowed_count = engine::legal_actions_into(&state, catalog, &mut legal_buf)
            .iter()
            .filter(|a| holdback.allows(a, 0))
            .count();
        let next =
            engine::apply_action_into(&state, catalog, &action, &mut events).map_err(|err| {
                ReviewRefusal::IllegalHumanAction {
                    step,
                    detail: format!("{err:?}"),
                }
            })?;
        let next_know =
            hidden::observe_step(catalog, &state, &know, &next, &events).map_err(|err| {
                ReviewRefusal::HiddenStep {
                    step,
                    detail: format!("{err:?}"),
                }
            })?;

        replayed.push(ReplayedStep {
            step,
            turn: state.turn,
            turn_action_index,
            state_before: state,
            know_before: know,
            human_action: action,
            holdback,
            forced: allowed_count <= 1,
        });

        if matches!(action, Action::UsePotion { .. }) {
            potions_drunk_so_far = potions_drunk_so_far.saturating_add(1);
        }
        turn_action_index += 1;
        state = next;
        know = next_know;
    }

    let human_won = state.history.over && state.hp > 0 && state.monsters.iter().all(|m| m.hp <= 0);
    let human_final_hp = if human_won { state.hp } else { 0 };
    let human_turns = state.turn;
    let human_potions_used = potions_drunk_so_far;
    let human_revives_used =
        revives_consumed(&state, root.fanouts.lizard_tail_used(), fairy_count(root));

    // Phase 1: Scan every non-forced human decision point with observation-only ISMCTS.
    let phase1_started = Instant::now();
    let mut scanned_decisions = 0usize;
    let mut candidates: Vec<Phase1Candidate> = Vec::new();

    for (idx, rec) in replayed.iter().enumerate() {
        if rec.forced {
            continue;
        }
        scanned_decisions += 1;
        let mut params = IsmctsParams::new(
            Information::Hidden,
            config.phase1_iterations,
            config.seed ^ ((rec.step as u64).wrapping_mul(0x517c_c1b7_2722_0a95)),
        );
        params.horizon = config.horizon;
        params.holdback = rec.holdback;
        if policy.leaf_value_weight() > 0.35 {
            params.leaf_value_anneal = Some(LeafValueAnneal {
                end_weight: 0.25,
                start_iter: 500,
                end_iter: 1200,
            });
        }
        let res = ismcts::search_with_policy_budget(
            &rec.state_before,
            &rec.know_before,
            catalog,
            &params,
            policy,
            adaptive_budget(config.phase1_min_iterations, config.phase1_max_millis, 150),
        )
        .map_err(|err| ReviewRefusal::Ismcts {
            step: rec.step,
            detail: format!("{err:?}"),
        })?;
        let Some(bot_action) = res.recommended else {
            continue;
        };
        if actions_observationally_identical(&rec.state_before, bot_action, rec.human_action) {
            continue;
        }
        if is_commutative_same_turn_reorder(&replayed, idx, bot_action, &state, catalog) {
            continue;
        }
        let total_visits: u64 = res.root.iter().map(|s| s.visits).sum();
        if total_visits == 0 {
            continue;
        }
        let Some(bot_stat) = res.root.iter().find(|s| s.action == bot_action) else {
            continue;
        };
        // Aggregate visits across identical-card copies of `human_action` so
        // splitting visits across two identical Strikes doesn't artificially
        // depress `human_visits`.
        let mut human_visits = 0u64;
        let mut human_win_sum = 0.0;
        let mut human_hp_sum = 0.0;
        let mut human_mean_sum = 0.0;
        for s in &res.root {
            if actions_observationally_identical(&rec.state_before, s.action, rec.human_action) {
                human_visits += s.visits;
                human_win_sum += s.win_rate * s.visits as f64;
                human_hp_sum += s.mean_final_hp * s.visits as f64;
                human_mean_sum += s.mean * s.visits as f64;
            }
        }
        if bot_stat.visits <= human_visits {
            continue;
        }
        let bot_share = bot_stat.visits as f64 / total_visits as f64;
        let human_share = human_visits as f64 / total_visits as f64;
        if (bot_share - human_share) < config.min_phase1_visit_gap {
            continue;
        }
        // When PUCT concentrates Phase-1 visits on `bot_action`, the player's
        // move may get 0–3 visits even when it is completely sound. Never score
        // an unvisited move as `(0% win, 0 HP, -1.0)` — probe the post-human
        // state directly with a short observation-only ISMCTS check so real
        // mistakes always outrank unvisited moves in Phase-1 priority.
        let (human_win, human_hp, human_mean) = if human_visits >= 4 {
            (
                human_win_sum / human_visits as f64,
                human_hp_sum / human_visits as f64,
                human_mean_sum / human_visits as f64,
            )
        } else {
            let (after_human, know_after_human, holdback_after) = if idx + 1 < replayed.len() {
                (
                    &replayed[idx + 1].state_before,
                    &replayed[idx + 1].know_before,
                    replayed[idx + 1].holdback,
                )
            } else {
                (&state, &know, PotionHoldback::default())
            };
            let probed = if after_human.history.over {
                let won = after_human.hp > 0 && after_human.monsters.iter().all(|m| m.hp <= 0);
                if won {
                    let hp = f64::from(after_human.hp);
                    let revives = revives_consumed(
                        after_human,
                        rec.state_before.fanouts.lizard_tail_used(),
                        fairy_count(&rec.state_before),
                    );
                    let r = win_reward_from_hp(hp, after_human.max_hp, revives);
                    Some((1.0, hp, r, 4u64))
                } else {
                    Some((0.0, 0.0, -1.0, 4u64))
                }
            } else {
                let probe_iters = (config.phase1_iterations / 3).clamp(16, 80);
                let probe_millis = config.phase1_max_millis.map(|ms| (ms / 3).clamp(8, 20));
                let mut probe_params = IsmctsParams::new(
                    Information::Hidden,
                    probe_iters,
                    config.seed
                        ^ ((rec.step as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
                        ^ 0x1111_2222_3333_4444,
                );
                probe_params.horizon = config.horizon;
                probe_params.holdback = holdback_after;
                ismcts::search_with_policy(
                    after_human,
                    know_after_human,
                    catalog,
                    &probe_params,
                    policy,
                    probe_millis,
                )
                .ok()
                .and_then(|probe_res| {
                    probe_res
                        .root
                        .first()
                        .map(|top| (top.win_rate, top.mean_final_hp, top.mean, top.visits.max(1)))
                })
            };
            match probed {
                Some((pw, php, pm, pv)) => {
                    let total_v = (human_visits + pv) as f64;
                    (
                        (human_win_sum + pw * pv as f64) / total_v,
                        (human_hp_sum + php * pv as f64) / total_v,
                        (human_mean_sum + pm * pv as f64) / total_v,
                    )
                }
                None if human_visits > 0 => (
                    human_win_sum / human_visits as f64,
                    human_hp_sum / human_visits as f64,
                    human_mean_sum / human_visits as f64,
                ),
                None => (bot_stat.win_rate, bot_stat.mean_final_hp, bot_stat.mean),
            }
        };
        let win_delta = (bot_stat.win_rate - human_win).max(0.0);
        let hp_delta = (bot_stat.mean_final_hp - human_hp).max(0.0);
        let reward_delta = (bot_stat.mean - human_mean).max(0.0);
        let visit_gap = (bot_share - human_share).max(0.0);
        let priority = win_delta * 100.0 + hp_delta + reward_delta * 40.0 + visit_gap * 10.0;

        let mut sorted_root = res.root.clone();
        sorted_root.sort_by_key(|b| std::cmp::Reverse(b.visits));
        let top_actions = sorted_root
            .into_iter()
            .take(4)
            .map(|s| Phase1RootEntry {
                action: ExactSolveActionV1::from(s.action),
                label: describe_action(&rec.state_before, catalog, s.action),
                visits: s.visits,
                visit_share: s.visits as f64 / total_visits as f64,
                win_rate: s.win_rate,
                mean_final_hp: s.mean_final_hp,
                rollout_mean: s.mean,
            })
            .collect();

        candidates.push(Phase1Candidate {
            step_idx: idx,
            bot_action,
            priority,
            human_visits,
            bot_visits: bot_stat.visits,
            total_visits,
            top_actions,
        });
    }
    let phase1_elapsed_ms = phase1_started.elapsed().as_millis() as u64;
    let divergent_decisions = candidates.len();

    // Rank candidates by priority, preferring at most 2 candidates per turn
    // on the first pass so one turn doesn't crowd out the rest of the fight.
    candidates.sort_by(|a, b| {
        b.priority
            .total_cmp(&a.priority)
            .then_with(|| replayed[a.step_idx].step.cmp(&replayed[b.step_idx].step))
    });
    let mut selected = Vec::with_capacity(config.max_candidates.min(candidates.len()));
    let mut per_turn_counts = std::collections::HashMap::<i16, usize>::new();
    let mut overflow = Vec::new();
    for cand in candidates {
        if selected.len() >= config.max_candidates {
            break;
        }
        let turn = replayed[cand.step_idx].turn;
        let count = per_turn_counts.entry(turn).or_insert(0);
        if *count < 2 {
            *count += 1;
            selected.push(cand);
        } else {
            overflow.push(cand);
        }
    }
    for cand in overflow {
        if selected.len() >= config.max_candidates {
            break;
        }
        selected.push(cand);
    }

    // Phase 2: Paired Common-Random-Numbers closed-loop counterfactuals.
    let phase2_started = Instant::now();
    let cont_ctx = ContinuationCtx {
        catalog,
        config,
        policy,
    };
    let mut turning_points = Vec::with_capacity(selected.len());

    for cand in selected {
        let rec = &replayed[cand.step_idx];
        let mut worlds_out = Vec::with_capacity(config.phase2_worlds as usize);
        let mut w0_human_cont = Vec::new();
        let mut w0_bot_cont = Vec::new();
        let mut human_hps = Vec::new();
        let mut bot_hps = Vec::new();
        let mut human_wins = 0u32;
        let mut bot_wins = 0u32;
        let mut d_wins = Vec::new();
        let mut d_hps = Vec::new();
        let mut d_revives = Vec::new();
        let mut bot_better = 0u32;
        let mut tied = 0u32;
        let mut human_better = 0u32;

        for w in 0..config.phase2_worlds {
            let world_state = if w == 0 {
                rec.state_before.clone()
            } else {
                let mut rng = PolicyRng(
                    0x5245_5657_0000_0000 ^ config.seed ^ ((rec.step as u64) << 16) ^ u64::from(w),
                );
                hidden::sample_world(&rec.state_before, &rec.know_before, &mut rng)
            };
            let cont_seed = config.seed ^ ((rec.step as u64) << 24) ^ (u64::from(w) << 8);
            let (h_out, h_prev) = play_continuation(
                &cont_ctx,
                &world_state,
                &rec.know_before,
                rec.human_action,
                rec.holdback,
                cont_seed,
                w == 0,
            );
            let (b_out, b_prev) = play_continuation(
                &cont_ctx,
                &world_state,
                &rec.know_before,
                cand.bot_action,
                rec.holdback,
                cont_seed,
                w == 0,
            );
            if w == 0 {
                w0_human_cont = h_prev;
                w0_bot_cont = b_prev;
            }
            let delta_win = i8::from(b_out.won) - i8::from(h_out.won);
            let delta_hp = b_out.final_hp - h_out.final_hp;
            let delta_revives = b_out.revives_used as i32 - h_out.revives_used as i32;
            if h_out.played && b_out.played {
                if h_out.won {
                    human_wins += 1;
                }
                if b_out.won {
                    bot_wins += 1;
                }
                human_hps.push(h_out.final_hp);
                bot_hps.push(b_out.final_hp);
                d_wins.push(f64::from(delta_win));
                d_hps.push(f64::from(delta_hp));
                d_revives.push(f64::from(delta_revives));
                if delta_win > 0
                    || (delta_win == 0
                        && (delta_revives < 0 || (delta_revives == 0 && delta_hp > 0)))
                {
                    bot_better += 1;
                } else if delta_win < 0
                    || (delta_win == 0
                        && (delta_revives > 0 || (delta_revives == 0 && delta_hp < 0)))
                {
                    human_better += 1;
                } else {
                    tied += 1;
                }
            }
            worlds_out.push(PairedWorldOutcome {
                world: w,
                human_branch: h_out,
                bot_branch: b_out,
                delta_win,
                delta_hp,
                delta_revives,
            });
        }

        let paired_worlds = d_hps.len() as u32;
        let human_win_rate = if paired_worlds == 0 {
            0.0
        } else {
            f64::from(human_wins) / f64::from(paired_worlds)
        };
        let bot_win_rate = if paired_worlds == 0 {
            0.0
        } else {
            f64::from(bot_wins) / f64::from(paired_worlds)
        };
        let (paired_delta_win, paired_delta_win_se) = mean_and_se(&d_wins);
        let (paired_delta_hp, paired_delta_hp_se) = mean_and_se(&d_hps);
        let (paired_delta_revives, _) = mean_and_se(&d_revives);
        let human_mean_hp = if paired_worlds == 0 {
            0.0
        } else {
            human_hps.iter().map(|&v| f64::from(v)).sum::<f64>() / f64::from(paired_worlds)
        };
        let bot_mean_hp = if paired_worlds == 0 {
            0.0
        } else {
            bot_hps.iter().map(|&v| f64::from(v)).sum::<f64>() / f64::from(paired_worlds)
        };
        let human_median_hp = median_i32(&human_hps);
        let bot_median_hp = median_i32(&bot_hps);

        let w0_h = worlds_out.first().map(|w| &w.human_branch);
        let w0_b = worlds_out.first().map(|w| &w.bot_branch);
        let (weak_policy_warning, verdict, verdict_reason) = classify_turning_point(
            human_won,
            human_final_hp,
            human_revives_used,
            w0_h,
            w0_b,
            &PairedStats {
                delta_win: paired_delta_win,
                delta_win_se: paired_delta_win_se,
                delta_hp: paired_delta_hp,
                delta_hp_se: paired_delta_hp_se,
                delta_revives: paired_delta_revives,
                bot_better_worlds: bot_better,
                human_better_worlds: human_better,
            },
        );

        turning_points.push(TurningPoint {
            step: rec.step,
            turn: rec.turn,
            turn_action_index: rec.turn_action_index,
            state: snapshot_state(&rec.state_before, catalog, rec.step, rec.holdback),
            human_action: ExactSolveActionV1::from(rec.human_action),
            human_label: describe_action(&rec.state_before, catalog, rec.human_action),
            bot_action: ExactSolveActionV1::from(cand.bot_action),
            bot_label: describe_action(&rec.state_before, catalog, cand.bot_action),
            phase1_priority: cand.priority,
            phase1_human_visits: cand.human_visits,
            phase1_bot_visits: cand.bot_visits,
            phase1_total_visits: cand.total_visits,
            phase1_top_actions: cand.top_actions,
            paired_worlds,
            human_win_rate,
            bot_win_rate,
            paired_delta_win,
            paired_delta_win_se,
            human_mean_hp,
            bot_mean_hp,
            human_median_hp,
            bot_median_hp,
            paired_delta_hp,
            paired_delta_hp_se,
            paired_delta_revives,
            bot_better_worlds: bot_better,
            tied_worlds: tied,
            human_better_worlds: human_better,
            weak_policy_warning,
            verdict,
            verdict_reason,
            world0_human_continuation: w0_human_cont,
            world0_bot_continuation: w0_bot_cont,
            worlds: worlds_out,
        });
    }
    let phase2_elapsed_ms = phase2_started.elapsed().as_millis() as u64;

    // Sort turning points so Confirmed come first, then Suggestive, then others,
    // ordered by paired win/revive/HP impact within each tier.
    let verdict_rank = |v: TurningPointVerdict| -> u8 {
        match v {
            TurningPointVerdict::Confirmed => 0,
            TurningPointVerdict::Suggestive => 1,
            TurningPointVerdict::Tied => 2,
            TurningPointVerdict::Reversed => 3,
            TurningPointVerdict::WeakPolicy => 4,
        }
    };
    turning_points.sort_by(|a, b| {
        verdict_rank(a.verdict)
            .cmp(&verdict_rank(b.verdict))
            .then_with(|| b.paired_delta_win.total_cmp(&a.paired_delta_win))
            .then_with(|| a.paired_delta_revives.total_cmp(&b.paired_delta_revives))
            .then_with(|| b.paired_delta_hp.total_cmp(&a.paired_delta_hp))
            .then_with(|| a.step.cmp(&b.step))
    });

    Ok(ReviewReport {
        policy: policy_name.to_string(),
        start_hp,
        human_won,
        human_final_hp,
        human_turns,
        human_potions_used,
        human_revives_used,
        total_steps: human_actions.len(),
        scanned_decisions,
        divergent_decisions,
        turning_points,
        phase1_elapsed_ms,
        phase2_elapsed_ms,
        total_elapsed_ms: total_started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boundary::HotBoundary;
    use crate::canonical::CanonicalStateV2;
    use crate::engine::SelectionRef;
    use crate::ids::CardId;
    use crate::ismcts_policy::HeuristicPolicy;

    fn load_toadpoles_root() -> (HotState, Catalog) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures/canonical_state_v2_ironclad_toadpoles.json");
        let doc: CanonicalStateV2 =
            serde_json::from_slice(&std::fs::read(path).expect("toadpoles fixture"))
                .expect("valid canonical v2");
        let catalog = HotBoundary::catalog_from_canonical(&doc).expect("catalog");
        let root = HotBoundary::from_canonical(&doc, &catalog).expect("hot root");
        engine::admit(&doc, &root, &catalog).expect("admitted");
        (root, catalog)
    }

    #[test]
    fn actions_observationally_identical_merges_only_identical_copies() {
        let (root, catalog) = load_toadpoles_root();
        let hand = root.piles.get(PileId::Hand).as_slice();
        let strikes: Vec<_> = hand
            .iter()
            .filter(|c| {
                catalog
                    .spec(c.atom)
                    .is_some_and(|s| s.identity.id == CardId::StrikeIronclad)
            })
            .collect();
        let defends: Vec<_> = hand
            .iter()
            .filter(|c| {
                catalog
                    .spec(c.atom)
                    .is_some_and(|s| s.identity.id == CardId::DefendIronclad)
            })
            .collect();
        if strikes.len() >= 2 {
            let a = Action::Play {
                uid: strikes[0].uid,
                target: Some(0),
                selection: SelectionRef::NONE,
            };
            let b = Action::Play {
                uid: strikes[1].uid,
                target: Some(0),
                selection: SelectionRef::NONE,
            };
            let diff_target = Action::Play {
                uid: strikes[1].uid,
                target: Some(1),
                selection: SelectionRef::NONE,
            };
            assert!(actions_observationally_identical(&root, a, b));
            assert!(!actions_observationally_identical(&root, a, diff_target));
        }
        if let (Some(s), Some(d)) = (strikes.first(), defends.first()) {
            let a = Action::Play {
                uid: s.uid,
                target: Some(0),
                selection: SelectionRef::NONE,
            };
            let b = Action::Play {
                uid: d.uid,
                target: None,
                selection: SelectionRef::NONE,
            };
            assert!(!actions_observationally_identical(&root, a, b));
        }
    }

    #[test]
    fn weak_policy_check_suppresses_when_human_won_but_bot_lost_both_w0_branches() {
        let lost = BranchOutcome {
            played: true,
            refusal: None,
            won: false,
            final_hp: 0,
            turns: 8,
            potions_used: 0,
            revives_used: 0,
            decisions: 30,
        };
        let (warn, verdict, _) = classify_turning_point(
            true,
            35,
            0,
            Some(&lost),
            Some(&lost),
            &PairedStats {
                delta_win: 0.0,
                delta_win_se: 0.1,
                delta_hp: 2.0,
                delta_hp_se: 1.5,
                delta_revives: 0.0,
                bot_better_worlds: 3,
                human_better_worlds: 2,
            },
        );
        assert!(warn);
        assert_eq!(verdict, TurningPointVerdict::WeakPolicy);

        // A genuinely positive paired gain without weak-policy failure is Confirmed.
        let won_h = BranchOutcome {
            played: true,
            refusal: None,
            won: true,
            final_hp: 40,
            turns: 5,
            potions_used: 0,
            revives_used: 0,
            decisions: 15,
        };
        let won_b = BranchOutcome {
            played: true,
            refusal: None,
            won: true,
            final_hp: 52,
            turns: 4,
            potions_used: 0,
            revives_used: 0,
            decisions: 14,
        };
        let (warn2, verdict2, _) = classify_turning_point(
            true,
            40,
            0,
            Some(&won_h),
            Some(&won_b),
            &PairedStats {
                delta_win: 0.0,
                delta_win_se: 0.0,
                delta_hp: 10.5,
                delta_hp_se: 2.1,
                delta_revives: 0.0,
                bot_better_worlds: 5,
                human_better_worlds: 1,
            },
        );
        assert!(!warn2);
        assert_eq!(verdict2, TurningPointVerdict::Confirmed);

        // #4411: a bot branch that dies into Lizard Tail and ends at higher HP
        // than the human's clean win is Reversed, never Confirmed.
        let revived_b = BranchOutcome {
            played: true,
            refusal: None,
            won: true,
            final_hp: 39,
            turns: 5,
            potions_used: 0,
            revives_used: 1,
            decisions: 15,
        };
        let clean_h = BranchOutcome {
            played: true,
            refusal: None,
            won: true,
            final_hp: 20,
            turns: 5,
            potions_used: 0,
            revives_used: 0,
            decisions: 15,
        };
        let (warn3, verdict3, _) = classify_turning_point(
            true,
            20,
            0,
            Some(&clean_h),
            Some(&revived_b),
            &PairedStats {
                delta_win: 0.0,
                delta_win_se: 0.0,
                delta_hp: 19.0,
                delta_hp_se: 0.0,
                delta_revives: 1.0,
                bot_better_worlds: 0,
                human_better_worlds: 6,
            },
        );
        assert!(!warn3);
        assert_eq!(verdict3, TurningPointVerdict::Reversed);
    }

    #[test]
    fn review_hidden_detects_obvious_end_turn_blunder_on_toadpoles() {
        let (root, catalog) = load_toadpoles_root();
        // Construct a human line that skips Turn 1 completely (immediate EndTurn),
        // then plays normally via heuristic ISMCTS — Turn 1 EndTurn is a clear HP blunder.
        let mut state = root.clone();
        let mut know = DrawKnowledge::none();
        let mut events = Vec::new();
        let mut legal_buf = LegalActionBuffer::new();
        let policy = HeuristicPolicy::puct();
        let mut human_actions = vec![Action::EndTurn];
        let next = engine::apply_action_into(&state, &catalog, &Action::EndTurn, &mut events)
            .expect("end turn legal");
        know = hidden::observe_step(&catalog, &state, &know, &next, &events).expect("observe");
        state = next;
        let mut step_idx = 1u64;
        while !state.history.over && state.hp > 0 && state.turn <= 12 && step_idx < 100 {
            let legal = engine::legal_actions_into(&state, &catalog, &mut legal_buf);
            let act = if legal.len() == 1 {
                legal[0]
            } else {
                let mut params = IsmctsParams::new(Information::Hidden, 150, 99 ^ step_idx);
                params.horizon = 12;
                ismcts::search_with_policy(&state, &know, &catalog, &params, &policy, None)
                    .expect("ismcts")
                    .recommended
                    .expect("rec")
            };
            human_actions.push(act);
            let nxt = engine::apply_action_into(&state, &catalog, &act, &mut events).expect("step");
            know = hidden::observe_step(&catalog, &state, &know, &nxt, &events).expect("obs");
            state = nxt;
            step_idx += 1;
        }

        let cfg = ReviewConfig {
            phase1_iterations: 200,
            phase1_min_iterations: 0,
            phase1_max_millis: None,
            max_candidates: 3,
            phase2_worlds: 4,
            phase2_iterations: 150,
            phase2_min_iterations: 0,
            phase2_max_millis: None,
            horizon: 12,
            seed: 7,
            holdback: HoldbackMode::MatchPlayerRemaining,
            min_phase1_visit_gap: 0.05,
        };
        let report =
            review_hidden(&root, &catalog, &human_actions, &cfg, &policy, "heuristic").expect("ok");
        assert_eq!(report.total_steps, human_actions.len());
        assert!(report.scanned_decisions >= 1);
        let step0 = report
            .turning_points
            .iter()
            .find(|tp| tp.step == 0)
            .expect("step 0 EndTurn blunder must be selected as a candidate");
        assert_eq!(step0.human_label, "End Turn");
        assert_ne!(step0.bot_label, "End Turn");
        assert!(
            step0.paired_delta_hp > 0.0 || step0.paired_delta_win > 0.0,
            "skipping Turn 1 must lose value vs playing cards: {step0:?}"
        );
        assert!(
            matches!(
                step0.verdict,
                TurningPointVerdict::Confirmed | TurningPointVerdict::Suggestive
            ),
            "expected Confirmed or Suggestive, got {:?}",
            step0.verdict
        );
    }

    #[test]
    fn review_hidden_refuses_empty_and_illegal_replays() {
        let (root, catalog) = load_toadpoles_root();
        let cfg = ReviewConfig::default();
        let policy = HeuristicPolicy::puct();
        assert_eq!(
            review_hidden(&root, &catalog, &[], &cfg, &policy, "heuristic").unwrap_err(),
            ReviewRefusal::EmptyReplay
        );
        let bogus = Action::Play {
            uid: 999_999,
            target: None,
            selection: SelectionRef::NONE,
        };
        assert!(matches!(
            review_hidden(&root, &catalog, &[bogus], &cfg, &policy, "heuristic").unwrap_err(),
            ReviewRefusal::IllegalHumanAction { step: 0, .. }
        ));
    }

    #[test]
    fn review_hidden_accepts_nonrepresentative_identical_card_uids() {
        let (root, catalog) = load_toadpoles_root();
        let hand = root.piles.get(PileId::Hand).as_slice();
        let strikes: Vec<_> = hand
            .iter()
            .filter(|c| {
                catalog
                    .spec(c.atom)
                    .is_some_and(|s| s.identity.id == CardId::StrikeIronclad)
            })
            .collect();
        assert!(
            strikes.len() >= 2,
            "toadpoles opening hand has >= 2 Strikes"
        );
        // Play the last Strike uid (non-representative in legal_actions_into), then EndTurn.
        let nonrep = Action::Play {
            uid: strikes.last().unwrap().uid,
            target: Some(0),
            selection: SelectionRef::NONE,
        };
        let cfg = ReviewConfig {
            phase1_iterations: 60,
            phase1_min_iterations: 0,
            phase1_max_millis: None,
            max_candidates: 2,
            phase2_worlds: 2,
            phase2_iterations: 60,
            phase2_min_iterations: 0,
            phase2_max_millis: None,
            horizon: 12,
            seed: 3,
            holdback: HoldbackMode::MatchPlayerRemaining,
            min_phase1_visit_gap: 0.05,
        };
        let policy = HeuristicPolicy::puct();
        let rep = review_hidden(
            &root,
            &catalog,
            &[nonrep, Action::EndTurn],
            &cfg,
            &policy,
            "heuristic",
        )
        .expect("non-representative identical card uid must be accepted");
        assert_eq!(rep.total_steps, 2);
    }

    #[test]
    fn commutative_same_turn_reorder_skips_strike_defend_but_keeps_strike_bash() {
        let (mut root, catalog) = load_toadpoles_root();
        // Ensure Bash is in the opening hand so we can test both commutative
        // (Strike + Defend) and non-commutative (Strike + Bash) same-turn swaps.
        if !root.piles.get(PileId::Hand).as_slice().iter().any(|c| {
            catalog
                .spec(c.atom)
                .is_some_and(|s| s.identity.id == CardId::Bash)
        }) {
            let draw = root.piles.get_mut(PileId::Draw).make_mut();
            let pos = draw
                .iter()
                .position(|c| {
                    catalog
                        .spec(c.atom)
                        .is_some_and(|s| s.identity.id == CardId::Bash)
                })
                .expect("Bash in draw pile");
            let bash_card = draw.remove(pos);
            root.piles.get_mut(PileId::Hand).make_mut().push(bash_card);
        }
        let hand = root.piles.get(PileId::Hand).as_slice();
        let strike_uid = hand
            .iter()
            .find(|c| {
                catalog
                    .spec(c.atom)
                    .is_some_and(|s| s.identity.id == CardId::StrikeIronclad)
            })
            .expect("Strike in opening hand")
            .uid;
        let defend_uid = hand
            .iter()
            .find(|c| {
                catalog
                    .spec(c.atom)
                    .is_some_and(|s| s.identity.id == CardId::DefendIronclad)
            })
            .expect("Defend in opening hand")
            .uid;
        let bash_uid = hand
            .iter()
            .find(|c| {
                catalog
                    .spec(c.atom)
                    .is_some_and(|s| s.identity.id == CardId::Bash)
            })
            .expect("Bash in opening hand")
            .uid;

        let build_replayed = |actions: &[Action]| -> (Vec<ReplayedStep>, HotState) {
            let mut st = root.clone();
            let mut know = DrawKnowledge::none();
            let mut events = Vec::new();
            let mut steps = Vec::new();
            for (step, &action) in actions.iter().enumerate() {
                let next = engine::apply_action_into(&st, &catalog, &action, &mut events)
                    .expect("legal step");
                let next_know =
                    hidden::observe_step(&catalog, &st, &know, &next, &events).expect("observe");
                steps.push(ReplayedStep {
                    step,
                    turn: st.turn,
                    turn_action_index: step,
                    state_before: st,
                    know_before: know,
                    human_action: action,
                    holdback: PotionHoldback::default(),
                    forced: false,
                });
                st = next;
                know = next_know;
            }
            (steps, st)
        };

        let strike = Action::Play {
            uid: strike_uid,
            target: Some(0),
            selection: SelectionRef::NONE,
        };
        let defend = Action::Play {
            uid: defend_uid,
            target: None,
            selection: SelectionRef::NONE,
        };
        let bash = Action::Play {
            uid: bash_uid,
            target: Some(0),
            selection: SelectionRef::NONE,
        };

        let (sd_steps, sd_final) = build_replayed(&[strike, defend, Action::EndTurn]);
        assert!(
            is_commutative_same_turn_reorder(&sd_steps, 0, defend, &sd_final, &catalog),
            "Strike then Defend commutes on Turn 1 and must be skipped in Phase 1"
        );

        let (sb_steps, sb_final) = build_replayed(&[strike, bash, Action::EndTurn]);
        assert!(
            !is_commutative_same_turn_reorder(&sb_steps, 0, bash, &sb_final, &catalog),
            "Strike then Bash does NOT commute (Vulnerable boosts Strike) and must NEVER be skipped"
        );
    }
}

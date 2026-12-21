//! Information-set Monte Carlo tree search (#3436).
//!
//! A fight solver that decides from what the player observes, not from the
//! true draw order and RNG. It is single-observer ISMCTS: each iteration
//! samples one world from the root's information set
//! ([`hidden::sample_world`]) and steps that world down a tree whose nodes are
//! **information sets** ([`hidden::info_key`]), choosing by UCB over the
//! statistics of the information set, never of the world. A world sampled at
//! the root and stepped forward is a draw from the true posterior over
//! everything hidden at every later node it reaches, so this needs no
//! per-edge resampling: the only hidden information in a solo fight is chance,
//! with no adversary holding private information.
//!
//! Strategy fusion — choosing differently in two worlds the player cannot tell
//! apart — is impossible by construction: every world of an information set
//! reaches the same node and reads the same statistics.
//!
//! # Honesty contract (#1136)
//!
//! The result is an **estimate** with a confidence interval. It is never
//! labelled exact or optimal: the tree's values are means over a rollout
//! policy, and a finite tree under-explores.
//!
//! # Clairvoyant mode
//!
//! [`Information::Clairvoyant`] runs the same search on the true state, keyed
//! by the full state, with no resampling. It is the like-for-like known-draws
//! baseline: the difference between the two modes on the same budget is the
//! value of the hidden information to this search.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

use crate::catalog::Catalog;
use crate::engine::{self, Action, BattlewornObjective, LegalActionBuffer};
use crate::hidden::{self, DrawKnowledge, HiddenRefusal, PolicyRng};
use crate::hot::HotState;
use crate::ismcts_policy::{IsmctsPolicy, UniformPolicy, action_sort_key};
use crate::search::{
    battleworn_reward_from_hp, enemy_hp, fairy_count, occupied_potion_slots, potion_cost_for_mask,
    revives_consumed, reward, stopped, validate_potion_hp_costs, win_reward_from_hp, won,
};
#[cfg(target_arch = "wasm32")]
use crate::wasm_clock::Instant;

/// What the search may see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Information {
    /// Only the player's observation: draw order and stream words hidden.
    Hidden,
    /// The true state: the known-draws baseline.
    Clairvoyant,
}

/// Player-side potion holdback for ISMCTS (#4354), matching `search.rs`:
/// restricts `UsePotion` choices in the tree and rollouts without altering
/// engine rules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PotionHoldback {
    /// Maximum potions this search may drink from `root` onward (a potion
    /// gained mid-fight counts when drunk). `None` admits unlimited drinks.
    pub max_drinks: Option<u32>,
    /// Bit `i` holds belt slot `i` of `root`: `UsePotion { slot: i, .. }` is
    /// never offered. A held slot stays occupied, so no gained potion can land
    /// in it.
    pub held_slots: u64,
}

impl PotionHoldback {
    /// Admit every potion drink (the default).
    #[must_use]
    pub const fn unlimited() -> Self {
        Self {
            max_drinks: None,
            held_slots: 0,
        }
    }

    /// Forbid drinking any potion from `root` onward.
    #[must_use]
    pub const fn no_potions() -> Self {
        Self {
            max_drinks: Some(0),
            held_slots: 0,
        }
    }

    /// Whether no potion restriction is active.
    #[must_use]
    pub const fn is_unlimited(self) -> bool {
        self.max_drinks.is_none() && self.held_slots == 0
    }

    /// Mark belt `slot` as held. Rejects slots `>= 64` or duplicates.
    ///
    /// # Errors
    ///
    /// Returns a static message when `slot >= 64` or was already held.
    pub fn hold_slot(&mut self, slot: u8) -> Result<(), &'static str> {
        if slot >= 64 {
            return Err("held potion slot must be below 64");
        }
        let bit = 1u64 << slot;
        if self.held_slots & bit != 0 {
            return Err("held potion slot given twice");
        }
        self.held_slots |= bit;
        Ok(())
    }

    /// Whether `action` is permitted after `drinks_used` potions have already
    /// been drunk since `root`.
    #[must_use]
    pub fn allows(self, action: &Action, drinks_used: u32) -> bool {
        let Action::UsePotion { slot, .. } = action else {
            return true;
        };
        if self.held_slots & (1u64 << u32::from(*slot).min(63)) != 0 {
            return false;
        }
        self.max_drinks.is_none_or(|max| drinks_used < max)
    }

    /// Node-key component for `drinks_used`: always `0` when `max_drinks` is
    /// unset so unrestricted searches keep identical information-set merging.
    #[inline]
    fn drinks_key(self, drinks_used: u32) -> u32 {
        self.max_drinks.map_or(0, |max| drinks_used.min(max))
    }

    /// Validate that every held slot holds a potion on `root`'s belt.
    fn check_root(self, root: &HotState) -> Result<(), IsmctsRefusal> {
        if self.held_slots == 0 {
            return Ok(());
        }
        let slots = root.fanouts.potion_slots();
        for slot in 0..64u8 {
            if self.held_slots & (1u64 << slot) != 0
                && slots.get(usize::from(slot)).copied().flatten().is_none()
            {
                return Err(IsmctsRefusal::InvalidHeldSlot(slot));
            }
        }
        Ok(())
    }
}

/// Root action selection and ranking mode for PUCT ISMCTS (#4431).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum RootSearchMode {
    /// Standard PUCT selection at root and visit-count ranking (default).
    #[default]
    Standard,
    /// Gumbel MuZero Sequential Halving + completed-Q ranking at root
    /// (Danihelka et al., 2022). With `gumbel_scale == 0.0` (eval / browser
    /// time), root selection is 100% deterministic; with `gumbel_scale > 0.0`
    /// (self-play `gen-mcts`), draws canonical-order Gumbel(0, 1) noise.
    SequentialHalving {
        /// Maximum top-prior root candidates considered (`m`, e.g. `8`).
        max_considered: usize,
        /// Visit offset `c_visit` in `sigma(q) = (c_visit + max_n) * c_scale * q_01`.
        c_visit: f64,
        /// Value scale `c_scale` in `sigma(q)`.
        c_scale: f64,
        /// Gumbel(0, 1) noise multiplier (`0.0` for deterministic eval).
        gumbel_scale: f64,
    },
    /// Standard PUCT visit allocation at root, with final action ranking by
    /// completed Q-value (`logit + sigma(q)`) over visited root actions.
    CompletedQ {
        /// Visit offset `c_visit` in `sigma(q) = (c_visit + max_n) * c_scale * q_01`.
        c_visit: f64,
        /// Value scale `c_scale` in `sigma(q)`.
        c_scale: f64,
        /// Empirical-Bayes shrinkage pseudo-visits toward the root's overall
        /// visit-weighted mean value (`0.0` = raw edge mean). Prevents rare
        /// 1-2 visit lucky rollouts from outranking well-visited actions.
        q_shrink: f64,
    },
}

/// Linear visit-count annealing for `leaf_value_weight` (#4431).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeafValueAnneal {
    /// Target leaf value weight once `iterations >= end_iter`.
    pub end_weight: f64,
    /// 1-based iteration at which annealing begins from the policy's base
    /// `leaf_value_weight`.
    pub start_iter: u64,
    /// 1-based iteration at which `end_weight` is reached.
    pub end_iter: u64,
}

/// One search's budget and policy.
#[derive(Clone, Debug)]
pub struct IsmctsParams {
    /// What the search may see.
    pub information: Information,
    /// Iterations to run.
    pub iterations: u64,
    /// UCB exploration constant over rewards in `[-1, 1]`.
    pub exploration: f64,
    /// Rollout weight of `EndTurn` relative to each other legal action.
    pub end_weight: f64,
    /// Turn past which a line is cut off (scored as a non-win).
    pub horizon: i16,
    /// Search-policy randomness; independent of every game stream.
    pub seed: u64,
    /// Independent root-parallel trees (each with its own seed and a share of
    /// the iterations), their root statistics summed. 1 searches one tree.
    /// Ignored on wasm32, which has no threads.
    pub threads: usize,
    /// Optional player-side potion holdback (`max_drinks` and/or `held_slots`).
    pub holdback: PotionHoldback,
    /// Optional per-slot HP penalties for drinking root belt potions (#4412):
    /// `potion_hp_costs[slot]` HP is deducted from a won fight's valuation when
    /// the potion starting in `slot` is consumed. `0.0` or omitted = free.
    pub potion_hp_costs: Vec<f32>,
    /// Root selection & ranking mode (`Standard` by default, #4431).
    pub root_mode: RootSearchMode,
    /// Optional visit-count annealing for `leaf_value_weight` (#4431).
    pub leaf_value_anneal: Option<LeafValueAnneal>,
    /// Share of the `[-1, 1]` reward band allocated to HP / enemy-HP tiebreaks
    /// vs win/loss (`0.5` default: wins in `(0.5, 1.0]`, losses in `[-1.0, -0.5]`;
    /// smaller values e.g. `0.2` prioritize survival over greedy HP, #4431).
    pub hp_reward_weight: f64,
    /// Common Random Numbers (CRN) across root candidates (#4443): when true in
    /// `Information::Hidden`, visit `k` of every root action uses the exact same
    /// determinized world and rollout RNG stream `W_k`, reducing variance on
    /// pairwise Q comparisons `Q(a) - Q(b)`.
    pub root_crn: bool,
    /// Deduplicate non-adjacent identical `Action::Play` copies in hand (#4443)
    /// when `exact_piles` is set, avoiding split prior mass and visits across
    /// functionally identical cards (e.g. `[Strike, Defend, Strike]`).
    pub dedup_actions: bool,
}

impl IsmctsParams {
    /// Defaults matching `search.rs`'s UCT, over `iterations`.
    #[must_use]
    pub fn new(information: Information, iterations: u64, seed: u64) -> Self {
        Self {
            information,
            iterations,
            exploration: 1.414,
            end_weight: 0.05,
            horizon: 30,
            seed,
            threads: 1,
            holdback: PotionHoldback::unlimited(),
            potion_hp_costs: Vec::new(),
            root_mode: RootSearchMode::Standard,
            leaf_value_anneal: None,
            hp_reward_weight: 0.5,
            root_crn: false,
            dedup_actions: false,
        }
    }
}

/// One root action's statistics.
#[derive(Clone, Debug)]
pub struct RootStat {
    /// The action.
    pub action: Action,
    /// Iterations through it.
    pub visits: u64,
    /// Mean reward over the iterations that took this action
    /// (`search::reward` scale: wins in `(0.5, 1]`).
    ///
    /// This is a **visit average under UCB exploration**, not the action's
    /// value: the subtree below it keeps sampling worse lines, so it sits
    /// below the value of the best continuation (#3993). Use it to rank root
    /// actions; for the value of playing this way, use closed-loop play
    /// (`examples/ismcts.rs play`).
    pub mean: f64,
    /// Half-width of the 95% normal interval of [`RootStat::mean`] as a
    /// sample mean. It is **not** a confidence interval for the action's
    /// value: against an exhaustive expectimax oracle (#3985) it missed low in
    /// 3–6 of 16 runs at 60k–400k iterations (#3993).
    pub ci95: f64,
    /// Fraction of its iterations that ended in a win.
    pub win_rate: f64,
    /// Mean final HP over its iterations (0 for a loss).
    pub mean_final_hp: f64,
}

/// A finished search.
#[derive(Clone, Debug)]
pub struct IsmctsResult {
    /// Every root action that was tried, most visited first.
    pub root: Vec<RootStat>,
    /// The most visited root action; `None` when nothing was legal.
    pub recommended: Option<Action>,
    /// Iterations run.
    pub iterations: u64,
    /// Engine transitions applied, rollouts included.
    pub transitions: u64,
    /// Information-set nodes created.
    pub nodes: usize,
    /// Of those, nodes identified by their sanitized document because they
    /// carry an action-replay receipt.
    pub receipt_nodes: usize,
    /// Refusals met, by name, and how often. A refused edge is pruned.
    pub refusals: BTreeMap<String, u64>,
}

/// Why a search could not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IsmctsRefusal {
    /// The root's knowledge does not describe its draw pile.
    Root(HiddenRefusal),
    /// A held potion slot does not hold a potion on the root's belt.
    InvalidHeldSlot(u8),
    /// A potion HP cost is negative/non-finite or names an empty/out-of-range slot.
    InvalidPotionCost(u8),
}

#[derive(Default)]
struct Edge {
    visits: u64,
    value_sum: f64,
    value_sq: f64,
    win_sum: f64,
    final_hp_sum: f64,
    prior: f32,
    refused: bool,
}

struct Node {
    /// The information set's canonical representative (the true state in
    /// clairvoyant mode) and knowledge: a lookup hit is confirmed by `==` on
    /// both, so a hash collision can never merge two information sets.
    rep: NodeIdentity,
    know: DrawKnowledge,
    /// Potions already drunk on this path (capped by `max_drinks`, or `0` when
    /// `max_drinks` is unset). Prevents merging states whose remaining potion
    /// allowance differs.
    drinks_used: u32,
    /// Root belt slots already consumed on this path (always `0` when no
    /// positive `potion_hp_costs` are configured). Prevents merging states that
    /// owe different root-potion HP costs (e.g. if a slot was later refilled).
    cost_mask: u64,
    /// Legal actions (after potion holdback), in the order first seen: the set
    /// every world of this information set must reproduce.
    actions: Vec<Action>,
    edges: Vec<Edge>,
    visits: u64,
    value_sum: f64,
}

/// Same multiset of actions, in any order. Enumeration order can follow the
/// hidden draw order (a selection from the draw pile lists its options in
/// pile order), so order is not compared.
///
/// Sets are usually small, but a combinatorial selection is not: one decision
/// in f5a68f3e1efbd383 offers 13,700 options, and this check runs on every
/// revisit of a hidden node. A pairwise scan there cost ~188M comparisons
/// per revisit and stalled a 6-thread search for hours. Identical order (the
/// usual case) is one linear pass; small sets keep the allocation-free scan;
/// anything else counts occurrences.
fn same_action_set(a: &[Action], b: &[Action]) -> bool {
    const PAIRWISE: usize = 32;
    if a.len() != b.len() {
        return false;
    }
    if a == b {
        return true;
    }
    if a.len() <= PAIRWISE {
        return a.iter().all(|action| {
            a.iter().filter(|x| *x == action).count() == b.iter().filter(|x| *x == action).count()
        });
    }
    let mut counts: HashMap<Action, isize> = HashMap::with_capacity(a.len());
    for action in a {
        *counts.entry(*action).or_default() += 1;
    }
    for action in b {
        match counts.get_mut(action) {
            Some(count) if *count > 0 => *count -= 1,
            _ => return false,
        }
    }
    true
}

/// A fast 64-bit hash for the node index. Collisions are harmless: every hit
/// is confirmed by full equality.
struct FastHasher(u64);

impl FastHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(word));
        }
    }
    fn write_u8(&mut self, value: u8) {
        self.add(u64::from(value));
    }
    fn write_u16(&mut self, value: u16) {
        self.add(u64::from(value));
    }
    fn write_u32(&mut self, value: u32) {
        self.add(u64::from(value));
    }
    fn write_u64(&mut self, value: u64) {
        self.add(value);
    }
    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

/// What identifies a node: the hot canonical representative, or — for a
/// state carrying an action-replay receipt, whose embedded predecessor holds
/// the hidden draw order and words out of the representative's reach — the
/// sanitized document key ([`hidden::receipt_aware_key`]).
#[derive(Clone, PartialEq, Eq, Hash)]
enum NodeIdentity {
    Hot(HotState),
    Document(hidden::InfoKey),
    /// A state carrying a bottom receipt that lifts out: the rest of the state's
    /// representative, the receipt's action and answers, and the node the
    /// receipt's predecessor was (its `origin`, or [`ROOT_RECEIPT_ORIGIN`]
    /// for a receipt the root already carries). That node's identity *is*
    /// the predecessor's information set, so this needs no projection. A
    /// transposition reaching one information set through two origins is
    /// split in two: finer than the player's partition, never coarser.
    Receipt {
        rest: HotState,
        parts: hidden::ReceiptParts,
        origin: usize,
    },
}

/// The origin of a receipt the search root already carries.
const ROOT_RECEIPT_ORIGIN: usize = usize::MAX;

/// The node identity of `state` under `know`; `origin` is the node its
/// receipt's predecessor was, when it carries one.
fn representative(
    information: Information,
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    origin: Option<usize>,
) -> Result<NodeIdentity, HiddenRefusal> {
    if information == Information::Hidden {
        hidden::check_frozen_views(state, catalog)?;
    }
    Ok(match information {
        Information::Hidden if hidden::has_replay_receipt(state) => {
            match (origin, hidden::sole_receipt_parts(state, know)) {
                (Some(origin), Some((rest, parts))) => NodeIdentity::Receipt {
                    rest,
                    parts,
                    origin,
                },
                _ => NodeIdentity::Document(hidden::receipt_aware_key(state, know, catalog)?),
            }
        }
        Information::Hidden => NodeIdentity::Hot(hidden::canonical_representative(state, know)),
        Information::Clairvoyant => NodeIdentity::Hot(state.clone()),
    })
}

fn fast_hash(rep: &NodeIdentity, know: &DrawKnowledge, drinks_used: u32, cost_mask: u64) -> u64 {
    let mut hasher = FastHasher(0);
    rep.hash(&mut hasher);
    know.hash(&mut hasher);
    if drinks_used != 0 {
        drinks_used.hash(&mut hasher);
    }
    if cost_mask != 0 {
        cost_mask.hash(&mut hasher);
    }
    hasher.finish()
}

/// Information-set nodes, found by fast hash and confirmed by equality.
#[derive(Default)]
struct NodeIndex(HashMap<u64, Vec<usize>>);

impl NodeIndex {
    fn find(
        &self,
        nodes: &[Node],
        hash: u64,
        rep: &NodeIdentity,
        know: &DrawKnowledge,
        drinks_used: u32,
        cost_mask: u64,
    ) -> Option<usize> {
        self.0.get(&hash)?.iter().copied().find(|&id| {
            let node = &nodes[id];
            node.drinks_used == drinks_used
                && node.cost_mask == cost_mask
                && node.know == *know
                && node.rep == *rep
        })
    }
    fn insert(&mut self, hash: u64, id: usize) {
        self.0.entry(hash).or_default().push(id);
    }
}

/// Adjust a neural/heuristic leaf evaluation (`value`, `win_prob`, `final_hp_frac`)
/// for one-time revives already consumed (#4411), root-potion HP costs already
/// spent (#4412), and optional risk-adjusted `hp_reward_weight` (#4431).
/// Bit-identical to the legacy path when `hp_reward_weight == 0.5`.
fn adjust_leaf_eval(
    ev: &crate::ismcts_policy::NodeEvaluation,
    world: &HotState,
    revives: u32,
    potion_cost: f64,
    hp_reward_weight: f64,
) -> Option<(f64, f64, f64)> {
    let val = ev.value?;
    let wp = ev
        .win_prob
        .unwrap_or_else(|| ((val + 1.0) * 0.5).clamp(0.0, 1.0))
        .clamp(0.0, 1.0);
    let max_hp = world.max_hp.max(1);
    let hp_frac = ev.final_hp_frac.map_or_else(
        || ((val - 0.5) * 2.0).clamp(0.0, 1.0),
        |f| f.clamp(0.0, 1.0),
    );
    let est_hp = hp_frac * f64::from(max_hp);
    let adj_val = if (hp_reward_weight - 0.5).abs() < 1e-12 {
        if revives == 0 && potion_cost == 0.0 {
            val
        } else {
            let orig_win = 0.5 + 0.5 * hp_frac;
            let adj_win = win_reward_from_hp(est_hp - potion_cost, max_hp, revives);
            val + wp * (adj_win - orig_win)
        }
    } else {
        let s = hp_reward_weight.clamp(0.0, 0.5);
        let win_base = 1.0 - s;
        let win_r = scaled_win_reward_from_hp(est_hp - potion_cost, max_hp, revives, s);
        let e_frac = if 1.0 - wp > 1e-4 {
            let implied_loss = (val - wp * (0.5 + 0.5 * hp_frac)) / (1.0 - wp);
            ((-implied_loss - 0.5) * 2.0).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let loss_r = -win_base - s * e_frac;
        wp * win_r + (1.0 - wp) * loss_r
    };
    let hp = ev
        .final_hp_frac
        .map_or(0.0, |f| f.clamp(0.0, 1.0) * f64::from(max_hp))
        * wp;
    Some((adj_val.clamp(-1.0, 1.0), wp, hp))
}

/// Map a won state's net HP onto `[-1, 1]` with configurable HP tiebreak share
/// `s = hp_reward_weight` in `[0.0, 0.5]` (`s = 0.5` matches `win_reward_from_hp`).
fn scaled_win_reward_from_hp(effective_hp: f64, max_hp: i32, revives: u32, s: f64) -> f64 {
    if (s - 0.5).abs() < 1e-12 || revives > 0 {
        return win_reward_from_hp(effective_hp, max_hp, revives);
    }
    let denom = f64::from(max_hp.max(1));
    let frac = effective_hp / denom;
    let linear = (1.0 - s) + s * frac;
    if linear >= 0.05 {
        linear.min(1.0)
    } else {
        let excess = 0.05 - linear;
        0.05 / (1.0 + excess * 2.0)
    }
}

/// Terminal playout reward for ISMCTS incorporating one-time revive consumption
/// penalties (#4411), per-slot root-potion HP costs (#4412), and optional
/// risk-adjusted `hp_reward_weight` (#4431).
fn terminal_reward(
    world: &HotState,
    initial_enemy_hp: i32,
    battleworn: BattlewornObjective,
    revives: u32,
    potion_cost: f64,
    hp_reward_weight: f64,
) -> f64 {
    if battleworn.timed_out(world) {
        battleworn_reward_from_hp(f64::from(world.hp) - potion_cost, world.max_hp, revives)
    } else if (hp_reward_weight - 0.5).abs() < 1e-12 {
        if won(world) {
            win_reward_from_hp(f64::from(world.hp) - potion_cost, world.max_hp, revives)
        } else {
            reward(world, initial_enemy_hp, battleworn)
        }
    } else {
        let s = hp_reward_weight.clamp(0.0, 0.5);
        if won(world) {
            scaled_win_reward_from_hp(f64::from(world.hp) - potion_cost, world.max_hp, revives, s)
        } else {
            let e_frac =
                (f64::from(enemy_hp(world)) / f64::from(initial_enemy_hp.max(1))).clamp(0.0, 1.0);
            -(1.0 - s) - s * e_frac
        }
    }
}

#[inline]
fn effective_leaf_weight(base: f64, anneal: Option<LeafValueAnneal>, iter: u64) -> f64 {
    let Some(a) = anneal else {
        return base;
    };
    let end = a.end_weight.clamp(0.0, 1.0);
    if iter <= a.start_iter || a.end_iter <= a.start_iter {
        base
    } else if iter >= a.end_iter {
        end
    } else {
        let t = (iter - a.start_iter) as f64 / (a.end_iter - a.start_iter) as f64;
        base + t * (end - base)
    }
}

#[inline]
fn sigma_q(q: f64, max_visits: u64, c_visit: f64, c_scale: f64) -> f64 {
    let q_01 = 0.5 * (q + 1.0);
    (c_visit + max_visits as f64) * c_scale * q_01
}

/// Root-level Sequential Halving controller (Danihelka et al., 2022, #4431).
struct SeqHalvingState {
    base_scores: Vec<f64>,
    active: Vec<usize>,
    total_rounds: u64,
    round: u64,
    round_target_visits: u64,
    halving_budget: u64,
    spent_budget: u64,
    done: bool,
    c_visit: f64,
    c_scale: f64,
}

impl SeqHalvingState {
    #[allow(clippy::too_many_arguments)]
    fn init(
        actions: &[Action],
        edges: &[Edge],
        max_considered: usize,
        c_visit: f64,
        c_scale: f64,
        gumbel_scale: f64,
        halving_budget: u64,
        rng: &mut PolicyRng,
    ) -> Self {
        let n = edges.len();
        let mut canon: Vec<usize> = (0..n).collect();
        canon.sort_unstable_by_key(|&e| action_sort_key(&actions[e]));
        let mut base_scores = vec![0.0f64; n];
        for &e in &canon {
            let logit = f64::from(edges[e].prior.max(1e-7)).ln();
            let g = if gumbel_scale > 0.0 {
                let u = rng.unit().clamp(1e-12, 1.0 - 1e-12);
                gumbel_scale * (-(-u.ln()).ln())
            } else {
                0.0
            };
            base_scores[e] = logit + g;
        }
        let mut candidates: Vec<usize> = canon.into_iter().filter(|&e| !edges[e].refused).collect();
        candidates.sort_by(|&a, &b| {
            base_scores[b]
                .total_cmp(&base_scores[a])
                .then_with(|| action_sort_key(&actions[a]).cmp(&action_sort_key(&actions[b])))
        });
        let m = candidates.len().min(max_considered.max(2));
        candidates.truncate(m);
        let total_rounds = if m <= 1 {
            1
        } else {
            ((m as f64).log2().ceil() as u64).max(1)
        };
        let per_cand = (halving_budget / (total_rounds * (m.max(1) as u64))).max(1);
        Self {
            base_scores,
            active: candidates,
            total_rounds,
            round: 0,
            round_target_visits: per_cand,
            halving_budget,
            spent_budget: 0,
            done: m <= 1,
            c_visit,
            c_scale,
        }
    }

    fn select_edge(&mut self, node: &Node) -> Option<usize> {
        self.active.retain(|&e| !node.edges[e].refused);
        if self.active.is_empty() {
            self.done = true;
            return None;
        }
        if self.active.len() == 1 {
            self.done = true;
            return Some(self.active[0]);
        }
        if self.done {
            return None;
        }
        let all_reached = self
            .active
            .iter()
            .all(|&e| node.edges[e].visits >= self.round_target_visits);
        if all_reached {
            self.spent_budget = node.edges.iter().map(|e| e.visits).sum();
            if self.active.len() <= 2 || self.round + 1 >= self.total_rounds {
                self.done = true;
                return None;
            }
            let max_v = self
                .active
                .iter()
                .map(|&e| node.edges[e].visits)
                .max()
                .unwrap_or(0);
            let score = |e: usize| -> f64 {
                let edge = &node.edges[e];
                let q = if edge.visits > 0 {
                    edge.value_sum / edge.visits as f64
                } else {
                    0.0
                };
                self.base_scores[e] + sigma_q(q, max_v, self.c_visit, self.c_scale)
            };
            self.active.sort_by(|&a, &b| {
                score(b).total_cmp(&score(a)).then_with(|| {
                    action_sort_key(&node.actions[a]).cmp(&action_sort_key(&node.actions[b]))
                })
            });
            let keep = self.active.len().div_ceil(2).max(2);
            self.active.truncate(keep);
            self.round += 1;
            let rem_rounds = self.total_rounds.saturating_sub(self.round).max(1);
            let rem_budget = self.halving_budget.saturating_sub(self.spent_budget);
            let extra = (rem_budget / (rem_rounds * keep as u64)).max(1);
            let min_v = self
                .active
                .iter()
                .map(|&e| node.edges[e].visits)
                .min()
                .unwrap_or(0);
            self.round_target_visits = min_v + extra;
        }
        self.active.iter().copied().min_by(|&a, &b| {
            node.edges[a]
                .visits
                .cmp(&node.edges[b].visits)
                .then_with(|| self.base_scores[b].total_cmp(&self.base_scores[a]))
                .then_with(|| {
                    action_sort_key(&node.actions[a]).cmp(&action_sort_key(&node.actions[b]))
                })
        })
    }
}

fn note(refusals: &mut BTreeMap<String, u64>, name: String) {
    *refusals.entry(name).or_default() += 1;
}

/// Compare two physical hand cards modulo uid (matching `engine::card_payload_agrees`):
/// identical catalog atom, flags, and per-instance state.
#[inline]
fn hand_card_payload_agrees(
    state: &HotState,
    left: crate::hot::HotCard,
    right: crate::hot::HotCard,
) -> bool {
    left.atom == right.atom
        && left.flags == right.flags
        && state.card_states.get_ref(left.uid) == state.card_states.get_ref(right.uid)
}

/// Collapse non-adjacent identical `Action::Play` copies in hand (#4443).
///
/// Under `exact_piles`, `engine::legal_actions_checked` collapses only adjacent
/// identical copies so exact-pile hand order is preserved for exact DFS. For
/// ISMCTS, playing either copy in `[Strike, Defend, Strike]` is functionally
/// identical; collapsing them avoids splitting PUCT visits and action-head
/// prior mass across identical copies. Preserves canonical first-seen order.
fn dedup_identical_plays(state: &HotState, actions: &mut Vec<Action>) {
    if !state.exact_piles || actions.len() <= 1 || actions.len() > 64 {
        return;
    }
    let hand = state.piles.get(crate::hot::PileId::Hand).as_slice();
    let find_hand = |uid: u32| hand.iter().copied().find(|c| c.uid == uid);
    let mut keep_len = 0usize;
    for i in 0..actions.len() {
        let act = actions[i];
        let is_dup = if let Action::Play {
            uid,
            target,
            selection,
        } = act
        {
            if let Some(card) = find_hand(uid) {
                let sel_card = selection.get().and_then(find_hand);
                let sel_ok = selection.get().is_none() || sel_card.is_some();
                sel_ok
                    && actions[..keep_len].iter().any(|prev| {
                        let Action::Play {
                            uid: puid,
                            target: ptgt,
                            selection: psel,
                        } = *prev
                        else {
                            return false;
                        };
                        if ptgt != target {
                            return false;
                        }
                        let Some(pcard) = find_hand(puid) else {
                            return false;
                        };
                        if !hand_card_payload_agrees(state, card, pcard) {
                            return false;
                        }
                        match (sel_card, psel.get()) {
                            (None, None) => true,
                            (Some(sc), Some(psuid)) => find_hand(psuid)
                                .is_some_and(|psc| hand_card_payload_agrees(state, sc, psc)),
                            _ => false,
                        }
                    })
            } else {
                false
            }
        } else {
            false
        };
        if !is_dup {
            actions[keep_len] = act;
            keep_len += 1;
        }
    }
    actions.truncate(keep_len);
}

/// Select the next edge at `node` using Sequential Halving (if active at root),
/// PUCT, or UCB. Returns `None` if every edge is refused.
#[allow(clippy::too_many_arguments)]
fn select_node_edge(
    node: &Node,
    depth: usize,
    uses_puct: bool,
    puct_c: f64,
    fpu_reduction: f64,
    exploration: f64,
    seq_halving: &mut Option<SeqHalvingState>,
    rng: &mut PolicyRng,
) -> Option<usize> {
    if depth == 0
        && let Some(e) = seq_halving.as_mut().and_then(|sh| sh.select_edge(node))
    {
        return Some(e);
    }
    if uses_puct {
        let parent_q = if node.visits > 0 {
            node.value_sum / node.visits as f64
        } else {
            0.0
        };
        // At root, avoid heavy FPU penalty so high-prior alternatives get explored.
        let fpu = if depth == 0 {
            parent_q
        } else {
            (parent_q - fpu_reduction).max(-1.0)
        };
        let sqrt_n = (node.visits.max(1) as f64).sqrt();
        let mut best_edge: Option<(usize, f64)> = None;
        for (e, edge) in node.edges.iter().enumerate() {
            if edge.refused {
                continue;
            }
            let q = if edge.visits > 0 {
                edge.value_sum / edge.visits as f64
            } else {
                fpu
            };
            let score = q + puct_c * f64::from(edge.prior) * sqrt_n / (1.0 + edge.visits as f64);
            match best_edge {
                None => best_edge = Some((e, score)),
                Some((_, best_s)) if score.total_cmp(&best_s) != std::cmp::Ordering::Less => {
                    best_edge = Some((e, score));
                }
                _ => {}
            }
        }
        best_edge.map(|(e, _)| e)
    } else {
        let open: Vec<usize> = (0..node.edges.len())
            .filter(|&e| !node.edges[e].refused)
            .collect();
        if open.is_empty() {
            return None;
        }
        let untried: Vec<usize> = open
            .iter()
            .copied()
            .filter(|&e| node.edges[e].visits == 0)
            .collect();
        if untried.is_empty() {
            let log_n = (node.visits.max(1) as f64).ln();
            open.iter()
                .max_by(|&&a, &&b| {
                    let ucb = |e: usize| {
                        let edge = &node.edges[e];
                        edge.value_sum / edge.visits as f64
                            + exploration * (log_n / edge.visits as f64).sqrt()
                    };
                    ucb(a).total_cmp(&ucb(b))
                })
                .copied()
        } else {
            Some(untried[rng.below(untried.len())])
        }
    }
}

/// The state after `line` from `start`: an owned step's rebuilt predecessor.
/// Every action already applied once from the same states, and transitions
/// are deterministic, so a refusal here is a defect.
fn replay(start: &HotState, catalog: &Catalog, line: &[Action]) -> HotState {
    let mut events = Vec::new();
    line.iter().fold(start.clone(), |state, action| {
        engine::apply_action_into(&state, catalog, action, &mut events)
            .expect("an applied line replays: transitions are deterministic")
    })
}

/// One root action's raw sums, as one tree accumulated them.
#[derive(Clone)]
struct RootSums {
    action: Action,
    visits: u64,
    value_sum: f64,
    value_sq: f64,
    win_sum: f64,
    final_hp_sum: f64,
    /// Prior logit (+ optional Gumbel noise) for completed-Q ranking (#4431).
    base_score: f64,
}

/// Root statistics summed by action across trees, in first-seen order (the
/// final sort is stable, so that order breaks its ties).
///
/// A root can offer a combinatorial selection's hundreds of thousands of
/// answers. Matching each tree's row with a linear scan of the merged rows
/// was quadratic in that count, and stalled f5a68f3e1efbd383 for over half
/// an hour after its trees had finished; the index makes it linear.
#[derive(Default)]
struct RootMerge {
    rows: Vec<RootSums>,
    at: HashMap<Action, usize>,
}

impl RootMerge {
    fn add(&mut self, sums: RootSums) {
        match self.at.get(&sums.action) {
            Some(&at) => {
                let row = &mut self.rows[at];
                row.visits += sums.visits;
                row.value_sum += sums.value_sum;
                row.value_sq += sums.value_sq;
                row.win_sum += sums.win_sum;
                row.final_hp_sum += sums.final_hp_sum;
            }
            None => {
                self.at.insert(sums.action, self.rows.len());
                self.rows.push(sums);
            }
        }
    }
}

/// What one tree produced, before trees are merged.
struct TreeOutcome {
    root: Vec<RootSums>,
    iterations: u64,
    transitions: u64,
    nodes: usize,
    receipt_nodes: usize,
    refusals: BTreeMap<String, u64>,
}

/// Wall-clock and iteration floor budget for [`search_with_policy_budget`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchBudget {
    /// Minimum iterations to complete before `max_millis` may stop the search
    /// (still bounded by `params.iterations` and `hard_max_millis`).
    pub min_iterations: u64,
    /// Soft wall-clock ceiling in milliseconds, honored once `min_iterations`
    /// have completed.
    pub max_millis: Option<u64>,
    /// Hard wall-clock ceiling in milliseconds, honored unconditionally even
    /// before `min_iterations` finish.
    pub hard_max_millis: Option<u64>,
}

impl SearchBudget {
    /// Flat wall-clock ceiling with no iteration floor (legacy behavior).
    #[must_use]
    pub const fn flat_millis(max_millis: Option<u64>) -> Self {
        Self {
            min_iterations: 0,
            max_millis,
            hard_max_millis: max_millis,
        }
    }

    /// Adaptive budget with an iteration floor so complex turns (e.g. Act-3
    /// bosses) are not starved by a flat millisecond ceiling, plus a hard
    /// ceiling to bound worst-case latency.
    #[must_use]
    pub const fn adaptive(
        min_iterations: u64,
        max_millis: Option<u64>,
        hard_max_millis: Option<u64>,
    ) -> Self {
        Self {
            min_iterations,
            max_millis,
            hard_max_millis,
        }
    }
}

/// Hard cap on total stored tree edges per search tree (~96 MB at 48 B/edge)
/// so combinatorial selection nodes with tens of thousands of legal actions
/// can never cause unbounded memory growth.
const MAX_TREE_EDGES: usize = 2_000_000;

/// Count one-time player revive resources consumed between `root` and `current`
/// (#4411). Returns `(total_revives, lizard_tail_consumed, fairies_consumed)`.
#[must_use]
pub fn revives_consumed_since(root: &HotState, current: &HotState) -> (u32, bool, u32) {
    let lizard_tail = current.fanouts.lizard_tail_used() && !root.fanouts.lizard_tail_used();
    let fairies = fairy_count(root).saturating_sub(fairy_count(current));
    (u32::from(lizard_tail) + fairies, lizard_tail, fairies)
}

/// Validate per-slot potion HP costs against `root`'s belt (#4412).
///
/// # Errors
///
/// Returns [`IsmctsRefusal::InvalidPotionCost`] naming the offending slot.
pub fn validate_potion_costs(root: &HotState, costs: &[f32]) -> Result<(), IsmctsRefusal> {
    validate_potion_hp_costs(costs, root).map_err(IsmctsRefusal::InvalidPotionCost)
}

/// Bitmask of occupied potion belt slots (0..64) on `state`.
#[must_use]
pub fn occupied_belt_slots(state: &HotState) -> u64 {
    occupied_potion_slots(state)
}

/// Zero out any `costs[slot]` whose belt slot is now empty on `state`, for
/// closed-loop play after a root potion has been consumed (#4412).
pub fn clear_empty_potion_costs(state: &HotState, costs: &mut [f32]) {
    let slots = state.fanouts.potion_slots();
    for (idx, cost) in costs.iter_mut().enumerate() {
        if *cost > 0.0 && slots.get(idx).copied().flatten().is_none() {
            *cost = 0.0;
        }
    }
}

/// Total HP cost of root belt slots marked in `drunk_root_slots`.
#[must_use]
pub fn potion_hp_cost_spent(costs: &[f32], drunk_root_slots: u64) -> f64 {
    potion_cost_for_mask(costs, drunk_root_slots)
}

/// Run one search from `root`, whose player knows `know` about its draw pile.
///
/// With `params.threads > 1` (not on wasm32) it runs that many independent
/// trees on scoped threads — root parallelism: each tree gets its own seed and
/// an equal share of the iterations — and sums their root statistics. The
/// result is deterministic for a fixed thread count.
///
/// # Errors
///
/// [`IsmctsRefusal::Root`] when `know` does not describe `root`.
pub fn search(
    root: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    params: &IsmctsParams,
) -> Result<IsmctsResult, IsmctsRefusal> {
    search_with_policy(root, know, catalog, params, &UniformPolicy, None)
}

/// Run one search using a pluggable observation-only rollout / PUCT policy
/// (`#4355`) and an optional per-search wall-clock ceiling (`max_millis`).
///
/// Passing `&UniformPolicy` with `max_millis: None` reproduces [`search`]
/// identically.
///
/// # Errors
///
/// [`IsmctsRefusal::Root`] when `know` does not describe `root`.
pub fn search_with_policy(
    root: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    params: &IsmctsParams,
    policy: &dyn IsmctsPolicy,
    max_millis: Option<u64>,
) -> Result<IsmctsResult, IsmctsRefusal> {
    search_with_policy_budget(
        root,
        know,
        catalog,
        params,
        policy,
        SearchBudget::flat_millis(max_millis),
    )
}

/// Run one search with a pluggable policy and adaptive [`SearchBudget`]
/// (`min_iterations` floor + soft/hard wall-clock ceilings).
///
/// # Errors
///
/// [`IsmctsRefusal::Root`] when `know` does not describe `root`.
pub fn search_with_policy_budget(
    root: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    params: &IsmctsParams,
    policy: &dyn IsmctsPolicy,
    budget: SearchBudget,
) -> Result<IsmctsResult, IsmctsRefusal> {
    let threads = if cfg!(target_arch = "wasm32") {
        1
    } else {
        params.threads.clamp(1, 256)
    };
    let started =
        (budget.max_millis.is_some() || budget.hard_max_millis.is_some()).then(Instant::now);
    let soft_limit = budget.max_millis.map(Duration::from_millis);
    let hard_limit = budget.hard_max_millis.map(Duration::from_millis);
    let outcomes: Vec<Result<TreeOutcome, IsmctsRefusal>> = if threads == 1 {
        vec![search_tree(
            root,
            know,
            catalog,
            params,
            policy,
            budget.min_iterations,
            started,
            soft_limit,
            hard_limit,
        )]
    } else {
        let shares: Vec<(IsmctsParams, u64)> = (0..threads as u64)
            .map(|index| {
                let mut share = params.clone();
                share.threads = 1;
                share.iterations = params.iterations / threads as u64
                    + u64::from(index < params.iterations % threads as u64);
                share.seed = hidden::PolicyRng(
                    params.seed ^ (index + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15),
                )
                .next_u64();
                let min_share = budget.min_iterations / threads as u64
                    + u64::from(index < budget.min_iterations % threads as u64);
                (share, min_share)
            })
            .collect();
        std::thread::scope(|scope| {
            let handles: Vec<_> = shares
                .iter()
                .map(|(share, min_share)| {
                    let min_iters = *min_share;
                    scope.spawn(move || {
                        search_tree(
                            root, know, catalog, share, policy, min_iters, started, soft_limit,
                            hard_limit,
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("a search tree panicked"))
                .collect()
        })
    };
    let mut merged = RootMerge::default();
    let (mut iterations, mut transitions, mut nodes, mut receipt_nodes) = (0, 0, 0, 0);
    let mut refusals = BTreeMap::new();
    for outcome in outcomes {
        let outcome = outcome?;
        iterations += outcome.iterations;
        transitions += outcome.transitions;
        nodes += outcome.nodes;
        receipt_nodes += outcome.receipt_nodes;
        for (name, count) in outcome.refusals {
            *refusals.entry(name).or_default() += count;
        }
        for sums in outcome.root {
            merged.add(sums);
        }
    }
    let max_visits = merged.rows.iter().map(|s| s.visits).max().unwrap_or(0);
    let total_root_visits: u64 = merged.rows.iter().map(|s| s.visits).sum();
    let root_mean = if total_root_visits > 0 {
        merged.rows.iter().map(|s| s.value_sum).sum::<f64>() / total_root_visits as f64
    } else {
        0.0
    };
    let completed_q_params = match params.root_mode {
        RootSearchMode::Standard => None,
        RootSearchMode::SequentialHalving {
            c_visit, c_scale, ..
        } => Some((c_visit, c_scale, 0.0)),
        RootSearchMode::CompletedQ {
            c_visit,
            c_scale,
            q_shrink,
        } => Some((c_visit, c_scale, q_shrink.max(0.0))),
    };
    let mut scored_stats: Vec<(RootStat, f64)> = merged
        .rows
        .iter()
        .filter(|sums| sums.visits > 0)
        .map(|sums| {
            let n = sums.visits as f64;
            let mean = sums.value_sum / n;
            let variance = (sums.value_sq / n - mean * mean).max(0.0);
            let rank = completed_q_params.map_or(0.0, |(c_visit, c_scale, q_shrink)| {
                let q_eff = if q_shrink > 0.0 {
                    (sums.value_sum + q_shrink * root_mean) / (n + q_shrink)
                } else {
                    mean
                };
                sums.base_score + sigma_q(q_eff, max_visits, c_visit, c_scale)
            });
            (
                RootStat {
                    action: sums.action,
                    visits: sums.visits,
                    mean,
                    ci95: 1.96 * (variance / n).sqrt(),
                    win_rate: sums.win_sum / n,
                    mean_final_hp: sums.final_hp_sum / n,
                },
                rank,
            )
        })
        .collect();
    if completed_q_params.is_some() {
        scored_stats.sort_by(|(a, ra), (b, rb)| {
            rb.total_cmp(ra)
                .then(b.visits.cmp(&a.visits))
                .then(b.mean.total_cmp(&a.mean))
                .then_with(|| action_sort_key(&a.action).cmp(&action_sort_key(&b.action)))
        });
    } else {
        scored_stats
            .sort_by(|(a, _), (b, _)| b.visits.cmp(&a.visits).then(b.mean.total_cmp(&a.mean)));
    }
    let root_stats: Vec<RootStat> = scored_stats.into_iter().map(|(s, _)| s).collect();
    Ok(IsmctsResult {
        recommended: root_stats.first().map(|stat| stat.action),
        root: root_stats,
        iterations,
        transitions,
        nodes,
        receipt_nodes,
        refusals,
    })
}

#[allow(clippy::too_many_arguments)]
fn search_tree(
    root: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    params: &IsmctsParams,
    policy: &dyn IsmctsPolicy,
    min_iterations: u64,
    started: Option<Instant>,
    soft_limit: Option<Duration>,
    hard_limit: Option<Duration>,
) -> Result<TreeOutcome, IsmctsRefusal> {
    hidden::check_knowledge(root, know).map_err(IsmctsRefusal::Root)?;
    params.holdback.check_root(root)?;
    validate_potion_hp_costs(&params.potion_hp_costs, root)
        .map_err(IsmctsRefusal::InvalidPotionCost)?;
    let has_potion_costs = params.potion_hp_costs.iter().any(|&c| c > 0.0);
    let root_occupied_slots = if has_potion_costs {
        occupied_potion_slots(root)
    } else {
        0
    };
    let root_lizard_tail_used = root.fanouts.lizard_tail_used();
    let root_fairies = fairy_count(root);
    let mut rng = PolicyRng(params.seed ^ 0x4953_4d43_5453_0001);
    let battleworn = BattlewornObjective::of_root(root);
    let initial_enemy_hp = enemy_hp(root);
    let uses_puct = policy.uses_puct();
    let puct_c = policy.puct_c();
    let fpu_reduction = policy.fpu_reduction();
    let leaf_value_weight = policy.leaf_value_weight().clamp(0.0, 1.0);
    let leaf_value_anneal = params.leaf_value_anneal;
    let has_leaf_value =
        leaf_value_weight > 0.0 || leaf_value_anneal.is_some_and(|a| a.end_weight > 0.0);
    let hp_reward_weight = params.hp_reward_weight;
    let halving_budget = if soft_limit.is_some() {
        min_iterations.max(250).min(params.iterations)
    } else {
        params.iterations
    };
    let mut seq_halving: Option<SeqHalvingState> = None;
    let mut legal = LegalActionBuffer::new();
    let mut filtered_legal: Vec<Action> = Vec::new();
    let mut events = Vec::new();
    let mut nodes: Vec<Node> = Vec::new();
    let mut total_edges = 0usize;
    let mut index = NodeIndex::default();
    let mut refusals = BTreeMap::new();
    let mut transitions = 0u64;
    if params.information == Information::Hidden {
        hidden::check_root(root).map_err(IsmctsRefusal::Root)?;
    }
    let root_origin = hidden::has_replay_receipt(root).then_some(ROOT_RECEIPT_ORIGIN);
    let root_rep = representative(params.information, root, know, catalog, root_origin)
        .map_err(IsmctsRefusal::Root)?;
    let root_drinks = params.holdback.drinks_key(0);
    let root_hash = fast_hash(&root_rep, know, root_drinks, 0);
    let use_root_crn = params.root_crn && params.information == Information::Hidden;
    let crn_base = if use_root_crn { rng.next_u64() } else { 0 };
    // Under Root CRN (#4443), pre-initialize root node 0 directly from the
    // public observation of `root` so each iteration can select the root edge
    // FIRST and sample the shared per-visit world `W_k` (`k = edge.visits`).
    if use_root_crn && !stopped(root, 0, params.horizon) {
        match engine::legal_actions_checked(root, catalog, &mut legal) {
            Ok(raw_actions) => {
                let mut actions: Vec<Action> = if params.holdback.is_unlimited() {
                    raw_actions.to_vec()
                } else {
                    raw_actions
                        .iter()
                        .copied()
                        .filter(|a| params.holdback.allows(a, 0))
                        .collect()
                };
                if params.dedup_actions && uses_puct {
                    dedup_identical_plays(root, &mut actions);
                }
                let eval = if uses_puct && !actions.is_empty() {
                    policy.evaluate_with_holdback(
                        root,
                        know,
                        catalog,
                        &actions,
                        initial_enemy_hp,
                        params.holdback,
                        0,
                    )
                } else {
                    None
                };
                let uniform_prior = if actions.is_empty() {
                    0.0
                } else {
                    1.0 / actions.len() as f32
                };
                let edges: Vec<Edge> = match &eval {
                    Some(ev) if ev.priors.len() == actions.len() => ev
                        .priors
                        .iter()
                        .map(|&p| Edge {
                            prior: p,
                            ..Edge::default()
                        })
                        .collect(),
                    _ => actions
                        .iter()
                        .map(|_| Edge {
                            prior: uniform_prior,
                            ..Edge::default()
                        })
                        .collect(),
                };
                if uses_puct
                    && seq_halving.is_none()
                    && actions.len() >= 2
                    && actions.len() <= 64
                    && let RootSearchMode::SequentialHalving {
                        max_considered,
                        c_visit,
                        c_scale,
                        gumbel_scale,
                    } = params.root_mode
                {
                    seq_halving = Some(SeqHalvingState::init(
                        &actions,
                        &edges,
                        max_considered,
                        c_visit,
                        c_scale,
                        gumbel_scale,
                        halving_budget,
                        &mut rng,
                    ));
                }
                total_edges += edges.len();
                nodes.push(Node {
                    rep: root_rep.clone(),
                    know: know.clone(),
                    drinks_used: root_drinks,
                    cost_mask: 0,
                    edges,
                    actions,
                    visits: 0,
                    value_sum: 0.0,
                });
                index.insert(root_hash, 0);
            }
            Err(error) => {
                note(&mut refusals, format!("enumeration: {error:?}"));
            }
        }
    }
    let mut line: Vec<Action> = Vec::new();
    let mut iterations = 0;
    while iterations < params.iterations {
        if let Some(t0) = started
            && iterations > 0
        {
            let elapsed = t0.elapsed();
            if hard_limit.is_some_and(|hard| elapsed >= hard) {
                break;
            }
            if iterations >= min_iterations && soft_limit.is_some_and(|soft| elapsed >= soft) {
                break;
            }
        }
        iterations += 1;
        let mut crn_rng_slot: Option<PolicyRng> = None;
        let mut preselected_root_edge: Option<usize> = None;
        let mut world = if use_root_crn && !nodes.is_empty() {
            if let Some(e) = select_node_edge(
                &nodes[0],
                0,
                uses_puct,
                puct_c,
                fpu_reduction,
                params.exploration,
                &mut seq_halving,
                &mut rng,
            ) {
                preselected_root_edge = Some(e);
                let visit_k = nodes[0].edges[e].visits;
                let mut crn_rng = PolicyRng(
                    crn_base ^ visit_k.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15),
                );
                let w = hidden::sample_world(root, know, &mut crn_rng);
                crn_rng_slot = Some(crn_rng);
                w
            } else {
                note(&mut refusals, "every action refused".to_owned());
                continue;
            }
        } else {
            match params.information {
                Information::Hidden => hidden::sample_world(root, know, &mut rng),
                Information::Clairvoyant => root.clone(),
            }
        };
        let iter_rng: &mut PolicyRng = crn_rng_slot.as_mut().unwrap_or(&mut rng);
        // The iteration's starting world and every action applied to it, so
        // an owned rollout step can rebuild its predecessor (#3976).
        let start = world.clone();
        line.clear();
        let mut world_know = know.clone();
        let mut drinks_used = 0u32;
        let mut drinks_key = root_drinks;
        let mut drunk_root_slots = 0u64;
        let mut cost_mask = 0u64;
        let mut rep = root_rep.clone();
        let mut hash = root_hash;
        let mut origin = root_origin;
        let mut path: Vec<(usize, usize)> = Vec::new();
        let mut depth = 0usize;
        let mut aborted = false;
        let mut leaf_eval: Option<(f64, f64, f64)> = None;
        // Selection and expansion.
        loop {
            if stopped(&world, depth, params.horizon) {
                break;
            }
            let (id, fresh) =
                match index.find(&nodes, hash, &rep, &world_know, drinks_key, cost_mask) {
                    Some(id) => (id, false),
                    None => {
                        let mut actions =
                            match engine::legal_actions_checked(&world, catalog, &mut legal) {
                                Ok(actions) if params.holdback.is_unlimited() => actions.to_vec(),
                                Ok(actions) => actions
                                    .iter()
                                    .copied()
                                    .filter(|a| params.holdback.allows(a, drinks_used))
                                    .collect(),
                                Err(error) => {
                                    note(&mut refusals, format!("enumeration: {error:?}"));
                                    aborted = true;
                                    break;
                                }
                            };
                        if params.dedup_actions && uses_puct {
                            dedup_identical_plays(&world, &mut actions);
                        }
                        // Collapse forced single-action chains below the root during PUCT search:
                        // no decision is made here, so skip neural evaluation and tree-node
                        // allocation and advance directly to the next decision or terminal state.
                        if uses_puct && depth > 0 && actions.len() == 1 {
                            let action = actions[0];
                            transitions += 1;
                            let next = match engine::apply_offered_action_into(
                                &world,
                                catalog,
                                &action,
                                &mut events,
                            ) {
                                Ok(next) => next,
                                Err(error) => {
                                    note(&mut refusals, format!("transition: {error:?}"));
                                    aborted = true;
                                    break;
                                }
                            };
                            let next_know = match params.information {
                                Information::Hidden => {
                                    match hidden::observe_step(
                                        catalog,
                                        &world,
                                        &world_know,
                                        &next,
                                        &events,
                                    ) {
                                        Ok(next_know) => next_know,
                                        Err(refusal) => {
                                            note(&mut refusals, format!("{refusal:?}"));
                                            aborted = true;
                                            break;
                                        }
                                    }
                                }
                                Information::Clairvoyant => DrawKnowledge::none(),
                            };
                            origin = if params.information == Information::Hidden
                                && hidden::has_replay_receipt(&next)
                            {
                                let carried = origin.is_some()
                                    && hidden::has_replay_receipt(&world)
                                    && hidden::receipt_predecessor(&world)
                                        == hidden::receipt_predecessor(&next);
                                if carried { origin } else { None }
                            } else {
                                None
                            };
                            line.push(action);
                            if let Action::UsePotion { slot, .. } = action {
                                drinks_used = drinks_used.saturating_add(1);
                                drinks_key = params.holdback.drinks_key(drinks_used);
                                if has_potion_costs && slot < 64 {
                                    let bit = 1u64 << slot;
                                    if root_occupied_slots & bit != 0 {
                                        drunk_root_slots |= bit;
                                        cost_mask = drunk_root_slots;
                                    }
                                }
                            }
                            world = next;
                            world_know = next_know;
                            depth += 1;
                            rep = match representative(
                                params.information,
                                &world,
                                &world_know,
                                catalog,
                                origin,
                            ) {
                                Ok(rep) => rep,
                                Err(refusal) => {
                                    note(&mut refusals, format!("{refusal:?}"));
                                    aborted = true;
                                    break;
                                }
                            };
                            hash = fast_hash(&rep, &world_know, drinks_key, cost_mask);
                            continue;
                        }
                        // Safety guard against combinatorial selection OOMs: once stored tree
                        // edges exceed MAX_TREE_EDGES, stop expanding new nodes and evaluate or
                        // roll out directly from this leaf.
                        if depth > 0 && total_edges.saturating_add(actions.len()) > MAX_TREE_EDGES {
                            if uses_puct
                                && has_leaf_value
                                && !actions.is_empty()
                                && let Some(ev) = policy.evaluate_with_holdback(
                                    &world,
                                    &world_know,
                                    catalog,
                                    &actions,
                                    initial_enemy_hp,
                                    params.holdback,
                                    drinks_used,
                                )
                            {
                                let leaf_revives =
                                    revives_consumed(&world, root_lizard_tail_used, root_fairies);
                                let leaf_cost =
                                    potion_cost_for_mask(&params.potion_hp_costs, drunk_root_slots);
                                leaf_eval = adjust_leaf_eval(
                                    &ev,
                                    &world,
                                    leaf_revives,
                                    leaf_cost,
                                    hp_reward_weight,
                                );
                            }
                            break;
                        }
                        let eval = if uses_puct && !actions.is_empty() {
                            policy.evaluate_with_holdback(
                                &world,
                                &world_know,
                                catalog,
                                &actions,
                                initial_enemy_hp,
                                params.holdback,
                                drinks_used,
                            )
                        } else {
                            None
                        };
                        let uniform_prior = if actions.is_empty() {
                            0.0
                        } else {
                            1.0 / actions.len() as f32
                        };
                        let edges: Vec<Edge> = match &eval {
                            Some(ev) if ev.priors.len() == actions.len() => ev
                                .priors
                                .iter()
                                .map(|&p| Edge {
                                    prior: p,
                                    ..Edge::default()
                                })
                                .collect(),
                            _ => actions
                                .iter()
                                .map(|_| Edge {
                                    prior: uniform_prior,
                                    ..Edge::default()
                                })
                                .collect(),
                        };
                        if depth == 0
                            && uses_puct
                            && seq_halving.is_none()
                            && actions.len() >= 2
                            && actions.len() <= 64
                            && let RootSearchMode::SequentialHalving {
                                max_considered,
                                c_visit,
                                c_scale,
                                gumbel_scale,
                            } = params.root_mode
                        {
                            seq_halving = Some(SeqHalvingState::init(
                                &actions,
                                &edges,
                                max_considered,
                                c_visit,
                                c_scale,
                                gumbel_scale,
                                halving_budget,
                                iter_rng,
                            ));
                        }
                        if depth > 0
                            && has_leaf_value
                            && let Some(ev) = &eval
                        {
                            let leaf_revives =
                                revives_consumed(&world, root_lizard_tail_used, root_fairies);
                            let leaf_cost =
                                potion_cost_for_mask(&params.potion_hp_costs, drunk_root_slots);
                            leaf_eval = adjust_leaf_eval(
                                ev,
                                &world,
                                leaf_revives,
                                leaf_cost,
                                hp_reward_weight,
                            );
                        }
                        total_edges += edges.len();
                        nodes.push(Node {
                            rep: rep.clone(),
                            know: world_know.clone(),
                            drinks_used: drinks_key,
                            cost_mask,
                            edges,
                            actions,
                            visits: 0,
                            value_sum: 0.0,
                        });
                        index.insert(hash, nodes.len() - 1);
                        (nodes.len() - 1, true)
                    }
                };
            if fresh && depth > 0 {
                // One new information set per iteration: evaluate or roll out from it.
                break;
            }
            if params.information == Information::Hidden && !fresh {
                // Every world of an information set must offer the same set.
                match engine::legal_actions_checked(&world, catalog, &mut legal) {
                    Ok(actions) => {
                        let offered: &[Action] = if params.holdback.is_unlimited()
                            && !(params.dedup_actions && uses_puct)
                        {
                            actions
                        } else {
                            filtered_legal.clear();
                            if params.holdback.is_unlimited() {
                                filtered_legal.extend_from_slice(actions);
                            } else {
                                filtered_legal.extend(
                                    actions
                                        .iter()
                                        .copied()
                                        .filter(|a| params.holdback.allows(a, drinks_used)),
                                );
                            }
                            if params.dedup_actions && uses_puct {
                                dedup_identical_plays(&world, &mut filtered_legal);
                            }
                            &filtered_legal
                        };
                        if !same_action_set(offered, &nodes[id].actions) {
                            note(
                                &mut refusals,
                                format!("{:?}", HiddenRefusal::ActionSetDependsOnHiddenState),
                            );
                            aborted = true;
                            break;
                        }
                    }
                    Err(error) => {
                        note(&mut refusals, format!("enumeration: {error:?}"));
                        aborted = true;
                        break;
                    }
                }
            }
            let node = &nodes[id];
            let chosen = if depth == 0
                && let Some(e) = preselected_root_edge.take()
            {
                e
            } else if let Some(e) = select_node_edge(
                node,
                depth,
                uses_puct,
                puct_c,
                fpu_reduction,
                params.exploration,
                &mut seq_halving,
                iter_rng,
            ) {
                e
            } else {
                note(&mut refusals, "every action refused".to_owned());
                aborted = true;
                break;
            };
            let action = node.actions[chosen];
            transitions += 1;
            // Offered by this world: a fresh node enumerated it here, a hidden
            // revisit checked the world offers the node's set, and a
            // clairvoyant node is keyed by the whole state.
            let next =
                match engine::apply_offered_action_into(&world, catalog, &action, &mut events) {
                    Ok(next) => next,
                    Err(error) => {
                        note(&mut refusals, format!("transition: {error:?}"));
                        nodes[id].edges[chosen].refused = true;
                        aborted = true;
                        break;
                    }
                };
            let next_know = match params.information {
                Information::Hidden => {
                    match hidden::observe_step(catalog, &world, &world_know, &next, &events) {
                        Ok(next_know) => next_know,
                        Err(refusal) => {
                            note(&mut refusals, format!("{refusal:?}"));
                            nodes[id].edges[chosen].refused = true;
                            aborted = true;
                            break;
                        }
                    }
                }
                Information::Clairvoyant => DrawKnowledge::none(),
            };
            // A receipt carried over from the parent keeps its origin; a new
            // one was minted from the parent, whose node is the origin.
            origin = if params.information == Information::Hidden
                && hidden::has_replay_receipt(&next)
            {
                let carried = origin.is_some()
                    && hidden::has_replay_receipt(&world)
                    && hidden::receipt_predecessor(&world) == hidden::receipt_predecessor(&next);
                if carried { origin } else { Some(id) }
            } else {
                None
            };
            path.push((id, chosen));
            line.push(action);
            if let Action::UsePotion { slot, .. } = action {
                drinks_used = drinks_used.saturating_add(1);
                drinks_key = params.holdback.drinks_key(drinks_used);
                if has_potion_costs && slot < 64 {
                    let bit = 1u64 << slot;
                    if root_occupied_slots & bit != 0 {
                        drunk_root_slots |= bit;
                        cost_mask = drunk_root_slots;
                    }
                }
            }
            world = next;
            world_know = next_know;
            depth += 1;
            rep = match representative(params.information, &world, &world_know, catalog, origin) {
                Ok(rep) => rep,
                Err(refusal) => {
                    note(&mut refusals, format!("{refusal:?}"));
                    nodes[id].edges[chosen].refused = true;
                    aborted = true;
                    break;
                }
            };
            hash = fast_hash(&rep, &world_know, drinks_key, cost_mask);
        }
        // Rollout (skipped when pure leaf-value evaluation applies at a non-terminal leaf).
        let iter_leaf_weight =
            effective_leaf_weight(leaf_value_weight, leaf_value_anneal, iterations);
        let skip_rollout = leaf_eval.is_some() && iter_leaf_weight >= 1.0;
        if !aborted && !skip_rollout {
            while !stopped(&world, depth, params.horizon) {
                let actions = match engine::legal_actions_checked(&world, catalog, &mut legal) {
                    Ok(actions) if !actions.is_empty() => actions,
                    Ok(_) => break,
                    Err(error) => {
                        note(&mut refusals, format!("rollout enumeration: {error:?}"));
                        aborted = true;
                        break;
                    }
                };
                let offered: &[Action] = if params.holdback.is_unlimited() {
                    actions
                } else {
                    filtered_legal.clear();
                    filtered_legal.extend(
                        actions
                            .iter()
                            .copied()
                            .filter(|a| params.holdback.allows(a, drinks_used)),
                    );
                    if filtered_legal.is_empty() {
                        break;
                    }
                    &filtered_legal
                };
                let action =
                    policy.rollout_action(&world, catalog, offered, params.end_weight, iter_rng);
                transitions += 1;
                // Rollouts never return to a predecessor: step in place.
                let stepped = engine::apply_offered_action_owned(
                    world,
                    catalog,
                    &action,
                    &mut events,
                    || replay(&start, catalog, &line),
                );
                match stepped {
                    Ok(next) => world = next,
                    Err(error) => {
                        note(&mut refusals, format!("rollout transition: {error:?}"));
                        // The refused step consumed the world; an aborted
                        // iteration never reads it again.
                        world = start.clone();
                        aborted = true;
                        break;
                    }
                }
                if let Action::UsePotion { slot, .. } = action {
                    drinks_used = drinks_used.saturating_add(1);
                    if has_potion_costs && slot < 64 {
                        let bit = 1u64 << slot;
                        if root_occupied_slots & bit != 0 {
                            drunk_root_slots |= bit;
                        }
                    }
                }
                line.push(action);
                depth += 1;
            }
        }
        // A refused iteration scores the worst reward, as `search.rs` does:
        // it steers the tree away without claiming an outcome.
        let (value, win_val, final_hp) = if aborted {
            (-1.0, 0.0, 0.0)
        } else if skip_rollout {
            leaf_eval.expect("checked above")
        } else {
            let win = won(&world);
            let revives = revives_consumed(&world, root_lizard_tail_used, root_fairies);
            let potion_cost = potion_cost_for_mask(&params.potion_hp_costs, drunk_root_slots);
            let r_val = terminal_reward(
                &world,
                initial_enemy_hp,
                battleworn,
                revives,
                potion_cost,
                hp_reward_weight,
            );
            let r_win = if win { 1.0 } else { 0.0 };
            let r_hp = if win { f64::from(world.hp) } else { 0.0 };
            if let Some((ev_val, ev_win, ev_hp)) = leaf_eval {
                let w = iter_leaf_weight;
                (
                    w * ev_val + (1.0 - w) * r_val,
                    w * ev_win + (1.0 - w) * r_win,
                    w * ev_hp + (1.0 - w) * r_hp,
                )
            } else {
                (r_val, r_win, r_hp)
            }
        };
        for &(id, e) in &path {
            let node = &mut nodes[id];
            node.visits += 1;
            node.value_sum += value;
            let edge = &mut node.edges[e];
            edge.visits += 1;
            edge.value_sum += value;
            edge.value_sq += value * value;
            edge.win_sum += win_val;
            edge.final_hp_sum += final_hp;
        }
    }
    let root = index
        .find(&nodes, root_hash, &root_rep, know, root_drinks, 0)
        .map_or_else(Vec::new, |id| {
            let node = &nodes[id];
            node.actions
                .iter()
                .zip(&node.edges)
                .enumerate()
                .map(|(idx, (action, edge))| {
                    let base_score = if let Some(sh) = &seq_halving {
                        sh.base_scores.get(idx).copied().unwrap_or(0.0)
                    } else if matches!(params.root_mode, RootSearchMode::CompletedQ { .. }) {
                        f64::from(edge.prior.max(1e-7)).ln()
                    } else {
                        0.0
                    };
                    RootSums {
                        action: *action,
                        visits: edge.visits,
                        value_sum: edge.value_sum,
                        value_sq: edge.value_sq,
                        win_sum: edge.win_sum,
                        final_hp_sum: edge.final_hp_sum,
                        base_score,
                    }
                })
                .collect()
        });
    Ok(TreeOutcome {
        root,
        iterations,
        transitions,
        nodes: nodes.len(),
        receipt_nodes: nodes
            .iter()
            .filter(|node| {
                matches!(
                    node.rep,
                    NodeIdentity::Document(_) | NodeIdentity::Receipt { .. }
                )
            })
            .count(),
        refusals,
    })
}

#[cfg(test)]
#[path = "ismcts_witnesses.rs"]
mod witnesses;

#[cfg(test)]
mod tests {
    use super::{RootMerge, RootSums, same_action_set};
    use crate::engine::Action;
    use crate::engine::SelectionAnswer;

    /// `RootMerge` sums exactly as the pairwise scan it replaced, row for
    /// row and in the same first-seen order, over trees that list the same
    /// actions in different orders and some actions not at all.
    #[test]
    fn root_merge_matches_the_pairwise_scan() {
        let tree = |offset: u32, step: u32, n: u32| -> Vec<RootSums> {
            (0..n)
                .map(|i| {
                    let action = select((i * step + offset) % 5_000);
                    RootSums {
                        action,
                        visits: u64::from(i % 7),
                        value_sum: f64::from(i) * 0.25,
                        value_sq: f64::from(i % 11),
                        win_sum: f64::from(i % 3),
                        final_hp_sum: f64::from(i % 13),
                        base_score: 0.0,
                    }
                })
                .collect()
        };
        let trees = [tree(0, 1, 5_000), tree(17, 3, 5_000), tree(4_999, 7, 2_000)];
        let mut scan: Vec<RootSums> = Vec::new();
        let mut merge = RootMerge::default();
        for rows in &trees {
            for sums in rows {
                match scan.iter_mut().find(|row| row.action == sums.action) {
                    Some(row) => {
                        row.visits += sums.visits;
                        row.value_sum += sums.value_sum;
                        row.value_sq += sums.value_sq;
                        row.win_sum += sums.win_sum;
                        row.final_hp_sum += sums.final_hp_sum;
                    }
                    None => scan.push(sums.clone()),
                }
                merge.add(sums.clone());
            }
        }
        let key = |row: &RootSums| {
            (
                row.action,
                row.visits,
                row.value_sum.to_bits(),
                row.value_sq.to_bits(),
                row.win_sum.to_bits(),
                row.final_hp_sum.to_bits(),
            )
        };
        assert_eq!(
            merge.rows.iter().map(key).collect::<Vec<_>>(),
            scan.iter().map(key).collect::<Vec<_>>()
        );
    }

    fn select(index: u32) -> Action {
        Action::Select {
            answer: SelectionAnswer::OptionIndex(index),
        }
    }

    /// Both arms (pairwise below the cutoff, counting above it) compare
    /// multisets in any order, and the large arm stays linear: 20,000
    /// options reversed is one pass, not 400M comparisons.
    #[test]
    fn same_action_set_compares_multisets_at_every_size() {
        for n in [0_u32, 1, 5, 32, 33, 13_700, 20_000] {
            let a: Vec<Action> = (0..n).map(select).collect();
            let mut reversed = a.clone();
            reversed.reverse();
            assert!(same_action_set(&a, &a), "{n}: identical");
            assert!(same_action_set(&a, &reversed), "{n}: permuted");
            if n >= 2 {
                let mut swapped = reversed.clone();
                swapped[0] = select(n);
                assert!(!same_action_set(&a, &swapped), "{n}: one action differs");
                let mut doubled = reversed.clone();
                doubled[0] = doubled[1];
                assert!(!same_action_set(&a, &doubled), "{n}: a repeat replaces one");
                assert!(!same_action_set(&doubled, &a), "{n}: a repeat, either side");
            }
            assert!(!same_action_set(&a, &a[..a.len().saturating_sub(1)]) || n == 0);
        }
    }

    #[test]
    fn leaf_value_anneal_interpolates_and_clamps() {
        use super::{LeafValueAnneal, effective_leaf_weight};
        let a = Some(LeafValueAnneal {
            end_weight: 0.35,
            start_iter: 500,
            end_iter: 1000,
        });
        assert!((effective_leaf_weight(0.50, None, 1000) - 0.50).abs() < 1e-12);
        assert!((effective_leaf_weight(0.50, a, 1) - 0.50).abs() < 1e-12);
        assert!((effective_leaf_weight(0.50, a, 500) - 0.50).abs() < 1e-12);
        assert!((effective_leaf_weight(0.50, a, 750) - 0.425).abs() < 1e-12);
        assert!((effective_leaf_weight(0.50, a, 1000) - 0.35).abs() < 1e-12);
        assert!((effective_leaf_weight(0.50, a, 5000) - 0.35).abs() < 1e-12);
    }

    #[test]
    fn risk_adjusted_reward_preserves_ordering_and_matches_legacy_at_half() {
        use super::scaled_win_reward_from_hp;
        // At s = 0.50, matches legacy win_reward_from_hp bit-for-bit.
        for hp in [1.0, 25.0, 80.0] {
            assert_eq!(
                scaled_win_reward_from_hp(hp, 80, 0, 0.5).to_bits(),
                crate::search::win_reward_from_hp(hp, 80, 0).to_bits()
            );
        }
        // At s = 0.20, clean wins live in (0.80, 1.00], strictly above revive wins and losses.
        let low_hp_win = scaled_win_reward_from_hp(4.0, 80, 0, 0.20);
        let full_hp_win = scaled_win_reward_from_hp(80.0, 80, 0, 0.20);
        let revive_win = scaled_win_reward_from_hp(40.0, 80, 1, 0.20);
        assert!(low_hp_win > 0.80 && low_hp_win < full_hp_win && full_hp_win <= 1.0);
        assert!(revive_win < 0.0 && revive_win > -0.5);
        // A 100% win at 5% HP beats an 80% win at 100% HP + 20% loss at 10% enemy HP.
        let risky_ev = 0.80 * full_hp_win + 0.20 * (-0.80 - 0.20 * 0.10);
        assert!(low_hp_win > risky_ev);
    }

    #[test]
    fn sequential_halving_and_anneal_are_hidden_info_invariant() {
        use super::{
            Information, IsmctsParams, LeafValueAnneal, RootSearchMode, search_with_policy,
        };
        use crate::boundary::HotBoundary;
        use crate::canonical::CanonicalStateV2;
        use crate::engine;
        use crate::hidden::{DrawKnowledge, STREAMS};
        use crate::hot::PileId;
        use crate::ismcts_policy::HeuristicPolicy;
        use std::path::Path;

        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../v0.111.0/eval/fights/f156e43104f3752c/entry.canonical.json");
        let mut doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        doc["game_build"] = serde_json::json!("v0.113.1");
        let canonical: CanonicalStateV2 = serde_json::from_value(doc).unwrap();
        let catalog = HotBoundary::catalog_from_canonical(&canonical).unwrap();
        let root = HotBoundary::from_canonical(&canonical, &catalog).unwrap();
        engine::admit(&canonical, &root, &catalog).unwrap();

        // Scramble hidden draw order and every RNG stream word.
        let mut scrambled = root.clone();
        scrambled.piles.get_mut(PileId::Draw).make_mut().reverse();
        for &stream in &STREAMS {
            let mut st = scrambled.rng.get(stream);
            st.words[0] = st.words[0].wrapping_add(0xDEAD_BEEF);
            st.words[1] = st.words[1].wrapping_add(0xCAFE_BABE);
            scrambled.rng.set(stream, st);
        }

        let policy = HeuristicPolicy::puct();
        for (mode, anneal, hp_w) in [
            (
                RootSearchMode::SequentialHalving {
                    max_considered: 8,
                    c_visit: 50.0,
                    c_scale: 0.5,
                    gumbel_scale: 0.0,
                },
                None,
                0.5,
            ),
            (
                RootSearchMode::SequentialHalving {
                    max_considered: 8,
                    c_visit: 50.0,
                    c_scale: 0.5,
                    gumbel_scale: 1.0,
                },
                Some(LeafValueAnneal {
                    end_weight: 0.35,
                    start_iter: 40,
                    end_iter: 100,
                }),
                0.20,
            ),
            (
                RootSearchMode::CompletedQ {
                    c_visit: 50.0,
                    c_scale: 0.5,
                    q_shrink: 8.0,
                },
                None,
                0.25,
            ),
        ] {
            let mut params = IsmctsParams::new(Information::Hidden, 120, 4431);
            params.root_mode = mode;
            params.leaf_value_anneal = anneal;
            params.hp_reward_weight = hp_w;
            let r1 = search_with_policy(
                &root,
                &DrawKnowledge::none(),
                &catalog,
                &params,
                &policy,
                None,
            )
            .unwrap();
            let r2 = search_with_policy(
                &scrambled,
                &DrawKnowledge::none(),
                &catalog,
                &params,
                &policy,
                None,
            )
            .unwrap();
            assert_eq!(r1.recommended, r2.recommended, "mode={mode:?}");
            assert_eq!(r1.root.len(), r2.root.len(), "mode={mode:?}");
            for (a, b) in r1.root.iter().zip(r2.root.iter()) {
                assert_eq!(a.action, b.action);
                assert_eq!(a.visits, b.visits);
                assert_eq!(a.mean.to_bits(), b.mean.to_bits());
            }
        }
    }

    #[test]
    fn root_crn_and_dedup_actions_are_hidden_info_invariant() {
        use super::{Information, IsmctsParams, RootSearchMode, search_with_policy};
        use crate::boundary::HotBoundary;
        use crate::canonical::CanonicalStateV2;
        use crate::engine;
        use crate::hidden::{DrawKnowledge, STREAMS};
        use crate::hot::PileId;
        use crate::ismcts_policy::HeuristicPolicy;
        use std::path::Path;

        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../v0.111.0/eval/fights/f156e43104f3752c/entry.canonical.json");
        let mut doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        doc["game_build"] = serde_json::json!("v0.113.1");
        let canonical: CanonicalStateV2 = serde_json::from_value(doc).unwrap();
        let catalog = HotBoundary::catalog_from_canonical(&canonical).unwrap();
        let root = HotBoundary::from_canonical(&canonical, &catalog).unwrap();
        engine::admit(&canonical, &root, &catalog).unwrap();

        let mut scrambled = root.clone();
        scrambled.piles.get_mut(PileId::Draw).make_mut().reverse();
        for &stream in &STREAMS {
            let mut st = scrambled.rng.get(stream);
            st.words[0] = st.words[0].wrapping_add(0x1357_9BDF);
            st.words[1] = st.words[1].wrapping_add(0x2468_ACE0);
            scrambled.rng.set(stream, st);
        }

        let policy = HeuristicPolicy::puct();
        for (root_crn, dedup_actions, mode) in [
            (true, false, RootSearchMode::Standard),
            (
                true,
                true,
                RootSearchMode::CompletedQ {
                    c_visit: 50.0,
                    c_scale: 0.25,
                    q_shrink: 8.0,
                },
            ),
            (false, true, RootSearchMode::Standard),
        ] {
            let mut params = IsmctsParams::new(Information::Hidden, 120, 4443);
            params.root_crn = root_crn;
            params.dedup_actions = dedup_actions;
            params.root_mode = mode;
            let r1 = search_with_policy(
                &root,
                &DrawKnowledge::none(),
                &catalog,
                &params,
                &policy,
                None,
            )
            .unwrap();
            let r2 = search_with_policy(
                &scrambled,
                &DrawKnowledge::none(),
                &catalog,
                &params,
                &policy,
                None,
            )
            .unwrap();
            assert_eq!(r1.recommended, r2.recommended);
            assert_eq!(r1.root.len(), r2.root.len());
            for (a, b) in r1.root.iter().zip(r2.root.iter()) {
                assert_eq!(a.action, b.action);
                assert_eq!(a.visits, b.visits);
                assert_eq!(a.mean.to_bits(), b.mean.to_bits());
            }
        }
    }

    #[test]
    fn dedup_identical_plays_collapses_non_adjacent_hand_copies() {
        use super::dedup_identical_plays;
        use crate::boundary::HotBoundary;
        use crate::canonical::CanonicalStateV2;
        use crate::engine::{self, Action};
        use crate::hot::PileId;
        use std::path::Path;

        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../v0.111.0/eval/fights/f156e43104f3752c/entry.canonical.json");
        let mut doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        doc["game_build"] = serde_json::json!("v0.113.1");
        let canonical: CanonicalStateV2 = serde_json::from_value(doc).unwrap();
        let catalog = HotBoundary::catalog_from_canonical(&canonical).unwrap();
        let mut state = HotBoundary::from_canonical(&canonical, &catalog).unwrap();
        state.exact_piles = true;
        // Reorder hand so two identical cards are separated by a distinct card.
        let hand = state.piles.get_mut(PileId::Hand).make_mut();
        if let Some((i, j)) = (0..hand.len()).find_map(|a| {
            (a + 1..hand.len())
                .find(|&b| hand[a].atom == hand[b].atom && hand[a].flags == hand[b].flags)
                .map(|b| (a, b))
        }) && let Some(other) = (0..hand.len()).find(|&k| hand[k].atom != hand[i].atom)
        {
            let c1 = hand[i];
            let c2 = hand[j];
            let co = hand[other];
            hand.clear();
            hand.push(c1);
            hand.push(co);
            hand.push(c2);
            let mut raw = engine::legal_actions(&state, &catalog);
            let play_before = raw
                .iter()
                .filter(
                    |a| matches!(a, Action::Play { uid, .. } if *uid == c1.uid || *uid == c2.uid),
                )
                .count();
            assert!(
                play_before >= 2,
                "exact_piles keeps non-adjacent identical hand cards distinct (got {play_before})"
            );
            dedup_identical_plays(&state, &mut raw);
            let play_after = raw
                .iter()
                .filter(
                    |a| matches!(a, Action::Play { uid, .. } if *uid == c1.uid || *uid == c2.uid),
                )
                .count();
            assert_eq!(play_after, play_before / 2);
        }
    }
}

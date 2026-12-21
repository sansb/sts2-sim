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
    battleworn_reward_from_hp, fairy_count, lifecycle_enemy_hp, occupied_potion_slots,
    potion_cost_for_mask, revives_consumed, reward, stopped, validate_potion_hp_costs,
    win_reward_from_hp, won,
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
    /// Optional per-relic HP-equivalent terminal bonuses indexed by post-combat
    /// counter value `(relic_id, bonus_by_counter)`: on a won combat, adds
    /// `bonus_by_counter[counter]` HP to effective ending HP before
    /// `terminal_reward` (same HP-equivalent unit as `potion_hp_costs`).
    /// Empty by default -> bit-identical to legacy ISMCTS.
    pub relic_counter_exit_bonuses: Vec<(String, Vec<f32>)>,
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
    /// Conservative hidden-info-invariant lethal-this-turn detection at root
    /// (#4539): runs a strictly bounded, draw-untouched, RNG-untouched,
    /// potion-free DFS over visible hand plays; short-circuits only when a
    /// clean zero-damage (`final_hp >= root.hp`, zero revives) lethal exists,
    /// assigning identical optimal mean to every root action achieving that HP.
    pub detect_lethal: bool,
    /// Engine-proven move-order dominance pruning on fresh depth-1 tree nodes
    /// (#4539): prunes a `Play` child `b` after root `Play` `a` only when
    /// `S0 -> b -> a` strictly dominates `S0 -> a -> b` with untouched `Draw`
    /// and `rng` and every non-monotone enemy/player trigger guarded out.
    pub prune_dominated_order: bool,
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
            relic_counter_exit_bonuses: Vec::new(),
            root_mode: RootSearchMode::Standard,
            leaf_value_anneal: None,
            hp_reward_weight: 0.5,
            root_crn: false,
            dedup_actions: false,
            detect_lethal: false,
            prune_dominated_order: false,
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
    #[cfg(not(target_arch = "wasm32"))]
    in_flight: u32,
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
    #[cfg(not(target_arch = "wasm32"))]
    in_flight: u32,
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
        let s = hp_reward_weight.clamp(0.0, 0.90);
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
/// `s = hp_reward_weight` in `[0.0, 0.90]` (`s = 0.5` matches `win_reward_from_hp`).
/// For `s > 0.5`, revive-burning wins are scaled into `(-(1 - s) + m, -m]`
/// so `clean win > revive win(1) > revive win(2) > ... > loss` holds strictly.
fn scaled_win_reward_from_hp(effective_hp: f64, max_hp: i32, revives: u32, s: f64) -> f64 {
    if (s - 0.5).abs() < 1e-12 {
        return win_reward_from_hp(effective_hp, max_hp, revives);
    }
    let denom = f64::from(max_hp.max(1));
    let frac = effective_hp / denom;
    if revives > 0 {
        if s <= 0.5 {
            return win_reward_from_hp(effective_hp, max_hp, revives);
        }
        let win_base = 1.0 - s;
        let margin = 0.1 * win_base;
        let band_low = -win_base + margin;
        let band_span = win_base - 2.0 * margin;
        let shift = revives.min(20);
        let width = band_span / f64::from(1u32 << shift);
        let bottom = band_low + width;
        let sub = if frac >= 0.0 {
            0.1 + 0.9 * frac.min(1.0)
        } else {
            0.1 / (1.0 - frac)
        };
        return bottom + width * sub;
    }
    let linear = (1.0 - s) + s * frac;
    if linear >= 0.05 {
        linear.min(1.0)
    } else {
        let excess = 0.05 - linear;
        0.05 / (1.0 + excess * 2.0)
    }
}

/// Sum macro-derived HP-equivalent terminal bonuses for persistent counter relics
/// on a won combat state (`0.0` when `bonuses` is empty).
#[inline]
fn relic_counter_exit_hp_bonus(world: &HotState, bonuses: &[(String, Vec<f32>)]) -> f64 {
    if bonuses.is_empty() {
        return 0.0;
    }
    let mut total = 0.0f64;
    for (relic_id, table) in bonuses {
        if let Some(val) = world.persistent_relic_counter(relic_id)
            && val >= 0
            && let Some(&hp_bonus) = table.get(val as usize)
            && hp_bonus.is_finite()
        {
            total += f64::from(hp_bonus);
        }
    }
    total
}

/// Terminal playout reward for ISMCTS incorporating one-time revive consumption
/// penalties (#4411), per-slot root-potion HP costs (#4412), and optional
/// risk-adjusted `hp_reward_weight` (#4431, widened for room-tier shaping #4539).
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
        let s = hp_reward_weight.clamp(0.0, 0.90);
        if won(world) {
            scaled_win_reward_from_hp(f64::from(world.hp) - potion_cost, world.max_hp, revives, s)
        } else {
            let e_frac = (f64::from(lifecycle_enemy_hp(world))
                / f64::from(initial_enemy_hp.max(1)))
            .clamp(0.0, 1.0);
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

    #[cfg(not(target_arch = "wasm32"))]
    fn select_edge_batched(&mut self, node: &Node) -> Option<usize> {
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
        // Only advance a halving round once true completed visits (never virtual
        // losses) reach `round_target_visits` so eliminations use backed-up Q.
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
        // Spread in-flight batch descents across active candidates using
        // `visits + in_flight` (identical to `visits` when `in_flight == 0`).
        self.active.iter().copied().min_by(|&a, &b| {
            let va = node.edges[a].visits + u64::from(node.edges[a].in_flight);
            let vb = node.edges[b].visits + u64::from(node.edges[b].in_flight);
            va.cmp(&vb)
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

/// Observable position of `uid` within `DrawKnowledge`, or `None` when the card
/// lies in the unknown draw segment (or outside `PileId::Draw`).
#[inline]
fn known_draw_pos(know: &DrawKnowledge, pile: crate::hot::PileId, uid: u32) -> Option<(u8, u16)> {
    if pile != crate::hot::PileId::Draw || know.is_empty() {
        return None;
    }
    if let Some(pos) = know.top.iter().position(|&u| u == uid) {
        return Some((0, pos as u16));
    }
    if let Some(pos) = know.bottom.iter().position(|&u| u == uid) {
        return Some((1, pos as u16));
    }
    None
}

/// Collapse observationally equivalent `Action::Select { OptionIndex(_) }`
/// choices during PUCT ISMCTS search (e.g. `Charge!!`'s `P(n, 2)` ordered
/// pairs and duplicate basic copies, `Guards`'s duplicate subsets, `Seance`).
///
/// Preserves canonical first-seen order and never reads hidden draw-pile order:
/// every selected card is keyed solely by `(atom, flags, card_state,
/// known_draw_pos)`. Because `sorted_exact_candidates` is stable-sorted by
/// complete payload and `know.top` / `know.bottom` bracket the unknown segment,
/// the deduplicated action set is bit-exact invariant across every permutation
/// of the unknown draw segment.
fn dedup_equivalent_selections(
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    actions: &mut Vec<Action>,
) {
    if state.pending.is_none() || actions.len() <= 1 || actions.len() > 2_048 {
        return;
    }
    if !matches!(
        actions[0],
        Action::Select {
            answer: engine::SelectionAnswer::OptionIndex(_)
        }
    ) {
        return;
    }
    #[derive(Clone, PartialEq, Eq, Hash)]
    struct CardKey<'a> {
        atom: u16,
        flags: u16,
        known_pos: Option<(u8, u16)>,
        inst: Option<&'a crate::hot::CardInstanceState>,
    }

    let mut cache = engine::SelectionPolicyCache::default();
    let mut seen: std::collections::HashSet<Vec<CardKey<'_>>> =
        std::collections::HashSet::with_capacity(actions.len().min(128));
    let mut keep_len = 0usize;
    let mut key_buf: Vec<CardKey<'_>> = Vec::with_capacity(engine::MAX_POLICY_SELECT_CARDS);

    for i in 0..actions.len() {
        let act = actions[i];
        let keep = if let Action::Select { answer } = act
            && let Some(opt) =
                engine::selection_policy_cards_cached(state, catalog, answer, &mut cache)
            && opt.total_len == opt.len
        {
            key_buf.clear();
            for card in opt.as_slice() {
                key_buf.push(CardKey {
                    atom: card.atom,
                    flags: card.flags,
                    known_pos: known_draw_pos(know, opt.pile, card.uid),
                    inst: state.card_states.get_ref(card.uid),
                });
            }
            if opt.order_insensitive && key_buf.len() > 1 {
                key_buf.sort_unstable_by_key(|k| {
                    let inst_hash = k.inst.map_or(0u64, |st| {
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        st.hash(&mut h);
                        h.finish()
                    });
                    (k.atom, k.flags, k.known_pos, inst_hash)
                });
            }
            if seen.contains(&key_buf) {
                false
            } else {
                seen.insert(key_buf.clone());
                true
            }
        } else {
            true
        };
        if keep {
            actions[keep_len] = act;
            keep_len += 1;
        }
    }
    actions.truncate(keep_len);
}

/// Raw neural output for one evaluated [`crate::entity_policy::EntityObs`] leaf
/// returned by [`BatchedLeafPolicy::evaluate_batch`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct LeafEval {
    /// Expected `search::reward` estimate in `[-1, 1]`.
    pub value: f64,
    /// Win probability estimate in `[0, 1]`.
    pub win_prob: f64,
    /// Expected final HP fraction (relative to `max_hp`) in `[0, 1]`.
    pub final_hp_frac: f64,
    /// Raw policy logits for legal actions `0..n_act` (`<= MAX_ACTIONS`).
    pub logits: Vec<f64>,
}

/// Configuration for within-tree virtual-loss batched leaf evaluation
/// ([`search_with_batched_policy`]).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatchSearchConfig {
    /// Maximum number of leaves descended per batch (`>= 1`).
    /// `leaf_batch_size == 1` is bit-exact with [`search_with_policy_budget`].
    pub leaf_batch_size: usize,
    /// Virtual loss penalty (`>= 0.0`, default `1.0`) applied to in-flight
    /// nodes/edges during batch descent (`eff_visits = visits + in_flight`,
    /// `eff_value_sum = value_sum - virtual_loss * in_flight`), cleanly removed
    /// via exact integer decrement before true backup.
    pub virtual_loss: f64,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for BatchSearchConfig {
    fn default() -> Self {
        Self {
            leaf_batch_size: 16,
            virtual_loss: 1.0,
        }
    }
}

/// Extension of [`IsmctsPolicy`] for batched [`crate::entity_policy::EntityObs`]
/// leaf evaluation (e.g., over zero-copy IPC to a PyTorch CUDA or MLX GPU server).
#[cfg(not(target_arch = "wasm32"))]
pub trait BatchedLeafPolicy: IsmctsPolicy {
    /// Encode a single pending tree leaf into a strictly observable
    /// [`crate::entity_policy::EntityObs`] (`21,876` B).
    #[allow(clippy::too_many_arguments)]
    fn encode_leaf(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        drinks_used: u32,
    ) -> crate::entity_policy::EntityObs;

    /// Evaluate a batch of encoded leaves in one call. Returned vector must have
    /// the exact same length and order as `leaves`.
    fn evaluate_batch(&self, leaves: &[crate::entity_policy::EntityObs]) -> Vec<LeafEval>;

    /// Convert one raw [`LeafEval`] + legal `actions` into a [`crate::ismcts_policy::NodeEvaluation`]
    /// (applying canonical-order softmax at `prior_temp` and `value_scale`).
    fn leaf_to_node_eval(
        &self,
        actions: &[Action],
        leaf: &LeafEval,
    ) -> crate::ismcts_policy::NodeEvaluation;
}

/// Select the next edge at `node` accounting for in-flight virtual losses.
/// Bit-exact with [`select_node_edge`] whenever `node.in_flight == 0` and every
/// `edge.in_flight == 0`.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn select_node_edge_batched(
    node: &Node,
    depth: usize,
    uses_puct: bool,
    puct_c: f64,
    fpu_reduction: f64,
    exploration: f64,
    virtual_loss: f64,
    seq_halving: &mut Option<SeqHalvingState>,
    rng: &mut PolicyRng,
) -> Option<usize> {
    if depth == 0
        && let Some(e) = seq_halving
            .as_mut()
            .and_then(|sh| sh.select_edge_batched(node))
    {
        return Some(e);
    }
    if uses_puct {
        let eff_node_visits = node.visits + u64::from(node.in_flight);
        let eff_node_val_sum = if node.in_flight == 0 {
            node.value_sum
        } else {
            node.value_sum - virtual_loss * f64::from(node.in_flight)
        };
        let parent_q = if eff_node_visits > 0 {
            eff_node_val_sum / eff_node_visits as f64
        } else {
            0.0
        };
        let fpu = if depth == 0 {
            parent_q
        } else {
            (parent_q - fpu_reduction).max(-1.0)
        };
        let sqrt_n = (eff_node_visits.max(1) as f64).sqrt();
        let mut best_edge: Option<(usize, f64)> = None;
        for (e, edge) in node.edges.iter().enumerate() {
            if edge.refused {
                continue;
            }
            let eff_visits = edge.visits + u64::from(edge.in_flight);
            let q = if eff_visits > 0 {
                let eff_val_sum = if edge.in_flight == 0 {
                    edge.value_sum
                } else {
                    edge.value_sum - virtual_loss * f64::from(edge.in_flight)
                };
                eff_val_sum / eff_visits as f64
            } else {
                fpu
            };
            let score = q + puct_c * f64::from(edge.prior) * sqrt_n / (1.0 + eff_visits as f64);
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
        select_node_edge(
            node,
            depth,
            false,
            puct_c,
            fpu_reduction,
            exploration,
            seq_halving,
            rng,
        )
    }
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
    // Under hidden-information search, `hidden::sample_world` resamples
    // `RngStream::Generation` to fresh words on every iteration. If the
    // caller's catalog interned only a root-seeded prefix for a live-stream
    // generator (`WhiteNoise`, `Distraction`, `InfernalBlade`, `Abundance`,
    // `JackOfAllTrades`, `BundleOfJoy`, pending `Discovery` replay), widen
    // `(root, catalog)` once to complete closures so resampled plays never
    // refuse with `UnknownMintIdentity`. `Action` values carry no `CardAtom`
    // indices, so the returned ranked actions apply directly to the caller's
    // state and catalog.
    let widened: Option<(HotState, Catalog)> = if params.information == Information::Hidden
        && catalog.has_seeded_generation_preview()
    {
        crate::boundary::HotBoundary::try_to_canonical(root, catalog)
            .ok()
            .and_then(|doc| {
                let wide_cat =
                    crate::boundary::HotBoundary::catalog_from_canonical_for_hidden(&doc).ok()?;
                let wide_root =
                    crate::boundary::HotBoundary::from_canonical(&doc, &wide_cat).ok()?;
                Some((wide_root, wide_cat))
            })
    } else {
        None
    };
    let (root, catalog) = match &widened {
        Some((wide_root, wide_cat)) => (wide_root, wide_cat),
        None => (root, catalog),
    };
    if params.detect_lethal
        && params.relic_counter_exit_bonuses.is_empty()
        && let Some(lethal) = detect_conservative_lethal(root, know, catalog, params)?
    {
        return Ok(lethal);
    }
    policy.on_search_start_with_costs(&params.potion_hp_costs);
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
    finalize_search_outcomes(outcomes, params)
}

/// Run one search using within-tree virtual-loss batching over a
/// [`BatchedLeafPolicy`] (e.g., GPU-batched `ETW2` inference).
///
/// Descends up to `batch_cfg.leaf_batch_size` leaves per batch while applying
/// virtual loss along in-flight paths, calls `policy.evaluate_batch` once per
/// batch, removes all virtual losses cleanly, and backpropagates true
/// `(priors, value)` results.
///
/// # Exactness invariant
///
/// With `batch_cfg.leaf_batch_size == 1`, this produces bit-exact identical
/// results to [`search_with_policy_budget`] for the same policy and seed.
///
/// # Errors
///
/// [`IsmctsRefusal::Root`] when `know` does not describe `root`.
#[cfg(not(target_arch = "wasm32"))]
pub fn search_with_batched_policy(
    root: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    params: &IsmctsParams,
    policy: &dyn BatchedLeafPolicy,
    budget: SearchBudget,
    batch_cfg: BatchSearchConfig,
) -> Result<IsmctsResult, IsmctsRefusal> {
    let widened: Option<(HotState, Catalog)> = if params.information == Information::Hidden
        && catalog.has_seeded_generation_preview()
    {
        crate::boundary::HotBoundary::try_to_canonical(root, catalog)
            .ok()
            .and_then(|doc| {
                let wide_cat =
                    crate::boundary::HotBoundary::catalog_from_canonical_for_hidden(&doc).ok()?;
                let wide_root =
                    crate::boundary::HotBoundary::from_canonical(&doc, &wide_cat).ok()?;
                Some((wide_root, wide_cat))
            })
    } else {
        None
    };
    let (root, catalog) = match &widened {
        Some((wide_root, wide_cat)) => (wide_root, wide_cat),
        None => (root, catalog),
    };
    if params.detect_lethal
        && params.relic_counter_exit_bonuses.is_empty()
        && let Some(lethal) = detect_conservative_lethal(root, know, catalog, params)?
    {
        return Ok(lethal);
    }
    policy.on_search_start_with_costs(&params.potion_hp_costs);
    let threads = params.threads.clamp(1, 256);
    let started =
        (budget.max_millis.is_some() || budget.hard_max_millis.is_some()).then(Instant::now);
    let soft_limit = budget.max_millis.map(Duration::from_millis);
    let hard_limit = budget.hard_max_millis.map(Duration::from_millis);
    let batch_cfg = BatchSearchConfig {
        leaf_batch_size: batch_cfg.leaf_batch_size.max(1),
        virtual_loss: batch_cfg.virtual_loss.max(0.0),
    };
    let outcomes: Vec<Result<TreeOutcome, IsmctsRefusal>> = if threads == 1 {
        vec![search_tree_batched(
            root,
            know,
            catalog,
            params,
            policy,
            budget.min_iterations,
            started,
            soft_limit,
            hard_limit,
            batch_cfg,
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
                        search_tree_batched(
                            root, know, catalog, share, policy, min_iters, started, soft_limit,
                            hard_limit, batch_cfg,
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("a batched search tree panicked"))
                .collect()
        })
    };
    finalize_search_outcomes(outcomes, params)
}

fn finalize_search_outcomes(
    outcomes: Vec<Result<TreeOutcome, IsmctsRefusal>>,
    params: &IsmctsParams,
) -> Result<IsmctsResult, IsmctsRefusal> {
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
    let know_owned;
    let know = if params.information == Information::Hidden {
        know_owned =
            hidden::observe_pending_reveal(catalog, root, know).map_err(IsmctsRefusal::Root)?;
        &know_owned
    } else {
        know
    };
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
    let initial_enemy_hp = lifecycle_enemy_hp(root);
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
                    dedup_equivalent_selections(root, know, catalog, &mut actions);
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
                    #[cfg(not(target_arch = "wasm32"))]
                    in_flight: 0,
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
        let start_rng_state: Option<u64>;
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
                start_rng_state = Some(crn_rng.0);
                let w = hidden::sample_world(root, know, &mut crn_rng);
                crn_rng_slot = Some(crn_rng);
                w
            } else {
                note(&mut refusals, "every action refused".to_owned());
                continue;
            }
        } else {
            match params.information {
                Information::Hidden => {
                    start_rng_state = Some(rng.0);
                    hidden::sample_world(root, know, &mut rng)
                }
                Information::Clairvoyant => {
                    start_rng_state = None;
                    root.clone()
                }
            }
        };
        let iter_rng: &mut PolicyRng = crn_rng_slot.as_mut().unwrap_or(&mut rng);
        // Never hold a live `start = world.clone()` across the rollout (#4539):
        // keeping it alive pinned every COW `Arc` refcount >= 2 and defeated
        // in-place `apply_offered_action_owned` mutation. On the rare fallback
        // where an owned rollout step needs its predecessor, `start_rng_state`
        // reconstructs the bit-identical starting world deterministically.
        line.clear();
        let mut world_know = know.clone();
        let mut drinks_used = 0u32;
        let mut drinks_key = root_drinks;
        let mut drunk_root_slots = 0u64;
        let mut cost_mask = 0u64;
        let mut rep = Some(root_rep.clone());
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
            let (id, fresh) = match index.find(
                &nodes,
                hash,
                rep.as_ref().expect("tree loop holds rep"),
                &world_know,
                drinks_key,
                cost_mask,
            ) {
                Some(id) => (id, false),
                None => {
                    let skip_potions = params
                        .holdback
                        .max_drinks
                        .is_some_and(|max| drinks_used >= max);
                    legal.set_skip_potions(skip_potions);
                    let mut actions =
                        match engine::legal_actions_checked(&world, catalog, &mut legal) {
                            Ok(actions) if params.holdback.is_unlimited() || skip_potions => {
                                actions.to_vec()
                            }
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
                    if uses_puct && (depth > 0 || params.dedup_actions) {
                        dedup_equivalent_selections(&world, &world_know, catalog, &mut actions);
                    }
                    // Collapse forced single-action chains below the root during PUCT search:
                    // no decision is made here, so skip neural evaluation and tree-node
                    // allocation and advance directly to the next decision or terminal state.
                    if uses_puct && depth > 0 && actions.len() == 1 {
                        let action = actions[0];
                        transitions += 1;
                        // Release `rep` before stepping so `world` keeps COW
                        // refcount 1 on all non-Draw piles (#4539).
                        drop(rep.take());
                        let is_hidden = params.information == Information::Hidden;
                        let pre_draw =
                            is_hidden.then(|| world.piles.get(crate::hot::PileId::Draw).clone());
                        let pre_rng_counter = if is_hidden {
                            world.rng.get(crate::hot::RngStream::Rng).counter
                        } else {
                            0
                        };
                        let pre_receipt_pred = if is_hidden && origin.is_some() {
                            hidden::receipt_predecessor(&world)
                        } else {
                            None
                        };
                        let next = match engine::apply_offered_action_owned(
                            world,
                            catalog,
                            &action,
                            &mut events,
                            || {
                                let rebuilt_start = match start_rng_state {
                                    Some(seed) => {
                                        hidden::sample_world(root, know, &mut PolicyRng(seed))
                                    }
                                    None => root.clone(),
                                };
                                replay(&rebuilt_start, catalog, &line)
                            },
                        ) {
                            Ok(next) => next,
                            Err(error) => {
                                note(&mut refusals, format!("transition: {error:?}"));
                                world = root.clone();
                                aborted = true;
                                break;
                            }
                        };
                        let next_know = match params.information {
                            Information::Hidden => {
                                match hidden::observe_step_from_draw(
                                    catalog,
                                    pre_draw.as_ref().expect("hidden captures pre_draw"),
                                    pre_rng_counter,
                                    &world_know,
                                    &next,
                                    &events,
                                ) {
                                    Ok(next_know) => next_know,
                                    Err(refusal) => {
                                        note(&mut refusals, format!("{refusal:?}"));
                                        world = root.clone();
                                        aborted = true;
                                        break;
                                    }
                                }
                            }
                            Information::Clairvoyant => DrawKnowledge::none(),
                        };
                        origin = if is_hidden && hidden::has_replay_receipt(&next) {
                            let carried = pre_receipt_pred.is_some()
                                && pre_receipt_pred == hidden::receipt_predecessor(&next);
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
                        let next_rep = match representative(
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
                        hash = fast_hash(&next_rep, &world_know, drinks_key, cost_mask);
                        rep = Some(next_rep);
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
                    let mut edges: Vec<Edge> = match &eval {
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
                    if params.prune_dominated_order
                        && depth == 1
                        && path.len() == 1
                        && line.len() == 1
                        && root.pending.is_none()
                        && world.pending.is_none()
                        && matches!(line[0], Action::Play { .. })
                        && edges.len() > 1
                    {
                        let root_node_id = path[0].0;
                        let first_action = line[0];
                        let s0 = match start_rng_state {
                            Some(seed) => hidden::sample_world(root, know, &mut PolicyRng(seed)),
                            None => root.clone(),
                        };
                        prune_dominated_child_edges(
                            &s0,
                            &world,
                            first_action,
                            &nodes[root_node_id].actions,
                            &actions,
                            &mut edges,
                            catalog,
                            &mut events,
                            &mut transitions,
                        );
                    }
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
                        leaf_eval =
                            adjust_leaf_eval(ev, &world, leaf_revives, leaf_cost, hp_reward_weight);
                    }
                    total_edges += edges.len();
                    nodes.push(Node {
                        rep: rep.take().expect("tree loop holds rep"),
                        know: world_know.clone(),
                        drinks_used: drinks_key,
                        cost_mask,
                        edges,
                        actions,
                        visits: 0,
                        value_sum: 0.0,
                        #[cfg(not(target_arch = "wasm32"))]
                        in_flight: 0,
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
                let skip_potions = params
                    .holdback
                    .max_drinks
                    .is_some_and(|max| drinks_used >= max);
                legal.set_skip_potions(skip_potions);
                match engine::legal_actions_checked(&world, catalog, &mut legal) {
                    Ok(actions) => {
                        let dedup_sel = uses_puct && (depth > 0 || params.dedup_actions);
                        let offered: &[Action] = if (params.holdback.is_unlimited() || skip_potions)
                            && !(params.dedup_actions && uses_puct)
                            && !dedup_sel
                        {
                            actions
                        } else {
                            filtered_legal.clear();
                            if params.holdback.is_unlimited() || skip_potions {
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
                            if dedup_sel {
                                dedup_equivalent_selections(
                                    &world,
                                    &world_know,
                                    catalog,
                                    &mut filtered_legal,
                                );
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
            // clairvoyant node is keyed by the whole state. Release `rep` first
            // so `world` mutates in place on non-Draw COW fields (#4539).
            drop(rep.take());
            let is_hidden = params.information == Information::Hidden;
            let pre_draw = is_hidden.then(|| world.piles.get(crate::hot::PileId::Draw).clone());
            let pre_rng_counter = if is_hidden {
                world.rng.get(crate::hot::RngStream::Rng).counter
            } else {
                0
            };
            let pre_receipt_pred = if is_hidden && origin.is_some() {
                hidden::receipt_predecessor(&world)
            } else {
                None
            };
            let next = match engine::apply_offered_action_owned(
                world,
                catalog,
                &action,
                &mut events,
                || {
                    let rebuilt_start = match start_rng_state {
                        Some(seed) => hidden::sample_world(root, know, &mut PolicyRng(seed)),
                        None => root.clone(),
                    };
                    replay(&rebuilt_start, catalog, &line)
                },
            ) {
                Ok(next) => next,
                Err(error) => {
                    note(&mut refusals, format!("transition: {error:?}"));
                    nodes[id].edges[chosen].refused = true;
                    world = root.clone();
                    aborted = true;
                    break;
                }
            };
            let next_know = match params.information {
                Information::Hidden => {
                    match hidden::observe_step_from_draw(
                        catalog,
                        pre_draw.as_ref().expect("hidden captures pre_draw"),
                        pre_rng_counter,
                        &world_know,
                        &next,
                        &events,
                    ) {
                        Ok(next_know) => next_know,
                        Err(refusal) => {
                            note(&mut refusals, format!("{refusal:?}"));
                            nodes[id].edges[chosen].refused = true;
                            world = root.clone();
                            aborted = true;
                            break;
                        }
                    }
                }
                Information::Clairvoyant => DrawKnowledge::none(),
            };
            // A receipt carried over from the parent keeps its origin; a new
            // one was minted from the parent, whose node is the origin.
            origin = if is_hidden && hidden::has_replay_receipt(&next) {
                let carried = pre_receipt_pred.is_some()
                    && pre_receipt_pred == hidden::receipt_predecessor(&next);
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
            let next_rep =
                match representative(params.information, &world, &world_know, catalog, origin) {
                    Ok(rep) => rep,
                    Err(refusal) => {
                        note(&mut refusals, format!("{refusal:?}"));
                        nodes[id].edges[chosen].refused = true;
                        aborted = true;
                        break;
                    }
                };
            hash = fast_hash(&next_rep, &world_know, drinks_key, cost_mask);
            rep = Some(next_rep);
        }
        // Release the tree node representative before rolling out so it cannot
        // hold extra COW `Arc` references into `world` (#4539).
        drop(rep);
        // Rollout (skipped when pure leaf-value evaluation applies at a non-terminal leaf).
        let iter_leaf_weight =
            effective_leaf_weight(leaf_value_weight, leaf_value_anneal, iterations);
        let skip_rollout = leaf_eval.is_some() && iter_leaf_weight >= 1.0;
        if !aborted && !skip_rollout {
            while !stopped(&world, depth, params.horizon) {
                let skip_potions = params
                    .holdback
                    .max_drinks
                    .is_some_and(|max| drinks_used >= max);
                legal.set_skip_potions(skip_potions);
                let actions = match engine::legal_actions_checked(&world, catalog, &mut legal) {
                    Ok(actions) if !actions.is_empty() => actions,
                    Ok(_) => break,
                    Err(error) => {
                        note(&mut refusals, format!("rollout enumeration: {error:?}"));
                        aborted = true;
                        break;
                    }
                };
                let offered: &[Action] = if params.holdback.is_unlimited() || skip_potions {
                    if uses_puct && world.pending.is_some() && actions.len() > 64 {
                        filtered_legal.clear();
                        filtered_legal.extend_from_slice(actions);
                        dedup_equivalent_selections(
                            &world,
                            &DrawKnowledge::none(),
                            catalog,
                            &mut filtered_legal,
                        );
                        &filtered_legal
                    } else {
                        actions
                    }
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
                    if uses_puct && world.pending.is_some() && filtered_legal.len() > 64 {
                        dedup_equivalent_selections(
                            &world,
                            &DrawKnowledge::none(),
                            catalog,
                            &mut filtered_legal,
                        );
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
                    || {
                        let rebuilt_start = match start_rng_state {
                            Some(seed) => hidden::sample_world(root, know, &mut PolicyRng(seed)),
                            None => root.clone(),
                        };
                        replay(&rebuilt_start, catalog, &line)
                    },
                );
                match stepped {
                    Ok(next) => world = next,
                    Err(error) => {
                        note(&mut refusals, format!("rollout transition: {error:?}"));
                        // The refused step consumed the world; an aborted
                        // iteration never reads it again.
                        world = root.clone();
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
            let potion_cost = potion_cost_for_mask(&params.potion_hp_costs, drunk_root_slots)
                - relic_counter_exit_hp_bonus(&world, &params.relic_counter_exit_bonuses);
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

/// Batched virtual-loss single-tree search (`#[cfg(not(target_arch = "wasm32"))]`).
///
/// Descends up to `batch_cfg.leaf_batch_size` paths per GPU batch while holding
/// exact integer `in_flight` virtual-loss counters on active nodes and edges,
/// evaluates all unique pending leaves in one `policy.evaluate_batch` call,
/// clears all `in_flight` counters, inserts fresh nodes, runs any needed
/// rollouts, and backpropagates true `(priors, value)`.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn search_tree_batched(
    root: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    params: &IsmctsParams,
    policy: &dyn BatchedLeafPolicy,
    min_iterations: u64,
    started: Option<Instant>,
    soft_limit: Option<Duration>,
    hard_limit: Option<Duration>,
    batch_cfg: BatchSearchConfig,
) -> Result<TreeOutcome, IsmctsRefusal> {
    hidden::check_knowledge(root, know).map_err(IsmctsRefusal::Root)?;
    let know_owned;
    let know = if params.information == Information::Hidden {
        know_owned =
            hidden::observe_pending_reveal(catalog, root, know).map_err(IsmctsRefusal::Root)?;
        &know_owned
    } else {
        know
    };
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
    let initial_enemy_hp = lifecycle_enemy_hp(root);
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
    let batch_size = batch_cfg.leaf_batch_size.max(1);
    let v_loss = batch_cfg.virtual_loss.max(0.0);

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
                    dedup_equivalent_selections(root, know, catalog, &mut actions);
                }
                let eval = if uses_puct && !actions.is_empty() {
                    let obs = policy.encode_leaf(
                        root,
                        know,
                        catalog,
                        &actions,
                        initial_enemy_hp,
                        params.holdback,
                        0,
                    );
                    let batch_out = policy.evaluate_batch(&[obs]);
                    batch_out
                        .first()
                        .map(|leaf| policy.leaf_to_node_eval(&actions, leaf))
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
                    in_flight: 0,
                });
                index.insert(root_hash, 0);
            }
            Err(error) => {
                note(&mut refusals, format!("enumeration: {error:?}"));
            }
        }
    }

    struct PendingDescent {
        iter_num: u64,
        world: HotState,
        world_know: DrawKnowledge,
        actions: Vec<Action>,
        rep: Option<NodeIdentity>,
        hash: u64,
        drinks_key: u32,
        cost_mask: u64,
        drinks_used: u32,
        drunk_root_slots: u64,
        depth: usize,
        path: Vec<(usize, usize)>,
        line: Vec<Action>,
        start_rng_state: Option<u64>,
        crn_rng: Option<PolicyRng>,
        aborted: bool,
        leaf_eval_idx: Option<usize>,
        insert_node: bool,
    }

    let mut pending_descents: Vec<PendingDescent> = Vec::with_capacity(batch_size);
    let mut pending_obs: Vec<crate::entity_policy::EntityObs> = Vec::with_capacity(batch_size);
    let mut iterations = 0u64;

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
        // If root node 0 is not yet expanded, run a single-leaf bootstrap
        // iteration first so subsequent batches fan out from root priors.
        let cur_batch_cap = if nodes.is_empty() {
            1
        } else {
            batch_size.min((params.iterations - iterations) as usize)
        };
        pending_descents.clear();
        pending_obs.clear();

        for _ in 0..cur_batch_cap {
            if iterations >= params.iterations {
                break;
            }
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
            let iter_num = iterations;
            let mut crn_rng_slot: Option<PolicyRng> = None;
            let mut preselected_root_edge: Option<usize> = None;
            let start_rng_state: Option<u64>;
            let mut world = if use_root_crn && !nodes.is_empty() {
                if let Some(e) = select_node_edge_batched(
                    &nodes[0],
                    0,
                    uses_puct,
                    puct_c,
                    fpu_reduction,
                    params.exploration,
                    v_loss,
                    &mut seq_halving,
                    &mut rng,
                ) {
                    preselected_root_edge = Some(e);
                    let visit_k = nodes[0].edges[e].visits + u64::from(nodes[0].edges[e].in_flight);
                    let mut crn_rng = PolicyRng(
                        crn_base ^ visit_k.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15),
                    );
                    start_rng_state = Some(crn_rng.0);
                    let w = hidden::sample_world(root, know, &mut crn_rng);
                    crn_rng_slot = Some(crn_rng);
                    w
                } else {
                    note(&mut refusals, "every action refused".to_owned());
                    continue;
                }
            } else {
                match params.information {
                    Information::Hidden => {
                        start_rng_state = Some(rng.0);
                        hidden::sample_world(root, know, &mut rng)
                    }
                    Information::Clairvoyant => {
                        start_rng_state = None;
                        root.clone()
                    }
                }
            };
            let iter_rng: &mut PolicyRng = crn_rng_slot.as_mut().unwrap_or(&mut rng);
            let mut line: Vec<Action> = Vec::new();
            let mut world_know = know.clone();
            let mut drinks_used = 0u32;
            let mut drinks_key = root_drinks;
            let mut drunk_root_slots = 0u64;
            let mut cost_mask = 0u64;
            let mut rep = Some(root_rep.clone());
            let mut hash = root_hash;
            let mut origin = root_origin;
            let mut path: Vec<(usize, usize)> = Vec::new();
            let mut depth = 0usize;
            let mut aborted = false;
            let mut leaf_actions: Vec<Action> = Vec::new();
            let mut leaf_eval_idx: Option<usize> = None;
            let mut insert_node = false;

            loop {
                if stopped(&world, depth, params.horizon) {
                    break;
                }
                let (id, fresh) = match index.find(
                    &nodes,
                    hash,
                    rep.as_ref().expect("tree loop holds rep"),
                    &world_know,
                    drinks_key,
                    cost_mask,
                ) {
                    Some(id) => (id, false),
                    None => {
                        let skip_potions = params
                            .holdback
                            .max_drinks
                            .is_some_and(|max| drinks_used >= max);
                        legal.set_skip_potions(skip_potions);
                        let mut actions =
                            match engine::legal_actions_checked(&world, catalog, &mut legal) {
                                Ok(actions) if params.holdback.is_unlimited() || skip_potions => {
                                    actions.to_vec()
                                }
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
                        if uses_puct && (depth > 0 || params.dedup_actions) {
                            dedup_equivalent_selections(&world, &world_know, catalog, &mut actions);
                        }
                        if uses_puct && depth > 0 && actions.len() == 1 {
                            let action = actions[0];
                            transitions += 1;
                            drop(rep.take());
                            let is_hidden = params.information == Information::Hidden;
                            let pre_draw = is_hidden
                                .then(|| world.piles.get(crate::hot::PileId::Draw).clone());
                            let pre_rng_counter = if is_hidden {
                                world.rng.get(crate::hot::RngStream::Rng).counter
                            } else {
                                0
                            };
                            let pre_receipt_pred = if is_hidden && origin.is_some() {
                                hidden::receipt_predecessor(&world)
                            } else {
                                None
                            };
                            let next = match engine::apply_offered_action_owned(
                                world,
                                catalog,
                                &action,
                                &mut events,
                                || {
                                    let rebuilt_start = match start_rng_state {
                                        Some(seed) => {
                                            hidden::sample_world(root, know, &mut PolicyRng(seed))
                                        }
                                        None => root.clone(),
                                    };
                                    replay(&rebuilt_start, catalog, &line)
                                },
                            ) {
                                Ok(next) => next,
                                Err(error) => {
                                    note(&mut refusals, format!("transition: {error:?}"));
                                    world = root.clone();
                                    aborted = true;
                                    break;
                                }
                            };
                            let next_know = match params.information {
                                Information::Hidden => {
                                    match hidden::observe_step_from_draw(
                                        catalog,
                                        pre_draw.as_ref().expect("hidden captures pre_draw"),
                                        pre_rng_counter,
                                        &world_know,
                                        &next,
                                        &events,
                                    ) {
                                        Ok(next_know) => next_know,
                                        Err(refusal) => {
                                            note(&mut refusals, format!("{refusal:?}"));
                                            world = root.clone();
                                            aborted = true;
                                            break;
                                        }
                                    }
                                }
                                Information::Clairvoyant => DrawKnowledge::none(),
                            };
                            origin = if is_hidden && hidden::has_replay_receipt(&next) {
                                let carried = pre_receipt_pred.is_some()
                                    && pre_receipt_pred == hidden::receipt_predecessor(&next);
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
                            let next_rep = match representative(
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
                            hash = fast_hash(&next_rep, &world_know, drinks_key, cost_mask);
                            rep = Some(next_rep);
                            continue;
                        }
                        if depth == 0 {
                            // Root bootstrap when `!use_root_crn`: evaluate immediately so
                            // descent continues into depth 1 (matches `search_tree` bit-for-bit).
                            let eval = if uses_puct && !actions.is_empty() {
                                let obs = policy.encode_leaf(
                                    &world,
                                    &world_know,
                                    catalog,
                                    &actions,
                                    initial_enemy_hp,
                                    params.holdback,
                                    drinks_used,
                                );
                                let batch_out = policy.evaluate_batch(&[obs]);
                                batch_out
                                    .first()
                                    .map(|leaf| policy.leaf_to_node_eval(&actions, leaf))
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
                                    iter_rng,
                                ));
                            }
                            total_edges += edges.len();
                            nodes.push(Node {
                                rep: rep.take().expect("tree loop holds rep"),
                                know: world_know.clone(),
                                drinks_used: drinks_key,
                                cost_mask,
                                edges,
                                actions,
                                visits: 0,
                                value_sum: 0.0,
                                in_flight: 0,
                            });
                            index.insert(hash, nodes.len() - 1);
                            (nodes.len() - 1, true)
                        } else {
                            // Fresh depth > 0 leaf: defer evaluation to the GPU batch.
                            let over_edge_cap =
                                total_edges.saturating_add(actions.len()) > MAX_TREE_EDGES;
                            insert_node = !over_edge_cap;
                            let want_eval = uses_puct
                                && !actions.is_empty()
                                && (!over_edge_cap || has_leaf_value);
                            if want_eval {
                                // Deduplicate identical pending leaves within the same batch
                                // to avoid redundant GPU slots.
                                let existing_eval = pending_descents.iter().find_map(|d| {
                                    let idx = d.leaf_eval_idx?;
                                    if d.hash == hash
                                        && d.drinks_key == drinks_key
                                        && d.cost_mask == cost_mask
                                        && d.world_know == world_know
                                        && d.rep.as_ref() == rep.as_ref()
                                        && d.actions == actions
                                    {
                                        Some(idx)
                                    } else {
                                        None
                                    }
                                });
                                if let Some(idx) = existing_eval {
                                    leaf_eval_idx = Some(idx);
                                } else {
                                    let obs = policy.encode_leaf(
                                        &world,
                                        &world_know,
                                        catalog,
                                        &actions,
                                        initial_enemy_hp,
                                        params.holdback,
                                        drinks_used,
                                    );
                                    let idx = pending_obs.len();
                                    pending_obs.push(obs);
                                    leaf_eval_idx = Some(idx);
                                }
                            }
                            leaf_actions = actions;
                            break;
                        }
                    }
                };
                if params.information == Information::Hidden && !fresh {
                    let skip_potions = params
                        .holdback
                        .max_drinks
                        .is_some_and(|max| drinks_used >= max);
                    legal.set_skip_potions(skip_potions);
                    match engine::legal_actions_checked(&world, catalog, &mut legal) {
                        Ok(actions) => {
                            let dedup_sel = uses_puct && (depth > 0 || params.dedup_actions);
                            let offered: &[Action] = if (params.holdback.is_unlimited()
                                || skip_potions)
                                && !(params.dedup_actions && uses_puct)
                                && !dedup_sel
                            {
                                actions
                            } else {
                                filtered_legal.clear();
                                if params.holdback.is_unlimited() || skip_potions {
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
                                if dedup_sel {
                                    dedup_equivalent_selections(
                                        &world,
                                        &world_know,
                                        catalog,
                                        &mut filtered_legal,
                                    );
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
                } else if let Some(e) = select_node_edge_batched(
                    node,
                    depth,
                    uses_puct,
                    puct_c,
                    fpu_reduction,
                    params.exploration,
                    v_loss,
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
                drop(rep.take());
                let is_hidden = params.information == Information::Hidden;
                let pre_draw = is_hidden.then(|| world.piles.get(crate::hot::PileId::Draw).clone());
                let pre_rng_counter = if is_hidden {
                    world.rng.get(crate::hot::RngStream::Rng).counter
                } else {
                    0
                };
                let pre_receipt_pred = if is_hidden && origin.is_some() {
                    hidden::receipt_predecessor(&world)
                } else {
                    None
                };
                let next = match engine::apply_offered_action_owned(
                    world,
                    catalog,
                    &action,
                    &mut events,
                    || {
                        let rebuilt_start = match start_rng_state {
                            Some(seed) => hidden::sample_world(root, know, &mut PolicyRng(seed)),
                            None => root.clone(),
                        };
                        replay(&rebuilt_start, catalog, &line)
                    },
                ) {
                    Ok(next) => next,
                    Err(error) => {
                        note(&mut refusals, format!("transition: {error:?}"));
                        nodes[id].edges[chosen].refused = true;
                        world = root.clone();
                        aborted = true;
                        break;
                    }
                };
                let next_know = match params.information {
                    Information::Hidden => {
                        match hidden::observe_step_from_draw(
                            catalog,
                            pre_draw.as_ref().expect("hidden captures pre_draw"),
                            pre_rng_counter,
                            &world_know,
                            &next,
                            &events,
                        ) {
                            Ok(next_know) => next_know,
                            Err(refusal) => {
                                note(&mut refusals, format!("{refusal:?}"));
                                nodes[id].edges[chosen].refused = true;
                                world = root.clone();
                                aborted = true;
                                break;
                            }
                        }
                    }
                    Information::Clairvoyant => DrawKnowledge::none(),
                };
                origin = if is_hidden && hidden::has_replay_receipt(&next) {
                    let carried = pre_receipt_pred.is_some()
                        && pre_receipt_pred == hidden::receipt_predecessor(&next);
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
                let next_rep = match representative(
                    params.information,
                    &world,
                    &world_know,
                    catalog,
                    origin,
                ) {
                    Ok(rep) => rep,
                    Err(refusal) => {
                        note(&mut refusals, format!("{refusal:?}"));
                        nodes[id].edges[chosen].refused = true;
                        aborted = true;
                        break;
                    }
                };
                hash = fast_hash(&next_rep, &world_know, drinks_key, cost_mask);
                rep = Some(next_rep);
            }

            // Apply virtual loss along the descended path so remaining descents
            // in this batch diversify across alternative branches.
            for &(nid, eid) in &path {
                nodes[nid].in_flight = nodes[nid].in_flight.saturating_add(1);
                nodes[nid].edges[eid].in_flight = nodes[nid].edges[eid].in_flight.saturating_add(1);
            }

            pending_descents.push(PendingDescent {
                iter_num,
                world,
                world_know,
                actions: leaf_actions,
                rep,
                hash,
                drinks_key,
                cost_mask,
                drinks_used,
                drunk_root_slots,
                depth,
                path,
                line,
                start_rng_state,
                crn_rng: crn_rng_slot,
                aborted,
                leaf_eval_idx,
                insert_node,
            });
        }

        // Invoke ONE batched evaluation over all pending leaves in this batch.
        let batch_evals = if pending_obs.is_empty() {
            Vec::new()
        } else {
            let out = policy.evaluate_batch(&pending_obs);
            debug_assert_eq!(
                out.len(),
                pending_obs.len(),
                "BatchedLeafPolicy::evaluate_batch must return 1 LeafEval per EntityObs"
            );
            out
        };

        // Remove all virtual losses cleanly before inserting nodes and backing up.
        for desc in &pending_descents {
            for &(nid, eid) in &desc.path {
                nodes[nid].in_flight -= 1;
                nodes[nid].edges[eid].in_flight -= 1;
            }
        }

        // Insert expanded nodes, run rollouts if needed, and backpropagate true values.
        for mut desc in pending_descents.drain(..) {
            let mut leaf_eval: Option<(f64, f64, f64)> = None;
            if !desc.aborted {
                let node_eval = desc
                    .leaf_eval_idx
                    .and_then(|idx| batch_evals.get(idx))
                    .map(|leaf| policy.leaf_to_node_eval(&desc.actions, leaf));
                if desc.insert_node {
                    let rep_for_check = desc.rep.as_ref().expect("fresh leaf holds rep");
                    let already_present = index
                        .find(
                            &nodes,
                            desc.hash,
                            rep_for_check,
                            &desc.world_know,
                            desc.drinks_key,
                            desc.cost_mask,
                        )
                        .is_some();
                    if !already_present
                        && total_edges.saturating_add(desc.actions.len()) <= MAX_TREE_EDGES
                    {
                        let uniform_prior = if desc.actions.is_empty() {
                            0.0
                        } else {
                            1.0 / desc.actions.len() as f32
                        };
                        let mut edges: Vec<Edge> = match &node_eval {
                            Some(ev) if ev.priors.len() == desc.actions.len() => ev
                                .priors
                                .iter()
                                .map(|&p| Edge {
                                    prior: p,
                                    ..Edge::default()
                                })
                                .collect(),
                            _ => desc
                                .actions
                                .iter()
                                .map(|_| Edge {
                                    prior: uniform_prior,
                                    ..Edge::default()
                                })
                                .collect(),
                        };
                        if params.prune_dominated_order
                            && desc.depth == 1
                            && desc.path.len() == 1
                            && desc.line.len() == 1
                            && root.pending.is_none()
                            && desc.world.pending.is_none()
                            && matches!(desc.line[0], Action::Play { .. })
                            && edges.len() > 1
                        {
                            let root_node_id = desc.path[0].0;
                            let first_action = desc.line[0];
                            let s0 = match desc.start_rng_state {
                                Some(seed) => {
                                    hidden::sample_world(root, know, &mut PolicyRng(seed))
                                }
                                None => root.clone(),
                            };
                            prune_dominated_child_edges(
                                &s0,
                                &desc.world,
                                first_action,
                                &nodes[root_node_id].actions,
                                &desc.actions,
                                &mut edges,
                                catalog,
                                &mut events,
                                &mut transitions,
                            );
                        }
                        total_edges += edges.len();
                        nodes.push(Node {
                            rep: desc.rep.take().expect("fresh leaf holds rep"),
                            know: desc.world_know.clone(),
                            drinks_used: desc.drinks_key,
                            cost_mask: desc.cost_mask,
                            edges,
                            actions: desc.actions,
                            visits: 0,
                            value_sum: 0.0,
                            in_flight: 0,
                        });
                        index.insert(desc.hash, nodes.len() - 1);
                    }
                }
                if desc.depth > 0
                    && has_leaf_value
                    && let Some(ev) = &node_eval
                {
                    let leaf_revives =
                        revives_consumed(&desc.world, root_lizard_tail_used, root_fairies);
                    let leaf_cost =
                        potion_cost_for_mask(&params.potion_hp_costs, desc.drunk_root_slots);
                    leaf_eval = adjust_leaf_eval(
                        ev,
                        &desc.world,
                        leaf_revives,
                        leaf_cost,
                        hp_reward_weight,
                    );
                }
            }
            drop(desc.rep);
            let iter_leaf_weight =
                effective_leaf_weight(leaf_value_weight, leaf_value_anneal, desc.iter_num);
            let skip_rollout = leaf_eval.is_some() && iter_leaf_weight >= 1.0;
            let iter_rng: &mut PolicyRng = desc.crn_rng.as_mut().unwrap_or(&mut rng);
            if !desc.aborted && !skip_rollout {
                while !stopped(&desc.world, desc.depth, params.horizon) {
                    let skip_potions = params
                        .holdback
                        .max_drinks
                        .is_some_and(|max| desc.drinks_used >= max);
                    legal.set_skip_potions(skip_potions);
                    let actions =
                        match engine::legal_actions_checked(&desc.world, catalog, &mut legal) {
                            Ok(actions) if !actions.is_empty() => actions,
                            Ok(_) => break,
                            Err(error) => {
                                note(&mut refusals, format!("rollout enumeration: {error:?}"));
                                desc.aborted = true;
                                break;
                            }
                        };
                    let offered: &[Action] = if params.holdback.is_unlimited() || skip_potions {
                        if uses_puct && desc.world.pending.is_some() && actions.len() > 64 {
                            filtered_legal.clear();
                            filtered_legal.extend_from_slice(actions);
                            dedup_equivalent_selections(
                                &desc.world,
                                &DrawKnowledge::none(),
                                catalog,
                                &mut filtered_legal,
                            );
                            &filtered_legal
                        } else {
                            actions
                        }
                    } else {
                        filtered_legal.clear();
                        filtered_legal.extend(
                            actions
                                .iter()
                                .copied()
                                .filter(|a| params.holdback.allows(a, desc.drinks_used)),
                        );
                        if filtered_legal.is_empty() {
                            break;
                        }
                        if uses_puct && desc.world.pending.is_some() && filtered_legal.len() > 64 {
                            dedup_equivalent_selections(
                                &desc.world,
                                &DrawKnowledge::none(),
                                catalog,
                                &mut filtered_legal,
                            );
                        }
                        &filtered_legal
                    };
                    let action = policy.rollout_action(
                        &desc.world,
                        catalog,
                        offered,
                        params.end_weight,
                        iter_rng,
                    );
                    transitions += 1;
                    let stepped = engine::apply_offered_action_owned(
                        desc.world,
                        catalog,
                        &action,
                        &mut events,
                        || {
                            let rebuilt_start = match desc.start_rng_state {
                                Some(seed) => {
                                    hidden::sample_world(root, know, &mut PolicyRng(seed))
                                }
                                None => root.clone(),
                            };
                            replay(&rebuilt_start, catalog, &desc.line)
                        },
                    );
                    match stepped {
                        Ok(next) => desc.world = next,
                        Err(error) => {
                            note(&mut refusals, format!("rollout transition: {error:?}"));
                            desc.world = root.clone();
                            desc.aborted = true;
                            break;
                        }
                    }
                    if let Action::UsePotion { slot, .. } = action {
                        desc.drinks_used = desc.drinks_used.saturating_add(1);
                        if has_potion_costs && slot < 64 {
                            let bit = 1u64 << slot;
                            if root_occupied_slots & bit != 0 {
                                desc.drunk_root_slots |= bit;
                            }
                        }
                    }
                    desc.line.push(action);
                    desc.depth += 1;
                }
            }
            let (value, win_val, final_hp) = if desc.aborted {
                (-1.0, 0.0, 0.0)
            } else if skip_rollout {
                leaf_eval.expect("checked above")
            } else {
                let win = won(&desc.world);
                let revives = revives_consumed(&desc.world, root_lizard_tail_used, root_fairies);
                let potion_cost =
                    potion_cost_for_mask(&params.potion_hp_costs, desc.drunk_root_slots)
                        - relic_counter_exit_hp_bonus(
                            &desc.world,
                            &params.relic_counter_exit_bonuses,
                        );
                let r_val = terminal_reward(
                    &desc.world,
                    initial_enemy_hp,
                    battleworn,
                    revives,
                    potion_cost,
                    hp_reward_weight,
                );
                let r_win = if win { 1.0 } else { 0.0 };
                let r_hp = if win { f64::from(desc.world.hp) } else { 0.0 };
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
            for &(id, e) in &desc.path {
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

/// Fast fingerprint for memoizing deterministic lethal-DFS states (verified by
/// exact `HotState` equality on lookup, so collisions are impossible).
fn lethal_state_hash(s: &HotState) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hp.hash(&mut h);
    s.block.hash(&mut h);
    s.energy.hash(&mut h);
    s.stars.hash(&mut h);
    s.piles.get(crate::hot::PileId::Hand).len().hash(&mut h);
    for m in s.monsters.iter() {
        m.hp.hash(&mut h);
        m.block.hash(&mut h);
    }
    h.finish()
}

fn hand_has_potential_heal(state: &HotState, catalog: &Catalog) -> bool {
    state
        .piles
        .get(crate::hot::PileId::Hand)
        .as_slice()
        .iter()
        .any(|card| {
            catalog.spec(card.atom).is_some_and(|spec| {
                matches!(
                    spec.identity.id,
                    crate::ids::CardId::Feed | crate::ids::CardId::DevourLife
                ) || catalog
                    .steps(spec)
                    .iter()
                    .any(|step| step.kind == crate::ids::StepKind::Heal)
            })
        })
}

/// Sort key prioritizing Attacks, then 0-cost plays, then other plays so
/// bounded lethal DFS discovers kills in very few transitions.
fn lethal_action_priority(state: &HotState, catalog: &Catalog, action: &Action) -> (u8, u32) {
    let Action::Play { uid, .. } = *action else {
        return (3, u32::MAX);
    };
    let hand = state.piles.get(crate::hot::PileId::Hand).as_slice();
    let Some(card) = hand.iter().find(|c| c.uid == uid) else {
        return (3, uid);
    };
    let bucket = match catalog.spec(card.atom) {
        Some(spec) if spec.is_attack => 0,
        Some(spec) if spec.cost == 0 => 1,
        _ => 2,
    };
    (bucket, uid)
}

type LethalOutcome = Option<(i32, u8)>;
type LethalMemo = HashMap<u64, Vec<(HotState, u8, LethalOutcome)>>;

/// Bounded memoized DFS over deterministic, draw-untouched, RNG-untouched,
/// potion-free `Action::Play` sequences (#4539).
#[allow(clippy::too_many_arguments)]
fn lethal_dfs(
    state: &HotState,
    rem_depth: u8,
    catalog: &Catalog,
    battleworn: BattlewornObjective,
    root_lizard_tail_used: bool,
    root_fairies: u32,
    budget: &mut u32,
    budget_exhausted: &mut bool,
    transitions: &mut u64,
    memo: &mut LethalMemo,
    memo_entries: &mut usize,
    events: &mut Vec<engine::Event>,
) -> LethalOutcome {
    const MAX_MEMO: usize = 128;
    if rem_depth == 0 {
        return None;
    }
    let fp = lethal_state_hash(state);
    if let Some(bucket) = memo.get(&fp) {
        for (cached_state, cached_rem, cached_res) in bucket {
            if cached_state == state {
                if *cached_rem >= rem_depth {
                    return *cached_res;
                }
                if let Some((hp, steps)) = *cached_res
                    && steps <= rem_depth
                {
                    // Known lethal within our depth; still need full search only if
                    // deeper lines could improve HP, so continue if rem_depth > cached_rem.
                    let _ = hp;
                }
            }
        }
    }

    let mut legal = LegalActionBuffer::new();
    legal.set_skip_potions(true);
    let Ok(raw_actions) = engine::legal_actions_checked(state, catalog, &mut legal) else {
        return None;
    };
    let hand = state.piles.get(crate::hot::PileId::Hand).as_slice();
    let mut plays: Vec<(Action, u8, u32)> = Vec::new();
    let mut seen_atom_target: Vec<(crate::catalog::CardAtom, Option<u8>, engine::SelectionRef)> =
        Vec::new();
    for &a in raw_actions {
        let Action::Play {
            uid,
            target,
            selection,
        } = a
        else {
            continue;
        };
        if let Some(card) = hand.iter().find(|c| c.uid == uid) {
            let key = (card.atom, target, selection);
            if seen_atom_target.contains(&key) {
                continue;
            }
            seen_atom_target.push(key);
        }
        let (bucket, idx) = lethal_action_priority(state, catalog, &a);
        plays.push((a, bucket, idx));
    }
    plays.sort_unstable_by_key(|&(_, bucket, idx)| (bucket, idx));

    let mut best: Option<(i32, u8)> = None;
    let mut local_exhausted = false;
    for (action, _, _) in plays {
        if *budget == 0 {
            *budget_exhausted = true;
            local_exhausted = true;
            break;
        }
        *budget -= 1;
        *transitions += 1;
        let Ok(next) = engine::apply_offered_action_into(state, catalog, &action, events) else {
            continue;
        };
        if next.pending.is_some()
            || !next
                .piles
                .get(crate::hot::PileId::Draw)
                .ptr_eq(state.piles.get(crate::hot::PileId::Draw))
            || next.rng != state.rng
            || revives_consumed(&next, root_lizard_tail_used, root_fairies) > 0
        {
            continue;
        }
        let candidate = if won(&next) && !battleworn.timed_out(&next) {
            Some((next.hp, 1u8))
        } else if rem_depth > 1 && !next.history.over && next.hp > 0 {
            lethal_dfs(
                &next,
                rem_depth - 1,
                catalog,
                battleworn,
                root_lizard_tail_used,
                root_fairies,
                budget,
                budget_exhausted,
                transitions,
                memo,
                memo_entries,
                events,
            )
            .map(|(hp, sub)| (hp, sub.saturating_add(1)))
        } else {
            None
        };
        if let Some((hp, steps)) = candidate {
            let better = match best {
                None => true,
                Some((b_hp, b_steps)) => hp > b_hp || (hp == b_hp && steps < b_steps),
            };
            if better {
                best = Some((hp, steps));
            }
        }
    }

    if !local_exhausted && *memo_entries < MAX_MEMO {
        memo.entry(fp)
            .or_default()
            .push((state.clone(), rem_depth, best));
        *memo_entries += 1;
    }
    best
}

/// Conservative, hidden-information-invariant lethal-this-turn detector (#4539).
///
/// Runs ONLY on a determinized observation-only probe (`sample_world` in
/// `Information::Hidden`), requires every step along a lethal sequence to be a
/// potion-free `Action::Play` with untouched `Draw` pile, untouched `rng`, no
/// pending selection, and zero consumed revives. Short-circuits ONLY when a
/// clean zero-damage (`best_hp >= root.hp`) lethal is proven, giving identical
/// optimal `mean` (`ci95 = 0`) to every root action achieving `best_hp` so
/// equivalent lethal orders tie cleanly in `scan-signal`.
fn detect_conservative_lethal(
    root: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    params: &IsmctsParams,
) -> Result<Option<IsmctsResult>, IsmctsRefusal> {
    hidden::check_knowledge(root, know).map_err(IsmctsRefusal::Root)?;
    let know_owned;
    let know = if params.information == Information::Hidden {
        know_owned =
            hidden::observe_pending_reveal(catalog, root, know).map_err(IsmctsRefusal::Root)?;
        &know_owned
    } else {
        know
    };
    params.holdback.check_root(root)?;
    validate_potion_hp_costs(&params.potion_hp_costs, root)
        .map_err(IsmctsRefusal::InvalidPotionCost)?;
    if params.information == Information::Hidden {
        hidden::check_root(root).map_err(IsmctsRefusal::Root)?;
        let root_origin = hidden::has_replay_receipt(root).then_some(ROOT_RECEIPT_ORIGIN);
        let _ = representative(params.information, root, know, catalog, root_origin)
            .map_err(IsmctsRefusal::Root)?;
    }
    if stopped(root, 0, params.horizon)
        || root.pending.is_some()
        || root.history.over
        || root.hp <= 0
    {
        return Ok(None);
    }
    let total_ehp: i32 = root
        .monsters
        .iter()
        .filter(|m| m.hp > 0)
        .map(|m| m.hp.saturating_add(m.block.max(0)))
        .sum();
    if total_ehp <= 0 {
        return Ok(None);
    }
    let has_scaling_lethal = total_ehp <= 150
        || root.block >= 40
        || root.powers.value(crate::ids::PowerId::Strength) >= 6
        || root.energy >= 6
        || root.stars >= 6
        || root.monsters.iter().any(|m| {
            m.hp > 0
                && (m.powers.value(crate::ids::PowerId::Poison) > 0
                    || m.powers.value(crate::ids::PowerId::Doom) > 0)
        });
    if !has_scaling_lethal {
        return Ok(None);
    }

    let probe = match params.information {
        Information::Hidden => hidden::sample_world(
            root,
            know,
            &mut PolicyRng(params.seed ^ 0x4C45_5448_414C_0001),
        ),
        Information::Clairvoyant => root.clone(),
    };
    let mut legal = LegalActionBuffer::new();
    legal.set_skip_potions(true);
    let Ok(raw_actions) = engine::legal_actions_checked(&probe, catalog, &mut legal) else {
        return Ok(None);
    };
    let mut root_plays: Vec<(Action, u8, u32)> = raw_actions
        .iter()
        .copied()
        .filter(|a| matches!(a, Action::Play { .. }) && params.holdback.allows(a, 0))
        .map(|a| {
            let (bucket, idx) = lethal_action_priority(&probe, catalog, &a);
            (a, bucket, idx)
        })
        .collect();
    if root_plays.is_empty() {
        return Ok(None);
    }
    root_plays.sort_unstable_by_key(|&(_, bucket, idx)| (bucket, idx));

    const MAX_DEPTH: u8 = 6;
    const MAX_TRANSITIONS: u32 = 320;
    let battleworn = BattlewornObjective::of_root(root);
    let root_lizard_tail_used = root.fanouts.lizard_tail_used();
    let root_fairies = fairy_count(root);
    let mut budget = MAX_TRANSITIONS;
    let mut budget_exhausted = false;
    let mut transitions = 0u64;
    let mut memo: LethalMemo = HashMap::new();
    let mut memo_entries = 0usize;
    let mut events = Vec::new();
    let mut results: Vec<(Action, (i32, u8))> = Vec::new();

    for (action, _, _) in root_plays {
        if budget == 0 {
            budget_exhausted = true;
            break;
        }
        budget -= 1;
        transitions += 1;
        let Ok(next) = engine::apply_offered_action_into(&probe, catalog, &action, &mut events)
        else {
            continue;
        };
        if next.pending.is_some()
            || !next
                .piles
                .get(crate::hot::PileId::Draw)
                .ptr_eq(probe.piles.get(crate::hot::PileId::Draw))
            || next.rng != probe.rng
            || revives_consumed(&next, root_lizard_tail_used, root_fairies) > 0
        {
            continue;
        }
        let outcome = if won(&next) && !battleworn.timed_out(&next) {
            Some((next.hp, 1u8))
        } else if MAX_DEPTH > 1 && !next.history.over && next.hp > 0 {
            lethal_dfs(
                &next,
                MAX_DEPTH - 1,
                catalog,
                battleworn,
                root_lizard_tail_used,
                root_fairies,
                &mut budget,
                &mut budget_exhausted,
                &mut transitions,
                &mut memo,
                &mut memo_entries,
                &mut events,
            )
            .map(|(hp, sub)| (hp, sub.saturating_add(1)))
        } else {
            None
        };
        if let Some(res) = outcome {
            results.push((action, res));
        }
    }

    let Some(best_hp) = results.iter().map(|(_, (hp, _))| *hp).max() else {
        return Ok(None);
    };
    if best_hp < root.hp {
        return Ok(None);
    }
    if budget_exhausted && best_hp < root.max_hp && hand_has_potential_heal(&probe, catalog) {
        return Ok(None);
    }

    let s = params.hp_reward_weight.clamp(0.0, 0.90);
    let r_lethal = scaled_win_reward_from_hp(f64::from(best_hp), root.max_hp, 0, s);
    let min_steps = results
        .iter()
        .filter(|(_, (hp, _))| *hp == best_hp)
        .map(|(_, (_, steps))| *steps)
        .min()
        .unwrap_or(1);

    let mut root_stats: Vec<RootStat> = results
        .into_iter()
        .filter(|(_, (hp, _))| *hp == best_hp)
        .map(|(action, (_, steps))| RootStat {
            action,
            visits: if steps == min_steps { 2 } else { 1 },
            mean: r_lethal,
            ci95: 0.0,
            win_rate: 1.0,
            mean_final_hp: f64::from(best_hp),
        })
        .collect();
    root_stats.sort_by(|a, b| {
        b.visits
            .cmp(&a.visits)
            .then_with(|| action_sort_key(&a.action).cmp(&action_sort_key(&b.action)))
    });

    Ok(Some(IsmctsResult {
        recommended: root_stats.first().map(|stat| stat.action),
        root: root_stats,
        iterations: 1,
        transitions,
        nodes: 1,
        receipt_nodes: 0,
        refusals: BTreeMap::new(),
    }))
}

/// Engine-proven move-order dominance pruning on a fresh depth-1 tree node (#4539).
///
/// Marks child `Play` action `b` refused after root `Play` action `first_action`
/// ONLY when `b` was also legal at `s0`, both `s0 -> a -> b` (`s_ab`) and
/// `s0 -> b -> a` (`s_ba`) succeed legally with untouched `Draw` pile, identical
/// `rng`, and no pending selections, and `s_ba.strictly_dominates_tactically(&s_ab)`.
#[allow(clippy::too_many_arguments)]
fn prune_dominated_child_edges(
    s0: &HotState,
    s1: &HotState,
    first_action: Action,
    root_actions: &[Action],
    child_actions: &[Action],
    child_edges: &mut [Edge],
    catalog: &Catalog,
    events: &mut Vec<engine::Event>,
    transitions: &mut u64,
) {
    if !matches!(first_action, Action::Play { .. })
        || s1.rng != s0.rng
        || s1.piles.get(crate::hot::PileId::Draw) != s0.piles.get(crate::hot::PileId::Draw)
    {
        return;
    }
    let mut unrefused = child_edges.iter().filter(|e| !e.refused).count();
    if unrefused <= 1 {
        return;
    }
    for (idx, &b) in child_actions.iter().enumerate() {
        if unrefused <= 1 {
            break;
        }
        if child_edges[idx].refused
            || b == first_action
            || !matches!(b, Action::Play { .. })
            || !root_actions.contains(&b)
        {
            continue;
        }
        *transitions += 1;
        let Ok(s_ab) = engine::apply_offered_action_into(s1, catalog, &b, events) else {
            continue;
        };
        if s_ab.pending.is_some()
            || s_ab.rng != s0.rng
            || !s_ab
                .piles
                .get(crate::hot::PileId::Draw)
                .ptr_eq(s1.piles.get(crate::hot::PileId::Draw))
        {
            continue;
        }
        *transitions += 1;
        let Ok(s_b) = engine::apply_offered_action_into(s0, catalog, &b, events) else {
            continue;
        };
        if s_b.pending.is_some()
            || s_b.rng != s0.rng
            || !s_b
                .piles
                .get(crate::hot::PileId::Draw)
                .ptr_eq(s0.piles.get(crate::hot::PileId::Draw))
        {
            continue;
        }
        *transitions += 1;
        // `first_action` was not enumerated via `legal_actions_checked` on `s_b`,
        // so validate full legality with `apply_action_into`.
        let Ok(s_ba) = engine::apply_action_into(&s_b, catalog, &first_action, events) else {
            continue;
        };
        if s_ba.pending.is_some()
            || s_ba.rng != s0.rng
            || !s_ba
                .piles
                .get(crate::hot::PileId::Draw)
                .ptr_eq(s0.piles.get(crate::hot::PileId::Draw))
        {
            continue;
        }
        if s_ba.strictly_dominates_tactically(&s_ab) {
            child_edges[idx].refused = true;
            unrefused -= 1;
        }
    }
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
        doc["game_build"] = serde_json::json!("v0.115.0");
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
        doc["game_build"] = serde_json::json!("v0.115.0");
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
        doc["game_build"] = serde_json::json!("v0.115.0");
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

    #[test]
    fn scaled_win_reward_preserves_band_ordering_up_to_090() {
        use super::scaled_win_reward_from_hp;
        use crate::search::win_reward_from_hp;

        // s = 0.5 must be bit-identical to legacy win_reward_from_hp.
        for hp in [-20.0, 0.0, 1.0, 40.0, 80.0] {
            for rev in [0, 1, 2] {
                assert_eq!(
                    scaled_win_reward_from_hp(hp, 80, rev, 0.5).to_bits(),
                    win_reward_from_hp(hp, 80, rev).to_bits()
                );
            }
        }
        // Strict band ordering across the full widened [0.0, 0.90] range:
        // clean win (hp=1) > revive(1, full) > revive(1, 1) > revive(2, full) > loss(0) > loss(1)
        for s in [0.0, 0.25, 0.5, 0.70, 0.75, 0.85, 0.90] {
            let clean_low = scaled_win_reward_from_hp(1.0, 80, 0, s);
            let rev1_high = scaled_win_reward_from_hp(80.0, 80, 1, s);
            let rev1_low = scaled_win_reward_from_hp(1.0, 80, 1, s);
            let rev2_high = scaled_win_reward_from_hp(80.0, 80, 2, s);
            let loss_near = -(1.0 - s);
            let loss_far = -(1.0 - s) - s;
            assert!(clean_low > rev1_high, "s={s}: {clean_low} <= {rev1_high}");
            assert!(rev1_high > rev1_low, "s={s}: {rev1_high} <= {rev1_low}");
            assert!(rev1_low > rev2_high, "s={s}: {rev1_low} <= {rev2_high}");
            assert!(rev2_high > loss_near, "s={s}: {rev2_high} <= {loss_near}");
            if s > 0.0 {
                assert!(loss_near > loss_far, "s={s}: {loss_near} <= {loss_far}");
            }
        }
    }

    #[test]
    fn phase3_accelerators_are_hidden_info_invariant() {
        use super::{Information, IsmctsParams, RootSearchMode, search_with_policy};
        use crate::boundary::HotBoundary;
        use crate::canonical::CanonicalStateV2;
        use crate::hidden::{DrawKnowledge, STREAMS};
        use crate::hot::PileId;
        use crate::ismcts_policy::HeuristicPolicy;
        use std::path::Path;

        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../v0.111.0/eval/fights/f156e43104f3752c/entry.canonical.json");
        let mut doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        doc["game_build"] = serde_json::json!("v0.115.0");
        let canonical: CanonicalStateV2 = serde_json::from_value(doc).unwrap();
        let catalog = HotBoundary::catalog_from_canonical(&canonical).unwrap();
        let root = HotBoundary::from_canonical(&canonical, &catalog).unwrap();
        let mut scrambled = root.clone();
        scrambled.piles.get_mut(PileId::Draw).make_mut().reverse();
        for &stream in &STREAMS {
            let mut st = scrambled.rng.get(stream);
            st.words[0] = st.words[0].wrapping_add(0xDEAD_BEEF);
            st.words[1] = st.words[1].wrapping_add(0xCAFE_BABE);
            scrambled.rng.set(stream, st);
        }
        let policy = HeuristicPolicy::puct();

        for (detect_lethal, prune_dominated_order, hp_w) in
            [(true, false, 0.5), (false, true, 0.5), (true, true, 0.75)]
        {
            let mut params = IsmctsParams::new(Information::Hidden, 100, 4539);
            params.detect_lethal = detect_lethal;
            params.prune_dominated_order = prune_dominated_order;
            params.hp_reward_weight = hp_w;
            params.root_mode = RootSearchMode::CompletedQ {
                c_visit: 50.0,
                c_scale: 0.25,
                q_shrink: 8.0,
            };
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
            assert_eq!(r1.iterations, r2.iterations);
            assert_eq!(r1.root.len(), r2.root.len());
            for (a, b) in r1.root.iter().zip(r2.root.iter()) {
                assert_eq!(a.action, b.action);
                assert_eq!(a.visits, b.visits);
                assert_eq!(a.mean.to_bits(), b.mean.to_bits());
            }
        }
    }

    #[test]
    fn detect_lethal_and_dominance_pruning_respect_tactical_and_safety_guards() {
        use super::{Information, IsmctsParams, search};
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::engine::{self, Action, SelectionRef};
        use crate::hidden::DrawKnowledge;
        use crate::hot::{HotCard, HotMonster, HotState, PileId};
        use crate::ids::{CardId, MonsterKind, PowerId};

        let mut builder = CatalogBuilder::new();
        let strike = builder
            .intern(CardIdentity {
                id: CardId::StrikeIronclad,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        let bash = builder
            .intern(CardIdentity {
                id: CardId::Bash,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        let defend = builder
            .intern(CardIdentity {
                id: CardId::DefendIronclad,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        let catalog = builder.build();

        let make_state = |enemy_hp: i32| {
            let mut state = HotState::at_defaults();
            state.hp = 60;
            state.max_hp = 80;
            state.energy = 3;
            state.turn = 1;
            let mut monster = HotMonster::new(MonsterKind::Mawler, enemy_hp);
            monster.max_hp = enemy_hp;
            monster.uid = 1;
            state.monsters_mut().push(monster);
            let hand = state.piles.get_mut(PileId::Hand).make_mut();
            hand.push(HotCard {
                atom: strike,
                uid: 10,
                flags: 0,
            });
            hand.push(HotCard {
                atom: bash,
                uid: 11,
                flags: 0,
            });
            hand.push(HotCard {
                atom: defend,
                uid: 12,
                flags: 0,
            });
            state
        };

        let play_strike = Action::Play {
            uid: 10,
            target: Some(0),
            selection: SelectionRef::NONE,
        };
        let play_bash = Action::Play {
            uid: 11,
            target: Some(0),
            selection: SelectionRef::NONE,
        };
        let play_defend = Action::Play {
            uid: 12,
            target: None,
            selection: SelectionRef::NONE,
        };

        // 1) Engine-proven dominance: Bash -> Strike (8 + 9 = 17) strictly dominates
        //    Strike -> Bash (6 + 8 = 14) on a 30-HP Mawler.
        let s0 = make_state(30);
        let mut ev = Vec::new();
        let s_a = engine::apply_action_into(&s0, &catalog, &play_strike, &mut ev).unwrap();
        let s_ab = engine::apply_action_into(&s_a, &catalog, &play_bash, &mut ev).unwrap();
        let s_b = engine::apply_action_into(&s0, &catalog, &play_bash, &mut ev).unwrap();
        let s_ba = engine::apply_action_into(&s_b, &catalog, &play_strike, &mut ev).unwrap();
        assert!(s_ba.strictly_dominates_tactically(&s_ab));
        assert!(!s_ab.strictly_dominates_tactically(&s_ba));

        // Equal commutative pair (Strike -> Defend vs Defend -> Strike) is NOT strict.
        let s_sd = engine::apply_action_into(&s_a, &catalog, &play_defend, &mut ev).unwrap();
        let s_d = engine::apply_action_into(&s0, &catalog, &play_defend, &mut ev).unwrap();
        let s_ds = engine::apply_action_into(&s_d, &catalog, &play_strike, &mut ev).unwrap();
        assert!(!s_ds.strictly_dominates_tactically(&s_sd));
        assert!(!s_sd.strictly_dominates_tactically(&s_ds));

        // Non-monotone enemy power guard (Thorns) blocks dominance pruning.
        let mut s0_thorns = make_state(30);
        s0_thorns.monsters_mut()[0]
            .powers
            .set(PowerId::Thorns, crate::powers::SlotWire::Int, 3);
        let st_a = engine::apply_action_into(&s0_thorns, &catalog, &play_strike, &mut ev).unwrap();
        let st_ab = engine::apply_action_into(&st_a, &catalog, &play_bash, &mut ev).unwrap();
        let st_b = engine::apply_action_into(&s0_thorns, &catalog, &play_bash, &mut ev).unwrap();
        let st_ba = engine::apply_action_into(&st_b, &catalog, &play_strike, &mut ev).unwrap();
        assert!(!st_ba.strictly_dominates_tactically(&st_ab));

        // 2) Conservative lethal detection:
        //    a) 16-HP Mawler: ONLY Bash -> Strike (17 dmg) kills; Strike -> Bash (14) does not.
        let s16 = make_state(16);
        let mut params = IsmctsParams::new(Information::Hidden, 50, 1);
        params.detect_lethal = true;
        let res16 = search(&s16, &DrawKnowledge::none(), &catalog, &params).unwrap();
        assert_eq!(res16.iterations, 1);
        assert_eq!(res16.recommended, Some(play_bash));
        assert_eq!(res16.root.len(), 1);

        //    b) 14-HP Mawler: BOTH Bash -> Strike and Strike -> Bash kill cleanly at 60 HP,
        //       so both get identical mean and ci95 == 0.0 (zero scan-signal z-score).
        let s14 = make_state(14);
        let res14 = search(&s14, &DrawKnowledge::none(), &catalog, &params).unwrap();
        assert_eq!(res14.iterations, 1);
        assert!(res14.root.iter().any(|r| r.action == play_bash));
        assert!(res14.root.iter().any(|r| r.action == play_strike));
        assert!(!res14.root.iter().any(|r| r.action == play_defend));
        let means: Vec<u64> = res14.root.iter().map(|r| r.mean.to_bits()).collect();
        assert!(means.iter().all(|&m| m == means[0]));
        assert!(res14.root.iter().all(|r| r.ci95 == 0.0));

        //    c) With Thorns 3 and Defend (5 block) in hand, Defend -> Strike kills
        //       at full 60 HP (strictly beating bare Strike at 57 HP), so lethal picks Defend!
        let mut s_thorns_block = make_state(5);
        s_thorns_block.monsters_mut()[0].powers.set(
            PowerId::Thorns,
            crate::powers::SlotWire::Int,
            3,
        );
        let res_tb = search(&s_thorns_block, &DrawKnowledge::none(), &catalog, &params).unwrap();
        assert_eq!(res_tb.iterations, 1);
        assert_eq!(res_tb.recommended, Some(play_defend));
        assert_eq!(res_tb.root[0].mean_final_hp, 60.0);

        //    d) Unblockable self-damage lethal (5-HP Mawler with Thorns 10 -> best
        //       final_hp is 55 < 60): conservative lethal does NOT short-circuit.
        let mut s_thorns_lethal = make_state(5);
        s_thorns_lethal.monsters_mut()[0].powers.set(
            PowerId::Thorns,
            crate::powers::SlotWire::Int,
            10,
        );
        let res_th = search(&s_thorns_lethal, &DrawKnowledge::none(), &catalog, &params).unwrap();
        assert!(res_th.iterations > 1);
    }

    #[test]
    fn bygone_effigy_slow_dominance_prunes_sow_before_strike() {
        use super::{Edge, prune_dominated_child_edges};
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::engine::{self, Action, SelectionRef};
        use crate::hot::{HotCard, HotMonster, HotPile, HotState, PileId};
        use crate::ids::{CardId, MonsterKind};

        let mut b = CatalogBuilder::new();
        let strike = b
            .intern_reachable(CardIdentity {
                id: CardId::StrikeNecrobinder,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        let sow = b
            .intern_reachable(CardIdentity {
                id: CardId::Sow,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        b.intern_monster(MonsterKind::BygoneEffigy).unwrap();
        let catalog = b.build();

        let mut s0 = HotState::at_defaults();
        s0.hp = 60;
        s0.max_hp = 70;
        s0.energy = 3;
        s0.turn = 1;
        let mut effigy = HotMonster::new(MonsterKind::BygoneEffigy, 127);
        effigy.max_hp = 127;
        s0.monsters_mut().push(effigy);
        s0.piles.set(
            PileId::Hand,
            HotPile::from_cards(vec![
                HotCard {
                    atom: strike,
                    uid: 10,
                    flags: 0,
                },
                HotCard {
                    atom: sow,
                    uid: 11,
                    flags: 0,
                },
            ]),
        );

        let play_strike = Action::Play {
            uid: 10,
            target: Some(0),
            selection: SelectionRef::NONE,
        };
        let play_sow = Action::Play {
            uid: 11,
            target: None,
            selection: SelectionRef::NONE,
        };

        let mut ev = Vec::new();
        let s_strike = engine::apply_action_into(&s0, &catalog, &play_strike, &mut ev).unwrap();
        let s_strike_sow =
            engine::apply_action_into(&s_strike, &catalog, &play_sow, &mut ev).unwrap();
        let s_sow = engine::apply_action_into(&s0, &catalog, &play_sow, &mut ev).unwrap();
        let s_sow_strike =
            engine::apply_action_into(&s_sow, &catalog, &play_strike, &mut ev).unwrap();

        // Strike (6) -> Sow (floor(12 * 1.1) = 13) = 19 dmg -> 108 HP, slow == 2.
        // Sow (12) -> Strike (floor(6 * 1.1) = 6) = 18 dmg -> 109 HP, slow == 2.
        assert_eq!(s_strike_sow.monsters[0].hp, 108);
        assert_eq!(s_sow_strike.monsters[0].hp, 109);
        assert_eq!(s_strike_sow.monsters[0].bygone_effigy_slow(), 2);
        assert_eq!(s_sow_strike.monsters[0].bygone_effigy_slow(), 2);
        assert!(s_strike_sow.strictly_dominates_tactically(&s_sow_strike));
        assert!(!s_sow_strike.strictly_dominates_tactically(&s_strike_sow));

        let root_actions = [play_strike, play_sow, Action::EndTurn];
        let mut transitions = 0u64;

        // After playing Sow first, Strike is strictly dominated by Strike -> Sow and pruned.
        let child_after_sow = [play_strike, Action::EndTurn];
        let mut edges_after_sow = [Edge::default(), Edge::default()];
        prune_dominated_child_edges(
            &s0,
            &s_sow,
            play_sow,
            &root_actions,
            &child_after_sow,
            &mut edges_after_sow,
            &catalog,
            &mut ev,
            &mut transitions,
        );
        assert!(
            edges_after_sow[0].refused,
            "Strike after Sow must be pruned"
        );
        assert!(!edges_after_sow[1].refused, "EndTurn must stay unrefused");

        // After playing Strike first, Sow is NOT dominated and stays unrefused.
        let child_after_strike = [play_sow, Action::EndTurn];
        let mut edges_after_strike = [Edge::default(), Edge::default()];
        prune_dominated_child_edges(
            &s0,
            &s_strike,
            play_strike,
            &root_actions,
            &child_after_strike,
            &mut edges_after_strike,
            &catalog,
            &mut ev,
            &mut transitions,
        );
        assert!(
            !edges_after_strike[0].refused,
            "Sow after Strike must stay unrefused"
        );
        assert!(!edges_after_strike[1].refused);
    }

    #[test]
    fn charge_and_seance_in_place_draw_transforms_dedup_and_never_refuse() {
        use super::{DrawKnowledge, Information, IsmctsParams, search_with_policy};
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::engine::{self, Action, SelectionRef};
        use crate::hot::{HotCard, HotMonster, HotPile, HotState, PileId};
        use crate::ids::{CardId, MonsterKind};
        use crate::ismcts_policy::{HeuristicConfig, HeuristicPolicy};

        let mut b = CatalogBuilder::new();
        let charge_id = CardIdentity {
            id: CardId::Charge,
            upgrade: 1,
            enchantment: None,
        };
        let seance_id = CardIdentity {
            id: CardId::Seance,
            upgrade: 0,
            enchantment: None,
        };
        let strike_id = CardIdentity {
            id: CardId::StrikeRegent,
            upgrade: 0,
            enchantment: None,
        };
        let defend_id = CardIdentity {
            id: CardId::DefendRegent,
            upgrade: 0,
            enchantment: None,
        };
        let infection_id = CardIdentity {
            id: CardId::Infection,
            upgrade: 0,
            enchantment: None,
        };
        let volley_id = CardIdentity {
            id: CardId::Volley,
            upgrade: 1,
            enchantment: None,
        };
        for id in [
            charge_id,
            seance_id,
            strike_id,
            defend_id,
            infection_id,
            volley_id,
        ] {
            b.intern_reachable(id).unwrap();
        }
        let catalog = b.build();
        let atom = |id: CardIdentity| catalog.atom(&id).unwrap();

        let make_state = |hand_card: CardIdentity| {
            let mut s = HotState::at_defaults();
            s.hp = 50;
            s.max_hp = 75;
            s.energy = 3;
            s.exact_piles = true;
            s.next_card_uid = 20;
            s.piles.set(
                PileId::Hand,
                HotPile::from_cards(vec![HotCard {
                    uid: 1,
                    atom: atom(hand_card),
                    flags: 0,
                }]),
            );
            // 6 draw cards: 3 identical Strikes, 1 Defend, 1 Infection, 1 Volley+.
            // Raw ordered pairs for Charge!! = P(6, 2) = 30; distinct unordered multisets = 7.
            s.piles.set(
                PileId::Draw,
                HotPile::from_cards(vec![
                    HotCard {
                        uid: 2,
                        atom: atom(strike_id),
                        flags: 0,
                    },
                    HotCard {
                        uid: 3,
                        atom: atom(defend_id),
                        flags: 0,
                    },
                    HotCard {
                        uid: 4,
                        atom: atom(strike_id),
                        flags: 0,
                    },
                    HotCard {
                        uid: 5,
                        atom: atom(infection_id),
                        flags: 0,
                    },
                    HotCard {
                        uid: 6,
                        atom: atom(volley_id),
                        flags: 0,
                    },
                    HotCard {
                        uid: 7,
                        atom: atom(strike_id),
                        flags: 0,
                    },
                ]),
            );
            let mut m = HotMonster::new(MonsterKind::Mawler, 60);
            m.max_hp = 60;
            s.monsters_mut().push(m);
            s
        };

        let policy = HeuristicPolicy::new(HeuristicConfig {
            use_puct: true,
            ..HeuristicConfig::default()
        });
        let mut params = IsmctsParams::new(Information::Hidden, 64, 42);
        params.dedup_actions = true;
        params.horizon = 8;

        // 1. Charge!!+: play opens pending 2-card draw selection -> zero
        //    UnexplainedDrawInsertion refusals, 30 raw -> 7 deduped options,
        //    and bit-exact invariance across reversed draw pile.
        let s_charge = make_state(charge_id);
        let mut ev = Vec::new();
        let after_charge = engine::apply_action_into(
            &s_charge,
            &catalog,
            &Action::Play {
                uid: 1,
                target: None,
                selection: SelectionRef::NONE,
            },
            &mut ev,
        )
        .unwrap();
        let raw_charge = engine::legal_actions(&after_charge, &catalog);
        assert_eq!(raw_charge.len(), 30);

        let r1 = search_with_policy(
            &after_charge,
            &DrawKnowledge::none(),
            &catalog,
            &params,
            &policy,
            None,
        )
        .unwrap();
        assert!(
            !r1.refusals.contains_key("UnexplainedDrawInsertion"),
            "Charge!! must not refuse with UnexplainedDrawInsertion: {:?}",
            r1.refusals
        );
        assert!(
            !r1.refusals.contains_key("ActionSetDependsOnHiddenState"),
            "deduped Charge!! selections must be hidden-info invariant: {:?}",
            r1.refusals
        );
        assert_eq!(
            r1.root.len(),
            7,
            "P(6,2)=30 collapses to 7 unique multisets"
        );

        // Reversed draw pile yields bit-exact identical search result.
        let mut scrambled = after_charge.clone();
        scrambled.piles.get_mut(PileId::Draw).make_mut().reverse();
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
        assert_eq!(r1.nodes, r2.nodes);

        // 2. Seance: 1-card in-place draw transform -> zero UnexplainedDrawInsertion
        //    refusals and 6 raw -> 4 deduped options.
        let s_seance = make_state(seance_id);
        ev.clear();
        let after_seance = engine::apply_action_into(
            &s_seance,
            &catalog,
            &Action::Play {
                uid: 1,
                target: None,
                selection: SelectionRef::NONE,
            },
            &mut ev,
        )
        .unwrap();
        let rs = search_with_policy(
            &after_seance,
            &DrawKnowledge::none(),
            &catalog,
            &params,
            &policy,
            None,
        )
        .unwrap();
        assert!(
            !rs.refusals.contains_key("UnexplainedDrawInsertion"),
            "Seance must not refuse with UnexplainedDrawInsertion: {:?}",
            rs.refusals
        );
        assert_eq!(rs.root.len(), 4, "6 draw cards collapse to 4 unique types");
    }

    #[test]
    fn hidden_search_auto_widens_seeded_generation_preview_catalog() {
        use super::{DrawKnowledge, Information, IsmctsParams, search_with_policy};
        use crate::boundary::HotBoundary;
        use crate::canonical::{
            CanonicalCardV2, CanonicalRngV2, CanonicalStateV2, STATE_SCHEMA_V2,
        };
        use crate::ismcts_policy::HeuristicPolicy;
        use serde_json::{Value, json};
        use std::collections::BTreeMap;

        let mut player: BTreeMap<String, Value> = BTreeMap::new();
        player.insert("hp".into(), json!(70));
        player.insert("max_hp".into(), json!(75));
        player.insert("reward_card_pool".into(), json!("Defect"));
        player.insert("entropy_card_pool".into(), json!("defect"));
        player.insert(
            "splash_unlock_epochs".into(),
            json!(crate::content_tables::UNLOCK_EPOCH_UNIVERSE_V1101.as_slice()),
        );
        let mut monster: BTreeMap<String, Value> = BTreeMap::new();
        monster.insert("kind".into(), json!("NIBBIT"));
        monster.insert("hp".into(), json!(40));
        monster.insert("max_hp".into(), json!(40));

        let mk = |id: &str, uid: u64| -> CanonicalCardV2 {
            serde_json::from_value(json!({ "id": id, "uid": uid, "upgrade": 0 })).unwrap()
        };
        let mut piles = BTreeMap::new();
        piles.insert(
            "hand".into(),
            vec![
                mk("WHITE_NOISE", 1),
                mk("STRIKE_DEFECT", 2),
                mk("DEFEND_DEFECT", 3),
            ],
        );
        piles.insert(
            "draw".into(),
            vec![mk("STRIKE_DEFECT", 4), mk("DEFEND_DEFECT", 5)],
        );
        piles.insert("discard".into(), Vec::new());

        let mut rng = BTreeMap::new();
        for stream in ["ai", "rng", "sel", "targets", "niche", "generation"] {
            rng.insert(
                stream.into(),
                CanonicalRngV2 {
                    words: [11, 22, 33, 44],
                    counter: 0,
                },
            );
        }
        let doc = CanonicalStateV2 {
            schema: STATE_SCHEMA_V2.into(),
            game_build: Some("v0.115.0".into()),
            player,
            monsters: vec![monster],
            piles,
            rng,
            continuations: Vec::new(),
            refusal: None,
        };
        let exact_cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
        assert!(
            exact_cat.has_seeded_generation_preview(),
            "exact catalog must flag narrow White Noise preview"
        );
        let root = HotBoundary::from_canonical(&doc, &exact_cat).unwrap();
        let policy = HeuristicPolicy::puct();
        let mut params = IsmctsParams::new(Information::Hidden, 64, 7);
        params.horizon = 8;
        let res = search_with_policy(
            &root,
            &DrawKnowledge::none(),
            &exact_cat,
            &params,
            &policy,
            None,
        )
        .unwrap();
        assert!(
            !res.refusals
                .keys()
                .any(|k| k.contains("UnknownMintIdentity")),
            "hidden ISMCTS must auto-widen seeded generation preview without UnknownMintIdentity: {:?}",
            res.refusals
        );
        assert!(res.iterations == 64);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn batched_search_b1_is_bit_exact_with_unbatched_across_modes() {
        use super::{
            BatchSearchConfig, DrawKnowledge, Information, IsmctsParams, LeafValueAnneal,
            RootSearchMode, SearchBudget, search_with_batched_policy, search_with_policy_budget,
        };
        use crate::boundary::HotBoundary;
        use crate::canonical::{
            CanonicalCardV2, CanonicalRngV2, CanonicalStateV2, STATE_SCHEMA_V2,
        };
        use crate::entity_policy::{
            EntityPolicyConfig, EntityTransformerPolicy, EntityTransformerWeights,
        };
        use serde_json::{Value, json};
        use std::collections::BTreeMap;
        use std::sync::Arc;

        let mut player: BTreeMap<String, Value> = BTreeMap::new();
        player.insert("hp".into(), json!(60));
        player.insert("max_hp".into(), json!(75));
        let mut monster: BTreeMap<String, Value> = BTreeMap::new();
        monster.insert("kind".into(), json!("NIBBIT"));
        monster.insert("hp".into(), json!(45));
        monster.insert("max_hp".into(), json!(45));

        let mk = |id: &str, uid: u64| -> CanonicalCardV2 {
            serde_json::from_value(json!({ "id": id, "uid": uid, "upgrade": 0 })).unwrap()
        };
        let mut piles = BTreeMap::new();
        piles.insert(
            "hand".into(),
            vec![
                mk("STRIKE_IRONCLAD", 1),
                mk("DEFEND_IRONCLAD", 2),
                mk("BASH", 3),
                mk("STRIKE_IRONCLAD", 4),
            ],
        );
        piles.insert(
            "draw".into(),
            vec![
                mk("STRIKE_IRONCLAD", 5),
                mk("DEFEND_IRONCLAD", 6),
                mk("DEFEND_IRONCLAD", 7),
                mk("STRIKE_IRONCLAD", 8),
            ],
        );
        piles.insert("discard".into(), Vec::new());

        let mut rng = BTreeMap::new();
        for stream in ["ai", "rng", "sel", "targets", "niche", "generation"] {
            rng.insert(
                stream.into(),
                CanonicalRngV2 {
                    words: [101, 202, 303, 404],
                    counter: 0,
                },
            );
        }
        let doc = CanonicalStateV2 {
            schema: STATE_SCHEMA_V2.into(),
            game_build: Some("v0.115.0".into()),
            player,
            monsters: vec![monster],
            piles,
            rng,
            continuations: Vec::new(),
            refusal: None,
        };
        let cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
        let root = HotBoundary::from_canonical(&doc, &cat).unwrap();
        let weights = Arc::new(EntityTransformerWeights::deterministic_test_weights(
            32, 1, 2, 64,
        ));

        let cases: &[(&str, f64, bool, RootSearchMode, Option<LeafValueAnneal>)] = &[
            ("standard_lw1", 1.0, false, RootSearchMode::Standard, None),
            (
                "standard_lw05_rollout",
                0.5,
                false,
                RootSearchMode::Standard,
                None,
            ),
            (
                "crn_seq_halving_gumbel",
                0.5,
                true,
                RootSearchMode::SequentialHalving {
                    max_considered: 4,
                    c_visit: 50.0,
                    c_scale: 1.0,
                    gumbel_scale: 1.0,
                },
                Some(LeafValueAnneal {
                    start_iter: 1,
                    end_iter: 48,
                    end_weight: 0.25,
                }),
            ),
            (
                "crn_completed_q",
                1.0,
                true,
                RootSearchMode::CompletedQ {
                    c_visit: 50.0,
                    c_scale: 1.0,
                    q_shrink: 2.0,
                },
                None,
            ),
        ];

        for &(label, lw, root_crn, root_mode, anneal) in cases {
            let cfg = EntityPolicyConfig {
                puct_c: 1.5,
                prior_temp: 3.5,
                fpu_reduction: 0.25,
                leaf_value_weight: lw,
                rollout_temp: 0.5,
                value_scale: 1.0,
            };
            let pol = EntityTransformerPolicy::new(Arc::clone(&weights), cfg, None);
            let mut params = IsmctsParams::new(Information::Hidden, 48, 777);
            params.horizon = 8;
            params.root_crn = root_crn;
            params.root_mode = root_mode;
            params.leaf_value_anneal = anneal;
            let budget = SearchBudget::default();
            let base = search_with_policy_budget(
                &root,
                &DrawKnowledge::none(),
                &cat,
                &params,
                &pol,
                budget,
            )
            .unwrap();
            let batched = search_with_batched_policy(
                &root,
                &DrawKnowledge::none(),
                &cat,
                &params,
                &pol,
                budget,
                BatchSearchConfig {
                    leaf_batch_size: 1,
                    virtual_loss: 1.0,
                },
            )
            .unwrap();

            assert_eq!(base.iterations, batched.iterations, "{label}: iterations");
            assert_eq!(
                base.transitions, batched.transitions,
                "{label}: transitions"
            );
            assert_eq!(base.nodes, batched.nodes, "{label}: nodes");
            assert_eq!(
                base.receipt_nodes, batched.receipt_nodes,
                "{label}: receipts"
            );
            assert_eq!(
                base.recommended, batched.recommended,
                "{label}: recommended"
            );
            assert_eq!(base.root.len(), batched.root.len(), "{label}: root len");
            for (a, b) in base.root.iter().zip(batched.root.iter()) {
                assert_eq!(a.action, b.action, "{label}: action");
                assert_eq!(a.visits, b.visits, "{label}: visits");
                assert_eq!(a.mean.to_bits(), b.mean.to_bits(), "{label}: mean bits");
                assert_eq!(a.ci95.to_bits(), b.ci95.to_bits(), "{label}: ci95 bits");
                assert_eq!(
                    a.win_rate.to_bits(),
                    b.win_rate.to_bits(),
                    "{label}: win_rate bits"
                );
                assert_eq!(
                    a.mean_final_hp.to_bits(),
                    b.mean_final_hp.to_bits(),
                    "{label}: mean_final_hp bits"
                );
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn batched_search_b16_batches_leaves_and_converges_with_b1() {
        use super::{
            BatchSearchConfig, BatchedLeafPolicy, DrawKnowledge, Information, IsmctsParams,
            LeafEval, RootSearchMode, SearchBudget, search_with_batched_policy,
        };
        use crate::boundary::HotBoundary;
        use crate::canonical::{
            CanonicalCardV2, CanonicalRngV2, CanonicalStateV2, STATE_SCHEMA_V2,
        };
        use crate::catalog::Catalog;
        use crate::engine::Action;
        use crate::entity_policy::{
            EntityObs, EntityPolicyConfig, EntityTransformerPolicy, EntityTransformerWeights,
        };
        use crate::hidden::PolicyRng;
        use crate::hot::HotState;
        use crate::ismcts::PotionHoldback;
        use crate::ismcts_policy::{IsmctsPolicy, NodeEvaluation};
        use serde_json::{Value, json};
        use std::collections::BTreeMap;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingBatchedPolicy {
            inner: EntityTransformerPolicy,
            batch_calls: AtomicUsize,
            total_leaves: AtomicUsize,
            max_batch: AtomicUsize,
        }

        impl IsmctsPolicy for CountingBatchedPolicy {
            fn uses_puct(&self) -> bool {
                self.inner.uses_puct()
            }
            fn puct_c(&self) -> f64 {
                self.inner.puct_c()
            }
            fn fpu_reduction(&self) -> f64 {
                self.inner.fpu_reduction()
            }
            fn leaf_value_weight(&self) -> f64 {
                self.inner.leaf_value_weight()
            }
            fn on_search_start_with_costs(&self, costs: &[f32]) {
                self.inner.on_search_start_with_costs(costs);
            }
            fn rollout_action(
                &self,
                state: &HotState,
                catalog: &Catalog,
                actions: &[Action],
                end_weight: f64,
                rng: &mut PolicyRng,
            ) -> Action {
                self.inner
                    .rollout_action(state, catalog, actions, end_weight, rng)
            }
        }

        impl BatchedLeafPolicy for CountingBatchedPolicy {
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
                self.inner.encode_leaf(
                    state,
                    know,
                    catalog,
                    actions,
                    initial_enemy_hp,
                    holdback,
                    drinks_used,
                )
            }
            fn evaluate_batch(&self, leaves: &[EntityObs]) -> Vec<LeafEval> {
                self.batch_calls.fetch_add(1, Ordering::Relaxed);
                self.total_leaves.fetch_add(leaves.len(), Ordering::Relaxed);
                self.max_batch.fetch_max(leaves.len(), Ordering::Relaxed);
                self.inner.evaluate_batch(leaves)
            }
            fn leaf_to_node_eval(&self, actions: &[Action], leaf: &LeafEval) -> NodeEvaluation {
                self.inner.leaf_to_node_eval(actions, leaf)
            }
        }

        let mut player: BTreeMap<String, Value> = BTreeMap::new();
        player.insert("hp".into(), json!(60));
        player.insert("max_hp".into(), json!(75));
        let mut monster: BTreeMap<String, Value> = BTreeMap::new();
        monster.insert("kind".into(), json!("NIBBIT"));
        monster.insert("hp".into(), json!(45));
        monster.insert("max_hp".into(), json!(45));
        let mk = |id: &str, uid: u64| -> CanonicalCardV2 {
            serde_json::from_value(json!({ "id": id, "uid": uid, "upgrade": 0 })).unwrap()
        };
        let mut piles = BTreeMap::new();
        piles.insert(
            "hand".into(),
            vec![
                mk("STRIKE_IRONCLAD", 1),
                mk("DEFEND_IRONCLAD", 2),
                mk("BASH", 3),
                mk("STRIKE_IRONCLAD", 4),
            ],
        );
        piles.insert(
            "draw".into(),
            vec![
                mk("STRIKE_IRONCLAD", 5),
                mk("DEFEND_IRONCLAD", 6),
                mk("DEFEND_IRONCLAD", 7),
                mk("STRIKE_IRONCLAD", 8),
            ],
        );
        piles.insert("discard".into(), Vec::new());
        let mut rng = BTreeMap::new();
        for stream in ["ai", "rng", "sel", "targets", "niche", "generation"] {
            rng.insert(
                stream.into(),
                CanonicalRngV2 {
                    words: [11, 22, 33, 44],
                    counter: 0,
                },
            );
        }
        let doc = CanonicalStateV2 {
            schema: STATE_SCHEMA_V2.into(),
            game_build: Some("v0.115.0".into()),
            player,
            monsters: vec![monster],
            piles,
            rng,
            continuations: Vec::new(),
            refusal: None,
        };
        let cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
        let root = HotBoundary::from_canonical(&doc, &cat).unwrap();
        let weights = Arc::new(EntityTransformerWeights::deterministic_test_weights(
            32, 1, 2, 64,
        ));
        let cfg = EntityPolicyConfig {
            puct_c: 1.5,
            prior_temp: 3.5,
            fpu_reduction: 0.25,
            leaf_value_weight: 1.0,
            rollout_temp: 0.5,
            value_scale: 1.0,
        };

        let make_pol = || CountingBatchedPolicy {
            inner: EntityTransformerPolicy::new(Arc::clone(&weights), cfg.clone(), None),
            batch_calls: AtomicUsize::new(0),
            total_leaves: AtomicUsize::new(0),
            max_batch: AtomicUsize::new(0),
        };

        let mut params = IsmctsParams::new(Information::Hidden, 160, 12345);
        params.horizon = 10;
        params.root_crn = true;
        params.root_mode = RootSearchMode::SequentialHalving {
            max_considered: 4,
            c_visit: 50.0,
            c_scale: 1.0,
            gumbel_scale: 0.0,
        };

        let p1 = make_pol();
        let r1 = search_with_batched_policy(
            &root,
            &DrawKnowledge::none(),
            &cat,
            &params,
            &p1,
            SearchBudget::default(),
            BatchSearchConfig {
                leaf_batch_size: 1,
                virtual_loss: 1.0,
            },
        )
        .unwrap();

        let p16 = make_pol();
        let r16 = search_with_batched_policy(
            &root,
            &DrawKnowledge::none(),
            &cat,
            &params,
            &p16,
            SearchBudget::default(),
            BatchSearchConfig {
                leaf_batch_size: 16,
                virtual_loss: 1.0,
            },
        )
        .unwrap();

        assert_eq!(r1.iterations, 160);
        assert_eq!(r16.iterations, 160);
        let calls1 = p1.batch_calls.load(Ordering::Relaxed);
        let calls16 = p16.batch_calls.load(Ordering::Relaxed);
        let max_b16 = p16.max_batch.load(Ordering::Relaxed);
        assert!(
            max_b16 >= 4,
            "B=16 search must form multi-leaf batches (got max_batch={max_b16})"
        );
        assert!(
            calls16 * 4 <= calls1,
            "B=16 search must sharply reduce batch RPC calls (calls16={calls16} vs calls1={calls1})"
        );
        // Total root visits must match iterations (zero leaked virtual loss).
        let v16: u64 = r16.root.iter().map(|s| s.visits).sum();
        assert_eq!(v16, 160);
        // Root Q values should converge closely between B=1 and B=16.
        let q1 = r1.root.first().unwrap().mean;
        let q16 = r16.root.first().unwrap().mean;
        assert!(
            (q1 - q16).abs() < 0.20,
            "B=1 vs B=16 top-action Q diverged too far: q1={q1:.4} vs q16={q16:.4}"
        );
    }

    #[test]
    fn relic_counter_exit_bonus_reads_counters_and_shifts_terminal_reward() {
        use super::{BattlewornObjective, HotState, relic_counter_exit_hp_bonus, terminal_reward};
        let mut s = HotState::at_defaults();
        s.hp = 60;
        s.max_hp = 80;
        s.history.over = true;
        s.fanouts.set_pen_nib(9);
        assert_eq!(s.persistent_relic_counter("RELIC.PEN_NIB"), Some(9));
        assert_eq!(s.persistent_relic_counter("RELIC.BURNING_BLOOD"), None);

        // Empty bonus table -> zero shift (bit-identical default).
        assert_eq!(relic_counter_exit_hp_bonus(&s, &[]), 0.0);

        // Non-empty table gives exact HP bonus for counter 9 vs counter 0.
        let mut table = vec![0.0f32; 10];
        table[9] = 8.0;
        let bonuses = vec![("RELIC.PEN_NIB".to_string(), table)];
        let bonus = relic_counter_exit_hp_bonus(&s, &bonuses);
        assert!((bonus - 8.0).abs() < 1e-6);

        let bw = BattlewornObjective::of_root(&s);
        let r_base = terminal_reward(&s, 20, bw, 0, 0.0, 0.5);
        let r_setup = terminal_reward(&s, 20, bw, 0, -bonus, 0.5);
        assert!(
            r_setup > r_base,
            "counter-9 exit bonus must raise terminal win reward ({r_setup} <= {r_base})"
        );
        s.fanouts.set_pen_nib(0);
        assert_eq!(relic_counter_exit_hp_bonus(&s, &bonuses), 0.0);
    }
}

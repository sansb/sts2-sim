//! Deck output per turn (#4066): how much damage or block a deck puts out on
//! each of its first turns, as a distribution over shuffles.
//!
//! # The vacuum
//!
//! The target is the game's own training dummy: the Battleworn Dummy event's
//! `BattleFriendV1`, whose `GenerateMoveStateMachine` is a lone
//! `NOTHING_MOVE` (see [`crate::engine::monsters`]'s
//! `battleworn_roster_is_valid`), so it never attacks, blocks or debuffs. The
//! deck is opened against it by the ordinary opening, from the save's own
//! entry facts with the encounter replaced, so relics, Innate, the deal and
//! every turn start are the certified engine's.
//!
//! Two edits make the dummy a vacuum rather than the event's fight. Neither
//! is native, and both only remove ways the fight could end:
//!
//! * its HP is raised to [`DUMMY_HP`] at the root, so no turn's damage is cut
//!   short by a kill;
//! * its `BattlewornDummyTimeLimitPower` is set back to its starting 3 before
//!   every turn, so it never escapes on its timer.
//!
//! # Sampling
//!
//! Each sample is the same fight with every combat RNG stream reseeded
//! (words from the sample's seed, counters kept), then opened. That varies the
//! opening shuffle, every reshuffle and every random effect inside a turn, by
//! the native code that draws them.
//!
//! # A turn
//!
//! Each turn is a depth-first search over the turn's actions, ending when the
//! turn advances (typically at `EndTurn`), that maximizes the turn's output.
//! Potions are not used. Turn 1 includes combat-opening output (pre-hook block
//! seeds such as Anchor, combat-start/turn-1-start relic & power hooks such as
//! Festive Popper, Mercury Hourglass, Sai and Diamond Diadem, and Turn-1
//! AutoPre plays such as Imbued and Whispering Earring). Turn-advancing
//! transitions split events at `begin_player_turn_inner`: end-of-turn and
//! enemy-phase effects (Poison's tick on the dummy, Plating, Orichalcum, an
//! orb's end-of-turn passive) count for the ending turn, while the next turn's
//! start-of-turn effects (Horn Cleat, Captain's Wheel, Mercury Hourglass, Sai,
//! Loop, Mayhem, BlockNextTurn) are excluded from the ending turn's ranking and
//! carried forward to the next turn. Damage is every `MonsterDamaged` amount,
//! blocked and unblocked; block is every `PlayerBlockGained` amount.
//!
//! The search sees the sampled world, so a turn that draws knows what it
//! draws. That makes a drawing turn's value an upper bound on what a player
//! could plan for. The line it finds is played, and the next turn starts from
//! where it ended.
//!
//! [`TurnPolicy::SetupFirst`] ranks a turn's lines first by how many Power
//! cards they play, then by output: the deck sets itself up whenever it can,
//! so its early turns show the cost of setting up and its later turns the
//! payoff. [`TurnPolicy::AllIn`] ranks by output alone.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::catalog::Catalog;
use crate::engine::{self, Action, CombatOutput, Event, SelectionAnswer};
use crate::entry::document::EntryDocument;
use crate::entry::opening::{VacuumOpenError, VacuumSampleOpener};
use crate::hot::{HotState, PileId};
use crate::ids::PowerId;
use crate::powers::SlotWire;
use crate::rng::Xoshiro256StarStar;

/// Wire schema identifier of the report.
pub const DECK_OUTPUT_SCHEMA_V1: &str = "sts-sim-deck-output-v1";

/// The encounter the vacuum opens against.
pub const DUMMY_ENCOUNTER: &str = "ENCOUNTER.BATTLEWORN_DUMMY_EVENT_V1_ENCOUNTER";

/// The encounter the entry is rooted as before [`deck_output`] swaps in the
/// dummy: any map combat. Rooted as [`DUMMY_ENCOUNTER`] itself, the entry
/// takes the Battleworn Dummy event's path (`entry::event_combat`): the HP
/// after the event's option, and a refusal for every relic that listens to
/// entering the event's room (Planisphere, Winged Boots). That path is how the
/// event's fight starts, not part of the deck, and the vacuum measures the
/// deck at the save's own HP. Only `hp_entering` reads the encounter
/// (`entry::entry_document`), so the swap leaves every other fact the same.
const ROOT_ENCOUNTER: &str = "ENCOUNTER.TOADPOLES_WEAK";

/// The dummy's HP at the root: far above any deck's output over
/// [`MAX_TURNS`] turns.
pub const DUMMY_HP: i32 = 1_000_000;

/// The dummy timer's starting amount (`BATTLEWORN_TIME_LIMIT`).
const DUMMY_TIMER: i32 = 3;

/// The most turns one request may measure.
pub const MAX_TURNS: u16 = 12;

/// The most samples one request may take.
pub const MAX_SAMPLES: u32 = 10_000;

/// What a turn maximizes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum OutputObjective {
    /// Damage dealt to the dummy.
    Damage,
    /// Block gained by the player.
    Block,
}

/// How a turn's lines are ranked.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TurnPolicy {
    /// Most Power cards played, then most output.
    SetupFirst,
    /// Most output.
    AllIn,
}

/// One request.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckOutputParams {
    pub objective: OutputObjective,
    pub policy: TurnPolicy,
    /// Shuffles sampled.
    pub samples: u32,
    /// Turns measured per sample, from turn 1.
    pub turns: u16,
    pub seed: u64,
    /// Search nodes one turn may expand before it plays out the rest of the
    /// turn by ending it. A turn that hits it is counted in the report.
    #[serde(default = "default_max_nodes")]
    pub max_nodes_per_turn: u64,
}

fn default_max_nodes() -> u64 {
    2_000
}

/// One turn's gain, in the policy's ranking terms.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Gain {
    powers: i32,
    output: i64,
}

impl Gain {
    fn from_output(output: CombatOutput, objective: OutputObjective) -> Self {
        Self {
            powers: output.powers,
            output: match objective {
                OutputObjective::Damage => output.damage,
                OutputObjective::Block => output.block,
            },
        }
    }

    fn add(self, other: Self) -> Self {
        Self {
            powers: self.powers + other.powers,
            output: self.output + other.output,
        }
    }

    fn better_than(self, other: Self, policy: TurnPolicy) -> bool {
        match policy {
            TurnPolicy::SetupFirst => (self.powers, self.output) > (other.powers, other.output),
            TurnPolicy::AllIn => self.output > other.output,
        }
    }
}

/// Split one action's events into `(current_turn_gain, next_turn_start_gain)`.
///
/// `next_turn_output` is the exact combat output recorded inside
/// `begin_player_turn_inner` for the next player turn (before `Event::TurnBegan`,
/// which the engine emits only after AutoPre finishes). Events before
/// `begin_player_turn_inner` belong to the current turn; events inside
/// `begin_player_turn_inner` belong to the next turn.
fn split_gain(
    events: &[Event],
    next_turn_output: CombatOutput,
    catalog: &Catalog,
    objective: OutputObjective,
) -> (Gain, Gain) {
    let total = engine::output_of_events(events, catalog);
    debug_assert!(
        total.damage >= next_turn_output.damage
            && total.block >= next_turn_output.block
            && total.powers >= next_turn_output.powers,
        "next-turn output {next_turn_output:?} exceeded total transition output {total:?}",
    );
    let current = CombatOutput {
        damage: total.damage.saturating_sub(next_turn_output.damage),
        block: total.block.saturating_sub(next_turn_output.block),
        powers: total.powers.saturating_sub(next_turn_output.powers),
    };
    (
        Gain::from_output(current, objective),
        Gain::from_output(next_turn_output, objective),
    )
}

/// The Fx multiply-rotate hash: a turn's memo key needs speed, not
/// resistance to chosen inputs.
#[derive(Default)]
struct FxHasher(u64);

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.write_u64(u64::from_le_bytes(chunk.try_into().expect("eight bytes")));
        }
        for &byte in chunks.remainder() {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_u64(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn write_u8(&mut self, n: u8) {
        self.write_u64(u64::from(n));
    }

    fn write_u16(&mut self, n: u16) {
        self.write_u64(u64::from(n));
    }

    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }

    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

fn key(state: &HotState) -> u64 {
    let mut hasher = FxHasher::default();
    state.hash(&mut hasher);
    hasher.finish()
}

/// One turn's search.
struct TurnSearch<'a> {
    catalog: &'a Catalog,
    objective: OutputObjective,
    policy: TurnPolicy,
    max_nodes: u64,
    nodes: u64,
    truncated: bool,
    memo: HashMap<u64, (Gain, Action, bool)>,
}

impl TurnSearch<'_> {
    /// The turn's choices: every legal action but a potion, with copies of
    /// one card collapsed. Two hand cards with the same atom, flags and
    /// instance state are interchangeable, so playing (or choosing) either
    /// leads to states that differ only in which uid went where; only the
    /// first is searched.
    fn actions(&self, state: &HotState) -> Vec<Action> {
        let hand = state.piles.get(PileId::Hand).as_slice();
        let identity = |uid: u32| {
            hand.iter()
                .find(|card| card.uid == uid)
                .map(|card| (card.atom, card.flags, state.card_states.get(uid)))
        };
        let mut seen = Vec::new();
        let actions: Vec<Action> = engine::legal_actions_without_potions(state, self.catalog)
            .into_iter()
            .filter(|action| match *action {
                Action::UsePotion { .. } => false,
                Action::Play {
                    uid,
                    target,
                    selection,
                } if selection.get().is_none() => match identity(uid) {
                    Some(card) => {
                        let shape = (0u8, card, target);
                        if seen.contains(&shape) {
                            false
                        } else {
                            seen.push(shape);
                            true
                        }
                    }
                    None => true,
                },
                Action::Select {
                    answer: SelectionAnswer::CardUid(uid),
                } => match identity(uid) {
                    Some(card) => {
                        let shape = (1u8, card, None);
                        if seen.contains(&shape) {
                            false
                        } else {
                            seen.push(shape);
                            true
                        }
                    }
                    None => true,
                },
                _ => true,
            })
            .collect();
        if !actions.is_empty() || state.pending.is_none() {
            return actions;
        }
        // When a pending ordinal selection exceeds
        // `MAX_ENUMERATED_SELECTION_ORDINALS` (e.g., Gambling Chip with 8+
        // cards in hand), `legal_actions_without_potions` returns empty to
        // avoid allocating millions of actions. Probe `action_is_offered` in
        // O(1) memory to recover a bounded set of exact legal ordinals
        // (keep-all `0`, small prefixes `1..=15`, and max ordinal `count - 1`).
        let offered = |ordinal: u32| {
            engine::action_is_offered(
                state,
                self.catalog,
                &Action::Select {
                    answer: SelectionAnswer::OptionIndex(ordinal),
                },
            )
        };
        if !offered(0) {
            return actions;
        }
        let mut lo = 0u32;
        let mut hi = u32::MAX;
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            if offered(mid) {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let max_ordinal = lo;
        let mut probed: Vec<Action> = (0..=max_ordinal.min(15))
            .map(|ordinal| Action::Select {
                answer: SelectionAnswer::OptionIndex(ordinal),
            })
            .collect();
        if max_ordinal > 15 {
            probed.push(Action::Select {
                answer: SelectionAnswer::OptionIndex(max_ordinal),
            });
        }
        probed
    }

    /// The best gain from `state` to the end of its turn.
    ///
    /// Uses an explicit heap-allocated DFS stack so deep combo turns never
    /// overflow wasm32's 1 MiB call stack (`28_11_2026_1P f2–f3`). Refused
    /// child branches are pruned when another legal line exists, and any
    /// surviving line strictly beats a fight-ending (`history.over`) line.
    /// If every legal line ends the fight (e.g. unavoidable self-lethal Doom
    /// or HP loss at low arrival HP, or killing the dummy), the best terminal
    /// line is returned so `deck_output` records the turn's output and zeroes
    /// remaining turns instead of refusing the sample.
    fn best(&mut self, root: &HotState) -> Result<Gain, String> {
        struct DfsFrame {
            state: HotState,
            state_key: u64,
            actions: Vec<Action>,
            next_index: usize,
            best: Option<(Gain, Action)>,
            best_terminal: Option<(Gain, Action)>,
            refused: Option<String>,
            pending_child: Option<(Action, Gain)>,
        }

        let make_frame = |this: &mut Self, state: HotState, state_key: u64| {
            this.nodes += 1;
            let mut actions = this.actions(&state);
            if this.nodes > this.max_nodes {
                // Out of budget: prefer ending the turn immediately if legal;
                // the loop stops as soon as one valid line completes.
                this.truncated = true;
                if let Some(end) = actions.iter().position(|a| matches!(a, Action::EndTurn)) {
                    actions.swap(0, end);
                }
            }
            DfsFrame {
                state,
                state_key,
                actions,
                next_index: 0,
                best: None,
                best_terminal: None,
                refused: None,
                pending_child: None,
            }
        };

        let root_key = key(root);
        if let Some((gain, _, _)) = self.memo.get(&root_key) {
            return Ok(*gain);
        }
        let mut stack = vec![make_frame(self, root.clone(), root_key)];
        while let Some(frame) = stack.last_mut() {
            if frame.next_index < frame.actions.len() {
                if (frame.best.is_some() || frame.best_terminal.is_some())
                    && self.nodes > self.max_nodes
                {
                    self.truncated = true;
                    frame.next_index = frame.actions.len();
                    continue;
                }
                let action = frame.actions[frame.next_index];
                frame.next_index += 1;
                let (transition, next_turn_output) =
                    match engine::apply_action_with_turn_split(&frame.state, self.catalog, &action)
                    {
                        Ok(transition) => transition,
                        Err(error) => {
                            frame.refused.get_or_insert_with(|| format!("{error:?}"));
                            continue;
                        }
                    };
                let (immediate, _) = split_gain(
                    &transition.events,
                    next_turn_output,
                    self.catalog,
                    self.objective,
                );
                if transition.state.history.over {
                    if frame
                        .best_terminal
                        .is_none_or(|(held, _)| immediate.better_than(held, self.policy))
                    {
                        frame.best_terminal = Some((immediate, action));
                    }
                    continue;
                }
                if transition.state.turn != frame.state.turn {
                    if frame
                        .best
                        .is_none_or(|(held, _)| immediate.better_than(held, self.policy))
                    {
                        frame.best = Some((immediate, action));
                    }
                    continue;
                }
                let child_key = key(&transition.state);
                if let Some((child_gain, _, survived)) = self.memo.get(&child_key).copied() {
                    let gain = immediate.add(child_gain);
                    let slot = if survived {
                        &mut frame.best
                    } else {
                        &mut frame.best_terminal
                    };
                    if slot.is_none_or(|(held, _)| gain.better_than(held, self.policy)) {
                        *slot = Some((gain, action));
                    }
                    continue;
                }
                if stack.iter().any(|ancestor| ancestor.state_key == child_key) {
                    continue;
                }
                stack.last_mut().expect("non-empty DFS stack").pending_child =
                    Some((action, immediate));
                let child_frame = make_frame(self, transition.state, child_key);
                stack.push(child_frame);
            } else {
                let finished = stack.pop().expect("non-empty DFS stack");
                let result = match (finished.best, finished.best_terminal) {
                    (Some((gain, action)), _) => {
                        self.memo.insert(finished.state_key, (gain, action, true));
                        Ok((gain, true))
                    }
                    (None, Some((gain, action))) => {
                        self.memo.insert(finished.state_key, (gain, action, false));
                        Ok((gain, false))
                    }
                    (None, None) => Err(finished
                        .refused
                        .unwrap_or_else(|| "no legal action".to_string())),
                };
                if let Some(parent) = stack.last_mut() {
                    let (action, immediate) = parent
                        .pending_child
                        .take()
                        .expect("parent recorded pending_child before push");
                    match result {
                        Ok((child_gain, survived)) => {
                            let gain = immediate.add(child_gain);
                            let slot = if survived {
                                &mut parent.best
                            } else {
                                &mut parent.best_terminal
                            };
                            if slot.is_none_or(|(held, _)| gain.better_than(held, self.policy)) {
                                *slot = Some((gain, action));
                            }
                        }
                        Err(reason) => {
                            parent.refused.get_or_insert(reason);
                        }
                    }
                } else {
                    return result.map(|(gain, _)| gain);
                }
            }
        }
        Err("no legal action".to_string())
    }

    /// Play the best line from `state` through its turn-advancing action,
    /// returning `(next_state, current_turn_gain, next_turn_start_gain)`.
    fn play(&self, mut state: HotState) -> Result<(HotState, Gain, Gain), String> {
        let start_turn = state.turn;
        let mut total = Gain::default();
        loop {
            let Some((_, action, _)) = self.memo.get(&key(&state)).copied() else {
                return Err("searched line left the memo".to_string());
            };
            let (transition, next_turn_output) =
                engine::apply_action_with_turn_split(&state, self.catalog, &action)
                    .map_err(|e| format!("{e:?}"))?;
            let (immediate, next_start) = split_gain(
                &transition.events,
                next_turn_output,
                self.catalog,
                self.objective,
            );
            total = total.add(immediate);
            state = transition.state;
            if state.turn != start_turn || state.history.over {
                return Ok((state, total, next_start));
            }
        }
    }
}

/// The entry facts with every combat stream reseeded for one sample.
fn reseeded(entry: &EntryDocument, seed: u64, sample: u32) -> EntryDocument {
    let mut entry = entry.clone();
    for (index, stream) in entry.streams.values_mut().enumerate() {
        let mixed =
            seed ^ (u64::from(sample) << 32) ^ (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let words = Xoshiro256StarStar::from_seed(mixed).words;
        stream.s0 = words[0];
        stream.s1 = words[1];
        stream.s2 = words[2];
        stream.s3 = words[3];
    }
    if let Some(stream) = entry.non_combat_generation.as_mut() {
        let mixed = seed
            ^ (u64::from(sample) << 32)
            ^ (entry.streams.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let words = Xoshiro256StarStar::from_seed(mixed).words;
        stream.s0 = words[0];
        stream.s1 = words[1];
        stream.s2 = words[2];
        stream.s3 = words[3];
    }
    entry
}

/// Reset the dummy's timer before each turn so it never escapes on turn 3.
fn reset_timer(state: &mut HotState) {
    if let Some(dummy) = state.monsters_mut().first_mut() {
        dummy
            .powers
            .set(PowerId::BattlewornTimeLimit, SlotWire::Int, DUMMY_TIMER);
    }
}

/// Symmetric nearest-rank percentile of an ascending slice: always returns an
/// observed value, and `p` and `100 - p` index equal distances from the ends.
/// Halfway ties (such as `p = 50` on an even-length slice) round up via
/// `f64::round` to the upper middle value; odd sample counts (such as the
/// default 101) have a single exact middle value.
fn percentile(sorted: &[i64], p: f64) -> i64 {
    if sorted.is_empty() {
        return 0;
    }
    let index = ((p / 100.0) * (sorted.len() - 1) as f64).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

/// Measure `entry`'s deck against the dummy. `entry` is the save's entry
/// facts; its encounter is replaced here.
pub fn deck_output(entry: &EntryDocument, params: &DeckOutputParams) -> Result<Value, String> {
    if params.samples == 0 || params.samples > MAX_SAMPLES {
        return Err(format!("samples must be in 1..={MAX_SAMPLES}"));
    }
    if params.turns == 0 || params.turns > MAX_TURNS {
        return Err(format!("turns must be in 1..={MAX_TURNS}"));
    }
    let mut entry = entry.clone();
    entry.encounter_id = DUMMY_ENCOUNTER.to_string();
    // The vacuum is a monster room on a monster point, whatever point the save
    // stood on. On a `?` point Planisphere's room-entry heal would run first,
    // and the opening refuses it unless the point resolved into its own
    // scheduled fight, which the dummy never is. That heal is the room's, not
    // the deck's.
    entry.map_point_type = Some("monster".to_string());
    // The vacuum opens against the Battleworn Dummy (whose HP is overwritten to
    // DUMMY_HP), never a Fur Coat-marked map room. Mark Fur Coat inactive when
    // owned so rebuilt floor saves without Fur Coat's map-coordinate props open
    // cleanly without firing a room-entry refusal.
    if entry
        .relic_entry
        .relics_entering
        .iter()
        .any(|id| id == "RELIC.FUR_COAT")
    {
        entry.relic_entry.fur_coat_active = Some(false);
    }
    // Potions are never used in the vacuum (`Action::UsePotion` is excluded),
    // and the only combat mechanic that observes held potions without drinking
    // them is Belt Buckle (+2 Dexterity while the belt is empty). Stripping
    // held potions when Belt Buckle is not owned avoids interning unused
    // generation-potion closures (Colorless Potion, Entropic Brew, Orobic
    // Acid, etc.) and spurious held-potion refusals while keeping Belt Buckle
    // exact.
    if !entry
        .relic_entry
        .relics_entering
        .iter()
        .any(|id| id == "RELIC.BELT_BUCKLE")
    {
        entry.belt.slots.clear();
    }
    let turns = usize::from(params.turns);
    let mut outputs: Vec<Vec<i64>> = vec![Vec::new(); turns];
    let mut powers: Vec<i64> = vec![0; turns];
    let mut truncated_turns = 0u64;
    let mut max_nodes = 0u64;
    let mut total_nodes = 0u64;
    let mut refusals: Vec<(u32, String)> = Vec::new();
    let mut opener = VacuumSampleOpener::default();

    for sample in 0..params.samples {
        let (catalog, mut state, opening_output) =
            match opener.open_sample(&reseeded(&entry, params.seed, sample), DUMMY_HP) {
                Ok(opened) => opened,
                Err(VacuumOpenError::Deterministic(reason)) => {
                    for remaining in sample..params.samples {
                        refusals.push((remaining, reason.clone()));
                    }
                    break;
                }
                Err(VacuumOpenError::PerSample(reason)) => {
                    refusals.push((sample, reason));
                    continue;
                }
            };
        let mut carried_start_gain = Gain::from_output(opening_output, params.objective);
        let mut row = Vec::with_capacity(turns);
        let mut row_powers = Vec::with_capacity(turns);
        let mut failed = None;
        for _ in 0..turns {
            if state.history.over {
                // Fight ended during the opening (turn 1) or during this turn's
                // start-of-turn hooks: credit the carried start gain to this
                // turn and zero all remaining turns cleanly.
                row.push(carried_start_gain.output);
                row_powers.push(i64::from(carried_start_gain.powers));
                carried_start_gain = Gain::default();
                while row.len() < turns {
                    row.push(0);
                    row_powers.push(0);
                }
                break;
            }
            reset_timer(&mut state);
            let mut search = TurnSearch {
                catalog: &catalog,
                objective: params.objective,
                policy: params.policy,
                max_nodes: params.max_nodes_per_turn,
                nodes: 0,
                truncated: false,
                memo: HashMap::new(),
            };
            let played = search.best(&state).and_then(|_| search.play(state.clone()));
            total_nodes += search.nodes;
            max_nodes = max_nodes.max(search.nodes);
            truncated_turns += u64::from(search.truncated);
            match played {
                Ok((next, gain, next_start)) => {
                    let total_gain = carried_start_gain.add(gain);
                    row.push(total_gain.output);
                    row_powers.push(i64::from(total_gain.powers));
                    state = next;
                    carried_start_gain = next_start;
                    if state.history.over && carried_start_gain == Gain::default() {
                        // Unavoidable fight end (e.g., accumulated self-lethal
                        // Doom or HP loss at low arrival HP, or killing the
                        // dummy): record this turn's output and zero the
                        // remaining turns rather than refusing the sample.
                        while row.len() < turns {
                            row.push(0);
                            row_powers.push(0);
                        }
                        break;
                    }
                }
                Err(reason) => {
                    failed = Some(reason);
                    break;
                }
            }
        }
        if let Some(reason) = failed {
            refusals.push((sample, reason));
            continue;
        }
        for (turn, output) in row.into_iter().enumerate() {
            outputs[turn].push(output);
        }
        for (turn, count) in row_powers.into_iter().enumerate() {
            powers[turn] += count;
        }
    }

    let measured = outputs.first().map_or(0, Vec::len);
    let per_turn: Vec<Value> = outputs
        .iter_mut()
        .enumerate()
        .map(|(turn, values)| {
            values.sort_unstable();
            let mean = if values.is_empty() {
                0.0
            } else {
                values.iter().sum::<i64>() as f64 / values.len() as f64
            };
            json!({
                "turn": turn + 1,
                "p10": percentile(values, 10.0),
                "p25": percentile(values, 25.0),
                "median": percentile(values, 50.0),
                "p75": percentile(values, 75.0),
                "p90": percentile(values, 90.0),
                "mean": (mean * 10.0).round() / 10.0,
                "powers_played": if measured == 0 { 0.0 } else {
                    (powers[turn] as f64 / measured as f64 * 100.0).round() / 100.0
                },
            })
        })
        .collect();
    let turn_count = measured as u64 * u64::from(params.turns);
    Ok(json!({
        "schema": DECK_OUTPUT_SCHEMA_V1,
        "objective": params.objective_name(),
        "policy": params.policy_name(),
        "samples": params.samples,
        "measured": measured,
        "turns": per_turn,
        "search": {
            "max_nodes_per_turn": params.max_nodes_per_turn,
            "mean_nodes": if turn_count == 0 { 0 } else { total_nodes / turn_count.max(1) },
            "max_nodes": max_nodes,
            "truncated_turns": truncated_turns,
        },
        "refused": refusals.len(),
        "first_refusal": refusals.first().map(|(sample, reason)| json!({
            "sample": sample, "reason": reason,
        })),
    }))
}

impl DeckOutputParams {
    fn objective_name(&self) -> &'static str {
        match self.objective {
            OutputObjective::Damage => "damage",
            OutputObjective::Block => "block",
        }
    }

    fn policy_name(&self) -> &'static str {
        match self.policy {
            TurnPolicy::SetupFirst => "setup_first",
            TurnPolicy::AllIn => "all_in",
        }
    }
}

/// One request on the wire: a save's text and the parameters. `node_type`
/// is passed to the entry as `sts-sim entry --node-type` passes it; absent,
/// the vacuum opens as a monster room. An event room (the dummy's own) has no
/// card-reward pool or rarity odds, and admission refuses a deck holding The
/// Hunt without them ("The Hunt deferred reward provenance"). The Hunt pays
/// only on a kill and the dummy never dies, so they are never drawn.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    build: String,
    save: String,
    #[serde(default)]
    node_type: Option<String>,
    objective: OutputObjective,
    policy: TurnPolicy,
    samples: u32,
    turns: u16,
    seed: u64,
    #[serde(default = "default_max_nodes")]
    max_nodes_per_turn: u64,
}

/// Answer one JSON request: `{"ok": report}` or `{"refusal": {code, detail}}`.
/// The CLI's `deck-output` and the wasm export both call this.
#[must_use]
pub fn serve(request: &str) -> String {
    use crate::catalog::GameBuild;
    use crate::entry::{EntryInput, EntryRequest};

    let refusal = |code: &str, detail: String| {
        json!({ "refusal": { "code": code, "detail": detail } }).to_string()
    };
    let request: Request = match serde_json::from_str(request) {
        Ok(request) => request,
        Err(error) => return refusal("malformed_request", error.to_string()),
    };
    let Some(build) = GameBuild::from_str(&request.build) else {
        return refusal("unadmitted_build", request.build);
    };
    let entry_request = EntryRequest {
        input: EntryInput::Save(&request.save),
        encounter_id: Some(ROOT_ENCOUNTER),
        node_type: Some(request.node_type.as_deref().unwrap_or("monster")),
        game_build: build,
        mcr_splice: false,
    };
    let entry = match crate::entry::vacuum_entry_document(&entry_request) {
        Ok(entry) => entry,
        Err(error) => return refusal("entry_refused", error.to_string()),
    };
    let params = DeckOutputParams {
        objective: request.objective,
        policy: request.policy,
        samples: request.samples,
        turns: request.turns,
        seed: request.seed,
        max_nodes_per_turn: request.max_nodes_per_turn,
    };
    match deck_output(&entry, &params) {
        Ok(report) => json!({ "ok": report }).to_string(),
        Err(error) => refusal("deck_output_refused", error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boundary::HotBoundary;
    use crate::entry::opening::{self, OpeningOptions};

    /// A real v0.111.0 save (Necrobinder, `capture_run_pair_v1`).
    const SAVE: &str = include_str!("../fixtures/capture_run_pair_v1/save.json");

    fn request(objective: &str, samples: u32, turns: u16) -> String {
        json!({
            "build": "v0.115.0",
            "save": SAVE,
            "objective": objective,
            "policy": "setup_first",
            "samples": samples,
            "turns": turns,
            "seed": 7,
        })
        .to_string()
    }

    fn ok(answer: &str) -> Value {
        let value: Value = serde_json::from_str(answer).expect("serve answers JSON");
        value
            .get("ok")
            .cloned()
            .unwrap_or_else(|| panic!("refused: {answer}"))
    }

    #[test]
    fn a_real_save_measures_every_turn_past_the_dummys_timer() {
        // The dummy's timer is 3: a fourth measured turn means the reset held
        // and the fight never ended.
        let report = ok(&serve(&request("damage", 4, 5)));
        assert_eq!(report["schema"], DECK_OUTPUT_SCHEMA_V1);
        assert_eq!(report["measured"], 4);
        assert_eq!(report["refused"], 0);
        let turns = report["turns"].as_array().unwrap();
        assert_eq!(turns.len(), 5);
        assert!(
            turns
                .iter()
                .all(|turn| turn["median"].as_i64().unwrap() >= 0)
        );
        assert!(
            turns[0]["p90"].as_i64().unwrap() > 0,
            "a starter hand deals damage"
        );
    }

    #[test]
    fn block_is_measured_from_the_same_turns() {
        let report = ok(&serve(&request("block", 4, 3)));
        assert_eq!(report["objective"], "block");
        assert!(
            report["turns"][0]["p90"].as_i64().unwrap() > 0,
            "a starter hand blocks"
        );
    }

    #[test]
    fn the_same_request_gives_the_same_report() {
        assert_eq!(
            serve(&request("damage", 3, 3)),
            serve(&request("damage", 3, 3))
        );
    }

    #[test]
    fn a_deck_holding_the_hunt_is_measured() {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["deck"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "id": "CARD.THE_HUNT", "floor_added_to_deck": 1 }));
        let mut request: Value = serde_json::from_str(&request("damage", 3, 2)).unwrap();
        request["save"] = Value::String(save.to_string());
        let report = ok(&serve(&request.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        // The dummy's own event room is the one that refuses it.
        request["node_type"] = json!("event");
        let report = ok(&serve(&request.to_string()));
        assert_eq!(report["refused"], 3, "{report}");
    }

    #[test]
    fn a_relic_listening_to_the_events_room_is_measured() {
        let row = json!({
            "id": "RELIC.MAW_BANK",
            "floor_added_to_deck": 1,
            "props": { "bools": [{ "name": "HasItemBeenBought", "value": false }] }
        });
        let relic = row["id"].as_str().unwrap();
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["relics"]
            .as_array_mut()
            .unwrap()
            .push(row.clone());
        let mut request: Value = serde_json::from_str(&request("damage", 2, 1)).unwrap();
        request["save"] = Value::String(save.to_string());
        let report = ok(&serve(&request.to_string()));
        assert_eq!(report["refused"], 0, "{relic}: {report}");
        // Rooted through the event, the entry refuses it.
        let refused = crate::entry::entry_document(&crate::entry::EntryRequest {
            input: crate::entry::EntryInput::Save(&save.to_string()),
            encounter_id: Some(DUMMY_ENCOUNTER),
            node_type: Some("monster"),
            game_build: crate::catalog::GameBuild::from_str("v0.115.0").unwrap(),
            mcr_splice: false,
        });
        assert!(
            refused.is_err(),
            "{relic} no longer refuses on the event's path"
        );
    }

    /// #4066/#4181/#4285: the dummy replaces every monster body that reads
    /// Dread, and the vacuum opens with no Dominion, so a Dread deck is
    /// measured like a Standard one. Blitz's one in-combat reader outside the
    /// monster bodies is `CardFactory::FilterForRun`
    /// (`CardModel::IsAllowedInRun` `0x8259e` IL_0025-IL_0037), which the
    /// catalog models, so a Blitz deck is measured too and its fight carries
    /// the filtered pools. The floor's own fight refuses Blitz and, since
    /// #4285, admits Dread with its flag set.
    #[test]
    fn dread_and_blitz_decks_are_measured_and_only_the_blitz_fight_root_refuses() {
        let with_mode = |mode: &str| {
            let mut save: Value = serde_json::from_str(SAVE).unwrap();
            save["game_mode"] = Value::String(mode.to_string());
            if mode == "blitz" {
                save["ascension"] = Value::from(5);
            }
            save.to_string()
        };
        fn entry_request(save: &str) -> crate::entry::EntryRequest<'_> {
            crate::entry::EntryRequest {
                input: crate::entry::EntryInput::Save(save),
                encounter_id: Some(ROOT_ENCOUNTER),
                node_type: Some("monster"),
                game_build: crate::catalog::GameBuild::from_str("v0.115.0").unwrap(),
                mcr_splice: false,
            }
        }
        let serve_mode = |mode: &str| {
            let mut request: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
            request["save"] = Value::String(with_mode(mode));
            serve(&request.to_string())
        };

        let standard = ok(&serve_mode("standard"));
        for mode in ["dread", "blitz"] {
            let report = ok(&serve_mode(mode));
            assert_eq!(report["refused"], 0, "{mode}: {report}");
            // This deck generates no card, so against the dummy the mode
            // changes nothing: the same report.
            assert_eq!(report, standard, "{mode}");
            let save = with_mode(mode);
            let rooted = crate::entry::entry_document(&entry_request(&save));
            if mode == "blitz" {
                let document = rooted.expect("Blitz fight root is modeled");
                assert!(document.blitz && !document.dread, "{mode}");
            } else if let Ok(document) = rooted {
                // The fixture names an act boss, so the root carries the
                // flag; which Dominion it has is the boss's.
                assert!(document.dread, "{mode}");
            } else {
                // A fixture whose act names no Dominion boss refuses on
                // that, by the Dominion's name, never on the mode.
                let refused = rooted.unwrap_err().to_string();
                assert!(refused.contains("Dominion"), "{mode}: {refused}");
            }
            // The vacuum never carries the flag or a Dominion.
            let vacuum = crate::entry::vacuum_entry_document(&entry_request(&save)).unwrap();
            assert!(!vacuum.dread && vacuum.dominion.is_none(), "{mode}");
        }

        // The Blitz vacuum entry reaches the catalog: `player.blitz_run` is
        // written, and the Colorless pools lose My Shinies (the one
        // Blitz-disallowed Colorless card) while Standard keeps it.
        let catalog_for = |mode: &str| {
            let save = with_mode(mode);
            let entry = crate::entry::vacuum_entry_document(&entry_request(&save)).unwrap();
            let opened = opening::build(&entry, &OpeningOptions::default()).unwrap();
            let blitz_field = opened.document.player.get("blitz_run").cloned();
            (
                HotBoundary::catalog_from_canonical(&opened.document).unwrap(),
                blitz_field,
            )
        };
        let (blitz, blitz_field) = catalog_for("blitz");
        let (plain, plain_field) = catalog_for("standard");
        assert_eq!(blitz_field, Some(Value::Bool(true)));
        assert_eq!(plain_field, None);
        assert!(blitz.blitz_run() && !plain.blitz_run());
        let my_shinies = crate::ids::CardId::MyShinies;
        for (name, filtered, full) in [
            (
                "colorless",
                blitz.colorless_generation_pool(),
                plain.colorless_generation_pool(),
            ),
            (
                "jack",
                blitz.jack_of_all_trades_pool(),
                plain.jack_of_all_trades_pool(),
            ),
            (
                "entropy",
                blitz.entropy_colorless_transform_pool(),
                plain.entropy_colorless_transform_pool(),
            ),
        ] {
            assert!(full.contains(&my_shinies), "{name}");
            let expected: Vec<_> = full
                .iter()
                .copied()
                .filter(|id| *id != my_shinies)
                .collect();
            assert_eq!(filtered, expected, "{name}");
        }
    }

    #[test]
    fn planisphere_on_an_unknown_point_is_measured() {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["relics"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "id": "RELIC.PLANISPHERE", "floor_added_to_deck": 1 }));
        let mut entry = crate::entry::entry_document(&crate::entry::EntryRequest {
            input: crate::entry::EntryInput::Save(&save.to_string()),
            encounter_id: Some(ROOT_ENCOUNTER),
            node_type: Some("monster"),
            game_build: crate::catalog::GameBuild::from_str("v0.115.0").unwrap(),
            mcr_splice: false,
        })
        .unwrap();
        entry.map_point_type = Some("unknown".to_string());
        let params = DeckOutputParams {
            objective: OutputObjective::Damage,
            policy: TurnPolicy::AllIn,
            samples: 2,
            turns: 1,
            seed: 1,
            max_nodes_per_turn: default_max_nodes(),
        };
        let report = deck_output(&entry, &params).unwrap();
        assert_eq!(report["refused"], 0, "{report}");
    }

    #[test]
    fn samples_reseed_every_combat_stream() {
        use crate::catalog::GameBuild;
        use crate::entry::{EntryInput, EntryRequest};
        let entry = crate::entry::entry_document(&EntryRequest {
            input: EntryInput::Save(SAVE),
            encounter_id: Some(DUMMY_ENCOUNTER),
            node_type: Some("monster"),
            game_build: GameBuild::from_str("v0.115.0").unwrap(),
            mcr_splice: false,
        })
        .unwrap();
        let (a, b) = (reseeded(&entry, 7, 0), reseeded(&entry, 7, 1));
        for (name, stream) in &entry.streams {
            assert_ne!(a.streams[name].s0, stream.s0, "{name} kept its words");
            assert_ne!(
                a.streams[name].s0, b.streams[name].s0,
                "{name} repeats across samples"
            );
            assert_eq!(
                a.streams[name].counter, stream.counter,
                "{name} moved its counter"
            );
        }
    }

    #[test]
    fn out_of_range_requests_refuse() {
        for (samples, turns) in [(0, 3), (MAX_SAMPLES + 1, 3), (3, 0), (3, MAX_TURNS + 1)] {
            let answer: Value =
                serde_json::from_str(&serve(&request("damage", samples, turns))).unwrap();
            assert_eq!(
                answer["refusal"]["code"], "deck_output_refused",
                "{samples} x {turns}"
            );
        }
        let answer: Value = serde_json::from_str(&serve("{}")).unwrap();
        assert_eq!(answer["refusal"]["code"], "malformed_request");
    }

    #[test]
    fn setup_first_ranks_powers_before_output_and_all_in_does_not() {
        let setup = Gain {
            powers: 1,
            output: 3,
        };
        let hit = Gain {
            powers: 0,
            output: 9,
        };
        assert!(setup.better_than(hit, TurnPolicy::SetupFirst));
        assert!(hit.better_than(setup, TurnPolicy::AllIn));
        assert!(!hit.better_than(hit, TurnPolicy::AllIn));
    }

    #[test]
    fn split_gain_separates_ending_turn_from_next_turn_start() {
        let catalog = crate::catalog::CatalogBuilder::new().build();
        let events = [
            Event::MonsterDamaged {
                uid: 0,
                blocked: 2,
                unblocked: 5,
                hp: 10,
            },
            Event::PlayerBlockGained {
                amount: 4,
                block: 4,
            },
            Event::TurnEnded { turn: 1 },
            Event::MonsterDamaged {
                uid: 0,
                blocked: 0,
                unblocked: 3,
                hp: 7,
            },
            // Next turn's start-of-turn hooks run before `Event::TurnBegan`.
            Event::MonsterDamaged {
                uid: 0,
                blocked: 0,
                unblocked: 100,
                hp: 1,
            },
            Event::PlayerBlockGained {
                amount: 50,
                block: 50,
            },
            Event::TurnBegan { turn: 2 },
        ];
        let next_turn = CombatOutput {
            damage: 100,
            block: 50,
            powers: 0,
        };
        let (cur_dmg, next_dmg) = split_gain(&events, next_turn, &catalog, OutputObjective::Damage);
        assert_eq!(cur_dmg.output, 10);
        assert_eq!(next_dmg.output, 100);
        let (cur_blk, next_blk) = split_gain(&events, next_turn, &catalog, OutputObjective::Block);
        assert_eq!(cur_blk.output, 4);
        assert_eq!(next_blk.output, 50);
    }

    #[test]
    fn percentiles_are_symmetric_nearest_rank() {
        let values = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        assert_eq!(percentile(&values, 10.0), 2);
        assert_eq!(percentile(&values, 25.0), 3);
        // Even-length halfway tie (0.5 * 9 = 4.5) rounds up to the upper middle value.
        assert_eq!(percentile(&values, 50.0), 6);
        assert_eq!(percentile(&values, 75.0), 8);
        assert_eq!(percentile(&values, 90.0), 9);
        assert_eq!(percentile(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], 50.0), 6);
        assert_eq!(percentile(&[7], 10.0), 7);
        assert_eq!(percentile(&[7], 90.0), 7);
        assert_eq!(percentile(&[], 50.0), 0);
    }

    #[test]
    fn node_budget_stops_ancestor_siblings_after_hitting_cap() {
        let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
        req["max_nodes_per_turn"] = json!(5);
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert!(
            report["search"]["truncated_turns"].as_u64().unwrap() > 0,
            "{report}"
        );
        // Once over budget, ancestor loops break as soon as they hold a line,
        // so node expansion stays tightly bounded near max_nodes_per_turn.
        assert!(
            report["search"]["max_nodes"].as_u64().unwrap() <= 16,
            "{report}"
        );
    }

    #[test]
    fn fur_coat_without_map_props_is_measured_as_inactive_in_vacuum() {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["relics"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "id": "RELIC.FUR_COAT", "floor_added_to_deck": 1 }));
        let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
        req["save"] = Value::String(save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 2, "{report}");
    }

    #[test]
    fn reseeded_also_reseeds_non_combat_generation_stream() {
        use crate::catalog::GameBuild;
        use crate::entry::{EntryInput, EntryRequest};
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["rng"] = json!({
            "rngs": {
                "non_combat_generation": {
                    "counter": 0,
                    "s0": 1, "s1": 2, "s2": 3, "s3": 4
                }
            }
        });
        let entry = crate::entry::entry_document(&EntryRequest {
            input: EntryInput::Save(&save.to_string()),
            encounter_id: Some(DUMMY_ENCOUNTER),
            node_type: Some("monster"),
            game_build: GameBuild::from_str("v0.115.0").unwrap(),
            mcr_splice: false,
        })
        .unwrap();
        let orig = entry.non_combat_generation.as_ref().unwrap();
        let a = reseeded(&entry, 7, 0);
        let b = reseeded(&entry, 7, 1);
        let ra = a.non_combat_generation.as_ref().unwrap();
        let rb = b.non_combat_generation.as_ref().unwrap();
        assert_ne!(ra.s0, orig.s0);
        assert_ne!(ra.s0, rb.s0);
        assert_eq!(ra.counter, orig.counter);
    }

    #[test]
    fn gambling_chip_over_enumeration_cap_probes_exact_ordinals() {
        // 8 Innate cards + Gambling Chip opens with 8 cards in hand, where
        // sum_{k=0..8} P(8, k) = 109,601 > MAX_ENUMERATED_SELECTION_ORDINALS.
        // Probing recovers exact legal ordinals in O(1) memory instead of
        // returning "no legal action".
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["relics"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "id": "RELIC.GAMBLING_CHIP", "floor_added_to_deck": 1 }));
        let deck = save["players"][0]["deck"].as_array_mut().unwrap();
        for _ in 0..8 {
            deck.push(json!({
                "id": "CARD.BACKSTAB",
                "floor_added_to_deck": 1
            }));
        }
        let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
        req["save"] = Value::String(save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 2, "{report}");
        assert!(report["turns"][0]["p90"].as_i64().unwrap() > 0, "{report}");
    }

    #[test]
    fn self_lethal_action_is_pruned_when_a_surviving_line_exists() {
        // At 1 HP, Bloodletting costs 3 HP and immediately kills the player.
        // Search must prune that branch and still measure every turn.
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["current_hp"] = json!(1);
        save["players"][0]["deck"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "id": "CARD.BLOODLETTING", "floor_added_to_deck": 1 }));
        let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
        req["save"] = Value::String(save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 2, "{report}");
    }

    #[test]
    fn hoarder_and_terminal_daily_modifiers_are_measured_in_vacuum() {
        for modifier in ["MODIFIER.HOARDER", "MODIFIER.TERMINAL"] {
            let mut save: Value = serde_json::from_str(SAVE).unwrap();
            save["modifiers"] = json!([{ "id": modifier }]);
            let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
            req["save"] = Value::String(save.to_string());
            let report = ok(&serve(&req.to_string()));
            assert_eq!(report["refused"], 0, "{modifier}: {report}");
            assert_eq!(report["measured"], 2, "{modifier}: {report}");
        }
    }

    #[test]
    fn unavoidable_self_lethal_death_records_zero_for_post_death_turns() {
        // At 5 HP with Neurosurge (adds 3 Doom per turn after play), setup_first
        // plays Neurosurge on turn 1, survives turn 1 (3 < 5), and dies
        // unavoidably to Doom at end of turn 2 (6 >= 5). The sample must
        // measure cleanly with 0 output on turns after death instead of
        // refusing with "the fight ended".
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["current_hp"] = json!(5);
        let deck = save["players"][0]["deck"].as_array_mut().unwrap();
        for _ in 0..4 {
            deck.push(json!({ "id": "CARD.NEUROSURGE", "floor_added_to_deck": 1 }));
        }
        let mut req: Value = serde_json::from_str(&request("damage", 2, 4)).unwrap();
        req["save"] = Value::String(save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 2, "{report}");
        assert_eq!(report["turns"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn whispering_earring_with_hologram_and_scavenge_measures_cleanly() {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["character_id"] = json!("CHARACTER.DEFECT");
        save["players"][0]["relics"] = json!([
            { "id": "RELIC.WHISPERING_EARRING", "floor_added_to_deck": 1 }
        ]);
        save["players"][0]["deck"] = json!([
            { "id": "CARD.HOLOGRAM", "floor_added_to_deck": 1 },
            { "id": "CARD.HOLOGRAM", "current_upgrade_level": 1, "floor_added_to_deck": 1 },
            { "id": "CARD.SCAVENGE", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_DEFECT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_DEFECT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_DEFECT", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
        req["save"] = Value::String(save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 2, "{report}");
    }

    #[test]
    fn silent_choices_paradox_and_razor_tooth_mad_science_measure_cleanly() {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["character_id"] = json!("CHARACTER.SILENT");
        save["players"][0]["relics"] = json!([
            { "id": "RELIC.CHOICES_PARADOX", "floor_added_to_deck": 1 },
            { "id": "RELIC.RAZOR_TOOTH", "floor_added_to_deck": 1 },
        ]);
        save["players"][0]["deck"] = json!([
            { "id": "CARD.STRIKE_SILENT", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_SILENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1 },
            {
                "id": "CARD.MAD_SCIENCE",
                "floor_added_to_deck": 1,
                "props": { "ints": [
                    { "name": "TinkerTimeType", "value": 1 },
                    { "name": "TinkerTimeRider", "value": 3 }
                ] }
            },
        ]);
        let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
        req["save"] = Value::String(save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 2, "{report}");
    }

    #[test]
    fn foregone_with_furnace_and_toasty_mittens_mayhem_quasar_measure_cleanly() {
        // Foregone Conclusion parked in BeforeHandDraw while Furnace forges
        // Sovereign Blade in Draw during StartTurn's side-start tail.
        let mut foregone_save: Value = serde_json::from_str(SAVE).unwrap();
        foregone_save["players"][0]["character_id"] = json!("CHARACTER.REGENT");
        foregone_save["players"][0]["relics"] = json!([
            { "id": "RELIC.DIVINE_RIGHT", "floor_added_to_deck": 1 }
        ]);
        foregone_save["players"][0]["deck"] = json!([
            { "id": "CARD.FOREGONE_CONCLUSION", "floor_added_to_deck": 1 },
            { "id": "CARD.FURNACE", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("damage", 2, 4)).unwrap();
        req["save"] = Value::String(foregone_save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 2, "{report}");

        // Toasty Mittens resuming into AutoPre Mayhem playing Quasar.
        let mut mittens_save: Value = serde_json::from_str(SAVE).unwrap();
        mittens_save["players"][0]["character_id"] = json!("CHARACTER.REGENT");
        mittens_save["players"][0]["relics"] = json!([
            { "id": "RELIC.TOASTY_MITTENS", "floor_added_to_deck": 1 }
        ]);
        mittens_save["players"][0]["deck"] = json!([
            { "id": "CARD.MAYHEM", "floor_added_to_deck": 1 },
            { "id": "CARD.QUASAR", "floor_added_to_deck": 1 },
            { "id": "CARD.QUASAR", "floor_added_to_deck": 1 },
            { "id": "CARD.QUASAR", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("damage", 4, 4)).unwrap();
        req["save"] = Value::String(mittens_save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 4, "{report}");
    }

    #[test]
    fn held_generation_potions_stripped_without_belt_buckle_and_preserved_with_belt_buckle() {
        // Without Belt Buckle, held potions are stripped in the vacuum (deck_output
        // never drinks potions) so holding Colorless Potion / Entropic Brew produces
        // the exact same report as an empty belt.
        let mut bare_save: Value = serde_json::from_str(SAVE).unwrap();
        bare_save["players"][0]["character_id"] = json!("CHARACTER.REGENT");
        bare_save["players"][0]["relics"] = json!([]);
        bare_save["players"][0]["potions"] = json!([]);
        bare_save["players"][0]["deck"] = json!([
            { "id": "CARD.STRIKE_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
        ]);
        let mut with_potions = bare_save.clone();
        with_potions["players"][0]["potions"] = json!([
            { "id": "POTION.COLORLESS_POTION", "slot_index": 0 },
            { "id": "POTION.ENTROPIC_BREW", "slot_index": 1 },
        ]);
        let mut req_bare: Value = serde_json::from_str(&request("block", 3, 2)).unwrap();
        req_bare["save"] = Value::String(bare_save.to_string());
        let mut req_potions: Value = serde_json::from_str(&request("block", 3, 2)).unwrap();
        req_potions["save"] = Value::String(with_potions.to_string());
        assert_eq!(
            ok(&serve(&req_bare.to_string())),
            ok(&serve(&req_potions.to_string()))
        );

        // With Belt Buckle, held potions MUST be preserved so Belt Buckle does not
        // falsely trigger its empty-belt +2 Dexterity bonus.
        let mut buckle_empty = bare_save.clone();
        buckle_empty["players"][0]["relics"] = json!([
            { "id": "RELIC.BELT_BUCKLE", "floor_added_to_deck": 1 }
        ]);
        buckle_empty["players"][0]["deck"] = json!([
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
        ]);
        let mut buckle_holding = buckle_empty.clone();
        buckle_holding["players"][0]["potions"] = json!([
            { "id": "POTION.BLOCK_POTION", "slot_index": 0 }
        ]);
        let mut req_empty: Value = serde_json::from_str(&request("block", 1, 1)).unwrap();
        req_empty["save"] = Value::String(buckle_empty.to_string());
        let mut req_holding: Value = serde_json::from_str(&request("block", 1, 1)).unwrap();
        req_holding["save"] = Value::String(buckle_holding.to_string());
        let empty_block = ok(&serve(&req_empty.to_string()))["turns"][0]["median"]
            .as_i64()
            .unwrap();
        let holding_block = ok(&serve(&req_holding.to_string()))["turns"][0]["median"]
            .as_i64()
            .unwrap();
        // 3 energy -> 3 Defends: 3 * (5 + 2) = 21 empty vs 3 * 5 = 15 holding.
        assert_eq!(empty_block, 21);
        assert_eq!(holding_block, 15);
    }

    #[test]
    fn cached_vacuum_opener_matches_cold_opening_on_generator_deck() {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["character_id"] = json!("CHARACTER.REGENT");
        save["players"][0]["relics"] = json!([
            { "id": "RELIC.DIVINE_RIGHT", "floor_added_to_deck": 1 },
            { "id": "RELIC.HORN_CLEAT", "floor_added_to_deck": 1 },
        ]);
        save["players"][0]["deck"] = json!([
            { "id": "CARD.ALCHEMIZE", "current_upgrade_level": 1, "floor_added_to_deck": 1 },
            { "id": "CARD.MANIFEST_AUTHORITY", "current_upgrade_level": 1, "floor_added_to_deck": 1 },
            { "id": "CARD.QUASAR", "floor_added_to_deck": 1 },
            { "id": "CARD.CHARGE", "current_upgrade_level": 1, "floor_added_to_deck": 1 },
            { "id": "CARD.BULWARK", "current_upgrade_level": 1, "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
        ]);
        let save_text = save.to_string();
        let entry_request = crate::entry::EntryRequest {
            input: crate::entry::EntryInput::Save(&save_text),
            encounter_id: Some(ROOT_ENCOUNTER),
            node_type: Some("monster"),
            game_build: crate::catalog::GameBuild::V0_115_0,
            mcr_splice: false,
        };
        let mut base_entry = crate::entry::vacuum_entry_document(&entry_request).unwrap();
        base_entry.encounter_id = DUMMY_ENCOUNTER.to_string();
        base_entry.map_point_type = Some("monster".to_string());
        let mut opener = opening::VacuumSampleOpener::default();
        for sample in 0u32..4 {
            let seeded = reseeded(&base_entry, 42, sample);
            let (cached_catalog, cached_state, cached_output) =
                opener.open_sample(&seeded, DUMMY_HP).unwrap();
            let cold_built = opening::build(
                &seeded,
                &OpeningOptions {
                    vacuum_dummy_hp: Some(DUMMY_HP),
                    ..OpeningOptions::default()
                },
            )
            .unwrap();
            assert_eq!(
                cached_output, cold_built.opening_output,
                "sample {sample} opening output differed"
            );
            let cold_catalog = HotBoundary::catalog_from_canonical(&cold_built.document).unwrap();
            let cold_state =
                HotBoundary::from_canonical(&cold_built.document, &cold_catalog).unwrap();
            let cached_doc = HotBoundary::try_to_canonical(&cached_state, &cached_catalog).unwrap();
            let cold_doc = HotBoundary::try_to_canonical(&cold_state, &cold_catalog).unwrap();
            assert_eq!(cached_doc, cold_doc, "sample {sample} differed");
        }
    }

    #[test]
    fn deterministic_opening_refusal_exits_early_reporting_all_samples() {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["character_id"] = json!("CHARACTER.IRONCLAD");
        save["players"][0]["relics"] = json!([
            { "id": "RELIC.JOSS_PAPER", "floor_added_to_deck": 1 },
            { "id": "RELIC.PAELS_EYE", "floor_added_to_deck": 1 },
        ]);
        save["players"][0]["deck"] = json!([
            { "id": "CARD.HELLRAISER", "floor_added_to_deck": 1 },
            { "id": "CARD.SEEKER_STRIKE", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("damage", 25, 2)).unwrap();
        req["save"] = Value::String(save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["measured"], 0, "{report}");
        assert_eq!(report["refused"], 25, "{report}");
        assert_eq!(report["first_refusal"]["sample"], 0, "{report}");
        assert!(
            report["first_refusal"]["reason"]
                .as_str()
                .unwrap_or("")
                .contains("Joss Paper"),
            "{report}"
        );
    }

    #[test]
    fn paels_eye_joss_paper_with_quasar_and_stratagem_measures_cleanly() {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["character_id"] = json!("CHARACTER.REGENT");
        save["players"][0]["relics"] = json!([
            { "id": "RELIC.PAELS_EYE", "floor_added_to_deck": 1 },
            { "id": "RELIC.JOSS_PAPER", "floor_added_to_deck": 1 },
        ]);
        save["players"][0]["deck"] = json!([
            { "id": "CARD.QUASAR", "floor_added_to_deck": 1 },
            { "id": "CARD.STRATAGEM", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("damage", 3, 4)).unwrap();
        req["save"] = Value::String(save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 3, "{report}");
    }

    #[test]
    fn decisions_charge_with_alchemize_does_not_stall() {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["character_id"] = json!("CHARACTER.REGENT");
        save["players"][0]["relics"] = json!([
            { "id": "RELIC.DIVINE_RIGHT", "floor_added_to_deck": 1 }
        ]);
        let mut deck = vec![
            json!({ "id": "CARD.ALCHEMIZE", "current_upgrade_level": 1, "floor_added_to_deck": 1 }),
            json!({ "id": "CARD.DECISIONS_DECISIONS", "floor_added_to_deck": 1 }),
            json!({ "id": "CARD.CHARGE", "current_upgrade_level": 1, "floor_added_to_deck": 1 }),
        ];
        for _ in 0..7 {
            deck.push(json!({ "id": "CARD.STRIKE_REGENT", "floor_added_to_deck": 1 }));
            deck.push(json!({ "id": "CARD.DEFEND_REGENT", "floor_added_to_deck": 1 }));
        }
        save["players"][0]["deck"] = Value::Array(deck);
        let mut req: Value = serde_json::from_str(&request("damage", 2, 4)).unwrap();
        req["save"] = Value::String(save.to_string());
        req["max_nodes_per_turn"] = json!(150);
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 2, "{report}");
    }

    fn custom_save(character: &str, relics: Value, deck: Value) -> String {
        let mut save: Value = serde_json::from_str(SAVE).unwrap();
        save["players"][0]["character_id"] = json!(character);
        save["players"][0]["relics"] = relics;
        save["players"][0]["potions"] = json!([]);
        save["players"][0]["deck"] = deck;
        save.to_string()
    }

    fn turn_medians(report: &Value) -> Vec<i64> {
        report["turns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["median"].as_i64().unwrap())
            .collect()
    }

    #[test]
    fn opening_and_start_of_turn_block_relics_credit_their_exact_turns() {
        let defends = json!([
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
        ]);
        let run = |relics: Value, turns: u16| -> Vec<i64> {
            let mut req: Value = serde_json::from_str(&request("block", 2, turns)).unwrap();
            req["save"] = Value::String(custom_save("CHARACTER.IRONCLAD", relics, defends.clone()));
            let report = ok(&serve(&req.to_string()));
            assert_eq!(report["refused"], 0, "{report}");
            turn_medians(&report)
        };

        // Baseline: 3 Defends per turn = 15 block (Burning Blood has no in-combat effect).
        assert_eq!(
            run(
                json!([{ "id": "RELIC.BURNING_BLOOD", "floor_added_to_deck": 1 }]),
                3
            ),
            vec![15, 15, 15]
        );
        // Anchor (+10 block Turn 1 only).
        assert_eq!(
            run(
                json!([{ "id": "RELIC.ANCHOR", "floor_added_to_deck": 1 }]),
                3
            ),
            vec![25, 15, 15]
        );
        // Fake Anchor (+4 block Turn 1 only).
        assert_eq!(
            run(
                json!([{ "id": "RELIC.FAKE_ANCHOR", "floor_added_to_deck": 1 }]),
                3
            ),
            vec![19, 15, 15]
        );
        // Horn Cleat (+14 block Turn 2 only — must NOT leak onto Turn 1).
        assert_eq!(
            run(
                json!([{ "id": "RELIC.HORN_CLEAT", "floor_added_to_deck": 1 }]),
                3
            ),
            vec![15, 29, 15]
        );
        // Captain's Wheel (+18 block Turn 3 only — must NOT leak onto Turn 2).
        assert_eq!(
            run(
                json!([{ "id": "RELIC.CAPTAINS_WHEEL", "floor_added_to_deck": 1 }]),
                4
            ),
            vec![15, 15, 33, 15]
        );
        // Combined: Anchor (T1 +10) + Horn Cleat (T2 +14) + Captain's Wheel (T3 +18) + Sai (+7 every turn).
        assert_eq!(
            run(
                json!([
                    { "id": "RELIC.ANCHOR", "floor_added_to_deck": 1 },
                    { "id": "RELIC.HORN_CLEAT", "floor_added_to_deck": 1 },
                    { "id": "RELIC.CAPTAINS_WHEEL", "floor_added_to_deck": 1 },
                    { "id": "RELIC.SAI", "floor_added_to_deck": 1 },
                ]),
                4
            ),
            vec![32, 36, 40, 22]
        );
    }

    #[test]
    fn opening_and_start_of_turn_damage_relics_credit_their_exact_turns() {
        let strikes = json!([
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
        ]);
        let run = |relics: Value, turns: u16| -> Vec<i64> {
            let mut req: Value = serde_json::from_str(&request("damage", 2, turns)).unwrap();
            req["save"] = Value::String(custom_save("CHARACTER.IRONCLAD", relics, strikes.clone()));
            let report = ok(&serve(&req.to_string()));
            assert_eq!(report["refused"], 0, "{report}");
            turn_medians(&report)
        };

        // Baseline: 3 Strikes per turn = 18 damage (Burning Blood has no in-combat effect).
        assert_eq!(
            run(
                json!([{ "id": "RELIC.BURNING_BLOOD", "floor_added_to_deck": 1 }]),
                3
            ),
            vec![18, 18, 18]
        );
        // Festive Popper (+9 damage Turn 1 only).
        assert_eq!(
            run(
                json!([{ "id": "RELIC.FESTIVE_POPPER", "floor_added_to_deck": 1 }]),
                3
            ),
            vec![27, 18, 18]
        );
        // Mercury Hourglass (+3 damage every turn, starting on Turn 1).
        assert_eq!(
            run(
                json!([{ "id": "RELIC.MERCURY_HOURGLASS", "floor_added_to_deck": 1 }]),
                3
            ),
            vec![21, 21, 21]
        );
        // Festive Popper + Mercury Hourglass: Turn 1 gets both (+9 +3 = +12), later turns +3.
        assert_eq!(
            run(
                json!([
                    { "id": "RELIC.FESTIVE_POPPER", "floor_added_to_deck": 1 },
                    { "id": "RELIC.MERCURY_HOURGLASS", "floor_added_to_deck": 1 },
                ]),
                3
            ),
            vec![30, 21, 21]
        );
    }

    #[test]
    fn whispering_earring_opening_plays_credit_turn_one_damage_block_and_powers() {
        // Whispering Earring also grants +1 Max Energy (4 energy total).
        // 5 Strikes + Whispering Earring + Akabeko:
        // Whispering Earring auto-plays 4 Strikes during Turn 1 opening; the first
        // consumes Akabeko's +8 Vigor -> (6 + 8) + 6 + 6 + 6 = 32 on Turn 1, 24 on Turn 2.
        let strikes = json!([
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
        req["save"] = Value::String(custom_save(
            "CHARACTER.IRONCLAD",
            json!([
                { "id": "RELIC.WHISPERING_EARRING", "floor_added_to_deck": 1 },
                { "id": "RELIC.AKABEKO", "floor_added_to_deck": 1 },
            ]),
            strikes,
        ));
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(turn_medians(&report), vec![32, 24]);

        // 5 Defends + Whispering Earring: Turn 1 opening auto-plays 4 Defends = 20 block.
        let defends = json!([
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_IRONCLAD", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("block", 2, 2)).unwrap();
        req["save"] = Value::String(custom_save(
            "CHARACTER.IRONCLAD",
            json!([{ "id": "RELIC.WHISPERING_EARRING", "floor_added_to_deck": 1 }]),
            defends,
        ));
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(turn_medians(&report), vec![20, 20]);

        // 5 Inflames (1-cost Power) + Whispering Earring: Turn 1 opening auto-plays
        // 4 Inflames, which must be counted in Turn 1 `powers_played`.
        let inflames = json!([
            { "id": "CARD.INFLAME", "floor_added_to_deck": 1 },
            { "id": "CARD.INFLAME", "floor_added_to_deck": 1 },
            { "id": "CARD.INFLAME", "floor_added_to_deck": 1 },
            { "id": "CARD.INFLAME", "floor_added_to_deck": 1 },
            { "id": "CARD.INFLAME", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
        req["policy"] = json!("all_in");
        req["save"] = Value::String(custom_save(
            "CHARACTER.IRONCLAD",
            json!([{ "id": "RELIC.WHISPERING_EARRING", "floor_added_to_deck": 1 }]),
            inflames,
        ));
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["turns"][0]["powers_played"], json!(4.0));
    }

    #[test]
    fn end_of_turn_output_stays_on_ending_turn_and_block_next_turn_credits_next_turn() {
        // Orichalcum (+6 block at end of turn if block == 0) + Horn Cleat (+14 block at start of T2)
        // with a 5-Strike deck (0 block played):
        // T1: Orichalcum grants 6 at end of T1 (Horn Cleat's 14 must NOT leak into T1).
        // T2: Horn Cleat grants 14 at start of T2 (block > 0, so Orichalcum does not fire).
        // T3: Orichalcum grants 6 at end of T3.
        let strikes = json!([
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("block", 2, 3)).unwrap();
        req["save"] = Value::String(custom_save(
            "CHARACTER.IRONCLAD",
            json!([
                { "id": "RELIC.ORICHALCUM", "floor_added_to_deck": 1 },
                { "id": "RELIC.HORN_CLEAT", "floor_added_to_deck": 1 },
            ]),
            strikes,
        ));
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(turn_medians(&report), vec![6, 14, 6]);

        // 5 Dodge and Roll (4 block now + 4 BlockNextTurn):
        // T1 plays 3 -> 12 block on T1; T2 receives 12 BlockNextTurn + plays 3 -> 24 block.
        let dodges = json!([
            { "id": "CARD.DODGE_AND_ROLL", "floor_added_to_deck": 1 },
            { "id": "CARD.DODGE_AND_ROLL", "floor_added_to_deck": 1 },
            { "id": "CARD.DODGE_AND_ROLL", "floor_added_to_deck": 1 },
            { "id": "CARD.DODGE_AND_ROLL", "floor_added_to_deck": 1 },
            { "id": "CARD.DODGE_AND_ROLL", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("block", 2, 3)).unwrap();
        req["policy"] = json!("all_in");
        req["save"] = Value::String(custom_save(
            "CHARACTER.SILENT",
            json!([{ "id": "RELIC.BURNING_BLOOD", "floor_added_to_deck": 1 }]),
            dodges,
        ));
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(turn_medians(&report), vec![12, 24, 24]);

        // 3 Defends + 2 Dodge and Roll: T1 must rank by T1 block alone and play
        // 3 Defends (15) rather than inflating Dodge and Roll with T2's BlockNextTurn.
        let mixed = json!([
            { "id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1 },
            { "id": "CARD.DODGE_AND_ROLL", "floor_added_to_deck": 1 },
            { "id": "CARD.DODGE_AND_ROLL", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("block", 2, 2)).unwrap();
        req["policy"] = json!("all_in");
        req["save"] = Value::String(custom_save(
            "CHARACTER.SILENT",
            json!([{ "id": "RELIC.BURNING_BLOOD", "floor_added_to_deck": 1 }]),
            mixed,
        ));
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(turn_medians(&report), vec![15, 15]);
    }

    #[test]
    fn opening_ending_combat_records_turn_one_gain_and_zeroes_remaining_turns() {
        // 1 HP + Festive Popper (9 damage in AfterPlayerTurnStart) + Whispering Earring
        // + 5 Bloodletting (0-cost, loses 3 HP -> kills the player during Turn 1 AutoPre).
        // Turn 1 must record Festive Popper's 9 damage and zero turns 2..=3 cleanly.
        let mut save: Value = serde_json::from_str(&custom_save(
            "CHARACTER.IRONCLAD",
            json!([
                { "id": "RELIC.FESTIVE_POPPER", "floor_added_to_deck": 1 },
                { "id": "RELIC.WHISPERING_EARRING", "floor_added_to_deck": 1 },
            ]),
            json!([
                { "id": "CARD.BLOODLETTING", "floor_added_to_deck": 1 },
                { "id": "CARD.BLOODLETTING", "floor_added_to_deck": 1 },
                { "id": "CARD.BLOODLETTING", "floor_added_to_deck": 1 },
                { "id": "CARD.BLOODLETTING", "floor_added_to_deck": 1 },
                { "id": "CARD.BLOODLETTING", "floor_added_to_deck": 1 },
            ]),
        ))
        .unwrap();
        save["players"][0]["current_hp"] = json!(1);
        let mut req: Value = serde_json::from_str(&request("damage", 2, 3)).unwrap();
        req["save"] = Value::String(save.to_string());
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(report["measured"], 2, "{report}");
        assert_eq!(turn_medians(&report), vec![9, 0, 0]);
    }

    #[test]
    fn poison_stays_on_ending_turn_and_extra_turn_splits_next_turn_start() {
        // Poison ticks during Enemy Side Start (ending turn), while Mercury Hourglass
        // fires during next turn's `begin_player_turn_inner`.
        // 1 Deadly Poison (5 Poison, 1 energy) + 4 Defends + Mercury Hourglass (3 dmg/turn):
        // T1: 3 (Hourglass) + 5 (Poison tick) = 8;
        // T2: 3 (Hourglass) + 9 (4 remaining + 5 re-applied = 9 Poison tick) = 12.
        let mut req: Value = serde_json::from_str(&request("damage", 2, 2)).unwrap();
        req["save"] = Value::String(custom_save(
            "CHARACTER.SILENT",
            json!([{ "id": "RELIC.MERCURY_HOURGLASS", "floor_added_to_deck": 1 }]),
            json!([
                { "id": "CARD.DEADLY_POISON", "floor_added_to_deck": 1 },
                { "id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1 },
                { "id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1 },
                { "id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1 },
                { "id": "CARD.DEFEND_SILENT", "floor_added_to_deck": 1 },
            ]),
        ));
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(turn_medians(&report), vec![8, 12]);

        // Pael's Eye extra turn (no enemy phase / no MonsterMoved) with Orichalcum + Horn Cleat:
        // On a 5-Strike deck measuring Block, Turn 1 plays 0 cards -> Orichalcum (+6) at end of T1,
        // Pael's Eye grants extra Turn 2 -> Horn Cleat (+14) at start of T2 (block > 0 suppresses
        // Orichalcum on T2) -> Turn 3 gets Orichalcum (+6).
        let strikes = json!([
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
            { "id": "CARD.STRIKE_IRONCLAD", "floor_added_to_deck": 1 },
        ]);
        let mut req: Value = serde_json::from_str(&request("block", 2, 3)).unwrap();
        req["save"] = Value::String(custom_save(
            "CHARACTER.IRONCLAD",
            json!([
                { "id": "RELIC.PAELS_EYE", "floor_added_to_deck": 1 },
                { "id": "RELIC.ORICHALCUM", "floor_added_to_deck": 1 },
                { "id": "RELIC.HORN_CLEAT", "floor_added_to_deck": 1 },
            ]),
            strikes,
        ));
        let report = ok(&serve(&req.to_string()));
        assert_eq!(report["refused"], 0, "{report}");
        assert_eq!(turn_medians(&report), vec![6, 14, 6]);
    }
}

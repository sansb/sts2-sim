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
//! Each turn is a depth-first search over the turn's actions, ending at
//! `EndTurn`, that maximizes the turn's output. Potions are not used. Output
//! is counted from the turn's events up to the next `TurnBegan`, so an
//! end-of-turn effect (Poison's tick on the dummy, an orb's evoke) counts for
//! the turn that caused it. Damage is every `MonsterDamaged` amount, blocked
//! and unblocked; block is every `PlayerBlockGained` amount.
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

use crate::boundary::HotBoundary;
use crate::catalog::Catalog;
use crate::engine::{self, Action, Event, SelectionAnswer};
use crate::entry::document::EntryDocument;
use crate::entry::opening::{self, OpeningOptions};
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

/// What one action's events add to the turn: up to the next turn's start.
fn gain_of(events: &[Event], catalog: &Catalog, objective: OutputObjective) -> Gain {
    let mut gain = Gain::default();
    for event in events {
        match *event {
            Event::TurnBegan { .. } => break,
            Event::CardPlayed { atom, .. } => {
                if catalog.spec(atom).is_some_and(|spec| spec.is_power) {
                    gain.powers += 1;
                }
            }
            Event::MonsterDamaged {
                blocked, unblocked, ..
            } if objective == OutputObjective::Damage => {
                gain.output += i64::from(blocked) + i64::from(unblocked);
            }
            Event::PlayerBlockGained { amount, .. } if objective == OutputObjective::Block => {
                gain.output += i64::from(amount);
            }
            _ => {}
        }
    }
    gain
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
    memo: HashMap<u64, (Gain, Action)>,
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
        engine::legal_actions_without_potions(state, self.catalog)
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
            .collect()
    }

    /// The best gain from `state` to the end of its turn.
    fn best(&mut self, state: &HotState) -> Result<Gain, String> {
        let at = key(state);
        if let Some((gain, _)) = self.memo.get(&at) {
            return Ok(*gain);
        }
        self.nodes += 1;
        let mut actions = self.actions(state);
        if self.nodes > self.max_nodes {
            // Out of budget: end the turn here if that is legal, else take the
            // first answer the state offers.
            self.truncated = true;
            if let Some(end) = actions.iter().position(|a| matches!(a, Action::EndTurn)) {
                actions.swap(0, end);
            }
            actions.truncate(1);
        }
        let mut best: Option<(Gain, Action)> = None;
        let mut refused = None;
        for action in actions {
            if best.is_some() && self.nodes > self.max_nodes {
                self.truncated = true;
                break;
            }
            let transition = match engine::apply_action(state, self.catalog, &action) {
                Ok(transition) => transition,
                Err(error) => {
                    refused.get_or_insert_with(|| format!("{error:?}"));
                    continue;
                }
            };
            let mut gain = gain_of(&transition.events, self.catalog, self.objective);
            if !matches!(action, Action::EndTurn) && !transition.state.history.over {
                gain = gain.add(self.best(&transition.state)?);
            }
            if best.is_none_or(|(held, _)| gain.better_than(held, self.policy)) {
                best = Some((gain, action));
            }
        }
        let Some((gain, action)) = best else {
            return Err(refused.unwrap_or_else(|| "no legal action".to_string()));
        };
        self.memo.insert(at, (gain, action));
        Ok(gain)
    }

    /// Play the best line from `state` through its `EndTurn`.
    fn play(&self, mut state: HotState) -> Result<(HotState, Gain), String> {
        let mut total = Gain::default();
        loop {
            let Some((_, action)) = self.memo.get(&key(&state)).copied() else {
                return Err("searched line left the memo".to_string());
            };
            let transition = engine::apply_action(&state, self.catalog, &action)
                .map_err(|e| format!("{e:?}"))?;
            total = total.add(gain_of(&transition.events, self.catalog, self.objective));
            state = transition.state;
            if matches!(action, Action::EndTurn) || state.history.over {
                return Ok((state, total));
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
    entry
}

/// Open one sample against the dummy and apply the root edit.
fn open_sample(entry: &EntryDocument) -> Result<(Catalog, HotState), String> {
    let opened = opening::build(entry, &OpeningOptions::default()).map_err(|e| e.to_string())?;
    let catalog =
        HotBoundary::catalog_from_canonical(&opened.document).map_err(|e| e.to_string())?;
    let mut state =
        HotBoundary::from_canonical(&opened.document, &catalog).map_err(|e| e.to_string())?;
    engine::admit(&opened.document, &state, &catalog).map_err(|e| e.to_string())?;
    let [dummy] = state.monsters_mut().as_mut_slice() else {
        return Err("the dummy encounter did not open with one monster".to_string());
    };
    dummy.max_hp = DUMMY_HP;
    dummy.hp = DUMMY_HP;
    Ok((catalog, state))
}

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
    let turns = usize::from(params.turns);
    let mut outputs: Vec<Vec<i64>> = vec![Vec::new(); turns];
    let mut powers: Vec<i64> = vec![0; turns];
    let mut truncated_turns = 0u64;
    let mut max_nodes = 0u64;
    let mut total_nodes = 0u64;
    let mut refusals: Vec<(u32, String)> = Vec::new();

    for sample in 0..params.samples {
        let (catalog, mut state) = match open_sample(&reseeded(&entry, params.seed, sample)) {
            Ok(opened) => opened,
            Err(reason) => {
                refusals.push((sample, reason));
                continue;
            }
        };
        let mut row = Vec::with_capacity(turns);
        let mut row_powers = Vec::with_capacity(turns);
        let mut failed = None;
        for _ in 0..turns {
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
                Ok((next, gain)) => {
                    row.push(gain.output);
                    row_powers.push(i64::from(gain.powers));
                    state = next;
                    if state.history.over {
                        failed = Some("the fight ended".to_string());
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

    /// A real v0.111.0 save (Necrobinder, `capture_run_pair_v1`).
    const SAVE: &str = include_str!("../fixtures/capture_run_pair_v1/save.json");

    fn request(objective: &str, samples: u32, turns: u16) -> String {
        json!({
            "build": "v0.113.1",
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
        for relic in ["RELIC.PLANISPHERE", "RELIC.WINGED_BOOTS"] {
            let mut save: Value = serde_json::from_str(SAVE).unwrap();
            save["players"][0]["relics"]
                .as_array_mut()
                .unwrap()
                .push(json!({ "id": relic, "floor_added_to_deck": 1 }));
            let mut request: Value = serde_json::from_str(&request("damage", 2, 1)).unwrap();
            request["save"] = Value::String(save.to_string());
            let report = ok(&serve(&request.to_string()));
            assert_eq!(report["refused"], 0, "{relic}: {report}");
            // Rooted through the event, the entry refuses it.
            let refused = crate::entry::entry_document(&crate::entry::EntryRequest {
                input: crate::entry::EntryInput::Save(&save.to_string()),
                encounter_id: Some(DUMMY_ENCOUNTER),
                node_type: Some("monster"),
                game_build: crate::catalog::GameBuild::from_str("v0.113.1").unwrap(),
                mcr_splice: false,
            });
            assert!(
                refused.is_err(),
                "{relic} no longer refuses on the event's path"
            );
        }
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
            save.to_string()
        };
        fn entry_request(save: &str) -> crate::entry::EntryRequest<'_> {
            crate::entry::EntryRequest {
                input: crate::entry::EntryInput::Save(save),
                encounter_id: Some(ROOT_ENCOUNTER),
                node_type: Some("monster"),
                game_build: crate::catalog::GameBuild::from_str("v0.113.1").unwrap(),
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
                let refused = rooted.unwrap_err().to_string();
                assert!(refused.contains("monster bodies"), "{mode}: {refused}");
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
            game_build: crate::catalog::GameBuild::from_str("v0.113.1").unwrap(),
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
            game_build: GameBuild::from_str("v0.113.1").unwrap(),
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
    fn a_turns_gain_stops_at_the_next_turns_start() {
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
            Event::TurnBegan { turn: 2 },
            Event::MonsterDamaged {
                uid: 0,
                blocked: 0,
                unblocked: 100,
                hp: 1,
            },
            Event::PlayerBlockGained {
                amount: 50,
                block: 54,
            },
        ];
        assert_eq!(
            gain_of(&events, &catalog, OutputObjective::Damage).output,
            10
        );
        assert_eq!(gain_of(&events, &catalog, OutputObjective::Block).output, 4);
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
}

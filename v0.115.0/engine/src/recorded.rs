//! The player's recorded line, resolved to engine actions (#3578 slice B1).
//!
//! A decoded combat replay ([`crate::mcr::decode`]) records what the player
//! did as the GAME names it: a card by its combat-card index, a target by its
//! creation ordinal, a choice by display index or physical card. This module
//! resolves every recorded input to the one engine action it denotes, with no
//! search, applies it, and reports the line: the wire actions, the engine's
//! differential digest after each, and the terminal state.
//!
//! It is a port of `replay_recorded_line` in `tools/eval_suite.py`, the
//! measurement form of the production review's `rust_replay.recorded_witness`
//! (`python/rust_replay.py`), and it changes no engine semantics: every
//! transition, option enumerator and legality answer is the engine's existing
//! one. The identity rules and the native facts they rest on are documented
//! where the Python states them (issue numbers are kept here so each rule can
//! be traced); the IL citations for the choose-a-card screens and Knowledge
//! Demon's curse are on `_CHOOSE_A_CARD_OPTIONS` and
//! `_knowledge_demon_curse_options` in `rust_replay.py`. No IL was re-read for
//! the original port; a rule ported since cites its own read beside it. Its
//! acceptance bar is the eval fixtures: the same actions, step
//! digests and terminal the census wrote to each `human_line.json`
//! (`tools/recorded_parity.py`).
//!
//! NOT ported here (slice B2): the per-action comparison against the capture's
//! own native checkpoints (`rust_replay.NativeChecks`), and with it the
//! truncated-capture classification. A line that stops before the engine's
//! combat ends is `combat_not_complete`.
//!
//! An input with no exact counterpart is a named divergence, never a guess
//! (I5).

use crate::boundary::HotBoundary;
use crate::canonical::CanonicalStateV2;
use crate::catalog::Catalog;
use crate::engine::{self, Action, SelectionAnswer};
use crate::exact_solve_v1::{ExactSolveActionV1, ExactSolveSelectionV1};
use crate::hot::HotState;
use crate::rng::Xoshiro256StarStar;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The recorded inputs a line may carry (`RECORDED_INPUT_BUDGET`).
const RECORDED_INPUT_BUDGET: usize = 2000;
/// Search nodes the deal reading may visit before it refuses
/// (`DEAL_SEARCH_BUDGET`).
const DEAL_SEARCH_BUDGET: usize = 100_000;

/// One recorded input with no exact engine counterpart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineDiverged {
    /// The stable class: `entry_deal`, `card_identity`, `not_legal`, ...
    pub check: &'static str,
    pub detail: String,
    /// Actions applied before the divergence.
    pub step: usize,
    /// The engine's turn there.
    pub turn: i64,
}

/// A resolved line.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedLine {
    pub actions: Vec<ExactSolveActionV1>,
    /// The engine's differential digest after each action.
    pub step_digests: Vec<String>,
    /// `{hp, turn, over, won}`, the fixture tree's `terminal` shape.
    pub terminal: Value,
    /// Plays whose recorded uid was not the representative `legal` offers.
    pub nonrepresentative_uids: usize,
}

/// Limits a caller with a CPU budget puts on one line (#3578 slice C).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecordedOptions {
    /// Refuse a physical-card selection, as `selection_budget`, when the
    /// engine offers more answers than this. `None` is no limit.
    ///
    /// `engine::recorded_selection_answer` decodes every offered answer. For
    /// a card-play selection that is one enumeration (#3581: it used to be
    /// one per answer, and a 14,000-answer surface took minutes), but the
    /// work still grows with the answer count, and a Function's budget is
    /// small.
    pub max_selection_answers: Option<usize>,
}

type Deal = Result<Vec<u32>, String>;

fn turn_of(state: &Value) -> i64 {
    state["player"]["turn"].as_i64().unwrap_or(1)
}

fn cards_of<'a>(state: &'a Value, pile: &str) -> &'a [Value] {
    state["piles"][pile].as_array().map_or(&[], Vec::as_slice)
}

fn all_cards(state: &Value) -> impl Iterator<Item = (&String, &Value)> {
    state["piles"]
        .as_object()
        .into_iter()
        .flat_map(|piles| piles.iter())
        .flat_map(|(name, pile)| {
            pile.as_array()
                .into_iter()
                .flatten()
                .map(move |c| (name, c))
        })
}

fn uid_of(card: &Value) -> Option<u32> {
    card["uid"].as_u64().and_then(|uid| u32::try_from(uid).ok())
}

fn has_relic(root: &Value, relic: &str) -> bool {
    root["player"]["relics_entering"]
        .as_array()
        .is_some_and(|relics| relics.iter().any(|r| r == relic))
}

/// One recorded deck row: `(id, upgrade, enchantment)`.
#[derive(Debug, Clone)]
struct Instance {
    id: String,
    upgrade: i64,
    enchantment: Option<(String, i64)>,
}

/// A root card in a deal queue; `None` is a vanished card's placeholder.
type Queued<'a> = (u32, Option<&'a Value>);

/// Whether a root card IS the recorded deck card, by identity. The id must
/// agree; the upgrade may only have grown (an opening that upgrades the dealt
/// hand changes the payload, never the physical card). Deliberately never the
/// enchantment: a root's card does not carry every enchantment the capture
/// records (#3329).
fn same_card(card: Option<&Value>, recorded: &Instance) -> bool {
    let Some(card) = card else { return true };
    card["id"].as_str() == Some(recorded.id.as_str())
        && card["upgrade"].as_i64().unwrap_or(0) >= recorded.upgrade
}

/// Whether a root card's own enchantment matches the recorded one. Used only
/// to break an id/upgrade tie across queue heads (#3329).
fn same_enchantment(card: Option<&Value>, recorded: &Option<(String, i64)>) -> bool {
    let enchantment = card
        .map(|card| &card["enchantment"])
        .and_then(Value::as_array)
        .filter(|e| !e.is_empty());
    match (enchantment, recorded) {
        (None, None) => true,
        (Some(e), Some((id, level))) => {
            e.len() == 2 && e[0].as_str() == Some(id.as_str()) && e[1].as_i64() == Some(*level)
        }
        _ => false,
    }
}

fn is_imbued(card: &Value) -> bool {
    card["enchantment"]
        .as_array()
        .and_then(|e| e.first())
        .is_some_and(|id| id == "IMBUED")
}

/// Master-deck row of each combat-card instance: instance k is row `[k]`
/// (`mcr_native.first_cycle_rows_from_replay`). The game's combat-start
/// shuffle is a Fisher-Yates whose swaps depend only on the list length, so
/// shuffling the row ordinals applies the deal's permutation. The Shuffle
/// stream is taken as the capture RECORDS it (state words and counter), never
/// derived from the seed.
fn first_cycle_rows(replay: &Value) -> Result<(Vec<usize>, &Vec<Value>), String> {
    let players = replay["run"]["players"]
        .as_array()
        .ok_or("MCR replay has no players")?;
    if players.len() != 1 {
        return Err(format!(
            "MCR replay has {} players; one is supported",
            players.len()
        ));
    }
    let deck = players[0]["deck"]
        .as_array()
        .ok_or("MCR replay player has no deck")?;
    let rng = &replay["run"]["rng"];
    let words = rng["states"]["Shuffle"].as_array().filter(|w| w.len() == 4);
    let counter = rng["counters"]["Shuffle"].as_u64();
    let (Some(words), Some(counter)) = (words, counter) else {
        return Err("MCR replay carries no Shuffle stream state".to_owned());
    };
    let mut state = [0u64; 4];
    for (slot, word) in state.iter_mut().zip(words) {
        *slot = word
            .as_u64()
            .ok_or("MCR replay Shuffle state is malformed")?;
    }
    let mut rng = Xoshiro256StarStar {
        words: state,
        counter,
    };
    let mut rows: Vec<usize> = (0..deck.len()).collect();
    rng.shuffle(&mut rows).map_err(str::to_owned)?;
    Ok((rows, deck))
}

/// The saved `RoomsEntered` that completes a Dowsing on the next counted room:
/// one short of v0.113.0's `ldc.i4.4` at `<BeforeRoomEntered>d__15` IL_0096.
const DOWSING_DUE: i64 = 3;

fn is_dowsing(card: &Value) -> bool {
    card["id"]
        .as_str()
        .is_some_and(|id| id.strip_prefix("CARD.").unwrap_or(id) == "DOWSING")
}

/// The entry snapshot's deck as the combat copies were made from it
/// (`mcr_native.combat_deck`, #3791).
///
/// The snapshot is written on moving onto the node, before the room is
/// entered. `Dowsing/<BeforeRoomEntered>d__15::MoveNext` (v0.113.0 RVA
/// 0x3e3ec0) counts the first room of a `?` point (IL_003f-008b), and when
/// the saved `RoomsEntered` 3 becomes 4 (IL_0090-0097, `ldc.i4.4`; v0.111.0
/// 0x399e18 used 5, #4209) it replaces the deck
/// card with an Abundance (`TransformTo<Abundance>`, IL_00a0-00a1), which
/// `CardCmd/<Transform>d__13::MoveNext` (RVA 0x3e0ae0) adds at the deck's END
/// (`CardPile::AddInternal(replacement, -1, false)`, IL_03ca-03d8). The
/// combat deck is cloned afterwards, so combat-card instance k is row k of
/// THAT deck.
///
/// Whether this entry was the counting room is the opening's decision
/// (`entry::opening::dowsing_before_room_entered`), and it is read off the
/// root rather than decided a second time here: the saved deck holds Dowsing
/// rows one room short, and the root holds that many fewer Dowsing cards.
/// Every instance is still compared with the root's own card afterwards, so a
/// reading the root does not bear out refuses the deal. When nothing
/// transformed, the deck is returned as it is.
fn combat_deck<'a>(deck: &'a [Value], root: &Value) -> std::borrow::Cow<'a, [Value]> {
    use std::borrow::Cow;
    let due: Vec<usize> = (0..deck.len())
        .filter(|&row| {
            is_dowsing(&deck[row])
                && deck[row]["props"]["RoomsEntered"].as_i64() == Some(DOWSING_DUE)
        })
        .collect();
    if due.is_empty() {
        return Cow::Borrowed(deck);
    }
    let saved = deck.iter().filter(|card| is_dowsing(card)).count();
    let held = all_cards(root)
        .filter(|(_, card)| card["id"] == "DOWSING")
        .count();
    if held + due.len() != saved {
        return Cow::Borrowed(deck);
    }
    let mut entered: Vec<Value> = deck
        .iter()
        .enumerate()
        .filter(|(row, _)| !due.contains(row))
        .map(|(_, card)| card.clone())
        .collect();
    entered.extend(
        due.iter()
            .map(|_| json!({"id": "CARD.ABUNDANCE", "upgrade_level": 0})),
    );
    Cow::Owned(entered)
}

fn first_cycle_instances(
    root: &Value,
    replay: &Value,
) -> Result<(Vec<usize>, Vec<Instance>), String> {
    let (rows, deck) = first_cycle_rows(replay)?;
    let deck = combat_deck(deck, root);
    let instances = rows
        .iter()
        .map(|&row| {
            let card = &deck[row];
            let id = card["id"].as_str().unwrap_or("");
            let upgrade = [&card["upgrade_level"], &card["current_upgrade_level"]]
                .into_iter()
                .filter_map(Value::as_i64)
                .find(|&level| level != 0)
                .unwrap_or(0);
            let enchantment = card["enchantment"].as_object().map(|found| {
                (
                    found
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    found.get("level").and_then(Value::as_i64).unwrap_or(0),
                )
            });
            Instance {
                id: id.strip_prefix("CARD.").unwrap_or(id).to_owned(),
                upgrade,
                enchantment,
            }
        })
        .collect();
    Ok((rows, instances))
}

/// Every way (at most two) to read `instances` off the queue heads
/// (`_interleavings`). A card that could be the head of two queues is first
/// narrowed by enchantment; if more than one head is left, each is tried, and
/// the caller refuses unless exactly one reading completes (#3152, #3329).
fn interleavings(
    queues: &[Vec<Queued<'_>>],
    instances: &[Instance],
) -> Result<Vec<Vec<u32>>, String> {
    struct Walk<'a, 'b> {
        queues: &'a [Vec<Queued<'b>>],
        instances: &'a [Instance],
        heads: Vec<usize>,
        uids: Vec<u32>,
        solutions: Vec<Vec<u32>>,
        visited: usize,
    }
    impl Walk<'_, '_> {
        fn walk(&mut self, index: usize) -> Result<(), String> {
            self.visited += 1;
            if self.visited > DEAL_SEARCH_BUDGET {
                return Err("recorded initial physical card identities differ".to_owned());
            }
            if index == self.instances.len() {
                self.solutions.push(self.uids.clone());
                return Ok(());
            }
            let recorded = &self.instances[index];
            let mut matched: Vec<usize> = (0..self.queues.len())
                .filter(|&q| {
                    self.queues[q]
                        .get(self.heads[q])
                        .is_some_and(|(_, card)| same_card(*card, recorded))
                })
                .collect();
            if matched.len() > 1 {
                let narrowed: Vec<usize> = matched
                    .iter()
                    .copied()
                    .filter(|&q| {
                        same_enchantment(self.queues[q][self.heads[q]].1, &recorded.enchantment)
                    })
                    .collect();
                if narrowed.len() == 1 {
                    matched = narrowed;
                }
            }
            for q in matched {
                self.uids.push(self.queues[q][self.heads[q]].0);
                self.heads[q] += 1;
                self.walk(index + 1)?;
                self.heads[q] -= 1;
                self.uids.pop();
                if self.solutions.len() > 1 {
                    return Ok(());
                }
            }
            Ok(())
        }
    }
    let mut walk = Walk {
        queues,
        instances,
        heads: vec![0; queues.len()],
        uids: Vec::new(),
        solutions: Vec::new(),
        visited: 0,
    };
    walk.walk(0)?;
    Ok(walk.solutions)
}

/// The uid of each recorded instance, undoing SetupPlayerTurn's rewrite
/// (`_dealt_uids`). The engine numbers the dealt deck in its post-opening pile
/// order (Hand, then Draw), after every IMBUED card moved to the Draw bottom
/// and every remaining Innate card to the front in reversed relative order;
/// the capture's first cycle is the raw shuffle order (#2552). The three
/// subsequences each keep their relative order, so reading the recorded cycle
/// off their heads reconstructs the raw order, and it must be the only
/// complete reading.
fn dealt_uids(root: &Value, instances: &[Instance]) -> Deal {
    let deck_size = instances.len();
    let in_deck = |card: &Value| uid_of(card).is_some_and(|uid| (uid as usize) < deck_size);
    let mut dealt: Vec<Queued<'_>> = cards_of(root, "hand")
        .iter()
        .chain(cards_of(root, "draw"))
        .filter_map(|card| Some((uid_of(card)?, Some(card))))
        .collect();
    // Turn one's AutoPre auto-plays an IMBUED deck card out of the Draw
    // bottom (#3381), so the root holds it in its result pile, or in Play
    // while its own choice is parked (#3817): put it back at the end of the
    // Draw, in uid order.
    let mut imbued_played: Vec<Queued<'_>> = all_cards(root)
        .filter(|(name, card)| {
            *name != "hand" && *name != "draw" && is_imbued(card) && in_deck(card)
        })
        .filter_map(|(_, card)| Some((uid_of(card)?, Some(card))))
        .collect();
    imbued_played.sort_by_key(|(uid, _)| *uid);
    dealt.extend(imbued_played);
    let innate = match &root["player"]["innate_min_draw"] {
        Value::Null => 0,
        value => value
            .as_u64()
            .map(|n| n as usize)
            .filter(|&n| n <= dealt.len())
            .ok_or("Rust root innate_min_draw is out of range")?,
    };
    let imbued_draw_flip_played = all_cards(root).any(|(name, card)| {
        name != "hand"
            && name != "draw"
            && is_imbued(card)
            && matches!(card["id"].as_str(), Some("CASCADE" | "HAVOC"))
    });
    if has_relic(root, "RELIC.WHISPERING_EARRING") || imbued_draw_flip_played {
        // Whispering Earring's turn-one loop AutoPlays live Hand cards after
        // the deal (#3414), and a played Power leaves every pile. The deck
        // was numbered in the post-rewrite layout, so the deck cards in uid
        // order ARE that layout; a uid in no pile holds its place as a
        // placeholder that matches whatever the cycle records there.
        let present: BTreeMap<u32, &Value> = all_cards(root)
            .filter(|(_, card)| in_deck(card))
            .filter_map(|(_, card)| Some((uid_of(card)?, card)))
            .collect();
        dealt = (0..deck_size as u32)
            .map(|uid| (uid, present.get(&uid).copied()))
            .collect();
    } else if has_relic(root, "RELIC.JEWELED_MASK")
        || has_relic(root, "RELIC.POWER_CELL")
        || knowledge_demon_choice_is_parked(root)
        || toolbox_choice_is_parked(root)
    {
        // #4285: a root parked on the Dread run's Knowledge Demon Dominion
        // choice sits ahead of the turn-one fixup, so its Draw pile is still
        // shuffled (`entry::opening::knowledge_demon_dominion_peers_are_modeled`).
        // The deck was numbered in the fixed layout all the same, so the
        // deck cards in uid order are the layout the inversion below undoes,
        // as for the two relics. Toolbox's turn-one choice parks there too
        // (#4293, `entry::opening::toolbox_pause_is_modeled`, which refuses
        // the two stampings this reading cannot invert).
        //
        // Jeweled Mask's turn-1 BeforeHandDraw moves one deck Power from
        // mid-Draw to the Hand AFTER the deck was numbered, keeping its uid
        // (#3170): the deck cards in uid order are the layout before the lift.
        //
        // Power Cell is the same shape (#3767, the census's `_dealt_uids`).
        // `PowerCell/<BeforeSideTurnStart>d__4::MoveNext` (v0.111.0 RVA
        // 0x32e780) runs on turn one only (IL_0043-004d), filters the Draw
        // pile's cards (IL_005b-0067, PileType 1) to those costing zero
        // (`<>c::<BeforeSideTurnStart>b__4_0`, RVA 0x32e75e), shuffles them,
        // takes `Cards` of them (IL_00aa-00bf) and hands those same card
        // objects to `CardPileCmd::Add` for the Hand (IL_00c6-00ca, PileType
        // 2). The cards are moved, not created, so each keeps its uid, and
        // the root's Hand holds them out of uid order (`3T0X1Z8WMBFE` node
        // 29: uid 6 ahead of uids 0-5).
        dealt.retain(|(uid, _)| (*uid as usize) < deck_size);
        dealt.sort_by_key(|(uid, _)| *uid);
    } else {
        // #3764: drop the opening-created cards BEFORE the split.
        // `innate_min_draw` counts the DECK's Innate cards (`entry::opening`
        // writes it from the pile fixup's second group), so the front is the
        // first `innate` deck cards of `hand ++ draw`. A created card ahead
        // of them (Radiant Pearl's Luminesce, added to the Hand before the
        // turn-one draw: Hand index 0) is not one of them; sliced with them
        // it pushed the last Innate card into the tail and no reading
        // completed.
        dealt.retain(|(uid, _)| (*uid as usize) < deck_size);
        if innate > dealt.len() {
            return Err("Rust root innate_min_draw is out of range".to_owned());
        }
    }
    let innate = innate.min(dealt.len());
    let front: Vec<Queued<'_>> = dealt[..innate].iter().rev().copied().collect();
    let tail: Vec<Queued<'_>> = dealt[innate..].to_vec();
    let mut seen: Vec<u32> = front.iter().chain(&tail).map(|(uid, _)| *uid).collect();
    seen.sort_unstable();
    if seen != (0..deck_size as u32).collect::<Vec<_>>() {
        return Err("recorded deck size differs from the Rust deal".to_owned());
    }
    let imbued = |card: &Queued<'_>| card.1.is_some_and(is_imbued);
    let mut queues = vec![front];
    queues.push(tail.iter().filter(|c| !imbued(c)).copied().collect());
    if tail.iter().any(imbued) {
        queues.push(tail.iter().filter(|c| imbued(c)).copied().collect());
    }
    let mut solutions = interleavings(&queues, instances)?;
    if solutions.len() != 1 {
        return Err("recorded initial physical card identities differ".to_owned());
    }
    Ok(solutions.remove(0))
}

/// Whether a Thieving Hopper root's uids past the deck are exactly the cards
/// its opening created (`_opening_created_uids_are_exact`).
fn opening_created_uids_are_exact(root: &Value, deck_size: usize) -> bool {
    let Some(next_uid) = root["player"]["next_card_uid"].as_u64().map(|n| n as usize) else {
        return false;
    };
    if next_uid < deck_size {
        return false;
    }
    let mut created: Vec<usize> = all_cards(root)
        .filter_map(|(_, card)| uid_of(card).map(|uid| uid as usize))
        .filter(|&uid| uid >= deck_size)
        .collect();
    created.sort_unstable();
    created == (deck_size..next_uid).collect::<Vec<_>>()
}

/// Whether `root` is parked on the Knowledge Demon Dominion's choice
/// (`player.pending` is `["generation_relic_select",
/// "KNOWLEDGE_DEMON_DOMINION", ..]`, #4285).
fn knowledge_demon_choice_is_parked(root: &Value) -> bool {
    let pending = &root["player"]["pending"];
    pending[0] == "generation_relic_select" && pending[1] == "KNOWLEDGE_DEMON_DOMINION"
}

/// Whether `root` is parked on Toolbox's turn-one choice (`player.pending`
/// is `["generation_relic_select", "TOOLBOX", ..]`, #4293).
fn toolbox_choice_is_parked(root: &Value) -> bool {
    let pending = &root["player"]["pending"];
    pending[0] == "generation_relic_select" && pending[1] == "TOOLBOX"
}

/// `combat_card_index -> physical uid`, authenticated against the deal
/// (`_deal_uid_map`). A Thieving Hopper root keeps each deck card's
/// master-deck row as its uid (#2805) and says so by carrying
/// `hopper_master_deck`.
fn deal(root: &Value, replay: &Value) -> Deal {
    let (rows, instances) = first_cycle_instances(root, replay)?;
    if let Some(master) = root["player"].get("hopper_master_deck") {
        let mut master_rows: Vec<u64> = master
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.get(0).and_then(Value::as_u64))
            .collect();
        master_rows.sort_unstable();
        if master_rows != (0..rows.len() as u64).collect::<Vec<_>>()
            || !opening_created_uids_are_exact(root, rows.len())
        {
            return Err("recorded master-deck rows differ from the Rust root".to_owned());
        }
        let cards: BTreeMap<u32, &Value> = all_cards(root)
            .filter_map(|(_, card)| Some((uid_of(card)?, card)))
            .collect();
        for (index, recorded) in instances.iter().enumerate() {
            let held = u32::try_from(rows[index])
                .ok()
                .and_then(|uid| cards.get(&uid));
            if !held.is_some_and(|card| same_card(Some(card), recorded)) {
                return Err("recorded initial physical card identities differ".to_owned());
            }
        }
        return Ok(rows.into_iter().map(|row| row as u32).collect());
    }
    dealt_uids(root, &instances)
}

/// Past the entry deck, instances are creation-ordered and so is the
/// allocator: the j-th card created in combat is uid `len(deck) + j`.
fn uid_map(deck: &[u32], index: &Value) -> Result<u32, String> {
    let index = index
        .as_u64()
        .and_then(|index| u32::try_from(index).ok())
        .ok_or("invalid recorded physical card index")?;
    Ok(deck.get(index as usize).copied().unwrap_or(index))
}

struct Line {
    catalog: Catalog,
    state: HotState,
    events: Vec<engine::Event>,
}

impl Line {
    fn project(&self) -> Result<(CanonicalStateV2, Value), String> {
        let document =
            HotBoundary::try_to_canonical(&self.state, &self.catalog).map_err(|e| e.to_string())?;
        let value = serde_json::to_value(&document).map_err(|e| e.to_string())?;
        Ok((document, value))
    }

    fn legal(&self) -> Vec<ExactSolveActionV1> {
        engine::legal_actions(&self.state, &self.catalog)
            .into_iter()
            .map(Into::into)
            .collect()
    }
}

/// Whether a recorded play names an action `legal` offers
/// (`_play_is_offered`). `legal` offers ONE representative uid per group of
/// payload-identical Hand cards, while `apply` accepts the physical copy the
/// player clicked (#2473). The replay must apply that exact copy, so a
/// recorded uid absent from the list is accepted only when an offered play
/// differs from it solely by a Hand uid whose projected card is identical
/// apart from `uid`.
fn play_is_offered(
    before: &Value,
    legal: &[ExactSolveActionV1],
    wire: &ExactSolveActionV1,
) -> bool {
    if legal.contains(wire) {
        return true;
    }
    let ExactSolveActionV1::Play {
        uid,
        target,
        selection,
    } = wire
    else {
        return false;
    };
    let hand: BTreeMap<u32, Value> = cards_of(before, "hand")
        .iter()
        .filter_map(|card| {
            let mut payload = card.clone();
            payload.as_object_mut()?.remove("uid");
            Some((uid_of(card)?, payload))
        })
        .collect();
    let same = |offered: u32, recorded: u32| {
        offered == recorded
            || matches!((hand.get(&offered), hand.get(&recorded)), (Some(a), Some(b)) if a == b)
    };
    legal.iter().any(|offered| match offered {
        ExactSolveActionV1::Play {
            uid: o_uid,
            target: o_target,
            selection: o_selection,
        } => {
            o_target == target
                && same(*o_uid, *uid)
                && match (o_selection, selection) {
                    (None, None) => true,
                    (Some(o), Some(r)) => same(*o, *r),
                    _ => false,
                }
        }
        _ => false,
    })
}

/// The one selecting play `legal` offers for a recorded choiceless play
/// (`rust_replay.sole_offered_selection`, #3756).
///
/// A card whose body selects from Hand opens no choice when the candidates do
/// not exceed its minimum. `CardSelectCmd/<FromHand>d__28::MoveNext` (v0.111.0
/// RVA 0x3e7568) filters the Hand (IL_010d-0151), returns the empty list as it
/// stands (IL_0152-0161), and otherwise, unless the selector's prefs require
/// manual confirmation (IL_0166-0171), returns the candidate list itself when
/// `Count <= MinSelect` (IL_0173-018d): no choice is signalled and no
/// `PlayerChoice` is recorded. Burning Pact with one other card in Hand is the
/// corpus case. `legal` still spells that play with its single `selection`.
///
/// Returns the recorded wire with that selection when both hold:
///
/// * exactly one offered play matches the wire apart from its selection
///   ([`play_is_offered`], so the representative-uid rule applies to the
///   played card as it does everywhere else); and
/// * the selected card is in Hand and no other Hand card has its payload.
///   `legal` lists one representative per group of payload-identical Hand
///   cards, so one offered selection can stand for several physical
///   candidates. Several candidates are more than the minimum of one, the
///   game would have asked, and a capture with no recorded answer there is
///   not this case.
///
/// The census reached the same plays with the first condition alone and let
/// the next pile checkpoint catch a wrong pick. This module compares no
/// checkpoint (slice B2), so the second condition closes the rule instead: the
/// selection applied is the only physical card the engine's own enumerator
/// offers. The census and the Python review now carry the same two conditions.
fn sole_offered_selection(
    before: &Value,
    legal: &[ExactSolveActionV1],
    wire: &ExactSolveActionV1,
) -> Option<ExactSolveActionV1> {
    let ExactSolveActionV1::Play {
        uid,
        target,
        selection: None,
    } = wire
    else {
        return None;
    };
    let mut hits = legal.iter().filter_map(|offered| match offered {
        ExactSolveActionV1::Play {
            uid: o_uid,
            target: o_target,
            selection: Some(selected),
        } => {
            let bare = ExactSolveActionV1::Play {
                uid: *o_uid,
                target: *o_target,
                selection: None,
            };
            play_is_offered(before, std::slice::from_ref(&bare), wire).then_some(*selected)
        }
        _ => None,
    });
    let selected = hits.next()?;
    if hits.next().is_some() {
        return None;
    }
    let payload = |card: &Value| {
        let mut payload = card.clone();
        if let Some(fields) = payload.as_object_mut() {
            fields.remove("uid");
        }
        payload
    };
    let hand = cards_of(before, "hand");
    let chosen = hand
        .iter()
        .find(|card| uid_of(card) == Some(selected))
        .map(payload)?;
    (hand.iter().filter(|card| payload(card) == chosen).count() == 1).then_some(
        ExactSolveActionV1::Play {
            uid: *uid,
            target: *target,
            selection: Some(selected),
        },
    )
}

/// What the game did with an input recorded while a turn-start hook's choice
/// was open (`rust_replay.input_behind_open_choice`, #3756).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BehindOpenChoice {
    /// It never ran: the resolver drops it.
    Cancelled,
    /// It ran after the hook's action finished: the resolver applies it once
    /// the recorded choice has been answered.
    Queued,
}

/// The replay writer records an action when it is enqueued
/// (`ActionQueueSet::EnqueueWithoutSynchronizing`, v0.113.1 RVA `0x123df4`,
/// raises `ActionEnqueued` at `IL_00b7`-`IL_00c3` before it decides anything),
/// and a paused action sits at the front of the player's queue, which is the
/// only action `GetReadyAction` (RVA `0x124114`) offers. So an input enqueued
/// behind it waits, with one exception. A HAND selection is signalled with
/// `PlayerChoiceOptions.CancelPlayCardActions` (`1`):
///
/// * `CardSelectCmd/<FromHand>d__14::MoveNext` (v0.113.1 RVA `0x4424e0`,
///   `IL_00ce`-`IL_00cf`);
/// * `CardSelectCmd/<FromHandForDiscard>d__15::MoveNext` (RVA `0x442a14`,
///   `IL_005e` delegates directly to `FromHand`);
/// * `CardSelectCmd/<FromHandForUpgrade>d__16::MoveNext` (RVA `0x442b1c`,
///   `IL_00ad`-`IL_00ae`).
///
/// While any such choice is open, `PauseActionForPlayerChoice` (RVA `0x1246f0`,
/// `IL_0126`-`IL_0166`) and `EnqueueWithoutSynchronizing` (`IL_0112`-`IL_017c`)
/// cancel every `PlayCardAction` of that player; a potion is not a
/// `PlayCardAction` and still waits in the queue.
///
/// Every hand-selection pending modal the engine parks on follows this rule
/// (#3756, #4293): turn-start hook modals (`gambling_chip_select`,
/// `toasty_mittens_select`, `turn_start_hand_choice_select`), Purity's
/// `purity_select`, and card-play / potion hand choices (`frame_select` or
/// `potion_select` whose operation at slot 2 is `["select", "hand", ..]`, such
/// as Mayhem auto-playing Burning Pact). Stratagem selects with
/// `CardSelectCmd/<FromCombatPile>d__6::MoveNext` (v0.113.1 RVA `0x440d18`,
/// `IL_00e6`-`IL_00e7`, `ldc.i4.0`), which cancels nothing. Any other open
/// choice is not read here and the input is resolved where it stands.
fn input_behind_open_choice(before: &Value, kind: &str) -> Option<BehindOpenChoice> {
    let play = match kind {
        "NetPlayCardAction" => true,
        "NetUsePotionAction" | "NetDiscardPotionGameAction" => false,
        _ => return None,
    };
    let pending = &before["player"]["pending"];
    match pending[0].as_str()? {
        "gambling_chip_select"
        | "toasty_mittens_select"
        | "turn_start_hand_choice_select"
        | "purity_select" => Some(if play {
            BehindOpenChoice::Cancelled
        } else {
            BehindOpenChoice::Queued
        }),
        "frame_select" | "potion_select"
            if pending[2][0].as_str() == Some("select")
                && pending[2][1].as_str() == Some("hand") =>
        {
            Some(if play {
                BehindOpenChoice::Cancelled
            } else {
                BehindOpenChoice::Queued
            })
        }
        "stratagem_select" => Some(BehindOpenChoice::Queued),
        _ => None,
    }
}

/// The native ids of the player's own creatures in a checkpoint's creature
/// list: Osty and the relic pets (`RELIC_PET_MONSTER_IDS` in
/// `tools/eval_suite.py`, where the IL is cited). They are not enemies.
/// v0.113.0 adds Wuppy's pet (`Wuppy/<SummonPet>d__30` RVA `0x373c0c`,
/// `PlayerCmd.AddPet` at IL_01bf).
const PLAYER_PETS: [&str; 5] = [
    "OSTY",
    "BYRDINE_MONSTER",
    "BYRDPIP",
    "PAELS_LEGION",
    "WUPPY",
];

/// Whether the recorded inputs left after the engine's won combat were never
/// executed (`_inputs_cancelled_at_combat_end` in `tools/eval_suite.py`,
/// #3756).
///
/// A player can queue plays faster than they resolve. When the fight ends,
/// v0.111.0 `ActionQueueSet::CombatEnded` (RVA 0x10f600, IL_0045-00b3)
/// cancels every queued combat action that is not already executing. The
/// input is in the capture's event list and has no completed-action checksum.
///
/// The census accepts that reading only on the capture's own evidence, and
/// so does this, with the one piece of that evidence this module can read
/// without comparing states (slice B2):
///
/// * every completed play or potion the capture holds is accounted for. Each
///   action that finishes while the combat is in progress writes exactly one
///   `finished action execution` checksum (`RunManager::SendPostActionChecksum`
///   RVA 0x4c2c0: the `IsInProgress` gate at IL_000c-0018, the checksum at
///   IL_0045-005f; `InitializeShared` RVA 0x4bd24 IL_0218-0223 subscribes it
///   to `ActionExecutor.JustBeforeActionFinishedExecuting`, raised only for a
///   Finished action, RVA 0x10b9ac IL_0066-007b). A cancelled action writes
///   none. So the checksums naming a `PlayCardAction` or `UsePotionAction`
///   must be exactly as many as the plays and potions applied so far, and
///   there must be at least one. (Measured on 2026-10-11: equal on all 594
///   eval fixtures.) Fewer applied than recorded as finished means the game's
///   combat went on past the engine's;
/// * the capture's final checksum shows a living player and no living enemy,
///   so the game's combat was over too; and
/// * the engine's combat is over and won.
///
/// Anything else stays `premature_combat_end`.
fn inputs_cancelled_at_combat_end(
    replay: &Value,
    before: &Value,
    actions: &[ExactSolveActionV1],
) -> bool {
    let empty = Vec::new();
    let checksums = replay["checksums"].as_array().unwrap_or(&empty);
    let finished = checksums
        .iter()
        .filter_map(|checksum| checksum["context"].as_str())
        .filter(|context| {
            context.starts_with("finished action execution PlayCardAction ")
                || context.starts_with("finished action execution UsePotionAction ")
                || context.starts_with("finished action execution NetDiscardPotionGameAction ")
        })
        .count();
    let applied = actions
        .iter()
        .filter(|action| {
            matches!(
                action,
                ExactSolveActionV1::Play { .. }
                    | ExactSolveActionV1::Potion { .. }
                    | ExactSolveActionV1::DiscardPotion { .. }
            )
        })
        .count();
    if finished == 0 || finished != applied {
        return false;
    }
    if before["player"]["over"] != true || before["player"]["hp"].as_i64().unwrap_or(0) <= 0 {
        return false;
    }
    let Some(creatures) = checksums
        .last()
        .and_then(|last| last["full_state"]["creatures"].as_array())
    else {
        return false;
    };
    let alive = |creature: &&Value| creature["current_hp"].as_i64().unwrap_or(0) > 0;
    let mut players = creatures
        .iter()
        .filter(|c| !c["player_id"].is_null() && c["monster_id"].is_null())
        .peekable();
    let enemy_alive = creatures
        .iter()
        .filter(|c| {
            c["player_id"].is_null()
                && c["monster_id"]
                    .as_str()
                    .is_some_and(|id| !PLAYER_PETS.contains(&id))
        })
        .any(|c| alive(&c));
    players.peek().is_some() && players.all(|c| alive(&c)) && !enemy_alive
}

fn option_index(index: u32) -> ExactSolveActionV1 {
    ExactSolveActionV1::Select {
        answer: ExactSolveSelectionV1::OptionIndex { index },
    }
}

fn select(answer: SelectionAnswer) -> ExactSolveActionV1 {
    Action::Select { answer }.into()
}

/// The pending slot holding a choose-a-card screen's offered cards, and
/// whether the screen can be skipped (`_CHOOSE_A_CARD_OPTIONS`,
/// `_CHOOSE_A_CARD_SKIPPABLE`; the IL is cited there).
fn choose_a_card(kind: &str) -> Option<(usize, bool)> {
    match kind {
        "discovery_select" | "splash_select" | "quasar_select" => Some((3, true)),
        "abundance_select" => Some((3, false)),
        "generation_potion_select" => Some((2, true)),
        _ => None,
    }
}

fn one_display_index(result: &Value) -> Result<i64, String> {
    match result["indexes"].as_array().map(Vec::as_slice) {
        Some([index]) => index
            .as_i64()
            .ok_or_else(|| "recorded selection needs one display index".to_owned()),
        _ => Err("recorded selection needs one display index".to_owned()),
    }
}

/// One recorded `PlayerChoice`, resolved (`rust_replay._selection`, and
/// `_multi_card_selection` for more than one physical card).
fn selection(
    line: &Line,
    before: &Value,
    result: &Value,
    deck: &[u32],
    options: &RecordedOptions,
) -> Result<ExactSolveActionV1, (&'static str, String)> {
    selection_answer(line, before, result, deck, options).map_err(|detail| {
        let check = if detail.starts_with(OVER_BUDGET) {
            "selection_budget"
        } else {
            "selection"
        };
        (check, detail)
    })
}

/// The detail a selection over [`RecordedOptions::max_selection_answers`]
/// starts with; [`selection`] names it `selection_budget`.
const OVER_BUDGET: &str = "recorded selection is over the answer budget";

fn selection_answer(
    line: &Line,
    before: &Value,
    result: &Value,
    deck: &[u32],
    options: &RecordedOptions,
) -> Result<ExactSolveActionV1, String> {
    const NO_ANSWER: &str = "recorded selection has no unique supported Rust answer";
    let legal = line.legal();
    let pending = before["player"]["pending"]
        .as_array()
        .filter(|p| !p.is_empty());
    let kind = result["type"].as_str().unwrap_or("");
    // Knowledge Demon's curse is the monster's modal, parked on the enemy
    // turn: the player's own `pending` is empty (#3156). canSkip=false.
    let curse = before["player"]["enemy_pending"]
        .as_array()
        .filter(|enemy| pending.is_none() && enemy.first().is_some_and(|tag| tag == "KD_CURSE"));
    if let Some(enemy) = curse {
        let options = enemy
            .get(1)
            .and_then(Value::as_array)
            .ok_or("Knowledge Demon curse choice has no option list")?;
        if kind != "Index" {
            return Err("recorded Knowledge Demon curse choice is not an Index".to_owned());
        }
        let index = one_display_index(result)?;
        if index < 0 || index as usize >= options.len() {
            return Err("recorded Knowledge Demon curse index outside the offered set".to_owned());
        }
        let wire = option_index(index as u32);
        return if legal.contains(&wire) {
            Ok(wire)
        } else {
            Err("recorded Knowledge Demon curse choice is not offered by Rust".to_owned())
        };
    }
    let pending_kind = pending.and_then(|p| p[0].as_str()).unwrap_or("");
    if kind == "Index"
        && (choose_a_card(pending_kind).is_some() || pending_kind == "generation_relic_select")
    {
        let mut index = one_display_index(result)?;
        if let Some((slot, skippable)) = choose_a_card(pending_kind) {
            let options = pending
                .and_then(|p| p.get(slot))
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            if index == -1 && skippable {
                // A skip is recorded as [-1]; Rust offers it as ordinal len(options).
                index = options as i64;
            } else if index < 0 || index as usize >= options {
                return Err("recorded selection index outside the offered cards".to_owned());
            }
        }
        let wire = u32::try_from(index)
            .map(option_index)
            .map_err(|_| NO_ANSWER.to_owned())?;
        if legal.contains(&wire) {
            return Ok(wire);
        }
        return Err(NO_ANSWER.to_owned());
    }
    if kind == "CombatCard" {
        // The recorded list is the player's whole answer, and it may be
        // empty: a selection whose minimum is zero, confirmed with nothing
        // picked (Gambling Chip, an "up to N" pick). The engine names that
        // answer as the one offered answer selecting no card
        // (`rust_replay._selection` carries the IL, #3756).
        let indexes = result["combat_card_indexes"]
            .as_array()
            .ok_or("recorded selection needs a list of physical cards")?;
        let uids = indexes
            .iter()
            .map(|index| uid_map(deck, index))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(budget) = options.max_selection_answers {
            let offered = legal
                .iter()
                .filter(|action| matches!(action, ExactSolveActionV1::Select { .. }))
                .count();
            if offered > budget {
                return Err(format!(
                    "{OVER_BUDGET}: {offered} answers offered, {budget} allowed"
                ));
            }
        }
        // The engine runs the rule in-process (`recorded_selection_answer`,
        // #3125): each offered answer decoded through the transition's own
        // enumerator, kept only if it names exactly these uids in this order
        // and applies, refused when two do. It also names Ashwater's and
        // Gambler's Brew's ordered answers, which `legal` does not offer.
        return match engine::recorded_selection_answer(&line.state, &line.catalog, &uids) {
            Ok(Some(answer)) => Ok(select(answer)),
            Ok(None) => Err(NO_ANSWER.to_owned()),
            Err(error) => Err(error.to_string()),
        };
    }
    Err(NO_ANSWER.to_owned())
}

/// How many choices one paused action may open before
/// [`unrecorded_choice_answers`] refuses to follow it further.
const UNRECORDED_CHOICE_DEPTH: usize = 4;
/// Answers [`unrecorded_choice_answers`] may apply for one paused action.
const UNRECORDED_CHOICE_BUDGET: usize = 4096;
/// Whole-line retries [`recorded_line_with`] spends on interchangeable
/// answers to unrecorded choices.
const UNRECORDED_CHOICE_RETRIES: usize = 64;
/// The HP a fixed-state relic pet (Byrdine, Byrdpip, Paels Legion) holds for
/// the whole fight (`RELIC_PET_HP` in `tools/eval_suite.py`, which cites the
/// IL).
const RELIC_PET_HP: i64 = 9999;

fn pending_open(state: &Value) -> bool {
    state["player"]["pending"][0].is_string()
}

/// Whether an engine state shows what a native completed-action checkpoint
/// shows: the visible half of `rust_replay.check_native_snapshot` (the
/// player's HP, max HP, block, energy and turn; each living monster's HP, max
/// HP and block, in order; every pile's cards by id and upgrade, in order),
/// plus each card's enchantment. The RNG rows, gold, stars, potions and orbs
/// that the census compares afterwards are not read here, and neither is a
/// monster's kind.
///
/// A player's pet is a native creature with a `monster_id` and no engine
/// monster, so it is compared apart and left out of the monster list, as
/// `check_native_checkpoint` in `tools/eval_suite.py` does (the IL for each
/// is cited there): Osty against the player's `ally` slot, `["OSTY", hp,
/// max_hp]` while it lives and absent otherwise; Wuppy against the player's
/// `wuppy` slot, `[hp, max_hp]` with no Block; and a fixed relic pet
/// (Byrdine, Byrdpip, Paels Legion) against the state its monster model fixes,
/// 9999 of 9999 HP and no Block.
///
/// The enchantment is read because two copies of a card that differ only by
/// it are different answers to a choice. A native `CLONE` on a card the
/// engine carries no enchantment for is equal: the canonical entry drops that
/// marker (`_same_card` in `tools/eval_suite.py`, #3329).
fn reaches_checkpoint(state: &Value, native: &Value) -> bool {
    let empty = Vec::new();
    let creatures = native["creatures"].as_array().unwrap_or(&empty);
    let players = native["players"].as_array().unwrap_or(&empty);
    let heroes: Vec<&Value> = creatures
        .iter()
        .filter(|c| !c["player_id"].is_null())
        .collect();
    let ([player], [hero]) = (players.as_slice(), heroes.as_slice()) else {
        return false;
    };
    let field = |key: &str, default: i64| state["player"][key].as_i64().unwrap_or(default);
    let resources = [
        (field("hp", 0), &hero["current_hp"]),
        (field("max_hp", 0), &hero["max_hp"]),
        (field("block", 0), &hero["block"]),
        (field("energy", 3), &player["energy"]),
        (field("turn", 1), &player["turn_number"]),
    ];
    if resources
        .iter()
        .any(|(engine, native)| native.as_i64() != Some(*engine))
    {
        return false;
    }
    let number = |value: &Value| value.as_i64().unwrap_or(0);
    fn pet(creature: &Value) -> Option<&str> {
        creature["monster_id"]
            .as_str()
            .map(|id| id.strip_prefix("MONSTER.").unwrap_or(id))
            .filter(|id| PLAYER_PETS.contains(id))
    }
    let mut osty = 0;
    let mut wuppy = 0;
    for creature in creatures {
        let hp = number(&creature["current_hp"]);
        let shown = match pet(creature) {
            Some("OSTY") => {
                osty += 1;
                let expected = if hp > 0 {
                    serde_json::json!(["OSTY", hp, number(&creature["max_hp"])])
                } else {
                    Value::Null
                };
                osty == 1 && state["player"]["ally"] == expected
            }
            Some("WUPPY") => {
                wuppy += 1;
                let expected = serde_json::json!([hp, number(&creature["max_hp"])]);
                wuppy == 1
                    && state["player"]["wuppy"] == expected
                    && number(&creature["block"]) == 0
            }
            Some(_) => {
                [hp, number(&creature["max_hp"]), number(&creature["block"])]
                    == [RELIC_PET_HP, RELIC_PET_HP, 0]
            }
            None => true,
        };
        if !shown {
            return false;
        }
    }
    let engine_monsters: Vec<[i64; 3]> = state["monsters"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|m| number(&m["hp"]) > 0)
        .map(|m| [number(&m["hp"]), number(&m["max_hp"]), number(&m["block"])])
        .collect();
    let native_monsters: Vec<[i64; 3]> = creatures
        .iter()
        .filter(|c| !c["monster_id"].is_null() && pet(c).is_none())
        .filter(|c| number(&c["current_hp"]) > 0)
        .map(|c| {
            [
                number(&c["current_hp"]),
                number(&c["max_hp"]),
                number(&c["block"]),
            ]
        })
        .collect();
    if engine_monsters != native_monsters {
        return false;
    }
    let same_enchantment = |card: &Value, recorded: &Value| match card["enchantment"].as_array() {
        Some(own) => {
            // The engine spells a once-per-combat enchantment that has fired
            // as `GLAM_USED`, `SOWN_USED` or `SWIFT_USED` (`boundary.rs`);
            // the game's card keeps the enchantment's own id.
            let id = own.first().and_then(Value::as_str);
            id.map(|id| id.strip_suffix("_USED").unwrap_or(id)) == recorded["id"].as_str()
                && recorded["id"].is_string()
                && own.get(1).and_then(Value::as_i64) == recorded["level"].as_i64()
        }
        None => recorded.is_null() || recorded["id"] == "CLONE",
    };
    player["piles"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .all(|pile| {
            let name = pile["pile_type"].as_str().unwrap_or("").to_lowercase();
            let held = cards_of(state, &name);
            let recorded = pile["cards"].as_array().unwrap_or(&empty);
            held.len() == recorded.len()
                && held.iter().zip(recorded).all(|(card, row)| {
                    card["id"].as_str() == row["card"]["id"].as_str()
                        && card["id"].is_string()
                        && number(&card["upgrade"]) == number(&row["card"]["upgrade_level"])
                        && same_enchantment(card, &row["card"]["enchantment"])
                })
        })
}

/// [`reaches_checkpoint`] for an engine state, for a caller outside this
/// module (`diff-serve`'s `reaches_checkpoint`, which the census asks so that
/// it and [`recorded_line_with`] judge an attempt alike).
///
/// # Errors
///
/// The boundary's detail when the state does not project.
pub fn state_reaches_checkpoint(
    state: &HotState,
    catalog: &Catalog,
    native: &Value,
) -> Result<bool, String> {
    let document = HotBoundary::try_to_canonical(state, catalog).map_err(|e| e.to_string())?;
    let value = serde_json::to_value(&document).map_err(|e| e.to_string())?;
    Ok(reaches_checkpoint(&value, native))
}

/// A projected state with every card's and monster's `uid` removed: two
/// states equal under it differ at most in which of several identical
/// physical cards is where.
fn without_uids(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| key.as_str() != "uid")
                .map(|(key, value)| (key.clone(), without_uids(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(without_uids).collect()),
        other => other.clone(),
    }
}

/// The answers to an open choice that the capture did not record, read from
/// the checkpoint the paused action wrote when it finished.
///
/// A capture normally holds a `PlayerChoice` for every choice the player
/// answered, then the `ResumeAction` of the action that asked. A fight played
/// through a card selector pushed over the game's screens holds only the
/// resume: a mod that installs its own `CardSelectCmd` local selector answers
/// every combat choice through `CardSelectorStack.LocalSelector`, whose branch
/// in `sts2.dll` (e.g. v0.115.0 `CardSelectCmd/<FromHand>d__14::MoveNext`,
/// RVA `0x454ea4`, `IL_025c..IL_02ea`) branches straight to
/// `SignalPlayerChoiceEnded` (`IL_0433`), skipping
/// `PlayerChoiceSynchronizer::SyncLocalChoice` (`IL_0378..IL_039e`, #4281).
///
/// The answer is still in the file. The action that asked writes one
/// `finished action execution` checksum when it finishes
/// (`RunManager::SendPostActionChecksum`, cited on
/// [`inputs_cancelled_at_combat_end`]), and that checksum carries every pile.
/// So each offered `select` is applied to a copy of `state`, following any
/// further choice the same action opens, and an answer is kept when the state
/// the action finishes in is the checkpoint's ([`reaches_checkpoint`]).
///
/// With `play`, the choice is the one a card play carries in its own wire
/// (Burning Pact's card to exhaust), `state` is the state before the play,
/// and the answers are that play with each other Hand card selected.
///
/// Returns the first answer of every sequence that reaches the checkpoint, in
/// the order `legal` offers them. More than one is returned only when the
/// finished states are equal apart from card uids, which is two identical
/// physical cards; which of them it was is the caller's to settle against the
/// rest of the line. No new native semantics: every transition is the
/// engine's existing one.
///
/// # Errors
///
/// A detail naming why no answer is given: none reaches the checkpoint, two
/// that can be told apart do, an offered answer does not apply, or the search
/// is over its depth or budget.
pub fn unrecorded_choice_answers(
    state: &HotState,
    catalog: &Catalog,
    native: &Value,
    play: Option<&ExactSolveActionV1>,
    max_selection_answers: Option<usize>,
) -> Result<Vec<ExactSolveActionV1>, String> {
    struct Search<'a> {
        catalog: &'a Catalog,
        native: &'a Value,
        limit: Option<usize>,
        spent: usize,
        found: Vec<(ExactSolveActionV1, Value)>,
    }
    fn walk(
        search: &mut Search<'_>,
        state: &HotState,
        offered: Vec<ExactSolveActionV1>,
        depth: usize,
        first: Option<&ExactSolveActionV1>,
    ) -> Result<(), String> {
        if let Some(limit) = search.limit.filter(|limit| offered.len() > *limit) {
            return Err(format!(
                "{OVER_BUDGET}: {} answers offered, {limit} allowed",
                offered.len()
            ));
        }
        for wire in offered {
            search.spent += 1;
            if search.spent > UNRECORDED_CHOICE_BUDGET {
                return Err(format!(
                    "{OVER_BUDGET}: an unrecorded choice needs more than \
                     {UNRECORDED_CHOICE_BUDGET} answers applied"
                ));
            }
            // An offered answer the engine cannot apply or project may be
            // the one that was taken, so the choice is not read past it.
            let unapplied = |detail: String| format!("an offered answer does not apply: {detail}");
            let action = Action::try_from(wire.clone()).map_err(unapplied)?;
            let next = engine::apply_action(state, search.catalog, &action)
                .map(|transition| transition.state)
                .map_err(|error| unapplied(error.to_string()))?;
            let document = HotBoundary::try_to_canonical(&next, search.catalog)
                .map_err(|error| unapplied(error.to_string()))?;
            let value = serde_json::to_value(&document).map_err(|e| e.to_string())?;
            let first = first.unwrap_or(&wire);
            if pending_open(&value) {
                if depth + 1 >= UNRECORDED_CHOICE_DEPTH {
                    return Err(
                        "an unrecorded choice opens more choices than are followed".to_owned()
                    );
                }
                let selects = selects_offered(&next, search.catalog);
                walk(search, &next, selects, depth + 1, Some(first))?;
            } else if reaches_checkpoint(&value, search.native) {
                search.found.push((first.clone(), without_uids(&value)));
            }
        }
        Ok(())
    }
    fn selects_offered(state: &HotState, catalog: &Catalog) -> Vec<ExactSolveActionV1> {
        engine::legal_actions(state, catalog)
            .into_iter()
            .filter(|action| matches!(action, Action::Select { .. }))
            .map(Into::into)
            .collect()
    }
    let offered = match play {
        // The play's own selection (Burning Pact): every other Hand card, by
        // its physical uid, which `apply` accepts whether or not `legal`
        // offers that copy (`play_is_offered`).
        Some(ExactSolveActionV1::Play { uid, target, .. }) => {
            let document =
                HotBoundary::try_to_canonical(state, catalog).map_err(|e| e.to_string())?;
            let value = serde_json::to_value(&document).map_err(|e| e.to_string())?;
            cards_of(&value, "hand")
                .iter()
                .filter_map(uid_of)
                .filter(|held| held != uid)
                .map(|held| ExactSolveActionV1::Play {
                    uid: *uid,
                    target: *target,
                    selection: Some(held),
                })
                .collect()
        }
        Some(_) => return Err("only a card play carries its own selection".to_owned()),
        None => selects_offered(state, catalog),
    };
    let mut search = Search {
        catalog,
        native,
        limit: max_selection_answers,
        spent: 0,
        found: Vec::new(),
    };
    walk(&mut search, state, offered, 0, None)?;
    let found = search.found;
    let Some((_, finished)) = found.first() else {
        return Err("no offered answer reaches the game's checkpoint".to_owned());
    };
    if found.iter().any(|(_, other)| other != finished) {
        return Err("answers that can be told apart reach the game's checkpoint alike".to_owned());
    }
    let mut answers: Vec<ExactSolveActionV1> = Vec::new();
    for (answer, _) in found {
        if !answers.contains(&answer) {
            answers.push(answer);
        }
    }
    Ok(answers)
}

/// The plays and potions among `actions`: each wrote one completed-action
/// checkpoint ([`inputs_cancelled_at_combat_end`]).
fn completed_inputs(actions: &[ExactSolveActionV1]) -> usize {
    actions
        .iter()
        .filter(|action| {
            matches!(
                action,
                ExactSolveActionV1::Play { .. } | ExactSolveActionV1::Potion { .. }
            )
        })
        .count()
}

/// The `finished action execution` checkpoint of the play or potion the
/// engine is paused inside: the `applied`-th such checksum, by the count
/// [`inputs_cancelled_at_combat_end`] rests on, and only when its context
/// names the recorded input (`rust_replay.NativeChecks.start`).
fn paused_action_checkpoint<'a>(
    replay: &'a Value,
    applied: usize,
    owner: &(&'static str, String),
) -> Option<&'a Value> {
    let checkpoint = replay["checksums"]
        .as_array()?
        .iter()
        .filter(|checksum| {
            checksum["context"].as_str().is_some_and(|context| {
                context.starts_with("finished action execution PlayCardAction ")
                    || context.starts_with("finished action execution UsePotionAction ")
            })
        })
        .nth(applied.checked_sub(1)?)?;
    let context = checkpoint["context"].as_str()?;
    (context.contains(owner.0) && context.contains(&owner.1))
        .then(|| &checkpoint["full_state"])
        .filter(|state| state.is_object())
}

/// Resolve every recorded input of `replay` (a decoded `.mcr`) to an engine
/// action from `entry` and apply it, in order.
///
/// # Errors
///
/// [`LineDiverged`] when an input cannot be reproduced exactly, the root is
/// refused, or the inputs end before the engine's combat does.
pub fn recorded_line(
    entry: &CanonicalStateV2,
    replay: &Value,
) -> Result<RecordedLine, LineDiverged> {
    recorded_line_with(entry, replay, &RecordedOptions::default())
}

/// [`recorded_line`] under a caller's limits.
///
/// # Errors
///
/// As [`recorded_line`], plus `selection_budget` when a selection offers more
/// answers than `options` allows.
pub fn recorded_line_with(
    entry: &CanonicalStateV2,
    replay: &Value,
    options: &RecordedOptions,
) -> Result<RecordedLine, LineDiverged> {
    settle_interchangeable(|forced, ties, off_checkpoint| {
        resolve_line(entry, replay, options, forced, ties, off_checkpoint)
    })
}

/// Run `attempt` until one settles which of several identical cards each
/// unrecorded choice took.
///
/// `forced[k]` is which interchangeable answer the k-th unrecorded choice
/// takes ([`unrecorded_choice_answers`]); an attempt reports how many each
/// one had in `ties`. The first of them is taken until the line diverges
/// after it; then the last choice with another answer left takes its next
/// one, depth first. Identical cards differ only in which recorded card index
/// names them, so a wrong one shows as a later input that cannot be resolved,
/// or as a later play that finishes in a state its checkpoint does not show
/// (the engine orders some piles by uid; eval fixture sweep, 2026-11-16),
/// which an attempt reports as the step and turn in `off_checkpoint`. An
/// attempt is the line when neither happens.
///
/// When no attempt is, and none had a choice between identical cards, the one
/// attempt's own divergence stands. Otherwise nothing says which card was
/// taken, and the line is refused as `unrecorded_choice`, naming how the
/// first attempt failed and whether the retries ran out before every
/// combination was tried. No attempt known to be off a checkpoint is returned.
fn settle_interchangeable<T>(
    mut attempt: impl FnMut(
        &[usize],
        &mut Vec<usize>,
        &mut Option<(usize, i64)>,
    ) -> Result<T, LineDiverged>,
) -> Result<T, LineDiverged> {
    let mut forced: Vec<usize> = Vec::new();
    let mut first: Option<LineDiverged> = None;
    let mut alternatives = false;
    let mut tried = 0;
    let mut untried = true;
    while tried <= UNRECORDED_CHOICE_RETRIES {
        tried += 1;
        let mut ties = Vec::new();
        let mut off_checkpoint = None;
        let result = attempt(&forced, &mut ties, &mut off_checkpoint);
        alternatives |= ties.iter().any(|&n| n > 1);
        let failed = match (result, off_checkpoint) {
            (Ok(line), None) => return Ok(line),
            (Ok(_), Some((step, turn))) => LineDiverged {
                check: "checkpoint",
                detail: "a later play finished in a state its checkpoint does not show".to_owned(),
                step,
                turn,
            },
            (Err(error), _) => error,
        };
        first.get_or_insert(failed);
        let taken = |at: usize| forced.get(at).copied().unwrap_or(0);
        let Some(at) = (0..ties.len()).rev().find(|&at| taken(at) + 1 < ties[at]) else {
            untried = false;
            break;
        };
        let mut next: Vec<usize> = (0..at).map(taken).collect();
        next.push(taken(at) + 1);
        forced = next;
    }
    let first = first.expect("at least one attempt ran");
    if !alternatives {
        return Err(first);
    }
    let tried_all = if untried {
        format!("the first {tried} ways to take them were tried and more remain")
    } else {
        format!("all {tried} ways to take them were tried")
    };
    Err(LineDiverged {
        check: "unrecorded_choice",
        detail: format!(
            "an unrecorded choice was among identical cards and {tried_all}; the first: {}: {}",
            first.check, first.detail
        )
        .chars()
        .take(220)
        .collect(),
        step: first.step,
        turn: first.turn,
    })
}

/// One attempt at the line, under `forced` (see [`recorded_line_with`]).
/// `ties` receives, per unrecorded choice met, how many interchangeable
/// answers it had. `off_checkpoint` is set to the step and turn at which,
/// after one that had several, a play or potion first finished in a state its
/// checkpoint does not show.
fn resolve_line(
    entry: &CanonicalStateV2,
    replay: &Value,
    options: &RecordedOptions,
    forced: &[usize],
    ties: &mut Vec<usize>,
    off_checkpoint: &mut Option<(usize, i64)>,
) -> Result<RecordedLine, LineDiverged> {
    let root = serde_json::to_value(entry).expect("canonical state serializes");
    let diverged_at = |check: &'static str, detail: String, step: usize, turn: i64| LineDiverged {
        check,
        detail: detail.chars().take(220).collect(),
        step,
        turn,
    };
    let root_turn = turn_of(&root);
    let events = replay["events"]
        .as_array()
        .filter(|e| !e.is_empty() && e.len() <= RECORDED_INPUT_BUDGET);
    let Some(events) = events else {
        return Err(diverged_at(
            "recorded_input_budget",
            "recorded input count outside the replay budget".to_owned(),
            0,
            root_turn,
        ));
    };
    let deck =
        deal(&root, replay).map_err(|detail| diverged_at("entry_deal", detail, 0, root_turn))?;
    let refused = |detail: String| diverged_at("root_refused", detail, 0, root_turn);
    entry
        .validate_schema()
        .map_err(|e| refused(format!("{e:?}")))?;
    let catalog = HotBoundary::catalog_from_canonical(entry).map_err(|e| refused(e.to_string()))?;
    let state = HotBoundary::from_canonical(entry, &catalog).map_err(|e| refused(e.to_string()))?;
    engine::admit(entry, &state, &catalog).map_err(|e| refused(e.to_string()))?;
    let mut line = Line {
        catalog,
        state,
        events: Vec::new(),
    };

    let mut actions: Vec<ExactSolveActionV1> = Vec::new();
    let mut digests = Vec::new();
    let mut nonrepresentative = 0;
    let mut consumed = BTreeSet::new();
    let mut before = root;
    // Inputs waiting behind an open hook choice, and the events still to
    // resolve: a waiting input goes back to the front once the choice is
    // answered (`input_behind_open_choice`).
    let mut queued: Vec<(usize, &Value)> = Vec::new();
    let mut todo: VecDeque<(usize, &Value)> = events.iter().enumerate().collect();
    // The play or potion the engine is paused inside, as the two parts of its
    // completed-action checkpoint's context ([`paused_action_checkpoint`]).
    let mut owner: Option<(&'static str, String)> = None;
    while let Some((index, event)) = todo.pop_front() {
        if consumed.contains(&index) {
            continue;
        }
        let diverged = |check: &'static str, detail: String| {
            diverged_at(check, detail, actions.len(), turn_of(&before))
        };
        let action = &event["action"];
        let kind = action["type"].as_str().unwrap_or("");
        let event_type = event["event_type"].as_str().unwrap_or("");
        let is_input = matches!(
            kind,
            "NetPlayCardAction"
                | "NetUsePotionAction"
                | "NetDiscardPotionGameAction"
                | "NetEndPlayerTurnAction"
        );
        if before["player"]["over"] == true {
            if is_input {
                if inputs_cancelled_at_combat_end(replay, &before, &actions) {
                    continue;
                }
                return Err(diverged("premature_combat_end", kind.to_owned()));
            }
            continue;
        }
        match input_behind_open_choice(&before, kind) {
            Some(BehindOpenChoice::Cancelled) => continue,
            Some(BehindOpenChoice::Queued) => {
                queued.push((index, event));
                continue;
            }
            None => {}
        }
        let wire = if matches!(kind, "NetPlayCardAction" | "NetUsePotionAction") {
            let target = match (action["target_id"].as_u64(), &action["target_player_id"]) {
                (Some(tid), player) if tid != 0 && !player.is_u64() => {
                    // A target is the monster's CREATION ordinal, never its slot.
                    let matches: Vec<usize> = before["monsters"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .filter(|(_, m)| m["uid"].as_u64().unwrap_or(0) == tid - 1)
                        .map(|(i, _)| i)
                        .collect();
                    match matches.as_slice() {
                        [slot] => u8::try_from(*slot).ok(),
                        _ => None,
                    }
                    .map(Some)
                    .ok_or_else(|| {
                        diverged(
                            "target_identity",
                            format!("recorded target {tid} at input {index}"),
                        )
                    })?
                }
                _ => None,
            };
            let mut wire = if kind == "NetPlayCardAction" {
                let uid = uid_map(&deck, &action["combat_card_index"])
                    .map_err(|detail| diverged("card_identity", detail))?;
                let recorded = action["card_id"].as_str().unwrap_or("");
                let recorded = recorded.strip_prefix("CARD.").unwrap_or(recorded);
                let held = cards_of(&before, "hand")
                    .iter()
                    .find(|card| uid_of(card) == Some(uid));
                if !held.is_some_and(|card| card["id"].as_str() == Some(recorded)) {
                    return Err(diverged(
                        "card_identity",
                        format!("recorded card identity mismatch at input {index}"),
                    ));
                }
                owner = Some((
                    "PlayCardAction card:",
                    format!(" index: {} targetid:", action["combat_card_index"]),
                ));
                ExactSolveActionV1::Play {
                    uid,
                    target,
                    selection: None,
                }
            } else {
                let slot = action["potion_index"]
                    .as_u64()
                    .and_then(|slot| u8::try_from(slot).ok());
                let Some(slot) = slot else {
                    return Err(diverged(
                        "not_legal",
                        format!("{kind} is not legal at input {index}"),
                    ));
                };
                owner = Some(("UsePotionAction ", format!(" index: {slot} target:")));
                ExactSolveActionV1::Potion { slot, target }
            };
            let legal = line.legal();
            let mut offered = if kind == "NetPlayCardAction" {
                play_is_offered(&before, &legal, &wire)
            } else {
                legal.contains(&wire)
            };
            if !offered && kind == "NetPlayCardAction" {
                // An immediate one-card choice belongs to the play wire
                // (Burning Pact); consume only its adjacent recorded choice.
                let following = todo.front().copied();
                let selected = following
                    .filter(|(_, next)| next["event_type"] == "PlayerChoice")
                    .and_then(|(next_index, next)| {
                        Some((
                            next_index,
                            next["result"]["combat_card_indexes"].as_array()?,
                        ))
                    })
                    .filter(|(_, selected)| selected.len() == 1);
                if let (
                    Some((next_index, selected)),
                    ExactSolveActionV1::Play { uid, target, .. },
                ) = (selected, &wire)
                {
                    let picked = uid_map(&deck, &selected[0])
                        .map_err(|detail| diverged("card_identity", detail))?;
                    let combined = ExactSolveActionV1::Play {
                        uid: *uid,
                        target: *target,
                        selection: Some(picked),
                    };
                    if play_is_offered(&before, &legal, &combined) {
                        wire = combined;
                        consumed.insert(next_index);
                        offered = true;
                    }
                } else if following.is_none_or(|(_, next)| next["event_type"] != "PlayerChoice") {
                    // No choice was recorded at all: the game resolved the
                    // body's selection without asking.
                    if let Some(sole) = sole_offered_selection(&before, &legal, &wire) {
                        wire = sole;
                        offered = true;
                    } else if following
                        .is_some_and(|(_, next)| next["event_type"] == "ResumeAction")
                    {
                        // The play's own selection was answered and not
                        // recorded ([`unrecorded_choice_answers`]). A play
                        // with no such answer stays `not_legal` below.
                        let answers = owner
                            .as_ref()
                            .and_then(|paused| {
                                paused_action_checkpoint(
                                    replay,
                                    completed_inputs(&actions) + 1,
                                    paused,
                                )
                            })
                            .and_then(|native| {
                                unrecorded_choice_answers(
                                    &line.state,
                                    &line.catalog,
                                    native,
                                    Some(&wire),
                                    options.max_selection_answers,
                                )
                                .ok()
                            });
                        let taken = forced.get(ties.len()).copied().unwrap_or(0);
                        if let Some(answer) = answers.as_ref().and_then(|a| a.get(taken)) {
                            ties.push(answers.as_ref().map_or(0, Vec::len));
                            wire = answer.clone();
                            offered = true;
                        }
                    }
                }
            }
            if !offered {
                return Err(diverged(
                    "not_legal",
                    format!("{kind} is not legal at input {index}"),
                ));
            }
            if kind == "NetPlayCardAction" && !legal.contains(&wire) {
                nonrepresentative += 1;
            }
            wire
        } else if kind == "NetDiscardPotionGameAction" {
            let slot = action["potion_slot_index"]
                .as_u64()
                .and_then(|slot| u8::try_from(slot).ok());
            let occupied = slot.is_some_and(|slot| {
                before["player"]["potion_slots"]
                    .as_array()
                    .and_then(|slots| slots.get(usize::from(slot)))
                    .is_some_and(|entry| !entry.is_null())
            });
            let Some(slot) = slot.filter(|_| occupied && before["player"]["pending"].is_null())
            else {
                return Err(diverged(
                    "not_legal",
                    format!("{kind} is not legal at input {index}"),
                ));
            };
            ExactSolveActionV1::DiscardPotion { slot }
        } else if kind == "NetEndPlayerTurnAction" {
            if action["turn_number"].as_i64() != Some(turn_of(&before)) {
                return Err(diverged(
                    "turn_number",
                    format!(
                        "recorded turn {} at engine turn {}",
                        action["turn_number"],
                        turn_of(&before)
                    ),
                ));
            }
            ExactSolveActionV1::End
        } else if event_type == "PlayerChoice" {
            selection(&line, &before, &event["result"], &deck, options)
                .map_err(|(check, detail)| diverged(check, detail))?
        } else if let Some(paused) = owner.as_ref().filter(|_| {
            // The paused action resumed and the capture holds no answer to
            // its open choice before the next input.
            event_type == "ResumeAction"
                && pending_open(&before)
                && !todo
                    .iter()
                    .take_while(|(_, next)| next["event_type"] != "GameAction")
                    .any(|(_, next)| next["event_type"] == "PlayerChoice")
        }) {
            let applied = completed_inputs(&actions);
            let Some(native) = paused_action_checkpoint(replay, applied, paused) else {
                return Err(diverged(
                    "unrecorded_choice",
                    format!("no checkpoint for the action paused at input {index}"),
                ));
            };
            let answers = unrecorded_choice_answers(
                &line.state,
                &line.catalog,
                native,
                None,
                options.max_selection_answers,
            )
            .map_err(|detail| {
                let check = if detail.starts_with(OVER_BUDGET) {
                    "selection_budget"
                } else {
                    "unrecorded_choice"
                };
                diverged(check, format!("{detail} at input {index}"))
            })?;
            let taken = forced.get(ties.len()).copied().unwrap_or(0);
            ties.push(answers.len());
            let Some(answer) = answers.get(taken) else {
                return Err(diverged(
                    "unrecorded_choice",
                    format!("no such answer at input {index}"),
                ));
            };
            answer.clone()
        } else if matches!(event_type, "HookAction" | "ResumeAction")
            || kind == "NetReadyToBeginEnemyTurnAction"
        {
            continue;
        } else {
            return Err(diverged(
                "unsupported_event",
                format!("{event_type}/{kind} at input {index}"),
            ));
        };
        let next = match &wire {
            ExactSolveActionV1::DiscardPotion { slot } => {
                engine::apply_discard_potion(&line.state, &line.catalog, *slot, &mut line.events)
                    .map_err(|error| diverged("rust_apply_refused", error.to_string()))?
            }
            _ => {
                let action: Action = wire
                    .clone()
                    .try_into()
                    .map_err(|detail: String| diverged("rust_apply_refused", detail))?;
                engine::apply_action_into(&line.state, &line.catalog, &action, &mut line.events)
                    .map_err(|error| diverged("rust_apply_refused", error.to_string()))?
            }
        };
        line.state = next;
        let (document, value) = line
            .project()
            .map_err(|detail| diverged("rust_apply_refused", detail))?;
        before = value;
        actions.push(wire);
        digests.push(document.differential_digest());
        // The owner is cleared whenever its action has finished; its
        // checkpoint is read only after an answer that had alternatives.
        if !pending_open(&before)
            && let Some(finished) = owner.take().filter(|_| ties.iter().any(|&n| n > 1))
        {
            let native = paused_action_checkpoint(replay, completed_inputs(&actions), &finished);
            if native.is_some_and(|native| !reaches_checkpoint(&before, native)) {
                off_checkpoint.get_or_insert((actions.len(), turn_of(&before)));
            }
        }
        if !queued.is_empty() {
            // The choice the inputs waited behind has just been answered.
            if before["player"]["pending"][0].is_string() {
                let (waiting, input) = queued[0];
                return Err(diverged_at(
                    "not_legal",
                    format!(
                        "{} at input {waiting} waits behind a second open choice",
                        input["action"]["type"].as_str().unwrap_or("")
                    ),
                    actions.len(),
                    turn_of(&before),
                ));
            }
            for waiting in queued.drain(..).rev() {
                todo.push_front(waiting);
            }
        }
    }
    if let Some((waiting, input)) = queued.first() {
        return Err(diverged_at(
            "not_legal",
            format!(
                "{} at input {waiting} waits behind a choice the capture never answers",
                input["action"]["type"].as_str().unwrap_or("")
            ),
            actions.len(),
            turn_of(&before),
        ));
    }
    if before["player"]["over"] != true {
        return Err(diverged_at(
            "combat_not_complete",
            "recorded inputs ended before the engine's combat".to_owned(),
            actions.len(),
            turn_of(&before),
        ));
    }
    let hp = before["player"]["hp"].as_i64().unwrap_or(0);
    Ok(RecordedLine {
        actions,
        step_digests: digests,
        terminal: json!({"hp": hp, "turn": turn_of(&before), "over": true, "won": hp > 0}),
        nonrepresentative_uids: nonrepresentative,
    })
}

/// What a capture says about WHICH fight it records, for a caller that has to
/// pair captures with a run's fights (`review_provenance.analyze_bundle`'s
/// association inputs): the run's seed and start time, the 0-based history
/// depth of the node being fought, the encounter the act's pools select for
/// each node type, and the monsters in the first native checkpoint.
///
/// `history_depth` is null, with `history_depth_issue` naming why, when the
/// capture's own map history is malformed or inconsistent (`_history_depth`).
#[must_use]
pub fn capture_summary(replay: &Value) -> Value {
    let run = &replay["run"];
    let depth = history_depth(run);
    let act = run["current_act_index"].as_u64().unwrap_or(u64::MAX) as usize;
    let rooms = &run["acts"][act]["rooms"];
    let named = |id: Option<&str>| {
        id.filter(|id| !id.is_empty())
            .map_or(Value::Null, |id| json!(format!("ENCOUNTER.{id}")))
    };
    let selected = |ids: &str, visited: &str| {
        named(
            rooms[visited]
                .as_u64()
                .and_then(|index| rooms[ids].get(index as usize))
                .and_then(Value::as_str),
        )
    };
    let boss = named(match rooms["bosses_visited"].as_u64() {
        Some(0) => rooms["boss_id"].as_str(),
        Some(1) => rooms["second_boss_id"].as_str(),
        _ => None,
    });
    // `NetFullCombatState::FromRun` (v0.115.0 `sts2.dll` RVA `0x136084`,
    // `IL_00e3..0125`) serializes every creature in `ICombatState.Creatures`,
    // including player pets (`PLAYER_PETS`), while `.run` `room.monster_ids`
    // only lists enemies. Exclude pets so event-node association compares
    // enemies against enemies.
    let monsters: Vec<Value> = replay["checksums"][0]["full_state"]["creatures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|creature| creature["monster_id"].as_str())
        .map(|id| id.strip_prefix("MONSTER.").unwrap_or(id))
        .filter(|id| !PLAYER_PETS.contains(id))
        .map(|id| json!(id))
        .collect();
    json!({
        "version": replay["version"],
        "seed": run["rng"]["seed"],
        "start_time": run["start_time"],
        "players": run["players"].as_array().map_or(0, Vec::len),
        "history_depth": depth.as_ref().ok(),
        "history_depth_issue": depth.as_ref().err(),
        "selected_encounter": {
            "monster": selected("normal_encounter_ids", "normal_encounters_visited"),
            "elite": selected("elite_encounter_ids", "elites_visited"),
            "boss": boss,
        },
        "monsters": monsters,
        "events": replay["events"].as_array().map_or(0, Vec::len),
    })
}

/// The 0-based node index a capture was taken at (`_history_depth`): the
/// number of completed history entries, which must equal the prior acts'
/// entries plus the current act's visited coordinates, less the node being
/// fought.
fn history_depth(run: &Value) -> Result<usize, &'static str> {
    const INVALID: &str = "history_depth_invalid";
    let history = run["map_point_history"].as_array().ok_or(INVALID)?;
    let acts: Vec<usize> = history
        .iter()
        .map(|act| act.as_array().map(Vec::len))
        .collect::<Option<_>>()
        .ok_or(INVALID)?;
    let depth: usize = acts.iter().sum();
    let act_index = match &run["current_act_index"] {
        Value::Null => 0,
        value => value.as_u64().ok_or(INVALID)? as usize,
    };
    let visited = run["visited_map_coords"]
        .as_array()
        .filter(|visited| !visited.is_empty())
        .ok_or(INVALID)?;
    let prior: usize = acts.iter().take(act_index).sum();
    if depth != prior + visited.len() - 1 {
        return Err("history_depth_inconsistent");
    }
    Ok(depth)
}

#[cfg(test)]
mod deal_tests {
    //! #3764: the deal map drops opening-created cards before it takes the
    //! Innate front. Synthetic roots; the Python twin is
    //! `python/test_issue3764_harness_truth.py`.
    use super::*;

    fn instances(ids: &[&str]) -> Vec<Instance> {
        ids.iter()
            .map(|id| Instance {
                id: (*id).to_owned(),
                upgrade: 0,
                enchantment: None,
            })
            .collect()
    }

    fn card(id: &str, uid: u32) -> Value {
        json!({"id": id, "uid": uid, "upgrade": 0})
    }

    /// Radiant Pearl's shape: the created card sits at Hand index 0, ahead of
    /// the deck's one Innate card.
    #[test]
    fn a_created_card_ahead_of_the_innate_front_is_not_counted_in_it() {
        let root = json!({"player": {"innate_min_draw": 1}, "piles": {
            "hand": [card("LUMINESCE", 3), card("INNATE", 2), card("A", 0)],
            "draw": [card("B", 1)]}});
        assert_eq!(
            dealt_uids(&root, &instances(&["A", "B", "INNATE"])),
            Ok(vec![0, 1, 2])
        );
        // Two Innate cards behind it keep their reversed relative order.
        let root = json!({"player": {"innate_min_draw": 2}, "piles": {
            "hand": [card("LUMINESCE", 4), card("I2", 3), card("I1", 1), card("A", 0)],
            "draw": [card("B", 2)]}});
        assert_eq!(
            dealt_uids(&root, &instances(&["A", "I1", "B", "I2"])),
            Ok(vec![0, 1, 2, 3])
        );
        // A created card inside the Draw's Innate front is dropped the same way.
        let root = json!({"player": {"innate_min_draw": 2}, "piles": {
            "hand": [],
            "draw": [card("I2", 2), card("DAZED", 3), card("I1", 0), card("A", 1)]}});
        assert_eq!(
            dealt_uids(&root, &instances(&["I1", "A", "I2"])),
            Ok(vec![0, 1, 2])
        );
    }

    /// #3767: Power Cell lifts zero-cost deck cards from mid-Draw to the front
    /// of the Hand before the turn-one draw, keeping their uids. The recorded
    /// cycle is the raw shuffle, which the deck cards in uid order still are.
    #[test]
    fn a_power_cell_root_is_read_in_uid_order() {
        let piles = json!({
            "hand": [card("ZAP", 3), card("TURBO", 1), card("A", 0)],
            "draw": [card("B", 2), card("C", 4)]});
        let cycle = instances(&["A", "TURBO", "B", "ZAP", "C"]);
        let root = |relics: Value| json!({"player": {"relics_entering": relics}, "piles": piles});
        assert_eq!(
            dealt_uids(&root(json!(["RELIC.POWER_CELL"])), &cycle),
            Ok(vec![0, 1, 2, 3, 4])
        );
        // Without the relic the Hand's order is the deal's, and it is not
        // this cycle.
        assert_eq!(
            dealt_uids(&root(json!(["RELIC.ANCHOR"])), &cycle),
            Err("recorded initial physical card identities differ".to_owned())
        );
        // The relic changes the layout read, never the identity check.
        assert_eq!(
            dealt_uids(
                &root(json!(["RELIC.POWER_CELL"])),
                &instances(&["A", "TURBO", "ZAP", "B", "C"])
            ),
            Err("recorded initial physical card identities differ".to_owned())
        );
        // #4285: a root parked on the Knowledge Demon Dominion's choice is
        // read in uid order too, its Draw pile still being the shuffled one.
        // Any other pending selector keeps the pile-order reading.
        let parked = |selector: &str| {
            json!({"player": {"relics_entering": [],
                              "pending": ["generation_relic_select", selector, []]},
                   "piles": {"hand": [],
                             "draw": [card("B", 2), card("ZAP", 3), card("A", 0),
                                      card("C", 4), card("TURBO", 1)]}})
        };
        assert_eq!(
            dealt_uids(&parked("KNOWLEDGE_DEMON_DOMINION"), &cycle),
            Ok(vec![0, 1, 2, 3, 4])
        );
        // #4293: Toolbox's turn-one choice parks at the same await.
        assert_eq!(
            dealt_uids(&parked("TOOLBOX"), &cycle),
            Ok(vec![0, 1, 2, 3, 4])
        );
        assert_eq!(
            dealt_uids(&parked("CHOICES_PARADOX"), &cycle),
            Err("recorded initial physical card identities differ".to_owned())
        );
        // Power Cell beside Innate cards: the Innate front is still undone.
        let innate = json!({"player": {"relics_entering": ["RELIC.POWER_CELL"],
                                       "innate_min_draw": 1},
            "piles": {"hand": [card("ZAP", 3), card("INNATE", 0), card("A", 1)],
                      "draw": [card("B", 2)]}});
        assert_eq!(
            dealt_uids(&innate, &instances(&["A", "B", "INNATE", "ZAP"])),
            Ok(vec![1, 2, 0, 3])
        );
    }

    /// The fix reads more deals; it accepts no wrong one.
    #[test]
    fn the_deal_still_refuses_what_it_cannot_read() {
        let root = json!({"player": {"innate_min_draw": 1}, "piles": {
            "hand": [card("LUMINESCE", 3), card("INNATE", 2), card("A", 0)],
            "draw": [card("B", 1)]}});
        assert_eq!(
            dealt_uids(&root, &instances(&["A", "X", "INNATE"])),
            Err("recorded initial physical card identities differ".to_owned())
        );
        // More Innate cards claimed than deck cards dealt.
        let over = json!({"player": {"innate_min_draw": 2}, "piles": {
            "hand": [card("LUMINESCE", 1), card("A", 0)], "draw": []}});
        assert_eq!(
            dealt_uids(&over, &instances(&["A"])),
            Err("Rust root innate_min_draw is out of range".to_owned())
        );
        // Two complete readings stay a refusal.
        let twins = json!({"player": {"innate_min_draw": 1}, "piles": {
            "hand": [card("LUMINESCE", 2), card("A", 1), card("A", 0)], "draw": []}});
        assert_eq!(
            dealt_uids(&twins, &instances(&["A", "A"])),
            Err("recorded initial physical card identities differ".to_owned())
        );
    }
}

#[cfg(test)]
mod sole_selection_tests {
    //! #3756: a recorded play with no recorded choice takes the one selection
    //! `legal` offers for it, and only when that selection is one physical
    //! card. Synthetic states; the Python twin is
    //! `python/test_issue3756_sole_offered_selection.py`.
    use super::*;

    fn play(uid: u32, target: Option<u8>, selection: Option<u32>) -> ExactSolveActionV1 {
        ExactSolveActionV1::Play {
            uid,
            target,
            selection,
        }
    }

    fn hand(cards: &[(&str, u32)]) -> Value {
        let hand: Vec<Value> = cards
            .iter()
            .map(|(id, uid)| json!({"id": id, "uid": uid, "upgrade": 0}))
            .collect();
        json!({"piles": {"hand": hand}})
    }

    #[test]
    fn the_one_offered_selection_of_one_physical_card_is_taken() {
        let before = hand(&[("BURNING_PACT", 6), ("DEFEND_IRONCLAD", 5)]);
        let legal = [
            play(6, None, Some(5)),
            play(5, None, None),
            ExactSolveActionV1::End,
        ];
        assert_eq!(
            sole_offered_selection(&before, &legal, &play(6, None, None)),
            Some(play(6, None, Some(5)))
        );
        // The played card is a non-representative copy: the offered play
        // names its twin, and the recorded uid is the one kept.
        let twins = hand(&[
            ("BURNING_PACT", 6),
            ("BURNING_PACT", 7),
            ("DEFEND_IRONCLAD", 5),
        ]);
        let legal = [play(6, None, Some(5)), play(6, None, Some(7))];
        assert_eq!(
            sole_offered_selection(&twins, &legal, &play(7, None, None)),
            None,
            "two offered selections"
        );
        assert_eq!(
            sole_offered_selection(&twins, &legal[..1], &play(7, None, None)),
            Some(play(7, None, Some(5)))
        );
    }

    #[test]
    fn anything_else_stays_not_legal() {
        let before = hand(&[("BURNING_PACT", 6), ("DEFEND_IRONCLAD", 5)]);
        let legal = [play(6, None, Some(5)), play(5, None, None)];
        let wire = play(6, None, None);
        // Two offered selections for the play.
        let two = [play(6, None, Some(5)), play(6, None, Some(7))];
        assert_eq!(sole_offered_selection(&before, &two, &wire), None);
        // The offered play differs in its target.
        assert_eq!(
            sole_offered_selection(&before, &legal, &play(6, Some(0), None)),
            None
        );
        // No selecting play is offered for this card.
        assert_eq!(
            sole_offered_selection(&before, &legal, &play(5, None, None)),
            None
        );
        // A wire that already carries a selection is not a choiceless play.
        assert_eq!(
            sole_offered_selection(&before, &legal, &play(6, None, Some(5))),
            None
        );
        assert_eq!(
            sole_offered_selection(&before, &legal, &ExactSolveActionV1::End),
            None
        );
        // One offered selection that stands for two identical Hand cards:
        // the game would have asked which.
        let twins = hand(&[
            ("BURNING_PACT", 6),
            ("DEFEND_IRONCLAD", 5),
            ("DEFEND_IRONCLAD", 4),
        ]);
        assert_eq!(sole_offered_selection(&twins, &legal, &wire), None);
        // The offered selection is not a Hand card: `FromHand` is the only
        // selector read.
        assert_eq!(
            sole_offered_selection(&before, &[play(6, None, Some(9))], &wire),
            None
        );
    }
}

#[cfg(test)]
mod open_choice_tests {
    //! #3756: which recorded inputs wait behind, or are cancelled by, an open
    //! hook choice. The Python twin is
    //! `python/test_issue3756_inputs_behind_open_choice.py`.
    use super::*;

    fn behind(pending: Value, kind: &str) -> Option<BehindOpenChoice> {
        input_behind_open_choice(&json!({"player": {"pending": pending}}), kind)
    }

    #[test]
    fn a_hand_choice_cancels_a_card_play_and_queues_a_potion() {
        for hook in [
            "gambling_chip_select",
            "toasty_mittens_select",
            "turn_start_hand_choice_select",
            "purity_select",
        ] {
            assert_eq!(
                behind(json!([hook]), "NetPlayCardAction"),
                Some(BehindOpenChoice::Cancelled),
                "{hook}"
            );
            assert_eq!(
                behind(json!([hook]), "NetUsePotionAction"),
                Some(BehindOpenChoice::Queued),
                "{hook}"
            );
        }
        // #4293: card-play and potion `CardSelectCmd::FromHand` modals
        // (e.g. Mayhem auto-playing Burning Pact, Gambler's Brew) cancel
        // enqueued plays and queue potions too.
        for modal in [
            json!([
                "frame_select",
                3,
                ["select", "hand", 1, 1, null, ["exhaust_draw", 2]]
            ]),
            json!([
                "potion_select",
                "GAMBLERS_BREW",
                ["select", "hand", 0, 5, null, ["discard_draw"]],
                []
            ]),
        ] {
            assert_eq!(
                behind(modal.clone(), "NetPlayCardAction"),
                Some(BehindOpenChoice::Cancelled),
                "{modal}"
            );
            assert_eq!(
                behind(modal.clone(), "NetUsePotionAction"),
                Some(BehindOpenChoice::Queued),
                "{modal}"
            );
        }
        // Non-hand `frame_select` / `potion_select` (`FromCombatPile`) does
        // not cancel card plays.
        for modal in [
            json!([
                "frame_select",
                3,
                ["select", "discard", 1, 1, null, ["move", "draw", "top"]]
            ]),
            json!([
                "potion_select",
                "LIQUID_MEMORIES",
                [
                    "select",
                    "discard",
                    1,
                    1,
                    null,
                    ["move_free_this_turn", "hand", "bottom"]
                ],
                []
            ]),
        ] {
            assert_eq!(behind(modal.clone(), "NetPlayCardAction"), None, "{modal}");
        }
    }

    #[test]
    fn a_pile_choice_queues_both() {
        for kind in ["NetPlayCardAction", "NetUsePotionAction"] {
            assert_eq!(
                behind(json!(["stratagem_select"]), kind),
                Some(BehindOpenChoice::Queued)
            );
        }
    }

    #[test]
    fn nothing_else_is_read() {
        // No open choice, a choice no hook opened, an input that is neither.
        for pending in [
            json!([]),
            Value::Null,
            json!(["frame_select", 3]),
            json!(["potion_select", "X"]),
            json!(["foregone_select"]),
            json!(["discovery_select"]),
        ] {
            for kind in ["NetPlayCardAction", "NetUsePotionAction"] {
                assert_eq!(behind(pending.clone(), kind), None, "{pending}");
            }
        }
        for kind in [
            "NetEndPlayerTurnAction",
            "NetReadyToBeginEnemyTurnAction",
            "",
        ] {
            assert_eq!(behind(json!(["gambling_chip_select"]), kind), None);
        }
    }
}

#[cfg(test)]
mod combat_deck_tests {
    //! #3791: the first cycle is read off the deck the combat was built
    //! from, which is the saved deck after a Dowsing's room-entry transform.
    //! Synthetic decks; the Python rule is `mcr_native.combat_deck`.
    use super::*;

    fn row(id: &str) -> Value {
        json!({"id": format!("CARD.{id}"), "upgrade_level": 0})
    }

    fn dowsing(rooms: Option<i64>) -> Value {
        match rooms {
            Some(rooms) => json!({"id": "CARD.DOWSING", "upgrade_level": 0,
                                  "props": {"RoomsEntered": rooms}}),
            None => row("DOWSING"),
        }
    }

    fn root(ids: &[&str]) -> Value {
        let hand: Vec<Value> = ids
            .iter()
            .enumerate()
            .map(|(uid, id)| json!({"id": id, "uid": uid}))
            .collect();
        json!({"player": {}, "piles": {"hand": hand, "draw": []}})
    }

    fn ids(deck: &[Value]) -> Vec<&str> {
        deck.iter()
            .map(|card| card["id"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn a_dowsing_on_its_fourth_room_leaves_and_an_abundance_joins_at_the_end() {
        let deck = [row("A"), dowsing(Some(3)), row("B")];
        let entered = combat_deck(&deck, &root(&["A", "B", "ABUNDANCE"]));
        assert_eq!(
            ids(&entered),
            ["CARD.A", "CARD.B", "CARD.ABUNDANCE"],
            "the row leaves its place; the replacement is the last row"
        );
        assert_eq!(entered[2]["upgrade_level"], 0);
        // Two Dowsing rows, one due: only that one transforms, and the root
        // must hold exactly the other.
        let deck = [dowsing(Some(3)), row("A"), dowsing(Some(1))];
        assert_eq!(
            ids(&combat_deck(&deck, &root(&["A", "DOWSING", "ABUNDANCE"]))),
            ["CARD.A", "CARD.DOWSING", "CARD.ABUNDANCE"]
        );
        // Both due.
        let deck = [dowsing(Some(3)), row("A"), dowsing(Some(3))];
        assert_eq!(
            ids(&combat_deck(&deck, &root(&["A", "ABUNDANCE", "ABUNDANCE"]))),
            ["CARD.A", "CARD.ABUNDANCE", "CARD.ABUNDANCE"]
        );
    }

    #[test]
    fn the_deck_is_left_alone_unless_the_root_bears_the_transform_out() {
        let unchanged = |deck: &[Value], root: &Value| {
            assert_eq!(combat_deck(deck, root).as_ref(), deck);
        };
        // The opening did not transform it (not the point's first room): the
        // root still holds the Dowsing.
        let due = [row("A"), dowsing(Some(3)), row("B")];
        unchanged(&due, &root(&["A", "DOWSING", "B"]));
        // The root holds a Dowsing count the transform does not explain.
        unchanged(
            &[dowsing(Some(3)), dowsing(Some(3))],
            &root(&["DOWSING", "ABUNDANCE"]),
        );
        // Any other count changes nothing, whatever the root holds: v0.111.0's
        // due count 4 included (#4209).
        for rooms in [Some(0), Some(2), Some(4), None] {
            unchanged(
                &[row("A"), dowsing(rooms), row("B")],
                &root(&["A", "B", "ABUNDANCE"]),
            );
        }
        // No Dowsing at all.
        unchanged(&[row("A"), row("B")], &root(&["A", "B"]));
    }

    fn checkpoint(hand: Value) -> Value {
        json!({
            "creatures": [
                {"player_id": 7, "monster_id": null, "current_hp": 40, "max_hp": 80, "block": 5},
                {"player_id": null, "monster_id": "QUEEN", "current_hp": 100, "max_hp": 400, "block": 0},
                {"player_id": null, "monster_id": "TORCH_HEAD_AMALGAM", "current_hp": 0, "max_hp": 200, "block": 0},
            ],
            "players": [{"energy": 2, "turn_number": 3, "piles": [
                {"pile_type": "Hand", "cards": hand},
                {"pile_type": "Exhaust", "cards": []},
            ]}],
        })
    }

    fn native_card(id: &str, upgrade: i64, enchantment: Value) -> Value {
        json!({"card": {"id": id, "upgrade_level": upgrade, "enchantment": enchantment}})
    }

    fn shown(hand: Value) -> Value {
        json!({
            "player": {"hp": 40, "max_hp": 80, "block": 5, "energy": 2, "turn": 3},
            "monsters": [
                {"kind": "QUEEN", "hp": 100, "max_hp": 400},
                {"kind": "TORCH_HEAD_AMALGAM", "hp": 0, "max_hp": 200},
            ],
            "piles": {"hand": hand},
        })
    }

    #[test]
    fn a_state_reaches_the_checkpoint_it_shows() {
        let native = checkpoint(json!([
            native_card("HEADBUTT", 1, json!({"id": "GLAM", "level": 1})),
            native_card("STRIKE_IRONCLAD", 0, Value::Null),
            native_card("MIND_BLAST", 0, json!({"id": "CLONE", "level": 1})),
        ]));
        // A spent Glam is the game's GLAM, a CLONE the engine does not carry
        // is no enchantment, and a dead monster is not compared.
        let state = shown(json!([
            {"id": "HEADBUTT", "uid": 4, "upgrade": 1, "enchantment": ["GLAM_USED", 1]},
            {"id": "STRIKE_IRONCLAD", "uid": 9},
            {"id": "MIND_BLAST", "uid": 2},
        ]));
        assert!(reaches_checkpoint(&state, &native));
    }

    #[test]
    fn a_state_that_shows_anything_else_does_not() {
        let native = checkpoint(json!([
            native_card("HEADBUTT", 1, json!({"id": "GLAM", "level": 1})),
            native_card("STRIKE_IRONCLAD", 0, Value::Null),
        ]));
        let hand = json!([
            {"id": "HEADBUTT", "uid": 4, "upgrade": 1, "enchantment": ["GLAM", 1]},
            {"id": "STRIKE_IRONCLAD", "uid": 9},
        ]);
        assert!(reaches_checkpoint(&shown(hand.clone()), &native));
        let with = |edit: &dyn Fn(&mut Value)| {
            let mut state = shown(hand.clone());
            edit(&mut state);
            reaches_checkpoint(&state, &native)
        };
        // The player's resources, each living monster, and every pile's
        // cards by position, upgrade and enchantment.
        assert!(!with(&|state| state["player"]["block"] = json!(6)));
        assert!(!with(&|state| state["player"]["energy"] = json!(1)));
        assert!(!with(&|state| state["monsters"][0]["hp"] = json!(99)));
        assert!(!with(&|state| state["monsters"][1]["hp"] = json!(1)));
        assert!(!with(&|state| {
            state["piles"]["hand"].as_array_mut().unwrap().reverse();
        }));
        assert!(!with(
            &|state| state["piles"]["hand"][1]["upgrade"] = json!(1)
        ));
        assert!(!with(
            &|state| state["piles"]["hand"][0]["enchantment"] = json!(["GLAM", 2])
        ));
        assert!(!with(&|state| {
            state["piles"]["hand"][0]
                .as_object_mut()
                .unwrap()
                .remove("enchantment");
        }));
        assert!(!with(
            &|state| state["piles"]["hand"][1]["enchantment"] = json!(["GLAM", 1])
        ));
        assert!(!with(
            &|state| state["piles"]["exhaust"] = json!([{"id": "BRAND", "uid": 1}])
        ));
        // A checkpoint that is not one player's is not read.
        let mut two = native.clone();
        let extra = two["players"][0].clone();
        two["players"].as_array_mut().unwrap().push(extra);
        assert!(!reaches_checkpoint(&shown(hand), &two));
    }

    #[test]
    fn uids_are_all_that_without_uids_removes() {
        let a =
            json!({"piles": {"hand": [{"id": "STRIKE", "uid": 3}, {"id": "DEFEND", "uid": 4}]}});
        let b =
            json!({"piles": {"hand": [{"id": "STRIKE", "uid": 8}, {"id": "DEFEND", "uid": 4}]}});
        let c =
            json!({"piles": {"hand": [{"id": "DEFEND", "uid": 3}, {"id": "STRIKE", "uid": 4}]}});
        assert_eq!(without_uids(&a), without_uids(&b));
        assert_ne!(without_uids(&a), without_uids(&c));
    }

    #[test]
    fn a_pet_is_compared_apart_and_is_not_a_monster() {
        let hand = json!([{"id": "STRIKE_IRONCLAD", "uid": 9}]);
        let with_pet = |pet: Value| {
            let mut native = checkpoint(json!([native_card("STRIKE_IRONCLAD", 0, Value::Null)]));
            native["creatures"].as_array_mut().unwrap().push(pet);
            native
        };
        let creature = |id: &str, hp: i64, max_hp: i64, block: i64| {
            json!({"player_id": null, "monster_id": id, "current_hp": hp,
                   "max_hp": max_hp, "block": block})
        };
        // A fixed-state relic pet in the state its monster model fixes, and no other.
        for id in ["BYRDINE_MONSTER", "BYRDPIP", "PAELS_LEGION"] {
            let fixed = with_pet(creature(id, 9999, 9999, 0));
            assert!(reaches_checkpoint(&shown(hand.clone()), &fixed));
            for moved in [creature(id, 9998, 9999, 0), creature(id, 9999, 9999, 3)] {
                assert!(!reaches_checkpoint(&shown(hand.clone()), &with_pet(moved)));
            }
        }
        // Osty is the player's `ally` slot while it lives, and no slot after.
        let allied = |ally: Value| {
            let mut state = shown(hand.clone());
            state["player"]["ally"] = ally;
            state
        };
        let living = with_pet(creature("OSTY", 12, 20, 4));
        assert!(reaches_checkpoint(
            &allied(json!(["OSTY", 12, 20])),
            &living
        ));
        assert!(!reaches_checkpoint(
            &allied(json!(["OSTY", 11, 20])),
            &living
        ));
        assert!(!reaches_checkpoint(&shown(hand.clone()), &living));
        let dead = with_pet(creature("OSTY", 0, 20, 0));
        assert!(reaches_checkpoint(&shown(hand.clone()), &dead));
        assert!(!reaches_checkpoint(&allied(json!(["OSTY", 12, 20])), &dead));
        // Two Ostys are not a state the document can show.
        let mut two = living.clone();
        let again = creature("OSTY", 12, 20, 4);
        two["creatures"].as_array_mut().unwrap().push(again);
        assert!(!reaches_checkpoint(&allied(json!(["OSTY", 12, 20])), &two));
        // Wuppy is the player's `wuppy` slot `[hp, max_hp]` with no Block.
        let with_wuppy_slot = |slot: Value| {
            let mut state = shown(hand.clone());
            state["player"]["wuppy"] = slot;
            state
        };
        let wuppy_alive = with_pet(creature("WUPPY", 15, 25, 0));
        assert!(reaches_checkpoint(
            &with_wuppy_slot(json!([15, 25])),
            &wuppy_alive
        ));
        assert!(!reaches_checkpoint(
            &with_wuppy_slot(json!([14, 25])),
            &wuppy_alive
        ));
        assert!(!reaches_checkpoint(&shown(hand.clone()), &wuppy_alive));
        assert!(!reaches_checkpoint(
            &with_wuppy_slot(json!([15, 25])),
            &with_pet(creature("WUPPY", 15, 25, 3))
        ));
        // Dead Wuppy retains its corpse at `[0, max_hp]`.
        let wuppy_dead = with_pet(creature("WUPPY", 0, 25, 0));
        assert!(reaches_checkpoint(
            &with_wuppy_slot(json!([0, 25])),
            &wuppy_dead
        ));
        // Two Wuppys are not a state the document can show.
        let mut two_wuppy = wuppy_alive.clone();
        two_wuppy["creatures"]
            .as_array_mut()
            .unwrap()
            .push(creature("WUPPY", 15, 25, 0));
        assert!(!reaches_checkpoint(
            &with_wuppy_slot(json!([15, 25])),
            &two_wuppy
        ));
    }

    /// A scripted attempt: `outcome(forced)` is `Ok(off)` or the check an
    /// attempt diverges with; `ties` is what every attempt reports.
    fn settle(
        ties: &[usize],
        outcome: impl Fn(&[usize]) -> Result<bool, &'static str>,
    ) -> (Result<Vec<usize>, LineDiverged>, usize) {
        let mut attempts = 0;
        let result = settle_interchangeable(|forced, seen, off_checkpoint| {
            attempts += 1;
            seen.extend_from_slice(ties);
            match outcome(forced) {
                Ok(off) => {
                    *off_checkpoint = off.then_some((7, 2));
                    Ok(forced.to_vec())
                }
                Err(check) => Err(LineDiverged {
                    check,
                    detail: "scripted".to_owned(),
                    step: 3,
                    turn: 1,
                }),
            }
        });
        (result, attempts)
    }

    #[test]
    fn identical_cards_are_tried_depth_first_until_an_attempt_is_clean() {
        let order = std::cell::RefCell::new(Vec::new());
        let (result, attempts) = settle(&[2, 3], |forced| {
            order.borrow_mut().push(forced.to_vec());
            match forced {
                [1, 1] => Ok(false),
                [0, 2] => Ok(true),
                _ => Err("card_identity"),
            }
        });
        assert_eq!(result.unwrap(), vec![1, 1]);
        assert_eq!(attempts, 5);
        assert_eq!(
            *order.borrow(),
            [vec![], vec![0, 1], vec![0, 2], vec![1], vec![1, 1]]
        );
    }

    #[test]
    fn no_clean_attempt_among_identical_cards_is_refused_by_name() {
        for other in [Ok(true), Err("not_legal")] {
            let (result, attempts) = settle(&[2], |forced| match forced {
                [] => Ok(true),
                _ => other,
            });
            let diverged = result.unwrap_err();
            assert_eq!(attempts, 2);
            assert_eq!(
                (diverged.check, diverged.step, diverged.turn),
                ("unrecorded_choice", 7, 2)
            );
            assert!(diverged.detail.contains("all 2 ways"), "{diverged:?}");
            assert!(
                diverged.detail.contains("the first: checkpoint"),
                "{diverged:?}"
            );
        }
        let (result, _) = settle(&[2], |_| Err("card_identity"));
        let diverged = result.unwrap_err();
        assert_eq!((diverged.check, diverged.step), ("unrecorded_choice", 3));
        assert!(
            diverged
                .detail
                .contains("the first: card_identity: scripted"),
            "{diverged:?}"
        );
        let (result, attempts) = settle(&[70], |_| Err("card_identity"));
        assert_eq!(attempts, UNRECORDED_CHOICE_RETRIES + 1);
        assert!(result.unwrap_err().detail.contains("more remain"));
    }

    #[test]
    fn a_line_with_no_identical_cards_is_one_attempt() {
        for ties in [&[][..], &[1, 1][..]] {
            let (result, attempts) = settle(ties, |_| Err("not_legal"));
            assert_eq!((result.unwrap_err().check, attempts), ("not_legal", 1));
            let (result, attempts) = settle(ties, |_| Ok(false));
            assert_eq!((result.unwrap(), attempts), (vec![], 1));
        }
    }

    #[test]
    fn the_paused_action_checkpoint_is_the_nth_completed_input_and_names_it() {
        let replay = json!({"checksums": [
            {"context": "After player turn start", "full_state": {"n": 0}},
            {"context": "finished action execution PlayCardAction card: CARD.BASH (1) index: 4 targetid: 1",
             "full_state": {"n": 1}},
            {"context": "finished action execution GenericHookGameAction id 2 owner x", "full_state": {"n": 9}},
            {"context": "finished action execution UsePotionAction potion: P index: 1 target: 0",
             "full_state": {"n": 2}},
            {"context": "finished action execution PlayCardAction card: CARD.BRAND (2) index: 21 targetid: 0"},
        ]});
        let play = |index: u32| ("PlayCardAction card:", format!(" index: {index} targetid:"));
        let potion = ("UsePotionAction ", " index: 1 target:".to_owned());
        assert_eq!(
            paused_action_checkpoint(&replay, 1, &play(4)),
            Some(&json!({"n": 1}))
        );
        assert_eq!(
            paused_action_checkpoint(&replay, 2, &potion),
            Some(&json!({"n": 2}))
        );
        assert_eq!(paused_action_checkpoint(&replay, 1, &play(21)), None);
        assert_eq!(paused_action_checkpoint(&replay, 2, &play(4)), None);
        assert_eq!(paused_action_checkpoint(&replay, 3, &play(21)), None);
        assert_eq!(paused_action_checkpoint(&replay, 0, &play(4)), None);
        assert_eq!(paused_action_checkpoint(&replay, 4, &play(4)), None);
    }
}

#[cfg(test)]
mod capture_summary_tests {
    use super::capture_summary;
    use serde_json::json;

    #[test]
    fn capture_summary_excludes_player_pets_from_monsters() {
        let replay = json!({
            "version": "v0.115.0",
            "run": {
                "rng": {"seed": "953N2EDH1B60"},
                "start_time": 1797122535,
                "players": [{}],
                "current_act_index": 0,
                "map_point_history": [[{}, {}, {}, {}]],
                "visited_map_coords": [{}, {}, {}, {}, {}],
                "acts": [{"rooms": {
                    "normal_encounter_ids": ["CORPSE_SLUGS_WEAK"],
                    "normal_encounters_visited": 0,
                    "elite_encounter_ids": [],
                    "elites_visited": 0,
                    "boss_id": "SOUL_FYSH_BOSS",
                    "bosses_visited": 0,
                }}],
            },
            "events": [],
            "checksums": [{
                "full_state": {
                    "creatures": [
                        {"player_id": 1, "monster_id": null},
                        {"player_id": null, "monster_id": "OSTY"},
                        {"player_id": null, "monster_id": "MONSTER.BYRDINE_MONSTER"},
                        {"player_id": null, "monster_id": "BYRDPIP"},
                        {"player_id": null, "monster_id": "PAELS_LEGION"},
                        {"player_id": null, "monster_id": "WUPPY"},
                        {"player_id": null, "monster_id": "CORPSE_SLUG"},
                        {"player_id": null, "monster_id": "MONSTER.CORPSE_SLUG"},
                    ],
                },
            }],
        });
        let summary = capture_summary(&replay);
        assert_eq!(summary["monsters"], json!(["CORPSE_SLUG", "CORPSE_SLUG"]));
    }
}

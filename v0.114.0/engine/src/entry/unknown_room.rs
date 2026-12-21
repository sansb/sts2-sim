//! What a `?` map point becomes, decided from the save written before it
//! rolls.
//!
//! Native authority: v0.111.0 `sts2.dll` sha256
//! `9cb4f1ad8c9f284aa8fec3122ffd6d780bbf543d875c817abdd12ff63fbf12b4`.
//!
//! `RunManager/<EnterMapPointInternal>d__192::MoveNext` (RVA `0x30bb3c`)
//! saves the run (`SaveManager::SaveRun`, IL_0176) before it builds the room
//! blacklist (`BuildRoomTypeBlacklist`, IL_0232) and rolls the room
//! (`RollRoomTypeFor`, IL_0242). A save on a `?` point is therefore exactly the
//! state the roll reads, and the roll is a pure function of it:
//!
//! * `RunManager::RollRoomTypeFor` (`0x4ce18`) sends `MapPointType.Unknown`
//!   (1) to `UnknownMapPointOdds::Roll` and maps nothing else through it.
//!   `TryGetRoomTypeForTutorial` (`0x4ceb0`) answers only for
//!   `MapPointType.Unassigned` (IL_0034), never for a `?`.
//! * `UnknownMapPointOdds::Roll` (`0x61e90`), see [`roll`].
//! * A Monster or Elite room pulls the act's next encounter
//!   (`RunManager::CreateRoom` `0x4cd00` → `ActModel::PullNextEncounter`),
//!   which is [`super::node::next_encounter`]. An Event room pulls
//!   `ActModel::PullNextEvent` (`0x7adb8`), see [`next_event`].
//!
//! `RoomType` is `Unassigned, Monster, Elite, Boss, Treasure, Shop, Event,
//! RestSite` (0..7), read off `RollRoomTypeFor`'s switch.

use std::collections::{BTreeSet, HashSet};
use std::sync::OnceLock;

use serde_json::Value;

use crate::content_tables::{CardRarity, card_row};
use crate::entry::event_combat::EVENT_COMBATS;
use crate::entry::refusal::EntryRefusal;
use crate::entry::save::{
    Coord, SerializedCard, SerializedMapPoint, SerializedPlayer, SerializedRun,
};
use crate::ids::CardId;
use crate::rng::Xoshiro256StarStar;

/// The room a `?` point rolls, in `RoomType` order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum RolledRoom {
    Monster,
    Elite,
    Treasure,
    Shop,
    Event,
}

impl RolledRoom {
    fn name(self) -> &'static str {
        match self {
            Self::Monster => "a monster room",
            Self::Elite => "an elite room",
            Self::Treasure => "a treasure room",
            Self::Shop => "a shop",
            Self::Event => "an event",
        }
    }
}

/// What the `?` point becomes, with the fight it holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnknownRoomFight {
    /// The room kind the entry roots the fight as: `monster`, `elite`, or
    /// `monster` for an event-started fight, whose combat room is the
    /// encounter's own `RoomType` (every `_EVENT_` encounter's room is a
    /// Monster room; the `.run` records it as `room_type: "monster"`, and the
    /// certified eval fixtures root those fights as `"monster"`, #4032).
    pub node_type: &'static str,
    pub encounter_id: String,
    /// The event the point drew, when it rolled an event.
    pub event_id: Option<String>,
}

fn unresolved(reason: impl Into<String>) -> EntryRefusal {
    EntryRefusal::UnknownRoomUnresolved {
        reason: reason.into(),
    }
}

/// The fight a `?` point holds, decided from the pre-roll save.
pub fn fight(run: &SerializedRun) -> Result<UnknownRoomFight, EntryRefusal> {
    let player = run.single_player()?;
    // The roll reads the save only while the point is not yet in the history:
    // `AppendToMapPointHistory` (IL_0293) follows the roll, so a pre-roll save
    // has one visited coordinate more than the act has history entries (an act
    // whose list does not exist yet has none). A save written after the room
    // was entered already carries the roll's draw and the room's pull.
    let act_entries = history(run)?.get(run.act_index()).map_or(0, Vec::len);
    if act_entries + 1 != run.visited_map_coords.len() {
        return Err(unresolved(format!(
            "the save was written after the point rolled ({act_entries} history entries \
             in this act for {} visited points), so it is not the state the roll read",
            run.visited_map_coords.len()
        )));
    }
    match roll(run, player)? {
        RolledRoom::Monster => Ok(UnknownRoomFight {
            node_type: "monster",
            encounter_id: super::node::next_encounter(run, "monster")?,
            event_id: None,
        }),
        RolledRoom::Elite => Ok(UnknownRoomFight {
            node_type: "elite",
            encounter_id: super::node::next_encounter(run, "elite")?,
            event_id: None,
        }),
        room @ (RolledRoom::Treasure | RolledRoom::Shop) => {
            Err(EntryRefusal::UnknownRoomNoCombat {
                room: room.name().to_string(),
            })
        }
        RolledRoom::Event => {
            let event = next_event(run, player)?;
            let encounters: Vec<&str> = EVENT_COMBATS
                .iter()
                .filter(|row| format!("EVENT.{}", screaming_snake(row.event)) == event)
                .map(|row| row.encounter)
                .collect();
            match encounters.as_slice() {
                [] => Err(EntryRefusal::UnknownRoomNoCombat {
                    room: format!("the event {event}"),
                }),
                [encounter] => Ok(UnknownRoomFight {
                    node_type: "monster",
                    encounter_id: (*encounter).to_string(),
                    event_id: Some(event),
                }),
                several => Err(unresolved(format!(
                    "it rolls the event {event}, whose options start different fights \
                     ({}), and the save predates the choice",
                    several.join(", ")
                ))),
            }
        }
    }
}

/// `UnknownMapPointOdds::Roll` (`0x61e90`) over the save's run odds.
///
/// * IL_000c-0076: when the run's `UnlockState.NumberOfRuns` is 0 (the
///   profile's first run), a `?` is an Event while fewer than two `?` points
///   (`MapPointHistoryEntry.MapPointType == Unknown`, `<Roll>b__22_1`
///   `0x315867`) are in the history, a Monster at exactly two, and rolls
///   normally after that, with no draw on the first two branches.
/// * IL_0077-009b: the candidates are `_nonEventOdds`' keys plus Event, less
///   the caller's blacklist ([`shop_blacklisted`]), then passed through
///   `Hook::ModifyUnknownMapPointRoomTypes` ([`modify_room_types`]).
/// * IL_009c-00b3: the default is Event when it is a candidate, else the
///   lowest candidate (`Order().First()`).
/// * IL_00b4-0120: one `Rng::NextFloat(1f)` from the run's `UnknownMapPoint`
///   stream, always drawn; then `_nonEventOdds` in insertion order (Monster,
///   Elite, Treasure, Shop: `.ctor` `0x61df0`), skipping non-candidates and
///   negative odds, sums the odds into a float32 local and takes the first
///   room whose running sum is at least the draw (`bgt.un.s` skips while
///   draw > sum).
///
/// IL_0130-01c1 then resets the rolled room's odds and grows the rest
/// (`Hook::ModifyOddsIncreaseForUnrolledRoomType`, Deadly Events doubling
/// Treasure's); that writes only the odds the *next* `?` reads, so it is not
/// modeled here.
pub fn roll(run: &SerializedRun, player: &SerializedPlayer) -> Result<RolledRoom, EntryRefusal> {
    let history = history(run)?;
    let number_of_runs = player
        .unlock_state
        .as_ref()
        .and_then(|state| state.number_of_runs)
        .ok_or_else(|| {
            unresolved("the save does not carry unlock_state.number_of_runs, which picks the first-run rule")
        })?;
    if number_of_runs == 0 {
        let unknown_points = history
            .iter()
            .flatten()
            .filter(|entry| entry["map_point_type"].as_str() == Some("unknown"))
            .count();
        if unknown_points < 2 {
            return Ok(RolledRoom::Event);
        }
        if unknown_points == 2 {
            return Ok(RolledRoom::Monster);
        }
    }

    let mut candidates: BTreeSet<RolledRoom> = [
        RolledRoom::Monster,
        RolledRoom::Elite,
        RolledRoom::Treasure,
        RolledRoom::Shop,
        RolledRoom::Event,
    ]
    .into_iter()
    .collect();
    if shop_blacklisted(run, &history)? {
        candidates.remove(&RolledRoom::Shop);
    }
    let candidates = modify_room_types(run, player, candidates)?;
    let mut rolled = if candidates.contains(&RolledRoom::Event) {
        RolledRoom::Event
    } else {
        *candidates.first().ok_or_else(|| {
            unresolved("the room-type hooks leave no candidate, which throws natively")
        })?
    };

    let odds = run
        .odds
        .as_ref()
        .ok_or_else(|| unresolved("the save carries no run odds"))?;
    let odd = |value: Option<f64>, field: &str| {
        value
            .map(|value| value as f32)
            .ok_or_else(|| unresolved(format!("the save's run odds lack {field}")))
    };
    let table = [
        (
            RolledRoom::Monster,
            odd(
                odds.unknown_map_point_monster_odds_value,
                "the monster odds",
            )?,
        ),
        (
            RolledRoom::Elite,
            odd(odds.unknown_map_point_elite_odds_value, "the elite odds")?,
        ),
        (
            RolledRoom::Treasure,
            odd(
                odds.unknown_map_point_treasure_odds_value,
                "the treasure odds",
            )?,
        ),
        (
            RolledRoom::Shop,
            odd(odds.unknown_map_point_shop_odds_value, "the shop odds")?,
        ),
    ];

    let draw = unknown_map_point_rng(run)?.next_float(1.0);
    let mut sum = 0.0_f32;
    for (room, odds) in table {
        if !candidates.contains(&room) || odds < 0.0 {
            continue;
        }
        sum += odds;
        if draw <= sum {
            rolled = room;
            break;
        }
    }
    Ok(rolled)
}

/// The run's `unknown_map_point` stream at its saved state.
fn unknown_map_point_rng(run: &SerializedRun) -> Result<Xoshiro256StarStar, EntryRefusal> {
    let saved = run
        .rng
        .as_ref()
        .and_then(|set| set.rngs.as_ref())
        .and_then(|streams| streams.get("unknown_map_point"))
        .ok_or(EntryRefusal::MissingRngStream("unknown_map_point"))?;
    Ok(Xoshiro256StarStar {
        words: [saved.s0, saved.s1, saved.s2, saved.s3],
        counter: saved.counter,
    })
}

/// The save's per-act map point history.
fn history(run: &SerializedRun) -> Result<Vec<Vec<Value>>, EntryRefusal> {
    let acts = run
        .map_point_history
        .as_ref()
        .ok_or(EntryRefusal::MissingMapPointHistory)?;
    acts.iter()
        .map(|act| {
            act.as_array()
                .cloned()
                .ok_or_else(|| unresolved("a map_point_history act is not a list"))
        })
        .collect()
}

/// `RunManager::BuildRoomTypeBlacklist` (`0x4c608`), called at IL_0232 with
/// `RunState::CurrentMapPointHistoryEntry` (`0x4e276`: the last act list's
/// last entry, or null) and the current point's children.
///
/// Shop is blacklisted when that entry holds a Shop room
/// (`MapPointHistoryEntry::HasRoomOfType` `0x581cc`, any room's type), or
/// when the point has children and every child is a Shop point
/// (`<BuildRoomTypeBlacklist>b__182_0` `0x30b3c1`, `MapPointType` 2). Nothing
/// else is ever blacklisted.
fn shop_blacklisted(run: &SerializedRun, history: &[Vec<Value>]) -> Result<bool, EntryRefusal> {
    let previous_had_shop = history
        .last()
        .and_then(|act| act.last())
        .and_then(|entry| entry["rooms"].as_array())
        .is_some_and(|rooms| {
            rooms
                .iter()
                .any(|room| room["room_type"].as_str() == Some("shop"))
        });
    if previous_had_shop {
        return Ok(true);
    }
    let children = &current_point(run)?.children;
    if children.is_empty() {
        return Ok(false);
    }
    for child in children {
        let point = point_at(run, *child).ok_or_else(|| {
            unresolved(format!(
                "the current point's child (col {}, row {}) is not on the saved map",
                child.col, child.row
            ))
        })?;
        if point
            .point_type
            .as_deref()
            .map(str::to_lowercase)
            .as_deref()
            != Some("shop")
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn act_points(run: &SerializedRun) -> impl Iterator<Item = &SerializedMapPoint> {
    let map = run
        .acts
        .get(run.act_index())
        .and_then(|act| act.saved_map.as_ref());
    map.into_iter().flat_map(|map| {
        map.points
            .iter()
            .chain(map.boss.iter())
            .chain(map.second_boss.iter())
            .chain(map.start.iter())
    })
}

fn point_at(run: &SerializedRun, coord: Coord) -> Option<&SerializedMapPoint> {
    act_points(run).find(|point| point.coord == Some(coord))
}

fn current_point(run: &SerializedRun) -> Result<&SerializedMapPoint, EntryRefusal> {
    let current = *run
        .visited_map_coords
        .last()
        .ok_or(EntryRefusal::EmptyVisitedMapCoords)?;
    point_at(run, current).ok_or(EntryRefusal::NodeNotOnSavedMap {
        col: current.col,
        row: current.row,
    })
}

const JUZU_BRACELET: &str = "RELIC.JUZU_BRACELET";
const GOLDEN_COMPASS: &str = "RELIC.GOLDEN_COMPASS";
const LANTERN_KEY: &str = "CARD.LANTERN_KEY";
const DOWSING: &str = "CARD.DOWSING";

/// `Dowsing::ModifyUnknownMapPointRoomTypes` (v0.113.0 `0xec9d4`): the
/// `ldc.i4.3` compared with `RoomsEntered` at `IL_0046`.
const DOWSING_KEEPS_OUT_OF_COMBAT: i64 = 3;

/// One saved Dowsing row's `RoomsEntered`, the `ints` property the save
/// always writes for the card. A row without it cannot be rolled for.
fn dowsing_rooms_entered(card: &SerializedCard) -> Result<i64, EntryRefusal> {
    card.props
        .as_ref()
        .and_then(|props| props.get("ints"))
        .and_then(Value::as_array)
        .and_then(|rows| rows.iter().find(|row| row["name"] == "RoomsEntered"))
        .and_then(|row| row["value"].as_i64())
        .ok_or_else(|| unresolved("a Dowsing in the deck carries no saved RoomsEntered"))
}

fn holds_relic(player: &SerializedPlayer, relic: &str) -> bool {
    player
        .relics
        .iter()
        .any(|held| held.id.as_deref() == Some(relic))
}

fn holds_lantern_key(player: &SerializedPlayer) -> bool {
    player
        .deck
        .iter()
        .any(|card| card.id.as_deref() == Some(LANTERN_KEY))
}

/// `Hook::ModifyUnknownMapPointRoomTypes` (`0x106024`). Its four overrides:
///
/// * `JuzuBracelet` (v0.113.0 `0x9d368`): copies the set and removes Monster
///   (`IL_0040`-`IL_0047`) and, new in v0.113.0, Elite (`IL_0048`-`IL_004f`;
///   v0.111.0 `0x95594` removed Monster only, #4209). `RoomType` is
///   `Unassigned, Monster, Elite, …`.
/// * `Cards.Dowsing` (v0.113.0 `0xec9d4`), a deck card, new in v0.113.0:
///   when its `RoomsEntered` is at least 3 (`IL_0040`-`IL_0047`), removes
///   Monster and Elite (`IL_0049`-`IL_0058`). The roll reads the saved count:
///   `RunManager/<EnterMapPointInternal>d__217::MoveNext` (`0x3492b0`) saves
///   the run (`IL_0182`) and rolls the room type (`RollRoomTypeFor`,
///   `IL_024e`) before `EnterRoomInternal` (`IL_02f6`), whose
///   `Hook::BeforeRoomEntered` (`<EnterRoomInternal>d__229` `IL_00c5`) is
///   where Dowsing counts the room. So a Dowsing one room from completing
///   keeps its `?` point out of combat.
/// * `LanternKey` (`0xe3f64`), a deck card: in act index 2, `{Event}`.
/// * `GoldenCompass` (`0x948cc`): in its `GoldenPathAct`, `{Event}`. The act
///   is the act index when the relic was obtained (`<AfterObtained>d__8`
///   `0x325eb0` IL_001d-002e; `.ctor` `0x94902` defaults it to -1), saved as
///   the relic's `GoldenPathAct` int property.
///
/// The replacements and the removal commute, so listener order is moot.
fn modify_room_types(
    run: &SerializedRun,
    player: &SerializedPlayer,
    mut candidates: BTreeSet<RolledRoom>,
) -> Result<BTreeSet<RolledRoom>, EntryRefusal> {
    for compass in player
        .relics
        .iter()
        .filter(|relic| relic.id.as_deref() == Some(GOLDEN_COMPASS))
    {
        let act = compass
            .props
            .as_ref()
            .and_then(|props| props.get("ints"))
            .and_then(Value::as_array)
            .and_then(|rows| rows.iter().find(|row| row["name"] == "GoldenPathAct"))
            .and_then(|row| row["value"].as_i64())
            .ok_or_else(|| unresolved("Golden Compass carries no saved GoldenPathAct"))?;
        if usize::try_from(act).ok() == Some(run.act_index()) {
            candidates = [RolledRoom::Event].into_iter().collect();
        }
    }
    if holds_relic(player, JUZU_BRACELET) {
        candidates.remove(&RolledRoom::Monster);
        candidates.remove(&RolledRoom::Elite);
    }
    for dowsing in player
        .deck
        .iter()
        .filter(|card| card.id.as_deref() == Some(DOWSING))
    {
        if dowsing_rooms_entered(dowsing)? >= DOWSING_KEEPS_OUT_OF_COMBAT {
            candidates.remove(&RolledRoom::Monster);
            candidates.remove(&RolledRoom::Elite);
        }
    }
    if holds_lantern_key(player) && run.act_index() == 2 {
        candidates = [RolledRoom::Event].into_iter().collect();
    }
    Ok(candidates)
}

/// `ActModel::PullNextEvent` (`0x7adb8`): `RoomSet::EnsureNextEventIsValid`,
/// then `RoomSet::get_NextEvent` through `Hook::ModifyNextEvent`.
///
/// * `RoomSet::EnsureNextEventIsValid` (`0x5960c`): at most `events.Count`
///   times, stop at `events[eventsVisited % Count]` when it `IsAllowed` and its
///   id is not in `RunState.VisitedEventIds` (the save's `events_seen`), else
///   advance `eventsVisited`. Exhausting the list keeps the last index
///   (`"All unique events exhausted, allowing repetition"`).
/// * `RoomSet::get_NextEvent` (`0x5958d`): `events[eventsVisited % Count]`.
/// * `LanternKey::ModifyNextEvent` (`0xe3f95`), the only override: in act
///   index 2, War Historian Repy.
///
/// `IsAllowed` has no side effect, so an event already seen is skipped
/// without asking it, which spares a refusal its answer could not change.
pub fn next_event(run: &SerializedRun, player: &SerializedPlayer) -> Result<String, EntryRefusal> {
    let act = run.act_index();
    let rooms = &run
        .acts
        .get(act)
        .ok_or(EntryRefusal::ActIndexOutOfRange {
            index: act,
            acts: run.acts.len(),
        })?
        .rooms;
    let events = &rooms.event_ids;
    if events.is_empty() {
        return Err(unresolved("the act's event list is empty"));
    }
    let seen: HashSet<&str> = run.events_seen.iter().map(String::as_str).collect();
    let facts = EventFacts::of(run, player)?;
    let mut visited = rooms.events_visited;
    for _ in 0..events.len() {
        let event = events[visited % events.len()].as_str();
        if !seen.contains(event) && event_allowed(event, &facts)? {
            break;
        }
        visited += 1;
    }
    if holds_lantern_key(player) && act == 2 {
        return Ok("EVENT.WAR_HISTORIAN_REPY".to_string());
    }
    Ok(events[visited % events.len()].clone())
}

/// What the events' `IsAllowed` bodies read, from the single player.
struct EventFacts<'a> {
    act: usize,
    /// `IRunState.Act.Ancient`: `ActModel::get_Ancient` (`0x80839`) is
    /// `_rooms.Ancient`, which a loaded run restores from the act's saved
    /// `rooms.ancient_id` (`RoomSet` `IL_0187`-`IL_019d`).
    ancient: Option<&'a str>,
    /// `RunState::get_TotalFloor` (`0x4e242`): the sum of every act's history
    /// count. `PullNextEvent` runs inside `CreateRoom`, before
    /// `AppendToMapPointHistory` (`EnterMapPointInternal` IL_0262 before
    /// IL_0293), so the `?` itself is not counted.
    total_floor: usize,
    gold: i64,
    hp: i64,
    max_hp: i64,
    potions: Vec<&'a str>,
    deck: Vec<&'a str>,
    relics: Vec<(&'a str, Option<&'a serde_json::Map<String, Value>>)>,
}

impl<'a> EventFacts<'a> {
    fn of(run: &'a SerializedRun, player: &'a SerializedPlayer) -> Result<Self, EntryRefusal> {
        let require = |value: Option<i64>, field: &'static str| {
            value.ok_or(EntryRefusal::MissingSaveField {
                owner: "player",
                field,
            })
        };
        Ok(Self {
            act: run.act_index(),
            ancient: run
                .acts
                .get(run.act_index())
                .and_then(|act| act.rooms.ancient_id.as_deref()),
            total_floor: history(run)?.iter().map(Vec::len).sum(),
            gold: require(player.gold, "gold")?,
            hp: require(player.current_hp, "current_hp")?,
            max_hp: require(player.max_hp, "max_hp")?,
            potions: player
                .potions
                .iter()
                .filter_map(|potion| potion.id.as_deref())
                .collect(),
            deck: player
                .deck
                .iter()
                .map(|card| card.id.as_deref().unwrap_or(""))
                .collect(),
            relics: player
                .relics
                .iter()
                .map(|relic| (relic.id.as_deref().unwrap_or(""), relic.props.as_ref()))
                .collect(),
        })
    }
}

/// `EventModel::IsAllowed` for the next event, single player.
///
/// `EventModel::IsAllowed` (`0x8015c`) is `true`; every override in the build
/// is listed here, modeled or refused by name. Dynamic-var thresholds are the
/// events' canonical vars. A per-player rule is `All` over one player; a rule
/// that returns `true` for one player (Dense Vegetation, Jungle Maze
/// Adventure) is `true`.
fn event_allowed(event: &str, facts: &EventFacts<'_>) -> Result<bool, EntryRefusal> {
    let name = event.strip_prefix("EVENT.").unwrap_or(event);
    let unmodeled = |what: &str| {
        Err(unresolved(format!(
            "the next event in the act's list is {event}, whose IsAllowed reads {what}, \
             which the entry does not model"
        )))
    };
    let act = facts.act;
    Ok(match name {
        // `0xc7163`, `0xccd83`: act index below 2.
        "BRAIN_LEECH" | "ROOM_FULL_OF_CHEESE" => act < 2,
        // `0xc7776` / `<IsAllowed>b__7_0` `0x37a24e`: HP at least 19.
        "COLOSSAL_FLOWER" => facts.hp >= 19,
        // `0xc7aac` / `b__11_0` `0x37a8fa`: gold at least 100, act index above 0.
        "CRYSTAL_SPHERE" => facts.gold >= 100 && act > 0,
        // `0xc83c0`, `0xc9c10`: one player is allowed outright.
        "DENSE_VEGETATION" | "JUNGLE_MAZE_ADVENTURE" => true,
        // `0xc8595`: act index 1.
        "DOLL_ROOM" => act == 1,
        // `0xc8c43` / `b__0_0` `0x37bd65`: gold at least 120.
        "ENDLESS_CONVEYOR" => facts.gold >= 120,
        // `0xc94a4` / `b__20_0` `0x37c6f2`: act index at least 1, one player,
        // and gold at least 100 or a Foul Potion held.
        "FAKE_MERCHANT" => {
            act >= 1 && (facts.gold >= 100 || facts.potions.contains(&"POTION.FOUL_POTION"))
        }
        // `0xcc01e`, `0xce117`: act index above 0.
        "POTION_COURIER" | "SYMBIOTE" => act > 0,
        // `0xcc0c8`: `TotalFloor >= 6`.
        "PUNCH_OFF" => facts.total_floor >= 6,
        // `0xcce9f` / `b__0_0` `0x380066`: HP at least 12.
        "ROUND_TEA_PARTY" => facts.hp >= 12,
        // `0xcd5be` / `b__20_0`, `b__20_1` `0x380b2f`: `TotalFloor > 6` and a
        // removable deck card.
        "SLIPPERY_BRIDGE" => facts.total_floor > 6 && facts.deck.iter().any(|card| removable(card)),
        // `0xcdbcc` / `b__10_0` `0x3813d2`: act index 1 and any potion.
        "STONE_OF_ALL_TIME" => act == 1 && !facts.potions.is_empty(),
        // `0xcea27` / `b__4_0` `0x38273f`: act index below 2, gold at least 150.
        "TEA_MASTER" => act < 2 && facts.gold >= 150,
        // `0xcfe0a` / `b__8_0` `0x3837be`: at least two potions.
        "THE_FUTURE_OF_POTIONS" => facts.potions.len() >= 2,
        // `0xd0388` / `b__0_0` `0x383c56`, `b__0_1` `0x383c6b`: act index 0, a
        // nonempty deck, HP at least 10.
        "THE_LEGENDS_WERE_TRUE" => act == 0 && !facts.deck.is_empty() && facts.hp >= 10,
        // `0xd0cd9` / `b__4_0` `0x384436`: HP above 5.
        "TRASH_HEAP" => facts.hp > 5,
        // `0xd1428` / `b__1_0` `0x3850d6`: `(decimal)hp <= (decimal)maxHp * 0.70m`.
        "UNREST_SITE" => facts.hp * 100 <= facts.max_hp * 70,
        // `0xd1b91`: never; it arrives only through Lantern Key's hook.
        "WAR_HISTORIAN_REPY" => false,
        // `0xd1ec7` / `b__2_0` `0x385f6e`: gold at least 55.
        "WATERLOGGED_SCRIPTORIUM" => facts.gold >= 55,
        // `0xd211e` / `b__14_0` `0x386452`: act index 1, gold at least 100.
        "WELCOME_TO_WONGOS" => act == 1 && facts.gold >= 100,
        // `0xd2693` / `b__2_0` `0x387166`: gold at least 44.
        "WHISPERING_HOLLOW" => facts.gold >= 44,
        // `0xd2827` / `b__3_0`, `b__3_1` `0x3875b0`: a Basic-rarity
        // (`CardRarity` 1) removable deck card.
        "WOOD_CARVINGS" => facts.deck.iter().any(|card| basic(card) && removable(card)),
        // `0xd2a53` / `b__3_0` `0xd2cca`: gold at least `EmotionalAwarenessCost`
        // (125, `get_CanonicalVars` `0xd2b38`).
        "ZEN_WEAVER" => facts.gold >= 125,
        // `0xca258` / `b__5_0` `0x37de04`, `b__5_1` `0x37de52`: gold at least
        // 100 and two transformable deck cards. `CardModel::get_IsTransformable`
        // (`0x7ce20`) is `IsRemovable` for a card in the Deck pile.
        "MORPHIC_GROVE" => {
            facts.gold >= 100 && facts.deck.iter().filter(|card| removable(card)).count() >= 2
        }
        "AMALGAMATOR" => return unmodeled("Amalgamator::IsValid over the deck"),
        // `0xc749b` / `b__2_0` `0x379dce`: no event pet. `Player::HasEventPet`
        // (`0x116760`) is a relic whose `AddsPet` is true (only the `Byrdpip`
        // `0x91b28` and `PaelsLegion` `0x984ef` overrides, each `ldc.i4.1`) or
        // a Byrdonis Egg in the deck (`b__81_1` `0x3d916c`). v0.113.0
        // (`Player::HasEventPet` `0x12c2b4`, `b__81_0` `0x42ec5c` reading
        // `get_AddsPet`) adds two overrides returning `ldc.i4.1`: `Byrdine`
        // `0x994d4` and `Wuppy` `0xa686d`.
        "BYRDONIS_NEST" => !has_event_pet(facts),
        // v0.113.0 (#4209). `0xd5637`: `CurrentActIndex == 1` (IL_0001-0008).
        "MUSEUM_OF_TORTURE" => act == 1,
        // `0xde994` (IL_000c-0063), for the one player: `CurrentHp >
        // GetHpLoss(player)` and no event pet (`Player::HasEventPet`, as
        // Byrdonis Nest). `GetHpLoss` (`0xdeb55`) is `CurrentHp * 0.05m`
        // (`Decimal(5, 0, 0, false, 2)` at IL_0011-0016), so the HP test
        // holds for any living player.
        "WUPPY_IN_TROUBLE" => facts.hp * 100 > facts.hp * 5 && !has_event_pet(facts),
        // `0xdbce8`: `All` players pass `<IsAllowed>b__0_0` (`0x3c9054`:
        // `Gold > 175` at IL_000c-0017, then `CurrentHp <= MaxHp * 0.75m` at
        // IL_0019-004e) and the act's Ancient is not `Nonupeipe`
        // (IL_0038-004e).
        "THERMAE_NONUPEIPE" => {
            facts.gold > 175
                && facts.hp * 100 <= facts.max_hp * 75
                && act_ancient(facts)? != "EVENT.NONUPEIPE"
        }
        // `0xd8afc`: the act's Ancient is not `Tanx` (IL_0001-0015).
        "SHRINE_OF_THE_WARLORD" => act_ancient(facts)? != "EVENT.TANX",
        "COLORFUL_PHILOSOPHERS" => return unmodeled("the unlock state's character card pools"),
        "FIELD_OF_MAN_SIZED_HOLES" => {
            return unmodeled("whether Perfect Fit can enchant a deck card");
        }
        "GRAVE_OF_THE_FORGOTTEN" => return unmodeled("GraveOfTheForgotten::HasEnchantableCards"),
        "LUMINOUS_CHOIR" => return unmodeled("the relic grab bag's available relics"),
        // `0xcc36c`: act index not 0, then for the one player: a tradable relic
        // (`GetValidRelics` `0xcc3fb`, `<GetValidRelics>b__15_0` `0x37ee22`),
        // gold at least 100 (`b__14_1` `0x37ee06`), and a potion (`b__14_2`
        // `0x37ee12`).
        "RANWID_THE_ELDER" => {
            act != 0
                && facts.gold >= 100
                && !facts.potions.is_empty()
                && match tradable_relics(facts) {
                    (sure, _) if sure > 0 => true,
                    (_, 0) => false,
                    _ => {
                        return unmodeled("whether a held relic is used up (RelicModel::IsUsedUp)");
                    }
                }
        }
        // `0xcc960` / `b__9_0` `0xccd6f`: act index not 0 and at least five
        // tradable relics (`GetValidRelics` `0xcc983`, `b__10_0` `0x37f976`).
        "RELIC_TRADER" => {
            act != 0
                && match tradable_relics(facts) {
                    (sure, _) if sure >= 5 => true,
                    (sure, maybe) if sure + maybe < 5 => false,
                    _ => {
                        return unmodeled("whether a held relic is used up (RelicModel::IsUsedUp)");
                    }
                }
        }
        "SPIRALING_WHIRLPOOL" => return unmodeled("whether Spiral can enchant a deck card"),
        _ => true,
    })
}

/// `Player::HasEventPet`: a relic whose `AddsPet` is true (`Byrdpip` `0x91b28`,
/// `PaelsLegion` `0x984ef`, and in v0.113.0 `Byrdine` `0x994d4` and `Wuppy`
/// `0xa686d`) or a Byrdonis Egg in the deck (v0.113.0 `Player::HasEventPet`
/// `0x12c2b4`, `b__81_0` `0x42ec5c`).
fn has_event_pet(facts: &EventFacts<'_>) -> bool {
    facts.relics.iter().any(|(relic, _)| {
        matches!(
            *relic,
            "RELIC.BYRDINE" | "RELIC.BYRDPIP" | "RELIC.PAELS_LEGION" | "RELIC.WUPPY"
        )
    }) || facts.deck.contains(&"CARD.BYRDONIS_EGG")
}

/// The current act's Ancient, which two v0.113.0 events read. A save without
/// it cannot decide them.
fn act_ancient<'a>(facts: &EventFacts<'a>) -> Result<&'a str, EntryRefusal> {
    facts
        .ancient
        .ok_or_else(|| unresolved("the save names no Ancient for the current act"))
}

/// The held relics `RelicModel::get_IsTradable` (v0.111.0 `0x84464`, v0.113.0
/// `0x8a6bc`) answers `true`
/// for, as `(certainly, possibly)`: tradable unless `IsUsedUp`,
/// `HasUponPickupEffect`, `IsMelted` or `SpawnsPets`, or its rarity is Starter
/// (1), Event (6) or Ancient (7) (IL_0034-004f; `RelicRarity` is `None,
/// Starter, Common, Uncommon, Rare, Shop, Event, Ancient`).
///
/// [`NEVER_TRADABLE`] holds the relics whose answer is a constant `false`.
/// [`USED_UP_BY_STATE`] is the one `IsUsedUp` override that reads per-relic
/// state on an otherwise tradable relic (`LizardTail::get_IsUsedUp` `0x964cb`,
/// its `_wasUsed` field, v0.113.0 RVA `0x9e2a3`); it counts as *possibly*. The
/// other ten state-reading overrides (v0.113.0 adds Bath Robes' `_wasUsed`,
/// `0x97caf`) are on relics already in [`NEVER_TRADABLE`]. `IsMelted` is the `_isMelted` field
/// (`0x8452a`), saved as the `IsMelted` bool property.
fn tradable_relics(facts: &EventFacts<'_>) -> (usize, usize) {
    let mut sure = 0;
    let mut maybe = 0;
    for (relic, props) in &facts.relics {
        if NEVER_TRADABLE.contains(relic) || props.is_some_and(melted) {
            continue;
        }
        if USED_UP_BY_STATE.contains(relic) {
            maybe += 1;
        } else {
            sure += 1;
        }
    }
    (sure, maybe)
}

fn melted(props: &serde_json::Map<String, Value>) -> bool {
    props.values().any(|group| {
        group.as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| row["name"] == "IsMelted" && row["value"] == true)
        })
    })
}

/// The `RelicModel::IsUsedUp` overrides that read the relic's own state, less
/// those already in [`NEVER_TRADABLE`].
const USED_UP_BY_STATE: [&str; 1] = ["RELIC.LIZARD_TAIL"];

/// Relics whose `IsTradable` is a constant `false` in v0.113.0 (#4181):
/// every relic whose `get_Rarity` override returns Starter, Event or Ancient
/// (all 316 relics override it with a constant), every `HasUponPickupEffect`
/// override returning true (each `ldc.i4.1; ret`) and every `SpawnsPets`
/// override returning true (Bound Phylactery, Byrdine, Byrdpip, Phylactery
/// Unbound). `RelicModel::get_IsTradable` (v0.113.0 RVA `0x8a6bc`) tests
/// `IsUsedUp`, `HasUponPickupEffect`, `IsMelted`, `SpawnsPets`, then Rarity
/// 1 or 6..=7 (IL_000c-IL_004f), unchanged from v0.111.0. Re-extracted from
/// the v0.113.0 DLL with `tools/dump_il.py --method get_Rarity
/// get_HasUponPickupEffect get_SpawnsPets` over the 316 `RELIC.*` ids; the
/// v0.111.0 list's 162 all survive, and v0.113.0 adds Bath Robes, Bath
/// Towel, Byrdine, Mighty Wings, Obsidian Vice, Thumbscrew, Tormentous
/// Collar and Wuppy (Event, 6) and Song Bow and Storyteller (Starter, 1).
#[rustfmt::skip]
const NEVER_TRADABLE: [&str; 172] = [
    "RELIC.ALCHEMICAL_COFFER", "RELIC.ARCANE_SCROLL", "RELIC.ARCHAIC_TOOTH", "RELIC.ASTROLABE",
    "RELIC.BATH_ROBES", "RELIC.BATH_TOWEL", "RELIC.BEAUTIFUL_BRACELET", "RELIC.BIG_MUSHROOM",
    "RELIC.BIIIG_HUG", "RELIC.BING_BONG", "RELIC.BLACK_BLOOD", "RELIC.BLACK_STAR",
    "RELIC.BLESSED_ANTLER", "RELIC.BLOOD_SOAKED_ROSE", "RELIC.BONE_TEA", "RELIC.BOOMING_CONCH",
    "RELIC.BOUND_PHYLACTERY", "RELIC.BRILLIANT_SCARF", "RELIC.BURNING_BLOOD", "RELIC.BYRDINE",
    "RELIC.BYRDPIP", "RELIC.CALLING_BELL", "RELIC.CAULDRON", "RELIC.CHOICES_PARADOX",
    "RELIC.CHOSEN_CHEESE", "RELIC.CLAWS", "RELIC.CRACKED_CORE", "RELIC.CROSSBOW",
    "RELIC.CURSED_PEARL", "RELIC.DARKSTONE_PERIAPT", "RELIC.DAUGHTER_OF_THE_WIND",
    "RELIC.DELICATE_FROND", "RELIC.DIAMOND_DIADEM", "RELIC.DISTINGUISHED_CAPE",
    "RELIC.DIVINE_DESTINY", "RELIC.DIVINE_RIGHT", "RELIC.DOLLYS_MIRROR", "RELIC.DOWSING_ROD",
    "RELIC.DREAM_CATCHER", "RELIC.DRIFTWOOD", "RELIC.DUSTY_TOME", "RELIC.ECTOPLASM",
    "RELIC.ELECTRIC_SHRYMP", "RELIC.EMBER_TEA", "RELIC.EMPTY_CAGE", "RELIC.FAKE_ANCHOR",
    "RELIC.FAKE_BLOOD_VIAL", "RELIC.FAKE_HAPPY_FLOWER", "RELIC.FAKE_LEES_WAFFLE",
    "RELIC.FAKE_MANGO", "RELIC.FAKE_MERCHANTS_RUG", "RELIC.FAKE_ORICHALCUM",
    "RELIC.FAKE_SNECKO_EYE", "RELIC.FAKE_STRIKE_DUMMY", "RELIC.FAKE_VENERABLE_TEA_SET",
    "RELIC.FIDDLE", "RELIC.FISHING_ROD", "RELIC.FORGOTTEN_SOUL", "RELIC.FRAGRANT_MUSHROOM",
    "RELIC.FRESNEL_LENS", "RELIC.FUR_COAT", "RELIC.GLASS_EYE", "RELIC.GLITTER",
    "RELIC.GNARLED_HAMMER", "RELIC.GOLDEN_COMPASS", "RELIC.GOLDEN_PEARL", "RELIC.HAND_DRILL",
    "RELIC.HEFTY_TABLET", "RELIC.HISTORY_COURSE", "RELIC.INFUSED_CORE", "RELIC.IRON_CLUB",
    "RELIC.JEWELED_MASK", "RELIC.JEWELRY_BOX", "RELIC.KALEIDOSCOPE", "RELIC.KIFUDA",
    "RELIC.LARGE_CAPSULE", "RELIC.LAVA_ROCK", "RELIC.LEAD_PAPERWEIGHT", "RELIC.LEAFY_POULTICE",
    "RELIC.LEES_WAFFLE", "RELIC.LOOMING_FRUIT", "RELIC.LORDS_PARASOL", "RELIC.LOST_COFFER",
    "RELIC.LOST_WISP", "RELIC.MANGO", "RELIC.MASSIVE_SCROLL", "RELIC.MAW_BANK",
    "RELIC.MEAT_CLEAVER", "RELIC.MIGHTY_WINGS", "RELIC.MR_STRUGGLES", "RELIC.MUSIC_BOX",
    "RELIC.NEOWS_BONES", "RELIC.NEOWS_SACRIFICE", "RELIC.NEOWS_TALISMAN", "RELIC.NEOWS_TORMENT",
    "RELIC.NEW_LEAF", "RELIC.NUTRITIOUS_OYSTER", "RELIC.NUTRITIOUS_SOUP", "RELIC.OBSIDIAN_VICE",
    "RELIC.OLD_COIN", "RELIC.ORRERY", "RELIC.PAELS_BLOOD", "RELIC.PAELS_CLAW", "RELIC.PAELS_EYE",
    "RELIC.PAELS_FLESH", "RELIC.PAELS_GROWTH", "RELIC.PAELS_HORN", "RELIC.PAELS_LEGION",
    "RELIC.PAELS_TEARS", "RELIC.PAELS_TOOTH", "RELIC.PAELS_WING", "RELIC.PANDORAS_BOX",
    "RELIC.PEAR", "RELIC.PHIAL_HOLSTER", "RELIC.PHILOSOPHERS_STONE", "RELIC.PHYLACTERY_UNBOUND",
    "RELIC.POLLINOUS_CORE", "RELIC.POMANDER", "RELIC.POTION_BELT", "RELIC.PRECARIOUS_SHEARS",
    "RELIC.PRECISE_SCISSORS", "RELIC.PRESERVED_FOG", "RELIC.PRISMATIC_GEM", "RELIC.PUMPKIN_CANDLE",
    "RELIC.PUNCH_DAGGER", "RELIC.RADIANT_PEARL", "RELIC.RING_OF_THE_DRAKE",
    "RELIC.RING_OF_THE_SNAKE", "RELIC.ROYAL_POISON", "RELIC.ROYAL_STAMP", "RELIC.RUNIC_PYRAMID",
    "RELIC.SAI", "RELIC.SAND_CASTLE", "RELIC.SCROLL_BOXES", "RELIC.SEAL_OF_GOLD", "RELIC.SEA_GLASS",
    "RELIC.SERE_TALON", "RELIC.SIGNET_RING", "RELIC.SILKEN_TRESS", "RELIC.SILVER_CRUCIBLE",
    "RELIC.SMALL_CAPSULE", "RELIC.SNECKO_EYE", "RELIC.SONG_BOW", "RELIC.SOZU",
    "RELIC.SPIKED_GAUNTLETS", "RELIC.STONE_HUMIDIFIER", "RELIC.STORYBOOK", "RELIC.STORYTELLER",
    "RELIC.STRAWBERRY", "RELIC.SWORD_OF_JADE", "RELIC.SWORD_OF_STONE", "RELIC.TANXS_WHISTLE",
    "RELIC.TEA_OF_DISCOURTESY", "RELIC.THE_BOOT", "RELIC.THROWING_AXE", "RELIC.THUMBSCREW",
    "RELIC.TOASTY_MITTENS", "RELIC.TORMENTOUS_COLLAR", "RELIC.TOUCH_OF_OROBAS", "RELIC.TOY_BOX",
    "RELIC.TRI_BOOMERANG", "RELIC.VELVET_CHOKER", "RELIC.VERY_HOT_COCOA", "RELIC.WAR_HAMMER",
    "RELIC.WAR_PAINT", "RELIC.WHETSTONE", "RELIC.WHISPERING_EARRING", "RELIC.WINGED_BOOTS",
    "RELIC.WONGOS_MYSTERY_TICKET", "RELIC.WONGO_CUSTOMER_APPRECIATION_BADGE", "RELIC.WUPPY",
    "RELIC.YUMMY_COOKIE",
];

/// `CardModel::get_IsRemovable` (`0x7ce0d`): the card's keywords lack Eternal
/// (`CardKeyword` 7). Keywords are the census's canonical keywords.
fn removable(card: &str) -> bool {
    !eternal_cards().contains(card)
}

fn basic(card: &str) -> bool {
    card.strip_prefix("CARD.")
        .and_then(CardId::from_str)
        .and_then(|id| card_row(id, 0))
        .is_some_and(|row| row.rarity == CardRarity::Basic)
}

fn eternal_cards() -> &'static HashSet<String> {
    static ETERNAL: OnceLock<HashSet<String>> = OnceLock::new();
    ETERNAL.get_or_init(|| {
        let census: serde_json::Map<String, Value> =
            serde_json::from_str(include_str!("../../data/cards_census.json"))
                .expect("the checked-in census is a JSON object");
        census
            .into_iter()
            .filter(|(_, spec)| {
                spec["keywords"]
                    .as_array()
                    .is_some_and(|keywords| keywords.iter().any(|k| k == "Eternal"))
            })
            .map(|(id, _)| id)
            .collect()
    })
}

/// `PunchOff` → `PUNCH_OFF`: a model class name as its id.
fn screaming_snake(class: &str) -> String {
    let mut out = String::new();
    for (index, ch) in class.chars().enumerate() {
        if ch.is_ascii_uppercase() && index > 0 {
            out.push('_');
        }
        out.push(ch.to_ascii_uppercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// Eval fixture `f8b9e283ddd0bc9c` (6VYM269L9SH1, node 4): the act's first
    /// `?`, whose native room was a Monster room holding
    /// `ENCOUNTER.TWO_TAILED_RATS_NORMAL`. Its draw is 0.00356.
    const MONSTER_WITNESS_RNG: [u64; 4] = [
        8_612_745_824_611_272_936,
        11_670_139_074_177_642_169,
        3_692_550_258_724_581_390,
        10_933_589_390_393_937_463,
    ];
    /// Eval fixture `f797adfe9df438db` (WQQ1NTPA1BW3, node 35): act index 2,
    /// counter 6; native drew the Crystal Sphere event. Its draw is 0.99698.
    const EVENT_WITNESS_RNG: [u64; 4] = [
        8_552_628_367_797_066_634,
        13_729_363_920_374_960_892,
        15_414_251_415_769_144_857,
        9_680_116_170_909_280_029,
    ];

    fn history_entry(point: &str, room: &str) -> Value {
        json!({"map_point_type": point, "rooms": [{"room_type": room}]})
    }

    /// A pre-roll save on the `?` at (0, 1), act 0, whose one child is a
    /// Monster point, after a Neow room and one monster room.
    fn save(rng: [u64; 4], counter: u64) -> Value {
        json!({
            "schema_version": 22,
            "current_act_index": 0,
            "visited_map_coords": [{"col": 0, "row": 0}, {"col": 0, "row": 1}, {"col": 0, "row": 2}],
            "map_point_history": [[
                history_entry("ancient", "event"),
                history_entry("monster", "monster"),
            ]],
            "odds": {
                "unknown_map_point_monster_odds_value": 0.1,
                "unknown_map_point_elite_odds_value": -1.0,
                "unknown_map_point_treasure_odds_value": 0.02,
                "unknown_map_point_shop_odds_value": 0.03
            },
            "rng": {"seed": "TEST", "rngs": {"unknown_map_point": {
                "counter": counter, "s0": rng[0], "s1": rng[1], "s2": rng[2], "s3": rng[3]
            }}},
            "acts": [{
                "id": "ACT.ONE",
                "rooms": {
                    "normal_encounter_ids": ["ENCOUNTER.A", "ENCOUNTER.B", "ENCOUNTER.C"],
                    "normal_encounters_visited": 1,
                    "elite_encounter_ids": ["ENCOUNTER.ELITE"],
                    "event_ids": ["EVENT.CRYSTAL_SPHERE", "EVENT.PUNCH_OFF", "EVENT.TRASH_HEAP"],
                    "events_visited": 0
                },
                "saved_map": {"points": [
                    {"coord": {"col": 0, "row": 2}, "type": "unknown",
                     "children": [{"col": 0, "row": 3}]},
                    {"coord": {"col": 0, "row": 3}, "type": "monster", "children": []}
                ]}
            }],
            "players": [{
                "character_id": "CHARACTER.IRONCLAD",
                "current_hp": 50, "max_hp": 80, "gold": 99,
                "deck": [{"id": "CARD.STRIKE_IRONCLAD"}],
                "relics": [{"id": "RELIC.BURNING_BLOOD"}],
                "potions": [],
                "unlock_state": {"number_of_runs": 5}
            }]
        })
    }

    fn parse(value: &Value) -> SerializedRun {
        SerializedRun::parse(&value.to_string()).unwrap()
    }

    fn rolled(value: &Value) -> Result<RolledRoom, EntryRefusal> {
        let run = parse(value);
        roll(&run, run.single_player().unwrap())
    }

    #[test]
    fn the_monster_witness_rolls_a_monster_room_and_its_next_encounter() {
        let run = parse(&save(MONSTER_WITNESS_RNG, 0));
        assert_eq!(
            fight(&run).unwrap(),
            UnknownRoomFight {
                node_type: "monster",
                encounter_id: "ENCOUNTER.B".to_string(),
                event_id: None,
            }
        );
    }

    #[test]
    fn the_event_witness_rolls_an_event_and_walks_the_act_list() {
        // Gold 99 fails Crystal Sphere (and the act index 0 fails it too);
        // Punch Off needs TotalFloor >= 6 and the history holds 2.
        let mut value = save(EVENT_WITNESS_RNG, 6);
        assert_eq!(rolled(&value), Ok(RolledRoom::Event));
        assert_eq!(
            fight(&parse(&value)),
            Err(EntryRefusal::UnknownRoomNoCombat {
                room: "the event EVENT.TRASH_HEAP".to_string()
            })
        );
        let history = value["map_point_history"][0].as_array_mut().unwrap();
        for _ in 0..4 {
            history.push(history_entry("monster", "monster"));
        }
        let coords = value["visited_map_coords"].as_array_mut().unwrap();
        for row in 3..7 {
            coords.insert(coords.len() - 1, json!({"col": 1, "row": row}));
        }
        assert_eq!(
            fight(&parse(&value)).unwrap(),
            UnknownRoomFight {
                node_type: "monster",
                encounter_id: "ENCOUNTER.PUNCH_OFF_EVENT_ENCOUNTER".to_string(),
                event_id: Some("EVENT.PUNCH_OFF".to_string()),
            }
        );
    }

    #[test]
    fn a_seen_event_is_skipped_and_an_exhausted_list_keeps_the_last_index() {
        let mut value = save(EVENT_WITNESS_RNG, 6);
        value["events_seen"] = json!(["EVENT.TRASH_HEAP"]);
        // Crystal Sphere and Punch Off are not allowed, Trash Heap is seen:
        // three advances wrap back to index 0.
        assert_eq!(
            fight(&parse(&value)),
            Err(EntryRefusal::UnknownRoomNoCombat {
                room: "the event EVENT.CRYSTAL_SPHERE".to_string()
            })
        );
    }

    #[test]
    fn the_first_run_rule_needs_no_draw() {
        let mut value = save(EVENT_WITNESS_RNG, 6);
        value["players"][0]["unlock_state"]["number_of_runs"] = json!(0);
        assert_eq!(rolled(&value), Ok(RolledRoom::Event));
        let history = value["map_point_history"][0].as_array_mut().unwrap();
        history.push(history_entry("unknown", "event"));
        history.push(history_entry("unknown", "shop"));
        assert_eq!(rolled(&value), Ok(RolledRoom::Monster));
        value["map_point_history"][0]
            .as_array_mut()
            .unwrap()
            .push(history_entry("unknown", "event"));
        assert_eq!(rolled(&value), Ok(RolledRoom::Event));
        value["players"][0]["unlock_state"] = json!({});
        assert!(matches!(
            rolled(&value),
            Err(EntryRefusal::UnknownRoomUnresolved { .. })
        ));
    }

    #[test]
    fn the_room_type_hooks_reshape_the_candidates() {
        // Juzu Bracelet removes Monster, so the witness's 0.00356 draw lands in
        // Treasure's 0.02, the next candidate in `_nonEventOdds` order.
        let mut juzu = save(MONSTER_WITNESS_RNG, 0);
        juzu["players"][0]["relics"] = json!([{"id": "RELIC.JUZU_BRACELET"}]);
        assert_eq!(rolled(&juzu), Ok(RolledRoom::Treasure));

        let mut compass = save(MONSTER_WITNESS_RNG, 0);
        compass["players"][0]["relics"] = json!([{"id": "RELIC.GOLDEN_COMPASS",
            "props": {"ints": [{"name": "GoldenPathAct", "value": 0}]}}]);
        assert_eq!(rolled(&compass), Ok(RolledRoom::Event));
        compass["players"][0]["relics"][0]["props"]["ints"][0]["value"] = json!(1);
        assert_eq!(rolled(&compass), Ok(RolledRoom::Monster));
        compass["players"][0]["relics"][0]["props"] = json!({});
        assert!(matches!(
            rolled(&compass),
            Err(EntryRefusal::UnknownRoomUnresolved { .. })
        ));
    }

    /// #4209: v0.113.0 Juzu Bracelet removes Elite as well as Monster. With
    /// elite odds live, the 0.00356 draw lands in Monster unowned, in Elite
    /// when only Monster is gone (v0.111.0's rule) and in Treasure here.
    #[test]
    fn juzu_bracelet_also_removes_elite() {
        let mut value = save(MONSTER_WITNESS_RNG, 0);
        value["odds"]["unknown_map_point_elite_odds_value"] = json!(0.1);
        assert_eq!(rolled(&value), Ok(RolledRoom::Monster));
        value["players"][0]["relics"] = json!([{"id": "RELIC.JUZU_BRACELET"}]);
        assert_eq!(rolled(&value), Ok(RolledRoom::Treasure));
    }

    /// #4209: a Dowsing whose saved `RoomsEntered` is at least 3 removes
    /// Monster and Elite from the roll (v0.113.0 `0xec9d4`); below 3 it
    /// changes nothing. A Dowsing row with no saved count refuses.
    #[test]
    fn a_dowsing_one_room_from_done_keeps_the_point_out_of_combat() {
        let dowsing = |rooms: i64| {
            json!({"id": "CARD.DOWSING",
                   "props": {"ints": [{"name": "RoomsEntered", "value": rooms}]}})
        };
        let mut value = save(MONSTER_WITNESS_RNG, 0);
        value["odds"]["unknown_map_point_elite_odds_value"] = json!(0.1);
        value["players"][0]["deck"] = json!([dowsing(2)]);
        assert_eq!(rolled(&value), Ok(RolledRoom::Monster));
        value["players"][0]["deck"] = json!([dowsing(3)]);
        assert_eq!(rolled(&value), Ok(RolledRoom::Treasure));
        value["players"][0]["deck"] = json!([{"id": "CARD.DOWSING"}]);
        assert!(matches!(
            rolled(&value),
            Err(EntryRefusal::UnknownRoomUnresolved { .. })
        ));
    }

    /// #4209: the four v0.113.0 events whose `IsAllowed` the act walk had let
    /// through by default.
    #[test]
    fn the_v0113_event_rules_are_read() {
        let facts = |act: usize, ancient: Option<&'static str>, gold: i64, hp: i64| EventFacts {
            act,
            ancient,
            total_floor: 20,
            gold,
            hp,
            max_hp: 80,
            potions: vec![],
            deck: vec![],
            relics: vec![],
        };
        let allowed = |event: &str, facts: &EventFacts<'_>| event_allowed(event, facts);
        // Museum of Torture: act index 1 only.
        assert_eq!(
            allowed("EVENT.MUSEUM_OF_TORTURE", &facts(1, None, 0, 50)),
            Ok(true)
        );
        assert_eq!(
            allowed("EVENT.MUSEUM_OF_TORTURE", &facts(0, None, 0, 50)),
            Ok(false)
        );
        // Shrine of the Warlord: not in Tanx's act; no Ancient refuses.
        let tanx = Some("EVENT.TANX");
        let other = Some("EVENT.OROBAS");
        assert_eq!(
            allowed("EVENT.SHRINE_OF_THE_WARLORD", &facts(1, tanx, 0, 50)),
            Ok(false)
        );
        assert_eq!(
            allowed("EVENT.SHRINE_OF_THE_WARLORD", &facts(1, other, 0, 50)),
            Ok(true)
        );
        assert!(allowed("EVENT.SHRINE_OF_THE_WARLORD", &facts(1, None, 0, 50)).is_err());
        // Thermae Nonupeipe: gold above 175, HP at most 75% of max (60 of
        // 80), and not in Nonupeipe's act.
        let thermae =
            |gold, hp, ancient| allowed("EVENT.THERMAE_NONUPEIPE", &facts(1, ancient, gold, hp));
        assert_eq!(thermae(176, 60, other), Ok(true));
        assert_eq!(thermae(175, 60, other), Ok(false));
        assert_eq!(thermae(176, 61, other), Ok(false));
        assert_eq!(thermae(176, 60, Some("EVENT.NONUPEIPE")), Ok(false));
        // Wuppy in Trouble: any living player without an event pet.
        assert_eq!(
            allowed("EVENT.WUPPY_IN_TROUBLE", &facts(1, None, 0, 1)),
            Ok(true)
        );
        let mut pet = facts(1, None, 0, 50);
        pet.relics = vec![("RELIC.BYRDPIP", None)];
        assert_eq!(allowed("EVENT.WUPPY_IN_TROUBLE", &pet), Ok(false));
        pet.relics = vec![];
        pet.deck = vec!["CARD.BYRDONIS_EGG"];
        assert_eq!(allowed("EVENT.WUPPY_IN_TROUBLE", &pet), Ok(false));
    }

    #[test]
    fn lantern_key_makes_act_three_points_war_historian_repy() {
        let mut value = save(MONSTER_WITNESS_RNG, 0);
        value["players"][0]["deck"] = json!([{"id": "CARD.LANTERN_KEY"}]);
        assert_eq!(rolled(&value), Ok(RolledRoom::Monster));
        value["current_act_index"] = json!(2);
        let act = value["acts"][0].clone();
        value["acts"] = json!([act.clone(), act.clone(), act]);
        value["map_point_history"] = json!([
            [],
            [],
            [
                history_entry("ancient", "event"),
                history_entry("monster", "monster"),
            ]
        ]);
        assert_eq!(rolled(&value), Ok(RolledRoom::Event));
        let run = parse(&value);
        assert_eq!(
            next_event(&run, run.single_player().unwrap()).unwrap(),
            "EVENT.WAR_HISTORIAN_REPY"
        );
    }

    #[test]
    fn shop_is_blacklisted_after_a_shop_or_before_only_shops() {
        // The witness draw lands on Monster whether or not Shop is a
        // candidate, so read the blacklist directly.
        let mut after_shop = save(MONSTER_WITNESS_RNG, 0);
        after_shop["map_point_history"][0][1] = history_entry("shop", "shop");
        let run = parse(&after_shop);
        assert!(shop_blacklisted(&run, &history(&run).unwrap()).unwrap());

        let mut before_shops = save(MONSTER_WITNESS_RNG, 0);
        before_shops["acts"][0]["saved_map"]["points"][1]["type"] = json!("shop");
        let run = parse(&before_shops);
        assert!(shop_blacklisted(&run, &history(&run).unwrap()).unwrap());

        let run = parse(&save(MONSTER_WITNESS_RNG, 0));
        assert!(!shop_blacklisted(&run, &history(&run).unwrap()).unwrap());
    }

    #[test]
    fn a_save_written_after_the_roll_refuses() {
        let mut value = save(MONSTER_WITNESS_RNG, 0);
        value["map_point_history"][0]
            .as_array_mut()
            .unwrap()
            .push(history_entry("unknown", "monster"));
        assert!(matches!(
            fight(&parse(&value)),
            Err(EntryRefusal::UnknownRoomUnresolved { .. })
        ));
    }

    #[test]
    fn an_event_with_several_fights_refuses_and_an_unread_rule_refuses_by_name() {
        let mut value = save(EVENT_WITNESS_RNG, 6);
        value["acts"][0]["rooms"]["event_ids"] = json!(["EVENT.BATTLEWORN_DUMMY"]);
        assert!(matches!(
            fight(&parse(&value)),
            Err(EntryRefusal::UnknownRoomUnresolved { reason }) if reason.contains("BATTLEWORN")
        ));
        value["acts"][0]["rooms"]["event_ids"] = json!(["EVENT.SPIRALING_WHIRLPOOL"]);
        assert!(matches!(
            fight(&parse(&value)),
            Err(EntryRefusal::UnknownRoomUnresolved { reason }) if reason.contains("Spiral")
        ));
        // An already-seen event is skipped without asking its rule.
        value["events_seen"] = json!(["EVENT.SPIRALING_WHIRLPOOL"]);
        assert!(matches!(
            fight(&parse(&value)),
            Err(EntryRefusal::UnknownRoomNoCombat { .. })
        ));
    }

    #[test]
    fn relic_trader_and_ranwid_count_tradable_relics() {
        let facts = |relics: &[&'static str]| EventFacts {
            act: 1,
            ancient: None,
            total_floor: 20,
            gold: 150,
            hp: 50,
            max_hp: 80,
            potions: vec!["POTION.FIRE_POTION"],
            deck: vec![],
            relics: relics.iter().map(|relic| (*relic, None)).collect(),
        };
        let five = [
            "RELIC.ANCHOR",
            "RELIC.VAJRA",
            "RELIC.SHURIKEN",
            "RELIC.ICE_CREAM",
            "RELIC.KUNAI",
        ];
        assert_eq!(event_allowed("EVENT.RELIC_TRADER", &facts(&five)), Ok(true));
        assert_eq!(
            event_allowed("EVENT.RELIC_TRADER", &facts(&five[..4])),
            Ok(false)
        );
        // A starter relic never counts; Lizard Tail might.
        assert_eq!(
            event_allowed(
                "EVENT.RELIC_TRADER",
                &facts(&["RELIC.BURNING_BLOOD", "RELIC.ANCHOR"])
            ),
            Ok(false)
        );
        assert!(
            event_allowed(
                "EVENT.RELIC_TRADER",
                &facts(&[
                    "RELIC.LIZARD_TAIL",
                    "RELIC.ANCHOR",
                    "RELIC.VAJRA",
                    "RELIC.SHURIKEN",
                    "RELIC.ICE_CREAM"
                ])
            )
            .is_err()
        );
        assert_eq!(
            event_allowed("EVENT.RANWID_THE_ELDER", &facts(&["RELIC.ANCHOR"])),
            Ok(true)
        );
        assert_eq!(
            event_allowed("EVENT.RANWID_THE_ELDER", &facts(&["RELIC.BURNING_BLOOD"])),
            Ok(false)
        );
        assert!(event_allowed("EVENT.RANWID_THE_ELDER", &facts(&["RELIC.LIZARD_TAIL"])).is_err());
    }

    #[test]
    fn class_names_spell_their_ids() {
        assert_eq!(screaming_snake("PunchOff"), "PUNCH_OFF");
        assert_eq!(screaming_snake("TheLanternKey"), "THE_LANTERN_KEY");
        assert!(removable("CARD.STRIKE_IRONCLAD"));
        assert!(!removable("CARD.ASCENDERS_BANE"));
        assert!(basic("CARD.STRIKE_IRONCLAD"));
    }
}

//! The inverse of entry: a won fight's terminal state written back into the
//! node-entry save it was rooted from, as the game's post-fight save (#4091).
//!
//! Entry reads a save into the engine's own form (`nunchaku: 7` for a saved
//! `AttacksPlayed: 27`). Nothing wrote that form back, so a caller that
//! wanted the next fight's root had to carry HP, the belt and the RNG streams
//! over by hand and leave every relic counter at its pre-fight value. That
//! was the one of six act 3 gauntlets whose predicted second-boss opening
//! differed from the game's (seed `QGKT78ER4DY8`: Venerable Tea Set, Pollinous
//! Core, Nunchaku and Tuning Fork).
//!
//! # Which save this produces
//!
//! The state at the save native writes when a combat is won:
//! `CombatManager/<EndCombatInternal>d__122::MoveNext` (v0.111.0 `sts2.dll`
//! sha256 `9cb4f1ad…`, RVA `0x3f3e60`) runs `Hook.AfterCombatEnd`
//! (`IL_01a6`), then each `Player.AfterCombatEnd` (`IL_0255`, which removes
//! the creature's powers), then `Hook.AfterCombatVictory` (`IL_0287`), and
//! later `SaveManager.SaveRun` (`IL_041b`). `Hook.AfterCombatVictory`'s body
//! (`Hook/<AfterCombatVictory>d__N`) walks every listener's
//! `AfterCombatVictoryEarly` (`IL_005f`) before any listener's
//! `AfterCombatVictory` (`IL_013f`). The engine's terminal state is before
//! all three, so they are applied here, in that order. Rewards come after the
//! save and are not part of it.
//!
//! # What is written
//!
//! * the player's `current_hp` and `max_hp`, then the combat-end hooks that
//!   change them ([`apply_combat_end`]);
//! * `gold`;
//! * the potion belt, from the engine's `potion_slots`;
//! * the nine run RNG streams the engine carries, by
//!   [`COMBAT_STREAMS`]'s mapping;
//! * every relic `SavedProperty` a fight or its end hooks can write
//!   ([`relic_rule`]).
//!
//! What is not: run history and statistics (`map_point_history`,
//! `extra_fields`, `run_time`), and room progress such as
//! `boss_encounters_visited`. They describe the run's bookkeeping, which no
//! fight root reads.
//!
//! # I5
//!
//! Every relic property row is classified, never passed through by default.
//! A row whose writer this module has not read, and a fight whose end hooks
//! would change the run deck or the relic inventory, refuse by name
//! ([`PostFightRefusal`]).
//!
//! # The text stays the game's
//!
//! The save is edited as an order-preserving tree ([`Node`]): keys keep the
//! file's order and numbers their exact text (`serde_json`'s
//! `arbitrary_precision`), so only the edited values change. It is written
//! back with two-space indentation, as the game writes it.

use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde_json::Value;

use crate::boundary::player_field;
use crate::canonical::CanonicalStateV2;
use crate::entry::counters::COMBAT_STREAMS;

/// The kind of room the fight was in. Three combat-end hooks gate on it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoomType {
    Monster,
    Elite,
    Boss,
}

impl RoomType {
    /// `"monster"`, `"elite"` or `"boss"`, the entry's node-type spelling.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "monster" => Some(Self::Monster),
            "elite" => Some(Self::Elite),
            "boss" => Some(Self::Boss),
            _ => None,
        }
    }
}

/// Why a terminal state could not be written back.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PostFightRefusal {
    /// The terminal state is not a won fight.
    NotWon(String),
    /// The save is not JSON, or lacks a field this module writes.
    MalformedSave(String),
    /// The terminal document lacks or mistypes a field this module reads.
    MalformedTerminal(&'static str),
    /// `players` does not hold exactly one player.
    MultiplayerSave(usize),
    /// The terminal state's relics are not the save's unmelted relics, so the
    /// state was not rooted from this save.
    RelicsDisagree,
    /// The save lacks a run RNG stream the terminal state carries.
    RngStreamAbsent(&'static str),
    /// A relic property row whose fight-time writers this module has not
    /// classified.
    UnprojectedProperty { relic: String, property: String },
    /// A relic property this module writes is absent from the save.
    PropertyRowAbsent { relic: String, property: String },
    /// The fight or its end hooks change something this module does not
    /// write: the run deck, the relic inventory, a stolen-gold ledger.
    Unmodeled { owner: String, reason: &'static str },
}

impl PostFightRefusal {
    /// The stable wire code.
    pub fn class(&self) -> &'static str {
        match self {
            Self::NotWon(_) => "not_won",
            Self::MalformedSave(_) => "malformed_save",
            Self::MalformedTerminal(_) => "malformed_terminal",
            Self::MultiplayerSave(_) => "multiplayer_save",
            Self::RelicsDisagree => "relics_disagree",
            Self::RngStreamAbsent(_) => "rng_stream_absent",
            Self::UnprojectedProperty { .. } => "unprojected_property",
            Self::PropertyRowAbsent { .. } => "property_row_absent",
            Self::Unmodeled { .. } => "post_fight_unmodeled",
        }
    }
}

impl fmt::Display for PostFightRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotWon(detail) => write!(f, "the terminal state is not a won fight: {detail}"),
            Self::MalformedSave(detail) => write!(f, "save: {detail}"),
            Self::MalformedTerminal(field) => {
                write!(f, "terminal state: {field} is absent or mistyped")
            }
            Self::MultiplayerSave(count) => write!(f, "save has {count} players, not 1"),
            Self::RelicsDisagree => write!(
                f,
                "the terminal state's relics_entering is not the save's unmelted relics"
            ),
            Self::RngStreamAbsent(stream) => {
                write!(
                    f,
                    "save has no rng stream {stream} for the terminal state's"
                )
            }
            Self::UnprojectedProperty { relic, property } => write!(
                f,
                "{relic} {property}: no reading of what a fight writes to it"
            ),
            Self::PropertyRowAbsent { relic, property } => {
                write!(f, "{relic} has no saved {property} row to write")
            }
            Self::Unmodeled { owner, reason } => write!(f, "{owner}: {reason}"),
        }
    }
}

/// Write a won fight's terminal state into the node-entry `save` it was
/// rooted from, returning the post-fight save's text.
pub fn post_fight_save(
    terminal: &CanonicalStateV2,
    save: &str,
    room: RoomType,
) -> Result<String, PostFightRefusal> {
    terminal
        .validate_schema()
        .map_err(|_| PostFightRefusal::MalformedTerminal("schema"))?;
    let hp = terminal_int(terminal, "hp")?;
    let max_hp = terminal_int(terminal, "max_hp")?;
    let over = player_field(terminal, "over")
        .and_then(|value| value.as_bool())
        .ok_or(PostFightRefusal::MalformedTerminal("over"))?;
    if !over {
        return Err(PostFightRefusal::NotWon("the fight is not over".into()));
    }
    if hp <= 0 {
        return Err(PostFightRefusal::NotWon(format!("player hp is {hp}")));
    }
    for (field, reason) in UNMODELED_TERMINAL_FIELDS {
        let value =
            player_field(terminal, field).ok_or(PostFightRefusal::MalformedTerminal(field))?;
        if !is_default(&value) {
            return Err(PostFightRefusal::Unmodeled {
                owner: (*field).to_string(),
                reason,
            });
        }
    }
    // #4117: `ImprovementPower::AfterCombatEnd` (v0.113.1 RVA `0xad6bc`)
    // upgrades `Amount` random upgradable deck cards via `CombatCardSelection`.
    // Zero-valued powers are omitted from `terminal.player`, so check optional
    // presence here.
    if terminal
        .player
        .get("improvement")
        .is_some_and(|value| !is_default(value))
    {
        return Err(PostFightRefusal::Unmodeled {
            owner: "improvement".to_string(),
            reason: "ImprovementPower's AfterCombatEnd upgrades random deck cards, which is not written back",
        });
    }

    let mut root: Node = serde_json::from_str(save)
        .map_err(|error| PostFightRefusal::MalformedSave(error.to_string()))?;
    write_rng(&mut root, terminal)?;
    let players = root
        .get_mut("players")
        .and_then(Node::as_array_mut)
        .ok_or_else(|| PostFightRefusal::MalformedSave("no players list".into()))?;
    if players.len() != 1 {
        return Err(PostFightRefusal::MultiplayerSave(players.len()));
    }
    let player = &mut players[0];

    refuse_deck_writers(player)?;
    let relics = player
        .get_mut("relics")
        .and_then(Node::as_array_mut)
        .ok_or_else(|| PostFightRefusal::MalformedSave("no relics list".into()))?;
    let owned = unmelted_relics(relics)?;
    let entering = player_field(terminal, "relics_entering")
        .ok_or(PostFightRefusal::MalformedTerminal("relics_entering"))?;
    let entering: Vec<&str> = entering
        .as_array()
        .ok_or(PostFightRefusal::MalformedTerminal("relics_entering"))?
        .iter()
        .map(|id| {
            id.as_str()
                .ok_or(PostFightRefusal::MalformedTerminal("relics_entering"))
        })
        .collect::<Result<_, _>>()?;
    if entering != owned.iter().map(|(_, id)| id.as_str()).collect::<Vec<_>>() {
        return Err(PostFightRefusal::RelicsDisagree);
    }

    for (index, id) in &owned {
        write_relic_properties(&mut relics[*index], id, terminal)?;
    }
    let (hp, max_hp) = apply_combat_end(relics, &owned, room, hp, max_hp)?;

    player.set("current_hp", Node::int(hp));
    player.set("max_hp", Node::int(max_hp));
    player.set("gold", Node::int(terminal_int(terminal, "gold")?));
    write_belt(player, terminal)?;
    serde_json::to_string_pretty(&root)
        .map_err(|error| PostFightRefusal::MalformedSave(error.to_string()))
}

/// Terminal player fields whose non-default value means the fight changed
/// something this module does not write.
///
/// * `hopper_master_deck`: a Thieving Hopper fight holds the run deck's
///   `DeckVersion` objects, which `SwipePower/<Steal>d__13` (`RemoveFromDeck`)
///   and `SwipePower::BeforeDeath` (adding the stolen card back) change.
/// * `genetic_algorithm_deck_growth`, `scythe_deck_growth`: the growth both
///   cards' `OnPlay` writes to their `DeckVersion`
///   (`GeneticAlgorithm/<OnPlay>d__16`, `TheScythe/<OnPlay>d__15`), which the
///   save carries as card properties this module does not write yet.
/// * `gremlin_merc_gold_was_stolen`: gold a Gremlin Mercenary took, whose
///   return at the fight's end is not read here.
const UNMODELED_TERMINAL_FIELDS: [(&str, &str); 5] = [
    // v0.113.0 (#4181): `ShowOff::IncreaseAim` (`0xfc2cf`) also grows the
    // card's `DeckVersion`. The ledger also carries the growth a copy
    // entered with (`entry::opening::show_off_entry_ledger`), so a fight
    // holding a grown Show Off refuses here even when it grew nothing; that
    // is conservative, never a wrong write-back.
    (
        "fool_show_off_growth",
        "the fight grows a Show Off's run-deck copy, which is not written back",
    ),
    (
        "genetic_algorithm_deck_growth",
        "the fight grows a Genetic Algorithm's run-deck copy, which is not written back",
    ),
    (
        "gremlin_merc_gold_was_stolen",
        "a Gremlin Mercenary holds stolen gold, whose return is not modeled here",
    ),
    (
        "hopper_master_deck",
        "a Thieving Hopper fight changes the run deck, which is not written back",
    ),
    (
        "scythe_deck_growth",
        "the fight grows a The Scythe's run-deck copy, which is not written back",
    ),
];

fn is_default(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(flag) => !flag,
        Value::Number(number) => number.as_i64() == Some(0),
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// An owned relic's counter. Each one's default, `-1`, is the not-owned
/// value, so a negative one means the state never seeded it.
fn owned_counter(
    terminal: &CanonicalStateV2,
    field: &'static str,
) -> Result<i64, PostFightRefusal> {
    let value = terminal_int(terminal, field)?;
    if value < 0 {
        return Err(PostFightRefusal::MalformedTerminal(field));
    }
    Ok(value)
}

fn terminal_int(terminal: &CanonicalStateV2, field: &'static str) -> Result<i64, PostFightRefusal> {
    player_field(terminal, field)
        .and_then(|value| value.as_i64())
        .ok_or(PostFightRefusal::MalformedTerminal(field))
}

/// Deck cards whose own combat hooks write the run deck.
///
/// From `scan_calls.py RemoveFromDeck set_DeckVersion get_DeckVersion` over
/// the v0.111.0 DLL, the combat-time writers are `Guilty/<AfterCombatEnd>d__13`
/// (its `CombatsSeen` property, then `CardPileCmd.RemoveFromDeck`), the
/// `GOOPY` enchantment's `Goopy::AfterCardPlayed` (`DeckVersion`), Genetic
/// Algorithm, The Scythe and the Thieving Hopper (the terminal fields in
/// [`UNMODELED_TERMINAL_FIELDS`]), and `DeprecatedCard`, which no run holds.
fn refuse_deck_writers(player: &Node) -> Result<(), PostFightRefusal> {
    let deck = player
        .get("deck")
        .and_then(Node::as_array)
        .ok_or_else(|| PostFightRefusal::MalformedSave("no deck list".into()))?;
    for card in deck {
        if card.get("id").and_then(Node::as_str) == Some("CARD.GUILTY") {
            return Err(PostFightRefusal::Unmodeled {
                owner: "CARD.GUILTY".into(),
                reason: "AfterCombatEnd counts the combat and can remove the card from the deck",
            });
        }
        let enchantment = card
            .get("enchantment")
            .and_then(|e| e.get("id"))
            .and_then(Node::as_str);
        if enchantment == Some("ENCHANTMENT.GOOPY") {
            return Err(PostFightRefusal::Unmodeled {
                owner: "ENCHANTMENT.GOOPY".into(),
                reason: "AfterCardPlayed grows the card's run-deck copy, which is not written back",
            });
        }
    }
    Ok(())
}

/// The save's relics that own hooks, as `(index, id)`.
///
/// A relic whose `IsMelted` is set stays in `Player._relics` but owns no hook
/// (`entry::relics::is_melted` has the IL), so neither the fight nor its end
/// hooks write it, and it is not in `relics_entering`.
fn unmelted_relics(relics: &[Node]) -> Result<Vec<(usize, String)>, PostFightRefusal> {
    let mut owned = Vec::new();
    for (index, relic) in relics.iter().enumerate() {
        let id = relic
            .get("id")
            .and_then(Node::as_str)
            .ok_or_else(|| PostFightRefusal::MalformedSave("a relic has no id".into()))?;
        let melted = property_rows(relic, "bools").iter().any(|row| {
            row.get("name").and_then(Node::as_str) == Some("IsMelted")
                && matches!(row.get("value"), Some(Node::Scalar(Value::Bool(true))))
        });
        if !melted {
            owned.push((index, id.to_string()));
        }
    }
    Ok(owned)
}

// --- the RNG streams and the belt -------------------------------------------

/// The nine combat streams, by [`COMBAT_STREAMS`]' save-key ↔ canonical-key
/// mapping: `counter` and the four xoshiro words, which the save names
/// `s0`..`s3` (`entry::save::SerializedRng`).
fn write_rng(root: &mut Node, terminal: &CanonicalStateV2) -> Result<(), PostFightRefusal> {
    let rngs = root
        .get_mut("rng")
        .and_then(|rng| rng.get_mut("rngs"))
        .ok_or_else(|| PostFightRefusal::MalformedSave("no rng.rngs".into()))?;
    for (save_key, engine_key) in COMBAT_STREAMS {
        let Some(stream) = terminal.rng.get(engine_key) else {
            continue;
        };
        let slot = rngs
            .get_mut(save_key)
            .ok_or(PostFightRefusal::RngStreamAbsent(save_key))?;
        slot.set("counter", Node::Scalar(Value::from(stream.counter)));
        for (word, key) in stream.words.iter().zip(["s0", "s1", "s2", "s3"]) {
            slot.set(key, Node::Scalar(Value::from(*word)));
        }
    }
    Ok(())
}

/// The belt, from the engine's `potion_slots` (one entry per slot, a potion
/// id without its `POTION.` prefix or `null`). A potion still in its slot
/// keeps its save row; one the fight put there gets `{id, slot_index}`, the
/// row shape the save writes.
fn write_belt(player: &mut Node, terminal: &CanonicalStateV2) -> Result<(), PostFightRefusal> {
    let slots = player_field(terminal, "potion_slots")
        .ok_or(PostFightRefusal::MalformedTerminal("potion_slots"))?;
    let slots = slots
        .as_array()
        .ok_or(PostFightRefusal::MalformedTerminal("potion_slots"))?;
    let before = player
        .get("potions")
        .and_then(Node::as_array)
        .ok_or_else(|| PostFightRefusal::MalformedSave("no potions list".into()))?
        .clone();
    let mut after = Vec::new();
    for (index, slot) in slots.iter().enumerate() {
        let id = match slot {
            Value::Null => continue,
            Value::String(id) => format!("POTION.{id}"),
            _ => return Err(PostFightRefusal::MalformedTerminal("potion_slots")),
        };
        let kept = before.iter().find(|row| {
            row.get("slot_index").and_then(Node::as_i64) == Some(index as i64)
                && row.get("id").and_then(Node::as_str) == Some(id.as_str())
        });
        after.push(kept.cloned().unwrap_or_else(|| {
            Node::Object(vec![
                ("id".into(), Node::Scalar(Value::from(id))),
                ("slot_index".into(), Node::int(index as i64)),
            ])
        }));
    }
    player.set("potions", Node::Array(after));
    Ok(())
}

// --- relic saved properties -------------------------------------------------

/// How one relic property row is written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Rule {
    /// The engine field holds the native value.
    Exact(&'static str),
    /// A lifetime count the engine holds only modulo `n`.
    Lifetime(&'static str, i64),
    /// A boolean the engine holds as a bool or `0`/`1`.
    Flag(&'static str),
    /// A boolean latched by a boss-room `BeforeCombatStart` body: true after
    /// the fight when it was saved true or the fight is a boss fight.
    BossRoomLatch,
    /// Wuppy's `CurrentHp`: the pet's HP in the terminal `wuppy` slot.
    WuppyHp,
    /// Byrdpip's `SwoopsPlayed`: saved count plus owned `ByrdSwoop` plays this
    /// combat (`Byrdpip::AfterCardPlayed` v0.113.1 RVA `0x9978c`), capped at 6.
    ByrdpipSwoops,
    /// Written only by a combat-end hook ([`apply_combat_end`]).
    CombatEnd,
    /// No writer on any fight path.
    Unchanged,
}

/// The rule for one `(relic, property)` row.
///
/// Every writer below is from `scan_calls.py` over each property's setter on
/// the v0.111.0 DLL, with the relic's own IL cited.
///
/// **Engine-held, exact.** The engine field is the value native stores:
/// * Pen Nib `AttacksPlayed`: `set_AttacksPlayed` (RVA `0x990ea`) stores
///   `value % 10` (`IL_0009`-`IL_000c`).
/// * Happy Flower, Fake Happy Flower `TurnsSeen`: `AfterSideTurnStart`
///   (`<AfterSideTurnStart>d__20` / `d__21`) stores `(TurnsSeen + 1) % Turns`
///   (`IL_005b`-`IL_005c`); `AfterCombatEnd` (`0x94c97`, `0x933f3`) only sets
///   `Status`.
/// * Pendulum `TurnsSeen`: `BeforeHandDraw` (`0x98fa0`) stores
///   `(TurnsSeen + 1) % Turns`; `AfterCombatEnd` (`0x99093`) is `Status`.
/// * Pollinous Core `TurnsSeen`: `BeforeHandDraw` (`0x9998c`) adds 1
///   (`IL_001b`-`IL_0026`) and `AfterModifyingHandDraw` (`0x99a19`) zeroes it
///   once `ModifyHandDraw` (`0x999cc`) grants at `TurnsSeen >= Turns`
///   (`IL_0018`-`IL_0032`), so between turns it is the engine's `0..4`;
///   `AfterCombatEnd` (`0x999bd`) is `Status`.
/// * Galactic Dust `StarsSpent`: `<AfterStarsSpent>d__19` (`0x325528`) adds
///   the spend (`IL_0035`-`IL_0041`) and stores `StarsSpent % Stars`
///   (`IL_010f`-`IL_011f`) in the same command.
/// * Tuning Fork `SkillsPlayed`: `<AfterCardPlayed>d__22` (`0x3334b8`)
///   stores `SkillsPlayed - SkillsThreshold` at the threshold
///   (`entry::opening::seeded_counters` has the IL); the engine keeps the
///   exact count.
/// * Joss Paper `CardsExhausted`: `<AfterCardExhausted>d__25`,
///   `<AfterSideTurnEnd>d__26` and `<DrawIfThresholdMet>d__27`; its
///   `EtherealCount` is cleared by `AfterCombatEnd` (`0x95573`).
/// * Bone Tea, Ember Tea, Tea of Discourtesy `CombatsLeft`:
///   `BoneTea::AfterPlayerTurnStart` (`0x90ffc`),
///   `<AfterRoomEntered>d__17` (`0x3239cc`) and
///   `<BeforeCombatStart>d__16` (`0x3324dc`), each before or inside the fight
///   the engine runs.
/// * Pumpkin Candle `KindleCount`: the engine holds the fight's value, and
///   `AfterCombatEnd` (`0x99ec3`) stores `Math.Max(KindleCount - 1, 0)`
///   (`IL_0001`-`IL_0010`).
/// * Venerable Tea Set, Fake Venerable Tea Set `GainEnergyInNextCombat`:
///   `<AfterEnergyReset>d__11` / `d__13` spend it; the only writer of `true`
///   is `AfterRoomEntered` behind `isinst RestSiteRoom` (`0x9da89`,
///   `0x93823`).
/// * Lizard Tail `WasUsed`: `<AfterPreventingDeath>d__11` (`0x3290fc`)
///   stores `true` (`IL_0027`-`IL_0028`).
///
/// **Boss-room latch.** Bath Robes `WasUsed` (v0.113.0, #4181):
/// `<BeforeCombatStart>d__9` (`0x35cca8`) stores `true` (`IL_00f0`-`IL_00f2`)
/// after its heal, which runs only in a `RoomType == 3` (Boss) room and only
/// while unspent (`entry::opening`'s `bath_robes_boss_heal`). The fight's
/// room is the terminal's `reward_card_rarity_odds` (`BossEncounter`), which
/// the opening writes from the same node type.
///
/// **The pet's HP.** Wuppy `CurrentHp` (v0.113.0, #4181): its in-combat
/// writer is `Wuppy::AfterCurrentHpChanged` (RVA `0xa6a33`), which on any
/// HP change of `CombatWuppy` (`IL_0001`-`IL_0008`) stores the creature's
/// `CurrentHp` (`IL_0010`-`IL_001c`); every HP change of the pet raises that
/// hook (`CreatureCmd/<Damage>d__13` `0x444470` IL_0e4f, `SetCurrentHp`
/// `0x447fd0` IL_00fc), so after the fight it is the pet's HP, the
/// terminal's `wuppy[0]`. `MaxHp`'s setter is called only by `AfterObtained`
/// (`0x373a48`) and two event options (`<BeCautious>d__14`,
/// `<HelpImmediately>d__13`), never in combat, and the setter scan finds
/// `CurrentHp`'s other writers (`AfterObtained`,
/// `RestoreRestSiteOption::OnSelect`) outside combat too.
///
/// **Engine-held modulo a period.** Nunchaku's `AttacksPlayed`
/// (`<AfterCardPlayed>d__19` `0x32b888`, `IL_0055`-`IL_0060`) and Iron Club's
/// `CardsPlayed` (`<AfterCardPlayed>d__19` `0x326f78`) are never reset, and
/// the engine holds them modulo 10 and 4 (`entry::opening`'s
/// `SEEDED_COUNTER_RELICS`, `IRON_CLUB_CARDS`). The written count is the
/// smallest advance consistent with the engine's residue. Every native reader
/// takes it modulo the period (Nunchaku's `get_DisplayAmount` `0x977d5`
/// `IL_001f`, `UpdateDisplay` `0x97870` `IL_0036`, its grant at
/// `IL_0085`-`IL_008d`), so the residue is everything a later fight reads; a
/// fight that played ten or more attacks writes a count that differs from
/// native's by a multiple of ten.
///
/// **Combat end only.** Toy Box and Fishing Rod `CombatsSeen`, Wongo's
/// Mystery Ticket `CombatsFinished` and Sword of Stone `ElitesDefeated`
/// ([`apply_combat_end`]).
///
/// **No fight path.** The other writers in the setter scan run outside
/// combat: rewards (Lasting Candy `BeforeCombatRewardOffered`, Lava Rock
/// `TryModifyRewards`, Silken Tress and Silver Crucible
/// `AfterModifyingCardRewardOptions`, Wongo's `AfterModifyingRewards`, Pael's
/// Wing `OnSacrifice`), room entry (Silver Crucible, Winged Boots,
/// Dowsing), the rest site (Girya's `LiftRestSiteOption`), the shop (Maw
/// Bank's `AfterItemPurchased`), pickup and map building (Golden Compass,
/// Fur Coat, Spoils Map, Pumpkin Candle's `Rekindle`), and Book of Five
/// Rings' `AfterCardChangedPiles`, which counts cards added to the deck.
/// `IsWax`/`IsMelted` change only in Toy Box's melt, which refuses.
///
/// Anything else refuses: Lava Lamp's `TookDamageThisCombat`
/// (`LavaLamp::AfterDamageReceived`) is the one fight-written property the
/// engine does not hold.
fn relic_rule(relic: &str, property: &str) -> Option<Rule> {
    use Rule::*;
    if matches!(property, "IsWax" | "IsMelted") {
        return Some(Unchanged);
    }
    let rule = match (relic.strip_prefix("RELIC.")?, property) {
        ("PEN_NIB", "AttacksPlayed") => Exact("pen_nib"),
        ("HAPPY_FLOWER", "TurnsSeen") => Exact("flower"),
        ("FAKE_HAPPY_FLOWER", "TurnsSeen") => Exact("fake_flower"),
        ("PENDULUM", "TurnsSeen") => Exact("pendulum"),
        ("POLLINOUS_CORE", "TurnsSeen") => Exact("pollinous_core"),
        ("GALACTIC_DUST", "StarsSpent") => Exact("galactic_dust"),
        ("TUNING_FORK", "SkillsPlayed") => Exact("tuning_fork_skills"),
        ("JOSS_PAPER", "CardsExhausted") => Exact("joss_paper_cards_exhausted"),
        ("JOSS_PAPER", "EtherealCount") => CombatEnd,
        ("BONE_TEA", "CombatsLeft") => Exact("bone_tea_combats_left"),
        ("EMBER_TEA", "CombatsLeft") => Exact("ember_tea_combats_left"),
        ("TEA_OF_DISCOURTESY", "CombatsLeft") => Exact("tea_discourtesy_combats_left"),
        ("PUMPKIN_CANDLE", "KindleCount") => Exact("pumpkin_candle_kindle_count"),
        ("NUNCHAKU", "AttacksPlayed") => Lifetime("nunchaku", 10),
        ("IRON_CLUB", "CardsPlayed") => Lifetime("iron_club_cards", 4),
        ("VENERABLE_TEA_SET", "GainEnergyInNextCombat") => Flag("tea_set"),
        ("FAKE_VENERABLE_TEA_SET", "GainEnergyInNextCombat") => Flag("fake_tea_set_charged"),
        ("LIZARD_TAIL", "WasUsed") => Flag("lizard_tail_used"),
        ("BATH_ROBES", "WasUsed") => BossRoomLatch,
        ("BYRDPIP", "SwoopsPlayed") => ByrdpipSwoops,
        ("WUPPY", "CurrentHp") => WuppyHp,
        ("WUPPY", "MaxHp") => Unchanged,
        ("TOY_BOX", "CombatsSeen")
        | ("FISHING_ROD", "CombatsSeen")
        | ("WONGOS_MYSTERY_TICKET", "CombatsFinished")
        | ("SWORD_OF_STONE", "ElitesDefeated") => CombatEnd,
        ("LASTING_CANDY", "CombatRewardsSeen")
        | ("LAVA_ROCK", "HasTriggered")
        | ("SILKEN_TRESS", "IsUsed")
        | ("SILVER_CRUCIBLE", "TimesUsed" | "TreasureRoomsEntered")
        | ("WONGOS_MYSTERY_TICKET", "GaveRelic")
        | ("PAELS_WING", "RewardsSacrificed")
        | ("WINGED_BOOTS", "TimesUsed")
        | ("DOWSING", "RoomsEntered")
        | ("GIRYA", "TimesLifted")
        | ("MAW_BANK", "HasItemBeenBought")
        | ("GOLDEN_COMPASS", "GoldenPathAct")
        | (
            "FUR_COAT",
            "FurCoatActIndex" | "FurCoatCoordsSet" | "FurCoatCoordCols" | "FurCoatCoordRows",
        )
        | ("SPOILS_MAP", "SpoilsActIndex")
        | ("BOOK_OF_FIVE_RINGS", "CardsAdded") => Unchanged,
        _ => return None,
    };
    Some(rule)
}

/// The property groups a relic's rows can sit in. `model_ids`, `strings` and
/// `cards` hold identities fixed at pickup (Touch of Orobas' `StarterRelic`,
/// a skin), never a fight-written value.
const WRITTEN_GROUPS: [&str; 3] = ["ints", "bools", "int_arrays"];

fn write_relic_properties(
    relic: &mut Node,
    id: &str,
    terminal: &CanonicalStateV2,
) -> Result<(), PostFightRefusal> {
    let mut names = Vec::new();
    for group in WRITTEN_GROUPS {
        for row in property_rows(relic, group) {
            let name = row.get("name").and_then(Node::as_str).ok_or_else(|| {
                PostFightRefusal::MalformedSave(format!("{id}: a property row has no name"))
            })?;
            names.push(name.to_string());
        }
    }
    for name in &names {
        let rule = relic_rule(id, name).ok_or_else(|| PostFightRefusal::UnprojectedProperty {
            relic: id.to_string(),
            property: name.clone(),
        })?;
        let saved = || property_int(relic, name);
        let value = match rule {
            Rule::Exact(field) => Value::from(owned_counter(terminal, field)?),
            Rule::Lifetime(field, period) => {
                let saved = saved()
                    .ok_or_else(|| PostFightRefusal::MalformedSave(format!("{id} {name}")))?;
                let residue = owned_counter(terminal, field)?;
                Value::from(saved + (residue - saved).rem_euclid(period))
            }
            // Lizard Tail's field is `-1` unowned, `0` unspent, `1` spent.
            Rule::Flag(field) => match player_field(terminal, field) {
                Some(Value::Bool(flag)) => Value::Bool(flag),
                Some(value) if value.as_i64() == Some(0) => Value::Bool(false),
                Some(value) if value.as_i64() == Some(1) => Value::Bool(true),
                _ => return Err(PostFightRefusal::MalformedTerminal(field)),
            },
            Rule::BossRoomLatch => {
                let saved = property_rows(relic, "bools")
                    .iter()
                    .find(|row| row.get("name").and_then(Node::as_str) == Some(name.as_str()))
                    .and_then(|row| row.get("value"))
                    .and_then(Node::as_bool)
                    .ok_or_else(|| PostFightRefusal::MalformedSave(format!("{id} {name}")))?;
                let boss = match player_field(terminal, "reward_card_rarity_odds") {
                    Some(Value::String(odds)) => odds == "BossEncounter",
                    _ => {
                        return Err(PostFightRefusal::MalformedTerminal(
                            "reward_card_rarity_odds",
                        ));
                    }
                };
                Value::Bool(saved || boss)
            }
            Rule::WuppyHp => match player_field(terminal, "wuppy") {
                Some(Value::Array(row)) if row.len() == 2 && row[0].as_i64().is_some() => {
                    row[0].clone()
                }
                _ => return Err(PostFightRefusal::MalformedTerminal("wuppy")),
            },
            Rule::ByrdpipSwoops => {
                let saved = saved()
                    .ok_or_else(|| PostFightRefusal::MalformedSave(format!("{id} {name}")))?;
                let played = terminal
                    .player
                    .get("byrdpip_swoops_played")
                    .map(|value| {
                        value
                            .as_i64()
                            .filter(|&n| (0..=6).contains(&n))
                            .ok_or(PostFightRefusal::MalformedTerminal("byrdpip_swoops_played"))
                    })
                    .transpose()?
                    .unwrap_or(0);
                // `Byrdpip::AfterCardPlayed` (v0.113.1 RVA `0x9978c`
                // `IL_0038`-`IL_0052`) increments only while `SwoopsPlayed < 6`.
                let next = if saved >= 6 {
                    saved
                } else {
                    (saved + played).min(6)
                };
                Value::from(next)
            }
            Rule::CombatEnd | Rule::Unchanged => continue,
        };
        set_property(relic, name, value);
    }
    // A property the engine writes but the save omitted. Joss Paper's
    // `CardsExhausted` is `SaveIfNotTypeDefault` (`entry::relics`'
    // `joss_paper_properties`); every other engine-held counter is required at
    // entry, so the fight could not have been rooted without its row.
    if id == "RELIC.JOSS_PAPER" && !names.iter().any(|name| name == "CardsExhausted") {
        let value = owned_counter(terminal, "joss_paper_cards_exhausted")?;
        set_property(relic, "CardsExhausted", Value::from(value));
    }
    if id == "RELIC.BYRDPIP" && !names.iter().any(|name| name == "SwoopsPlayed") {
        let played = terminal
            .player
            .get("byrdpip_swoops_played")
            .map(|value| {
                value
                    .as_i64()
                    .filter(|&n| (0..=6).contains(&n))
                    .ok_or(PostFightRefusal::MalformedTerminal("byrdpip_swoops_played"))
            })
            .transpose()?
            .unwrap_or(0);
        if played > 0 {
            set_property(relic, "SwoopsPlayed", Value::from(played.min(6)));
        }
    }
    Ok(())
}

// --- the combat-end hooks ---------------------------------------------------

/// The combat-end hooks that change the save, in native order, returning the
/// player's `(hp, max_hp)` after them.
///
/// The listener sets are `dump_method.py AfterCombatEnd` and
/// `dump_method.py AfterCombatVictory` over the v0.111.0 DLL. Of the
/// `AfterCombatEnd` overrides, the ones below are the only ones that write a
/// saved property, HP, or the deck; the rest reset per-combat state, and
/// `ForbiddenGrimoirePower`/`RoyaltiesPower` add rewards, which come after
/// the save. The `AfterCombatVictory` overrides are exactly Belt Buckle (its
/// unsaved `DexterityApplied`), Black Blood, Burning Blood, Sword of Stone,
/// War Hammer and Meat on the Bone's `AfterCombatVictoryEarly`.
///
/// Heals are `CreatureCmd.Heal` (`<Heal>d__20` `0x3eb4b0`): its
/// `CombatManager.IsEnding` early return (`IL_0041`-`IL_005f`) is for a
/// non-player only, and `Creature::HealInternal` stores
/// `(int)Math.Min(CurrentHp + amount, MaxHp)` (`entry::event_combat`'s
/// `mimic_rest_site_heal` has the IL).
///
/// `Hook.AfterCombatEnd`:
/// * Chosen Cheese, `<AfterCombatEnd>d__4` (`0x321df8`): `CreatureCmd.GainMaxHp`
///   of `MaxHpVar(1)` (`get_CanonicalVars` `0x92272`) at `IL_003e`, which
///   raises `MaxHp` by the amount (`<GainMaxHp>d__22` `0x3eb2f0`
///   `IL_003a`-`IL_005b`) and then heals it (`IL_010b`).
/// * Pumpkin Candle: `KindleCount` ([`relic_rule`]) less one, floored at 0.
/// * Joss Paper, `AfterCombatEnd` (`0x95573`): `EtherealCount = 0`. Zero is
///   its type default, so the save omits it.
/// * Toy Box, `<AfterCombatEnd>d__25` (`0x332f80`): unless `IsUsedUp`
///   (`get_IsUsedUp` `0x9ce78`: `CombatsSeen >= Combats * Relics`, 3 × 5 from
///   `get_CanonicalVars` `0x9cf40`), `CombatsSeen + 1` (`IL_0034`-`IL_003f`),
///   and on a multiple of 3 it melts a wax relic (`RelicCmd.Melt`,
///   `IL_00a8`), which refuses.
/// * Fishing Rod, `AfterCombatEnd` (`0x93a4c`): in a room whose encounter is
///   `RoomType.Monster` (`IL_000c`-`IL_0018`), `CombatsSeen + 1`, and on a
///   multiple of `Combats` 3 (`get_CanonicalVars` `0x93a33`) it upgrades a
///   deck card drawn on `Niche` (`IL_0099`-`IL_00ab`), which refuses. (v0.113.0
///   `0x9b83c` draws it on `PlayerRngSet.NonCombatGeneration`, IL_0095.)
/// * Wongo's Mystery Ticket, `AfterCombatEnd` (`0x9e3b8`):
///   `CombatsFinished + 1` (`IL_000c`-`IL_0017`), unconditionally.
///
/// `AfterCombatVictoryEarly`:
/// * Meat on the Bone, `<AfterCombatVictoryEarly>d__7` (`0x32a748`): when
///   `WillHealOnCombatFinished` (`0x96b74`: `CurrentHp <= (int)(MaxHp *
///   (HpThreshold 50 / 100))`) holds, heals `HealVar(12)` (`get_CanonicalVars`
///   `0x96aaa`) at `IL_0066`. It reads the HP after Chosen Cheese.
///
/// `AfterCombatVictory`:
/// * Burning Blood (`<AfterCombatVictory>d__4` `0x320c80`) heals `HealVar(6)`
///   (`0x91a16`) and Black Blood (`0x31fd68`) `HealVar(12)` (`0x90c56`), each
///   at `IL_0056`.
/// * Sword of Stone, `<AfterCombatVictory>d__13` (`0x332174`): in an elite
///   room (`RoomType` 2, `IL_0020`-`IL_002c`), `ElitesDefeated + 1`, and at
///   `Elites` 5 (`get_CanonicalVars` `0x9c335`) it replaces itself with Sword
///   of Jade (`IL_007b`), which refuses.
/// * War Hammer, `AfterCombatVictory` (`0x9dc68`): in an elite room
///   (`IL_000c`-`IL_0013`) it upgrades deck cards drawn on `Niche` (v0.113.0
///   `0xa5fd0`: `PlayerRngSet.NonCombatGeneration`, IL_0066), which
///   refuses.
fn apply_combat_end(
    relics: &mut [Node],
    owned: &[(usize, String)],
    room: RoomType,
    mut hp: i64,
    mut max_hp: i64,
) -> Result<(i64, i64), PostFightRefusal> {
    let heal = |hp: i64, max_hp: i64, amount: i64| (hp + amount).min(max_hp);
    let unmodeled = |id: &str, reason| PostFightRefusal::Unmodeled {
        owner: id.to_string(),
        reason,
    };

    // `Hook.AfterCombatEnd`.
    for (index, id) in owned {
        let relic = &mut relics[*index];
        match id.as_str() {
            "RELIC.CHOSEN_CHEESE" => {
                max_hp += 1;
                hp = heal(hp, max_hp, 1);
            }
            "RELIC.PUMPKIN_CANDLE" => {
                let kindle = property_int(relic, "KindleCount").ok_or_else(|| {
                    PostFightRefusal::PropertyRowAbsent {
                        relic: id.clone(),
                        property: "KindleCount".into(),
                    }
                })?;
                set_property(relic, "KindleCount", Value::from((kindle - 1).max(0)));
            }
            "RELIC.JOSS_PAPER" => remove_property(relic, "EtherealCount"),
            "RELIC.TOY_BOX" => {
                let seen = property_int(relic, "CombatsSeen").unwrap_or(0);
                if seen < TOY_BOX_COMBATS * TOY_BOX_RELICS {
                    if (seen + 1) % TOY_BOX_COMBATS == 0 {
                        return Err(unmodeled(
                            id,
                            "Toy Box melts a wax relic at this combat's end",
                        ));
                    }
                    set_property(relic, "CombatsSeen", Value::from(seen + 1));
                }
            }
            "RELIC.FISHING_ROD" if room == RoomType::Monster => {
                let seen = property_int(relic, "CombatsSeen").unwrap_or(0) + 1;
                if seen % FISHING_ROD_COMBATS == 0 {
                    return Err(unmodeled(
                        id,
                        "Fishing Rod upgrades a deck card at this combat's end",
                    ));
                }
                set_property(relic, "CombatsSeen", Value::from(seen));
            }
            "RELIC.WONGOS_MYSTERY_TICKET" => {
                let finished = property_int(relic, "CombatsFinished").unwrap_or(0);
                set_property(relic, "CombatsFinished", Value::from(finished + 1));
            }
            _ => {}
        }
    }

    // `AfterCombatVictoryEarly`.
    for (_, id) in owned {
        if id == "RELIC.MEAT_ON_THE_BONE" && hp <= max_hp * MEAT_THRESHOLD_PERCENT / 100 {
            hp = heal(hp, max_hp, MEAT_ON_THE_BONE_HEAL);
        }
    }

    // `AfterCombatVictory`.
    for (index, id) in owned {
        match id.as_str() {
            "RELIC.BURNING_BLOOD" => hp = heal(hp, max_hp, BURNING_BLOOD_HEAL),
            "RELIC.BLACK_BLOOD" => hp = heal(hp, max_hp, BLACK_BLOOD_HEAL),
            "RELIC.SWORD_OF_STONE" if room == RoomType::Elite => {
                let relic = &mut relics[*index];
                let defeated = property_int(relic, "ElitesDefeated").unwrap_or(0) + 1;
                if defeated >= SWORD_OF_STONE_ELITES {
                    return Err(unmodeled(
                        id,
                        "Sword of Stone becomes Sword of Jade at this combat's end",
                    ));
                }
                set_property(relic, "ElitesDefeated", Value::from(defeated));
            }
            "RELIC.WAR_HAMMER" if room == RoomType::Elite => {
                return Err(unmodeled(
                    id,
                    "War Hammer upgrades deck cards after an elite",
                ));
            }
            _ => {}
        }
    }
    Ok((hp, max_hp))
}

/// `ToyBox::get_CanonicalVars` (RVA `0x9cf40`): `Relics` 5, `Combats` 3.
const TOY_BOX_RELICS: i64 = 5;
const TOY_BOX_COMBATS: i64 = 3;
/// `FishingRod::get_CanonicalVars` (RVA `0x93a33`): `Combats` 3.
const FISHING_ROD_COMBATS: i64 = 3;
/// `SwordOfStone::get_CanonicalVars` (RVA `0x9c335`): `Elites` 5.
const SWORD_OF_STONE_ELITES: i64 = 5;
/// `MeatOnTheBone::get_CanonicalVars` (RVA `0x96aaa`): `HpThreshold` 50 and
/// `HealVar(12)`. `MaxHp * 0.5m` cast to `int` truncates, which is
/// `MaxHp * 50 / 100` for a non-negative `MaxHp`.
const MEAT_THRESHOLD_PERCENT: i64 = 50;
const MEAT_ON_THE_BONE_HEAL: i64 = 12;
/// `BurningBlood::get_CanonicalVars` (RVA `0x91a16`): `HealVar(6)`.
const BURNING_BLOOD_HEAL: i64 = 6;
/// `BlackBlood::get_CanonicalVars` (RVA `0x90c56`): `HealVar(12)`.
const BLACK_BLOOD_HEAL: i64 = 12;

// --- property rows ----------------------------------------------------------

fn property_rows<'a>(relic: &'a Node, group: &str) -> &'a [Node] {
    relic
        .get("props")
        .and_then(|props| props.get(group))
        .and_then(Node::as_array)
        .map_or(&[][..], Vec::as_slice)
}

fn group_of(value: &Value) -> &'static str {
    if value.is_boolean() { "bools" } else { "ints" }
}

fn property_int(relic: &Node, name: &str) -> Option<i64> {
    property_rows(relic, "ints")
        .iter()
        .find(|row| row.get("name").and_then(Node::as_str) == Some(name))
        .and_then(|row| row.get("value"))
        .and_then(Node::as_i64)
}

/// Set `name`'s value in place, or append a row (creating the group and the
/// `props` object as needed). Joss Paper's `CardsExhausted` is
/// `SaveIfNotTypeDefault`, so its zero removes the row instead.
fn set_property(relic: &mut Node, name: &str, value: Value) {
    if name == "CardsExhausted" && value.as_i64() == Some(0) {
        remove_property(relic, name);
        return;
    }
    let group = group_of(&value);
    if relic.get("props").is_none() {
        relic.set("props", Node::Object(Vec::new()));
    }
    let props = relic.get_mut("props").expect("props was just ensured");
    if props.get(group).is_none() {
        props.set(group, Node::Array(Vec::new()));
    }
    let rows = props
        .get_mut(group)
        .and_then(Node::as_array_mut)
        .expect("the group was just ensured");
    if let Some(row) = rows
        .iter_mut()
        .find(|row| row.get("name").and_then(Node::as_str) == Some(name))
    {
        row.set("value", Node::Scalar(value));
    } else {
        rows.push(Node::Object(vec![
            ("name".into(), Node::Scalar(Value::from(name))),
            ("value".into(), Node::Scalar(value)),
        ]));
    }
}

/// Remove `name`'s row; an emptied group goes, and an emptied `props` too,
/// as the serializer omits them (`entry::relics`' Joss Paper adapter).
fn remove_property(relic: &mut Node, name: &str) {
    let Some(Node::Object(props)) = relic.get_mut("props") else {
        return;
    };
    for (_, rows) in props.iter_mut() {
        if let Node::Array(rows) = rows {
            rows.retain(|row| row.get("name").and_then(Node::as_str) != Some(name));
        }
    }
    props.retain(|(_, rows)| !matches!(rows, Node::Array(rows) if rows.is_empty()));
    if props.is_empty() {
        relic.remove("props");
    }
}

// --- the order-preserving tree ----------------------------------------------

/// A JSON value whose objects keep their keys' file order.
///
/// `serde_json::Map` sorts (this crate does not enable `preserve_order`, and
/// the canonical digest depends on that), so a save routed through
/// [`Value`] would come back reordered. Scalars are [`Value`]s, so numbers
/// keep their exact text under `arbitrary_precision`.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Object(Vec<(String, Node)>),
    Array(Vec<Node>),
    Scalar(Value),
}

/// `serde_json`'s private key for an `arbitrary_precision` number.
const NUMBER_TOKEN: &str = "$serde_json::private::Number";

impl Node {
    fn int(value: i64) -> Self {
        Self::Scalar(Value::from(value))
    }

    fn get(&self, key: &str) -> Option<&Node> {
        match self {
            Self::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn get_mut(&mut self, key: &str) -> Option<&mut Node> {
        match self {
            Self::Object(entries) => entries.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Replace `key`'s value in place, or append it.
    fn set(&mut self, key: &str, value: Node) {
        if let Self::Object(entries) = self {
            match entries.iter_mut().find(|(k, _)| k == key) {
                Some((_, slot)) => *slot = value,
                None => entries.push((key.to_string(), value)),
            }
        }
    }

    fn remove(&mut self, key: &str) {
        if let Self::Object(entries) = self {
            entries.retain(|(k, _)| k != key);
        }
    }

    fn as_array(&self) -> Option<&Vec<Node>> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    fn as_array_mut(&mut self) -> Option<&mut Vec<Node>> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Scalar(Value::String(text)) => Some(text),
            _ => None,
        }
    }

    fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Scalar(value) => value.as_i64(),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Scalar(Value::Bool(flag)) => Some(*flag),
            _ => None,
        }
    }
}

impl Serialize for Node {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Object(entries) => {
                let mut map = serializer.serialize_map(Some(entries.len()))?;
                for (key, value) in entries {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
            Self::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Self::Scalar(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(NodeVisitor)
    }
}

struct NodeVisitor;

impl<'de> Visitor<'de> for NodeVisitor {
    type Value = Node;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Node, E> {
        Ok(Node::Scalar(Value::Bool(value)))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Node, E> {
        Ok(Node::Scalar(Value::from(value)))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Node, E> {
        Ok(Node::Scalar(Value::from(value)))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Node, E> {
        Ok(Node::Scalar(Value::from(value)))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Node, E> {
        Ok(Node::Scalar(Value::from(value)))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Node, E> {
        Ok(Node::Scalar(Value::String(value)))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Node, E> {
        Ok(Node::Scalar(Value::Null))
    }

    fn visit_none<E: de::Error>(self) -> Result<Node, E> {
        Ok(Node::Scalar(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Node::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        let mut entries = Vec::new();
        while let Some(key) = map.next_key::<String>()? {
            if key == NUMBER_TOKEN && entries.is_empty() {
                let text: String = map.next_value()?;
                let number = text.parse().map_err(de::Error::custom)?;
                return Ok(Node::Scalar(Value::Number(number)));
            }
            entries.push((key, map.next_value()?));
        }
        Ok(Node::Object(entries))
    }
}

#[cfg(test)]
#[path = "post_fight_tests.rs"]
mod tests;

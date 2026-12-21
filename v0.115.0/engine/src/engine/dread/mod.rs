//! The Dread run mode's Dominion bodies (#4285).
//!
//! [`crate::dread`] carries the IL read of `DreadRunModel` and the twelve
//! `DominionModel`s: which Dominion a fight has, where it sits among the
//! hook listeners, and each body's citation. This module runs them. The
//! opening calls the three fire points
//! ([`after_room_entered`], [`before_combat_start`]) and the engine calls
//! the rest where the hook is raised.
//!
//! The work is split by what a Dominion acts on, one file each:
//!
//! * [`player`]: the four Dominions that put a power on the player
//!   (Aeonglass, Insatiable, Lagavulin Matriarch, Queen), those powers'
//!   own hooks, and the Kin's Weak and Frail;
//! * [`enemy`]: the five that put a power on every enemy (Ceremonial Beast,
//!   Kaiser Crab, Test Subject, Vantom, Waterfall Giant), at room entry and
//!   for an enemy added later, and `ExplosivePower`'s death body;
//! * [`cards`]: the two that act on cards (Soul Fysh's Beckon, Knowledge
//!   Demon's Sloth-or-Amnesia choice).
//!
//! A Dominion body that is not modeled refuses by name
//! ([`EngineRefusal::DreadNotModeled`]); none approximates.

pub(crate) mod cards;
pub(crate) mod enemy;
pub(crate) mod player;

use super::{EngineRefusal, Event};
use crate::catalog::Catalog;
use crate::dread::Dominion;
use crate::hot::HotState;
use crate::ids::PowerId;

/// What the Dominion's room-entry bodies read from the room.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct DominionRoom {
    /// `room.Encounter.RoomType == RoomType.Elite` (2).
    pub is_elite: bool,
    /// `room.Encounter.IsWeak`, which the Waterfall Giant Dominion's
    /// `GetExplosiveAmount` reads.
    pub is_weak: bool,
    /// `room.Encounter.MonstersWithSlots.Count`: the generated roster's
    /// size, which `GetExplosiveAmount` reads.
    pub monsters_with_slots: usize,
}

/// `DominionModel::AfterRoomEntered` and its overrides: the last
/// `AfterRoomEntered` listener (`RunState/<IterateHookListeners>d__126::
/// MoveNext` RVA `0x34c1d4` yields the run's Dominion at IL_0183-IL_018c,
/// after the relics, potions, modifiers, badge models and run models).
///
/// The base body (RVA `0xe2cf4`) records the combat's players and calls
/// `AfterEnemiesEnteredCombat(room.Enemies)` (IL_001c-IL_003a); the
/// Aeonglass, Insatiable, Kin, Lagavulin Matriarch, Queen and Waterfall
/// Giant overrides replace it without calling it, and Vantom's calls it
/// first (`VantomDominion::<>n__0` RVA `0xe3523`).
pub(crate) fn after_room_entered(
    catalog: &Catalog,
    state: &mut HotState,
    room: DominionRoom,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    let Some(dominion) = state.fanouts.dominion() else {
        return Ok(());
    };
    if state.history.over {
        return Ok(());
    }
    match dominion {
        Dominion::Aeonglass
        | Dominion::Insatiable
        | Dominion::Kin
        | Dominion::LagavulinMatriarch
        | Dominion::Queen => player::after_room_entered(catalog, state, dominion, events),
        Dominion::CeremonialBeast
        | Dominion::KaiserCrab
        | Dominion::TestSubject
        | Dominion::Vantom
        | Dominion::WaterfallGiant => {
            enemy::after_room_entered(catalog, state, dominion, room, events)
        }
        // The base body only: it records the players for
        // `BeforeCombatStart` and calls the base, empty
        // `AfterEnemiesEnteredCombat` (RVA `0xe2d97`).
        Dominion::KnowledgeDemon | Dominion::SoulFysh => Ok(()),
    }
}

/// `DominionModel::BeforeCombatStart` (`<BeforeCombatStart>d__14::MoveNext`
/// RVA `0x3ce9b0`): when the base `AfterRoomEntered` recorded the combat's
/// players, clear the record and call `AfterPlayersEnteredCombat` with them
/// (IL_001d-IL_0040). Only `SoulFyshDominion` overrides that
/// (RVA `0xe33c8`); the base (`0xe2d9e`) completes.
///
/// The last listener of `BeforeCombatStart`'s first walk, behind every relic.
/// `Hook/<BeforeCombatStart>d__21::MoveNext` (RVA `0x427fac`) walks
/// `IRunState.IterateHookListeners(combatState)`, which with a combat state
/// yields the deck cards and then the combat state's own listeners, the
/// Dominion last ([`cards::soul_fysh_after_players_entered`] carries the
/// offsets).
pub(crate) fn before_combat_start(
    catalog: &Catalog,
    state: &mut HotState,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    if state.history.over {
        return Ok(());
    }
    match state.fanouts.dominion() {
        Some(Dominion::SoulFysh) => cards::soul_fysh_after_players_entered(catalog, state, events),
        _ => Ok(()),
    }
}

/// The Dominion's `BeforeHandDraw`: the last listener of the pass, behind
/// the owner's powers and relics (`Hook/<BeforeHandDraw>d__39::MoveNext` RVA
/// `0x428874` walks `IterateCombatHookListeners`, IL_001e-IL_0029, and
/// `CombatState/<IterateHookListeners>d__74::MoveNext` RVA `0x455184` yields
/// the Dominion last, IL_029a-IL_02a8). Only `KnowledgeDemonDominion`
/// overrides it (RVA `0xe324c`); `AbstractModel::BeforeHandDraw` (`0x7fa3a`)
/// completes.
///
/// Returns whether the body parked a player choice, which stops
/// `SetupPlayerTurn` until it is answered
/// ([`cards::knowledge_demon_before_hand_draw`]). `pass_started_live` is
/// whether the combat was live when the pass reached its first listener.
pub(crate) fn before_hand_draw(
    state: &mut HotState,
    pass_started_live: bool,
) -> Result<bool, EngineRefusal> {
    match state.fanouts.dominion() {
        Some(Dominion::KnowledgeDemon) => {
            cards::knowledge_demon_before_hand_draw(state, pass_started_live)
        }
        _ => Ok(false),
    }
}

/// Whether a state's Dread fields agree with each other, for admission.
///
/// * A Dominion exists only in a Dread run: `RunState.Dominions` is filled
///   by `DreadRunModel` alone.
/// * The amount is what the room-entry body recorded for a later-added
///   enemy ([`enemy::after_room_entered`]): the Vantom Dominion's Slippery
///   (1, or 2 in an Elite room), the Waterfall Giant Dominion's
///   `GetExplosiveAmount` (3, 4, 5 or 7), and nothing under any other.
/// * Each player Dominion power is applied by its own Dominion only
///   ([`player`]).
pub(crate) fn fields_are_coherent(state: &HotState) -> bool {
    let dominion = state.fanouts.dominion();
    if dominion.is_some() && !state.fanouts.dread() {
        return false;
    }
    let amount = state.fanouts.dominion_amount();
    let amount_is_valid = match dominion {
        Some(Dominion::Vantom) => {
            (crate::dread::VANTOM_SLIPPERY..=crate::dread::VANTOM_SLIPPERY_ELITE).contains(&amount)
        }
        Some(Dominion::WaterfallGiant) => matches!(amount, 3 | 4 | 5 | 7),
        _ => amount == 0,
    };
    amount_is_valid
        && [
            (PowerId::AeonglassDominion, Dominion::Aeonglass),
            (PowerId::InsatiableDominion, Dominion::Insatiable),
            (
                PowerId::LagavulinMatriarchDominion,
                Dominion::LagavulinMatriarch,
            ),
            (PowerId::YouAreMine, Dominion::Queen),
        ]
        .into_iter()
        .all(|(power, owner)| state.powers.get(power).is_none() || dominion == Some(owner))
}

/// `DominionModel::AfterCreatureAddedToCombat` (RVA `0xe2d34`) and Vantom's
/// override: a creature not on `CombatSide.Player` (1, IL_0001-IL_0008)
/// reaches `AfterEnemiesEnteredCombat([creature])` (IL_0010-IL_0017).
///
/// `Hook/<AfterCreatureAddedToCombat>` walks `ICombatState.
/// IterateHookListeners`, where the Dominion is the last listener
/// (`CombatState/<IterateHookListeners>d__74::MoveNext` RVA `0x455184`
/// IL_029a-IL_02a8), so this runs after every relic and modifier row of
/// `monsters::fur_coat_after_opponent_added`, which is where it is called.
pub(crate) fn after_opponent_added(
    state: &mut HotState,
    monster_uid: u32,
) -> Result<(), EngineRefusal> {
    let Some(dominion) = state.fanouts.dominion() else {
        return Ok(());
    };
    if state.history.over {
        return Ok(());
    }
    match dominion {
        Dominion::CeremonialBeast
        | Dominion::KaiserCrab
        | Dominion::TestSubject
        | Dominion::Vantom
        | Dominion::WaterfallGiant => enemy::after_opponent_added(state, dominion, monster_uid),
        _ => Ok(()),
    }
}

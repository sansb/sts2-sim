//! The arrow hooks' listeners: `Hook.AfterArrowShot`, `Hook.AfterArrowImpaled`
//! and `Hook.AfterArrowDislodged` (v0.113.0, #4181).
//!
//! Authority: v0.113.0 `sts2.dll`, SHA-256
//! `d009478a54a9b7c2396924a89618c50f9dcbf1503ee3fdb1e8d4aeee3bd66f24`.
//!
//! # The hooks
//!
//! `Hook/<AfterArrowShot>d__4` (`0x420b58`), `<AfterArrowImpaled>d__3` and
//! `<AfterArrowDislodged>d__2` (`0x4208a0`) are the plain listener walk: one
//! `Hook::IterateCombatHookListeners` snapshot (IL_0018-IL_0027), each model's
//! override awaited in turn (IL_0035-IL_0064). The snapshot
//! (`Hook/<IterateCombatHookListeners>d__0` `0x429248`) yields nothing when
//! `CombatManager::get_ShouldSkipCombatEffect` (`0x14f07f`: `IsOverOrEnding
//! && !IsStarting`) holds at its start (IL_0028-IL_0032), so each hook call
//! is gated once, at its start, on the IsEnding projection
//! ([`super::damage::damage_combat_is_ending`]); a listener that ends the
//! combat does not stop the later listeners of the same call.
//!
//! The snapshot is `CombatState/<IterateHookListeners>d__74::MoveNext`
//! (`0x454dd4`): per creature, allies before enemies, its `Powers`
//! (IL_0092-IL_0097), then for an active player its relics
//! (IL_00bd-IL_00ef), potions, orbs and the cards of
//! `PlayerCombatState::get_AllPiles` (IL_0163-IL_019b: Hand, Draw, Discard,
//! Exhaust, Play). So a hook runs the player's power listeners, then relic
//! listeners, then card listeners.
//!
//! The overrides in the assembly (every `AfterArrowShot`,
//! `AfterArrowImpaled` and `AfterArrowDislodged` method):
//!
//! * shot: `QuietusPower` `0xb033e`, `CoveringFirePower` `0xa9a9c`,
//!   `WhistlingArrows` `0x103300` (v0.113.0). v0.114.0 (`dump_il.py --method
//!   AfterArrowShot`): `CoveringFirePower` `0xaa3b4` and `WhistlingArrows`
//!   `0x103d48` only; Quietus' override is gone. Neither left can kill, so a
//!   target dead at `ImpaleTarget`'s entry stays unreachable solo (the
//!   damage pipeline's "arrow target died in AfterArrowShot" refusal);
//!   impaled (`ExplosiveArrowsPower` `0xabdd4`) and dislodged (`Twine`
//!   `0xa5eb4`, `YahPower` `0xb65b8`, `EpicRetrieval` `0xee3e4`) keep the same
//!   listeners;
//! * impaled: `ExplosiveArrowsPower` `0xab4bc`;
//! * dislodged: `YahPower` `0xb5d40`, `Twine` `0xa559c`, `EpicRetrieval`
//!   `0xed924`.
//!
//! # Where the listeners run
//!
//! [`crate::engine::arrows::ArrowState`]'s commands return the hook events
//! they fire, in order; the caller runs this module's listeners for them
//! right after the command. That is the native point for `AfterArrowShot`
//! (the last thing `TryShootArrow` does) and `AfterArrowImpaled`
//! (`ArrowState::impale_attach` stops at it; `impale_settle` runs after).
//! A dislodge's `AfterArrowDislodged` natively runs between that arrow's
//! removal and its retrieval, and `ImpaledPower`'s death walk dislodges
//! several arrows in a row. Running each dislodge's listeners after the
//! whole command is the same thing: the three listeners read and write no
//! arrow state (Yah and Epic Retrieval gain Energy, Twine gains Block), the
//! arrow command reads nothing they write, and each event's hook is still
//! gated on its own IsEnding reading, which no arrow write moves. A nested
//! command a listener causes (Twine's Block reaching Juggernaut, whose kill
//! dislodges another creature's arrows) runs in full inside that listener,
//! as native.

use crate::catalog::Catalog;
use crate::engine::arrows::ArrowEvent;
use crate::engine::{EngineRefusal, Event};
use crate::hot::{HotState, PileId};
use crate::ids::{CardId, PowerId, RelicId};
use crate::powers::SlotWire;

/// Who `ArrowCmd.DislodgeArrow` names as `source` (the `CardModel` its
/// listeners see).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DislodgeSource {
    /// A known source: the card's uid, or `None` for a null source.
    Known(Option<u32>),
    /// `ImpaledPower/<AfterDeath>d__25` (`0x37e7c0` IL_0051) forwards the
    /// `source` of `Hook.AfterDeath`, the kill's source, and this death walk
    /// does not know it: the death is not a damage result recorded with a
    /// physical card source (`damage::KillCardSource`, Fool 4c) nor one whose
    /// command is known to name none (`damage::NullCardSourceDamage`, the
    /// player's Thorns, #4288).
    DeathSource,
}

/// `PlayerCmd.GainEnergy(amount, player)`: no gain for a non-positive
/// amount, while the combat is ending, or under `NoEnergyGainPower` (the
/// `energy` step's body; `steps::fool_shared::gain_energy`).
fn gain_energy(state: &mut HotState, amount: i32) -> Result<(), EngineRefusal> {
    let amount: i16 = amount
        .try_into()
        .map_err(|_| EngineRefusal::CounterOverflow("arrow listener energy"))?;
    if amount <= 0
        || super::damage::damage_combat_is_ending(state)
        || state.fanouts.no_energy_gain()
    {
        return Ok(());
    }
    state.energy = state
        .energy
        .checked_add(amount)
        .ok_or(EngineRefusal::CounterOverflow("arrow listener energy"))?;
    Ok(())
}

/// `Hook.AfterArrowShot` for the slot `TryShootArrow` just shot, with a card
/// source (every modeled shot is a card's `ShootArrowAtTarget`).
///
/// v0.114.0 removes `QuietusPower::AfterArrowShot` (v0.113.x `0xb033e`, which
/// set `arrow.DestroyAfterImpaled`): the v0.114.0 `QuietusPower` dump has only
/// `BeforeAttack` (`0xb0ad8`), `ModifyDamageMultiplicative` (`0xb0b7c`),
/// `AfterAttack` (`<AfterAttack>d__8` `0x387d44`) and `AfterSideTurnEnd`
/// (`<AfterSideTurnEnd>d__9` `0x387e20`), and `ArrowSlot.DestroyAfterImpaled`
/// no longer exists. A Quietus-boosted arrow impales and stays like any
/// other. The listeners left:
///
/// * `CoveringFirePower/<AfterArrowShot>d__6` (`0x37843c`): for the owner's
///   own shot (IL_001d-IL_002e) with a non-null source (IL_0035-IL_003b), a
///   cosmetic `Flash`, then `CreatureCmd.GainBlock(teammate, Amount, 4)` for
///   every teammate `<AfterArrowShot>b__6_0` (`0xa9af8`) keeps: alive, a
///   player, and not the owner (IL_0014-IL_002a). Solo that set is empty.
/// * `WhistlingArrows/<AfterArrowShot>d__8` (`0x41ba00`): for the owner's
///   shot (IL_001d-IL_0029) of a non-null arrow (IL_0030-IL_0036), a copy in
///   the Discard pile (`get_Pile().get_Type() == 3`, IL_003d-IL_0049) is
///   moved by `CardPileCmd.Add(this, Hand, Bottom, null, false)`
///   (IL_004d-IL_0052) ([`super::cards::add_live_card_to_hand_bottom`]: a
///   full Hand sends it back to Discard's end). The walk takes the copies in
///   `AllPiles` order; only Discard copies act, and no move here puts a card
///   into Discard ahead of a copy still to come, so the copies in Discard at
///   the hook's start, in order, are exactly the ones that move.
pub(crate) fn after_arrow_shot(
    state: &mut HotState,
    catalog: &Catalog,
    slot: u8,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    let _ = slot;
    if super::damage::damage_combat_is_ending(state) {
        return Ok(());
    }
    let whistling = state
        .piles
        .get(PileId::Discard)
        .as_slice()
        .iter()
        .filter(|card| {
            catalog
                .spec(card.atom)
                .is_some_and(|spec| spec.identity.id == CardId::WhistlingArrows)
        })
        .map(|card| card.uid)
        .collect::<Vec<_>>();
    for uid in whistling {
        let in_discard = state
            .piles
            .get(PileId::Discard)
            .as_slice()
            .iter()
            .any(|card| card.uid == uid);
        // `CardPileCmd/<Add>d__10::MoveNext` returns before any move on an
        // ending combat.
        if !in_discard || super::damage::damage_combat_is_ending(state) {
            continue;
        }
        super::cards::add_live_card_to_hand_bottom(state, catalog, uid, events)?;
    }
    Ok(())
}

/// `Hook.AfterArrowImpaled` (`ImpaleTarget` IL_0214-IL_0232).
///
/// `ExplosiveArrowsPower/<AfterArrowImpaled>d__6` (`0x37ae8c`): when the
/// impaling instance's first arrow (`ImpaledPower::get_Arrows`
/// `FirstOrDefault`, IL_0020-IL_002b; never null, `AddArrow` just ran) is
/// the owner's (IL_0037-IL_0047), a cosmetic `Flash` and smoke vfx, then
/// ONE `CreatureCmd.Damage(context, HittableEnemies, Amount, ValueProp 4,
/// Owner)` (IL_00a2-IL_00c4): Smokestack's batch shape
/// ([`super::damage::damage_monsters_after_catalog_auth`]), which a death in
/// it reaches `ImpaledPower.AfterDeath` through.
pub(crate) fn after_arrow_impaled(
    state: &mut HotState,
    catalog: &Catalog,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    if super::damage::damage_combat_is_ending(state) {
        return Ok(());
    }
    let amount = state.powers.value(PowerId::ExplosiveArrows);
    if amount <= 0 {
        return Ok(());
    }
    let targets = super::damage::alive_targets(state);
    super::damage::damage_monsters_after_catalog_auth(
        state,
        catalog,
        &targets,
        crate::decimal::DotNetDecimal::from_i64(i64::from(amount)),
        true,
        events,
    )
}

/// Twine's Block (`Twine::get_CanonicalVars` `0xa5586`: `BlockVar(4,
/// ValueProp 4)`, IL_0001-IL_0008).
const TWINE_BLOCK: i64 = 4;

/// `Hook.AfterArrowDislodged` for every `Dislodged` event of one arrow
/// command, in order.
///
/// * `YahPower/<AfterArrowDislodged>d__8` (`0x38eb44`): for the owner's
///   arrow (IL_0021-IL_0036) while `Data.triggeredThisTurn` is false
///   (IL_003e-IL_004a), set it (IL_0052-IL_0053), a cosmetic `Flash`, then
///   `PlayerCmd.GainEnergy(Amount, owner)` (IL_005f-IL_0074).
/// * `Twine/<AfterArrowDislodged>d__6` (`0x372bd4`): for the owner's arrow
///   (IL_001e-IL_002e), a cosmetic `Flash`, then `CreatureCmd.GainBlock(
///   owner, Block, null, false)` (IL_003c-IL_0053), Block 4 props 4: one
///   flat unpowered relic Block ([`super::orbs::gain_flat_decimal_block`]).
/// * `EpicRetrieval/<AfterArrowDislodged>d__8` (`0x3e6a60`): when the
///   instance's `Applier` is the owner's creature (IL_001e-IL_0033; null for
///   an instance `PowerCmd.Apply` never added, see
///   [`ArrowEvent::Dislodged`]) and the dislodge's `source` is this very
///   card (IL_003a-IL_0041), `PlayerCmd.GainEnergy(Energy.BaseValue,
///   owner)` (IL_0048-IL_005e). Energy 3 / 4 (`get_CanonicalVars`
///   `0xed8a7` IL_0018-IL_001a, `OnUpgrade` `0xed978` +1). The source card
///   is a listener only while it is in a pile (Play, while it attacks).
///
/// Order: the player's powers, then relics, then cards (module docs).
pub(crate) fn after_arrows_dislodged(
    state: &mut HotState,
    catalog: Option<&Catalog>,
    arrow_events: &[ArrowEvent],
    source: DislodgeSource,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    for event in arrow_events {
        let ArrowEvent::Dislodged { applied, .. } = *event else {
            continue;
        };
        if super::damage::damage_combat_is_ending(state) {
            continue;
        }
        let yah = state.powers.value(PowerId::Yah);
        if yah > 0
            && !state
                .fanouts
                .fool_arrows()
                .is_some_and(|arrows| arrows.yah_triggered_this_turn)
        {
            state
                .fanouts
                .mutate_fool_arrows(|arrows| arrows.yah_triggered_this_turn = true)
                .ok_or(EngineRefusal::MalformedArgs("Yah without arrows"))?;
            gain_energy(state, yah)?;
        }
        let Some(catalog) = catalog else {
            return Err(EngineRefusal::PowerOrderNotModeled(
                "AfterArrowDislodged relic and card listeners without a catalog",
            ));
        };
        if catalog.hooks().owns(RelicId::RelicTwine) {
            super::orbs::gain_flat_decimal_block(
                state,
                catalog,
                crate::decimal::DotNetDecimal::from_i64(TWINE_BLOCK),
                events,
            )?;
            crate::coverage::record_relic(RelicId::RelicTwine);
        }
        if !applied {
            continue;
        }
        match source {
            DislodgeSource::Known(Some(uid)) => {
                let Some((pile, index)) = super::play::unique_live_card_location(state, uid)?
                else {
                    continue;
                };
                let card = state.piles.get(pile).as_slice()[index];
                let spec = catalog
                    .spec(card.atom)
                    .ok_or(EngineRefusal::UnknownAtom(card.atom))?;
                if spec.identity.id == CardId::EpicRetrieval {
                    let energy = match spec.identity.upgrade {
                        0 => 3,
                        1 => 4,
                        _ => {
                            return Err(EngineRefusal::MalformedArgs(
                                "Epic Retrieval upgrade level",
                            ));
                        }
                    };
                    gain_energy(state, energy)?;
                }
            }
            DislodgeSource::Known(None) => {}
            DislodgeSource::DeathSource => {
                if PileId::ALL.into_iter().any(|pile| {
                    state.piles.get(pile).as_slice().iter().any(|card| {
                        catalog
                            .spec(card.atom)
                            .is_some_and(|spec| spec.identity.id == CardId::EpicRetrieval)
                    })
                }) {
                    return Err(EngineRefusal::PowerOrderNotModeled(
                        "Epic Retrieval AfterArrowDislodged from a death: the kill's source is not carried",
                    ));
                }
            }
        }
    }
    Ok(())
}

/// `YahPower::BeforeSideTurnStart` (`0xb5d8b`): on the owner's side
/// (`participants.Contains(Owner)`, IL_0001-IL_000d), `triggeredThisTurn =
/// false` (IL_0016-IL_001c). A player power listener of the player-side
/// walk; it commutes with every other one (nothing else reads the flag).
pub(crate) fn yah_before_side_turn_start(state: &mut HotState) {
    if state
        .fanouts
        .fool_arrows()
        .is_some_and(|arrows| arrows.yah_triggered_this_turn)
    {
        state
            .fanouts
            .mutate_fool_arrows(|arrows| arrows.yah_triggered_this_turn = false);
    }
}

thread_local! {
    /// `QuietusPower.Data.commandToModify`: the card uid of the bound arrow
    /// `AttackCommand` while it runs (see [`QuietusCommand`]).
    static QUIETUS_BOUND_COMMAND: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

/// `QuietusPower`'s hold on one powered player arrow `AttackCommand`.
///
/// * `QuietusPower::BeforeAttack` (`0xb0374`) binds the command when its
///   `Attacker` is the owner (IL_000c-IL_0018), it is a powered attack
///   (IL_0020-IL_002b) carrying `ValueProp` 32, `FromArrow`
///   (IL_0033-IL_004a), no command is bound yet (IL_0052-IL_005f) and its
///   `ModelSource` is a card (IL_0067-IL_007a) (IL_0095-IL_0097).
/// * `ModifyDamageMultiplicative` (`0xb0418`) answers `Amount`
///   (IL_006c-IL_0072) for an owner-dealt (IL_000c-IL_0014) powered
///   (IL_001c-IL_0022) arrow (IL_002a-IL_003c) hit whose card source is the
///   bound command's `ModelSource` (IL_0044-IL_0064); One otherwise.
/// * `<AfterAttack>d__9` (`0x383c58`) removes the power when the finished
///   command is the bound one (IL_001e-IL_0035, `PowerCmd.Remove`).
/// * `<AfterSideTurnEnd>d__10` (`0x383d34`) removes it at the end of the
///   owner's side (IL_001e-IL_0033); see [`quietus_after_side_turn_end`].
///
/// Every modeled arrow attack is a card's `ShootArrowAtTarget`, so the
/// binding is the shooting card's uid; a nested arrow command (another card
/// shooting inside the bound one) finds it taken and neither binds nor
/// removes, and reads One unless it is the same card.
pub(crate) struct QuietusCommand {
    bound_here: bool,
}

impl QuietusCommand {
    pub(crate) fn before_attack(state: &HotState, source_uid: u32) -> Self {
        if state.powers.value(PowerId::Quietus) <= 0
            || QUIETUS_BOUND_COMMAND.with(std::cell::Cell::get).is_some()
        {
            return Self { bound_here: false };
        }
        QUIETUS_BOUND_COMMAND.with(|bound| bound.set(Some(source_uid)));
        Self { bound_here: true }
    }

    /// `AfterAttack` of the bound command, under `Hook.AfterAttack`'s gate
    /// (no listener while the combat is over or ending, or the player's
    /// hooks are off), as `AimCommand::after_attack`.
    pub(crate) fn after_attack(&self, state: &mut HotState, events: &mut Vec<Event>) {
        if self.bound_here
            && !super::damage::damage_combat_is_ending(state)
            && !state.fanouts.player_hooks_deactivated()
            && state.powers.value(PowerId::Quietus) != 0
        {
            state.powers.set(PowerId::Quietus, SlotWire::Int, 0);
            super::damage::note_power(events, super::Subject::Player, PowerId::Quietus, 0);
        }
    }
}

impl Drop for QuietusCommand {
    fn drop(&mut self) {
        if self.bound_here {
            QUIETUS_BOUND_COMMAND.with(|bound| bound.set(None));
        }
    }
}

/// Whether an arrow command currently holds `QuietusPower.Data
/// .commandToModify`.
pub(crate) fn quietus_bound() -> bool {
    QUIETUS_BOUND_COMMAND.with(std::cell::Cell::get).is_some()
}

/// The Quietus factor of one hit in the attack fold: `Amount` for a
/// player-dealt arrow hit of the bound card, else `None` (One).
pub(crate) fn quietus_multiplier(state: &HotState, source_uid: Option<u32>) -> Option<i32> {
    let bound = QUIETUS_BOUND_COMMAND.with(std::cell::Cell::get)?;
    let amount = state.powers.value(PowerId::Quietus);
    (amount != 0 && source_uid == Some(bound)).then_some(amount)
}

/// `QuietusPower/<AfterSideTurnEnd>d__10` (`0x383d34`): at the end of the
/// owner's side (`participants.Contains(Owner)`, IL_001e-IL_002e),
/// `PowerCmd.Remove` (IL_0033). Nothing reads Quietus between the start of
/// the player's `AfterSideTurnEnd` walk and the next player turn (its two
/// readers are an arrow attack's fold and `AfterArrowShot`, and no
/// side-end or enemy-turn listener shoots an arrow), so its place in that
/// walk is unobservable.
pub(crate) fn quietus_after_side_turn_end(state: &mut HotState, events: &mut Vec<Event>) {
    if state.powers.value(PowerId::Quietus) != 0 {
        state.powers.set(PowerId::Quietus, SlotWire::Int, 0);
        super::damage::note_power(events, super::Subject::Player, PowerId::Quietus, 0);
    }
}

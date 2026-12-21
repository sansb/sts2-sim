//! Dominions that act on the player (#4285): Aeonglass, Insatiable, Kin,
//! Lagavulin Matriarch and Queen, and the four powers they apply.
//!
//! All IL is the v0.113.1 assembly's (see [`crate::dread`]).
//!
//! # How the four powers reach the player
//!
//! Each room-entry body is one `PowerCmd.Apply<T>(players' creatures,
//! amount, null, null, false)`: a null applier and a null card. Read on
//! `PowerCmd/<Apply>d__2::MoveNext` (RVA `0x44b614`):
//!
//! * the command returns when `CombatManager.IsEnding` (IL_0039-IL_0043),
//!   when the amount is zero (IL_004a-IL_005a) or when the target cannot
//!   receive powers (IL_0061-IL_006c);
//! * `Hook::ModifyPowerAmountGiven` runs only for a non-null applier
//!   (IL_01d3-IL_01ec), so no given-side listener sees these;
//! * `Hook::ModifyPowerAmountReceived` (IL_0248) has three overrides in the
//!   assembly: `RuinedHelmet` (Strength only), `MockRevivePower` (a test
//!   mock) and `ArtifactPower`. All four powers are `PowerType.Debuff`
//!   (`get_Type` returns 2 at RVAs `0xa7e02`, `0xad997`, `0xae1d7`,
//!   `0xb5e42`), so a player-held Artifact would block each one. The engine
//!   admits no player Artifact (`admission::IMPLEMENTED_PLAYER_POWERS` does
//!   not list it, so a root holding one refuses), which is why the amount
//!   written here is the amount asked for;
//! * `SkipNextDurationTick` is set only on `CombatState.CurrentSide ==
//!   Enemy` (IL_0429-IL_045a). `CombatState::.ctor` (RVA `0x150904`) sets
//!   `CurrentSide` to Player (IL_0056-IL_0057) and only `SwitchSides` moves
//!   it, so every room-entry application happens on the player side;
//! * `Hook::AfterPowerAmountChanged` (IL_05ed) has no listener that answers
//!   a player-owned power with a null applier: `DebufferModel` (RVA
//!   `0x107118`) needs an applier (IL_001e-IL_0020), `PossessStrengthPower`
//!   and `PossessSpeedPower` (`0xb01e0`, `0xb0098`) need the applier to be
//!   their owner (IL_000c-IL_0014), `SleightOfFleshPower` (`<AfterPowerAmount
//!   Changed>d__6` RVA `0x3880e4`) needs an enemy-owned power
//!   (IL_0051-IL_0060), `ShroudPower` (`d__6` RVA `0x387780`
//!   IL_001d-IL_0029) and `ViciousPower` (`d__6` RVA `0x38e2ac`
//!   IL_0037-IL_0043) need the applier to be their owner, and
//!   `SandpitPower` (`d__13` RVA `0x3861a4` IL_002a-IL_0030),
//!   `SwordSagePower` (`0xb37d0` IL_000c-IL_0012), `VitalSparkPower`
//!   (`0xb5608` IL_000c-IL_000e) and the four `Temporary*Power`s (Strength
//!   `d__21` RVA `0x38c1d8` IL_003e-IL_0044) answer only a change to
//!   themselves. The three achievement models only unlock achievements.
//!
//! `PowerCmd/<Remove>d__8::MoveNext` (RVA `0x44c434`) is
//! `PowerModel.RemoveInternal` (IL_0030) and `AfterRemoved` (IL_00b4): it has
//! no ending gate and raises no hook.
//!
//! # Where each power sits among the player's powers
//!
//! The Dominion is the last `AfterRoomEntered` listener
//! ([`super::after_room_entered`]), and a hook runs a creature's powers in
//! the order they were attached. So a Dominion power runs before every power
//! a later hook attaches, and after any power a room-entry relic attached.
//! The engine runs each Dominion power's hook ahead of the other player
//! powers of that hook, and [`refuse_an_earlier_listener`] refuses the roots
//! where a power attached earlier shares the hook and the order could be
//! seen.

use super::super::cards::{
    after_null_card_generated, apply_physical_card_after_entered, mint_card,
};
use super::super::damage::{
    CombatSide, apply_player_duration_affliction, apply_signed_player_stat,
    damage_player_from_power_with_catalog, note_power,
};
use super::super::{EngineRefusal, Event, Subject};
use crate::catalog::{CardIdentity, Catalog};
use crate::dread::{Dominion, INSATIABLE_BASE_DAMAGE, KIN_DEBUFF, QUEEN_YOU_ARE_MINE};
use crate::hot::{AfterSideTurnEndPowerToken, HotState, PileId};
use crate::ids::{CardId, PowerId};
use crate::powers::SlotWire;

/// The amount `AeonglassDominion`, `InsatiableDominion` and
/// `LagavulinMatriarchDominion` apply: `Decimal.One` in each
/// `<AfterRoomEntered>` body (see [`Dominion`]).
pub(crate) const DOMINION_POWER_AMOUNT: i32 = 1;

/// The four powers a player-side Dominion applies.
pub(crate) const DOMINION_PLAYER_POWERS: [PowerId; 4] = [
    PowerId::AeonglassDominion,
    PowerId::InsatiableDominion,
    PowerId::LagavulinMatriarchDominion,
    PowerId::YouAreMine,
];

/// The one Wither identity: `Wither::get_MaxUpgradeLevel` (RVA `0x10371f`)
/// is zero.
pub(crate) const fn wither_identity() -> CardIdentity {
    CardIdentity {
        id: CardId::Wither,
        upgrade: 0,
        enchantment: None,
    }
}

/// Whether a turn boundary can reach one of this module's bodies, each of
/// which can refuse by name after earlier writes of the same boundary. The
/// turn-start and turn-end entries run the boundary on a copy when it holds.
pub(crate) fn turn_transaction_needed(state: &HotState) -> bool {
    DOMINION_PLAYER_POWERS
        .into_iter()
        .any(|power| state.powers.get(power).is_some())
}

/// The room-entry body of a player-side Dominion. See
/// [`super::after_room_entered`] for the position and
/// [`crate::dread::Dominion`] for each body's IL.
pub(crate) fn after_room_entered(
    _catalog: &Catalog,
    state: &mut HotState,
    dominion: Dominion,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    match dominion {
        // `KinDominion/<AfterRoomEntered>d__3::MoveNext` (RVA `0x3cf1d0`):
        // `Apply<WeakPower>(players' creatures, 2, null, null, false)`
        // (IL_0044-IL_0080), awaited, then the same for `FrailPower`
        // (IL_00e1-IL_011d). The combat is on the player side (module doc),
        // so neither takes the `SkipNextDurationTick` latch.
        Dominion::Kin => {
            apply_player_duration_affliction(
                state,
                PowerId::PlayerWeak,
                PowerId::PlayerWeakFresh,
                KIN_DEBUFF,
                CombatSide::Player,
                events,
            )?;
            apply_player_duration_affliction(
                state,
                PowerId::PlayerFrail,
                PowerId::PlayerFrailFresh,
                KIN_DEBUFF,
                CombatSide::Player,
                events,
            )
        }
        Dominion::Queen => attach(state, PowerId::YouAreMine, QUEEN_YOU_ARE_MINE, events),
        Dominion::LagavulinMatriarch => attach(
            state,
            PowerId::LagavulinMatriarchDominion,
            DOMINION_POWER_AMOUNT,
            events,
        ),
        Dominion::Insatiable => attach(
            state,
            PowerId::InsatiableDominion,
            DOMINION_POWER_AMOUNT,
            events,
        ),
        Dominion::Aeonglass => attach(
            state,
            PowerId::AeonglassDominion,
            DOMINION_POWER_AMOUNT,
            events,
        ),
        _ => Err(EngineRefusal::MalformedArgs("player-side Dominion")),
    }
}

/// One room-entry `PowerCmd.Apply` of a Dominion power to the player (module
/// doc). The caller has already returned on an ended combat, which is the
/// command's `IsEnding` gate.
fn attach(
    state: &mut HotState,
    power: PowerId,
    amount: i32,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    // `Creature::get_CanReceivePowers`, read at `<Apply>d__2` IL_0061: a dead
    // player takes no power. No opening reaches the room entry with one.
    if state.history.over || state.hp <= 0 {
        return Ok(());
    }
    // A combat has just been created, so the power has no instance to stack
    // onto (`FindExistingInstanceForStacking`, IL_00a3). A root that already
    // holds one did not come from a room entry.
    if state.powers.get(power).is_some() {
        return Err(EngineRefusal::DreadNotModeled(
            "Dominion power applied to a player that already holds it",
        ));
    }
    refuse_an_earlier_listener(state, power)?;
    state.powers.set(power, SlotWire::Int, amount);
    note_power(events, Subject::Player, power, amount);
    Ok(())
}

/// Refuse a room entry where a player power attached before the Dominion's
/// shares its hook and the two bodies' order could be seen (module doc).
///
/// * `YouAreMinePower` is an ordinary `AfterPlayerTurnStart` listener. The
///   engine's other powers of that pass are the recorded
///   `after_player_turn_start_order`; any of them already live would run
///   first natively.
/// * `AeonglassDominionPower` is a `BeforeHandDraw` listener. The engine's
///   others are the recorded `before_hand_draw_order`, the powers its
///   fallback walk names, and the Nightmare objects.
/// * `LagavulinMatriarchDominionPower` is an ordinary `AfterSideTurnEnd`
///   listener. Its body writes only the owner's Strength and Dexterity and
///   removes itself. `RetainHandPower` (Ringing Triangle's room-entry
///   power; `<AfterSideTurnEnd>d__5`) reads neither, so the two commute.
///   Any other recorded side-end object attached this early refuses.
/// * `InsatiableDominionPower`'s two hooks are checked where they run
///   ([`insatiable_after_side_turn_end_late`]).
fn refuse_an_earlier_listener(state: &HotState, power: PowerId) -> Result<(), EngineRefusal> {
    let earlier = match power {
        PowerId::YouAreMine => state
            .after_player_turn_start_order()
            .is_none_or(|order| !order.is_empty()),
        PowerId::AeonglassDominion => {
            !state.fanouts.before_hand_draw_order().is_empty()
                || !state.fanouts.nightmare_instances().is_empty()
                || [
                    PowerId::CallOfTheVoid,
                    PowerId::CreativeAi,
                    PowerId::Ennui,
                    PowerId::Foregone,
                    PowerId::HelloWorld,
                    PowerId::InfiniteBlades,
                    PowerId::MythicForm,
                    PowerId::SentryMode,
                    PowerId::SpectrumShift,
                ]
                .into_iter()
                .any(|peer| state.powers.value(peer) != 0)
        }
        PowerId::LagavulinMatriarchDominion => state
            .fanouts
            .after_side_turn_end_power_order()
            .iter()
            .any(|entry| entry.token != AfterSideTurnEndPowerToken::RetainHand),
        _ => false,
    };
    if earlier {
        return Err(EngineRefusal::DreadNotModeled(
            "Dominion power behind a player power attached earlier in the same hook",
        ));
    }
    Ok(())
}

/// `AeonglassDominionPower::BeforeHandDraw` (`<BeforeHandDraw>d__6::MoveNext`
/// RVA `0x374a58`), on every turn of its owner:
///
/// * `player.Creature == Owner` (IL_001d-IL_002e), else nothing;
/// * `Owner.CombatState?.CreateCard<Wither>(player)` (IL_0035-IL_004d), then
///   `CardPileCmd.AddGeneratedCardToCombat(card, PileType.Draw (1), null,
///   CardPilePosition.Top (2))` (IL_0056-IL_005a), then `Flash`. The body
///   never reads `Amount`: it is one Wither whatever the amount.
///
/// `CardPileCmd/<AddGeneratedCardsToCombat>d__6::MoveNext` (RVA `0x43dd34`)
/// returns unless the combat is in progress (IL_0039-IL_0043), records
/// `CombatHistory.CardGenerated` with the null creator (IL_0104-IL_0120),
/// awaits `CardPileCmd.Add(card, pile, position, null, false)` (IL_0155) and
/// then `Hook::AfterCardGeneratedForCombat(state, card, null)` (IL_01d8).
/// `CardPileCmd/<Add>d__10::MoveNext` (RVA `0x43c9b4`) maps `Top` to index 0
/// (IL_05be switch, IL_05d6) for `CardPile::AddInternal` (IL_062e), with no
/// size limit on a Draw pile (the limit at IL_04f2-IL_0506 is the Hand's),
/// and raises `AfterCardEnteredCombat` (IL_0659) and `AfterCardChangedPiles`
/// (IL_0894). That is the engine's null-creator generated-card transaction
/// (`cards::inject_generated_null_random`, the Insatiable's Frantic Escape)
/// at a fixed index instead of a drawn one, so no RNG is read.
///
/// On turn one this runs before `SetupPlayerTurn` moves the Innate cards to
/// the top (`CombatManager/<SetupPlayerTurn>d__104::MoveNext` RVA `0x452684`:
/// `Hook::BeforeHandDraw` at IL_0177, the moves at IL_02ed and IL_0360), so
/// the opening defers that fixup for this Dominion
/// (`entry::opening::aeonglass_dominion_defers_turn_one_fixup`).
///
/// The caller runs it ahead of the other `BeforeHandDraw` player powers and
/// only for a pass that began on a live combat.
pub(crate) fn aeonglass_before_hand_draw(
    state: &mut HotState,
    catalog: &Catalog,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    if state.powers.value(PowerId::AeonglassDominion) == 0 {
        return Ok(());
    }
    let identity = wither_identity();
    let spec = catalog
        .atom(&identity)
        .and_then(|atom| catalog.spec(atom))
        .ok_or(EngineRefusal::UnknownMintIdentity(identity))?;
    if state.history.over {
        return Ok(());
    }
    state.next_generated_hook_uid = state
        .next_generated_hook_uid
        .checked_add(1)
        .ok_or(EngineRefusal::CounterOverflow("next_generated_hook_uid"))?;
    let mut card = mint_card(state, catalog, identity)?;
    apply_physical_card_after_entered(state, catalog, spec, &mut card)?;
    state.piles.get_mut(PileId::Draw).make_mut().insert(0, card);
    events.push(Event::CardResolved {
        uid: card.uid,
        pile: PileId::Draw,
    });
    events.push(Event::CardEnteredDraw {
        uid: card.uid,
        placement: crate::engine::DrawPlacement::Top,
    });
    after_null_card_generated(state, catalog, spec, events)
}

/// `YouAreMinePower::AfterPlayerTurnStart` (`<AfterPlayerTurnStart>d__6::
/// MoveNext` RVA `0x38f010`):
///
/// * `player == Owner.Player` (IL_0030-IL_0041) and
///   `player.PlayerCombatState.TurnNumber >= 2` (IL_0048-IL_0065), else
///   nothing;
/// * `PowerCmd.Apply<WeakPower>(choiceContext, player.Creature, Amount,
///   null, null, false)` (IL_006a-IL_0089), then `VulnerablePower`
///   (IL_00e4-IL_0103), then `FrailPower` (IL_015e-IL_017d), each awaited;
/// * `PowerCmd.Remove(this)` (IL_01db-IL_01dc).
///
/// `TurnNumber` starts at one and `SwitchSides` bumps it on every switch to
/// the player side, extra turns included, which is the engine's `turn`
/// (`turn::roll_stars_gained_window` carries that IL). So the body acts at
/// the start of the owner's second turn, after the hand draw
/// (`<SetupPlayerTurn>d__104` raises `Hook::AfterPlayerTurnStart` at
/// IL_0451, behind `CardPileCmd.Draw` at IL_03cd).
///
/// The three applications are on the player side, so none latches
/// `SkipNextDurationTick` (module doc). On an ending combat each `Apply`
/// returns at its gate and the `Remove` still runs.
///
/// The caller runs it ahead of the other ordinary `AfterPlayerTurnStart`
/// powers and only for a pass that began on a live combat
/// (`Hook/<IterateCombatHookListeners>d__0::MoveNext` RVA `0x4295f8` tests
/// `ShouldSkipCombatEffect` once, IL_0028-IL_0032, before its first
/// listener).
pub(crate) fn you_are_mine_after_player_turn_start(
    state: &mut HotState,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    let amount = state.powers.value(PowerId::YouAreMine);
    if amount == 0 || state.turn < 2 {
        return Ok(());
    }
    for (power, fresh) in [
        (PowerId::PlayerWeak, PowerId::PlayerWeakFresh),
        (PowerId::PlayerVuln, PowerId::PlayerVulnFresh),
        (PowerId::PlayerFrail, PowerId::PlayerFrailFresh),
    ] {
        apply_player_duration_affliction(state, power, fresh, amount, CombatSide::Player, events)?;
    }
    remove(state, PowerId::YouAreMine, events);
    Ok(())
}

/// `LagavulinMatriarchDominionPower::AfterSideTurnEnd` (`<AfterSideTurnEnd>
/// d__6::MoveNext` RVA `0x3801cc`):
///
/// * `side == CombatSide.Player` (IL_002c-IL_0033) and
///   `participants.Contains(Owner)` (IL_003a-IL_004b), else nothing;
/// * `PowerCmd.Apply<StrengthPower>(new ThrowingPlayerChoiceContext(), Owner,
///   -Amount, null, null, false)` (IL_0058-IL_0072), then `DexterityPower`
///   with the same amount (IL_00cd-IL_00e7), each awaited;
/// * `PowerCmd.Remove(this)` (IL_0142-IL_0143).
///
/// The owner is a participant of its own side's turn: `CombatManager/
/// <StartTurn>d__102::MoveNext` (RVA `0x453248`) builds the list from the
/// players taking an extra turn (IL_00d3-IL_0112) or else from
/// `CreaturesOnCurrentSide` (IL_0125-IL_012f). So the body acts once, at
/// the end of the owner's first turn.
///
/// Both applications go through the engine's signed owner-stat command.
/// `RuinedHelmet::TryModifyPowerAmountReceived` answers a positive Strength
/// amount only, and the amount-changed listeners are inert (module doc).
///
/// The caller runs it at the start of the player's `AfterSideTurnEnd` walk,
/// under the walk's own liveness test. [`refuse_an_earlier_listener`]
/// established that no power attached before it could tell the difference.
pub(crate) fn lagavulin_matriarch_after_side_turn_end(
    state: &mut HotState,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    let amount = state.powers.value(PowerId::LagavulinMatriarchDominion);
    if amount == 0 {
        return Ok(());
    }
    let loss = amount.checked_neg().ok_or(EngineRefusal::CounterOverflow(
        "Lagavulin Matriarch Dominion",
    ))?;
    apply_signed_player_stat(state, PowerId::Strength, loss, events)?;
    apply_signed_player_stat(state, PowerId::Dexterity, loss, events)?;
    remove(state, PowerId::LagavulinMatriarchDominion, events);
    Ok(())
}

/// The damage `InsatiableDominionPower` deals at the end of the owner's
/// turn `turn`.
///
/// `get_CanonicalVars` (RVA `0xad9ef`) is one `DamageVar(2, ValueProp 4)`:
/// Unpowered. `RefreshDamage` (RVA `0xada26`) writes `DisplayAmount` to its
/// `BaseValue` (IL_0001-IL_0017), and `get_DisplayAmount` (RVA `0xad9a0`) is
/// `2 + Owner.Player.PlayerCombatState.TurnNumber` (IL_000c-IL_004d).
/// `RefreshDamage` runs from `AfterApplied` (RVA `0xada02`) and from
/// `AfterSideTurnStart` for `CombatSide.Player` (RVA `0xada0f`
/// IL_0001-IL_000c). `<StartTurn>d__102` raises `Hook::AfterSideTurnStart`
/// (IL_07cf) on every turn, the first and an extra one included, after the
/// `SwitchSides` that bumped `TurnNumber`. So the value at a turn's end is
/// two plus that turn's number.
pub(crate) fn insatiable_damage(turn: i16) -> i64 {
    i64::from(INSATIABLE_BASE_DAMAGE) + i64::from(turn)
}

/// `InsatiableDominionPower::AfterSideTurnEndLate` (`<AfterSideTurnEndLate>
/// d__12::MoveNext` RVA `0x37f6c0`):
///
/// * `participants.Contains(Owner)` (IL_001d-IL_002e), else nothing. The
///   body does not test the side, but the owner is no participant of the
///   enemy side's turn;
/// * `CreatureCmd.Damage(choiceContext, Owner, DynamicVars.Damage, null,
///   null, null)` (IL_003b-IL_0055).
///
/// That overload is `CreatureCmd/<Damage>d__9::MoveNext` (RVA `0x4460ac`):
/// the var's `BaseValue` and `Props` with the null dealer, card and play
/// (IL_0017-IL_0051). So it is one unpowered, blockable hit on the owner
/// with no dealer and no card, the same command shape as a Wither's own
/// turn-end hit (`Wither/<OnTurnEndInHand>d__26::MoveNext` RVA `0x41c3e0`
/// IL_001e-IL_003b, a `DamageVar` and a null dealer) and, but for the
/// dealer, as `DisintegrationPower`'s. The engine runs all of them through
/// its one owner-damage command.
///
/// `Hook/<AfterSideTurnEnd>d__84::MoveNext` (RVA `0x426be8`) walks every
/// listener's `AfterSideTurnEnd` (IL_00b0), then every listener's
/// `AfterSideTurnEndLate` (IL_0237). The assembly has two overrides of the
/// late hook: this one and `DisintegrationPower`'s. A player holding both
/// refuses by name, since their order is the attach order and the engine
/// does not carry it; no fight applies both (Disintegration is the Knowledge
/// Demon boss's, and a boss fight has no Dominion).
///
/// The caller runs it where the engine runs Disintegration's late body,
/// after the whole ordinary pass and before the side switch.
pub(crate) fn insatiable_after_side_turn_end_late(
    state: &mut HotState,
    catalog: &Catalog,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    if state.powers.value(PowerId::InsatiableDominion) == 0 || state.history.over {
        return Ok(());
    }
    if state.powers.value(PowerId::Disintegration) != 0 {
        return Err(EngineRefusal::DreadNotModeled(
            "Insatiable Dominion beside Disintegration in AfterSideTurnEndLate",
        ));
    }
    damage_player_from_power_with_catalog(
        state,
        catalog,
        insatiable_damage(state.turn),
        true,
        events,
    )?;
    Ok(())
}

/// `PowerCmd.Remove(power)` for one of this module's powers (module doc).
fn remove(state: &mut HotState, power: PowerId, events: &mut Vec<Event>) {
    state.powers.set(power, SlotWire::Int, 0);
    note_power(events, Subject::Player, power, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CatalogBuilder;

    fn live_state() -> HotState {
        let mut state = HotState::at_defaults();
        state.hp = 50;
        state.max_hp = 50;
        state.turn = 1;
        state
    }

    fn wither_catalog() -> Catalog {
        let mut builder = CatalogBuilder::new();
        builder.intern_reachable(wither_identity()).unwrap();
        builder.build()
    }

    fn enter(state: &mut HotState, dominion: Dominion) -> Result<(), EngineRefusal> {
        let catalog = CatalogBuilder::new().build();
        after_room_entered(&catalog, state, dominion, &mut Vec::new())
    }

    #[test]
    fn kin_applies_two_weak_and_two_frail_without_the_latch() {
        let mut state = live_state();
        enter(&mut state, Dominion::Kin).unwrap();
        assert_eq!(state.powers.value(PowerId::PlayerWeak), KIN_DEBUFF);
        assert_eq!(state.powers.value(PowerId::PlayerFrail), KIN_DEBUFF);
        assert_eq!(state.powers.value(PowerId::PlayerWeakFresh), 0);
        assert_eq!(state.powers.value(PowerId::PlayerFrailFresh), 0);
        assert_eq!(state.powers.value(PowerId::PlayerVuln), 0);
    }

    #[test]
    fn each_power_dominion_attaches_its_power_at_its_amount() {
        for (dominion, power, amount) in [
            (Dominion::Queen, PowerId::YouAreMine, QUEEN_YOU_ARE_MINE),
            (
                Dominion::LagavulinMatriarch,
                PowerId::LagavulinMatriarchDominion,
                1,
            ),
            (Dominion::Insatiable, PowerId::InsatiableDominion, 1),
            (Dominion::Aeonglass, PowerId::AeonglassDominion, 1),
        ] {
            let mut state = live_state();
            assert!(!turn_transaction_needed(&state));
            enter(&mut state, dominion).unwrap();
            assert_eq!(state.powers.value(power), amount, "{dominion:?}");
            assert_eq!(state.powers.as_slice().len(), 1, "{dominion:?}");
            assert!(turn_transaction_needed(&state));
        }
    }

    #[test]
    fn an_ended_combat_or_a_dead_player_takes_no_dominion_power() {
        let mut over = live_state();
        over.history.over = true;
        enter(&mut over, Dominion::Queen).unwrap();
        assert!(over.powers.is_empty());
        let mut dead = live_state();
        dead.hp = 0;
        enter(&mut dead, Dominion::Insatiable).unwrap();
        assert!(dead.powers.is_empty());
    }

    #[test]
    fn a_player_already_holding_the_power_refuses() {
        let mut state = live_state();
        state.powers.set(PowerId::YouAreMine, SlotWire::Int, 3);
        assert_eq!(
            enter(&mut state, Dominion::Queen),
            Err(EngineRefusal::DreadNotModeled(
                "Dominion power applied to a player that already holds it"
            ))
        );
    }

    #[test]
    fn an_enemy_side_dominion_is_not_this_modules() {
        let mut state = live_state();
        assert_eq!(
            enter(&mut state, Dominion::Vantom),
            Err(EngineRefusal::MalformedArgs("player-side Dominion"))
        );
    }

    #[test]
    fn an_earlier_before_hand_draw_power_refuses_the_aeonglass_dominion() {
        let mut state = live_state();
        state.powers.set(PowerId::InfiniteBlades, SlotWire::Int, 1);
        assert_eq!(
            enter(&mut state, Dominion::Aeonglass),
            Err(EngineRefusal::DreadNotModeled(
                "Dominion power behind a player power attached earlier in the same hook"
            ))
        );
        // The same power beside another Dominion's hook is no peer.
        let mut state = live_state();
        state.powers.set(PowerId::InfiniteBlades, SlotWire::Int, 1);
        enter(&mut state, Dominion::Insatiable).unwrap();
    }

    #[test]
    fn an_earlier_side_end_object_refuses_the_lagavulin_dominion_unless_it_is_retain_hand() {
        let mut retain = live_state();
        retain
            .fanouts
            .register_after_side_turn_end_power(AfterSideTurnEndPowerToken::RetainHand)
            .unwrap();
        assert_eq!(retain.fanouts.after_side_turn_end_power_order().len(), 1);
        assert!(refuse_an_earlier_listener(&retain, PowerId::LagavulinMatriarchDominion).is_ok());
        let mut ritual = live_state();
        ritual
            .fanouts
            .register_after_side_turn_end_power(AfterSideTurnEndPowerToken::Ritual)
            .unwrap();
        assert!(refuse_an_earlier_listener(&ritual, PowerId::LagavulinMatriarchDominion).is_err());
        assert!(refuse_an_earlier_listener(&ritual, PowerId::InsatiableDominion).is_ok());
    }

    #[test]
    fn you_are_mine_waits_for_turn_two_then_applies_its_amount_and_leaves() {
        let mut state = live_state();
        enter(&mut state, Dominion::Queen).unwrap();
        you_are_mine_after_player_turn_start(&mut state, &mut Vec::new()).unwrap();
        assert_eq!(state.powers.value(PowerId::YouAreMine), QUEEN_YOU_ARE_MINE);
        assert_eq!(state.powers.value(PowerId::PlayerWeak), 0);

        state.turn = 2;
        you_are_mine_after_player_turn_start(&mut state, &mut Vec::new()).unwrap();
        for power in [
            PowerId::PlayerWeak,
            PowerId::PlayerVuln,
            PowerId::PlayerFrail,
        ] {
            assert_eq!(state.powers.value(power), QUEEN_YOU_ARE_MINE, "{power:?}");
        }
        for fresh in [
            PowerId::PlayerWeakFresh,
            PowerId::PlayerVulnFresh,
            PowerId::PlayerFrailFresh,
        ] {
            assert_eq!(state.powers.value(fresh), 0, "{fresh:?}");
        }
        assert_eq!(state.powers.value(PowerId::YouAreMine), 0);

        // Gone, so a later turn start does nothing more.
        state.turn = 3;
        you_are_mine_after_player_turn_start(&mut state, &mut Vec::new()).unwrap();
        assert_eq!(state.powers.value(PowerId::PlayerWeak), QUEEN_YOU_ARE_MINE);
    }

    #[test]
    fn you_are_mine_stacks_onto_a_live_debuff() {
        let mut state = live_state();
        state.turn = 2;
        state.powers.set(PowerId::YouAreMine, SlotWire::Int, 3);
        state.powers.set(PowerId::PlayerWeak, SlotWire::Int, 1);
        you_are_mine_after_player_turn_start(&mut state, &mut Vec::new()).unwrap();
        assert_eq!(state.powers.value(PowerId::PlayerWeak), 4);
        assert_eq!(state.powers.value(PowerId::PlayerVuln), 3);
    }

    #[test]
    fn you_are_mine_on_an_ended_combat_only_leaves() {
        let mut state = live_state();
        state.turn = 2;
        state.powers.set(PowerId::YouAreMine, SlotWire::Int, 3);
        state.history.over = true;
        you_are_mine_after_player_turn_start(&mut state, &mut Vec::new()).unwrap();
        assert!(state.powers.is_empty());
    }

    #[test]
    fn lagavulin_dominion_takes_one_strength_and_dexterity_then_leaves() {
        let mut state = live_state();
        enter(&mut state, Dominion::LagavulinMatriarch).unwrap();
        state.powers.set(PowerId::Strength, SlotWire::Int, 2);
        lagavulin_matriarch_after_side_turn_end(&mut state, &mut Vec::new()).unwrap();
        assert_eq!(state.powers.value(PowerId::Strength), 1);
        assert_eq!(state.powers.value(PowerId::Dexterity), -1);
        assert_eq!(state.powers.value(PowerId::LagavulinMatriarchDominion), 0);
        // Absent, the body is nothing.
        lagavulin_matriarch_after_side_turn_end(&mut state, &mut Vec::new()).unwrap();
        assert_eq!(state.powers.value(PowerId::Strength), 1);
        assert_eq!(state.powers.value(PowerId::Dexterity), -1);
    }

    #[test]
    fn insatiable_damage_is_two_plus_the_turn_number() {
        assert_eq!(insatiable_damage(1), 3);
        assert_eq!(insatiable_damage(2), 4);
        assert_eq!(insatiable_damage(7), 9);
    }

    #[test]
    fn insatiable_dominion_hits_through_block_and_keeps_its_amount() {
        let catalog = CatalogBuilder::new().build();
        let mut state = live_state();
        enter(&mut state, Dominion::Insatiable).unwrap();
        state.turn = 2;
        state.block = 1;
        insatiable_after_side_turn_end_late(&mut state, &catalog, &mut Vec::new()).unwrap();
        assert_eq!(state.block, 0);
        assert_eq!(state.hp, 47);
        assert_eq!(state.powers.value(PowerId::InsatiableDominion), 1);

        // Fully blocked.
        state.block = 10;
        insatiable_after_side_turn_end_late(&mut state, &catalog, &mut Vec::new()).unwrap();
        assert_eq!(state.block, 6);
        assert_eq!(state.hp, 47);
    }

    #[test]
    fn insatiable_dominion_is_silent_when_absent_or_over_and_refuses_beside_disintegration() {
        let catalog = CatalogBuilder::new().build();
        let mut absent = live_state();
        insatiable_after_side_turn_end_late(&mut absent, &catalog, &mut Vec::new()).unwrap();
        assert_eq!(absent.hp, 50);

        let mut over = live_state();
        over.powers
            .set(PowerId::InsatiableDominion, SlotWire::Int, 1);
        over.history.over = true;
        insatiable_after_side_turn_end_late(&mut over, &catalog, &mut Vec::new()).unwrap();
        assert_eq!(over.hp, 50);

        let mut both = live_state();
        both.powers
            .set(PowerId::InsatiableDominion, SlotWire::Int, 1);
        both.powers.set(PowerId::Disintegration, SlotWire::Int, 6);
        assert_eq!(
            insatiable_after_side_turn_end_late(&mut both, &catalog, &mut Vec::new()),
            Err(EngineRefusal::DreadNotModeled(
                "Insatiable Dominion beside Disintegration in AfterSideTurnEndLate"
            ))
        );
        assert_eq!(both.hp, 50);
    }

    #[test]
    fn aeonglass_dominion_puts_one_fresh_wither_on_top_of_draw() {
        let catalog = wither_catalog();
        let mut state = live_state();
        enter(&mut state, Dominion::Aeonglass).unwrap();
        let uid_before = state.next_card_uid;
        let hook_before = state.next_generated_hook_uid;
        aeonglass_before_hand_draw(&mut state, &catalog, &mut Vec::new()).unwrap();
        aeonglass_before_hand_draw(&mut state, &catalog, &mut Vec::new()).unwrap();
        let draw = state.piles.get(PileId::Draw).as_slice();
        assert_eq!(draw.len(), 2);
        // The later Wither is on top: index 0 is the pile's top.
        assert_eq!(draw[0].uid, uid_before + 1);
        assert_eq!(draw[1].uid, uid_before);
        for card in draw {
            assert_eq!(
                catalog.spec(card.atom).map(|spec| spec.identity),
                Some(wither_identity())
            );
        }
        assert_eq!(state.next_card_uid, uid_before + 2);
        assert_eq!(state.next_generated_hook_uid, hook_before + 2);
        assert_eq!(state.powers.value(PowerId::AeonglassDominion), 1);
    }

    #[test]
    fn aeonglass_dominion_is_silent_when_absent_or_over_and_names_a_missing_wither() {
        let catalog = wither_catalog();
        let mut absent = live_state();
        aeonglass_before_hand_draw(&mut absent, &catalog, &mut Vec::new()).unwrap();
        assert!(absent.piles.get(PileId::Draw).is_empty());

        let mut over = live_state();
        over.powers
            .set(PowerId::AeonglassDominion, SlotWire::Int, 1);
        over.history.over = true;
        aeonglass_before_hand_draw(&mut over, &catalog, &mut Vec::new()).unwrap();
        assert!(over.piles.get(PileId::Draw).is_empty());

        let mut uninterned = live_state();
        uninterned
            .powers
            .set(PowerId::AeonglassDominion, SlotWire::Int, 1);
        assert_eq!(
            aeonglass_before_hand_draw(
                &mut uninterned,
                &CatalogBuilder::new().build(),
                &mut Vec::new()
            ),
            Err(EngineRefusal::UnknownMintIdentity(wither_identity()))
        );
    }
}

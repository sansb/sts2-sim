//! Dominions that act on cards (#4285): Soul Fysh and Knowledge Demon.
//!
//! All IL is read from the v0.113.1 assembly (`sts2.dll` sha256
//! `a671e9ef…`, commit `d09d48e5`) unless a comment names v0.115.0
//! (`370a9fc5…`).

use super::super::{EngineRefusal, Event, Subject};
use crate::catalog::{CardIdentity, Catalog};
use crate::dread::Dominion;
use crate::hot::{
    HotState, PendingSelection, PileId, RelicPendingKind, RelicPendingRecord, SlothInstance,
};
use crate::ids::{CardId, PowerId};
use crate::powers::SlotWire;

/// The Beckons `SoulFyshDominion` adds per player: the `count` argument of
/// its `AddToCombatAndPreview<Beckon>` (`<AfterPlayersEnteredCombat>d__2::
/// MoveNext` RVA `0x3cf7c8`, `ldc.i4.1` at IL_004d).
pub(crate) const SOUL_FYSH_BECKONS: usize = 1;

/// The Sloth card's `SlothPower` var: `Sloth::get_CanonicalVars` (RVA
/// `0xfcb22`) builds one `PowerVar<SlothPower>` from `ldc.i4.3` (IL_0001).
pub(crate) const KNOWLEDGE_DEMON_SLOTH: i32 = 3;

/// The Amnesia card's `AmnesiaPower` var: `Amnesia::get_CanonicalVars` (RVA
/// `0xe4e7a`) builds its `PowerVar<AmnesiaPower>` from `Decimal.One`
/// (IL_0009).
pub(crate) const KNOWLEDGE_DEMON_AMNESIA: i32 = 1;

/// The cards `AmnesiaPower::ModifyHandDraw` takes off its owner's hand draw:
/// `ldc.i4.2` at IL_0017 of RVA `0xa822f`. The body reads the literal, not
/// the power's `CardsVar`.
pub(crate) const AMNESIA_HAND_DRAW_LOSS: i64 = 2;

/// The energy `AmnesiaPower::AfterPlayerTurnStart` takes: `Decimal.One` at
/// IL_0035 of `<AfterPlayerTurnStart>d__6::MoveNext` (RVA `0x3750c8`).
pub(crate) const AMNESIA_ENERGY_LOSS: i32 = 1;

/// The option index of the created Sloth on the Knowledge Demon Dominion's
/// choose-a-card screen, and of the created Amnesia.
///
/// `KnowledgeDemonDominion/<BeforeHandDraw>d__2::MoveNext` (RVA `0x3cf3ac`)
/// builds the list as `[CreateCard(Card<Sloth>), CreateCard(Card<Amnesia>)]`
/// (IL_004f-IL_0088) and hands it to `FromChooseACardScreen` unchanged
/// (IL_0094-IL_009c), so the display index of Sloth is 0 and of Amnesia 1.
pub(crate) const KNOWLEDGE_DEMON_OPTION_SLOTH: u32 = 0;
/// See [`KNOWLEDGE_DEMON_OPTION_SLOTH`].
pub(crate) const KNOWLEDGE_DEMON_OPTION_AMNESIA: u32 = 1;

/// The options of the Knowledge Demon Dominion's choice as the canonical
/// document spells them (`player.pending`), in display order.
pub(crate) const KNOWLEDGE_DEMON_OPTION_NAMES: [&str; 2] = ["SLOTH", "AMNESIA"];

/// The cards a Dominion generates into a pile, which the fight's catalog
/// must hold before the body runs.
///
/// Soul Fysh's Beckon is the only one. The Knowledge Demon Dominion's Sloth
/// and Amnesia are created (`ICombatState::CreateCard`) but never enter a
/// pile: `OnChosen` only applies a power, so neither needs a catalog row.
pub(crate) fn generated_identities(dominion: Dominion) -> &'static [CardIdentity] {
    const BECKON: [CardIdentity; 1] = [CardIdentity {
        id: CardId::Beckon,
        upgrade: 0,
        enchantment: None,
    }];
    match dominion {
        Dominion::SoulFysh => &BECKON,
        _ => &[],
    }
}

/// `SoulFyshDominion::AfterPlayersEnteredCombat`: one Beckon into the
/// player's Draw pile at a random position.
///
/// `SoulFyshDominion/<AfterPlayersEnteredCombat>d__2::MoveNext` (RVA
/// `0x3cf7c8`; v0.115.0 `0x3e1820`, `sts2.dll` `370a9fc5…`) walks the
/// recorded players (IL_0024-IL_002f, IL_00a7-IL_00b2) and awaits, for each,
/// `CardPileCmd.AddToCombatAndPreview<Beckon>(player.Creature, PileType.Draw
/// (1), 1, null, CardPilePosition.Random (3))` (IL_0046-IL_0050). v0.115.0
/// passes a null creator (`ldnull` at IL_004e; v0.114.0 passed the player,
/// `ldloc.2`), as the Soul Fysh boss's own BECKON move does. The creator
/// reaches `CombatHistory.CardGenerated` and `Hook.AfterCardGeneratedForCombat`
/// (below), so the Beckon is no owner-generated card: it does not count in
/// the `Creator == Owner` history, and the owner-gated generated-card
/// listeners (Arsenal, Pillar of Creation, Smokestack, Trash to Treasure,
/// Regalite, Rocket Punch) leave on it; only creator-blind ones (Aeonglass)
/// answer. That is [`super::super::cards::inject_generated_null_random`]
/// behind [`super::super::cards::preflight_generated_null_card_batch`].
///
/// The command is `CardPileCmd/<AddToCombatAndPreview>d__28`1::MoveNext`
/// (RVA `0x43e174`): it returns at once for a dead player (IL_0046-IL_0055),
/// and otherwise, per card, one `CreateCard<T>` (IL_0094-IL_0099) and one
/// singular `AddGeneratedCardToCombat(card, pileType, creator, position)`
/// (IL_00c4-IL_00d5); what follows is `Cmd.Wait` and `PreviewCardPileAdd`,
/// presentation. `AddGeneratedCardsToCombat` (`<AddGeneratedCardsToCombat>
/// d__6::MoveNext` RVA `0x43dd34`) records `CombatHistory.CardGenerated`
/// (IL_0104-IL_0120), awaits `CardPileCmd.Add(card, pile, position, null,
/// false)` (IL_0131-IL_0155) and then `Hook.AfterCardGeneratedForCombat`
/// (IL_01c6-IL_01d8). `CardPileCmd/<Add>d__10::MoveNext` (RVA `0x43c9b4`)
/// draws a Random position as `Owner.RunState.Rng.Shuffle.NextInt(
/// pile.Cards.Count + 1)` (IL_05db-IL_0603) and inserts there (`CardPile::
/// AddInternal`, IL_062e). The card takes its combat-card index when it
/// enters the pile (`NetCombatCardDb::OnPileContentsChanged` RVA `0x127228`,
/// `IdCardIfNecessary` RVA `0x127278`).
///
/// Until v0.114.0 that was the owner-generated transaction
/// [`super::super::cards::inject_generated_draw_random`] runs, the one Tea of
/// Discourtesy's two Dazed take through the same command one listener
/// earlier (`relics::tea_of_discourtesy_before_combat_start`); the shuffle
/// draw, uid and position are the same on the null-creator path.
///
/// # Where it runs
///
/// `DominionModel/<BeforeCombatStart>d__14::MoveNext` (RVA `0x3ce9b0`) calls
/// it when the base `AfterRoomEntered` recorded the combat's players
/// (IL_001d-IL_0040). `Hook/<BeforeCombatStart>d__21::MoveNext` (RVA
/// `0x427fac`) walks `IRunState.IterateHookListeners(combatState)`
/// (IL_001e-IL_002f) to completion before its `BeforeCombatStartLate` walk
/// (IL_00f6-IL_0133). With a combat state, `RunState/<IterateHookListeners>
/// d__126::MoveNext` (RVA `0x34c1d4`) yields the deck cards and their
/// enchantments (IL_003f-IL_00cd), skips its own relic, potion, modifier,
/// badge, run-model and Dominion block (`childCombatState; brtrue` at
/// IL_00de-IL_00e3), and then yields the combat state's listeners
/// (IL_0269-IL_026e), where the Dominion is last
/// (`CombatState/<IterateHookListeners>d__74::MoveNext` RVA `0x455184`
/// IL_029a-IL_02a8). So this body is the last of the first walk: after every
/// relic's `BeforeCombatStart`, Tea of Discourtesy's Dazed included, and
/// before Petrified Toad's late body. The pile it indexes is the shuffled
/// one, because turn one's `SetupPlayerTurn` has not run
/// (`entry::opening::defers_turn_one_fixup`).
pub(crate) fn soul_fysh_after_players_entered(
    catalog: &Catalog,
    state: &mut HotState,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    // `player.Creature.IsDead` (IL_0046-IL_0055 of the command).
    if state.history.over || state.hp <= 0 {
        return Ok(());
    }
    for identity in generated_identities(Dominion::SoulFysh) {
        super::super::cards::preflight_generated_null_card_batch(
            state,
            catalog,
            *identity,
            SOUL_FYSH_BECKONS,
        )?;
        for _ in 0..SOUL_FYSH_BECKONS {
            super::super::cards::inject_generated_null_random(
                state,
                catalog,
                *identity,
                PileId::Draw,
                events,
            )?;
        }
    }
    Ok(())
}

/// Whether the Knowledge Demon Dominion's `BeforeHandDraw` body passes its
/// own two gates this turn.
///
/// `KnowledgeDemonDominion/<BeforeHandDraw>d__2::MoveNext` (RVA `0x3cf3ac`):
/// `player.PlayerCombatState.TurnNumber <= 1` (IL_0020-IL_0031, `ble.s`) and
/// `!player.Creature.IsDead` (IL_0038-IL_0048). It has no combat test of its
/// own.
fn knowledge_demon_acts(state: &HotState) -> bool {
    state.fanouts.dominion() == Some(Dominion::KnowledgeDemon) && state.turn <= 1 && state.hp > 0
}

/// `KnowledgeDemonDominion::BeforeHandDraw`: park the Sloth-or-Amnesia
/// choice. Returns whether a choice was parked, in which case
/// `SetupPlayerTurn` stops here until [`knowledge_demon_choose`] answers it.
///
/// `KnowledgeDemonDominion/<BeforeHandDraw>d__2::MoveNext` (RVA `0x3cf3ac`),
/// past the gates of [`knowledge_demon_acts`]: `combatState.CreateCard(
/// Card<Sloth>, player)` and `CreateCard(Card<Amnesia>, player)` into a list
/// (IL_004f-IL_0088), `CardSelectCmd.FromChooseACardScreen(choiceContext,
/// list, player, canSkip: false)` (IL_008e-IL_009c, `ldc.i4.0` at IL_009b),
/// and on a non-null pick `((KnowledgeDemon.IChoosable)pick).OnChosen()`
/// (IL_00fc-IL_0107).
///
/// `CombatState::CreateCard` (RVA `0x1509c4`) only adds the mutable copy to
/// `_allCards` (`AddCard` RVA `0x150e9c` IL_0043-IL_004a). A combat-card
/// index is assigned when a card enters a pile (`NetCombatCardDb::
/// OnPileContentsChanged` RVA `0x127228`), and neither created card ever
/// does, so the card uid counter does not move and no generated-card
/// listener runs. No RNG stream is read.
///
/// # Where it runs
///
/// `CombatManager/<SetupPlayerTurn>d__104::MoveNext` (RVA `0x452684`) awaits
/// `Hook.BeforeHandDraw` at IL_0177, before `Hook.ModifyHandDraw` (IL_01fd),
/// the turn-one pile fixup (IL_0285-IL_0360) and the hand draw (IL_03cd).
/// `Hook/<BeforeHandDraw>d__39::MoveNext` (RVA `0x428874`) walks
/// `Hook.IterateCombatHookListeners(combatState)` (IL_001e-IL_0029), where
/// the Dominion is the last listener (`CombatState/<IterateHookListeners>
/// d__74::MoveNext` RVA `0x455184` IL_029a-IL_02a8): behind every power,
/// relic and card `BeforeHandDraw` body. `BeforeHandDrawLate` (IL_0124 on)
/// has no override in this build.
///
/// `pass_started_live` is whether the combat was live when the pass reached
/// its first listener (`relics::before_hand_draw` carries the IL): a pass
/// entered on an ended combat runs no listener.
///
/// # Refusals
///
/// * A combat that an earlier listener of the pass ended. The body has no
///   combat test, so the screen would be requested on an ended combat, and
///   what `FromChooseACardScreen` does there is not read from IL (Toolbox's
///   body records an observation of it, not a gate).
/// * A choice or frame already parked, which this record cannot sit behind.
pub(crate) fn knowledge_demon_before_hand_draw(
    state: &mut HotState,
    pass_started_live: bool,
) -> Result<bool, EngineRefusal> {
    if !pass_started_live || !knowledge_demon_acts(state) {
        return Ok(false);
    }
    if state.history.over {
        return Err(EngineRefusal::DreadNotModeled(
            "KNOWLEDGE_DEMON choice on an ended combat",
        ));
    }
    if state.pending.is_some()
        || state.fanouts.batch_nine_relic_pending().is_some()
        || !state.frames.is_empty()
    {
        return Err(EngineRefusal::DreadNotModeled(
            "KNOWLEDGE_DEMON choice behind another parked choice",
        ));
    }
    state
        .fanouts
        .set_batch_nine_relic_pending(Some(RelicPendingRecord {
            kind: RelicPendingKind::KnowledgeDemonDominion,
            entries: Vec::new(),
        }));
    state.pending = Some(std::sync::Arc::new(PendingSelection::relic_selection()));
    Ok(true)
}

/// Whether a parked [`RelicPendingKind::KnowledgeDemonDominion`] record is
/// the one [`knowledge_demon_before_hand_draw`] parks: no entries (the two
/// options are fixed), under the Knowledge Demon Dominion, on a turn and a
/// player its gates pass.
pub(crate) fn knowledge_demon_pending_is_exact(
    state: &HotState,
    pending: &RelicPendingRecord,
) -> bool {
    pending.kind == RelicPendingKind::KnowledgeDemonDominion
        && pending.entries.is_empty()
        && knowledge_demon_acts(state)
        && !state.history.over
}

/// Whether the state is parked on the Knowledge Demon Dominion's choice.
pub(crate) fn knowledge_demon_choice_is_parked(state: &HotState) -> bool {
    state
        .pending
        .as_deref()
        .is_some_and(PendingSelection::is_relic_selection)
        && state
            .fanouts
            .batch_nine_relic_pending()
            .is_some_and(|pending| knowledge_demon_pending_is_exact(state, pending))
}

/// The answers the Knowledge Demon Dominion's screen offers: Sloth and
/// Amnesia, and no skip (`canSkip: false`, `ldc.i4.0` at IL_009b of
/// `<BeforeHandDraw>d__2::MoveNext` RVA `0x3cf3ac`).
pub(crate) const KNOWLEDGE_DEMON_OPTIONS: u32 = 2;

/// The chosen card's `KnowledgeDemon.IChoosable.OnChosen`, applied.
///
/// # Sloth (option 0)
///
/// `Sloth/<OnChosen>d__7::MoveNext` (RVA `0x40cb58`): `PowerCmd.Apply
/// <SlothPower>(new ThrowingPlayerChoiceContext(), Owner.Creature,
/// DynamicVars["SlothPower"].IntValue, Owner.Creature, this, false)`
/// (IL_001d-IL_0054), the amount being [`KNOWLEDGE_DEMON_SLOTH`]. It is the
/// same body the Knowledge Demon boss's curse runs for its Sloth
/// (`turn::resume_kd_curse`), and it is written the same way: the amount and
/// the power's private `_cardsPlayedThisTurn` counter at zero.
/// `SlothPower` (`get_Type` RVA `0xb2213` returns 2, Debuff) blocks the owner's plays once the counter reaches the
/// amount (`ShouldPlay` RVA `0xb2221`), counts each started play
/// (`BeforeCardPlayed` `0xb2246`) and resets on the owner's
/// `BeforeSideTurnStart` (`0xb227f`); the engine already carries all three
/// (`play::sloth_blocks_card_play`, `HotFanouts::increment_sloth`,
/// `turn::begin_player_turn`).
///
/// The amount listeners of a player-applied Debuff on the player were read
/// for this write and none acts: Unsettling Lamp's `BeforePowerAmountChanged`
/// (RVA `0xa588c`) leaves when the target is on the owner's side
/// (IL_0047-IL_005f); Ruined Helmet's `TryModifyPowerAmountReceived`
/// (`0xa2aac`) reads `StrengthPower` only (IL_0014-IL_001c) and Snecko
/// Skull's additive (`0xa3c1d`) `PoisonPower` only; the
/// `AfterPowerAmountChanged` bodies are keyed to their own instance
/// (Sandpit, Sword Sage, Vital Spark, the Temporary powers), to Doom
/// (Shroud), Vulnerable (Vicious), Dexterity or Strength (the Possess
/// powers), or to a power on an enemy (Sleight of Flesh); the Debuffer badge
/// (`DebufferModel::AfterPowerAmountChanged` RVA `0x107118`) skips a power
/// its own owner applied (IL_002b-IL_0033).
/// `ArtifactPower::TryModifyPowerAmountReceived` (RVA `0xa83b8`) is the one
/// that would act, so a player holding Artifact refuses by name.
///
/// # Amnesia (option 1)
///
/// `Amnesia/<OnChosen>d__7::MoveNext` (RVA `0x3d13fc`): `PowerCmd.Apply
/// <AmnesiaPower>(new ThrowingPlayerChoiceContext(), Owner.Creature,
/// DynamicVars["AmnesiaPower"].IntValue, Owner.Creature, this, false)`
/// (IL_001d-IL_0054), the amount being [`KNOWLEDGE_DEMON_AMNESIA`].
/// `AmnesiaPower` (`get_Type` RVA `0xa81bf` returns 2, Debuff) has three bodies, each modeled where its hook runs:
/// [`amnesia_modify_hand_draw`], [`amnesia_after_player_turn_start`] and
/// [`amnesia_after_player_side_turn_end`]. The same amount listeners were
/// read for this write, with the same result.
pub(crate) fn knowledge_demon_choose(
    state: &mut HotState,
    ordinal: u32,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    match ordinal {
        KNOWLEDGE_DEMON_OPTION_SLOTH => {
            if state.powers.get(PowerId::Artifact).is_some() {
                return Err(EngineRefusal::DreadNotModeled(
                    "KNOWLEDGE_DEMON choice under player Artifact",
                ));
            }
            if state.powers.get(PowerId::Sloth).is_some() || state.fanouts.sloth().is_some() {
                return Err(EngineRefusal::DreadNotModeled(
                    "KNOWLEDGE_DEMON Sloth over a live SlothPower",
                ));
            }
            if !state.fanouts.set_sloth(Some(SlothInstance {
                cards_played_this_turn: 0,
            })) {
                return Err(EngineRefusal::MalformedArgs("Sloth private state"));
            }
            state
                .powers
                .set(PowerId::Sloth, SlotWire::Int, KNOWLEDGE_DEMON_SLOTH);
            super::super::damage::note_power(
                events,
                Subject::Player,
                PowerId::Sloth,
                KNOWLEDGE_DEMON_SLOTH,
            );
            Ok(())
        }
        KNOWLEDGE_DEMON_OPTION_AMNESIA => {
            if state.powers.get(PowerId::Artifact).is_some() {
                return Err(EngineRefusal::DreadNotModeled(
                    "KNOWLEDGE_DEMON choice under player Artifact",
                ));
            }
            if state.powers.get(PowerId::Amnesia).is_some() {
                return Err(EngineRefusal::DreadNotModeled(
                    "KNOWLEDGE_DEMON Amnesia over a live AmnesiaPower",
                ));
            }
            state
                .powers
                .set(PowerId::Amnesia, SlotWire::Int, KNOWLEDGE_DEMON_AMNESIA);
            super::super::damage::note_power(
                events,
                Subject::Player,
                PowerId::Amnesia,
                KNOWLEDGE_DEMON_AMNESIA,
            );
            Ok(())
        }
        _ => Err(EngineRefusal::MalformedArgs(
            "Knowledge Demon Dominion selection ordinal",
        )),
    }
}

/// `AmnesiaPower::ModifyHandDraw` (RVA `0xa822f`): the cards a live Amnesia
/// takes off the hand draw.
///
/// For its owner's player (IL_0001-IL_000d) the body returns
/// `Math.Max(Decimal.Zero, count - 2)` (IL_0011-IL_0022). `Hook.
/// ModifyHandDraw` folds the listeners in order, and
/// `turn::ordered_hand_draw_count` sums the player powers' terms and floors
/// the subtotal once. The two agree while no floor binds, which holds when
/// every other power term is zero or more: the count is then at least the
/// base five when Amnesia reads it. A live Mind Rot or a negative term
/// beside Amnesia refuses by name. Amnesia has no `AfterModifyingHandDraw`.
pub(crate) fn amnesia_modify_hand_draw(state: &HotState) -> Result<i64, EngineRefusal> {
    if state.powers.value(PowerId::Amnesia) <= 0 {
        return Ok(0);
    }
    let reduces = state.powers.value(PowerId::MindRot) > 0
        || [
            PowerId::DrawNextTurn,
            PowerId::MachineLearning,
            PowerId::Demesne,
            PowerId::ToolsOfTheTrade,
            PowerId::Tyranny,
            PowerId::Ennui,
        ]
        .into_iter()
        .any(|power| state.powers.value(power) < 0);
    if reduces {
        return Err(EngineRefusal::DreadNotModeled(
            "AmnesiaPower ModifyHandDraw beside another hand-draw reduction",
        ));
    }
    Ok(AMNESIA_HAND_DRAW_LOSS)
}

/// `AmnesiaPower::AfterPlayerTurnStart`: the owner loses one energy.
///
/// `AmnesiaPower/<AfterPlayerTurnStart>d__6::MoveNext` (RVA `0x3750c8`): for
/// its owner's player (IL_001d-IL_002e), `PlayerCmd.LoseEnergy(Decimal.One,
/// Owner.Player)` (IL_0035-IL_0045). `PlayerCmd::LoseEnergy` (RVA
/// `0x14cad3`) returns while the combat is ending (IL_0014-IL_0020) and
/// otherwise calls `PlayerCombatState::LoseEnergy` (RVA `0x12de10`), which
/// clamps `Energy - amount` to zero or more (IL_0029-IL_0054). It raises no
/// hook.
///
/// `Hook.AfterPlayerTurnStart` runs after the hand draw (`CombatManager/
/// <SetupPlayerTurn>d__104::MoveNext` RVA `0x452684`, IL_0451 behind the
/// Draw at IL_03cd), the owner's powers ahead of its relics. Amnesia's place
/// among the other player powers of the hook is its application order, which
/// this crate's turn-start order ledger does not carry for it, so a live
/// Amnesia beside any ledger power refuses by name. Alone it is the power
/// segment, ahead of every relic, which is where the caller runs it.
pub(crate) fn amnesia_after_player_turn_start(state: &mut HotState) -> Result<(), EngineRefusal> {
    if state.powers.value(PowerId::Amnesia) <= 0 {
        return Ok(());
    }
    if state
        .after_player_turn_start_order()
        .is_none_or(|order| !order.is_empty())
    {
        return Err(EngineRefusal::DreadNotModeled(
            "AmnesiaPower AfterPlayerTurnStart order beside another player power",
        ));
    }
    if !state.history.over {
        state.energy = state.energy.saturating_sub(AMNESIA_ENERGY_LOSS as _).max(0);
    }
    Ok(())
}

/// `AmnesiaPower::AfterSideTurnEnd`: the power leaves at the end of its
/// owner's own side.
///
/// `AmnesiaPower/<AfterSideTurnEnd>d__8::MoveNext` (RVA `0x3751b4`): `side;
/// ldc.i4.2; bne.un.s` (IL_001d-IL_0024) leaves on `CombatSide.Enemy` (2)
/// and otherwise awaits `PowerCmd.Remove(this)` (IL_0028-IL_0029). So the
/// Amnesia chosen before turn one's hand draw is gone when that player turn
/// ends, and costs one turn's two cards and one energy.
///
/// No other body of the walk reads Amnesia, so its place among the player
/// side's `AfterSideTurnEnd` listeners is not observable: it runs with the
/// other end-of-own-side expiries (`turn::
/// run_after_side_turn_end_ordinary_nonlocal`).
pub(crate) fn amnesia_after_player_side_turn_end(state: &mut HotState, events: &mut Vec<Event>) {
    if state.powers.get(PowerId::Amnesia).is_some() {
        state.powers.set(PowerId::Amnesia, SlotWire::Int, 0);
        super::super::damage::note_power(events, Subject::Player, PowerId::Amnesia, 0);
    }
}

/// Whether the player's Amnesia is one [`knowledge_demon_choose`] can have
/// written: absent, or amount [`KNOWLEDGE_DEMON_AMNESIA`] under the
/// Knowledge Demon Dominion with no Sloth beside it (the screen takes one
/// pick).
pub(crate) fn amnesia_is_exact(state: &HotState) -> bool {
    match state.powers.get(PowerId::Amnesia) {
        None => true,
        Some(slot) => {
            slot.wire == SlotWire::Int
                && slot.value == KNOWLEDGE_DEMON_AMNESIA
                && state.fanouts.dominion() == Some(Dominion::KnowledgeDemon)
                && state.powers.get(PowerId::Sloth).is_none()
                && state.fanouts.sloth().is_none()
        }
    }
}

/// Whether the player's Knowledge Demon curse powers are exactly what the
/// Knowledge Demon Dominion can leave in a fight with no Knowledge Demon:
/// nothing, or the Sloth of [`knowledge_demon_choose`] with its private
/// counter.
///
/// `turn::knowledge_demon_state_is_exact` asks this for a roster without the
/// boss. Disintegration, Mind Rot and Waste Away have no writer there: the
/// Dominion offers Sloth and Amnesia only (`<BeforeHandDraw>d__2::MoveNext`
/// RVA `0x3cf3ac` IL_004f-IL_0088).
pub(crate) fn knowledge_demon_dominion_powers_are_exact(state: &HotState) -> bool {
    if state.fanouts.dominion() != Some(Dominion::KnowledgeDemon)
        || [
            PowerId::Disintegration,
            PowerId::MindRot,
            PowerId::WasteAway,
        ]
        .into_iter()
        .any(|power| state.powers.get(power).is_some())
    {
        return false;
    }
    match (state.powers.get(PowerId::Sloth), state.fanouts.sloth()) {
        (None, None) => true,
        (Some(slot), Some(private)) => {
            slot.wire == SlotWire::Int
                && slot.value == KNOWLEDGE_DEMON_SLOTH
                && private.cards_played_this_turn >= 0
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CatalogBuilder;
    use crate::hot::{CARD_FLAG_DEFAULT_PHYSICAL_STATE, HotCard, PileId, RngStream};

    fn plain(id: CardId) -> CardIdentity {
        CardIdentity {
            id,
            upgrade: 0,
            enchantment: None,
        }
    }

    /// `SoulFyshDominion/<AfterPlayersEnteredCombat>d__2::MoveNext` (v0.115.0
    /// RVA `0x3e1820`, `ldnull` creator at IL_004e): one null-creator Beckon
    /// on the next uid, at a Shuffle-drawn Draw index, outside the
    /// owner-generated history; nothing on an ended combat or for a dead
    /// player.
    #[test]
    fn soul_fysh_inserts_one_null_creator_beckon_into_draw() {
        let mut builder = CatalogBuilder::new();
        let strike = builder.intern(plain(CardId::StrikeIronclad)).unwrap();
        let beckon = builder.intern(plain(CardId::Beckon)).unwrap();
        let catalog = builder.build();
        let live = || {
            let mut state = HotState::at_defaults();
            state.hp = 10;
            state.next_card_uid = 3;
            state
                .piles
                .get_mut(PileId::Draw)
                .make_mut()
                .extend((0..3).map(|uid| HotCard {
                    uid,
                    atom: strike,
                    flags: CARD_FLAG_DEFAULT_PHYSICAL_STATE,
                }));
            state
        };
        let draw = |state: &HotState| -> Vec<(u32, bool)> {
            state
                .piles
                .get(PileId::Draw)
                .as_slice()
                .iter()
                .map(|card| (card.uid, card.atom == beckon))
                .collect()
        };
        let untouched = vec![(0, false), (1, false), (2, false)];

        let mut state = live();
        let rng_before = state.rng.get(RngStream::Rng).counter;
        soul_fysh_after_players_entered(&catalog, &mut state, &mut Vec::new()).unwrap();
        let after = draw(&state);
        assert_eq!(after.len(), 4);
        assert_eq!(
            after
                .iter()
                .filter(|(_, is_beckon)| *is_beckon)
                .map(|(uid, _)| *uid)
                .collect::<Vec<_>>(),
            [3],
            "one Beckon on the next uid"
        );
        assert_eq!(
            after
                .iter()
                .filter(|(_, is_beckon)| !is_beckon)
                .copied()
                .collect::<Vec<_>>(),
            untouched,
            "the deck cards keep their order"
        );
        assert_eq!(state.rng.get(RngStream::Rng).counter, rng_before + 1);
        assert_eq!(state.next_card_uid, 4);
        // v0.115.0: a null creator is no owner-generated card.
        assert_eq!(state.history.owner_generated_cards_combat, 0);
        assert_eq!(
            state.next_generated_hook_uid,
            live().next_generated_hook_uid + 1,
            "the generated-listener epoch still advances"
        );

        let mut over = live();
        over.history.over = true;
        soul_fysh_after_players_entered(&catalog, &mut over, &mut Vec::new()).unwrap();
        assert_eq!(draw(&over), untouched, "an ended combat");

        let mut dead = live();
        dead.hp = 0;
        soul_fysh_after_players_entered(&catalog, &mut dead, &mut Vec::new()).unwrap();
        assert_eq!(draw(&dead), untouched, "a dead player");
    }

    /// The body mints through the catalog: a catalog without the Beckon row
    /// refuses by identity instead of skipping the card.
    #[test]
    fn soul_fysh_refuses_a_catalog_without_the_beckon_row() {
        let catalog = CatalogBuilder::new().build();
        let mut state = HotState::at_defaults();
        state.hp = 10;
        assert_eq!(
            soul_fysh_after_players_entered(&catalog, &mut state, &mut Vec::new()),
            Err(EngineRefusal::UnknownMintIdentity(plain(CardId::Beckon)))
        );
    }

    /// Only Soul Fysh's Dominion puts a card into a pile.
    #[test]
    fn only_soul_fysh_names_a_generated_identity() {
        for dominion in Dominion::ALL {
            let expected: &[CardIdentity] = if dominion == Dominion::SoulFysh {
                &[plain(CardId::Beckon)]
            } else {
                &[]
            };
            assert_eq!(generated_identities(dominion), expected);
        }
    }

    fn knowledge_demon_turn_one() -> HotState {
        let mut state = HotState::at_defaults();
        state.hp = 10;
        state.turn = 1;
        state.fanouts.set_dominion(Some(Dominion::KnowledgeDemon));
        state
    }

    /// `KnowledgeDemonDominion/<BeforeHandDraw>d__2::MoveNext` (RVA
    /// `0x3cf3ac`): each gate of the body, and the parked record.
    #[test]
    fn knowledge_demon_parks_its_choice_on_turn_one_only() {
        let mut state = knowledge_demon_turn_one();
        let before = state.clone();
        assert_eq!(knowledge_demon_before_hand_draw(&mut state, true), Ok(true));
        let pending = state
            .fanouts
            .batch_nine_relic_pending()
            .cloned()
            .expect("the choice is parked");
        assert_eq!(pending.kind, RelicPendingKind::KnowledgeDemonDominion);
        assert!(pending.entries.is_empty());
        assert!(
            state
                .pending
                .as_deref()
                .is_some_and(PendingSelection::is_relic_selection)
        );
        assert!(knowledge_demon_pending_is_exact(&state, &pending));
        // No uid, RNG or pile moved: the created cards never enter a pile.
        assert_eq!(state.next_card_uid, before.next_card_uid);
        assert_eq!(state.rng, before.rng);
        assert_eq!(state.piles, before.piles);

        // `TurnNumber <= 1` (IL_0020-IL_0031).
        let mut later = knowledge_demon_turn_one();
        later.turn = 2;
        assert_eq!(
            knowledge_demon_before_hand_draw(&mut later, true),
            Ok(false)
        );
        assert!(later.pending.is_none());

        // `Creature.IsDead` (IL_0038-IL_0048).
        let mut dead = knowledge_demon_turn_one();
        dead.hp = 0;
        assert_eq!(knowledge_demon_before_hand_draw(&mut dead, true), Ok(false));

        // A pass entered on an ended combat runs no listener.
        let mut not_live = knowledge_demon_turn_one();
        not_live.history.over = true;
        assert_eq!(
            knowledge_demon_before_hand_draw(&mut not_live, false),
            Ok(false)
        );

        // Any other Dominion, or none.
        for dominion in [None, Some(Dominion::SoulFysh)] {
            let mut other = knowledge_demon_turn_one();
            other.fanouts.set_dominion(dominion);
            assert_eq!(
                knowledge_demon_before_hand_draw(&mut other, true),
                Ok(false)
            );
            assert!(other.pending.is_none());
        }
    }

    /// The two named refusals of [`knowledge_demon_before_hand_draw`].
    #[test]
    fn knowledge_demon_refuses_an_ended_pass_and_a_parked_choice() {
        let mut ended = knowledge_demon_turn_one();
        ended.history.over = true;
        assert_eq!(
            knowledge_demon_before_hand_draw(&mut ended, true),
            Err(EngineRefusal::DreadNotModeled(
                "KNOWLEDGE_DEMON choice on an ended combat"
            ))
        );

        let mut parked = knowledge_demon_turn_one();
        assert_eq!(
            knowledge_demon_before_hand_draw(&mut parked, true),
            Ok(true)
        );
        assert_eq!(
            knowledge_demon_before_hand_draw(&mut parked, true),
            Err(EngineRefusal::DreadNotModeled(
                "KNOWLEDGE_DEMON choice behind another parked choice"
            ))
        );
    }

    /// `Sloth/<OnChosen>d__7::MoveNext` (RVA `0x40cb58`): Sloth 3 with its
    /// private counter at zero, and each refusal of the answer.
    #[test]
    fn knowledge_demon_sloth_applies_three_with_its_private_counter() {
        let mut state = knowledge_demon_turn_one();
        assert!(knowledge_demon_dominion_powers_are_exact(&state));
        let mut events = Vec::new();
        knowledge_demon_choose(&mut state, KNOWLEDGE_DEMON_OPTION_SLOTH, &mut events).unwrap();
        assert_eq!(state.powers.value(PowerId::Sloth), KNOWLEDGE_DEMON_SLOTH);
        assert_eq!(
            state.fanouts.sloth(),
            Some(SlothInstance {
                cards_played_this_turn: 0
            })
        );
        assert!(knowledge_demon_dominion_powers_are_exact(&state));
        assert!(crate::engine::turn::knowledge_demon_state_is_exact(&state));
        assert_eq!(
            crate::engine::play::sloth_blocks_card_play(&state),
            Ok(false)
        );

        // A second Sloth has no native writer here.
        assert_eq!(
            knowledge_demon_choose(&mut state, KNOWLEDGE_DEMON_OPTION_SLOTH, &mut events),
            Err(EngineRefusal::DreadNotModeled(
                "KNOWLEDGE_DEMON Sloth over a live SlothPower"
            ))
        );

        let mut artifact = knowledge_demon_turn_one();
        artifact.powers.set(PowerId::Artifact, SlotWire::Int, 1);
        assert_eq!(
            knowledge_demon_choose(&mut artifact, KNOWLEDGE_DEMON_OPTION_SLOTH, &mut events),
            Err(EngineRefusal::DreadNotModeled(
                "KNOWLEDGE_DEMON choice under player Artifact"
            ))
        );

        let mut unknown = knowledge_demon_turn_one();
        assert_eq!(
            knowledge_demon_choose(&mut unknown, KNOWLEDGE_DEMON_OPTIONS, &mut events),
            Err(EngineRefusal::MalformedArgs(
                "Knowledge Demon Dominion selection ordinal"
            ))
        );
    }

    /// `Amnesia/<OnChosen>d__7::MoveNext` (RVA `0x3d13fc`) and the three
    /// `AmnesiaPower` bodies: amount 1, two cards off the hand draw, one
    /// energy at the turn start, gone at the end of the player's side.
    #[test]
    fn knowledge_demon_amnesia_costs_two_cards_and_one_energy_for_one_turn() {
        let mut state = knowledge_demon_turn_one();
        state.energy = 3;
        assert_eq!(amnesia_modify_hand_draw(&state), Ok(0));
        let mut events = Vec::new();
        knowledge_demon_choose(&mut state, KNOWLEDGE_DEMON_OPTION_AMNESIA, &mut events).unwrap();
        assert_eq!(
            state.powers.value(PowerId::Amnesia),
            KNOWLEDGE_DEMON_AMNESIA
        );
        assert!(amnesia_is_exact(&state));
        assert!(state.fanouts.sloth().is_none());
        assert_eq!(amnesia_modify_hand_draw(&state), Ok(AMNESIA_HAND_DRAW_LOSS));
        amnesia_after_player_turn_start(&mut state).unwrap();
        assert_eq!(state.energy, 2);
        amnesia_after_player_side_turn_end(&mut state, &mut events);
        assert_eq!(state.powers.value(PowerId::Amnesia), 0);
        assert_eq!(amnesia_modify_hand_draw(&state), Ok(0));
        // Gone: the next turn start takes nothing.
        amnesia_after_player_turn_start(&mut state).unwrap();
        assert_eq!(state.energy, 2);

        // A second Amnesia has no native writer here, and Artifact refuses.
        let mut twice = knowledge_demon_turn_one();
        knowledge_demon_choose(&mut twice, KNOWLEDGE_DEMON_OPTION_AMNESIA, &mut events).unwrap();
        assert_eq!(
            knowledge_demon_choose(&mut twice, KNOWLEDGE_DEMON_OPTION_AMNESIA, &mut events),
            Err(EngineRefusal::DreadNotModeled(
                "KNOWLEDGE_DEMON Amnesia over a live AmnesiaPower"
            ))
        );
        let mut artifact = knowledge_demon_turn_one();
        artifact.powers.set(PowerId::Artifact, SlotWire::Int, 1);
        assert_eq!(
            knowledge_demon_choose(&mut artifact, KNOWLEDGE_DEMON_OPTION_AMNESIA, &mut events),
            Err(EngineRefusal::DreadNotModeled(
                "KNOWLEDGE_DEMON choice under player Artifact"
            ))
        );
    }

    /// The energy loss floors at zero (`PlayerCombatState::LoseEnergy` RVA
    /// `0x12de10` IL_0029-IL_0054) and is skipped on an ended combat
    /// (`PlayerCmd::LoseEnergy` RVA `0x14cad3` IL_0014-IL_0020).
    #[test]
    fn amnesia_energy_loss_floors_at_zero_and_skips_an_ended_combat() {
        let live = |energy, over| {
            let mut state = knowledge_demon_turn_one();
            state
                .powers
                .set(PowerId::Amnesia, SlotWire::Int, KNOWLEDGE_DEMON_AMNESIA);
            state.energy = energy;
            state.history.over = over;
            state
        };
        let mut empty = live(0, false);
        amnesia_after_player_turn_start(&mut empty).unwrap();
        assert_eq!(empty.energy, 0);
        let mut over = live(3, true);
        amnesia_after_player_turn_start(&mut over).unwrap();
        assert_eq!(over.energy, 3);
    }

    /// The named refusals of the two order-sensitive Amnesia bodies, and the
    /// shapes [`amnesia_is_exact`] rejects.
    #[test]
    fn amnesia_refuses_beside_a_hand_draw_reduction_and_rejects_foreign_shapes() {
        let amnesia = || {
            let mut state = knowledge_demon_turn_one();
            state
                .powers
                .set(PowerId::Amnesia, SlotWire::Int, KNOWLEDGE_DEMON_AMNESIA);
            state
        };
        let mut mind_rot = amnesia();
        mind_rot.powers.set(PowerId::MindRot, SlotWire::Int, 1);
        assert_eq!(
            amnesia_modify_hand_draw(&mind_rot),
            Err(EngineRefusal::DreadNotModeled(
                "AmnesiaPower ModifyHandDraw beside another hand-draw reduction"
            ))
        );
        let mut tools = amnesia();
        tools.powers.set(PowerId::ToolsOfTheTrade, SlotWire::Int, 1);
        assert_eq!(amnesia_modify_hand_draw(&tools), Ok(AMNESIA_HAND_DRAW_LOSS));

        assert!(amnesia_is_exact(&amnesia()));
        let mut two = amnesia();
        two.powers.set(PowerId::Amnesia, SlotWire::Int, 2);
        assert!(!amnesia_is_exact(&two));
        let mut no_dominion = amnesia();
        no_dominion.fanouts.set_dominion(None);
        assert!(!amnesia_is_exact(&no_dominion));
        let mut both = amnesia();
        both.powers
            .set(PowerId::Sloth, SlotWire::Int, KNOWLEDGE_DEMON_SLOTH);
        assert!(!amnesia_is_exact(&both));
        assert!(amnesia_is_exact(&HotState::at_defaults()));
    }

    /// A Sloth with no Knowledge Demon is exact only under the Knowledge
    /// Demon Dominion, at the Dominion's amount, with its counter.
    #[test]
    fn a_dominion_sloth_is_exact_only_under_the_knowledge_demon_dominion() {
        let sloth = |dominion, amount, private: Option<i32>| {
            let mut state = HotState::at_defaults();
            state.fanouts.set_dominion(dominion);
            state.powers.set(PowerId::Sloth, SlotWire::Int, amount);
            if let Some(cards_played_this_turn) = private {
                assert!(state.fanouts.set_sloth(Some(SlothInstance {
                    cards_played_this_turn
                })));
            }
            state
        };
        let demon = Some(Dominion::KnowledgeDemon);
        assert!(knowledge_demon_dominion_powers_are_exact(&sloth(
            demon,
            3,
            Some(2)
        )));
        assert!(!knowledge_demon_dominion_powers_are_exact(&sloth(
            demon,
            2,
            Some(0)
        )));
        assert!(!knowledge_demon_dominion_powers_are_exact(&sloth(
            demon, 3, None
        )));
        assert!(!knowledge_demon_dominion_powers_are_exact(&sloth(
            None,
            3,
            Some(0)
        )));
        assert!(!knowledge_demon_dominion_powers_are_exact(&sloth(
            Some(Dominion::SoulFysh),
            3,
            Some(0)
        )));

        let mut mind_rot = HotState::at_defaults();
        mind_rot.fanouts.set_dominion(demon);
        mind_rot.powers.set(PowerId::MindRot, SlotWire::Int, 1);
        assert!(!knowledge_demon_dominion_powers_are_exact(&mind_rot));
    }
}

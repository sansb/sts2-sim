//! Card-step bodies for the `content/cards/fool_token.py` family — GENERATED ONCE, THEN OWNED BY HAND.
//!
//! PORT_PLAN.md D4. `sim/v0.114.0/engine/tools/generate_content.py`
//! created this file with a refusing stub per kind and will APPEND a stub for
//! any kind that later joins this family, but it never rewrites, reorders, or
//! removes what is already here: the bodies are hand-written ports and this
//! file is the wave PR's private edit surface.
//!
//! Filling a stub is a three-line contract:
//!
//! 1. replace the `Err(...)` body with the port of the cited Python branch;
//! 2. add the kind to [`IMPLEMENTED`] — the capability manifest and the
//!    admission gate are both derived from it (D6), so an unlisted body is
//!    unreachable. The source-derived family-triage gate also rejects a listed
//!    body that directly names its own `*KindNotModeled` refusal; focused crate
//!    tests remain the runtime evidence;
//! 3. leave the signature alone; [`super`]'s generated `match` calls it.

use super::StepCtx;
use crate::catalog::CompiledArg;
use crate::engine::EngineRefusal;
use crate::engine::damage::{apply_card_monster_debuff, apply_owner_strength};
use crate::hot::MiseryToken;
use crate::ids::{CardId, PowerId, StepKind};

/// The StepKinds this family implements.
///
/// Add a kind here in the same diff that fills its body — this
/// slice is the manifest's and the admission gate's only source of
/// truth for what this family can do (D6).
pub const IMPLEMENTED: &[StepKind] = &[
    StepKind::FoolTheHangedMan,
    StepKind::FoolDeath,
    StepKind::FoolStrength,
    // fool3b gen
    StepKind::FoolTheSun,
    // fool3b unread
    StepKind::FoolTheMagician,
    StepKind::FoolTheMoon,
    StepKind::FoolTheWorld,
    StepKind::FoolWheelOfFortune,
    // fool3b prim
    StepKind::FoolJudgement,
    StepKind::FoolTheTower,
    // fool3b hiero
    StepKind::FoolTheHierophant,
    StepKind::FoolTheShot,
    // v0.113.0 Fool part 4a (#4181): the cross-character pools.
    StepKind::FoolTheLovers,
    // fool4b autoplay
    StepKind::FoolTheDevil,
    StepKind::FoolTheFool,
];

/// `("fool_death", doom)` — Death: card-sourced DoomPower onto the target.
///
/// v0.113.0 `sts2.dll` (sha256 `d009478a…`) `Death/<OnPlay>d__7::MoveNext`
/// RVA `0x3e06a4`: a cosmetic `Cast` TriggerAnim (IL_003a-IL_0059), then
/// `PowerCmd.Apply<DoomPower>(choiceContext, cardPlay.Target,
/// Doom.BaseValue, owner creature, card, false)` (IL_00b4-IL_00e1) and
/// nothing else. v0.114.0: Doom is 66 (`get_CanonicalVars` `0xeb900`
/// IL_0001), 81 upgraded (`OnUpgrade` `0xeb967` IL_000c adds 15; v0.113.x was
/// 75 / 99). That is Scourge's command exactly, so this is
/// `templates::doom`'s body with Death's identities: the step's own
/// liveness gate, then the card-sourced debuff through the Artifact gate.
pub(crate) fn fool_death(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let amount = match (ctx.spec.identity.id, ctx.spec.identity.upgrade, ctx.args) {
        (CardId::Death, 0, [CompiledArg::I(66)]) => 66,
        (CardId::Death, 1, [CompiledArg::I(81)]) => 81,
        _ => return Err(EngineRefusal::MalformedArgs("fool_death")),
    };
    let target = ctx
        .target
        .ok_or(EngineRefusal::TargetMismatch { required: true })?;
    if !crate::engine::play::active_card_target_is_current(ctx.state, ctx.source_uid, target) {
        return Ok(());
    }
    if ctx.state.monsters.get(target).is_none_or(|m| m.hp <= 0) {
        return Ok(());
    }
    apply_card_monster_debuff(
        ctx.state,
        ctx.catalog,
        target,
        PowerId::Doom,
        MiseryToken::Doom,
        amount,
        ctx.events,
    )
}

/// `("fool_judgement", Threshold)` — execute a living target at or below
/// Threshold HP.
///
/// v0.113.0 `Judgement/<OnPlay>d__6::MoveNext` (`0x3f4614`): IL_0036-IL_0045
/// `if (cardPlay.Target.IsAlive)` and IL_004b-IL_006f `CurrentHp <=
/// Threshold.IntValue` (`bgt` skips), then audio/vfx (IL_0074-IL_00e1,
/// presentation) and IL_00e7-IL_00f6 `CreatureCmd.SetCurrentHp(target,
/// 0)`. Threshold 30 / 40 (`get_CanonicalVars` `0xf3093`, `OnUpgrade`
/// `0xf30f7` +10).
///
/// `CreatureCmd/<SetCurrentHp>d__24::MoveNext` (`0x447fd0`): a living
/// creature takes `SetCurrentHpInternal(0)` (IL_0053-IL_005e), and, since the
/// value changed and combat is in progress (IL_0064-IL_0081),
/// `Hook.AfterCurrentHpChanged` (IL_00fc); then, now dead (IL_0157-IL_0161),
/// `CreatureCmd.Kill(creature, false)` (IL_0164-IL_016a). It is not damage:
/// no damage hook runs. The v0.113.0 `AfterCurrentHpChanged` overriders are
/// `MeatOnTheBone` (`0x9e928`) and Red Skull (`0xa23c0`), which read only
/// their owner's HP (unchanged here), `Wuppy` (`0xa6a33`, its own pet only,
/// never an enemy target), `NecroMasteryPower` (`0xaed54`, the owner's Osty
/// only) and the `Crusher` (`0xbcfbf`) / `Rocket` (`0xc7b97`) monsters (a
/// hurt animation on their own creature). So the HP write's only effect is
/// the Kill, which is Doom's `CreatureCmd.Kill` of a creature already at 0:
/// `damage::finish_monster_death_with_catalog`, the death a lethal card hit
/// finishes with.
pub(crate) fn fool_judgement(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [threshold] = super::fool_shared::int_args(ctx, "fool_judgement")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    let monster = ctx
        .state
        .monsters
        .get(target)
        .ok_or(EngineRefusal::TargetMismatch { required: true })?;
    if monster.hp <= 0 || i64::from(monster.hp) > threshold {
        return Ok(());
    }
    ctx.state.monsters_mut()[target].hp = 0;
    crate::engine::damage::finish_monster_death_with_null_source_with_catalog(
        ctx.state,
        ctx.catalog,
        target,
        ctx.events,
    )
}

/// `("fool_strength", amount)` — the Strength tarot: owner StrengthPower.
///
/// v0.113.0 `sts2.dll` (sha256 `d009478a…`) `Strength/<OnPlay>d__7::MoveNext`
/// RVA `0x4102d4`: a cosmetic `PowerUp` TriggerAnim (IL_0025-IL_003f), then
/// `PowerCmd.Apply<StrengthPower>(choiceContext, owner creature,
/// StrengthPower.BaseValue, owner creature, card, false)` (IL_00a5-IL_00d1).
/// StrengthPower is 4 (`get_CanonicalVars` RVA `0xfe840`), +1 upgraded
/// (`OnUpgrade` RVA `0xfe89f`). The same owner-targeted command as Inflame
/// or Bulk Up, so the body is `shared::strength`'s: the IsEnding projection
/// first (the generic `PowerCmd.Apply` returns at `IsEnding`), then
/// [`apply_owner_strength`].
pub(crate) fn fool_strength(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let amount = match (ctx.spec.identity.id, ctx.spec.identity.upgrade, ctx.args) {
        (CardId::Strength, 0, [CompiledArg::I(4)]) => 4,
        (CardId::Strength, 1, [CompiledArg::I(5)]) => 5,
        _ => return Err(EngineRefusal::MalformedArgs("fool_strength")),
    };
    if crate::engine::damage::damage_combat_is_ending(ctx.state) {
        return Ok(());
    }
    apply_owner_strength(ctx.state, amount, ctx.events)
}

/// `("fool_the_devil",)` — Exhaust the whole Hand, then AutoPlay that many
/// cards from the top of Draw (Fool part 4b, #4181).
///
/// v0.113.0 `TheDevil/<OnPlay>d__3::MoveNext` (`0x413630`): snapshot
/// `Hand.Cards.ToList()` (IL_0024-IL_003b), `CardCmd.Exhaust(choiceContext,
/// card, false, false)` each in snapshot order (IL_0040-IL_00d2), then
/// `CardPileCmd.AutoPlayFromDrawPile(choiceContext, owner, cards.Count, Top
/// 2, false, <OnPlay>b__3_0)` (IL_00f8-IL_011d), where The Devil+ upgrades
/// each gathered card (`b__3_0` `0xfff75`;
/// `engine::play::the_devil_draw_top_auto_plays`). The count is the snapshot's
/// size whatever each Exhaust did. The card has no vars (`OnUpgrade`
/// `0xfff73` is an empty body).
///
/// Each Exhaust is Second Wind's: `CardCmd/<Exhaust>` returns at
/// `IsOverOrEnding` before its `CardPileCmd.Add` (the shared IsEnding
/// projection; `steps::ironclad_uncommon::continue_second_wind`), and the
/// card's exhaust listeners run through `draw::card_exhausted_return_only`.
/// This body owns no resumable cursor, so a Dark Embrace that can park its
/// draw ([`crate::engine::draw::ordinary_after_card_exhausted_owner_is_live`])
/// refuses by name, as does a snapshot member another Exhaust moved out of
/// Hand (native would exhaust it from its new pile).
pub(crate) fn fool_the_devil(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    if !ctx.args.is_empty() || ctx.spec.identity.id != CardId::TheDevil {
        return Err(EngineRefusal::MalformedArgs("fool_the_devil"));
    }
    let snapshot: Vec<u32> = ctx
        .state
        .piles
        .get(crate::hot::PileId::Hand)
        .as_slice()
        .iter()
        .map(|card| card.uid)
        .collect();
    if !snapshot.is_empty()
        && crate::engine::draw::ordinary_after_card_exhausted_owner_is_live(ctx.state, ctx.catalog)
    {
        return Err(EngineRefusal::PowerOrderNotModeled(
            "The Devil Exhaust with a parkable Dark Embrace draw",
        ));
    }
    for &uid in &snapshot {
        if crate::engine::damage::damage_combat_is_ending(ctx.state) {
            break;
        }
        let hand = ctx.state.piles.get(crate::hot::PileId::Hand).as_slice();
        let Some(index) = hand.iter().position(|card| card.uid == uid) else {
            return Err(EngineRefusal::PowerOrderNotModeled(
                "The Devil Exhaust of a card that left Hand",
            ));
        };
        let card = hand[index];
        crate::engine::draw::repair_card_play_after_physical_move(
            ctx.state,
            card,
            crate::hot::PileId::Hand,
            crate::hot::PileId::Exhaust,
        )?;
        let removed = ctx
            .state
            .piles
            .get_mut(crate::hot::PileId::Hand)
            .make_mut()
            .remove(index);
        debug_assert_eq!(removed, card);
        let result = crate::engine::draw::card_exhausted_return_only(
            ctx.state,
            ctx.catalog,
            removed,
            ctx.events,
        )?;
        if result == crate::engine::draw::CardExhaustedResult::Suspended {
            return Err(EngineRefusal::PowerOrderNotModeled(
                "The Devil Exhaust listener parked",
            ));
        }
    }
    crate::engine::play::the_devil_draw_top_auto_plays(ctx, snapshot.len())
}

/// `("fool_the_fool", Cards)` — AutoPlay `Cards` random playable Hand
/// cards, one live pick at a time (Fool part 4b, #4181).
///
/// v0.114.0 `TheFool/<OnPlay>d__5::MoveNext` (`0x41786c`); the loop, its
/// Hand filter (`<>c::<OnPlay>b__5_0` `0x41785a`), the
/// `StableShuffle(CombatCardSelection)` pick (v0.114.0 drops v0.113.1's
/// whole-Hand fallback) and the AutoPlay are
/// `engine::play::the_fool_hand_auto_plays`, which carries the IL. Cards
/// 2 / 3; the loop re-reads it from the live card. Under an
/// ActionReplay lifecycle the loop owns a resumable `hot::TheFoolLiveRecord`,
/// so a child that parks on a choice resumes at the next pass; outside one,
/// such a child refuses before it mutates anything.
pub(crate) fn fool_the_fool(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    match (ctx.spec.identity.id, ctx.spec.identity.upgrade, ctx.args) {
        (CardId::TheFool, 0, [CompiledArg::I(2)]) | (CardId::TheFool, 1, [CompiledArg::I(3)]) => {}
        _ => return Err(EngineRefusal::MalformedArgs("fool_the_fool")),
    }
    crate::engine::play::the_fool_hand_auto_plays(ctx)
}

/// `("fool_the_hanged_man", HpLoss)` — lose HP, then take an extra turn.
///
/// v0.113.0 `TheHangedMan/<OnPlay>d__5::MoveNext` (`0x413e88`): IL_0024-
/// IL_004e `CreatureCmd.Damage(choiceContext, owner creature, HpLoss
/// .BaseValue, props 14, this, cardPlay)` (the `hp_loss` step's command),
/// then IL_00a9-IL_00cc `PowerCmd.Apply<ExtraTurnPower>(owner creature,
/// One, owner creature, null)`. `ExtraTurnPower` is v0.111.0's
/// `AmbergrisPower` renamed, which the crate carries as the `ambergris`
/// fan-out counter (Type 1, Counter; its extra turn is taken in
/// `engine::turn`). `PowerCmd/<Apply>d__1`1` returns while the combat is
/// ending, so a lethal loss buys no turn; the Type-1
/// `AfterPowerAmountChanged` walk is inert for an owner-applied owner
/// power and is elided only on an exact listener set. HpLoss 6 / 3.
pub(crate) fn fool_the_hanged_man(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [hp_loss] = super::fool_shared::int_args(ctx, "fool_the_hanged_man")?;
    super::fool_shared::with_args(ctx, &[CompiledArg::I(hp_loss)], super::shared::hp_loss)?;
    if crate::engine::damage::damage_combat_is_ending(ctx.state) {
        return Ok(());
    }
    if !crate::engine::damage::player_type_one_listener_order_is_exact(ctx.state) {
        return Err(EngineRefusal::MalformedArgs(
            "The Hanged Man ExtraTurnPower AfterPowerAmountChanged order",
        ));
    }
    let amount = ctx
        .state
        .fanouts
        .ambergris()
        .checked_add(1)
        .ok_or(EngineRefusal::CounterOverflow("extra turn"))?;
    ctx.state.fanouts.set_ambergris(amount);
    Ok(())
}

/// `("fool_the_hierophant", Cards)` — `Cards` distinct Colorless cards into
/// Hand in one plural generated-card command.
///
/// v0.114.0 `TheHierophant/<OnPlay>d__5::MoveNext` (`0x417f9c`): IL_0026
/// `ModelDb.CardPool<ColorlessCardPool>`, IL_002b-IL_0041
/// `GetUnlockedCards(Owner.UnlockState, CardMultiplayerConstraint)`, then
/// IL_0046-IL_0070 `CardFactory.GetDistinctForCombat(owner, cards,
/// Cards.IntValue, CombatCardGeneration).ToList()` with no `Where` of its
/// own: the pool Bundle of Joy draws (`steps::neutral::
/// colorless_generation_pool`, one generation shuffle). Then ONE
/// `CardPileCmd.AddGeneratedCardsToCombat(list, Hand (2), owner, Bottom (1))`
/// (IL_0071-IL_007f): the plural command's single `IsInProgress` gate
/// (`history.over`) and then, per card in list order, the record-before-Add
/// transaction ([`crate::engine::cards::inject_generated_record_before_ending_bottom`],
/// Hand overflow to Discard card by card). Every result is a fresh L0 card.
/// v0.113.1 (`0x4142d0`) instead gave each card an
/// `AddThisTurnOrUntilPlayed(-1, false)` row (IL_0095-IL_009c) and added it
/// with its own singular `AddGeneratedCardToCombat` (IL_00a2-IL_00aa); both
/// are gone. Cards 3 / 4. The provenance gate is Bundle of Joy's
/// (`regent_uncommon::colorless_body_provenance_is_exact`): the pool needs a
/// recorded profile, an owner whose closure the boundary keys, solo, and a
/// live Generation stream. The whole body is rehearsed on a clone before it
/// commits.
pub(crate) fn fool_the_hierophant(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards] = super::fool_shared::int_args(ctx, "fool_the_hierophant")?;
    if !matches!((ctx.spec.identity.upgrade, cards), (0, 3) | (1, 4)) {
        return Err(EngineRefusal::MalformedArgs("fool_the_hierophant"));
    }
    if !crate::steps::regent_uncommon::colorless_body_provenance_is_exact(ctx.state, ctx.catalog) {
        return Err(EngineRefusal::MalformedArgs(
            "the hierophant generation provenance",
        ));
    }
    let count =
        usize::try_from(cards).map_err(|_| EngineRefusal::MalformedArgs("fool_the_hierophant"))?;
    fn apply(ctx: &mut StepCtx<'_>, count: usize) -> Result<(), EngineRefusal> {
        let pool = ctx.catalog.colorless_generation_pool();
        let shuffled = crate::engine::cards::shuffle_generation_slice(ctx.state, &pool)?;
        if ctx.state.history.over {
            return Ok(());
        }
        for id in shuffled.into_iter().take(count) {
            crate::engine::cards::inject_generated_record_before_ending_bottom(
                ctx.state,
                ctx.catalog,
                super::fool_shared::fresh(id),
                1,
                crate::hot::PileId::Hand,
                ctx.events,
            )?;
        }
        Ok(())
    }
    let mut probe = ctx.state.clone();
    let mut probe_events = Vec::new();
    let mut probe_ctx = StepCtx {
        state: &mut probe,
        catalog: ctx.catalog,
        spec: ctx.spec,
        source_uid: ctx.source_uid,
        target: ctx.target,
        selection: ctx.selection,
        x_value: ctx.x_value,
        args: ctx.args,
        events: &mut probe_events,
    };
    apply(&mut probe_ctx, count)?;
    apply(ctx, count)
}

/// The pool The Lovers draws for `owner` under the recorded `UnlockState`
/// ([`fool_the_lovers`]): every kept character pool but the owner's, unless
/// the owner's is the only one.
pub(crate) fn the_lovers_pool(
    recorded: &[&'static str],
    owner: crate::catalog::RewardPool,
) -> Vec<CardId> {
    crate::steps::neutral::unlocked_character_pools(recorded, Some(owner), None)
}

/// The identity one Lovers result is minted at: `CardCmd.Upgrade` (v0.113.0
/// RVA `0x148b34`) upgrades only an `IsUpgradable` card (IL_002c-IL_0032).
pub(crate) fn the_lovers_result(id: CardId, upgraded: bool) -> crate::catalog::CardIdentity {
    let base = crate::catalog::CardIdentity {
        id,
        upgrade: 0,
        enchantment: None,
    };
    if upgraded && crate::engine::cards::native_card_is_upgradable(base) {
        crate::catalog::CardIdentity { upgrade: 1, ..base }
    } else {
        base
    }
}

/// `fool_the_lovers` — fill the Hand from every other character's pool.
///
/// v0.113.0 `TheLovers/<OnPlay>d__3::MoveNext` (`0x414848`):
///
/// * IL_0020-IL_0035: `Owner.UnlockState.CharacterCardPools.ToList()`; when
///   it holds more than one pool (IL_0036-IL_003d) the owner's
///   `Character.CardPool` is removed (IL_003f-IL_0055). IL_0056-IL_0068
///   `SelectMany(GetUnlockedCards(Owner.UnlockState,
///   CardMultiplayerConstraint))` (`<OnPlay>b__3_0` RVA `0x100537`):
///   [`the_lovers_pool`] over the recorded `UnlockState` epochs.
/// * IL_0069-IL_0089: `count = CardPile.MaxCardsInHand - GetCards(Owner,
///   [Hand]).Count()` (The Lovers itself is in Play).
/// * IL_008b-IL_00a9: `CardFactory.GetForCombat(Owner, cards, count,
///   CombatCardGeneration)` (RVA `0x127ef0`): `FilterForCombat`, `ToList`,
///   `FilterForRun`, then `count` with-replacement `NextItem` draws
///   (IL_0032-IL_005e, the loop tests first, so none when `count <= 0`),
///   each one bounded draw ([`crate::engine::cards::sample_generation_slice`]).
/// * IL_00b0-IL_00f6: when The Lovers `IsUpgraded`, `CardCmd.Upgrade` on
///   every result ([`the_lovers_result`]); that command returns at once when
///   `CombatManager.IsEnding` (RVA `0x148b34` IL_000c-IL_0018), so on an
///   ending combat the results would stay L0. That case refuses by name.
/// * IL_00f7-IL_0101: one plural `AddGeneratedCardsToCombat(list, Hand 2,
///   Owner, true)`: per member, record, add, announce
///   ([`crate::engine::cards::inject_generated_record_before_ending_bottom`],
///   Crystalline Euphoria's transaction).
///
/// `get_CanonicalKeywords` (`0x1004ec`) is Exhaust; there are no dynamic
/// vars. Provenance: the recorded `UnlockState` (character availability and
/// row epochs), an owner, solo, and a live Generation stream. The whole body
/// is rehearsed on a clone before it commits.
pub(crate) fn fool_the_lovers(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    const PROVENANCE: &str = "the lovers generation provenance";
    if !ctx.args.is_empty() || !matches!(ctx.spec.identity.upgrade, 0 | 1) {
        return Err(EngineRefusal::MalformedArgs("fool_the_lovers"));
    }
    let Some(recorded) = ctx.catalog.wire_unlock_epochs() else {
        return Err(EngineRefusal::MalformedArgs(PROVENANCE));
    };
    let Some(owner) = ctx.state.reward_card_pool else {
        return Err(EngineRefusal::MalformedArgs(PROVENANCE));
    };
    if ctx.state.multiplayer_ally_key != 0
        || ctx.state.rng.is_vacant(crate::hot::RngStream::Generation)
    {
        return Err(EngineRefusal::MalformedArgs(PROVENANCE));
    }
    if ctx.state.history.over {
        return Err(EngineRefusal::MalformedArgs(
            "the lovers on an ending combat",
        ));
    }
    let pool = the_lovers_pool(recorded, owner);
    let upgraded = ctx.spec.identity.upgrade > 0;
    fn apply(ctx: &mut StepCtx<'_>, pool: &[CardId], upgraded: bool) -> Result<(), EngineRefusal> {
        let count = crate::engine::draw::MAX_CARDS_IN_HAND
            .saturating_sub(ctx.state.piles.get(crate::hot::PileId::Hand).len());
        let mut picks = Vec::with_capacity(count);
        for _ in 0..count {
            picks.push(crate::engine::cards::sample_generation_slice(
                ctx.state, pool,
            )?);
        }
        for id in picks {
            crate::engine::cards::inject_generated_record_before_ending_bottom(
                ctx.state,
                ctx.catalog,
                the_lovers_result(id, upgraded),
                1,
                crate::hot::PileId::Hand,
                ctx.events,
            )?;
        }
        Ok(())
    }
    let mut probe = ctx.state.clone();
    let mut probe_events = Vec::new();
    let mut probe_ctx = StepCtx {
        state: &mut probe,
        catalog: ctx.catalog,
        spec: ctx.spec,
        source_uid: ctx.source_uid,
        target: ctx.target,
        selection: ctx.selection,
        x_value: ctx.x_value,
        args: ctx.args,
        events: &mut probe_events,
    };
    apply(&mut probe_ctx, &pool, upgraded)?;
    apply(ctx, &pool, upgraded)
}

/// `("fool_the_magician", Repeat)` — gain orb slots, then channel that many
/// random orbs.
///
/// v0.113.0 `TheMagician/<OnPlay>d__7::MoveNext` (`0x414a18`): a cosmetic
/// `PowerUp` `TriggerAnim` (IL_002d-IL_004c), then IL_00a7-IL_00bc
/// `OrbCmd.AddSlots(owner, Repeat.IntValue)` (`orbs::add_slots`), then the
/// loop IL_0117-IL_01d0 `for (i = 0; i < Repeat.IntValue; i++)
/// OrbCmd.Channel(choiceContext, OrbModel.GetRandomOrb(RunRngSet
/// .CombatOrbGeneration).ToMutable(), owner)` — Chaos's serial random
/// Channel (`orbs::channel_random_loop`). Repeat 3 / 4 (`OnUpgrade`
/// `0x1005db` +1). A fight without a hydrated CombatOrbGeneration stream
/// refuses by name rather than draw from a default state.
pub(crate) fn fool_the_magician(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [repeat] = super::fool_shared::int_args(ctx, "fool_the_magician")?;
    let count = u32::try_from(repeat)
        .map_err(|_| EngineRefusal::MalformedArgs("fool_the_magician Repeat"))?;
    if ctx.state.rng.is_vacant(crate::hot::RngStream::CombatOrbs) {
        return Err(EngineRefusal::MalformedArgs(
            "The Magician without a CombatOrbGeneration stream",
        ));
    }
    let mut next = ctx.state.clone();
    let mut emitted = Vec::new();
    crate::engine::orbs::add_slots(&mut next, repeat)?;
    crate::engine::orbs::channel_random_loop(&mut next, ctx.catalog, count, &mut emitted)?;
    *ctx.state = next;
    ctx.events.extend(emitted);
    Ok(())
}

/// `("fool_the_moon",)` — fill the Hand with Shivs; The Moon+ upgrades them.
///
/// v0.113.0 `TheMoon/<OnPlay>d__5::MoveNext` (`0x414c48`): IL_001d-IL_003d
/// `count = CardPile.MaxCardsInHand - CardPile.GetCards(owner, [Hand (2)])
/// .Count()`, IL_003e-IL_004c `Shiv.CreateInHand(owner, count, CombatState,
/// null)`, then IL_00af-IL_00cc `if (IsUpgraded) foreach (shiv in returned)
/// CardCmd.Upgrade(shiv)`. That is Storm of Steel's plural-Shiv suffix
/// (`StormOfSteel/<OnPlay>d__3` `0x40fde0` IL_0126-IL_01b8: `CreateInHand`
/// with the frozen count, then the same upgrade walk only when upgraded),
/// `cards::inject_generated_storm_shivs`, without Storm's discard. The
/// played card is already in Play, so the count is the live hand space. The
/// catalog closes over the L0 Shiv, and the L1 Shiv for The Moon+.
pub(crate) fn fool_the_moon(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [] = super::fool_shared::int_args::<0>(ctx, "fool_the_moon")?;
    let upgrade = ctx.spec.identity.upgrade;
    if upgrade > 1 {
        return Err(EngineRefusal::MalformedArgs("fool_the_moon upgrade"));
    }
    let count = crate::engine::draw::MAX_CARDS_IN_HAND
        .saturating_sub(ctx.state.piles.get(crate::hot::PileId::Hand).len());
    crate::engine::cards::inject_generated_storm_shivs(
        ctx.state,
        ctx.catalog,
        count,
        upgrade,
        ctx.events,
    )
}

/// `("fool_the_shot", Damage)` — one arrow shot for a flat Damage.
///
/// v0.114.0 `TheShot::get_CanonicalVars` (`0x101293`): one `DamageVar(20,
/// props 40)` (IL_0001-IL_000a); `OnUpgrade` (`0x1012fb`) Damage +5.
/// `<OnPlay>d__11::MoveNext` (`0x418ca0`): `ThrowIfNull(cardPlay.Target)`
/// (IL_0021-IL_0030), `DamageCmd.Attack(Damage.BaseValue)` (IL_0036-IL_0045)
/// `.FromArrow()` (IL_004a) `.FromCard(cardPlay)` (IL_0056)
/// `.Targeting(target)` (IL_0066; the anim / sfx / vfx builders are
/// presentation), then `ArrowCmd.ShootArrowAtTarget(target, owner, cmd,
/// choiceContext)` (IL_00c2); nothing after it. v0.113.1 (`<OnPlay>d__13`
/// `0x41542c`) attacked for `CalculationBase + ExtraDamage *
/// CardsExhaustedByFlorescence`; v0.114.0 removes the counter, its
/// `BuffFromFlorescence` writer and the calculated var, so nothing can grow
/// The Shot's damage. Damage 20 / 25.
pub(crate) fn fool_the_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_the_shot")?;
    super::fool_shared::shoot_target(ctx, damage, 1).map(|_| ())
}

/// `("fool_the_sun", Cards, Energy)` — draw, gain Energy, then two Soot into
/// Draw at random positions.
///
/// v0.114.0 `TheSun/<OnPlay>d__7::MoveNext` (`0x419194`): IL_002d-IL_0049
/// `CardPileCmd.Draw(choiceContext, Cards.BaseValue, owner, false)`,
/// IL_00a5-IL_00bf `PlayerCmd.GainEnergy(Energy.IntValue, owner)`, then
/// IL_011a-IL_012d `CardPileCmd.AddToCombatAndPreview<Soot>(owner creature,
/// Draw (1), 2, owner, Random (3))` (literal count, no var). That command
/// (`<AddToCombatAndPreview>d__28`1::MoveNext` `0x441f9c`, identical to
/// v0.113.1's `0x43e174` up to metadata tokens) returns when the target's
/// player is dead (IL_0027-IL_0057), and otherwise awaits one
/// `AddGeneratedCardToCombat(CreateCard<Soot>(player), Draw, owner,
/// Random)` per count (IL_005e-IL_016a); the waits and `PreviewCardPileAdd`
/// after it are presentation. Each is its own singular command, one
/// Shuffle-stream index over `Draw.len + 1` ([`super::fool_shared::
/// generate_fresh_draw_random_serial`], Mighty Shield's shape). v0.113.1
/// (`0x41555c`) added one Soot to the bottom of Discard instead. Soot is the
/// inert generated Status Biiig Hug already adds. Cards 2 / 3, Energy 2 / 3.
pub(crate) fn fool_the_sun(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards, energy] = super::fool_shared::int_args(ctx, "fool_the_sun")?;
    super::fool_shared::draw(ctx, cards)?;
    super::fool_shared::gain_energy(ctx, energy)?;
    if ctx.state.hp <= 0 {
        return Ok(());
    }
    super::fool_shared::generate_fresh_draw_random_serial(ctx, CardId::Soot, 2)
}

/// `("fool_the_tower", CalculatedDamage, CalculationBase, ExtraDamage)` —
/// one attack of `CalculationBase + ExtraDamage * TotalFloor`.
///
/// v0.113.0 `TheTower::get_CanonicalVars` (`0x100b78`):
/// `CalculationBaseVar(0)` (IL_0013-IL_0019), `ExtraDamageVar(2)`
/// (IL_0020-IL_0027), `CalculatedDamageVar(props 8).WithMultiplier(
/// <b__4_0>)` (IL_002e-IL_0054); `OnUpgrade` (`0x100c2b`) ExtraDamage +1. The
/// multiplier `<>c::<get_CanonicalVars>b__4_0` (`0x415752`) is
/// `Owner.RunState.TotalFloor` (IL_0002-IL_0011), carried as the
/// `total_floor` player field ([`crate::hot::FanoutState::total_floor`]).
/// `<OnPlay>d__5::MoveNext` (`0x41576c`): IL_0036-IL_0040
/// `DamageCmd.Attack(CalculatedDamage)` (evaluated once, at the builder),
/// `FromCard`, `Targeting(cardPlay.Target)`, `Execute` (IL_0077); nothing
/// after. A document without the floor refuses by name.
pub(crate) fn fool_the_tower(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_calculated, base, extra] = super::fool_shared::int_args(ctx, "fool_the_tower")?;
    let floor =
        ctx.state
            .fanouts
            .total_floor()
            .ok_or(EngineRefusal::UntrackedCounterNotModeled(
                "The Tower: RunState.TotalFloor",
            ))?;
    let damage = extra
        .checked_mul(i64::from(floor))
        .and_then(|extra| extra.checked_add(base))
        .ok_or(EngineRefusal::CounterOverflow("fool_the_tower"))?;
    let target = super::fool_shared::enemy_target(ctx)?;
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )
}

/// `("fool_the_world", Cards)` — random Discard cards into Hand, up to the
/// hand space.
///
/// v0.113.0 `TheWorld/<OnPlay>d__5::MoveNext` (`0x415888`): IL_0020-IL_0054
/// `count = Math.Max(0, Math.Min(CardPile.MaxCardsInHand - Hand.Cards.Count,
/// Cards.IntValue))`; IL_005a-IL_0086 `Discard (3).Cards.TakeRandom(count,
/// RunRngSet.CombatCardSelection).ToList()`; IL_008f-IL_0093 one
/// `CardPileCmd.Add(list, Hand (2), Bottom (1), null, false)`.
/// `IEnumerableExtensions::TakeRandom` (`0x128799`) is `ToList`,
/// `UnstableShuffle(rng)`, `Take(count)` — no stable sort and no empty-list
/// guard, so the shuffle spends its one parent draw
/// (`rng::SHUFFLE_PARENT_DRAWS`) even for a zero count. This is Anointed's
/// shape (`steps::hand_cap`, `Anointed/<OnPlay>d__3` `0x3d14c0`
/// IL_0020-IL_0098: `TakeRandom` on the same stream, then the same `Add`) over
/// Discard with no filter; the `Add` moves nothing while combat is ending
/// (`CardPileCmd/<Add>`'s IsEnding gate, the shared projection). The count
/// never exceeds the hand space, so no card overflows. Cards 5 / 7.
pub(crate) fn fool_the_world(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    use crate::hot::{HotPile, PileId, RngStream, RngStreamState};
    let [cards] = super::fool_shared::int_args(ctx, "fool_the_world")?;
    let space = crate::engine::draw::MAX_CARDS_IN_HAND
        .saturating_sub(ctx.state.piles.get(PileId::Hand).len());
    let count = usize::try_from(cards.max(0))
        .map_err(|_| EngineRefusal::MalformedArgs("fool_the_world Cards"))?
        .min(space);
    let mut indices: Vec<usize> = (0..ctx.state.piles.get(PileId::Discard).len()).collect();
    let live = ctx.state.rng.get(RngStream::Sel);
    let mut rng = crate::rng::Xoshiro256StarStar {
        words: live.words,
        counter: live.counter,
    };
    rng.shuffle(&mut indices)
        .map_err(|_| EngineRefusal::CounterOverflow("The World shuffle"))?;
    ctx.state.rng.set(
        RngStream::Sel,
        RngStreamState {
            words: rng.words,
            counter: rng.counter,
        },
    );
    let chosen = &indices[..count.min(indices.len())];
    if crate::engine::damage::damage_combat_is_ending(ctx.state) || chosen.is_empty() {
        return Ok(());
    }
    let discard = ctx.state.piles.get(PileId::Discard).as_slice();
    let moved: Vec<_> = chosen.iter().map(|index| discard[*index]).collect();
    let remaining: Vec<_> = discard
        .iter()
        .copied()
        .enumerate()
        .filter_map(|(index, card)| (!chosen.contains(&index)).then_some(card))
        .collect();
    ctx.state
        .piles
        .set(PileId::Discard, HotPile::from_cards(remaining));
    ctx.state
        .piles
        .get_mut(PileId::Hand)
        .make_mut()
        .extend(moved.iter().copied());
    ctx.events.extend(
        moved
            .into_iter()
            .map(|card| crate::engine::Event::CardResolved {
                uid: card.uid,
                pile: PileId::Hand,
            }),
    );
    Ok(())
}

/// `("fool_wheel_of_fortune", Cards)` — discard the Hand and draw Cards, or
/// just draw Cards from an empty Hand.
///
/// v0.113.1 `sts2.dll` `WheelOfFortune/<OnPlay>d__5::MoveNext` (RVA
/// `0x41b8d8`): IL_0024-IL_003d `hand = Hand.Cards; if (hand.Count > 0)`
/// IL_003f-IL_0056 `CardCmd.DiscardAndDraw(choiceContext, hand,
/// Cards.IntValue)` (the command Calculated Gamble awaits with its own count:
/// the whole hand in hand order, then one Draw of `Cards`, then the Sly
/// batch — `engine::draw::discard_and_draw`); else IL_00b3-IL_00cf
/// `CardPileCmd.Draw(choiceContext, Cards.BaseValue, owner, false)`. Either
/// await is the body's tail: both continuations only take the result and
/// leave (IL_00ab-IL_00b0 `GetResult`, `br.s` to the exit; IL_0124-IL_012a
/// `GetResult`, `pop`, `leave.s`), and the play's own `choiceContext` is the
/// one handed to the command, so a choice begun inside the Draw pauses this
/// play. Cards 7 / 9 (`get_CanonicalVars` `0x103190` IL_0001, `OnUpgrade`
/// `0x1031eb` +2).
///
/// `CardCmd/<DiscardAndDraw>d__4::MoveNext` (RVA `0x43ae3c`) gates once on
/// `IsOverOrEnding` (IL_0029-IL_002e), moves and records each card
/// (`CardPileCmd.Add` IL_013b, `Hook.AfterCardDiscarded` IL_01c3), awaits the
/// one paired `CardPileCmd.Draw` (IL_0292, resumed at IL_02c1-IL_02ea), and
/// only then AutoPlays the collected Sly cards (IL_0321). That is the shape
/// of Calculated Gamble's paired program (#2667), so under this card's own
/// CardPlay frame the Draw runs as that owned tail (#4314): the discards
/// commit first, and the Draw may park across a Stratagem reshuffle choice or
/// a selecting Hellraiser Strike and return to the play without replaying
/// anything. The empty-Hand Draw is the same tail with no discard.
///
/// Without its own CardPlay frame the play keeps the synchronous command,
/// which cannot park. Only Hellraiser's AutoPlay of a selecting Strike and
/// Stratagem's `AfterShuffle` selection can make the Draw a player choice,
/// and neither power is installed by a discard listener, a drawn card's
/// AutoPlay or an `AfterCardDrawn` listener (the argument of
/// [`crate::engine::draw::centennial_puzzle_draw_one`]), so the synchronous
/// command refuses by name only while one of them is live. Before #4314 it
/// refused whenever the fight's static closure could reach either power,
/// which a Fool's generated-card pools always can.
///
/// Refused by name: a discarded effective-Sly card (its AutoPlay batch is a
/// Sly-discard parent the admission census does not list for this kind).
pub(crate) fn fool_wheel_of_fortune(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    use crate::hot::PileId;
    let [cards] = super::fool_shared::int_args(ctx, "fool_wheel_of_fortune")?;
    let hand = ctx.state.piles.get(PileId::Hand).as_slice().to_vec();
    let under_own_cardplay = matches!(
        ctx.state.frames.top(),
        Some(crate::frame::Frame::CardPlay { record })
            if ctx.state.frames.card_play(record).is_some_and(|owner| {
                owner.uid == ctx.source_uid
                    && owner.stage == crate::hot::CardPlayStage::Body
                    && !owner.pending_choice
            })
    );
    if under_own_cardplay {
        let count = u32::try_from(cards)
            .map_err(|_| EngineRefusal::MalformedArgs("fool_wheel_of_fortune Cards"))?;
        if !hand.is_empty() {
            if crate::engine::draw::card_cmd_discard_is_gated(ctx.state) {
                return Ok(());
            }
            refuse_wheel_sly_hand(ctx, &hand)?;
            let sly = crate::engine::draw::discard_cards_collect_sly(
                ctx.state,
                ctx.catalog,
                PileId::Hand,
                &hand,
                ctx.events,
            )?;
            if !sly.is_empty() {
                return Err(EngineRefusal::MalformedArgs(
                    "Wheel of Fortune DiscardAndDraw of a Sly card",
                ));
            }
        }
        let paired = crate::hot::GamblePaired {
            count,
            sly: Vec::new(),
        };
        // Suspended or complete, the Draw is the tail: an empty Sly batch
        // follows it either way, so there is nothing left to run here.
        crate::engine::play::draw_gamble_paired_tail(ctx, paired)?;
        return Ok(());
    }
    if hand.is_empty() {
        return super::fool_shared::draw(ctx, cards);
    }
    let count = usize::try_from(cards)
        .map_err(|_| EngineRefusal::MalformedArgs("fool_wheel_of_fortune Cards"))?;
    if ctx.state.powers.value(PowerId::Hellraiser) > 0
        || ctx.state.powers.value(PowerId::Stratagem) > 0
    {
        return Err(EngineRefusal::MalformedArgs(
            "Wheel of Fortune DiscardAndDraw with a suspending Draw hook",
        ));
    }
    refuse_wheel_sly_hand(ctx, &hand)?;
    crate::engine::draw::discard_and_draw(
        ctx.state,
        ctx.catalog,
        PileId::Hand,
        &hand,
        count,
        ctx.events,
    )
}

/// Wheel of Fortune's by-name Sly refusal, checked before any write.
fn refuse_wheel_sly_hand(
    ctx: &StepCtx<'_>,
    hand: &[crate::hot::HotCard],
) -> Result<(), EngineRefusal> {
    for card in hand {
        let spec = ctx
            .catalog
            .spec(card.atom)
            .ok_or(EngineRefusal::UnknownAtom(card.atom))?;
        if ctx.state.card_states.get(card.uid).is_sly(spec.sly) {
            return Err(EngineRefusal::MalformedArgs(
                "Wheel of Fortune DiscardAndDraw of a Sly card",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! #4314: Wheel of Fortune without its own CardPlay frame keeps the
    //! synchronous DiscardAndDraw, refusing by name only while a power that
    //! can park its Draw is live. The owned-tail arm is witnessed by
    //! `tests/wheel_of_fortune_paired_tail.rs`.

    use super::*;
    use crate::catalog::{CardIdentity, CatalogBuilder};
    use crate::hot::{HotCard, HotPile, HotState, PileId};
    use crate::powers::SlotWire;

    fn identity(id: CardId) -> CardIdentity {
        CardIdentity {
            id,
            upgrade: 0,
            enchantment: None,
        }
    }

    fn run(power: Option<PowerId>) -> (Result<(), EngineRefusal>, HotState) {
        let mut builder = CatalogBuilder::new();
        let wheel = builder.intern(identity(CardId::WheelOfFortune)).unwrap();
        let defend = builder.intern(identity(CardId::DefendSilent)).unwrap();
        let catalog = builder.build();
        let spec = *catalog.spec(wheel).unwrap();
        let card = |uid, atom| HotCard {
            uid,
            atom,
            flags: 0,
        };
        let mut state = HotState::at_defaults();
        state.hp = 80;
        state.monsters_mut().push(crate::hot::HotMonster::new(
            crate::ids::MonsterKind::Toadpole,
            50,
        ));
        state
            .piles
            .set(PileId::Play, HotPile::from_cards(vec![card(0, wheel)]));
        state
            .piles
            .set(PileId::Hand, HotPile::from_cards(vec![card(1, defend)]));
        state.piles.set(
            PileId::Draw,
            HotPile::from_cards(vec![card(2, defend), card(3, defend)]),
        );
        if let Some(power) = power {
            state.powers.set(power, SlotWire::Int, 1);
        }
        assert!(
            state.frames.top().is_none(),
            "no CardPlay frame owns the body"
        );
        let [step] = catalog.steps(&spec) else {
            panic!("one Wheel step");
        };
        let mut events = Vec::new();
        let result = fool_wheel_of_fortune(&mut StepCtx {
            state: &mut state,
            catalog: &catalog,
            spec: &spec,
            source_uid: 0,
            target: None,
            selection: None,
            x_value: 0,
            args: catalog.args(step.args),
            events: &mut events,
        });
        (result, state)
    }

    #[test]
    fn frameless_wheel_refuses_only_while_a_parking_power_is_live() {
        for power in [PowerId::Stratagem, PowerId::Hellraiser] {
            let (result, _) = run(Some(power));
            assert!(
                matches!(
                    result,
                    Err(EngineRefusal::MalformedArgs(
                        "Wheel of Fortune DiscardAndDraw with a suspending Draw hook"
                    ))
                ),
                "{power:?}: {result:?}"
            );
        }
        let (result, state) = run(None);
        result.unwrap();
        // The one Hand card was discarded, then the Draw of 7 took both Draw
        // cards and reshuffled the discarded Defend back into Hand.
        let mut hand: Vec<u32> = state
            .piles
            .get(PileId::Hand)
            .as_slice()
            .iter()
            .map(|card| card.uid)
            .collect();
        hand.sort_unstable();
        assert_eq!(hand, [1, 2, 3]);
        assert_eq!(state.history.discarded_cards_this_turn, 1);
    }
}

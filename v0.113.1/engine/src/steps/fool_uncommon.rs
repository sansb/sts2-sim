//! Card-step bodies for the `content/cards/fool_uncommon.py` family — GENERATED ONCE, THEN OWNED BY HAND.
//!
//! PORT_PLAN.md D4. `sim/v0.113.1/engine/tools/generate_content.py`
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
use crate::engine::EngineRefusal;
use crate::ids::{CardId, PowerId, StepKind};

/// The StepKinds this family implements.
///
/// Add a kind here in the same diff that fills its body — this
/// slice is the manifest's and the admission gate's only source of
/// truth for what this family can do (D6).
pub const IMPLEMENTED: &[StepKind] = &[
    // v0.113.0 Fool part 3c (#4181).
    StepKind::FoolChoKi,
    StepKind::FoolHiddenRoots,
    StepKind::FoolMotif,
    StepKind::FoolSongPath,
    StepKind::FoolViolentChord,
    StepKind::FoolTune,
    StepKind::FoolKiRest,
    StepKind::FoolSerratedArrows,
    StepKind::FoolArchery,
    StepKind::FoolRapidShot,
    StepKind::FoolHobblingShot,
    StepKind::FoolWahBlast,
    StepKind::FoolUproot,
    StepKind::FoolWrest,
    StepKind::FoolBrace,
    StepKind::FoolTimber,
    StepKind::FoolRhythmStrike,
    StepKind::FoolSteadyCadence,
    // fool3b arrows
    StepKind::FoolEpicRetrieval,
    StepKind::FoolWhistlingArrows,
    // fool3b select
    StepKind::FoolChoLimbs,
    StepKind::FoolRummage,
    // fool3b gen
    StepKind::FoolAnguish,
    StepKind::FoolPunchOfJoy,
    StepKind::FoolVitriol,
    // fool3b prim
    StepKind::FoolHarmonicShield,
    StepKind::FoolTrickShot,
    // fool3b shots
    StepKind::FoolBlossomShot,
    StepKind::FoolGrowth,
    StepKind::FoolYoga,
    // fool3b genpow
    StepKind::FoolAllIsWell,
    // v0.113.0 Fool part 3d (#4181).
    StepKind::FoolDislikeYou,
    StepKind::FoolCompost,
    // v0.113.0 Fool part 4a (#4181): the Fool owner pool.
    StepKind::FoolBlotOutTheSky,
    // fool4b autoplay
    StepKind::FoolEnrapture,
];

/// `("fool_all_is_well", AllIsWellPower)` — apply AllIsWellPower.
///
/// v0.113.0 `AllIsWell/<OnPlay>d__5::MoveNext` (`0x3d0f54`): IL_0024-IL_0050
/// `PowerCmd.Apply<AllIsWellPower>(owner creature, DynamicVars[
/// "AllIsWellPower"].BaseValue, owner creature, card, false)`, nothing else.
/// 4 / 5 (`get_CanonicalVars` `0xe4d19`, `OnUpgrade` `0xe4d77` +1). The power
/// is an `AfterCardGeneratedForCombat` listener, so it joins the owner's
/// local generated-power acquisition order (`engine::cards`'s walk; the
/// listener body is cited there).
pub(crate) fn fool_all_is_well(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    super::templates::apply_exact_ordered_player_power(
        ctx,
        "fool_all_is_well",
        crate::ids::PowerId::AllIsWell,
        &[
            (crate::ids::CardId::AllIsWell, 0, 4),
            (crate::ids::CardId::AllIsWell, 1, 5),
        ],
        super::templates::FanoutOrder::LocalGenerated,
    )
}

/// `("fool_anguish", CalculatedDamage, CalculationBase, ExtraDamage)` — one
/// attack for `CalculationBase + ExtraDamage * owner-created Sadness`.
///
/// v0.113.0 `Anguish/<OnPlay>d__5::MoveNext` (`0x3d1384`): IL_0021-IL_0077
/// `DamageCmd.Attack(CalculatedDamage).FromCard.Targeting(cardPlay.Target)
/// .Execute` (the hit fx are presentation). `get_CanonicalVars` (`0xe4ec0`)
/// builds `CalculationBaseVar(6)`, `ExtraDamageVar(6)` and a
/// `CalculatedDamageVar` whose multiplier (`<>c::<get_CanonicalVars>b__4_0`
/// `0x3d1310`) counts `CombatManager.History.Entries.OfType<
/// CardGeneratedEntry>()` with `Creator == card.Owner` and `Card is Sadness`
/// (`<>c__DisplayClass4_0::<get_CanonicalVars>b__1` `0x3d135c`): the
/// combat-long count `hot::FanoutState::fool_generated_sadness_combat`
/// carries. `CalculatedVar::Calculate` (`0x115850` IL_0054-IL_0070) is
/// `Base + Extra * multiplier`. Base and Extra 6 / 7 (`OnUpgrade` `0xe4f77`
/// +1 each). As every calculated attack here, a finished combat skips
/// before the operand is read (`shared::calculated_attack`).
pub(crate) fn fool_anguish(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_calculated, base, extra] = super::fool_shared::int_args(ctx, "fool_anguish")?;
    if ctx.state.history.over {
        return Ok(());
    }
    let target = super::fool_shared::enemy_target(ctx)?;
    let count = i64::from(ctx.state.fanouts.fool_generated_sadness_combat());
    let damage = extra
        .checked_mul(count)
        .and_then(|scaled| scaled.checked_add(base))
        .ok_or(EngineRefusal::CounterOverflow("fool_anguish"))?;
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )
}

/// `("fool_archery", AimPower)` — apply ArcheryPower.
///
/// v0.113.0 `Archery/<OnPlay>d__5::MoveNext` (`0x3d1908`): a cosmetic
/// `PowerUp` `TriggerAnim` (IL_002f-IL_0044), then IL_00d1
/// `PowerCmd.Apply<ArcheryPower>(owner, DynamicVars["AimPower"].BaseValue,
/// owner, card)`. The power's `AfterSideTurnStart` (Aim) is in
/// `engine::turn`. AimPower 4 / 5 (`OnUpgrade` `0xe527b`: +1).
pub(crate) fn fool_archery(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_archery")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Archery, amount, "fool_archery")
}

/// `("fool_blossom_shot", Damage)` — an arrow shot whose action gains
/// Stretch equal to the damage it dealt plus its overkill.
///
/// v0.113.0 `BlossomShot/<OnPlay>d__9::MoveNext` (`0x3d5318`): a dead
/// target skips everything (IL_0060-IL_006f); otherwise
/// `ArrowCmd.ShootArrowAtTarget(target, owner, choiceContext,
/// ActionToPerform, card)` (IL_009a), the caller-action overload
/// ([`crate::engine::damage::player_shoot_arrow_with_action`]). The action
/// (`<<OnPlay>g__ActionToPerform|0>d::MoveNext` `0x4c7230`) executes
/// `DamageCmd.Attack(Damage.BaseValue).FromCard(cardPlay).FromArrow()
/// .Targeting(target)` (IL_003c-IL_00b5; anim/sfx/vfx builders are
/// presentation), then `command.Results.SelectMany(b__9_1).Sum(b__9_2)`
/// (IL_0118-IL_0160; `b__9_1` `0x3d52ba` is the identity, `b__9_2`
/// `0x3d52bd` is `TotalDamage + OverkillDamage`) and
/// `PowerCmd.Apply<StretchPower>(owner, sum, owner, card)` (IL_0167-IL_0199,
/// [`crate::engine::stretch::apply_owner_stretch`]). Damage 11 / 14
/// (`get_CanonicalVars` `0xe69a6`, `OnUpgrade` `0xe6a0f` +3).
pub(crate) fn fool_blossom_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_blossom_shot")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    let mut tail = |state: &mut crate::hot::HotState,
                    results: &[crate::engine::damage::AttackDamageResult],
                    events: &mut Vec<crate::engine::Event>|
     -> Result<(), EngineRefusal> {
        let mut sum: i32 = 0;
        for result in results {
            sum = result
                .total_damage
                .checked_add(result.overkill_damage)
                .and_then(|value| sum.checked_add(value))
                .ok_or(EngineRefusal::CounterOverflow("fool_blossom_shot stretch"))?;
        }
        crate::engine::stretch::apply_owner_stretch(state, sum, events)
    };
    crate::engine::damage::player_shoot_arrow_with_action(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        target,
        damage,
        &mut tail,
        ctx.events,
    )
    .map(|_| ())
}

/// `fool_blot_out_the_sky` — one free Shoot card from the owner's pool.
///
/// v0.113.0 `BlotOutTheSky/<OnPlay>d__3::MoveNext` (`0x3d5480`):
/// `Owner.Character.CardPool.GetUnlockedCards(UnlockState,
/// CardMultiplayerConstraint)` (IL_0020-IL_0051) filtered to
/// `Tags.Contains(Shoot 9)` (`<>c::<OnPlay>b__3_0` `0x3d546e`), then
/// `CardFactory.GetDistinctForCombat(owner, list, 1, CombatCardGeneration)
/// .FirstOrDefault()` (IL_007a-IL_0095): one complete Generation shuffle of
/// [`crate::steps::neutral::owner_tag_generation_pool`], first result. A
/// non-null card is `SetToFreeThisTurn` (IL_009b-IL_009f) and added with
/// `AddGeneratedCardToCombat(card, Hand 2, owner, true)` (IL_00a4-IL_00ad):
/// [`crate::engine::cards::inject_generated_free_this_turn_bottom`], the
/// Distraction shape. An empty pool is the `FirstOrDefault` null and does
/// nothing (IL_009c `brfalse.s`). The body reads no upgrade-dependent value
/// (`OnUpgrade` `0xe6a7f` only lowers the cost) and never upgrades the result.
///
/// Provenance is Distraction's
/// ([`crate::engine::cards::owner_pool_profile_provenance_is_exact`]): an
/// owner, a recorded profile, solo, and a live Generation stream. The whole
/// body is rehearsed on a clone before it commits, as Distraction's is.
pub(crate) fn fool_blot_out_the_sky(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    if !ctx.args.is_empty() || !matches!(ctx.spec.identity.upgrade, 0 | 1) {
        return Err(EngineRefusal::MalformedArgs("fool_blot_out_the_sky"));
    }
    if !crate::engine::cards::owner_pool_profile_provenance_is_exact(ctx.state, ctx.catalog) {
        return Err(EngineRefusal::MalformedArgs(
            "blot out the sky generation provenance",
        ));
    }
    let owner = ctx
        .state
        .reward_card_pool
        .ok_or(EngineRefusal::MalformedArgs(
            "blot out the sky generation provenance",
        ))?;
    let pool = ctx.catalog.owner_tag_generation_pool(owner, "Shoot");
    fn apply(ctx: &mut StepCtx<'_>, pool: &[CardId]) -> Result<(), EngineRefusal> {
        let shuffled = crate::engine::cards::shuffle_generation_slice(ctx.state, pool)?;
        let Some(&id) = shuffled.first() else {
            return Ok(());
        };
        crate::engine::cards::inject_generated_free_this_turn_bottom(
            ctx.state,
            ctx.catalog,
            crate::catalog::CardIdentity {
                id,
                upgrade: 0,
                enchantment: None,
            },
            crate::hot::PileId::Hand,
            ctx.events,
        )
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
    apply(&mut probe_ctx, &pool)?;
    apply(ctx, &pool)
}

/// `("fool_brace", AimPower)` — X-cost: gain Aim X times.
///
/// v0.113.0 `Brace/<OnPlay>d__7::MoveNext` (`0x3d6f28`): a cosmetic PowerUp
/// `TriggerAnim`, `xValue = ResolveEnergyXValue()`, then the loop
/// `for (i = 0; i < xValue; i++) PowerCmd.Apply<AimPower>(owner,
/// DynamicVars["AimPower"].BaseValue, owner, card)` (`Brace::
/// get_HasEnergyCostX` true). Aim 8 / 11 per application.
pub(crate) fn fool_brace(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [aim] = super::fool_shared::int_args(ctx, "fool_brace")?;
    for _ in 0..ctx.x_value.max(0) {
        super::fool_shared::apply_aim(ctx, aim)?;
    }
    Ok(())
}

/// `("fool_cho_ki", Block)` — Block, then double Stretch.
///
/// v0.113.0 `ChoKi/<OnPlay>d__11::MoveNext` (`0x3db054`): a cosmetic Cast
/// `TriggerAnim` and `PlayMelodyVfx` for Cho (IL_00ba) and Ki (IL_0120),
/// then `stretchAmount = owner.GetPowerAmount<StretchPower>()` (IL_0189,
/// read before the gain), `CreatureCmd.GainBlock(owner, Block, cardPlay,
/// false)` IL_01b0, and when `stretchAmount > 0` (IL_020e-IL_0215)
/// `PowerCmd.Apply<StretchPower>(owner, stretchAmount, owner, card)` IL_0243.
/// Block 8 / 11. `ChoKi::get_GainsBlock` (`0xe8cb8`) is true, so a live
/// Stretch tracks this play and adds to its Block (`engine::stretch`).
pub(crate) fn fool_cho_ki(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block] = super::fool_shared::int_args(ctx, "fool_cho_ki")?;
    let stretch = ctx.state.powers.value(PowerId::Stretch);
    super::fool_shared::gain_block(ctx, block)?;
    if stretch > 0 {
        crate::engine::stretch::apply_owner_stretch(ctx.state, stretch, ctx.events)?;
    }
    Ok(())
}

/// `("fool_cho_limbs", Block)` — Block twice; the cost term lives in
/// `engine::play`.
///
/// v0.113.0 `ChoLimbs/<OnPlay>d__17::MoveNext` (`0x3db350`): a cosmetic Cast
/// `TriggerAnim` (IL_002d-IL_004c) and `PlayMelodyVfx(owner, Cho)`
/// (IL_00a7-IL_00b2, presentation), then the loop IL_010d-IL_01a9 (`i < 2`,
/// the literal at IL_01a8) of `CreatureCmd.GainBlock(owner, Block, cardPlay,
/// false)` (IL_0119-IL_0135). Block 5 / 7 (`OnUpgrade` `0xe8ebb` +2). The
/// card's own `TryModifyEnergyCostInCombat` (`0xe8e20`) is
/// `engine::play::fool_card_self_energy_cost`.
pub(crate) fn fool_cho_limbs(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block] = super::fool_shared::int_args(ctx, "fool_cho_limbs")?;
    for _ in 0..2 {
        super::fool_shared::gain_block(ctx, block)?;
    }
    Ok(())
}

/// `("fool_compost", Energy)` — apply CompostPower.
///
/// v0.113.0 `Compost/<OnPlay>d__7::MoveNext` (`0x3dd1c8`): a cosmetic
/// `PowerUp` `TriggerAnim` (IL_0025-IL_0044), then IL_009f-IL_00cc
/// `PowerCmd.Apply<CompostPower>(owner, DynamicVars.Energy.BaseValue, owner,
/// card)`. Energy 1 / 2 (`OnUpgrade` `0xe9ad7`).
///
/// `get_MultiplayerConstraint` (`0xe9a6c`) is `MultiplayerOnly`, which only
/// keeps the card out of a solo reward pool: `CardModel::CanPlay` never reads
/// it (see `engine::play::NATIVE_SOLO_PLAYABLE_CARDS`) and the card targets
/// Self, so a lone player plays it. The power's listener walks the owner's
/// living teammates, the owner included
/// ([`crate::engine::fool_powers::compost_after_enemy_death`]), so the body
/// is the same alone and in a party.
pub(crate) fn fool_compost(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_compost")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Compost, amount, "fool_compost")
}

/// `("fool_dislike_you", Damage, DislikeYouPower)` — an attack, then
/// `DislikeYouPower` on the same target.
///
/// v0.113.0 `DislikeYou/<OnPlay>d__5::MoveNext` (`0x3e3274`):
/// `ThrowIfNull(cardPlay.Target)` (IL_0027-IL_0037), `DamageCmd.Attack(
/// Damage.BaseValue).FromCard(card, cardPlay).Targeting(cardPlay.Target)
/// .WithHitFx(...).Execute` (IL_003c-IL_007f), then `PowerCmd.Apply<
/// DislikeYouPower>(choiceContext, cardPlay.Target, DislikeYouPower.
/// BaseValue, owner creature, card, false)` (IL_00da-IL_010d) on the ORIGINAL
/// `cardPlay.Target`: Debilitate's shape offset for offset, so the frozen
/// target identity rule of [`super::templates::stock_replaced_target_is_current`]
/// holds. Damage 8 / 9, DislikeYouPower 50 / 75 (`OnUpgrade` `0xec42f`).
///
/// `DislikeYouPower` (`get_Type` `0xaa633` Debuff 2, `get_StackType`
/// `0xaa636` Counter 1) is an ordinary Type-2 monster debuff: Artifact,
/// Unsettling Lamp and Misery's acquisition order through
/// [`crate::engine::damage::apply_card_monster_debuff`]. Its damage term is
/// in `engine::damage`'s attack fold, its expiry at the player's side end
/// in `engine::turn`.
pub(crate) fn fool_dislike_you(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage, amount] = super::fool_shared::int_args(ctx, "fool_dislike_you")?;
    let amount =
        i32::try_from(amount).map_err(|_| EngineRefusal::CounterOverflow("fool_dislike_you"))?;
    let target = super::fool_shared::enemy_target(ctx)?;
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )?;
    if !super::templates::stock_replaced_target_is_current(
        ctx.state,
        ctx.source_uid,
        target,
        "Dislike You Axebot Stock target identity",
    )? {
        return Ok(());
    }
    let Some(monster) = ctx.state.monsters.get(target) else {
        return Err(EngineRefusal::TargetMismatch { required: true });
    };
    if monster.powers.value(PowerId::DislikeYou) < 0 {
        return Err(EngineRefusal::MalformedArgs("Dislike You amount"));
    }
    if ctx.state.history.over || monster.hp <= 0 {
        return Ok(());
    }
    crate::engine::damage::apply_card_monster_debuff(
        ctx.state,
        target,
        PowerId::DislikeYou,
        crate::hot::MiseryToken::DislikeYou,
        amount,
        ctx.events,
    )
}

/// `("fool_enrapture", StretchPower, VigorPower)` — Vigor then Stretch on
/// an ally (Fool part 4b, #4181).
///
/// v0.113.0 `Enrapture/<OnPlay>d__7::MoveNext` (`0x3e63d4`):
/// `ThrowIfNull(cardPlay.Target)` (IL_002c-IL_003c), a cosmetic Cast
/// `TriggerAnim`, then `PowerCmd.Apply<VigorPower>(cardPlay.Target,
/// VigorPower, owner creature, card)` (IL_00bb-IL_00ee) and
/// `PowerCmd.Apply<StretchPower>` on the same target (IL_0149-IL_017c).
/// Vigor 6 / 9, Stretch 6 / 9 (`get_CanonicalVars` `0xed522`, `OnUpgrade`
/// `0xed59f`). The card is AnyAlly (`.ctor` `0xed4d7` target type 6).
///
/// Who can be the target:
///
/// * Solo, nobody. `CardModel::CanPlay` (`0x83a7c`) sets `NoLivingAllies`
///   for an AnyAlly card while `PlayerCreatures` holds at most one
///   (IL_0075-IL_00b1), so no manual play is offered
///   (`engine::play::card_is_solo_unplayable`), and `CardCmd/<AutoPlay>d__0`
///   (`0x43a1ec`) draws its AnyAlly target from the living Players other
///   than the owner (`<AutoPlay>b__0` `0x439cd2`, IL_0320-IL_036d), so an
///   AutoPlay routes the card unplayed (IL_037d-IL_0390), as
///   `play_card_with_work_inner` already does for every AnyAlly card. The
///   body never runs.
/// * In a party, a manual play may target the owner:
///   `CardModel::IsValidTarget` (`0x83b54`) accepts any living creature on the
///   owner's side for AnyAlly (IL_0056-IL_0077). Both powers are then
///   owner-applied owner Buffs ([`super::fool_shared::apply_owner_power`],
///   [`crate::engine::stretch::apply_owner_stretch`]).
/// * A remote ally target (a manual pick or an AutoPlay roll) would put both
///   powers on the teammate, whose powers this engine does not carry;
///   refused by name.
pub(crate) fn fool_enrapture(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [stretch, vigor] = super::fool_shared::int_args(ctx, "fool_enrapture")?;
    if crate::engine::allies::target_key(ctx)? != 0 {
        return Err(EngineRefusal::PowerOrderNotModeled(
            "Enrapture on a remote ally",
        ));
    }
    super::fool_shared::apply_owner_power(ctx, PowerId::Vigor, vigor, "fool_enrapture")?;
    let stretch =
        i32::try_from(stretch).map_err(|_| EngineRefusal::CounterOverflow("fool_enrapture"))?;
    crate::engine::stretch::apply_owner_stretch(ctx.state, stretch, ctx.events)
}

/// `("fool_epic_retrieval", Damage, Energy)` — an ordinary attack; its
/// Energy is the card's `AfterArrowDislodged` listener.
///
/// v0.113.0 `EpicRetrieval/<OnPlay>d__7::MoveNext` (`0x3e6b64`):
/// `ThrowIfNull(cardPlay.Target)` (IL_0021-IL_0030), then IL_0036-IL_0078
/// `DamageCmd.Attack(Damage.BaseValue).FromCard(cardPlay).Targeting(target)
/// .Execute` (no `FromArrow`); nothing after it. Damage 15 / 20 (`OnUpgrade`
/// `0xed978` +5). A dislodge this attack causes (the third hit on an
/// impaled target, or its death) names this card as the source, which
/// `engine::arrow_hooks::after_arrows_dislodged` answers with Energy.
pub(crate) fn fool_epic_retrieval(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage, _energy] = super::fool_shared::int_args(ctx, "fool_epic_retrieval")?;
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

/// `("fool_growth", CalculatedStretch, CalculationBase, CalculationExtra)` —
/// exhaust every Sadness in Hand, then gain `CalculationExtra` Stretch per
/// card exhausted.
///
/// v0.113.0 `Growth/<OnPlay>d__6::MoveNext` (`0x3edd88`): IL_0024-IL_0059
/// snapshot `Hand.Cards.Where(b__6_0).ToList()` (`<>c::<OnPlay>b__6_0`
/// `0x3edd7d` is `isinst Sadness`, every level), IL_0061-IL_0066 its
/// `cardCount`, then IL_006d-IL_00fb `CardCmd.Exhaust(choiceContext, card,
/// false, false)` per snapshot card in Hand order, then IL_0122-IL_015f
/// `PowerCmd.Apply<StretchPower>(owner, CalculationExtra.BaseValue *
/// cardCount, owner, card)` ([`crate::engine::stretch::apply_owner_stretch`]).
/// The count is the snapshot's, not the number actually exhausted.
/// CalculationExtra 4 / 6 (`OnUpgrade` `0xf0aef` +2); `CalculatedStretch`
/// and `CalculationBase` are display only.
///
/// Each `CardCmd.Exhaust` (`<Exhaust>d__6`) returns at `IsOverOrEnding`
/// before its pile Add, so a combat ending mid-walk leaves the rest in Hand
/// (Second Wind's gate, `steps::ironclad_uncommon::exhaust_nonattacks_block`).
/// A Dark Embrace that can suspend an exhaust would need a Growth-owned
/// resume cursor, which is not carried: refused by name.
pub(crate) fn fool_growth(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_calculated, _base, extra] = super::fool_shared::int_args(ctx, "fool_growth")?;
    let snapshot: Vec<u32> = ctx
        .state
        .piles
        .get(crate::hot::PileId::Hand)
        .as_slice()
        .iter()
        .filter(|card| {
            ctx.catalog
                .spec(card.atom)
                .is_some_and(|spec| matches!(spec.identity.id, CardId::Sadness))
        })
        .map(|card| card.uid)
        .collect();
    if !snapshot.is_empty()
        && crate::engine::draw::ordinary_after_card_exhausted_owner_is_live(ctx.state, ctx.catalog)
    {
        return Err(EngineRefusal::PowerOrderNotModeled(
            "Growth exhaust under a suspending Dark Embrace",
        ));
    }
    for uid in snapshot.iter().copied() {
        if crate::engine::damage::damage_combat_is_ending(ctx.state) {
            break;
        }
        let index = ctx
            .state
            .piles
            .get(crate::hot::PileId::Hand)
            .as_slice()
            .iter()
            .position(|card| card.uid == uid)
            .ok_or(EngineRefusal::CardNotInHand(uid))?;
        let Some(removed) = crate::engine::draw::detach_card_for_exhaust(
            ctx.state,
            crate::hot::PileId::Hand,
            index,
        )?
        else {
            break;
        };
        if crate::engine::draw::card_exhausted_return_only(
            ctx.state,
            ctx.catalog,
            removed,
            ctx.events,
        )? == crate::engine::draw::CardExhaustedResult::Suspended
        {
            return Err(EngineRefusal::PowerOrderNotModeled(
                "Growth exhaust under a suspending Dark Embrace",
            ));
        }
    }
    let count = i64::try_from(snapshot.len())
        .map_err(|_| EngineRefusal::CounterOverflow("fool_growth count"))?;
    let amount = extra
        .checked_mul(count)
        .and_then(|value| i32::try_from(value).ok())
        .ok_or(EngineRefusal::CounterOverflow("fool_growth"))?;
    crate::engine::stretch::apply_owner_stretch(ctx.state, amount, ctx.events)
}

/// `("fool_harmonic_shield", CalculatedBlock, CalculationBase,
/// CalculationExtra)` — Block of `Base + Extra * MelodiesThisTurn`.
///
/// v0.113.0 `HarmonicShield::get_CanonicalVars` (`0xf10e4`):
/// `CalculationBaseVar(0)` (IL_0013-IL_0019), `CalculationExtraVar(5)`
/// (IL_0020-IL_0027), `CalculatedBlockVar(props 8).WithMultiplier(<b__6_0>)`
/// (IL_002e-IL_0054), the props of every `BlockVar` card Block; `OnUpgrade`
/// (`0xf118f`) Extra +2. The multiplier (`<>c::<get_CanonicalVars>b__6_0`
/// `0x3ef25e`) is `MelodyCmd.MelodiesThisTurn(Owner)`.
/// `<OnPlay>d__7::MoveNext` (`0x3ef270`): a cosmetic Cast `TriggerAnim`
/// (IL_0025-IL_0044), then IL_009f-IL_00db `CreatureCmd.GainBlock(owner,
/// CalculatedBlock.Calculate(owner), CalculatedBlock.Props, cardPlay,
/// false)`. Harmonic Shield has no tag, so its own play adds no melody.
pub(crate) fn fool_harmonic_shield(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_calculated, base, extra] = super::fool_shared::int_args(ctx, "fool_harmonic_shield")?;
    let block = super::fool_shared::melody_calculated(ctx, base, extra, "fool_harmonic_shield")?;
    super::fool_shared::gain_block(ctx, block)
}

/// `("fool_hidden_roots", HiddenRootsPower)` — apply HiddenRootsPower.
///
/// v0.113.0 `HiddenRoots/<OnPlay>d__5::MoveNext` (`0x3f1310`): a cosmetic
/// `PowerUp` `TriggerAnim`, then IL_00d1 `PowerCmd.Apply<HiddenRootsPower>(
/// owner, DynamicVars["HiddenRootsPower"].BaseValue, owner, card)`. 3 / 4.
/// `HiddenRootsPower` (`get_Type` `0xace4f` Buff, `get_StackType` `0xace52`
/// Counter) applies Stretch at its owner's side start: the
/// `AfterSideTurnStart` carrier's `HiddenRoots` token in `engine::turn`,
/// which a first stack registers.
pub(crate) fn fool_hidden_roots(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_hidden_roots")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::HiddenRoots, amount, "fool_hidden_roots")
}

/// `("fool_hobbling_shot", Damage, Power)` — an arrow shot that, when it
/// shoots, applies Weak and Vulnerable to the target.
///
/// v0.113.0 `HobblingShot/<OnPlay>d__10::MoveNext` (`0x3f1660`):
/// `Attack(Damage).FromArrow().FromCard(...).Targeting(target)` and
/// IL_00ce `ArrowCmd.ShootArrowAtTarget`; IL_012b-IL_0131 leaves unless it
/// returned true; then IL_0136-IL_0169 `PowerCmd.Apply<WeakPower>(target,
/// Power, owner, card)` and `PowerCmd.Apply<VulnerablePower>(target, Power,
/// owner, card)`, in that order. Damage 13 / 14, Power 1 / 2.
pub(crate) fn fool_hobbling_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage, power] = super::fool_shared::int_args(ctx, "fool_hobbling_shot")?;
    if !super::fool_shared::shoot_target(ctx, damage, 1)? {
        return Ok(());
    }
    super::fool_shared::weak_target(ctx, power)?;
    super::fool_shared::vulnerable_target(ctx, power)
}

/// `("fool_ki_rest", Energy)` — Energy next turn, and a retained hand after
/// a Wah or Cho melody.
///
/// v0.113.0 `KiRest/<OnPlay>d__13::MoveNext` (`0x3f55e4`): the Ki
/// `PlayMelodyVfx` (IL_003c) and a `PowerUp` `TriggerAnim` (IL_00b6) are
/// presentation; IL_0127-IL_0143 `PowerCmd.Apply<EnergyNextTurnPower>(owner,
/// Energy.IntValue, owner, card)` (the `energy_next_turn` step's command);
/// then IL_01a2 `get_HasWahOrChoMelody` (`0xf370d`:
/// `MelodyCmd.PlayedWahThisTurn(owner) || PlayedChoThisTurn(owner)`) gates
/// IL_01ba-IL_01cc `PowerCmd.Apply<RetainHandPower>(owner, 1, owner,
/// card)` (the `retain_hand` step's command). Ki Rest carries only the Ki
/// tag, so its own play never answers the gate. Energy 5 / 6.
pub(crate) fn fool_ki_rest(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [energy] = super::fool_shared::int_args(ctx, "fool_ki_rest")?;
    super::fool_shared::with_args(
        ctx,
        &[crate::catalog::CompiledArg::I(energy)],
        super::shared::energy_next_turn,
    )?;
    let melody = ctx.state.fanouts.fool_melody();
    if melody.played_this_turn(crate::engine::melody::MelodyTag::Wah)
        || melody.played_this_turn(crate::engine::melody::MelodyTag::Cho)
    {
        super::fool_shared::with_args(
            ctx,
            &[crate::catalog::CompiledArg::I(1)],
            ki_rest_retain_hand,
        )?;
    }
    Ok(())
}

/// Ki Rest's `Apply<RetainHandPower>(owner, 1)`: the `retain_hand` body with
/// Ki Rest's identities.
fn ki_rest_retain_hand(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    super::templates::apply_exact_player_power(
        ctx,
        "fool_ki_rest retain hand",
        PowerId::RetainHand,
        &[(CardId::KiRest, 0, 1), (CardId::KiRest, 1, 1)],
    )
}

/// `("fool_motif", MotifPower)` — apply MotifPower.
///
/// v0.113.0 `Motif/<OnPlay>d__5::MoveNext` (`0x3fbe30`): a cosmetic `PowerUp`
/// `TriggerAnim`, then IL_00d1 `PowerCmd.Apply<MotifPower>(owner,
/// DynamicVars["MotifPower"].BaseValue, owner, card)`. MotifPower 1 at both
/// levels (the upgrade lowers the cost). Its `AfterCardPlayed` is
/// `engine::play::apply_fool_after_card_played`.
pub(crate) fn fool_motif(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_motif")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Motif, amount, "fool_motif")
}

/// `("fool_punch_of_joy", Damage)` — an ordinary attack, then one Sadness in
/// Hand, picked at random, becomes a Joy.
///
/// v0.113.0 `PunchOfJoy/<OnPlay>d__5::MoveNext` (`0x402d74`):
///
/// * IL_0028-IL_008f `DamageCmd.Attack(Damage).FromCard.Targeting(cardPlay
///   .Target).Execute` (attacker and hit fx are presentation).
/// * IL_00ed-IL_0103 `PileType.Hand.GetPile(owner).Cards.OfType<Sadness>()
///   .ToList()`, in Hand order; an empty list ends the body (IL_010a-IL_010f)
///   with no RNG draw.
/// * IL_0118-IL_012c `ListExtensions.StableShuffle(list,
///   RunRngSet.CombatCardSelection)`: `List.Sort` by `CardModel::CompareTo`
///   (model id, then upgrade level), then `UnstableShuffle`, one
///   `NextUnsignedLong` from the Selection stream seeding a child Fisher-Yates
///   ([`crate::rng::Xoshiro256StarStar::shuffle`]; `entry::opening` carries
///   the `StableShuffle` `0x1287b0` / `UnstableShuffle` `0x1287f0` cites).
///   Every member is a Sadness (`MaxUpgradeLevel` 0, `0xfae31`), so the sort
///   keys all tie; the tie permutation is the .NET introsort's
///   ([`crate::dotnet_sort::dotnet_list_sort_by_key`]).
/// * IL_0133-IL_014d `CardCmd.Transform(list[0], CreateCard<Joy>(owner),
///   style)`. The singular `<Transform>d__11` (`0x43b250`) hands one
///   `CardTransformation` to the plural `<Transform>d__13` (`0x43b364`), which
///   returns at `CombatManager.IsEnding` (IL_0035-IL_003f) before touching the
///   card: the shared IsEnding projection, after the shuffle has already
///   drawn. The plural body is
///   [`crate::engine::cards::bulk_transform_fixed_same_pile`] (Compact's).
///   Sadness is transformable: it overrides neither `IsRemovable` nor
///   `IsTransformable` (`CardModel::get_IsTransformable` `0x82a9c`).
///
/// Damage 13 / 17 (`OnUpgrade` `0xf8eab` +4).
pub(crate) fn fool_punch_of_joy(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_punch_of_joy")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )?;
    crate::engine::cards::normalize_card_identities(ctx.state)?;
    let mut sadness = Vec::new();
    for card in ctx.state.piles.get(crate::hot::PileId::Hand).as_slice() {
        let spec = ctx
            .catalog
            .spec(card.atom)
            .ok_or(EngineRefusal::UnknownAtom(card.atom))?;
        if matches!(spec.identity.id, CardId::Sadness) {
            sadness.push((*card, spec.identity.upgrade));
        }
    }
    if sadness.is_empty() {
        return Ok(());
    }
    if ctx.state.rng.is_vacant(crate::hot::RngStream::Sel) {
        return Err(EngineRefusal::MalformedArgs(
            "Punch of Joy Selection provenance",
        ));
    }
    let mut shuffled =
        crate::dotnet_sort::dotnet_list_sort_by_key(&sadness, |(_, upgrade)| *upgrade);
    let live = ctx.state.rng.get(crate::hot::RngStream::Sel);
    let mut rng = crate::rng::Xoshiro256StarStar {
        words: live.words,
        counter: live.counter,
    };
    rng.shuffle(&mut shuffled)
        .map_err(|_| EngineRefusal::CounterOverflow("Punch of Joy shuffle"))?;
    ctx.state.rng.set(
        crate::hot::RngStream::Sel,
        crate::hot::RngStreamState {
            words: rng.words,
            counter: rng.counter,
        },
    );
    if crate::engine::damage::damage_combat_is_ending(ctx.state) {
        return Ok(());
    }
    let (original, _) = shuffled[0];
    let frozen = [(original, ctx.state.card_states.get(original.uid))];
    crate::engine::cards::bulk_transform_fixed_same_pile(
        ctx.state,
        ctx.catalog,
        crate::hot::PileId::Hand,
        &frozen,
        super::fool_shared::fresh(CardId::Joy),
        ctx.events,
    )?;
    Ok(())
}

/// `("fool_rapid_shot", Damage, HitCount)` — one multi-hit arrow shot.
///
/// v0.113.0 `RapidShot/<OnPlay>d__9::MoveNext` (`0x404a58`):
/// `DamageCmd.Attack(Damage).WithHitCount(HitCount.IntValue).FromArrow()
/// .FromCard(...).Targeting(target)`, then `ArrowCmd.ShootArrowAtTarget`.
/// Damage 3, HitCount 3 / 4 (`OnUpgrade` `0xf98c7`).
pub(crate) fn fool_rapid_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage, hits] = super::fool_shared::int_args(ctx, "fool_rapid_shot")?;
    super::fool_shared::shoot_target(ctx, damage, hits).map(|_| ())
}

/// `("fool_rhythm_strike", CalculatedHits, CalculationBase, CalculationExtra,
/// Damage)` — an attack of `1 + MelodiesThisTurn` hits.
///
/// v0.113.0 `RhythmStrike/<OnPlay>d__8::MoveNext` (`0x406cbc`):
/// `DamageCmd.Attack(Damage).WithHitCount((int)CalculatedHits.Calculate(
/// target)).FromCard.Targeting(target).Execute`; the multiplier
/// `<>c::<get_CanonicalVars>` is `MelodyCmd.MelodiesThisTurn(owner)`; Base
/// and Extra are 1. Rhythm Strike carries only `Strike`, not a melody tag.
/// Damage 4 / 5.
pub(crate) fn fool_rhythm_strike(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_calculated, base, extra, damage] =
        super::fool_shared::int_args(ctx, "fool_rhythm_strike")?;
    let hits = super::fool_shared::melody_calculated(ctx, base, extra, "fool_rhythm_strike")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        hits,
        ctx.events,
    )
}

/// `("fool_rummage", Cards)` — draw, then one Sadness into Hand.
///
/// v0.113.0 `Rummage/<OnPlay>d__5::MoveNext` (`0x40786c`): IL_0025-IL_0041
/// `CardPileCmd.Draw(choiceContext, Cards.BaseValue, owner, false)`, then
/// IL_009d-IL_00b7 `CardPileCmd.AddGeneratedCardToCombat(CombatState
/// .CreateCard<Sadness>(owner), Hand (2), owner, Bottom (1))`. No selection.
/// The singular command (`<AddGeneratedCardToCombat>d__5` `0x43d8a0`) hands a
/// one-card list to the plural one at IL_0033, and the plural
/// `<AddGeneratedCardsToCombat>d__6` (`0x43d984`) gates only on
/// `CombatManager.IsInProgress` (IL_0039-IL_0043), which stays true while
/// the combat is ending: the record-before-ending transaction. Cards 3 / 4
/// (`OnUpgrade` `0xfac8b` +1). The catalog closes over the L0 Sadness
/// (`catalog`, `StepKind::FoolRummage`).
pub(crate) fn fool_rummage(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards] = super::fool_shared::int_args(ctx, "fool_rummage")?;
    super::fool_shared::draw(ctx, cards)?;
    crate::engine::cards::inject_generated_record_before_ending_bottom(
        ctx.state,
        ctx.catalog,
        crate::catalog::CardIdentity {
            id: CardId::Sadness,
            upgrade: 0,
            enchantment: None,
        },
        1,
        crate::hot::PileId::Hand,
        ctx.events,
    )
}

/// `("fool_serrated_arrows", SerratedArrowsPower)` — apply
/// SerratedArrowsPower.
///
/// v0.113.0 `SerratedArrows/<OnPlay>d__5::MoveNext` (`0x409b28`): a cosmetic
/// `PowerUp` `TriggerAnim`, then IL_00d1 `PowerCmd.Apply<
/// SerratedArrowsPower>(owner, DynamicVars["SerratedArrowsPower"].BaseValue,
/// owner, card)`. 25 / 50. Its multiplicative term is in `engine::damage`'s
/// attack fold.
pub(crate) fn fool_serrated_arrows(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_serrated_arrows")?;
    super::fool_shared::apply_owner_power(
        ctx,
        PowerId::SerratedArrows,
        amount,
        "fool_serrated_arrows",
    )
}

/// `("fool_song_path", SongPathPower)` — apply SongPathPower.
///
/// v0.113.0 `SongPath/<OnPlay>d__5::MoveNext` (`0x40d130`): no animation;
/// IL_0050 `PowerCmd.Apply<SongPathPower>(owner, DynamicVars["SongPathPower"]
/// .BaseValue, owner, card)`. 5 / 7. Its `AfterCardPlayed` is
/// `engine::play::apply_fool_after_card_played`.
pub(crate) fn fool_song_path(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_song_path")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::SongPath, amount, "fool_song_path")
}

/// `("fool_steady_cadence", CalculatedCards, CalculationBase,
/// CalculationExtra, Damage)` — an attack, then draw one card per melody
/// played this turn.
///
/// v0.113.0 `SteadyCadence/<OnPlay>d__6::MoveNext` (`0x40f49c`):
/// `DamageCmd.Attack(Damage).FromCard.Targeting(target).Execute`, then
/// `CardPileCmd.Draw(CalculatedCards.Calculate(target), owner)`, the
/// calculation read after the attack: `0 + 1 * MelodyCmd.MelodiesThisTurn(
/// owner)`. Damage 10 / 13.
pub(crate) fn fool_steady_cadence(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_calculated, base, extra, damage] =
        super::fool_shared::int_args(ctx, "fool_steady_cadence")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )?;
    let cards = super::fool_shared::melody_calculated(ctx, base, extra, "fool_steady_cadence")?;
    super::fool_shared::draw(ctx, cards)
}

/// `("fool_timber", Damage, OnKillDamage)` — an attack; a kill adds an
/// all-enemies attack.
///
/// v0.113.0 `Timber/<OnPlay>d__4::MoveNext` (`0x416480`): `DamageCmd.Attack(
/// Damage).FromCard.Targeting(target).Execute`; then
/// `command.Results.SelectMany(<>c::<OnPlay>b__4_0).Any(<>c::<OnPlay>b__4_1)`
/// (`0x416475`: `DamageResult.WasTargetKilled`) and, when any result killed
/// its target, `DamageCmd.Attack(DynamicVars["OnKillDamage"].BaseValue)
/// .FromCard.TargetingAllOpponents(CombatState).Execute`. Damage 20 / 25,
/// OnKillDamage 30 / 35.
pub(crate) fn fool_timber(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage, on_kill] = super::fool_shared::int_args(ctx, "fool_timber")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    let results = crate::engine::damage::player_attack_results_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )?;
    if results.iter().any(|result| result.was_target_killed) {
        crate::engine::damage::player_attack_all_from_card(
            ctx.state,
            (ctx.catalog, ctx.spec, ctx.source_uid),
            on_kill,
            1,
            ctx.events,
        )?;
    }
    Ok(())
}

/// `("fool_trick_shot", Damage)` — one arrow shot; the result route is the
/// card's own `GetResultLocationForCardPlay`.
///
/// v0.113.0 `TrickShot/<OnPlay>d__9::MoveNext` (`0x41727c`): the FoolishShot
/// command shape, IL_0045 `DamageCmd.Attack(Damage.BaseValue)`, IL_004a
/// `FromArrow`, IL_0056 `FromCard`, IL_0098 `Targeting(cardPlay.Target)`,
/// IL_00c2 `ArrowCmd.ShootArrowAtTarget`; nothing after it. Damage 12 / 15
/// (`OnUpgrade` `0x10170b` +3). The Discard-to-Hand route
/// (`GetResultLocationForCardPlay` `0x1016d8`) is
/// `engine::play::trick_shot_result_route`, frozen before this body.
pub(crate) fn fool_trick_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_trick_shot")?;
    super::fool_shared::shoot_target(ctx, damage, 1).map(|_| ())
}

/// `("fool_tune", Energy)` — apply TunePower.
///
/// v0.113.0 `Tune/<OnPlay>d__5::MoveNext` (`0x417698`): a cosmetic
/// `PowerUp` `TriggerAnim`, then IL_00b5-IL_00cc `PowerCmd.Apply<TunePower>
/// (owner, DynamicVars.Energy.BaseValue, owner, card)`. Energy 1 at both
/// levels (the upgrade lowers the cost). The power's `AfterSideTurnEnd`
/// (Free Card after a Ki melody) is the side-end carrier's `Tune` token in
/// `engine::turn`, which a first stack registers.
pub(crate) fn fool_tune(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_tune")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Tune, amount, "fool_tune")
}

/// `("fool_uproot", VulnerablePower)` — dislodge every arrow from an impaled
/// target, then apply Vulnerable.
///
/// v0.113.0 `Uproot/<OnPlay>d__7::MoveNext` (`0x41904c`): IL_003c-IL_0054
/// leaves the body unless `ArrowCmd.CreatureIsImpaledByPlayersArrow(target,
/// owner)`; then the loop IL_0059-IL_00e6 awaits `ArrowCmd.DislodgeArrow(
/// target, cardPlay.Player)` while the target is still impaled by the
/// player's arrow (condition at IL_00d0-IL_00e6, branching back to IL_0059);
/// then IL_00eb-IL_0119 `PowerCmd.Apply<VulnerablePower>(target,
/// VulnerablePower, owner, card)`. Vulnerable 3 / 4.
pub(crate) fn fool_uproot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [vulnerable] = super::fool_shared::int_args(ctx, "fool_uproot")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    if !super::fool_shared::target_is_impaled_by_player(ctx, target) {
        return Ok(());
    }
    while super::fool_shared::target_is_impaled_by_player(ctx, target) {
        super::fool_shared::dislodge_arrow(ctx, target)?;
    }
    super::fool_shared::vulnerable_target(ctx, vulnerable)
}

/// `("fool_violent_chord", ViolentChordPower)` — apply ViolentChordPower.
///
/// v0.113.0 `ViolentChord/<OnPlay>d__5::MoveNext` (`0x4196a4`): a cosmetic
/// `PowerUp` `TriggerAnim`, then IL_00d1 `PowerCmd.Apply<ViolentChordPower>(
/// owner, DynamicVars["ViolentChordPower"].BaseValue, owner, card)`. 9 / 12.
/// Its `AfterCardPlayed` is `engine::play::apply_fool_after_card_played`.
pub(crate) fn fool_violent_chord(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_violent_chord")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::ViolentChord, amount, "fool_violent_chord")
}

/// `("fool_vitriol", WeakPower)` — Weak on the target, then one Sadness into
/// Hand.
///
/// v0.113.0 `Vitriol/<OnPlay>d__5::MoveNext` (`0x419828`): a cosmetic Cast
/// `TriggerAnim` (IL_0042-IL_0061), then IL_00bc-IL_00e9
/// `PowerCmd.Apply<WeakPower>(choiceContext, cardPlay.Target, Weak.BaseValue,
/// owner creature, card, false)` (the existing `weak` step), then
/// IL_0148-IL_0162 `CardPileCmd.AddGeneratedCardToCombat(CreateCard<Sadness>
/// (owner), Hand (2), owner, Bottom (1))`, with no combat test between them.
/// Weak 2 / 3 (`OnUpgrade` `0x102577` +1).
pub(crate) fn fool_vitriol(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [weak] = super::fool_shared::int_args(ctx, "fool_vitriol")?;
    super::fool_shared::weak_target(ctx, weak)?;
    super::fool_shared::generate_fresh_bottom(ctx, CardId::Sadness, 1, crate::hot::PileId::Hand)
}

/// `("fool_wah_blast", Damage)` — an all-enemies attack that hits twice once
/// a Cho or Ki melody was played this turn.
///
/// v0.113.0 `WahBlast/<OnPlay>d__13::MoveNext` (`0x41a078`): IL_0026-IL_0031
/// `hitCount = HitsTwice ? 2 : 1`, read before anything else;
/// `WahBlast::get_HitsTwice` (`0x10287a`) is `MelodyCmd.PlayedChoThisTurn(
/// owner) || MelodyCmd.PlayedKiThisTurn(owner)`. Then `PlayMelodyVfx(owner,
/// Wah)` and a vfx (presentation) and IL_00c2-IL_00ff `DamageCmd.Attack(
/// Damage).WithHitCount(hitCount).FromCard.TargetingAllOpponents.Execute`.
/// Damage 14 / 18.
pub(crate) fn fool_wah_blast(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    use crate::engine::melody::MelodyTag;
    let [damage] = super::fool_shared::int_args(ctx, "fool_wah_blast")?;
    let melody = ctx.state.fanouts.fool_melody();
    let hits = if melody.played_this_turn(MelodyTag::Cho) || melody.played_this_turn(MelodyTag::Ki)
    {
        2
    } else {
        1
    };
    crate::engine::damage::player_attack_all_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        damage,
        hits,
        ctx.events,
    )
}

/// `("fool_whistling_arrows", Block)` — Block; the card's
/// `AfterArrowShot` returns it from Discard.
///
/// v0.113.0 `WhistlingArrows/<OnPlay>d__7::MoveNext` (`0x41baf8`):
/// IL_001e-IL_003a `CreatureCmd.GainBlock(owner, Block, cardPlay, false)`;
/// nothing after it. Block 3 / 4 (`OnUpgrade` `0x103353` +1). The listener
/// is `engine::arrow_hooks::after_arrow_shot`.
pub(crate) fn fool_whistling_arrows(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block] = super::fool_shared::int_args(ctx, "fool_whistling_arrows")?;
    super::fool_shared::gain_block(ctx, block)
}

/// `("fool_wrest", Cards)` — dislodge every arrow from an impaled target,
/// then draw.
///
/// v0.113.0 `Wrest/<OnPlay>d__7::MoveNext` (`0x41c330`): Uproot's shape —
/// IL_004d-IL_0054 leaves unless `CreatureIsImpaledByPlayersArrow(target,
/// owner)`, the IL_0059-IL_00e6 `DislodgeArrow` loop while it stays true,
/// then IL_00f2-IL_0108 `CardPileCmd.Draw(Cards.BaseValue, owner)`.
/// Cards 2 / 3.
pub(crate) fn fool_wrest(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards] = super::fool_shared::int_args(ctx, "fool_wrest")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    if !super::fool_shared::target_is_impaled_by_player(ctx, target) {
        return Ok(());
    }
    while super::fool_shared::target_is_impaled_by_player(ctx, target) {
        super::fool_shared::dislodge_arrow(ctx, target)?;
    }
    super::fool_shared::draw(ctx, cards)
}

/// `("fool_yoga", StretchPower)` — every living player on the owner's side
/// gains StretchPower.
///
/// v0.113.0 `Yoga/<OnPlay>d__7::MoveNext` (`0x41c840`): IL_0029-IL_0067
/// `teammates = CombatState.GetTeammatesOf(owner).Where(b__7_0).ToList()`
/// (`CombatState::GetTeammatesOf` `0x150ccf` is `GetCreaturesOnSide(side)`,
/// the owner included; `<>c::<OnPlay>b__7_0` `0x41c82a` is `c != null &&
/// c.IsAlive && c.IsPlayer`, so pets are out), a cosmetic `Cast`
/// `TriggerAnim` per teammate (IL_006d-IL_0149), then IL_014f-IL_017c the
/// plural `PowerCmd.Apply<StretchPower>(teammates, StretchPower, owner,
/// card)`, which is one single-target `Apply` per creature in order
/// (`PowerCmd/<Apply>d__0`1::MoveNext` `0x44ae94` IL_0037-IL_00fb). Solo the
/// list is the living owner alone (it is playing the card), so this is
/// [`crate::engine::stretch::apply_owner_stretch`]. A represented remote ally
/// that is alive would also gain it, and `hot::MultiplayerAllyState` carries
/// only a closed set of scalar power counters (Strength, temporary Strength
/// and Dexterity, Block, Draw Next Turn, One For All, Hammer Time), no power
/// collection and no `StretchPower/Data` slot, so that case stays refused by
/// name. A dead ally fails `b__7_0`'s `IsAlive` and is not a teammate here,
/// so the owner alone gains it.
/// StretchPower 6 / 8 (`get_CanonicalVars` `0x103a8c`, `OnUpgrade`
/// `0x103aeb` +2); `MultiplayerOnly` (`0x103a67`).
pub(crate) fn fool_yoga(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_yoga")?;
    if ctx.state.multiplayer_ally_key != 0 && ctx.state.fanouts.multiplayer_ally().alive {
        return Err(EngineRefusal::MalformedArgs(
            "Yoga StretchPower on a remote teammate",
        ));
    }
    let amount = i32::try_from(amount).map_err(|_| EngineRefusal::CounterOverflow("fool_yoga"))?;
    crate::engine::stretch::apply_owner_stretch(ctx.state, amount, ctx.events)
}

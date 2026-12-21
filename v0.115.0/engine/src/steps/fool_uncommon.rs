//! Card-step bodies for the `content/cards/fool_uncommon.py` family — GENERATED ONCE, THEN OWNED BY HAND.
//!
//! PORT_PLAN.md D4. `sim/v0.115.0/engine/tools/generate_content.py`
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
    StepKind::FoolQuiver,          // v0.114.0: moved from fool_rare (rarity)
    StepKind::FoolExplosiveArrows, // v0.114.0: moved from fool_rare (rarity)
    StepKind::FoolHeavyShot,       // v0.114.0: moved from fool_common (rarity)
    // v0.113.0 Fool part 3c (#4181).
    StepKind::FoolChoKi,
    StepKind::FoolHiddenRoots,
    StepKind::FoolSongPath,
    StepKind::FoolViolentChord,
    StepKind::FoolTune,
    StepKind::FoolKiRest,
    StepKind::FoolSerratedArrows,
    StepKind::FoolHobblingShot,
    StepKind::FoolWahBlast,
    StepKind::FoolUproot,
    StepKind::FoolWrest,
    StepKind::FoolBrace,
    // v0.114.0: Timber's single-context body (`AttackContextMode::Timber`).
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
        // v0.114.0 `AllIsWell::get_CanonicalVars` (`0xe57a1` IL_0001) is 4
        // and `OnUpgrade` (`0xe57ff` IL_0011) adds 2 (v0.113.x added 1).
        &[
            (crate::ids::CardId::AllIsWell, 0, 4),
            (crate::ids::CardId::AllIsWell, 1, 6),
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
/// `Base + Extra * multiplier`. Base and Extra 6 / 8: v0.115.0 (`sts2.dll`
/// `370a9fc5…`) `OnUpgrade` `0xe80fb` raises each by 2 (IL_000c,
/// IL_0021-IL_0022; was +1), `get_CanonicalVars` `0xe8044` unchanged. As every calculated attack here, a finished combat skips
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
/// [`crate::engine::stretch::apply_owner_stretch`]). Damage 14 / 18:
/// v0.115.0 (`sts2.dll` `370a9fc5…`) `get_CanonicalVars` `0xe9b2e` IL_0001
/// 14 (was 11), `OnUpgrade` `0xe9b97` IL_000c +4 (was +3).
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

/// `fool_blot_out_the_sky` — one free Shoot card from the Fool's pool.
///
/// v0.114.0 `BlotOutTheSky/<OnPlay>d__3::MoveNext` (`0x3d9370`):
/// `ModelDb.CardPool<FoolCardPool>()` (IL_0020) `.GetUnlockedCards(owner
/// UnlockState, CardMultiplayerConstraint)` (IL_0040) filtered to
/// `Tags.Contains(Shoot 9)` (`<>c::<OnPlay>b__3_0`, IL_0064), then
/// `CardFactory.GetDistinctForCombat(owner, list, 1, CombatCardGeneration)
/// .FirstOrDefault()` (IL_0087-IL_008c): one complete Generation shuffle of
/// [`crate::steps::neutral::owner_tag_generation_pool`], first result. A
/// non-null card is `SetToFreeThisTurn` (IL_0096) and added with
/// `AddGeneratedCardToCombat(card, Hand 2, owner, true)` (IL_00a4):
/// [`crate::engine::cards::inject_generated_free_this_turn_bottom`], the
/// Distraction shape. An empty pool is the `FirstOrDefault` null and does
/// nothing. The body reads no upgrade-dependent value and never upgrades the
/// result.
///
/// v0.113.x read `Owner.Character.CardPool` (`0x3d5830` IL_0021-IL_0031);
/// v0.114.0 always reads the Fool's pool, for every owner. The owner's
/// `UnlockState` is the account's epoch list, which the recorded profile
/// carries whole, so the Fool pool filtered by it is
/// `Catalog::owner_tag_generation_pool(RewardPool::Fool, "Shoot")` for any
/// owner (the boundary interns the same pool).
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
    let _ = owner;
    let pool = ctx
        .catalog
        .owner_tag_generation_pool(crate::catalog::RewardPool::Fool, "Shoot");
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
/// ([`crate::engine::fool_powers::compost_after_death`]), so the body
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
        ctx.catalog,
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
/// .Execute` (no `FromArrow`); nothing after it. Damage 16 / 21: v0.115.0
/// (`sts2.dll` `370a9fc5…`) `get_CanonicalVars` `0xf09a1` IL_0009 16 (was
/// 15), `OnUpgrade` +5 unchanged. A dislodge this attack causes (the third hit on an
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

/// `("fool_growth", Block)` — Block, then one random Hand Sadness becomes a
/// clone of this Growth.
///
/// v0.114.0 `Growth/<OnPlay>d__7::MoveNext` (`0x3f1b38`):
/// `CreatureCmd.GainBlock(owner creature, Block, cardPlay, false)`
/// (IL_0024-IL_0041), then the Hand Sadness list and its Selection-stream
/// `StableShuffle` (IL_009c-IL_00db,
/// [`super::fool_shared::shuffled_hand_sadness`]; an empty list leaves at
/// IL_00be-IL_00c0 with no draw), then `CardCmd.Transform(list[0],
/// this.CreateClone(), style 1)` (IL_00e1-IL_00ef), the singular command
/// handing one `CardTransformation` to the plural body, which returns at
/// `CombatManager.IsEnding` after the shuffle has drawn
/// ([`crate::engine::cards::bulk_transform_fixed_same_pile`]). Block 9 / 12
/// (v0.115.0 `sts2.dll` `370a9fc5…`: `get_CanonicalVars` `0xf3aad` IL_0001
/// 9, was 8; `OnUpgrade` `0xf3b0f` +3 unchanged); `get_GainsBlock`
/// (`0xf14a1`) is now true, so Growth is Nimble-eligible.
///
/// `CardModel::CreateClone` copies the played card as it stands: its
/// identity (upgrade and run enchantment) and every per-instance mutation.
/// The transform mints a fresh card of an identity, so the clone is exact
/// only when the live Growth carries no instance state beyond that identity
/// (a default side-table row, and no flag but the empty physical-slot bit);
/// any other Growth is refused by name rather than cloned without its state.
/// No `AfterCardEnteredCombat` listener the transform runs reads the clone
/// marker for a Growth (only Sovereign Blade's and Banshee's Cry's do).
///
/// v0.113.1 (`<OnPlay>d__6` `0x3ee138`) instead exhausted every Hand Sadness
/// and applied Stretch per card.
pub(crate) fn fool_growth(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block] = super::fool_shared::int_args(ctx, "fool_growth")?;
    super::fool_shared::gain_block(ctx, block)?;
    let shuffled = super::fool_shared::shuffled_hand_sadness(ctx, "Growth Selection provenance")?;
    let Some(original) = shuffled.first().copied() else {
        return Ok(());
    };
    if crate::engine::damage::damage_combat_is_ending(ctx.state) {
        return Ok(());
    }
    let source = ctx
        .state
        .piles
        .get(crate::hot::PileId::Play)
        .as_slice()
        .iter()
        .find(|card| card.uid == ctx.source_uid)
        .copied()
        .ok_or(EngineRefusal::MalformedArgs("Growth clone source"))?;
    let source_identity = ctx
        .catalog
        .spec(source.atom)
        .ok_or(EngineRefusal::UnknownAtom(source.atom))?
        .identity;
    if source_identity.id != CardId::Growth {
        return Err(EngineRefusal::MalformedArgs(
            "Growth clone of a modified card",
        ));
    }
    let frozen = [(original, ctx.state.card_states.get(original.uid))];
    crate::engine::cards::bulk_transform_cloned_same_pile(
        ctx.state,
        ctx.catalog,
        crate::hot::PileId::Hand,
        &frozen,
        source,
        ctx.events,
    )?;
    Ok(())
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
///
/// v0.115.0 (#4726) reworks it to `("fool_harmonic_shield", Block,
/// CalculatedBlockGains, CalculationBase, CalculationExtra)`, the level's
/// vars sorted by name: `get_CanonicalVars` (`0xf4104`) is `BlockVar(5,
/// props 8)` (IL_0013-IL_001b), `CalculationBaseVar(1)` (IL_0022-IL_0028),
/// `CalculationExtraVar(1)` (IL_002f-IL_0035) and `CalculatedVar(
/// "CalculatedBlockGains").WithMultiplier(<b__7_0>)` (IL_003c-IL_0066), the
/// multiplier `<>c::<get_CanonicalVars>b__7_0` (`0x40130e`) being
/// `MelodyCmd.MelodyCount(owner)` (IL_0007); `OnUpgrade` (`0xf41c3`) is
/// Block +2 (5 / 7). `<OnPlay>d__8::MoveNext` (`0x401320`): after the
/// cosmetic Cast `TriggerAnim`, `blockGains = (int)CalculatedBlockGains
/// .Calculate(owner)` = `1 + MelodyCount` is read ONCE (IL_009e-IL_00c9),
/// then the loop `for (i = 0; i < blockGains; i++)` (IL_00ce-IL_016d,
/// condition first at IL_0161) awaits `CreatureCmd.GainBlock(owner, Block,
/// cardPlay, false)` (IL_00da-IL_00f7): separate powered Block gains, each
/// with its own Dexterity / Frail fold and AfterBlockGained hook, as Cho
/// Limbs' two (`fool_cho_limbs`).
pub(crate) fn fool_harmonic_shield(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block, _calculated, base, extra] =
        super::fool_shared::int_args(ctx, "fool_harmonic_shield")?;
    let gains = super::fool_shared::melody_calculated(ctx, base, extra, "fool_harmonic_shield")?;
    for _ in 0..gains {
        super::fool_shared::gain_block(ctx, block)?;
    }
    Ok(())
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
/// owner, card)`, in that order. Damage 12 / 14, Power 1 / 2: v0.115.0
/// (`sts2.dll` `370a9fc5…`) `get_CanonicalVars` `0xf4f9f` IL_0009 12 (was
/// 13), `OnUpgrade` `0xf5023` IL_000c Damage +2 (was +1).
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
///
/// v0.115.0 (#4726): `get_HasWahOrChoMelody` (`0xf671c`) is
/// `MelodyCmd.HasWahMelody(owner) || HasChoMelody(owner)` (IL_0007,
/// IL_0014): Wah or Cho held since the last `LoseAll`
/// ([`crate::engine::melody::MelodySet::has_melody`]). Order unchanged.
pub(crate) fn fool_ki_rest(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [energy] = super::fool_shared::int_args(ctx, "fool_ki_rest")?;
    super::fool_shared::with_args(
        ctx,
        &[crate::catalog::CompiledArg::I(energy)],
        super::shared::energy_next_turn,
    )?;
    let melody = ctx.state.fanouts.fool_melody();
    if melody.has_melody(crate::engine::melody::MelodyTag::Wah)
        || melody.has_melody(crate::engine::melody::MelodyTag::Cho)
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

/// `("fool_punch_of_joy", Cards, Damage)` — an ordinary attack, then up to
/// `Cards` Sadness in Hand, picked at random, become Joy in one transform.
///
/// v0.114.0 `PunchOfJoy/<OnPlay>d__5::MoveNext` (`0x406cb4`):
///
/// * `DamageCmd.Attack(Damage).FromCard.Targeting(cardPlay.Target).Execute`
///   (IL_004c-IL_008f; attacker and hit fx are presentation).
/// * IL_00ed-IL_012c the Hand Sadness list and its Selection-stream
///   `StableShuffle` ([`super::fool_shared::shuffled_hand_sadness`]); an
///   empty list ends the body with no RNG draw.
/// * IL_0132-IL_0182: for each of `list.Take(Cards.IntValue)`, in shuffled
///   order, `CombatState.CreateCard<Joy>(owner)` (IL_016c) and a
///   `CardTransformation(sadness, joy)` added to a list; then ONE plural
///   `CardCmd.Transform(transformations, null, style 1)` (IL_019d-IL_01a0).
///   The plural `<Transform>d__13` returns at `CombatManager.IsEnding` before
///   touching a card: the shared IsEnding projection, after the shuffle has
///   already drawn. Its body is
///   [`crate::engine::cards::bulk_transform_fixed_same_pile`] (Compact's),
///   given the frozen Sadnesses in that same shuffled order (#4474): it
///   mints each Joy in that order, as IL_016c does, then
///   `<Transform>d__14::MoveNext` (`0x43f53c`) records each Sadness's
///   post-removal index (IL_0127-0194), `List.Sort`s the records by
///   `PileIndexSort` (`0x14a3d0`, IL_01be-01df) and inserts the Joys in
///   that sorted order (IL_03ea-03f9)
///   ([`crate::engine::cards::native_transform_insertion_order`]). Sadness
///   is transformable: it overrides neither `IsRemovable` nor
///   `IsTransformable`.
///
/// v0.113.1 (`0x403124`) transformed only `list[0]`. Cards 1 / 2, Damage
/// 14 / 16 (`get_CanonicalVars` `0xf9918`, `OnUpgrade` `0xf99b3`).
pub(crate) fn fool_punch_of_joy(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards, damage] = super::fool_shared::int_args(ctx, "fool_punch_of_joy")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )?;
    let shuffled =
        super::fool_shared::shuffled_hand_sadness(ctx, "Punch of Joy Selection provenance")?;
    if shuffled.is_empty() || crate::engine::damage::damage_combat_is_ending(ctx.state) {
        return Ok(());
    }
    let take = usize::try_from(cards.max(0))
        .map_err(|_| EngineRefusal::MalformedArgs("fool_punch_of_joy Cards"))?;
    let frozen: Vec<_> = shuffled
        .iter()
        .take(take)
        .map(|card| (*card, ctx.state.card_states.get(card.uid)))
        .collect();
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

/// `("fool_rhythm_strike", CalculatedHits, CalculationBase, CalculationExtra,
/// Damage)` — an attack of `1 + MelodiesThisTurn` hits.
///
/// v0.113.0 `RhythmStrike/<OnPlay>d__8::MoveNext` (`0x406cbc`):
/// `DamageCmd.Attack(Damage).WithHitCount((int)CalculatedHits.Calculate(
/// target)).FromCard.Targeting(target).Execute`; the multiplier
/// `<>c::<get_CanonicalVars>` is `MelodyCmd.MelodiesThisTurn(owner)`; Base
/// and Extra are 1. Rhythm Strike carries only `Strike`, not a melody tag.
/// Damage 4 / 5. v0.115.0 (#4726): the multiplier (`b__7_0` `0x418dbe`)
/// reads `MelodyCmd.MelodyCount(owner)` (IL_0007)
/// ([`super::fool_shared::melody_calculated`]).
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
/// `engine::play::apply_fool_after_card_played` (v0.115.0: the first Cho of
/// a melody, `IsFirstPlayOfMelody`, `0x39ac14` IL_0066).
pub(crate) fn fool_song_path(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_song_path")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::SongPath, amount, "fool_song_path")
}

/// `("fool_steady_cadence", CalculatedCards, CalculationBase,
/// CalculationExtra)` — draw one card per melody held, then lose every
/// melody.
///
/// v0.115.0 (#4726) reworks the card. `.ctor` (`0x1011e3`) is `CardModel(0,
/// Skill 2, Uncommon 3, Self 1)` (IL_0002-IL_0005; v0.114.0 was a 1-cost
/// AnyEnemy Attack), `get_CanonicalKeywords` (`0x1011f0`) is `[Exhaust]` and
/// `OnUpgrade` (`0x1012e3`) removes it; `get_CanonicalVars` (`0x101234`)
/// keeps `CalculationBase` 0, `CalculationExtra` 1 and `CalculatedCards`
/// (the Damage var is gone) with the multiplier `<>c::<get_CanonicalVars>
/// b__7_0` (`0x4215ea`) = `MelodyCmd.MelodyCount(owner)` (IL_0007).
/// `<OnPlay>d__8::MoveNext` (`0x4215fc`): a cosmetic Cast `TriggerAnim`
/// (IL_0024-IL_0099), `cards = CalculatedCards.Calculate(owner)` = `0 + 1 *
/// MelodyCount` (IL_009e-IL_00c3), `CardPileCmd.Draw(choiceContext, cards,
/// owner, false)` (IL_00c4-IL_012c), then `MelodyCmd.LoseAll(owner)`
/// (IL_012d-IL_0133): the count is read before the reset. Steady Cadence
/// carries no melody tag, so its own start adds nothing to `Held`.
///
/// The Draw is the Fool cards' shared no-result Draw
/// ([`super::fool_shared::draw`]); a persisted CardPlay frame whose Draw
/// could park refuses there (`ContinuationNotModeled`), as Rummage's Draw
/// with its own suffix does, so `LoseAll` never runs ahead of a parked Draw.
pub(crate) fn fool_steady_cadence(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_calculated, base, extra] = super::fool_shared::int_args(ctx, "fool_steady_cadence")?;
    let cards = super::fool_shared::melody_calculated(ctx, base, extra, "fool_steady_cadence")?;
    super::fool_shared::draw(ctx, cards)?;
    crate::engine::melody::lose_all(ctx.state)
}

/// `("fool_timber", Damage, OnKillDamage)` — one attack context: the
/// target's hit, then on a kill one OnKillDamage hit on every hittable enemy.
///
/// v0.114.0 `Timber/<OnPlay>d__4::MoveNext` (`0x41a0bc`) no longer issues
/// two `DamageCmd.Attack` commands (v0.113.1). After `ThrowIfNull(cardPlay.
/// Target)` (IL_0035-IL_0044) and a cosmetic `TriggerAnim` / vfx / sfx, it
/// opens ONE `AttackCommand.CreateContextAsync(CombatState, choiceContext,
/// cardPlay)` (IL_00f5-IL_0107), deals `CreatureCmd.Damage(choiceContext,
/// cardPlay.Target, Damage.BaseValue, ValueProp 8, card, cardPlay)`
/// (IL_0188-IL_01b1) and `context.AddHit`s its results (IL_0210-IL_021f);
/// when any result `WasTargetKilled` (`<>c::<OnPlay>b__4_0` `0x41a0aa`,
/// IL_0224-IL_0249) it snapshots `GetOpponentsOf(owner).Where(IsHittable)`
/// (`<>c::<OnPlay>b__4_1` `0x41a0b2`, IL_024e-IL_028d) and deals one list
/// `CreatureCmd.Damage(choiceContext, targets, OnKillDamage, ValueProp 8,
/// owner creature, card, cardPlay, ModifyDamageHookType 14)`
/// (IL_02d0-IL_0302), `AddHit` again (IL_036d), then disposes the context
/// (IL_0395): one Before/AfterAttack pair, one Vigor / Gigantification
/// binding over both hits. That is
/// [`crate::engine::damage::player_timber`] (`AttackContextMode::Timber`).
/// Damage 22 / 27, OnKillDamage 30 / 35 (v0.115.0 `sts2.dll` `370a9fc5…`:
/// `get_CanonicalVars` `0x103f58` IL_0009 22, was 20; `OnUpgrade`
/// `0x103fdf` +5 / +5 unchanged); the step's arguments are pinned to those.
/// v0.115.0 also gives OnKillDamage's DamageVar ValueProp 72 (Move | IsAoe,
/// IL_0025), display only: the unchanged `<OnPlay>d__4` (`0x42850c`) passes
/// the literal ValueProp 8 to both `CreatureCmd.Damage` calls (IL_01a9,
/// IL_02ed).
pub(crate) fn fool_timber(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage, on_kill] = super::fool_shared::int_args(ctx, "fool_timber")?;
    if !matches!(
        (
            ctx.spec.identity.id,
            ctx.spec.identity.upgrade,
            damage,
            on_kill
        ),
        (CardId::Timber, 0, 22, 30) | (CardId::Timber, 1, 27, 35)
    ) {
        return Err(EngineRefusal::MalformedArgs("fool_timber"));
    }
    let target = super::fool_shared::enemy_target(ctx)?;
    crate::engine::damage::player_timber(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        target,
        (damage, on_kill),
        ctx.events,
    )
}

/// `("fool_trick_shot", Cards, Damage)` — one arrow shot; draw when an arrow
/// fired.
///
/// v0.114.0 `TrickShot/<OnPlay>d__9::MoveNext` (`0x41b140`):
/// `ThrowIfNull(cardPlay.Target)` (IL_0028-IL_0037), `DamageCmd.Attack(
/// Damage.BaseValue)` (IL_003d-IL_004c) `.FromArrow()` (IL_0051)
/// `.FromCard(cardPlay)` (IL_005d) `.Targeting(target)` (IL_009f; the
/// builders between are presentation), `shot = await
/// ArrowCmd.ShootArrowAtTarget(target, owner, cmd, choiceContext)`
/// (IL_00b1-IL_00c9, `Task<bool>`), and when `shot` (IL_012b-IL_012c)
/// `CardPileCmd.Draw(choiceContext, Cards.BaseValue, owner, false)`
/// (IL_012e-IL_014b). Cards 2 / 3, Damage 13 / 15 (v0.115.0 `sts2.dll`
/// `370a9fc5…` `get_CanonicalVars` `0x104518` IL_0009 13, was 12;
/// `OnUpgrade` `0x104593` unchanged). v0.113.1 discarded the bool and
/// instead returned the card to Hand through its own
/// `GetResultLocationForCardPlay` (`0x101790`), which v0.114.0 removes (the
/// result route is the base Discard; `engine::play` no longer rewrites it).
pub(crate) fn fool_trick_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards, damage] = super::fool_shared::int_args(ctx, "fool_trick_shot")?;
    if super::fool_shared::shoot_target(ctx, damage, 1)? {
        super::fool_shared::draw(ctx, cards)?;
    }
    Ok(())
}

/// `("fool_tune", TunePower)` — apply TunePower.
///
/// v0.115.0 (#4726): `.ctor` (`0x10465b`) cost 1 -> 2 (IL_0002);
/// `get_CanonicalVars` (`0x1046a0`) is `PowerVar<TunePower>(8)` where
/// v0.114.0 had `CardsVar(1)`, `OnUpgrade` (`0x1046ff`) +3 (8 / 11), and
/// `<OnPlay>d__5::MoveNext` (`0x429a38`) applies `DynamicVars["TunePower"]
/// .IntValue` (IL_00b5-IL_00d6). The power now grants Aim on the first Ki of
/// a melody (`engine::play::apply_fool_after_card_played`).
///
/// v0.114.0 `Tune/<OnPlay>d__5::MoveNext` (RVA `0x41b5e8`): a cosmetic
/// `PowerUp` `TriggerAnim` (IL_0025-IL_0044), then IL_00a5-IL_00cc
/// `PowerCmd.Apply<TunePower>(owner, DynamicVars.Cards.BaseValue, owner,
/// card)`; the amount now reads `Cards` (IL_00b5, `get_CanonicalVars`
/// `CardsVar(1)`, regenerated as 1 / 2) where v0.113.x read `Energy`. The
/// power no longer listens on `AfterSideTurnEnd` (the Free Card grant and its
/// side-end token are gone); a first stack joins the `AfterCardPlayed`
/// ledger as `AfterCardPlayedPowerToken::Tune`, whose body is
/// `engine::play::tune_after_card_played`.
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
/// v0.115.0 (#4726): `.ctor` (`0x1053ae`) cost 1 -> 0 (IL_0002), 7 / 9 per
/// the regenerated rows; the power hits one random enemy on the first Wah
/// of a melody.
pub(crate) fn fool_violent_chord(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_violent_chord")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::ViolentChord, amount, "fool_violent_chord")
}

/// `("fool_vitriol", Cards, WeakPower)` — Weak on the target, then `Cards`
/// Sadness into Hand.
///
/// v0.114.0 `Vitriol/<OnPlay>d__5::MoveNext` (`0x41d908`): `ThrowIfNull(
/// cardPlay.Target)` (IL_002d-IL_003c), a cosmetic Cast `TriggerAnim`
/// (IL_0042-IL_0061), then `PowerCmd.Apply<WeakPower>(choiceContext,
/// cardPlay.Target, Weak.BaseValue, owner creature, card, false)`
/// (IL_00c2-IL_00e9, the existing `weak` step), then a list of
/// `Cards.BaseValue` fresh `CombatState.CreateCard<Sadness>(owner)` (loop
/// IL_014d-IL_0186) and ONE `CardPileCmd.AddGeneratedCardsToCombat(list, Hand
/// (2), owner, Bottom (1))` (IL_0189-IL_0196), with no combat test between
/// them ([`super::fool_shared::generate_fresh_bottom`]). v0.113.1
/// (`0x419bd8`) added exactly one Sadness with the singular command. Cards 2,
/// Weak 2 / 3 (`get_CanonicalVars` `0x102f45`, `OnUpgrade` `0x102ff3`).
pub(crate) fn fool_vitriol(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards, weak] = super::fool_shared::int_args(ctx, "fool_vitriol")?;
    super::fool_shared::weak_target(ctx, weak)?;
    super::fool_shared::generate_fresh_bottom(ctx, CardId::Sadness, cards, crate::hot::PileId::Hand)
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
///
/// v0.115.0 (#4726): `get_HitsTwice` (`0x10580e`) is `MelodyCmd
/// .HasChoMelody(owner) || HasKiMelody(owner)` (IL_0007, IL_0014): Cho or Ki
/// held since the last `LoseAll`.
pub(crate) fn fool_wah_blast(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    use crate::engine::melody::MelodyTag;
    let [damage] = super::fool_shared::int_args(ctx, "fool_wah_blast")?;
    let melody = ctx.state.fanouts.fool_melody();
    let hits = if melody.has_melody(MelodyTag::Cho) || melody.has_melody(MelodyTag::Ki) {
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

/// `("fool_explosive_arrows", ExplosiveArrowsPower)` — gain Explosive
/// Arrows.
///
/// v0.113.0 `ExplosiveArrows/<OnPlay>d__5::MoveNext` (`0x3e7730`): a
/// cosmetic `NPowerUpVfx` (IL_001e-IL_0028), then IL_002f-IL_0061
/// `PowerCmd.Apply<ExplosiveArrowsPower>(owner, DynamicVars[
/// "ExplosiveArrowsPower"].BaseValue, owner, card)`. Its `AfterArrowImpaled`
/// is `engine::arrow_hooks::after_arrow_impaled`.
/// v0.114.0 moves this card to `fool_uncommon` (rarity Rare -> Uncommon,
/// `.ctor` `0xee95e` IL_0004); the body (`<OnPlay>d__5` `0x3eb61c`) is
/// unchanged from v0.113.1 up to metadata tokens. The numbers move:
/// ExplosiveArrowsPower 8 / 11 (`get_CanonicalVars` `0xee98c` IL_0001,
/// `OnUpgrade` `0xee9eb` +3); the step reads the level's var.
pub(crate) fn fool_explosive_arrows(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_explosive_arrows")?;
    super::fool_shared::apply_owner_power(
        ctx,
        PowerId::ExplosiveArrows,
        amount,
        "fool_explosive_arrows",
    )
}

/// `("fool_heavy_shot", AimMultiplier, Damage)` — one arrow shot whose Aim
/// term is multiplied.
///
/// v0.114.0 `HeavyShot/<OnPlay>d__10::MoveNext` (`0x3f3998`): the FoolishShot command
/// shape (`Attack`, `FromArrow`, `FromCard`, `Targeting`,
/// `ArrowCmd.ShootArrowAtTarget`), unchanged from v0.113.0 (`0x3efc70`)
/// except for an awaiter token. The multiplier is `HeavyShot::
/// ModifyAimAmount` (v0.114.0 `0xf20b7`), which `AimPower::
/// ModifyDamageAdditive` applies for a Heavy Shot card source: see
/// `engine::damage::AimCommand`. v0.114.0 moves the numbers (Damage 16 / 17,
/// AimMultiplier 3 / 4, `get_CanonicalVars` `0xf2032`, `OnUpgrade`
/// `0xf20d4`) and the rarity (Common -> Uncommon, `.ctor` `0xf1fd3`), so the
/// body moved here from `fool_common`. The row's AimMultiplier must be the
/// one `AimCommand` folds for the card's level.
pub(crate) fn fool_heavy_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [aim_multiplier, damage] = super::fool_shared::int_args(ctx, "fool_heavy_shot")?;
    if aim_multiplier
        != crate::engine::damage::heavy_shot_aim_multiplier(ctx.spec.identity.upgrade)?
    {
        return Err(EngineRefusal::MalformedArgs(
            "fool_heavy_shot AimMultiplier",
        ));
    }
    super::fool_shared::shoot_target(ctx, damage, 1).map(|_| ())
}

/// `("fool_quiver", Repeat)` — gain arrow slots.
///
/// v0.113.0 `Quiver/<OnPlay>d__5::MoveNext` (`0x403c24`): a cosmetic PowerUp
/// `TriggerAnim`, then the loop IL_0097-IL_00c5 `for (i = 0; i < Repeat;
/// i++) ArrowCmd.GainArrowSlot(owner)`. A Power card that applies no power.
/// v0.114.0 moves this card to `fool_uncommon` (rarity Rare -> Uncommon,
/// `.ctor` `0xf9e47` IL_0004); the body (`<OnPlay>d__5` `0x407bd0`) is
/// unchanged from v0.113.1 up to metadata tokens. `OnUpgrade` (`0xf9eb3`) now
/// adds Innate (`AddKeyword(3)`, a row keyword) instead of Repeat +1, so
/// Repeat is 1 at both levels.
pub(crate) fn fool_quiver(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [repeat] = super::fool_shared::int_args(ctx, "fool_quiver")?;
    for _ in 0..repeat.max(0) {
        super::fool_shared::gain_arrow_slot(ctx)?;
    }
    Ok(())
}

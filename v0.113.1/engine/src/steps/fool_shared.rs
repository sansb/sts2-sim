//! Card-step bodies for the `content/cards/fool_shared.py` family — GENERATED ONCE, THEN OWNED BY HAND.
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
pub const IMPLEMENTED: &[StepKind] = &[StepKind::FoolDrawCardsNextTurn];

/// `("fool_draw_cards_next_turn", n)` — stack `n` onto the owner's
/// DrawCardsNextTurnPower.
///
/// v0.113.0 `sts2.dll` (sha256 `d009478a…`): `TheStar/<OnPlay>d__7::MoveNext`
/// RVA `0x415344` IL_0135-IL_0162 and `WahKi/<OnPlay>d__9::MoveNext` RVA
/// `0x41a9d8` IL_0258-IL_0285 each await `PowerCmd.Apply<
/// DrawCardsNextTurnPower>(choiceContext, owner creature, Cards.BaseValue,
/// owner creature, card, false)`, the command Glow and Predator run (their
/// v0.113.0 bodies still apply `DrawCardsNextTurnPower`). So this is
/// `templates::draw_next_turn`'s owner stack, with the Fool identities:
/// The Star 3 / 4 Cards, Wah Ki 1 at both levels (the harness's canonical
/// vars).
pub(crate) fn fool_draw_cards_next_turn(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    super::templates::apply_exact_player_power(
        ctx,
        "fool_draw_cards_next_turn",
        PowerId::DrawNextTurn,
        &[
            (CardId::TheStar, 0, 3),
            (CardId::TheStar, 1, 4),
            (CardId::WahKi, 0, 1),
            (CardId::WahKi, 1, 1),
        ],
    )
}

/// A Fool step's integer arguments: the card level's canonical vars, sorted
/// by var name (`tools/v0113_overlays/fool.py::_program`).
pub(crate) fn int_args<const N: usize>(
    ctx: &StepCtx<'_>,
    site: &'static str,
) -> Result<[i64; N], EngineRefusal> {
    let mut out = [0; N];
    if ctx.args.len() != N {
        return Err(EngineRefusal::MalformedArgs(site));
    }
    for (slot, arg) in out.iter_mut().zip(ctx.args) {
        match arg {
            crate::catalog::CompiledArg::I(value) => *slot = *value,
            _ => return Err(EngineRefusal::MalformedArgs(site)),
        }
    }
    Ok(out)
}

/// Run an existing step body with this step's context and `args` in place of
/// the Fool row's own arguments: a Fool `OnPlay` that is several existing
/// commands in a row composes their already-ported bodies.
pub(crate) fn with_args(
    ctx: &mut StepCtx<'_>,
    args: &[crate::catalog::CompiledArg],
    body: fn(&mut StepCtx<'_>) -> Result<(), EngineRefusal>,
) -> Result<(), EngineRefusal> {
    let mut inner = StepCtx {
        state: &mut *ctx.state,
        catalog: ctx.catalog,
        spec: ctx.spec,
        source_uid: ctx.source_uid,
        target: ctx.target,
        selection: ctx.selection,
        x_value: ctx.x_value,
        args,
        events: &mut *ctx.events,
    };
    body(&mut inner)
}

/// `PowerCmd.Apply<WeakPower>(target, amount, owner, card)`: the existing
/// `weak` step's body.
pub(crate) fn weak_target(ctx: &mut StepCtx<'_>, amount: i64) -> Result<(), EngineRefusal> {
    with_args(
        ctx,
        &[crate::catalog::CompiledArg::I(amount)],
        super::shared::weak,
    )
}

/// `PowerCmd.Apply<VulnerablePower>(target, amount, owner, card)`: the
/// existing `vulnerable` step's body.
pub(crate) fn vulnerable_target(ctx: &mut StepCtx<'_>, amount: i64) -> Result<(), EngineRefusal> {
    with_args(
        ctx,
        &[crate::catalog::CompiledArg::I(amount)],
        super::shared::vulnerable,
    )
}

/// `CreatureCmd.GainBlock(owner creature, Block var, cardPlay, false)`: the
/// existing `block` step's body (powered card Block, then the
/// `AfterBlockGained` fan-out).
pub(crate) fn gain_block(ctx: &mut StepCtx<'_>, amount: i64) -> Result<(), EngineRefusal> {
    crate::engine::damage::gain_powered_card_block(
        ctx.state,
        ctx.catalog,
        ctx.spec,
        amount,
        ctx.events,
    )?;
    crate::engine::fire_hook(
        ctx.catalog,
        crate::hooks::HookEvent::AfterBlockGained,
        ctx.state,
        ctx.events,
    )
}

/// `PlayerCmd.GainEnergy(amount, owner)`: the existing `energy` step's body
/// (no gain for a non-positive amount, while the combat is ending, or under
/// `NoEnergyGainPower`).
pub(crate) fn gain_energy(ctx: &mut StepCtx<'_>, amount: i64) -> Result<(), EngineRefusal> {
    let amount: i16 = amount
        .try_into()
        .map_err(|_| EngineRefusal::CounterOverflow("fool energy"))?;
    if amount <= 0
        || crate::engine::damage::damage_combat_is_ending(ctx.state)
        || ctx.state.fanouts.no_energy_gain()
    {
        return Ok(());
    }
    ctx.state.energy = ctx
        .state
        .energy
        .checked_add(amount)
        .ok_or(EngineRefusal::CounterOverflow("fool energy"))?;
    Ok(())
}

/// `CardPileCmd.Draw(choiceContext, n, owner)`: the existing `draw` step's
/// body.
pub(crate) fn draw(ctx: &mut StepCtx<'_>, count: i64) -> Result<(), EngineRefusal> {
    let count: usize = count
        .try_into()
        .map_err(|_| EngineRefusal::CounterOverflow("fool draw count"))?;
    crate::engine::play::draw_cardplay_no_result(ctx, count)
}

/// `PowerCmd.Apply<AimPower>(choiceContext, owner creature, amount, owner
/// creature, card, false)`.
///
/// `PowerCmd/<Apply>d__1`1::MoveNext` returns while the combat is ending
/// before the power exists (the shared IsEnding projection, as every
/// owner-power step gates). `AimPower` is a Counter (`get_StackType`
/// `0xa7f42`), so it stacks on the scalar; it registers no ordered listener
/// (its hooks are `BeforeAttack`, `ModifyDamageAdditive` and `AfterAttack`,
/// all command-scoped, see `engine::damage::AimCommand`).
pub(crate) fn apply_aim(ctx: &mut StepCtx<'_>, amount: i64) -> Result<(), EngineRefusal> {
    if crate::engine::damage::damage_combat_is_ending(ctx.state) || amount == 0 {
        return Ok(());
    }
    let amount: i32 = amount
        .try_into()
        .map_err(|_| EngineRefusal::CounterOverflow("fool aim"))?;
    let old = ctx.state.powers.value(PowerId::Aim);
    let updated = old
        .checked_add(amount)
        .ok_or(EngineRefusal::CounterOverflow("fool aim"))?;
    crate::engine::play::prepare_after_card_played_scalar_write(
        ctx.state,
        PowerId::Aim,
        old,
        updated,
    )?;
    ctx.state
        .powers
        .set(PowerId::Aim, crate::powers::SlotWire::Int, updated);
    crate::engine::damage::note_power(
        ctx.events,
        crate::engine::Subject::Player,
        PowerId::Aim,
        updated,
    );
    Ok(())
}

/// `ArrowCmd.CreatureIsImpaledByArrow(target)` (`0x14858d`):
/// `target.HasPower<ImpaledPower>()`. Solo, the only applier is this player,
/// whose ledger is on the creature exactly when it was `applied`.
pub(crate) fn target_is_impaled(ctx: &StepCtx<'_>, target: usize) -> bool {
    let Some(monster) = ctx.state.monsters.get(target) else {
        return false;
    };
    ctx.state
        .fanouts
        .fool_arrows()
        .and_then(|arrows| arrows.impaled_on(monster.uid))
        .is_some_and(|entry| entry.applied)
}

/// `ArrowCmd.CreatureIsImpaledByPlayersArrow(target, owner)` (`0x148598`):
/// `CreatureIsImpaledByArrow(target)` and one of its `ImpaledPower`
/// instances was applied by this player. Solo both are this player's
/// `applied` ledger.
pub(crate) fn target_is_impaled_by_player(ctx: &StepCtx<'_>, target: usize) -> bool {
    target_is_impaled(ctx, target)
}

/// `ArrowCmd.DislodgeArrow(target, player, choiceContext, this)`
/// (`<DislodgeArrow>d__12::MoveNext` `0x438c1c`; see
/// [`crate::engine::arrows::ArrowState::dislodge`]). The card passes itself
/// as the source (`Uproot/<OnPlay>d__7` IL_0075 `ldloc.1`), which its
/// `AfterArrowDislodged` listeners see (`engine::arrow_hooks`).
pub(crate) fn dislodge_arrow(ctx: &mut StepCtx<'_>, target: usize) -> Result<(), EngineRefusal> {
    let uid = ctx
        .state
        .monsters
        .get(target)
        .ok_or(EngineRefusal::TargetMismatch { required: true })?
        .uid;
    let mut events = Vec::new();
    ctx.state
        .fanouts
        .mutate_fool_arrows(|arrows| arrows.dislodge(uid, &mut events))
        .ok_or(EngineRefusal::MalformedArgs("dislodge without arrows"))?
        .map_err(|_| EngineRefusal::MalformedArgs("dislodge"))?;
    crate::engine::arrow_hooks::after_arrows_dislodged(
        ctx.state,
        Some(ctx.catalog),
        &events,
        crate::engine::arrow_hooks::DislodgeSource::Known(Some(ctx.source_uid)),
        ctx.events,
    )
}

/// `ArrowCmd.GainArrowSlot(player)` (`0x1484eb`) ->
/// `PlayerCombatState::GainArrow` (`0x12dd1b`): append a fresh slot. Every
/// player's combat state owns an `_arrows` list (empty for a character with
/// no base slot), so a non-Fool gains its first slot here.
pub(crate) fn gain_arrow_slot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    // A non-Fool's Shoot card may already have granted the first slot
    // (#4208), which decides whether this one is the first or the second.
    crate::engine::damage::refuse_unsettled_shoot_slot(ctx.state, ctx.catalog)?;
    if ctx.state.fanouts.fool_arrows().is_none() {
        ctx.state
            .fanouts
            .set_fool_arrows(Some(crate::engine::arrows::ArrowState::new(0)));
    }
    ctx.state
        .fanouts
        .mutate_fool_arrows(crate::engine::arrows::ArrowState::gain_slot)
        .ok_or(EngineRefusal::MalformedArgs("arrow slot"))?
        .map_err(|_| EngineRefusal::CounterOverflow("arrow slots"))
}

/// `CalculatedVar::Calculate` (`0x115850`) over a `MelodyCmd.
/// MelodiesThisTurn` multiplier: `Base + Extra * MelodiesThisTurn(owner)`
/// (IL_0054-IL_0070).
pub(crate) fn melody_calculated(
    ctx: &StepCtx<'_>,
    base: i64,
    extra: i64,
    site: &'static str,
) -> Result<i64, EngineRefusal> {
    let melodies = i64::from(ctx.state.fanouts.fool_melody().melodies_this_turn());
    extra
        .checked_mul(melodies)
        .and_then(|value| value.checked_add(base))
        .ok_or(EngineRefusal::CounterOverflow(site))
}

/// The play's enemy target (a `Targeting(cardPlay.Target)` command after
/// `ArgumentNullException.ThrowIfNull(cardPlay.Target)`).
pub(crate) fn enemy_target(ctx: &StepCtx<'_>) -> Result<usize, EngineRefusal> {
    ctx.target
        .ok_or(EngineRefusal::TargetMismatch { required: true })
}

/// `ArrowCmd.ShootArrowAtTarget(cardPlay.Target, owner, DamageCmd.Attack(
/// damage).FromArrow().FromCard(card, cardPlay)...Targeting(cardPlay.Target),
/// choiceContext)`, the shape every Shoot card's `OnPlay` builds (e.g.
/// `FoolishShot/<OnPlay>d__9::MoveNext` `0x3eabfc` IL_0035-IL_00c2). The
/// animation, sfx and hit-vfx builders between `FromCard` and `Targeting`
/// are presentation. Returns whether an arrow was shot.
pub(crate) fn shoot_target(
    ctx: &mut StepCtx<'_>,
    damage: i64,
    hits: i64,
) -> Result<bool, EngineRefusal> {
    let target = enemy_target(ctx)?;
    crate::engine::damage::player_shoot_arrow_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        target,
        damage,
        hits,
        ctx.events,
    )
}

/// `PowerCmd.Apply<TPower>(choiceContext, owner creature, amount, owner
/// creature, card, false)` for a v0.113.0 Fool Buff (Type 1) the owner
/// stacks as a Counter: the shape of every Fool power card's `OnPlay` after
/// its cosmetic `PowerUp` `TriggerAnim` (e.g. `Archery/<OnPlay>d__5`
/// `0x3d1908` IL_00d1, `Honing/<OnPlay>d__5` `0x3f1b08` IL_00d1,
/// `SerratedArrows/<OnPlay>d__5` `0x409b28` IL_00d1).
///
/// `PowerCmd/<Apply>d__1`1::MoveNext` returns while the combat is ending
/// before the power exists (the IsEnding projection every owner-power step
/// gates). A first stack joins its ordered-listener carrier (Archery's
/// `AfterSideTurnStart`; GodByrd's `AfterPlayerTurnStart`). The Type-1 `AfterPowerAmountChanged`
/// walk is inert for an owner-applied owner Buff, and is elided only when
/// its represented membership is exact
/// ([`crate::engine::damage::player_type_one_listener_order_is_exact`]).
pub(crate) fn apply_owner_power(
    ctx: &mut StepCtx<'_>,
    power: PowerId,
    amount: i64,
    site: &'static str,
) -> Result<(), EngineRefusal> {
    if crate::engine::damage::damage_combat_is_ending(ctx.state) || amount == 0 {
        return Ok(());
    }
    if !crate::engine::damage::player_type_one_listener_order_is_exact(ctx.state) {
        return Err(EngineRefusal::MalformedArgs(
            "Fool power AfterPowerAmountChanged order",
        ));
    }
    let amount: i32 = amount
        .try_into()
        .map_err(|_| EngineRefusal::CounterOverflow(site))?;
    let old = ctx.state.powers.value(power);
    let updated = old
        .checked_add(amount)
        .ok_or(EngineRefusal::CounterOverflow(site))?;
    let mut prepared = ctx.state.clone();
    if old <= 0
        && crate::hot::AfterSideTurnStartToken::from_power(power).is_some()
        && !prepared.fanouts.register_after_side_turn_start(power)
    {
        return Err(EngineRefusal::CounterOverflow(
            "after-side-turn-start listener order",
        ));
    }
    // GodByrd's `AfterPlayerTurnStart` (fool3b closure): a first stack joins
    // the acquisition-ordered player turn-start walk, as Summon Next Turn's
    // does (`templates::summon_next_turn`).
    if old <= 0
        && crate::hot::TurnStartHandChoiceKind::from_power(power).is_some()
        && !prepared.register_after_player_turn_start(power)
    {
        return Err(EngineRefusal::PowerOrderNotModeled(
            "after-player-turn-start listener order",
        ));
    }
    crate::engine::play::prepare_after_card_played_scalar_write(
        &mut prepared,
        power,
        old,
        updated,
    )?;
    *ctx.state = prepared;
    ctx.state
        .powers
        .set(power, crate::powers::SlotWire::Int, updated);
    crate::engine::damage::note_power(ctx.events, crate::engine::Subject::Player, power, updated);
    Ok(())
}

/// A fresh canonical L0 card of `id`, as `CombatState.CreateCard<T>(owner)`
/// mints it.
pub(crate) fn fresh(id: CardId) -> crate::catalog::CardIdentity {
    crate::catalog::CardIdentity {
        id,
        upgrade: 0,
        enchantment: None,
    }
}

/// `count` fresh `CreateCard<T>(owner)` cards in one list, then one
/// `CardPileCmd.AddGeneratedCardsToCombat(list, pile, owner, Bottom)`.
///
/// v0.113.0 `CardPileCmd::AddGeneratedCardsToCombat` (`0x149ad0`, arguments
/// `cards, newPileType, creator, position`) runs
/// `<AddGeneratedCardsToCombat>d__6::MoveNext` (`0x43d984`), which gates only
/// on `CombatManager.IsInProgress` (IL_0039-IL_0043, still true while the
/// combat is ending) and then, per card, records `CardGenerated`, runs the
/// nested `CardPileCmd.Add` (which alone is suppressed once the combat is
/// over) and `Hook.AfterCardGeneratedForCombat`: the record-before-ending
/// transaction
/// ([`crate::engine::cards::inject_generated_record_before_ending_bottom`],
/// whose Hand adds overflow to Discard card by card). The singular
/// `AddGeneratedCardToCombat` (`0x149a74`, `<AddGeneratedCardToCombat>d__5`
/// `0x43d8a0` IL_0033) hands a one-card list to the same command. A
/// non-positive count builds an empty list and adds nothing.
pub(crate) fn generate_fresh_bottom(
    ctx: &mut StepCtx<'_>,
    id: CardId,
    count: i64,
    pile: crate::hot::PileId,
) -> Result<(), EngineRefusal> {
    if count <= 0 {
        return Ok(());
    }
    let count: usize = count
        .try_into()
        .map_err(|_| EngineRefusal::CounterOverflow("fool generated count"))?;
    crate::engine::cards::inject_generated_record_before_ending_bottom(
        ctx.state,
        ctx.catalog,
        fresh(id),
        count,
        pile,
        ctx.events,
    )
}

/// `count` serial `CardPileCmd.AddGeneratedCardToCombat(CreateCard<T>(owner),
/// Draw, owner, Random)` commands, each its own one-card plural command (see
/// [`generate_fresh_bottom`]): every command records its `CardGenerated`
/// even once the combat is ending, and only a live combat rolls the random
/// Draw index and inserts
/// ([`crate::engine::cards::inject_generated_record_before_ending_draw_random`],
/// SoulBody's serial shape). `PileType` Draw is 1 and `CardPilePosition`
/// Random is 3 (their field constants).
pub(crate) fn generate_fresh_draw_random_serial(
    ctx: &mut StepCtx<'_>,
    id: CardId,
    count: i64,
) -> Result<(), EngineRefusal> {
    for _ in 0..count.max(0) {
        crate::engine::cards::inject_generated_record_before_ending_draw_random(
            ctx.state,
            ctx.catalog,
            fresh(id),
            ctx.events,
        )?;
    }
    Ok(())
}

//! Card-step bodies for the `content/cards/fool_shared.py` family — GENERATED ONCE, THEN OWNED BY HAND.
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
pub const IMPLEMENTED: &[StepKind] = &[StepKind::FoolDrawCardsNextTurn];

/// `("fool_draw_cards_next_turn", n)` — stack `n` onto the owner's
/// DrawCardsNextTurnPower.
///
/// v0.113.0 `sts2.dll` (sha256 `d009478a…`): `TheStar/<OnPlay>d__7::MoveNext`
/// RVA `0x415344` IL_0135-IL_0162 awaits `PowerCmd.Apply<
/// DrawCardsNextTurnPower>(choiceContext, owner creature, Cards.BaseValue,
/// owner creature, card, false)`, the command Glow and Predator run (their
/// v0.113.0 bodies still apply `DrawCardsNextTurnPower`). So this is
/// `templates::draw_next_turn`'s owner stack, with the Fool identities:
/// The Star 3 / 4 Cards (the harness's canonical vars). v0.114.0 Wah Ki
/// (`<OnPlay>d__7` `0x41eaec`) no longer applies it, so its rows left the
/// allowlist.
pub(crate) fn fool_draw_cards_next_turn(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    super::templates::apply_exact_player_power(
        ctx,
        "fool_draw_cards_next_turn",
        PowerId::DrawNextTurn,
        &[(CardId::TheStar, 0, 3), (CardId::TheStar, 1, 4)],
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
/// (IL_0054-IL_0070). v0.115.0 (#4726): every such multiplier reads
/// `MelodyCmd.MelodyCount(owner)` (`0x1549ec`) instead — Harmonic Shield
/// `<>c::<get_CanonicalVars>b__7_0` `0x40130e`, Rhythm Strike `b__7_0`
/// `0x418dbe` and Steady Cadence `b__7_0` `0x4215ea`, each at IL_0007 —
/// the melodies held since the last `LoseAll`.
pub(crate) fn melody_calculated(
    ctx: &StepCtx<'_>,
    base: i64,
    extra: i64,
    site: &'static str,
) -> Result<i64, EngineRefusal> {
    let melodies = i64::from(ctx.state.fanouts.fool_melody().melody_count());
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

/// `PileType.Hand.GetPile(owner).Cards.OfType<Sadness>().ToList()`, then
/// `ListExtensions.StableShuffle(list, RunRngSet.CombatCardSelection)`:
/// the Sadness list Punch of Joy and Growth transform from (v0.114.0
/// `PunchOfJoy/<OnPlay>d__5::MoveNext` `0x406cb4` IL_00ed-IL_012c,
/// `Growth/<OnPlay>d__7::MoveNext` `0x3f1b38` IL_009c-IL_00db).
///
/// An empty list ends both bodies before the shuffle (Punch of Joy
/// IL_010a-IL_0111, Growth IL_00b9-IL_00c0), so it draws nothing from the
/// stream and this returns an empty list. Otherwise `StableShuffle` is
/// `List.Sort` by `CardModel::CompareTo` (model id, then upgrade level), then
/// `UnstableShuffle`: one `NextUnsignedLong` from the Selection stream seeds a
/// child Fisher-Yates ([`crate::rng::Xoshiro256StarStar::shuffle`];
/// `entry::opening` carries the `StableShuffle` `0x1287b0` / `UnstableShuffle`
/// `0x1287f0` cites). Every member is a Sadness (`MaxUpgradeLevel` 0), so the
/// sort keys all tie and the tie permutation is the .NET introsort's
/// ([`crate::dotnet_sort::dotnet_list_sort_by_key`]). The shuffle runs even
/// while the combat is ending; the caller's `CardCmd.Transform` is what
/// returns at `IsEnding`.
pub(crate) fn shuffled_hand_sadness(
    ctx: &mut StepCtx<'_>,
    site: &'static str,
) -> Result<Vec<crate::hot::HotCard>, EngineRefusal> {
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
        return Ok(Vec::new());
    }
    if ctx.state.rng.is_vacant(crate::hot::RngStream::Sel) {
        return Err(EngineRefusal::MalformedArgs(site));
    }
    let mut shuffled =
        crate::dotnet_sort::dotnet_list_sort_by_key(&sadness, |(_, upgrade)| *upgrade);
    let live = ctx.state.rng.get(crate::hot::RngStream::Sel);
    let mut rng = crate::rng::Xoshiro256StarStar {
        words: live.words,
        counter: live.counter,
    };
    rng.shuffle(&mut shuffled)
        .map_err(|_| EngineRefusal::CounterOverflow(site))?;
    ctx.state.rng.set(
        crate::hot::RngStream::Sel,
        crate::hot::RngStreamState {
            words: rng.words,
            counter: rng.counter,
        },
    );
    Ok(shuffled.into_iter().map(|(card, _)| card).collect())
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

#[cfg(test)]
mod v0114_witnesses {
    //! v0.114.0 Fool card bodies (lane 3), witnessed against the game.
    //!
    //! Each scenario below was played by the game itself: the archived
    //! v0.114.0 `sts2.dll` (sha256 `ae309f85…`) run headless through
    //! `tests/native/probe.py`'s scenario driver (Fool, `TOADPOLES_WEAK`,
    //! seed `NATIVE`, energy set to 9, the Hand and Draw arranged as here).
    //! The root holds Toadpoles at 24 and 21 HP and the Fool's one arrow slot,
    //! and its Selection and Shuffle streams are the recorded root words
    //! below. Every asserted number (HP, Block, Energy, powers, pile order,
    //! stream counters) is the game's.
    use crate::catalog::{CardIdentity, Catalog, CatalogBuilder};
    use crate::engine::EngineRefusal;
    use crate::engine::arrows::ArrowState;
    use crate::engine::play::play_card;
    use crate::hot::{HotCard, HotMonster, HotState, PileId, RngStream, RngStreamState};
    use crate::ids::{CardId, MonsterKind, PowerId, StepKind};

    /// The native root's `CombatCardSelection` words (counter 0).
    const SEL: [u64; 4] = [
        4_927_956_369_532_245_689,
        5_068_402_828_428_341_595,
        3_158_162_769_435_409_956,
        13_088_430_702_414_866_626,
    ];
    /// The native root's `Shuffle` words (counter 1, the opening shuffle).
    const SHUFFLE: [u64; 4] = [
        4_800_164_704_988_237_500,
        7_003_108_073_667_395_494,
        14_222_916_369_086_806_616,
        2_279_227_912_027_043_881,
    ];

    type Card = (CardId, u8);

    struct Fight {
        catalog: Catalog,
        state: HotState,
    }

    fn identity((id, upgrade): Card) -> CardIdentity {
        CardIdentity {
            id,
            upgrade,
            enchantment: None,
        }
    }

    fn fight(hand: &[Card], draw: &[Card], discard: &[Card], generated: &[Card]) -> Fight {
        let mut builder = CatalogBuilder::new();
        for card in hand.iter().chain(draw).chain(discard).chain(generated) {
            builder.intern(identity(*card)).unwrap();
        }
        let catalog = builder.build();
        let mut state = HotState::at_defaults();
        state.hp = 77;
        state.energy = 9;
        let mut uid = 10;
        for (pile, cards) in [
            (PileId::Hand, hand),
            (PileId::Draw, draw),
            (PileId::Discard, discard),
        ] {
            for card in cards {
                state.piles.get_mut(pile).make_mut().push(HotCard {
                    uid,
                    atom: catalog.atom(&identity(*card)).unwrap(),
                    flags: 0,
                });
                uid += 1;
            }
        }
        state.next_card_uid = uid;
        for (index, hp) in [24, 21].into_iter().enumerate() {
            let mut toad = HotMonster::new(MonsterKind::Toadpole, hp);
            toad.max_hp = hp;
            toad.uid = u32::try_from(index).unwrap();
            state.monsters_mut().push(toad);
        }
        state.fanouts.set_fool_arrows(Some(ArrowState::new(1)));
        state.rng.set(
            RngStream::Sel,
            RngStreamState {
                words: SEL,
                counter: 0,
            },
        );
        state.rng.set(
            RngStream::Rng,
            RngStreamState {
                words: SHUFFLE,
                counter: 1,
            },
        );
        Fight { catalog, state }
    }

    impl Fight {
        fn pile(&self, pile: PileId) -> Vec<Card> {
            self.state
                .piles
                .get(pile)
                .as_slice()
                .iter()
                .map(|card| {
                    let id = self.catalog.spec(card.atom).unwrap().identity;
                    (id.id, id.upgrade)
                })
                .collect()
        }

        fn play(&mut self, card: Card, target: Option<u8>) -> Result<(), EngineRefusal> {
            let atom = self.catalog.atom(&identity(card)).unwrap();
            let uid = self
                .state
                .piles
                .get(PileId::Hand)
                .as_slice()
                .iter()
                .find(|hand| hand.atom == atom)
                .unwrap()
                .uid;
            play_card(
                &mut self.state,
                &self.catalog,
                uid,
                target,
                None,
                &mut Vec::new(),
            )
        }

        fn hp(&self) -> Vec<i32> {
            self.state
                .monsters
                .iter()
                .filter(|monster| monster.hp > 0)
                .map(|monster| monster.hp)
                .collect()
        }

        fn counter(&self, stream: RngStream) -> u64 {
            self.state.rng.get(stream).counter
        }
    }

    const DEFEND: Card = (CardId::DefendFool, 0);
    const SADNESS: Card = (CardId::Sadness, 0);

    /// Arrow Stab attacks without `FromArrow` (no arrow spent), then gains
    /// Aim (`<OnPlay>d__5` `0x3d5c74` IL_0083 / IL_0111): native 24 -> 11 and
    /// Aim 6, then Arrow Stab+ kills it and Aim is 14. v0.115.0: Damage 14
    /// (`get_CanonicalVars` `0xe84c4`), so 24 -> 10.
    #[test]
    fn arrow_stab_attacks_then_gains_aim() {
        let mut fight = fight(
            &[(CardId::ArrowStab, 0), (CardId::ArrowStab, 1)],
            &[DEFEND; 6],
            &[],
            &[],
        );
        fight.play((CardId::ArrowStab, 0), Some(0)).unwrap();
        assert_eq!(fight.hp(), [10, 21]);
        assert_eq!(fight.state.powers.value(PowerId::Aim), 6);
        assert_eq!(fight.state.energy, 7);
        fight.play((CardId::ArrowStab, 1), Some(0)).unwrap();
        assert_eq!(fight.hp(), [21]);
        assert_eq!(fight.state.powers.value(PowerId::Aim), 14);
        assert_eq!(fight.state.energy, 5);
        assert_eq!(
            fight.pile(PileId::Discard),
            [(CardId::ArrowStab, 0), (CardId::ArrowStab, 1)]
        );
    }

    /// Twin Shot shoots the one arrow for two hits (24 -> 10, impaled);
    /// Twin Shot+ then has no arrow and does nothing (`0x41bae4` IL_00dc).
    /// v0.115.0: Damage 8 (`get_CanonicalVars` `0x10484b`), so 24 -> 8.
    #[test]
    fn twin_shot_hits_twice_through_one_arrow() {
        let mut fight = fight(
            &[(CardId::TwinShot, 0), (CardId::TwinShot, 1)],
            &[DEFEND; 6],
            &[],
            &[],
        );
        fight.play((CardId::TwinShot, 0), Some(0)).unwrap();
        assert_eq!(fight.hp(), [8, 21]);
        assert!(
            fight
                .state
                .fanouts
                .fool_arrows()
                .and_then(|arrows| arrows.impaled_on(0))
                .is_some()
        );
        fight.play((CardId::TwinShot, 1), Some(1)).unwrap();
        assert_eq!(fight.hp(), [8, 21], "no arrow left: nothing is shot");
        assert_eq!(fight.state.energy, 7);
    }

    /// Trick Shot draws Cards only when its arrow fired, and goes to Discard
    /// (`0x41b140` IL_012b-IL_014b; no Hand route): native draws two, then
    /// Trick Shot+ without an arrow draws none. v0.115.0: Damage 13, so
    /// 24 -> 11.
    #[test]
    fn trick_shot_draws_only_when_it_shot_and_discards() {
        let mut fight = fight(
            &[(CardId::TrickShot, 0), (CardId::TrickShot, 1)],
            &[DEFEND; 6],
            &[],
            &[],
        );
        fight.play((CardId::TrickShot, 0), Some(0)).unwrap();
        assert_eq!(fight.hp(), [11, 21]);
        assert_eq!(
            fight.pile(PileId::Hand),
            [(CardId::TrickShot, 1), DEFEND, DEFEND]
        );
        assert_eq!(fight.pile(PileId::Discard), [(CardId::TrickShot, 0)]);
        fight.play((CardId::TrickShot, 1), Some(0)).unwrap();
        assert_eq!(fight.hp(), [11, 21]);
        assert_eq!(fight.pile(PileId::Hand), [DEFEND, DEFEND]);
        assert_eq!(
            fight.pile(PileId::Discard),
            [(CardId::TrickShot, 0), (CardId::TrickShot, 1)]
        );
    }

    /// Growth blocks, then one Selection-shuffled Hand Sadness becomes a
    /// clone of the played Growth (`0x3f1b38` IL_0041, IL_00db, IL_00ef):
    /// native Block 8, the first Sadness a Growth, one Selection draw; then
    /// Growth+ blocks 11 more and turns the last Sadness into a Growth+.
    /// v0.115.0: Block 9 / 12 (the manifest's `GROWTH` levels), so 9 then 21.
    #[test]
    fn growth_blocks_then_turns_a_random_sadness_into_its_clone() {
        let growth = (CardId::Growth, 0);
        let growth_plus = (CardId::Growth, 1);
        let mut fight = fight(
            &[growth, SADNESS, SADNESS, growth_plus],
            &[DEFEND; 4],
            &[],
            &[],
        );
        fight.play(growth, None).unwrap();
        assert_eq!(fight.state.block, 9);
        assert_eq!(fight.pile(PileId::Hand), [growth, SADNESS, growth_plus]);
        assert_eq!(fight.counter(RngStream::Sel), 1);
        fight.play(growth_plus, None).unwrap();
        assert_eq!(fight.state.block, 21);
        assert_eq!(fight.pile(PileId::Hand), [growth, growth_plus]);
        assert_eq!(fight.counter(RngStream::Sel), 2);
        assert_eq!(fight.state.history.owner_generated_cards_combat, 2);
    }

    /// No Sadness: Growth only blocks and draws nothing from the Selection
    /// stream (`0x3f1b38` IL_00be-IL_00c0).
    #[test]
    fn growth_without_sadness_spends_no_selection_draw() {
        let growth = (CardId::Growth, 0);
        let mut fight = fight(&[growth, DEFEND], &[DEFEND; 4], &[], &[]);
        fight.play(growth, None).unwrap();
        assert_eq!(fight.state.block, 9);
        assert_eq!(fight.pile(PileId::Hand), [DEFEND]);
        assert_eq!(fight.counter(RngStream::Sel), 0);
    }

    /// `Growth/<OnPlay>d__7::MoveNext` (v0.114.0 `0x3f1b38` IL_00e8-IL_00ef)
    /// calls `this.CreateClone()` (`0x847a0`) and transforms the Sadness into
    /// that clone, copying per-instance state (e.g. local Ethereal or free
    /// cost modifiers from Discovery).
    #[test]
    fn growth_clones_modified_growth_instance_state() {
        let growth = (CardId::Growth, 0);
        let mut fight = fight(&[growth, SADNESS], &[DEFEND; 4], &[], &[]);
        let uid = fight.state.piles.get(PileId::Hand).as_slice()[0].uid;
        let mut instance = fight.state.card_states.get(uid);
        instance.set_local_ethereal(true);
        fight.state.card_states.set(uid, instance);
        fight.play(growth, None).unwrap();
        let hand = fight.state.piles.get(PileId::Hand).as_slice();
        assert_eq!(hand.len(), 1);
        assert_eq!(fight.pile(PileId::Hand), [growth]);
        assert!(fight.state.card_states.get(hand[0].uid).local_ethereal());
    }

    /// Punch of Joy+ (Cards 2) with one Sadness transforms what `Take`
    /// yields (`0x406cb4` IL_0149): native 24 -> 8, Hand [Joy, Defend], one
    /// Selection draw.
    #[test]
    fn punch_of_joy_takes_at_most_the_hand_sadness() {
        let punch_plus = (CardId::PunchOfJoy, 1);
        let joy = (CardId::Joy, 0);
        let mut fight = fight(&[SADNESS, punch_plus, DEFEND], &[DEFEND; 3], &[], &[joy]);
        fight.play(punch_plus, Some(0)).unwrap();
        assert_eq!(fight.hp(), [8, 21]);
        assert_eq!(fight.pile(PileId::Hand), [joy, DEFEND]);
        assert_eq!(fight.counter(RngStream::Sel), 1);
        assert_eq!(fight.pile(PileId::Discard), [punch_plus]);
    }

    /// #4474: Punch of Joy+ over Hand [Sadness x3] with this root's
    /// Selection words shuffles the first two Sadness out of pile order. The
    /// plural `Transform` (`<Transform>d__14` `0x43f53c`) records each
    /// post-removal index in that shuffled order (IL_0127-0194), sorts the
    /// records with `PileIndexSort` (IL_01be-01df) and inserts in sorted
    /// order (IL_03ea-03f9). Native
    /// (`tests/native/v0114_punch_of_joy_plus_three_sadness.native.json`):
    /// 24 -> 8, Hand [Joy, Joy, Sadness, Punch], two `CardGenerated`, one
    /// Selection draw; then Punch of Joy takes the last Sadness, 21 -> 7,
    /// Hand [Joy x3], a second Selection draw.
    ///
    /// `NetCombatCardDb::StartCombat` (v0.114.0 `0x127a3c` IL_00a7-IL_0127)
    /// assigns combat IDs on `CardPile::ContentsChanged` (`<StartCombat>b__1`
    /// `0x4305b2` -> `OnPileContentsChanged` -> `IdCardIfNecessary`
    /// `0x127dd4`), not on `CombatState::CreateCard`. Because
    /// `CardCmd/<Transform>d__14::MoveNext` (`0x43f53c`) sorts by
    /// `PileIndexSort` (IL_01be-01df) before inserting into Hand
    /// (IL_03ea-03f9), the Joy inserted at pile index 0 receives `first_minted`
    /// and the Joy at pile index 1 receives `first_minted + 1` (confirmed
    /// lockstep on real fight `3A596UJQYZ4J` n32 step 58-59).
    #[test]
    fn punch_of_joy_plus_sorts_shuffled_sadness_by_pile_index() {
        let punch = (CardId::PunchOfJoy, 0);
        let punch_plus = (CardId::PunchOfJoy, 1);
        let joy = (CardId::Joy, 0);
        let mut fight = fight(
            &[punch_plus, SADNESS, SADNESS, SADNESS, punch],
            &[DEFEND; 4],
            &[],
            &[joy],
        );
        let first_minted = fight.state.next_card_uid;
        fight.play(punch_plus, Some(0)).unwrap();
        assert_eq!(fight.hp(), [8, 21]);
        assert_eq!(fight.state.energy, 7);
        assert_eq!(fight.pile(PileId::Hand), [joy, joy, SADNESS, punch]);
        assert_eq!(fight.pile(PileId::Discard), [punch_plus]);
        assert_eq!(fight.counter(RngStream::Sel), 1);
        assert_eq!(fight.state.history.owner_generated_cards_combat, 2);
        let hand_uids: Vec<u32> = fight
            .state
            .piles
            .get(PileId::Hand)
            .as_slice()
            .iter()
            .map(|card| card.uid)
            .collect();
        assert_eq!(hand_uids[..2], [first_minted, first_minted + 1]);

        fight.play(punch, Some(1)).unwrap();
        assert_eq!(fight.hp(), [8, 7]);
        assert_eq!(fight.state.energy, 5);
        assert_eq!(fight.pile(PileId::Hand), [joy, joy, joy]);
        assert_eq!(fight.pile(PileId::Discard), [punch_plus, punch]);
        assert_eq!(fight.counter(RngStream::Sel), 2);
        assert_eq!(fight.state.history.owner_generated_cards_combat, 3);
    }

    /// The #4474 recordings' per-step Hand labels, monster HP and Selection
    /// counter, so the asserts above and below stay tied to what the game
    /// recorded.
    #[test]
    fn punch_of_joy_recordings_match_the_pinned_numbers() {
        type Step<'a> = (&'a str, &'a [&'a str], [i64; 2], u64);
        let cases: [(&str, &[Step<'_>]); 2] = [
            (
                include_str!(
                    "../../tests/native/v0114_punch_of_joy_plus_three_sadness.native.json"
                ),
                &[
                    (
                        "3:PUNCH_OF_JOY+:done",
                        &["JOY", "JOY", "SADNESS", "PUNCH_OF_JOY"],
                        [8, 21],
                        1,
                    ),
                    ("4:PUNCH_OF_JOY:done", &["JOY", "JOY", "JOY"], [8, 7], 2),
                ],
            ),
            (
                include_str!(
                    "../../tests/native/v0114_punch_of_joy_plus_interleaved_sadness.native.json"
                ),
                &[(
                    "3:PUNCH_OF_JOY+:done",
                    &[
                        "SADNESS",
                        "DEFEND_FOOL",
                        "JOY",
                        "JOY",
                        "DEFEND_FOOL",
                        "SADNESS",
                    ],
                    [8, 21],
                    1,
                )],
            ),
        ];
        for (text, steps) in cases {
            let native: serde_json::Value = serde_json::from_str(text).unwrap();
            assert_eq!(native["build"], "v0.114.0");
            let trace = native["runs"][0]["trace"].as_array().unwrap();
            for (label, hand, hp, sel) in steps {
                let snap = &trace.iter().find(|entry| entry["label"] == *label).unwrap()["snap"];
                assert_eq!(snap["piles"]["Hand"], serde_json::json!(hand));
                let mons: Vec<i64> = snap["mons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|mon| mon["hp"].as_i64().unwrap())
                    .collect();
                assert_eq!(mons, hp);
                assert_eq!(snap["rng"]["sel"]["counter"], *sel);
            }
        }
    }

    /// #4474: Sadness interleaved with other cards. Hand after the play is
    /// [Sadness, Defend, Sadness, Sadness, Defend, Sadness]; native
    /// (`tests/native/v0114_punch_of_joy_plus_interleaved_sadness.native.json`)
    /// transforms the middle two: Hand [Sadness, Defend, Joy, Joy, Defend,
    /// Sadness], 24 -> 8, one Selection draw.
    #[test]
    fn punch_of_joy_plus_transforms_interleaved_sadness_in_place() {
        let punch_plus = (CardId::PunchOfJoy, 1);
        let joy = (CardId::Joy, 0);
        let mut fight = fight(
            &[
                SADNESS, DEFEND, SADNESS, punch_plus, SADNESS, DEFEND, SADNESS,
            ],
            &[DEFEND; 2],
            &[],
            &[joy],
        );
        fight.play(punch_plus, Some(0)).unwrap();
        assert_eq!(fight.hp(), [8, 21]);
        assert_eq!(
            fight.pile(PileId::Hand),
            [SADNESS, DEFEND, joy, joy, DEFEND, SADNESS]
        );
        assert_eq!(fight.pile(PileId::Discard), [punch_plus]);
        assert_eq!(fight.counter(RngStream::Sel), 1);
        assert_eq!(fight.state.history.owner_generated_cards_combat, 2);
    }

    /// The Sun draws, gains Energy, then shuffles two Soot into Draw at
    /// random positions, one Shuffle draw each (`0x419194` IL_012d): native
    /// Draw [Defend, Defend, Defend, Soot, Defend, Soot], Energy 3 -> 5.
    #[test]
    fn the_sun_shuffles_two_soot_into_draw() {
        let soot = (CardId::Soot, 0);
        let mut fight = fight(&[(CardId::TheSun, 0)], &[DEFEND; 6], &[], &[soot]);
        fight.state.energy = 3;
        fight.play((CardId::TheSun, 0), None).unwrap();
        assert_eq!(fight.state.energy, 5);
        assert_eq!(fight.pile(PileId::Hand), [DEFEND, DEFEND]);
        assert_eq!(
            fight.pile(PileId::Draw),
            [DEFEND, DEFEND, DEFEND, soot, DEFEND, soot]
        );
        assert_eq!(fight.counter(RngStream::Rng), 3);
        assert_eq!(fight.pile(PileId::Exhaust), [(CardId::TheSun, 0)]);
    }

    /// v0.115.0 Optimism exhausts every Hand Sadness and draws that many
    /// times Cards (`0x410f28` IL_0149 `mul`; Cards 1 / 2), and no longer
    /// Exhausts itself at either level; with no Sadness it draws nothing.
    #[test]
    fn optimism_exhausts_sadness_then_draws_that_many_times_cards() {
        let optimism = (CardId::Optimism, 0);
        let optimism_plus = (CardId::Optimism, 1);
        let mut first = fight(
            &[SADNESS, optimism, SADNESS, optimism_plus],
            &[DEFEND; 4],
            &[],
            &[],
        );
        first.play(optimism, None).unwrap();
        assert_eq!(first.pile(PileId::Hand), [optimism_plus, DEFEND, DEFEND]);
        assert_eq!(first.pile(PileId::Draw), [DEFEND, DEFEND]);
        assert_eq!(first.pile(PileId::Exhaust), [SADNESS, SADNESS]);
        assert_eq!(first.pile(PileId::Discard), [optimism]);
        first.play(optimism_plus, None).unwrap();
        assert_eq!(first.pile(PileId::Hand), [DEFEND, DEFEND]);
        assert_eq!(first.pile(PileId::Draw), [DEFEND, DEFEND]);
        assert_eq!(first.pile(PileId::Discard), [optimism, optimism_plus]);

        let mut plus = fight(&[optimism_plus, SADNESS], &[DEFEND; 4], &[], &[]);
        plus.play(optimism_plus, None).unwrap();
        assert_eq!(plus.pile(PileId::Hand), [DEFEND, DEFEND]);
        assert_eq!(plus.pile(PileId::Draw), [DEFEND, DEFEND]);
        assert_eq!(plus.pile(PileId::Exhaust), [SADNESS]);
        assert_eq!(plus.pile(PileId::Discard), [optimism_plus]);
    }

    /// Vitriol applies Weak, then Cards (2) Sadness in one plural add
    /// (`0x41d908` IL_00e9, IL_0196).
    #[test]
    fn vitriol_weakens_then_adds_two_sadness() {
        let vitriol = (CardId::Vitriol, 0);
        let vitriol_plus = (CardId::Vitriol, 1);
        let mut fight = fight(&[vitriol, vitriol_plus], &[DEFEND; 4], &[], &[SADNESS]);
        fight.play(vitriol, Some(0)).unwrap();
        assert_eq!(fight.state.monsters[0].powers.value(PowerId::Weak), 2);
        assert_eq!(fight.pile(PileId::Hand), [vitriol_plus, SADNESS, SADNESS]);
        fight.play(vitriol_plus, Some(1)).unwrap();
        assert_eq!(fight.state.monsters[1].powers.value(PowerId::Weak), 3);
        assert_eq!(fight.pile(PileId::Hand), [SADNESS; 4]);
    }

    /// The Shot is a flat-Damage arrow shot that exhausts (`0x418ca0`
    /// IL_00c2): 24 -> 4; The Shot+ has no arrow left and does nothing.
    #[test]
    fn the_shot_shoots_flat_damage() {
        let mut fight = fight(
            &[(CardId::TheShot, 0), (CardId::TheShot, 1)],
            &[DEFEND; 4],
            &[],
            &[],
        );
        fight.play((CardId::TheShot, 0), Some(0)).unwrap();
        assert_eq!(fight.hp(), [4, 21]);
        fight.play((CardId::TheShot, 1), Some(1)).unwrap();
        assert_eq!(fight.hp(), [4, 21]);
        assert_eq!(
            fight.pile(PileId::Exhaust),
            [(CardId::TheShot, 0), (CardId::TheShot, 1)]
        );
    }

    /// Wah Cho Ki attacks, then blocks, then draws (`0x41e5c8` IL_01c5,
    /// IL_0240, IL_02bb): the generated row is in that order, and native
    /// 24 -> 16, Block 8, one card drawn.
    #[test]
    fn wah_cho_ki_attacks_before_it_blocks() {
        let row = crate::content_tables::card_row(CardId::WahChoKi, 0).unwrap();
        assert_eq!(
            row.steps.iter().map(|step| step.kind).collect::<Vec<_>>(),
            [StepKind::Attack, StepKind::Block, StepKind::Draw]
        );
        let mut fight = fight(&[(CardId::WahChoKi, 0)], &[DEFEND; 6], &[], &[]);
        fight.play((CardId::WahChoKi, 0), Some(0)).unwrap();
        assert_eq!(fight.hp(), [16, 21]);
        assert_eq!(fight.state.block, 8);
        assert_eq!(fight.pile(PileId::Hand), [DEFEND]);
    }

    /// Wah Symphony counts only Cho or Ki cards in combat (`<b__6_1>`
    /// `0x41efd9`): Cho Firm, Ki Chant and Wah Cho count, Wah Hammer and the
    /// two Wah Symphonies do not, so 6 + 4 * 3 = 18 to each Toadpole.
    #[test]
    fn wah_symphony_counts_only_cho_or_ki_cards() {
        let mut fight = fight(
            &[
                (CardId::WahSymphony, 0),
                (CardId::WahSymphony, 1),
                (CardId::ChoFirm, 0),
            ],
            &[
                (CardId::KiChant, 0),
                (CardId::WahHammer, 0),
                (CardId::WahCho, 0),
                DEFEND,
                DEFEND,
            ],
            &[],
            &[],
        );
        fight.play((CardId::WahSymphony, 0), None).unwrap();
        assert_eq!(fight.hp(), [6, 3]);
    }

    /// The Fool with only Unplayable cards in Hand plays nothing and spends
    /// one Selection draw per pass (`0x41786c` IL_0087): native counter 2
    /// for Cards 2. v0.113.1's whole-Hand fallback would have auto-played a
    /// Sadness and drawn twice per pass.
    #[test]
    fn the_fool_without_a_playable_card_spends_one_draw_per_pass() {
        let mut fight = fight(
            &[(CardId::TheFool, 0), SADNESS, SADNESS],
            &[DEFEND; 3],
            &[],
            &[],
        );
        fight.play((CardId::TheFool, 0), None).unwrap();
        assert_eq!(fight.pile(PileId::Hand), [SADNESS, SADNESS]);
        assert_eq!(fight.pile(PileId::Exhaust), [(CardId::TheFool, 0)]);
        assert_eq!(fight.counter(RngStream::Sel), 2);
    }

    /// Florescence+ transforms its one Hand pick into a fresh The Shot+
    /// (`0x3ee6c0` IL_00bd-IL_00d9); a single candidate needs no answer
    /// (native: Hand [The Shot+], Florescence+ discarded).
    #[test]
    fn florescence_transforms_its_pick_into_the_shot() {
        let florescence = (CardId::Florescence, 1);
        let mut fight = fight(
            &[florescence, DEFEND],
            &[DEFEND; 3],
            &[],
            &[(CardId::TheShot, 1)],
        );
        fight.play(florescence, None).unwrap();
        assert!(fight.state.pending.is_none());
        assert_eq!(fight.pile(PileId::Hand), [(CardId::TheShot, 1)]);
        assert_eq!(fight.pile(PileId::Discard), [florescence]);
        assert_eq!(fight.state.energy, 8);
    }

    /// Wah Ki attacks HitCount times, then moves its one Discard pick to the
    /// top of Draw (`0x41eaec` IL_0173, IL_01f8, IL_026c): native 24 -> 18,
    /// Draw [Strike, Defend x3].
    #[test]
    fn wah_ki_attacks_twice_then_moves_a_discard_card_to_draw_top() {
        let strike = (CardId::StrikeFool, 0);
        let mut fight = fight(&[(CardId::WahKi, 0)], &[DEFEND; 3], &[strike], &[]);
        fight.play((CardId::WahKi, 0), Some(0)).unwrap();
        assert!(fight.state.pending.is_none());
        assert_eq!(fight.hp(), [18, 21]);
        assert_eq!(fight.pile(PileId::Draw), [strike, DEFEND, DEFEND, DEFEND]);
        assert_eq!(fight.pile(PileId::Discard), [(CardId::WahKi, 0)]);
    }

    /// The Hierophant adds its `Cards` distinct Colorless cards as fresh L0
    /// cards with no cost row, in one plural Hand/Bottom add (`0x417f9c`
    /// IL_0071-IL_007f): one Generation draw, three generated records, and
    /// every result carries the default instance (native: three Colorless
    /// cards at their printed costs). With Hand at nine the plural add
    /// overflows to Discard card by card.
    #[test]
    fn the_hierophant_adds_fresh_cards_in_one_plural_add() {
        use crate::catalog::{CompiledArg, RewardPool};
        let seeded = crate::rng::Xoshiro256StarStar::from_seed(0);
        let mut state = HotState::at_defaults();
        state.reward_card_pool = Some(RewardPool::Fool);
        state.fully_unlocked_card_pool_epochs = true;
        state.rng.set(
            RngStream::Generation,
            RngStreamState {
                words: seeded.words,
                counter: seeded.counter,
            },
        );
        state.next_card_uid = 100;
        let hierophant = identity((CardId::TheHierophant, 0));
        let pool = {
            let mut builder = CatalogBuilder::new();
            builder.intern(hierophant).unwrap();
            builder.build().colorless_generation_pool()
        };
        let mut preview = state.clone();
        let shuffled = crate::engine::cards::shuffle_generation_slice(&mut preview, &pool).unwrap();
        let mut builder = CatalogBuilder::new();
        let source_atom = builder.intern(hierophant).unwrap();
        for id in shuffled.iter().copied().take(3) {
            builder.intern(identity((id, 0))).unwrap();
        }
        let catalog = builder.build();
        assert_eq!(catalog.colorless_generation_pool(), pool);
        for uid in 0..9 {
            state.piles.get_mut(PileId::Hand).make_mut().push(HotCard {
                uid,
                atom: source_atom,
                flags: 0,
            });
        }
        let spec = *catalog.spec(source_atom).unwrap();
        let args = [CompiledArg::I(3)];
        let mut events = Vec::new();
        super::super::fool_token::fool_the_hierophant(&mut super::StepCtx {
            state: &mut state,
            catalog: &catalog,
            spec: &spec,
            source_uid: 8,
            target: None,
            selection: None,
            x_value: 0,
            args: &args,
            events: &mut events,
        })
        .unwrap();
        assert_eq!(state.rng.get(RngStream::Generation).counter, 1);
        assert_eq!(state.piles.get(PileId::Hand).len(), 10);
        assert_eq!(state.piles.get(PileId::Discard).len(), 2);
        let generated: Vec<_> = state
            .piles
            .get(PileId::Hand)
            .as_slice()
            .iter()
            .chain(state.piles.get(PileId::Discard).as_slice())
            .filter(|card| card.uid >= 100)
            .map(|card| {
                assert_eq!(card.flags, 0, "no physical cost row");
                assert_eq!(
                    state.card_states.get(card.uid),
                    crate::hot::CardInstanceState::default()
                );
                catalog.spec(card.atom).unwrap().identity.id
            })
            .collect();
        assert_eq!(generated, shuffled[..3]);
        assert_eq!(state.history.owner_generated_cards_combat, 3);
    }

    /// Simpleton+ now stacks SimpletonPower 2 at cost 2 (`OnUpgrade`
    /// `0xfd123`), and Sorrowful Strike adds one Sadness (Cards 1,
    /// `get_CanonicalVars` IL_0019): native SimpletonPower 2, Energy 9 -> 7,
    /// then 24 -> 11 and Hand [Sadness]. v0.115.0: Simpleton costs 1 at
    /// both levels (`.ctor` `0xff625` IL_0002), so Energy 9 -> 8 -> 7.
    #[test]
    fn simpleton_plus_stacks_two_and_sorrowful_strike_adds_one_sadness() {
        let simpleton_plus = (CardId::Simpleton, 1);
        let sorrowful = (CardId::SorrowfulStrike, 0);
        let mut fight = fight(&[simpleton_plus, sorrowful], &[DEFEND; 3], &[], &[SADNESS]);
        fight.play(simpleton_plus, None).unwrap();
        assert_eq!(fight.state.powers.value(PowerId::Simpleton), 2);
        assert_eq!(fight.state.energy, 8);
        fight.play(sorrowful, Some(0)).unwrap();
        assert_eq!(fight.hp(), [11, 21]);
        assert_eq!(fight.pile(PileId::Hand), [SADNESS]);
        assert_eq!(fight.state.energy, 7);
    }

    /// Timber's v0.114.0 single-context body through the step
    /// (`fool_uncommon::fool_timber`, `damage::player_timber`), with the
    /// v0.115.0 Damage 22 / 27 (`get_CanonicalVars` `0x103f58` IL_0009).
    /// Timber 22 on a 30 HP Toadpole kills nothing and earns no second hit;
    /// Timber+ 27 kills it and the one OnKillDamage 35 hits the 50 HP
    /// survivor.
    #[test]
    fn timber_hits_then_waves_on_a_kill() {
        assert!(super::super::fool_uncommon::IMPLEMENTED.contains(&StepKind::FoolTimber));
        let timber = (CardId::Timber, 0);
        let timber_plus = (CardId::Timber, 1);
        let mut fight = fight(&[timber, timber_plus], &[DEFEND; 3], &[], &[]);
        fight.state.monsters_mut()[1].max_hp = 30;
        fight.state.monsters_mut()[1].hp = 30;
        fight.play(timber, Some(1)).unwrap();
        assert_eq!(fight.hp(), [24, 8]);
        assert_eq!(fight.state.energy, 6);
        fight.state.monsters_mut()[0].max_hp = 50;
        fight.state.monsters_mut()[0].hp = 50;
        fight.play(timber_plus, Some(1)).unwrap();
        assert_eq!(fight.hp(), [15]);
        assert_eq!(fight.state.energy, 3);
        assert!(!fight.state.history.over);
    }
}

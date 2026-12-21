//! Card-step bodies for the `content/cards/fool_rare.py` family — GENERATED ONCE, THEN OWNED BY HAND.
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
    StepKind::FoolMotif,   // v0.114.0: moved from fool_uncommon (rarity)
    StepKind::FoolArchery, // v0.114.0: moved from fool_uncommon (rarity)
    // v0.113.0 Fool part 3c (#4181).
    StepKind::FoolLullaby,
    StepKind::FoolHoning,
    StepKind::FoolMelodicShot,
    StepKind::FoolRepeatShot,
    StepKind::FoolSkyShot,
    StepKind::FoolMyShinies,
    // fool3b arrows
    StepKind::FoolCoveringFire,
    StepKind::FoolQuietus,
    StepKind::FoolYah,
    // fool3b select
    StepKind::FoolCoda,
    // fool3b gen
    StepKind::FoolBrightenUp,
    // fool3b unread
    StepKind::FoolNail,
    StepKind::FoolSelfDeprecate,
    // fool3b prim
    StepKind::FoolChoChorus,
    StepKind::FoolWahSymphony,
    // fool3b shots
    StepKind::FoolBounce,
    // fool3b genpow
    StepKind::FoolEnnui,
    // Fool 4c
    StepKind::FoolMythicForm,
    // v0.113.0 Fool part 3d (#4181).
    StepKind::FoolKiVerse,
    StepKind::FoolEncore,
    StepKind::FoolEnsemble,
    StepKind::FoolShowOff,
    // fool3b ecstasy
    StepKind::FoolEcstasy,
    // fool4b autoplay
    StepKind::FoolSimpleton,
    // v0.114.0 (Florescence is now a generic `select` row,
    // `engine::selection`'s `Operation::RegentHandTransform`).
    StepKind::FoolOptimism,
];

/// `("fool_bounce", StretchPower)` — apply StretchPower; the card's
/// `BeforeHandDraw` returns it to Hand the turn after it was played.
///
/// v0.113.0 `Bounce/<OnPlay>d__7::MoveNext` (`0x3d68dc`): IL_001e-IL_0050
/// `PowerCmd.Apply<StretchPower>(owner, DynamicVars["StretchPower"]
/// .BaseValue, owner, card)` ([`crate::engine::stretch::apply_owner_stretch`]);
/// nothing else. StretchPower 10 / 13 (`get_CanonicalVars` `0xe7218`,
/// `OnUpgrade` `0xe72c3` +3).
///
/// `Bounce/<BeforeHandDraw>d__8::MoveNext` (`0x3d67bc`) and its predicate
/// `<BeforeHandDraw>b__8_0` (`0xe72e0`) are, token for token, Bolas's
/// (`<BeforeHandDraw>d__6` `0x3d5b68`, `b__6_0` `0xe6e2a`): for the owner's
/// draw (IL_0021-IL_002c), when a `CardPlayFinished` entry of this card
/// `HappenedLastPlayerTurn` (IL_0033-IL_0055) and the card is not in Hand
/// (IL_0057-IL_006f), `CardPileCmd.Add(card, Hand, Bottom)` (IL_0071-IL_0076).
/// So Bounce joins the Batch139 self-return listeners
/// (`engine::cards::SELF_RETURN_IDS`).
pub(crate) fn fool_bounce(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_bounce")?;
    let amount =
        i32::try_from(amount).map_err(|_| EngineRefusal::CounterOverflow("fool_bounce"))?;
    crate::engine::stretch::apply_owner_stretch(ctx.state, amount, ctx.events)
}

/// `("fool_brighten_up", Joy, Sadness)` — `Sadness` Sadness into Hand, then
/// `Joy` Joy into Hand.
///
/// v0.113.0 `BrightenUp/<OnPlay>d__9::MoveNext` (`0x3d77e4`): a cosmetic
/// Cast `TriggerAnim` (IL_002d-IL_004c), then a list of `Sadness` fresh
/// `CreateCard<Sadness>(owner)` (IL_00a9-IL_00f2) and one
/// `CardPileCmd.AddGeneratedCardsToCombat(list, Hand (2), owner, Bottom (1))`
/// at IL_00f5-IL_00fd; a sfx (IL_015b-IL_0165, presentation); then a list of
/// `Joy` fresh `CreateCard<Joy>(owner)` (IL_016a-IL_01b3) and a second
/// `AddGeneratedCardsToCombat(list, Hand, owner, Bottom)` at IL_01b6-IL_01be.
/// No combat test in the body. Joy 2 / 3 (`OnUpgrade` `0xe787b` +1),
/// Sadness 2 (`get_CanonicalVars` `0xe7803`, named vars "Joy" and
/// "Sadness").
pub(crate) fn fool_brighten_up(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [joy, sadness] = super::fool_shared::int_args(ctx, "fool_brighten_up")?;
    super::fool_shared::generate_fresh_bottom(
        ctx,
        crate::ids::CardId::Sadness,
        sadness,
        crate::hot::PileId::Hand,
    )?;
    super::fool_shared::generate_fresh_bottom(
        ctx,
        crate::ids::CardId::Joy,
        joy,
        crate::hot::PileId::Hand,
    )
}

/// `("fool_cho_chorus", Block)` — Block, then AutoPlay every Wah or Ki card
/// in Hand.
///
/// v0.113.0 `ChoChorus/<OnPlay>d__9::MoveNext` (`0x3dab24`): a cosmetic
/// PowerUp `TriggerAnim` (IL_0031-IL_0050) and `PlayMelodyVfx(owner, Cho)`
/// (IL_00ae-IL_00b9), then IL_0117-IL_0133 `CreatureCmd.GainBlock(owner,
/// Block, cardPlay, false)`. Then IL_0191-IL_01c8 snapshots
/// `Hand.Cards.Where(<b__9_0>).ToList()`, where `<b__9_0>` (`0x3dab06`) is
/// `Tags` contains Wah 6 or Ki 8, and IL_01e2-IL_01fa awaits
/// `CardCmd.AutoPlay(choiceContext, card, null, ...)` per member, in Hand
/// order. Block 12 / 15 (`OnUpgrade` `0xe8bcb` +3).
///
/// v0.115.0 (#4726): `.ctor` `0xebc89` cost 3 -> 2 (IL_0002) and
/// `get_CanonicalVars` `0xebcd3` `BlockVar` 14 -> 10 (props 8; `OnUpgrade`
/// +4 unchanged): Block 10 / 14 from the regenerated rows. `<OnPlay>d__11`
/// (`0x3ece44`) differs only in metadata tokens.
///
/// The frozen Hand snapshot and its serial AutoPlay are
/// `engine::play::cho_chorus_hand_auto_plays` (Fool part 4b, #4181): each
/// member is played from Hand with its live model; a member that left Hand
/// refuses by name. Under an ActionReplay lifecycle a snapshot whose member
/// can park is frozen into a `FrozenAutoBatchSource::ChoChorus` batch, so the
/// rest resumes after the choice; outside one a parking child refuses.
pub(crate) fn fool_cho_chorus(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block] = super::fool_shared::int_args(ctx, "fool_cho_chorus")?;
    super::fool_shared::gain_block(ctx, block)?;
    crate::engine::play::cho_chorus_hand_auto_plays(ctx)
}

/// `("fool_coda", Damage)` — one ordinary attack; the cost term lives in
/// `engine::play`.
///
/// v0.113.0 `Coda/<OnPlay>d__9::MoveNext` (`0x3dc200`): `ThrowIfNull(
/// cardPlay.Target)` (IL_0025-IL_0034), a cosmetic Cast `TriggerAnim`
/// (IL_003a-IL_0059), then IL_00b4-IL_00ea `DamageCmd.Attack(Damage
/// .BaseValue).FromCard(cardPlay).Targeting(target).Execute`; nothing after
/// it. Damage 40 / 55 (`OnUpgrade` `0xe9597` +15). The card's own
/// `TryModifyEnergyCostInCombat` (`0xe94e8`) is
/// `engine::play::fool_card_self_energy_cost`. v0.115.0 (#4726):
/// `get_CanonicalVars` `0xec64c` `DamageVar` 40 -> 45 (IL_0001), so Damage
/// 45 / 60 from the regenerated rows; the cost term reads `MelodyCount`.
pub(crate) fn fool_coda(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_coda")?;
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

/// `("fool_covering_fire", CoveringFirePower)` — gain Covering Fire.
///
/// v0.113.0 `CoveringFire/<OnPlay>d__7::MoveNext` (`0x3debe8`):
/// IL_001e-IL_0050 `PowerCmd.Apply<CoveringFirePower>(owner, DynamicVars[
/// "CoveringFirePower"].BaseValue, owner, card)`. CoveringFirePower 8 / 11
/// (`OnUpgrade` `0xea3d3` +3). Its `AfterArrowShot` blocks teammates only
/// (`engine::arrow_hooks::after_arrow_shot`), so solo it holds a counter.
pub(crate) fn fool_covering_fire(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_covering_fire")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::CoveringFire, amount, "fool_covering_fire")
}

/// `("fool_ecstasy", Cards)` — gain EcstasyPower.
///
/// v0.113.0 `Ecstasy/<OnPlay>d__5::MoveNext` (`0x3e54e8`): a cosmetic sfx and
/// `PowerUp` `TriggerAnim` (IL_0024-IL_0053), then IL_00ae-IL_00db
/// `PowerCmd.Apply<EcstasyPower>(owner, Cards.BaseValue, owner, card)`.
/// Cards 1 at both levels (`get_CanonicalVars` `0xed037`; `OnUpgrade`
/// `0xed08f` lowers the cost by 1). A first stack joins the
/// acquisition-ordered `AfterPlayerTurnStart` walk
/// ([`super::fool_shared::apply_owner_power`]); its body is
/// `engine::turn::tick_ecstasy` (`EcstasyPower/<AfterPlayerTurnStart>d__6`
/// `0x37a2ec`). The walk holds at most seven stored listeners (nine with
/// Entropy and Hibernate); one more refuses by name at registration.
pub(crate) fn fool_ecstasy(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_ecstasy")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Ecstasy, amount, "fool_ecstasy")
}

/// `("fool_encore", Cards, EncorePower, Energy)` — energy, draw, then
/// EncorePower.
///
/// v0.113.0 `Encore/<OnPlay>d__5::MoveNext` (`0x3e58bc`): a cosmetic
/// `PowerUp` `TriggerAnim` (IL_0030-IL_0050), `PlayerCmd.GainEnergy(
/// Energy.IntValue, owner)` (IL_00aa-IL_00c5), `CardPileCmd.Draw(
/// choiceContext, Cards.BaseValue, owner, false)` (IL_011f-IL_013c), then
/// `PowerCmd.Apply<EncorePower>(owner, EncorePower.IntValue, owner, card)`
/// (IL_019a-IL_01d2). Energy 1, Cards 2 / 3 (`OnUpgrade` `0xed1af`),
/// EncorePower 1.
pub(crate) fn fool_encore(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards, encore, energy] = super::fool_shared::int_args(ctx, "fool_encore")?;
    let encore =
        i32::try_from(encore).map_err(|_| EngineRefusal::CounterOverflow("fool_encore"))?;
    super::fool_shared::gain_energy(ctx, energy)?;
    super::fool_shared::draw(ctx, cards)?;
    crate::engine::fool_powers::apply_owner_encore(ctx.state, encore, ctx.events)
}

/// `("fool_ennui", EnnuiPower)` — apply EnnuiPower, then raise its Sadness
/// count.
///
/// v0.113.0 `Ennui/<OnPlay>d__5::MoveNext` (`0x3e6240`): a cosmetic PowerUp
/// `TriggerAnim` (IL_0025-IL_0044), then `PowerCmd.Apply<EnnuiPower>(owner
/// creature, DynamicVars["EnnuiPower"].BaseValue, owner creature, card,
/// false)` (IL_00a5-IL_00d1); when the returned power is non-null
/// (IL_0130-IL_0131) `EnnuiPower::IncrementSadnessAmount` (`0xab1a4`:
/// `Cards.BaseValue++`, IL_0134). `PowerCmd/<Apply>d__1`1` returns null
/// exactly while the combat is ending, before the power exists, which is the
/// gate [`super::templates::apply_exact_ordered_player_power`] applies; a
/// Counter power stacks onto the one live instance, so its `Cards` grows by
/// one per play. EnnuiPower 2 / 3 (`get_CanonicalVars` `0xed45e`, `OnUpgrade`
/// `0xed4bb` +1). Its BeforeHandDraw and ModifyHandDraw are in `engine::turn`.
pub(crate) fn fool_ennui(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let applies = !crate::engine::damage::damage_combat_is_ending(ctx.state);
    super::templates::apply_exact_ordered_player_power(
        ctx,
        "fool_ennui",
        PowerId::Ennui,
        &[(CardId::Ennui, 0, 2), (CardId::Ennui, 1, 3)],
        super::templates::FanoutOrder::BeforeHandDraw,
    )?;
    if applies {
        let cards = ctx
            .state
            .fanouts
            .fool_ennui_cards()
            .checked_add(1)
            .ok_or(EngineRefusal::CounterOverflow("Ennui Cards"))?;
        ctx.state.fanouts.set_fool_ennui_cards(cards);
    }
    Ok(())
}

/// `("fool_ensemble", Cards)` — apply EnsemblePower; alone it does nothing
/// more.
///
/// v0.113.0 `Ensemble/<OnPlay>d__7::MoveNext` (`0x3e6608`): IL_001e-IL_004b
/// `PowerCmd.Apply<EnsemblePower>(owner, DynamicVars.Cards.BaseValue, owner,
/// card)`, nothing else (Exhaust is the row's keyword). Cards 4 / 5
/// (`OnUpgrade` `0xed647`).
///
/// `EnsemblePower` never touches its owner's own cards:
/// `TryModifyEnergyCostInCombatLate` (`0xab245`) zeroes a card's cost only
/// when `ShouldSkip` (`0xab2b0`) is false, and `ShouldSkip` returns true for
/// any card whose owner is the power's owner (IL_000c-IL_0023) and otherwise
/// keeps only a teammate's Hand (2) or Play (5) card (IL_0025-IL_006e);
/// `<AfterCardPlayed>d__5::MoveNext` (`0x37a99c`) decrements only for a
/// CardPlay by another player (IL_001e-IL_0035). For a lone player the power
/// is inert. `get_MultiplayerConstraint` (`0xed5e4`, MultiplayerOnly) only
/// shapes the reward pool; `CanPlay` never reads it and the card targets
/// Self. Beside a teammate the power would reprice that player's hand, which
/// no party document carries, so the body refuses there by name, as
/// admission does for a live EnsemblePower.
pub(crate) fn fool_ensemble(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_ensemble")?;
    if ctx.state.multiplayer_ally_key != 0 {
        return Err(EngineRefusal::MalformedArgs("Ensemble teammate card costs"));
    }
    super::fool_shared::apply_owner_power(ctx, PowerId::Ensemble, amount, "fool_ensemble")
}

/// `("fool_honing", HoningPower)` — apply HoningPower.
///
/// v0.113.0 `Honing/<OnPlay>d__5::MoveNext` (`0x3f1b08`): a cosmetic
/// `PowerUp` `TriggerAnim`, then IL_00d1 `PowerCmd.Apply<HoningPower>(owner,
/// DynamicVars["HoningPower"].BaseValue, owner, card)`. HoningPower 50 at
/// both levels (the upgrade lowers the cost). Its multiplicative term is in
/// `engine::damage`'s attack fold.
pub(crate) fn fool_honing(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_honing")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Honing, amount, "fool_honing")
}

/// `("fool_ki_verse", KiVersePower)` — apply KiVersePower.
///
/// v0.113.0 `KiVerse/<OnPlay>d__5::MoveNext` (`0x3f5868`): a cosmetic
/// `PowerUp` `TriggerAnim` (IL_002c-IL_004c), `MelodyCmd.PlayMelodyVfx(owner,
/// Ki)` (IL_00a6-IL_00b2, presentation only), then IL_010d-IL_013f
/// `PowerCmd.Apply<KiVersePower>(owner, DynamicVars["KiVersePower"]
/// .BaseValue, owner, card)`. KiVersePower 1 / 2 (`OnUpgrade` `0xf3807`). The
/// power is a `GeneratePlayCount` modifier ([`crate::engine::fool_powers::
/// ki_verse_applies`]). v0.115.0 deleted `KiVersePower::AfterSideTurnEnd`
/// (v0.114.0 `0xae81c`), so it is no longer a side-end removal token: an
/// unused Ki Verse persists across turns until its Decrement consumes it.
pub(crate) fn fool_ki_verse(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_ki_verse")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::KiVerse, amount, "fool_ki_verse")
}

/// `("fool_lullaby", LullabyPower)` — apply LullabyPower.
///
/// v0.113.0 `Lullaby/<OnPlay>d__5::MoveNext` (`0x3f7774`): a cosmetic
/// `PowerUp` `TriggerAnim`, then IL_00d1 `PowerCmd.Apply<LullabyPower>(owner,
/// DynamicVars["LullabyPower"].BaseValue, owner, card)`. LullabyPower 20 at
/// both levels.
///
/// A first application creates the power, and `PowerCmd/<Apply>d__2`
/// (`0x44b264`) then awaits its `AfterApplied` (IL_056c); a restack goes
/// through `ModifyAmount` (IL_00c6) instead. `LullabyPower::AfterApplied`
/// (`0xae63c`) sets `ProccdThisTurn` when Cho, Wah and Ki have all been
/// played this turn (IL_000d-IL_0044), so a Lullaby that arrives after the
/// three melodies does not answer this turn. Its `AfterCardPlayed` is
/// `engine::play::apply_fool_after_card_played`.
///
/// v0.115.0 (#4726): `Lullaby::get_CanonicalVars` (`0xf7362`) LullabyPower
/// 12 -> 16 (`OnUpgrade` +4: 16 / 20, the regenerated rows), and the
/// once-per-turn bool becomes `Data.paidCompletions` (`InitInternalData`
/// `0xb133f`). `LullabyPower::AfterApplied` (`0xb1348`) reads `c =
/// MelodyCmd.AllMelodiesCompletion(Owner.Player)` (IL_0017) and, when it has
/// a value, `paidCompletions.Add(c)` (IL_001c-IL_0038): a Lullaby that
/// arrives while all three are held does not pay for that completion, but
/// pays for the next one after a `LoseAll`.
pub(crate) fn fool_lullaby(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_lullaby")?;
    let created = ctx.state.powers.value(PowerId::Lullaby) <= 0;
    super::fool_shared::apply_owner_power(ctx, PowerId::Lullaby, amount, "fool_lullaby")?;
    let mut melody = ctx.state.fanouts.fool_melody();
    if created
        && ctx.state.powers.value(PowerId::Lullaby) > 0
        && let Some(completion) = melody.all_melodies_completion()
    {
        crate::engine::melody::MelodySet::insert_paid(&mut melody.lullaby_paid, completion)
            .ok_or(EngineRefusal::CounterOverflow("Lullaby paid completions"))?;
        ctx.state.fanouts.set_fool_melody(melody);
    }
    Ok(())
}

/// `("fool_melodic_shot", CalculatedHits, CalculationBase, CalculationExtra,
/// Damage)` — one arrow shot of `1 + MelodiesThisTurn` hits.
///
/// v0.113.0 `MelodicShot/<OnPlay>d__10::MoveNext` (`0x3f98f0`): IL_0045
/// `DamageCmd.Attack(Damage)`, IL_004a `FromArrow`, IL_0056 `FromCard`,
/// IL_005c-IL_0085 `WithHitCount((int)CalculatedHits.Calculate(target))`,
/// IL_009a `Targeting`, IL_00f6 `ArrowCmd.ShootArrowAtTarget`. The hit count
/// is computed while the command is built, before the shot.
/// `CalculatedVar::Calculate` (`0x115850`) is `Base + Extra * multiplier`
/// (IL_0054-IL_0070) with the multiplier `<>c::<get_CanonicalVars>b__9_0`
/// (`0x3f98de`) = `MelodyCmd.MelodiesThisTurn(owner)`; Base and Extra are 1
/// at both levels. Melodic Shot carries no melody tag, so its own play does
/// not count. v0.115.0 (#4726): the multiplier `<>c::<get_CanonicalVars>
/// b__9_0` (`0x40b9ce`) reads `MelodyCmd.MelodyCount(owner)` (IL_0007),
/// melodies held since the last `LoseAll`.
pub(crate) fn fool_melodic_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_calculated, base, extra, damage] =
        super::fool_shared::int_args(ctx, "fool_melodic_shot")?;
    let melodies = i64::from(ctx.state.fanouts.fool_melody().melody_count());
    let hits = extra
        .checked_mul(melodies)
        .and_then(|value| value.checked_add(base))
        .ok_or(EngineRefusal::CounterOverflow("fool_melodic_shot hits"))?;
    super::fool_shared::shoot_target(ctx, damage, hits).map(|_| ())
}

/// `("fool_my_shinies", CalculatedHits, CalculationBase, CalculationExtra,
/// Damage, Gold)` — an attack of one hit per `Gold` gold held.
///
/// v0.113.0 `MyShinies/<OnPlay>d__6::MoveNext` (`0x3fc4f8`):
/// `hits = (int)CalculatedHits.Calculate(target)`, then
/// `DamageCmd.Attack(Damage).WithHitCount(hits).FromCard.Targeting(target)
/// .Execute`; it spends no gold. `CalculatedVar::Calculate` (`0x115850`) is
/// `Base + Extra * m` with `m = <>c::<get_CanonicalVars>b__5_0` (`0x3fc4ce`)
/// `= (decimal)Owner.Gold / Gold.BaseValue`, and the `op_Explicit` truncates
/// toward zero. Base 0, Extra 1, Damage 1, Gold 20 / 10.
pub(crate) fn fool_my_shinies(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_calculated, base, extra, damage, gold_per_hit] =
        super::fool_shared::int_args(ctx, "fool_my_shinies")?;
    let gold = i64::from(ctx.state.gold);
    if gold_per_hit <= 0 || gold < 0 || base < 0 || extra < 0 {
        return Err(EngineRefusal::MalformedArgs("fool_my_shinies"));
    }
    // Every term is nonnegative, so the exact Decimal `Base + Extra * gold /
    // Gold` truncates to this integer quotient.
    let hits = base
        .checked_mul(gold_per_hit)
        .and_then(|value| {
            extra
                .checked_mul(gold)
                .and_then(|more| value.checked_add(more))
        })
        .map(|value| value / gold_per_hit)
        .ok_or(EngineRefusal::CounterOverflow("fool_my_shinies hits"))?;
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

/// `("fool_mythic_form", 1)` — apply MythicFormPower 1; an upgraded play
/// also raises the power's `Upgraded` var (Fool 4c, #4181).
///
/// v0.113.0 `MythicForm/<OnPlay>d__5::MoveNext` (`0x3fc64c`): a cosmetic
/// PowerUp `TriggerAnim` (IL_0024-IL_0099), then IL_009e-IL_00c1
/// `PowerCmd.Apply<MythicFormPower>(owner, Decimal.One, owner, card)` (the
/// card has no `CanonicalVars`; the overlay's literal 1), then
/// IL_0120-IL_012c `if (IsUpgraded && power != null)
/// power.IncrementUpgraded()` (`0xaed10`: `Upgraded.BaseValue++`). `Apply`
/// returns null while the combat is ending (`PowerCmd/<Apply>d__1`1`), so
/// neither write happens then. MythicFormPower is a Buff (`0xaec8d`)
/// Counter (`0xaec90`) whose one hook is `BeforeHandDraw` (`0xaecbc`):
/// [`crate::engine::turn::run_mythic_form_before_hand_draw`].
///
/// v0.114.0 `MythicForm/<OnPlay>d__5::MoveNext` (RVA `0x400374`): the
/// cosmetic `TriggerAnim` (IL_0044), then `PowerCmd.Apply<MythicFormPower>(
/// owner, Decimal.One, owner, card)` (IL_00c1), whose result is only awaited
/// (IL_0113); nothing follows. The `IncrementUpgraded` call is gone, and
/// `MythicFormPower` has no `IncrementUpgraded` and no `Upgraded` var any
/// more, so both levels apply MythicFormPower 1 and nothing else.
pub(crate) fn fool_mythic_form(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    super::templates::apply_exact_ordered_player_power(
        ctx,
        "fool_mythic_form",
        PowerId::MythicForm,
        &[(CardId::MythicForm, 0, 1), (CardId::MythicForm, 1, 1)],
        super::templates::FanoutOrder::BeforeHandDraw,
    )
}

/// `("fool_nail", Damage, Power)` — on an impaled target only: an ordinary
/// attack, then Weak and Vulnerable.
///
/// v0.113.0 `Nail/<OnPlay>d__8::MoveNext` (`0x3fc7d8`): after
/// `ThrowIfNull(cardPlay.Target)` (IL_002d-IL_003c), IL_0042-IL_0053
/// `if (!ArrowCmd.CreatureIsImpaledByArrow(target)) leave` — the body does
/// nothing at all on a target that is not impaled. Otherwise IL_0058-IL_009f
/// `DamageCmd.Attack(Damage).FromCard(cardPlay).Targeting(target)
/// .WithHitFx(..).Execute` (no `FromArrow`), then IL_00fb-IL_012d
/// `PowerCmd.Apply<WeakPower>(target, Power, owner, card)` and
/// IL_0189-IL_01bb `PowerCmd.Apply<VulnerablePower>(target, Power, owner,
/// card)`, the shared `weak` / `vulnerable` step bodies. Damage 25 / 30,
/// Power 2 / 3 (v0.115.0 `sts2.dll` `370a9fc5…`: `get_CanonicalVars`
/// `0xf953b` IL_0009 25, was 20; `OnUpgrade` `0xf95bf` +5 / +1 unchanged).
pub(crate) fn fool_nail(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage, power] = super::fool_shared::int_args(ctx, "fool_nail")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    if !super::fool_shared::target_is_impaled(ctx, target) {
        return Ok(());
    }
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )?;
    super::fool_shared::weak_target(ctx, power)?;
    super::fool_shared::vulnerable_target(ctx, power)
}

/// `("fool_quietus", QuietusPower)` — gain Quietus.
///
/// v0.113.0 `Quietus/<OnPlay>d__7::MoveNext` (`0x403b2c`): IL_001e-IL_0050
/// `PowerCmd.Apply<QuietusPower>(owner, DynamicVars["QuietusPower"]
/// .BaseValue, owner, card)`. 2 / 3 (`OnUpgrade` `0xf930f` +1). The power's
/// shot mark, damage factor and removals are `engine::arrow_hooks`.
pub(crate) fn fool_quietus(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_quietus")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Quietus, amount, "fool_quietus")
}

/// `("fool_repeat_shot", Damage)` — X-cost: one arrow shot of X hits.
///
/// v0.113.0 `RepeatShot/<OnPlay>d__11::MoveNext` (`0x406710`): IL_0036
/// `x = ResolveEnergyXValue()`; IL_003c-IL_0040 leaves the body when
/// `x <= 0` (nothing is shot); otherwise `DamageCmd.Attack(Damage)
/// .WithHitCount(x).FromCard(...).FromArrow().Targeting(target)` and
/// `ArrowCmd.ShootArrowAtTarget`. Damage 15 / 20.
pub(crate) fn fool_repeat_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_repeat_shot")?;
    let hits = ctx.x_value;
    if hits <= 0 {
        return Ok(());
    }
    super::fool_shared::shoot_target(ctx, damage, hits).map(|_| ())
}

/// `("fool_self_deprecate", Joy, Sadness)` — Sadness into the owner's Hand;
/// Joy into every OTHER living player's Hand.
///
/// v0.113.0 `SelfDeprecate/<OnPlay>d__9::MoveNext` (`0x409580`):
/// IL_0027-IL_0070 builds a list of `Sadness.BaseValue` fresh
/// `CombatState.CreateCard<Sadness>(owner)`, then IL_0073-IL_007b one plural
/// `CardPileCmd.AddGeneratedCardsToCombat(list, Hand (2), owner, true)`
/// (`<AddGeneratedCardsToCombat>d__6` `0x43d984` gates only on
/// `IsInProgress`, IL_0039-IL_0043: the record-before-ending transaction, as
/// Rummage). An `SfxCmd` (presentation), then IL_00e8-IL_011c walks
/// `GetTeammatesOf(owner creature)` filtered by `<OnPlay>b__9_0` (`0xfb653`:
/// alive, a player, and `Player != Owner`), and per teammate builds `Joy`
/// fresh `CreateCard<Joy>(teammate.Player)` (IL_014f-IL_018f) handed to one
/// plural `AddGeneratedCardsToCombat(list, Hand, Owner, true)`
/// (IL_0191-IL_019b): the local owner is the creator, the teammate the
/// card's owner. Solo that filter is empty. With the represented remote
/// ally (`multiplayer_ally_key == 1`) alive, its batch is
/// [`crate::engine::cards::inject_owner_created_remote_hand_bottom_record_before_ending`]
/// per Joy; each plural command's leading `IsInProgress` gate is
/// `history.over`, as Glimpse Beyond's (Fool 4c, #4181). The card is
/// `MultiplayerOnly` (`get_MultiplayerConstraint` `0xfb5a0`). The catalog
/// closes over the L0 Sadness and Joy (`StepKind::FoolSelfDeprecate`).
///
/// v0.114.0 (`<OnPlay>d__9::MoveNext` `0x40d288`, the body unchanged up to
/// metadata tokens) lowers Joy to 1 (`get_CanonicalVars` `0xfc01a` IL_000e,
/// `Decimal.One`); `OnUpgrade` (`0xfc08f`) still adds 1. Sadness 1, Joy
/// 1 / 2; the step reads the level's vars.
pub(crate) fn fool_self_deprecate(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [joy, sadness] = super::fool_shared::int_args(ctx, "fool_self_deprecate")?;
    let sadness: usize = sadness
        .try_into()
        .map_err(|_| EngineRefusal::MalformedArgs("fool_self_deprecate Sadness"))?;
    let joy: usize = joy
        .try_into()
        .map_err(|_| EngineRefusal::MalformedArgs("fool_self_deprecate Joy"))?;
    if ctx.state.multiplayer_ally_key > 1 {
        return Err(EngineRefusal::MalformedArgs(
            "Self Deprecate represented teammate order",
        ));
    }
    fn apply(
        state: &mut crate::hot::HotState,
        catalog: &crate::catalog::Catalog,
        (joy, sadness): (usize, usize),
        events: &mut Vec<crate::engine::Event>,
    ) -> Result<(), EngineRefusal> {
        crate::engine::cards::inject_generated_record_before_ending_bottom(
            state,
            catalog,
            crate::catalog::CardIdentity {
                id: CardId::Sadness,
                upgrade: 0,
                enchantment: None,
            },
            sadness,
            crate::hot::PileId::Hand,
            events,
        )?;
        // The teammate list is read after the Sadness batch (IL_00f5-IL_011c).
        let teammate_live =
            state.multiplayer_ally_key == 1 && state.fanouts.multiplayer_ally().alive;
        if !teammate_live || joy == 0 || state.history.over {
            return Ok(());
        }
        for _ in 0..joy {
            crate::engine::cards::inject_owner_created_remote_hand_bottom_record_before_ending(
                state,
                catalog,
                1,
                crate::catalog::CardIdentity {
                    id: CardId::Joy,
                    upgrade: 0,
                    enchantment: None,
                },
                events,
            )?;
        }
        Ok(())
    }
    // The two Player batches are one card body: a late remote refusal must
    // not expose the local batch.
    let mut probe = ctx.state.clone();
    apply(&mut probe, ctx.catalog, (joy, sadness), &mut Vec::new())?;
    apply(ctx.state, ctx.catalog, (joy, sadness), ctx.events)
}

/// `("fool_show_off", AimPower, BaseAim, ShowOffPower)` — Aim, then a
/// ShowOffPower instance linked to this card.
///
/// v0.113.0 `ShowOff/<OnPlay>d__17::MoveNext` (`0x40b56c`): IL_0025-IL_0057
/// `PowerCmd.Apply<AimPower>(owner, DynamicVars["AimPower"].BaseValue, owner,
/// card)`, where that var is `CurrentAim` (`set_CurrentAim` `0xfc1b4`;
/// `UpdateAim` `0xfc304`: `BaseAim + IncreasedAim`), then IL_00b3-IL_00e5
/// `PowerCmd.Apply<ShowOffPower>(owner, ShowOffPower.BaseValue, owner, card)`
/// and `set_ShowOffInstance(this)` on the result (IL_0141-IL_0149). BaseAim
/// 5 at both levels (`get_CanonicalVars` `0xfc1fc`), ShowOffPower 2 / 3
/// (`OnUpgrade` `0xfc293`). v0.115.0 (`ShowOff/<OnPlay>d__17` `0x41d6cc`,
/// same shape): `get_CanonicalVars` (`0xff1cc`) makes ShowOffPower 3
/// (IL_003a `ldc.i4.3`, BaseAim still 5 at IL_0019) and `OnUpgrade`
/// (`0xff263`) still adds 1, so ShowOffPower 3 / 4 (the generated row's
/// third argument). The row's `AimPower` argument is the harness's
/// ungrown `CurrentAim`; the live value is
/// [`crate::engine::fool_powers::show_off_current_aim`].
pub(crate) fn fool_show_off(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [_aim, base_aim, amount] = super::fool_shared::int_args(ctx, "fool_show_off")?;
    let base_aim =
        i32::try_from(base_aim).map_err(|_| EngineRefusal::CounterOverflow("fool_show_off"))?;
    let amount =
        i32::try_from(amount).map_err(|_| EngineRefusal::CounterOverflow("fool_show_off"))?;
    let aim =
        crate::engine::fool_powers::show_off_current_aim(ctx.state, ctx.source_uid, base_aim)?;
    super::fool_shared::apply_aim(ctx, i64::from(aim))?;
    crate::engine::fool_powers::apply_show_off_power(ctx.state, ctx.source_uid, amount)
}

/// `("fool_simpleton", SimpletonPower)` — gain SimpletonPower (Fool part 4b,
/// #4181).
///
/// v0.113.0 `Simpleton/<OnPlay>d__3::MoveNext` (`0x40be54`) is only
/// `PowerCmd.Apply<SimpletonPower>(owner, DynamicVars["SimpletonPower"]
/// .BaseValue, owner, card, false)` (IL_009e-IL_00d1). v0.114.0
/// (`<OnPlay>d__3` `0x40fb5c`, the body unchanged up to metadata tokens)
/// changes `OnUpgrade` (`0xfd123` IL_0002-IL_0016) from a cost -1 to
/// `DynamicVars["SimpletonPower"].UpgradeValueBy(1)`: SimpletonPower 1 / 2.
/// v0.115.0 (`sts2.dll` `370a9fc5…`) `.ctor` `0xff625` IL_0002 `ldc.i4.1`
/// (was 2): cost 1 at both levels. An upgraded play therefore stacks 2 at once, which
/// the listener reads as its `Amount` loop count
/// ([`crate::engine::turn::exact_simpleton_amount`]). SimpletonPower
/// is a Buff (`get_Type` `0xb1f1f`) Counter (`get_StackType` `0xb1f22`), so
/// this is [`super::fool_shared::apply_owner_power`]. The behaviour is the
/// power's
/// `<AfterAutoPostPlayPhaseEntered>d__4::MoveNext` (`0x387804`): for the
/// owner's player (IL_0021-IL_0031), `Amount` times (IL_016b-IL_0188), take
/// the Hand cards without keyword 4 (`<>c::b__4_0` `0x3877ca`), group them
/// by `EnergyCost.GetResolved()` with X costs as 999999999 (`b__4_1`
/// `0x3877db`), take the lowest-cost group (`OrderBy` + `FirstOrDefault`,
/// IL_00a9-IL_00d2), `RunRngSet.CombatCardSelection.NextItem` one card of it
/// (IL_00df-IL_00f9) and `CardCmd.AutoPlay(choiceContext, card, null,
/// Default)` it (IL_0103-IL_010d); an empty group or null pick just moves to
/// the next iteration.
///
/// That listener is `hot::AutoPostListener::Simpleton`, run through the
/// resumable `hot::SimpletonLiveRecord` by
/// `engine::play::advance_top_simpleton_live_one`. A first attachment records
/// its acquisition order against a held Stampede
/// (`engine::turn::note_auto_post_power_acquired`), the order the two power
/// listeners run in.
pub(crate) fn fool_simpleton(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_simpleton")?;
    let old = ctx.state.powers.value(PowerId::Simpleton);
    super::fool_shared::apply_owner_power(ctx, PowerId::Simpleton, amount, "fool_simpleton")?;
    if ctx.state.powers.value(PowerId::Simpleton) > 0 {
        crate::engine::turn::note_auto_post_power_acquired(ctx.state, PowerId::Simpleton, old);
    }
    Ok(())
}

/// `("fool_sky_shot", Damage)` — one arrow shot.
///
/// v0.113.0 `SkyShot/<OnPlay>d__11::MoveNext` (`0x40c214`):
/// `DamageCmd.Attack(Damage).FromArrow().FromCard(...).Targeting(target)`
/// and `ArrowCmd.ShootArrowAtTarget`; nothing after it (Exhaust and Innate
/// are row keywords; the type declares no other gameplay member). Damage
/// 30 / 40.
pub(crate) fn fool_sky_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_sky_shot")?;
    super::fool_shared::shoot_target(ctx, damage, 1).map(|_| ())
}

/// `("fool_wah_symphony", CalculatedDamage, CalculationBase, ExtraDamage)`
/// — one all-enemy attack of `Base + Extra * (melody cards in combat)`.
///
/// v0.114.0 `WahSymphony::get_CanonicalVars` (`0x10386c`):
/// `CalculationBaseVar(6)`, `ExtraDamageVar(4)`, `CalculatedDamageVar(props
/// 8).WithMultiplier(<b__6_0>)`; `OnUpgrade` (`0x103927`) Extra +2. The
/// multiplier `<>c::<get_CanonicalVars>b__6_0` (`0x41ef9e`) is
/// `Owner.PlayerCombatState.AllCards.Count(<b__6_1>)`, and `<b__6_1>`
/// (`0x41efd9`, IL_0001-IL_001d) is `Tags.Contains(Cho 7) ||
/// Tags.Contains(Ki 8)` (the virtual `get_Tags`:
/// [`crate::engine::melody::card_carries`]). v0.113.1 (`0x41aedd`) also
/// counted Wah 6; a Wah-only card, Wah Symphony itself included
/// (`get_CanonicalTags` {Wah}), no longer counts.
/// `PlayerCombatState::get_AllCards` flattens `get_AllPiles`: Hand, Draw,
/// Discard, Exhaust, Play.
/// `<OnPlay>d__9::MoveNext` (`0x41eff8`): `PlayMelodyVfx(owner, Wah)`
/// (presentation), then IL_008b-IL_00c7 `DamageCmd.Attack(CalculatedDamage)`
/// (evaluated once, at the builder) `.FromCard.TargetingAllOpponents
/// .Execute`, unchanged from v0.113.1.
pub(crate) fn fool_wah_symphony(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    use crate::engine::melody::{MelodyTag, card_carries};
    let [_calculated, base, extra] = super::fool_shared::int_args(ctx, "fool_wah_symphony")?;
    let mut count: i64 = 0;
    for pile in crate::hot::PileId::ALL {
        for card in ctx.state.piles.get(pile).as_slice() {
            let spec = ctx
                .catalog
                .spec(card.atom)
                .ok_or(EngineRefusal::UnknownAtom(card.atom))?;
            if card_carries(spec, MelodyTag::Cho) || card_carries(spec, MelodyTag::Ki) {
                count += 1;
            }
        }
    }
    let damage = extra
        .checked_mul(count)
        .and_then(|extra| extra.checked_add(base))
        .ok_or(EngineRefusal::CounterOverflow("fool_wah_symphony"))?;
    crate::engine::damage::player_attack_all_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        damage,
        1,
        ctx.events,
    )
}

/// `("fool_yah", Energy)` — gain Yah.
///
/// v0.113.0 `Yah/<OnPlay>d__5::MoveNext` (`0x41c698`): a cosmetic `PowerUp`
/// `TriggerAnim` (IL_0025-IL_0044), then IL_009f-IL_00cc
/// `PowerCmd.Apply<YahPower>(owner, Energy.BaseValue, owner, card)`. Energy
/// 1 / 2 (`OnUpgrade` `0x103a43` +1). Its `AfterArrowDislodged` is
/// `engine::arrow_hooks`. v0.115.0 (#4726): `Yah::OnUpgrade` (`0x1069a3`)
/// is `EnergyCost.UpgradeBy(-1)` instead of Energy +1, so Yah+ costs 0 with
/// Energy 1 (the regenerated rows), and the power gains energy on every
/// dislodge (`engine::arrow_hooks::after_arrows_dislodged`).
pub(crate) fn fool_yah(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_yah")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Yah, amount, "fool_yah")
}

/// `("fool_archery", AimPower)` — apply ArcheryPower.
///
/// v0.113.0 `Archery/<OnPlay>d__5::MoveNext` (`0x3d1908`): a cosmetic
/// `PowerUp` `TriggerAnim` (IL_002f-IL_0044), then IL_00d1
/// `PowerCmd.Apply<ArcheryPower>(owner, DynamicVars["AimPower"].BaseValue,
/// owner, card)`. The power's `AfterSideTurnStart` (Aim) is in
/// `engine::turn`.
/// v0.114.0 moves this card to `fool_rare` (rarity Uncommon -> Rare,
/// `.ctor` `0xe5c74` IL_0004); the body (`<OnPlay>d__5` `0x3d58dc`) is
/// unchanged from v0.113.1 up to metadata tokens. The numbers move: AimPower
/// 6 / 8 (`get_CanonicalVars` `0xe5ca4` IL_0001, `OnUpgrade` `0xe5d03` +2);
/// the step reads the level's var.
pub(crate) fn fool_archery(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_archery")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Archery, amount, "fool_archery")
}

/// `("fool_motif", MotifPower)` — apply MotifPower.
///
/// v0.113.0 `Motif/<OnPlay>d__5::MoveNext` (`0x3fbe30`): a cosmetic `PowerUp`
/// `TriggerAnim`, then IL_00d1 `PowerCmd.Apply<MotifPower>(owner,
/// DynamicVars["MotifPower"].BaseValue, owner, card)`. MotifPower 1 at both
/// levels (the upgrade lowers the cost). Its `AfterCardPlayed` is
/// `engine::play::apply_fool_after_card_played`.
/// v0.114.0 moves this card to `fool_rare` (rarity Uncommon -> Rare,
/// `.ctor` `0xf6ad8` IL_0004); the body (`<OnPlay>d__5` `0x3ffb58`), the vars
/// and `OnUpgrade` are unchanged from v0.113.1 up to metadata tokens.
pub(crate) fn fool_motif(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_motif")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::Motif, amount, "fool_motif")
}

/// `("fool_optimism", Cards)` — exhaust every Sadness in Hand, then draw
/// that many times `Cards` (new in v0.114.0, reworked in v0.115.0).
///
/// v0.115.0 `Optimism/<OnPlay>d__5::MoveNext` (`0x410f28`, `sts2.dll`
/// `370a9fc5…`): IL_0024-IL_005e snapshot
/// `Hand.Cards.Where(<>c::<OnPlay>b__5_0).ToList()` (`0x410f1a`: `isinst
/// Sadness`), its `cardCount`, then the foreach of `CardCmd.Exhaust(
/// choiceContext, card, false, false)` per snapshot card in Hand order
/// (through IL_00fb), then IL_0121-IL_0128 `if (cardCount > 0)` and
/// IL_012e-IL_0156 `CardPileCmd.Draw(choiceContext, cardCount *
/// DynamicVars.Cards.IntValue, owner, false)` (the `mul` at IL_0149; v0.114.0
/// drew `cardCount`). The count is the snapshot's, not the number actually
/// exhausted. `get_CanonicalVars` `0xfa35c` is `CardsVar(1)` and `OnUpgrade`
/// `0xfa3d3` `Cards.UpgradeValueBy(1)`: Cards 1 / 2. The
/// `get_CanonicalKeywords` override is gone, so neither level Exhausts
/// (row keywords); `.ctor` `0xfa34f` (cost 1, Skill, Rare, Self) unchanged.
///
/// Each `CardCmd.Exhaust` (`<Exhaust>d__6`) returns at `IsOverOrEnding`
/// before its pile Add, so a combat ending mid-walk leaves the rest in Hand
/// (Second Wind's gate, `steps::ironclad_uncommon::exhaust_nonattacks_block`,
/// and v0.113.1 Growth's walk). A Dark Embrace that can suspend an exhaust
/// would need an Optimism-owned resume cursor, which is not carried: refused
/// by name.
pub(crate) fn fool_optimism(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards] = super::fool_shared::int_args::<1>(ctx, "fool_optimism")?;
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
            "Optimism exhaust under a suspending Dark Embrace",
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
                "Optimism exhaust under a suspending Dark Embrace",
            ));
        }
    }
    if snapshot.is_empty() {
        return Ok(());
    }
    let count = i64::try_from(snapshot.len())
        .ok()
        .and_then(|count| count.checked_mul(cards))
        .ok_or(EngineRefusal::CounterOverflow("fool_optimism count"))?;
    super::fool_shared::draw(ctx, count)
}

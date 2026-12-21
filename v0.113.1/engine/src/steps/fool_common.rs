//! Card-step bodies for the `content/cards/fool_common.py` family — GENERATED ONCE, THEN OWNED BY HAND.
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
use crate::ids::{PowerId, StepKind};

/// The StepKinds this family implements.
///
/// Add a kind here in the same diff that fills its body — this
/// slice is the manifest's and the admission gate's only source of
/// truth for what this family can do (D6).
pub const IMPLEMENTED: &[StepKind] = &[
    // v0.113.0 Fool part 3c (#4181).
    StepKind::FoolChoBarbs,
    StepKind::FoolDeepStretch,
    StepKind::FoolQuickShot,
    StepKind::FoolHeavyShot,
    StepKind::FoolBowSmack,
    StepKind::FoolChoReady,
    StepKind::FoolChoFirm,
    StepKind::FoolKiHop,
    StepKind::FoolNock,
    StepKind::FoolWahHammer,
    // fool3b select
    StepKind::FoolRecall,
    // fool3b gen
    StepKind::FoolJest,
    StepKind::FoolSorrowfulStrike,
    // fool3b closure
    StepKind::FoolMourningBlow,
    // Fool 4c
    StepKind::FoolRainShot,
    // Fool 5a: the pre-shuffle; the pick is `engine::selection`'s
    // `Operation::KiChant`.
    StepKind::FoolKiChant,
];

/// `("fool_bow_smack", Damage, Energy)` — an ordinary attack that refunds
/// Energy when the target was impaled before it.
///
/// v0.113.0 `BowSmack/<OnPlay>d__7::MoveNext` (`0x3d6d5c`): IL_0043-IL_004d
/// `wasImpaled = ArrowCmd.CreatureIsImpaledByArrow(cardPlay.Target)` (read
/// BEFORE the attack), IL_0062-IL_0099 `DamageCmd.Attack(Damage).FromCard
/// .Targeting(target).Execute` (no `FromArrow`: Aim does not apply), then
/// IL_00f5-IL_0117 `if (wasImpaled) PlayerCmd.GainEnergy(Energy.IntValue)`.
/// Damage 8 / 11, Energy 1.
pub(crate) fn fool_bow_smack(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage, energy] = super::fool_shared::int_args(ctx, "fool_bow_smack")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    let was_impaled = super::fool_shared::target_is_impaled(ctx, target);
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )?;
    if was_impaled {
        super::fool_shared::gain_energy(ctx, energy)?;
    }
    Ok(())
}

/// `("fool_cho_barbs", Block, ChoBarbsPower)` — Block, then temporary
/// Thorns.
///
/// v0.113.0 `ChoBarbs/<OnPlay>d__11::MoveNext` (`0x3da900`):
/// `MelodyCmd.PlayMelodyVfx(owner, Cho)` IL_0038 (presentation),
/// `CreatureCmd.GainBlock(owner, Block, cardPlay, false)` IL_00af, then
/// `PowerCmd.Apply<ChoBarbsPower>(owner, DynamicVars["ChoBarbsPower"]
/// .BaseValue, owner, card)` IL_013d. Block 7 / 9, ChoBarbsPower 3 / 4.
///
/// `ChoBarbsPower` is a `TemporaryThornsPower` (`.ctor` `0xa90b6`; Buff
/// `0xb449b`, Counter `0xb449e`). A first application's `BeforeApplied`
/// (`<BeforeApplied>d__16` `0x38c43c` IL_0016-IL_0034) applies
/// `ThornsPower(amount)` silently before the wrapper exists; a restack's
/// `AfterPowerAmountChanged` (`<AfterPowerAmountChanged>d__17` `0x38c1b0`)
/// answers its own change when the stack is not exactly that amount
/// (IL_001e-IL_0041, i.e. not the first application) with the same silent
/// `Apply<ThornsPower>(amount)` IL_0067. Either way each application adds its
/// amount to Thorns and to the wrapper, and nothing reads either in between.
/// The wrapper's side-end expiry is the `ChoBarbs` side-end token in
/// `engine::turn`, which a first stack registers.
pub(crate) fn fool_cho_barbs(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block, thorns] = super::fool_shared::int_args(ctx, "fool_cho_barbs")?;
    super::fool_shared::gain_block(ctx, block)?;
    if crate::engine::damage::damage_combat_is_ending(ctx.state) || thorns == 0 {
        return Ok(());
    }
    super::fool_shared::apply_owner_power(ctx, PowerId::Thorns, thorns, "fool_cho_barbs")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::ChoBarbs, thorns, "fool_cho_barbs")
}

/// `("fool_cho_firm", Block)` — Block once, twice while an arrow is ready.
///
/// v0.113.0 `ChoFirm/<OnPlay>d__13::MoveNext` (`0x3dae24`): a cosmetic Cast
/// `TriggerAnim` and `PlayMelodyVfx(owner, Cho)`, then IL_010c-IL_0129
/// `blockGains = 1 + (ArrowCmd.PlayerHasAnyArrows(owner) ? 1 : 0)` (read
/// once, before any gain) and the loop IL_012e-IL_01c4 of
/// `CreatureCmd.GainBlock(owner, Block, cardPlay, false)` per gain.
/// `PlayerHasAnyArrows` (`0x148534`) is `TryGetNextArrowToShoot != null`.
/// Block 6 / 8.
pub(crate) fn fool_cho_firm(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block] = super::fool_shared::int_args(ctx, "fool_cho_firm")?;
    crate::engine::damage::refuse_unsettled_shoot_slot(ctx.state, ctx.catalog)?;
    let gains = 1 + usize::from(
        ctx.state
            .fanouts
            .fool_arrows()
            .is_some_and(crate::engine::arrows::ArrowState::has_any_arrows),
    );
    for _ in 0..gains {
        super::fool_shared::gain_block(ctx, block)?;
    }
    Ok(())
}

/// `("fool_cho_ready", AimPower, Block)` — Block, then Aim.
///
/// v0.113.0 `ChoReady/<OnPlay>d__11::MoveNext` (`0x3db55c`): IL_002d-IL_0037
/// `MelodyCmd.PlayMelodyVfx(owner, Cho)` (presentation), IL_0093-IL_00af
/// `CreatureCmd.GainBlock(owner, Block, cardPlay, false)`, then
/// IL_010b-IL_013d `PowerCmd.Apply<AimPower>(owner, DynamicVars["AimPower"]
/// .BaseValue, owner, card)`. Block 8 / 11, Aim 3 / 5.
pub(crate) fn fool_cho_ready(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [aim, block] = super::fool_shared::int_args(ctx, "fool_cho_ready")?;
    super::fool_shared::gain_block(ctx, block)?;
    super::fool_shared::apply_aim(ctx, aim)
}

/// `("fool_deep_stretch", StretchPower)` — apply StretchPower; the row's
/// next step is the Draw.
///
/// v0.113.0 `DeepStretch/<OnPlay>d__5::MoveNext` (`0x3e1498`): IL_0057
/// `PowerCmd.Apply<StretchPower>(owner, DynamicVars["StretchPower"]
/// .BaseValue, owner, card)`, then IL_00cf `CardPileCmd.Draw(choiceContext,
/// Cards.BaseValue, owner, false)` (the overlay's `draw` step). StretchPower
/// 7 / 10, Cards 1. See `engine::stretch`.
pub(crate) fn fool_deep_stretch(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_deep_stretch")?;
    let amount =
        i32::try_from(amount).map_err(|_| EngineRefusal::CounterOverflow("fool_deep_stretch"))?;
    crate::engine::stretch::apply_owner_stretch(ctx.state, amount, ctx.events)
}

/// `("fool_heavy_shot", AimMultiplier, Damage)` — one arrow shot whose Aim
/// term is doubled.
///
/// v0.113.0 `HeavyShot/<OnPlay>d__10::MoveNext` (`0x3efc70`): the
/// FoolishShot command shape (IL_0045 `Attack`, IL_004a `FromArrow`,
/// `FromCard`, `Targeting`, `ArrowCmd.ShootArrowAtTarget`). The doubling is
/// `HeavyShot::ModifyAimAmount` (`0xf167b`), which `AimPower::
/// ModifyDamageAdditive` (`0xa7ffc` IL_0078-IL_008a) applies for a Heavy
/// Shot card source: see `engine::damage::AimCommand`, which pins the
/// multiplier at 2. Damage 20 / 25.
pub(crate) fn fool_heavy_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [aim_multiplier, damage] = super::fool_shared::int_args(ctx, "fool_heavy_shot")?;
    if aim_multiplier != 2 {
        return Err(EngineRefusal::MalformedArgs(
            "fool_heavy_shot AimMultiplier",
        ));
    }
    super::fool_shared::shoot_target(ctx, damage, 1).map(|_| ())
}

/// `("fool_jest", Block, Cards)` — Block, then `Cards` Sadness into Hand.
///
/// v0.113.0 `Jest/<OnPlay>d__7::MoveNext` (`0x3f4310`): IL_0025-IL_0041
/// `CreatureCmd.GainBlock(owner creature, Block, cardPlay, false)`, then a
/// list of `Cards` fresh `CombatState.CreateCard<Sadness>(owner)`
/// (IL_009c-IL_00db, loop `i < Cards.BaseValue`) and one
/// `CardPileCmd.AddGeneratedCardsToCombat(list, Hand (2), owner, Bottom (1))`
/// at IL_00e3-IL_00eb. No combat test between them. Block 14 / 18
/// (`OnUpgrade` `0xf2fc3` +4), Cards 1 (`get_CanonicalVars` `0xf2f50`).
pub(crate) fn fool_jest(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block, cards] = super::fool_shared::int_args(ctx, "fool_jest")?;
    super::fool_shared::gain_block(ctx, block)?;
    super::fool_shared::generate_fresh_bottom(
        ctx,
        crate::ids::CardId::Sadness,
        cards,
        crate::hot::PileId::Hand,
    )
}

/// `("fool_ki_chant", Cards)` — Ki Chant's pre-shuffle, before its select
/// step (Fool 5a, #4181).
///
/// v0.113.0 `KiChant/<OnPlay>d__7::MoveNext` (`0x3f4bfc`):
///
/// * IL_0047-IL_0053 `MelodyCmd.PlayMelodyVfx(owner creature, Ki (8))`:
///   presentation (the Ki melody note is the card's `CanonicalTags` {8},
///   `get_CanonicalTags` `0xf32b8`, which the play path tracks).
/// * IL_00ae-IL_00be `count = Cards.IntValue` (3 / 4; this step's argument).
/// * IL_00c4-IL_00ef: an EMPTY Draw pile awaits
///   `CardPileCmd.ShuffleIfNecessary` (IL_00fd) and then jumps straight to
///   the `Take` (IL_0157 `br` to IL_02b0). `<ShuffleIfNecessary>d__25`
///   (`0x43fdb0`) shuffles only when Draw is empty and Discard is not
///   (IL_0037-IL_0052), after `ShuffleFtueCheck` (IL_0057, a tutorial modal:
///   `SaveManager.SeenFtue` / `NShuffleFtue`, `0x43fcb0`), with
///   `CardPileCmd.Shuffle` (IL_00bd).
/// * IL_015d-IL_0192: otherwise, when Draw holds fewer than `count` cards
///   (IL_0177 `bge` skips) and Discard is non-empty (IL_018d `Any`), it
///   snapshots Draw (`alreadyInDraw = drawPile.Cards.ToList()`,
///   IL_0199-IL_01ad), awaits `CardPileCmd.Shuffle` (IL_01be), and then
///   `CardPileCmd.Add(alreadyInDraw.Where(card.Pile == drawPile).Reverse(),
///   drawPile, Top (2), null, true, false)` (IL_021c-IL_024b; `b__1`
///   `0x3f4bda` is `card.Pile == drawPile`). `<Add>d__10` (`0x43c604`) moves
///   each card in list order with `RemoveFromCurrentPile` (IL_054b) and
///   `AddInternal` at index 0 for Top (IL_05b3-IL_062e), so the reversed walk
///   leaves the surviving snapshot back on top in its original order.
///
/// `CardPileCmd/<Shuffle>d__22::MoveNext` (`0x43f708`) is the v0.111.0 body
/// (`0x3e4b74`) up to presentation (the reshaped tween awaits only): Discard
/// then Draw as the domain, `StableShuffle`, `ModifyShuffleOrder`, the moves,
/// then `Hook.AfterShuffle`. That is `draw::reboot_shuffle` with an empty
/// frozen Hand, whose `AfterShuffle` suffix is Stratagem's (answered under
/// Whispering Earring's selector as Reboot's is; a player's Stratagem choice
/// refuses by `stratagem selection`, since this shuffle has no persisted
/// owner) followed by `relics::after_shuffle`. In the empty-Draw branch the
/// domain is Discard alone, the ordinary reshuffle.
///
/// The `Add` back to Draw raises `AfterCardChangedPiles` per card, which no
/// combat-pile listener answers (see `engine::selection::apply_ki_chant`).
pub(crate) fn fool_ki_chant(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    use crate::hot::PileId;
    let [count] = super::fool_shared::int_args(ctx, "fool_ki_chant")?;
    let count =
        usize::try_from(count).map_err(|_| EngineRefusal::MalformedArgs("fool_ki_chant"))?;
    let draw_len = ctx.state.piles.get(PileId::Draw).len();
    let discard_empty = ctx.state.piles.get(PileId::Discard).is_empty();
    if draw_len == 0 {
        if !discard_empty {
            crate::engine::draw::reboot_shuffle(ctx.state, ctx.catalog, &[], ctx.events)?;
        }
        return Ok(());
    }
    if draw_len >= count || discard_empty {
        return Ok(());
    }
    let already_in_draw: Vec<u32> = ctx
        .state
        .piles
        .get(PileId::Draw)
        .as_slice()
        .iter()
        .map(|card| card.uid)
        .collect();
    if already_in_draw.contains(&crate::hot::LEGACY_CARD_UID) {
        // The re-add finds its cards by reference; a uid-less card cannot be
        // told from its siblings after the shuffle.
        return Err(EngineRefusal::MalformedArgs("Ki Chant uid-less Draw card"));
    }
    crate::engine::draw::reboot_shuffle(ctx.state, ctx.catalog, &[], ctx.events)?;
    for uid in already_in_draw.into_iter().rev() {
        let draw = ctx.state.piles.get(PileId::Draw).as_slice();
        let Some(index) = draw.iter().position(|card| card.uid == uid) else {
            // Moved out of Draw by an AfterShuffle listener (Stratagem).
            continue;
        };
        ctx.state
            .frames
            .repair_card_play_after_move(uid, PileId::Draw, PileId::Draw)
            .ok_or(EngineRefusal::ContinuationNotModeled)?;
        let draw = ctx.state.piles.get_mut(PileId::Draw).make_mut();
        let card = draw.remove(index);
        draw.insert(0, card);
        ctx.events.push(crate::engine::Event::CardResolved {
            uid,
            pile: PileId::Draw,
        });
        ctx.events.push(crate::engine::Event::CardEnteredDraw {
            uid,
            placement: crate::engine::DrawPlacement::KiChantRestore,
        });
    }
    Ok(())
}

/// `("fool_ki_hop", Cards, Damage)` — an ordinary attack that draws when the
/// target was impaled before it.
///
/// v0.113.0 `KiHop/<OnPlay>d__11::MoveNext` (`0x3f5164`): `PlayMelodyVfx(
/// owner, Ki)` (presentation, IL_0042-IL_004d), IL_00a9-IL_00b3
/// `wasImpaled = ArrowCmd.CreatureIsImpaledByArrow(cardPlay.Target)`,
/// IL_00be-IL_0104 `DamageCmd.Attack(Damage).FromCard.Targeting(target)
/// .Execute` (no `FromArrow`), then IL_0160-IL_0184 `if (wasImpaled)
/// CardPileCmd.Draw(Cards.BaseValue)`. Damage 7 / 8, Cards 2 / 3.
pub(crate) fn fool_ki_hop(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards, damage] = super::fool_shared::int_args(ctx, "fool_ki_hop")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    let was_impaled = super::fool_shared::target_is_impaled(ctx, target);
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )?;
    if was_impaled {
        super::fool_shared::draw(ctx, cards)?;
    }
    Ok(())
}

/// `("fool_mourning_blow", Damage)` — an ordinary attack; the card becomes a
/// Sadness after its last play.
///
/// v0.113.0 `MourningBlow/<OnPlay>d__5::MoveNext` (`0x3fbfb4`): IL_0021-IL_0030
/// `ThrowIfNull(cardPlay.Target)`, IL_0036-IL_007c `DamageCmd.Attack(Damage
/// .BaseValue).FromCard.Targeting(target).Execute` (hit fx presentation),
/// then IL_00d5-IL_00f3 `if (cardPlay.IsLastInSeries) TransformIntoAfterPlay
/// = CombatState.CreateCard<Sadness>(owner)`. The property is read by the
/// play wrapper after `Hook.AfterCardPlayed`, so the transform (and the
/// card's Hand result location, `0xf61ac`) live in `engine::play`
/// (`mourning_blow_transform_after_play`), which runs it only after the
/// series' last body. Damage 10 / 15 (`OnUpgrade` `0xf61d2` +5).
pub(crate) fn fool_mourning_blow(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_mourning_blow")?;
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

/// `("fool_nock", AimPower)` — gain Aim.
///
/// v0.113.0 `Nock/<OnPlay>d__5::MoveNext` (`0x3fd9ec`): a cosmetic Cast
/// `TriggerAnim`, then `PowerCmd.Apply<AimPower>(owner, DynamicVars["AimPower"]
/// .BaseValue, owner, card)`. Aim 5 / 7 (`OnUpgrade` `0xf6b67` +2).
pub(crate) fn fool_nock(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [aim] = super::fool_shared::int_args(ctx, "fool_nock")?;
    super::fool_shared::apply_aim(ctx, aim)
}

/// `("fool_quick_shot", Damage)` — one arrow shot.
///
/// v0.113.0 `QuickShot/<OnPlay>d__9::MoveNext` (`0x4039b4`): IL_0045
/// `DamageCmd.Attack(Damage.BaseValue)`, IL_004a `FromArrow`, IL_0056
/// `FromCard`, IL_0098 `Targeting(cardPlay.Target)`, IL_00c2
/// `ArrowCmd.ShootArrowAtTarget`; nothing after it. Damage 10 / 13
/// (`get_CanonicalVars` `0xf920d`, `OnUpgrade` `0xf9277` +3).
pub(crate) fn fool_quick_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_quick_shot")?;
    super::fool_shared::shoot_target(ctx, damage, 1).map(|_| ())
}

/// `("fool_rain_shot", Damage)` — an arrow shot whose impale action is one
/// arrow-flagged hit inside an `AttackContext`, Aim and Quietus spent, and
/// the first result's damage plus overkill spilled onto the target's
/// teammates (Fool 4c, #4181).
///
/// v0.113.0 `RainShot/<OnPlay>d__9::MoveNext` (`0x404364`) and its action
/// `<<OnPlay>g__ActionToPerform|0>d::MoveNext` (`0x4c7480`); the IL walk is
/// on [`crate::engine::damage::player_rain_shot`]. Damage 12 / 15.
pub(crate) fn fool_rain_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_rain_shot")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    crate::engine::damage::player_rain_shot(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        target,
        damage,
        ctx.events,
    )
    .map(|_| ())
}

/// Whether Recall's `OnPlay` leaves before its selection (#4295): the
/// target is not impaled by this player's arrow when the body starts.
///
/// v0.113.1 `Recall/<OnPlay>d__5::MoveNext` RVA `0x405c50`: the first
/// `ArrowCmd.CreatureIsImpaledByPlayersArrow(target, owner)` (IL_0041-IL_0052)
/// branches to the dislodge loop only when true (IL_0057 `brtrue.s` IL_00d8);
/// otherwise IL_0059 `leave` IL_0204 goes straight to `SetResult`. So a
/// Recall on an unimpaled target dislodges nothing AND opens no Discard
/// selection: `FromCombatPile` (IL_00f6-IL_011a) sits after the loop, which
/// only an impaled entry reaches. 3VDECGADEB8L n23 and n28 (Recall+ on an
/// unimpaled enemy, the next recorded input an end turn and no choice)
/// observe it. The row's generic `Select` is that `FromCombatPile`, so the
/// step runner ends the body after [`fool_recall`] when this is true.
pub(crate) fn recall_leaves_body(state: &crate::hot::HotState, target: Option<usize>) -> bool {
    let Some(monster) = target.and_then(|target| state.monsters.get(target)) else {
        // A missing target is `fool_recall`'s own TargetMismatch refusal.
        return false;
    };
    !state
        .fanouts
        .fool_arrows()
        .and_then(|arrows| arrows.impaled_on(monster.uid))
        .is_some_and(|entry| entry.applied)
}

/// `("fool_recall",)` — dislodge every arrow this player has in the
/// target; the program's next step is the Discard -> Draw top select, which
/// runs only when the target was impaled on entry ([`recall_leaves_body`]).
///
/// v0.113.0 `Recall/<OnPlay>d__5::MoveNext` (`0x4058a0`): `ThrowIfNull(
/// cardPlay.Target)` (IL_002d-IL_003c), then while
/// `ArrowCmd.CreatureIsImpaledByPlayersArrow(target, owner)` (IL_0042-IL_0057,
/// re-tested after each await at IL_00d9-IL_00ee `brtrue` back to the call)
/// `ArrowCmd.DislodgeArrow(target, cardPlay.Player, choiceContext)`
/// (IL_005f-IL_007b). The `FromCombatPile` (IL_00f6-IL_011a) and
/// `CardPileCmd.Add(card, Draw, Top)` (IL_018a-IL_018e) that follow are the
/// row's generic `select` step. `AfterArrowDislodged` listeners refuse by
/// name inside [`super::fool_shared::dislodge_arrow`].
pub(crate) fn fool_recall(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [] = super::fool_shared::int_args(ctx, "fool_recall")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    // Each pass removes one arrow, so the loop is bounded by the slot count;
    // a ledger that does not shrink is a model defect, refused by name.
    let bound = ctx
        .state
        .fanouts
        .fool_arrows()
        .map_or(0, |arrows| arrows.slots.len())
        + 1;
    for _ in 0..bound {
        if !super::fool_shared::target_is_impaled_by_player(ctx, target) {
            return Ok(());
        }
        super::fool_shared::dislodge_arrow(ctx, target)?;
    }
    Err(EngineRefusal::MalformedArgs("fool_recall dislodge loop"))
}

/// `("fool_sorrowful_strike", Cards, Damage)` — an ordinary attack, then
/// `Cards` Sadness into Hand.
///
/// v0.113.0 `SorrowfulStrike/<OnPlay>d__7::MoveNext` (`0x40d228`):
/// IL_0028-IL_007f `DamageCmd.Attack(Damage).FromCard.Targeting(cardPlay
/// .Target).Execute` (the hit vfx is presentation), then a list of `Cards`
/// fresh `CreateCard<Sadness>(owner)` (IL_00da-IL_011e) and one
/// `CardPileCmd.AddGeneratedCardsToCombat(list, Hand (2), owner, Bottom (1))`
/// at IL_0121-IL_0129, with no combat test between them. Damage 13 / 17
/// (`OnUpgrade` `0xfcf87` +4), Cards 2 (`get_CanonicalVars` `0xfcf0c`). The
/// Strike tag (`get_CanonicalTags` `0xfcef0`) is the row's.
pub(crate) fn fool_sorrowful_strike(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards, damage] = super::fool_shared::int_args(ctx, "fool_sorrowful_strike")?;
    let target = super::fool_shared::enemy_target(ctx)?;
    crate::engine::damage::player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )?;
    super::fool_shared::generate_fresh_bottom(
        ctx,
        crate::ids::CardId::Sadness,
        cards,
        crate::hot::PileId::Hand,
    )
}

/// `("fool_wah_hammer", Damage)` — an ordinary attack, doubled on an impaled
/// target.
///
/// v0.113.0 `WahHammer/<OnPlay>d__10::MoveNext` (`0x41a828`):
/// `PlayMelodyVfx(owner, Wah)` and a hit vfx (presentation), then
/// `DamageCmd.Attack(Damage).FromCard.Targeting(target).Execute`; nothing
/// after it. The doubling is the card's own `ModifyDamageMultiplicative`
/// (`0x102b87`), folded per receiver in `engine::damage`'s attack fold.
/// Damage 9 / 12.
pub(crate) fn fool_wah_hammer(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_wah_hammer")?;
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

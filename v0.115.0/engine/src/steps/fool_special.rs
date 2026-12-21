//! Card-step bodies for the `content/cards/fool_special.py` family — GENERATED ONCE, THEN OWNED BY HAND.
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
use crate::ids::{PowerId, StepKind};

/// The StepKinds this family implements.
///
/// Add a kind here in the same diff that fills its body — this
/// slice is the manifest's and the admission gate's only source of
/// truth for what this family can do (D6).
pub const IMPLEMENTED: &[StepKind] = &[
    StepKind::FoolFoolishShot,
    StepKind::FoolDivineShot,
    // fool3b gen
    StepKind::FoolMightyShield,
    StepKind::FoolMightyWeapon,
    // v0.113.0 Fool part 3c (#4181).
    StepKind::FoolLostLute,
    // fool3b closure
    StepKind::FoolGodByrd,
];

/// `("fool_divine_shot", Damage)` — one arrow shot.
///
/// v0.113.0 `DivineShot/<OnPlay>d__11::MoveNext` (`0x3e3714`):
/// `DamageCmd.Attack(Damage).FromArrow().FromCard(...).Targeting(target)`
/// and `ArrowCmd.ShootArrowAtTarget`; nothing after it (Retain is a row
/// keyword; the type declares no other gameplay member). Damage 40 / 50.
pub(crate) fn fool_divine_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_divine_shot")?;
    super::fool_shared::shoot_target(ctx, damage, 1).map(|_| ())
}

/// `("fool_foolish_shot", Damage)` — one arrow shot.
///
/// v0.113.0 `FoolishShot/<OnPlay>d__9::MoveNext` (`0x3eabfc`): IL_0035-IL_0045
/// `DamageCmd.Attack(Damage.BaseValue)`, IL_004a `FromArrow`, IL_0056
/// `FromCard`, IL_0098 `Targeting(cardPlay.Target)`, then IL_00c2
/// `ArrowCmd.ShootArrowAtTarget`; nothing after it. Damage 15 / 20
/// (`get_CanonicalVars` `0xef56f`, `OnUpgrade` `0xef5d7` +5).
pub(crate) fn fool_foolish_shot(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_foolish_shot")?;
    super::fool_shared::shoot_target(ctx, damage, 1).map(|_| ())
}

/// `("fool_god_byrd", Damage)` — apply GodByrdPower.
///
/// v0.113.0 `GodByrd/<OnPlay>d__3::MoveNext` (`0x3ed2dc`) summons nothing:
/// its one command is `PowerCmd.Apply<GodByrdPower>(owner creature,
/// Damage.BaseValue, owner creature, card)` at IL_001e-IL_004b (Damage 30 /
/// 40, `get_CanonicalVars` `0xf0583`, `OnUpgrade` `0xf05e3`). The Byrdine
/// pet comes from the relic, not the card. `GodByrdPower` (Buff, Counter:
/// `0xac3bf` / `0xac3c2`) is a player `AfterPlayerTurnStart` listener
/// (`engine::turn::tick_god_byrd`), which a first stack registers.
///
/// Re-read on v0.113.1 (#4303, sha256 `a671e9ef…`): `<OnPlay>d__3::MoveNext`
/// `0x3ed68c` is the same single `Apply<GodByrdPower>` (IL_001d-IL_004b),
/// `get_CanonicalVars` `0xf0657`, `OnUpgrade` `0xf06b7`. The card is the
/// Byrd Swoop that `Byrdine/<AfterObtained>d__16::MoveNext` (`0x35f344`,
/// IL_00d5 `CreateCard<GodByrd>`, IL_00f0 `CardCmd.Transform`) replaces; its
/// row is admitted by `admission::god_byrd_program_is_supported`.
pub(crate) fn fool_god_byrd(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [damage] = super::fool_shared::int_args(ctx, "fool_god_byrd")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::GodByrd, damage, "fool_god_byrd")
}

/// `("fool_lost_lute", LostLutePower)` — apply LostLutePower.
///
/// v0.113.0 `LostLute/<OnPlay>d__5::MoveNext` (`0x3f75f0`): a cosmetic
/// `PowerUp` `TriggerAnim` (IL_0024-IL_0044), then IL_00d1
/// `PowerCmd.Apply<LostLutePower>(owner, DynamicVars["LostLutePower"]
/// .BaseValue, owner, card)`. LostLutePower 1 at both levels (`OnUpgrade`
/// `0xf431b` lowers the cost). The power's `AfterCardPlayed` is
/// `engine::play::apply_fool_after_card_played`, whose carrier a first stack
/// registers.
pub(crate) fn fool_lost_lute(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [amount] = super::fool_shared::int_args(ctx, "fool_lost_lute")?;
    super::fool_shared::apply_owner_power(ctx, PowerId::LostLute, amount, "fool_lost_lute")
}

/// `("fool_mighty_shield", Block, Cards)` — Block, then `Cards` Dazed shuffled
/// into Draw one at a time.
///
/// v0.113.0 `MightyShield/<OnPlay>d__7::MoveNext` (`0x3fa414`):
/// IL_0025-IL_0041 `CreatureCmd.GainBlock(owner creature, Block, cardPlay,
/// false)`, then the loop IL_009d-IL_015b (`i < Cards.IntValue`) of one
/// `CardPileCmd.AddGeneratedCardToCombat(CombatState.CreateCard<Dazed>(owner),
/// Draw (1), owner, Random (3))` at IL_00a9-IL_00c3 per card, each awaited;
/// `CardCmd.PreviewCardPileAdd` (IL_012e) is presentation. No combat test
/// in the body. Block 20 / 25 (`OnUpgrade` `0xf56fb` +5), Cards 3
/// (`get_CanonicalVars` `0xf5687`).
pub(crate) fn fool_mighty_shield(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [block, cards] = super::fool_shared::int_args(ctx, "fool_mighty_shield")?;
    super::fool_shared::gain_block(ctx, block)?;
    super::fool_shared::generate_fresh_draw_random_serial(ctx, crate::ids::CardId::Dazed, cards)
}

/// `("fool_mighty_weapon", Cards, Damage)` — an all-enemies attack, then
/// `Cards` Dazed shuffled into Draw one at a time.
///
/// v0.113.0 `MightyWeapon/<OnPlay>d__5::MoveNext` (`0x3fa5d0`):
/// IL_0025-IL_0062 `DamageCmd.Attack(Damage.BaseValue).FromCard(cardPlay)
/// .TargetingAllOpponents(CombatState).Execute` (the hit vfx is
/// presentation), then the loop IL_00be-IL_017c (`i < Cards.IntValue`) of
/// one `CardPileCmd.AddGeneratedCardToCombat(CreateCard<Dazed>(owner), Draw
/// (1), owner, Random (3))` at IL_00ca-IL_00e4 per card. Damage 25 / 30
/// (`OnUpgrade` `0xf57a7` +5), Cards 2 (`get_CanonicalVars` `0xf572d`).
pub(crate) fn fool_mighty_weapon(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let [cards, damage] = super::fool_shared::int_args(ctx, "fool_mighty_weapon")?;
    crate::engine::damage::player_attack_all_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        damage,
        1,
        ctx.events,
    )?;
    super::fool_shared::generate_fresh_draw_random_serial(ctx, crate::ids::CardId::Dazed, cards)
}

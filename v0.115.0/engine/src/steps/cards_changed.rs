//! Card-step bodies for existing cards whose v0.113.0 body is new (#4181).
//!
//! Owned by `tools/v0113_overlays/cards_changed.py`, which declares the step
//! kinds here (`STEP_KIND_FAMILIES`) and rewrites the two rows that use them.
//! `generate_content.py` adds this module to the generated dispatch once the
//! v0.113.0 codegen runs end to end; until then it is not compiled, exactly as
//! the Fool's `fool_*.rs` families.
//!
//! Authority: v0.113.0 `sts2.dll`, SHA-256
//! `d009478a54a9b7c2396924a89618c50f9dcbf1503ee3fdb1e8d4aeee3bd66f24`.

use super::StepCtx;
use crate::catalog::CompiledArg;
use crate::engine::EngineRefusal;
use crate::engine::damage::{alive_targets, player_attack_from_card};
use crate::hot::{
    CARD_FLAG_DEFAULT_PHYSICAL_STATE, LocalCostExpiration, LocalCostModifier,
    LocalCostModifierKind, PileId,
};
use crate::ids::{CardId, StepKind};

/// The StepKinds this family implements.
///
/// Add a kind here in the same diff that fills its body — this
/// slice is the manifest's and the admission gate's only source of
/// truth for what this family can do (D6).
pub const IMPLEMENTED: &[StepKind] = &[StepKind::ExpectAFightExact, StepKind::MementoMoriExact];

/// `("expect_a_fight_exact", energy)` — Expect a Fight's cost cut, after the
/// row's own `("block", 15 | 20)` step.
///
/// `ExpectAFight/<OnPlay>d__5::MoveNext` RVA `0x3e7394`: after
/// `CreatureCmd.GainBlock` (IL_009e-IL_00bb, the shared `block` step), it
/// snapshots `PileType.Hand.GetPile(Owner).Cards.Where(<>c::<OnPlay>b__5_0)
/// .ToList()` (IL_0119-IL_0153; the predicate RVA `0x3e7386` is
/// `Type == CardType.Attack`, IL_0007 `ldc.i4.1`). For each card whose
/// `EnergyCost.CostsX` is false (IL_0169-IL_0173) it calls
/// `EnergyCost.AddUntilPlayed(-Energy.IntValue, false)` (IL_017c-IL_018e).
/// `CardEnergyCost::AddUntilPlayed` RVA `0x13556f` returns on a zero amount
/// (IL_0001-IL_0004) and otherwise appends `LocalCostModifier(amount, 2 Add,
/// 4 UntilPlayed, reduceOnly)` (IL_000b-IL_0014), the row Bookmark already
/// writes (`engine::relics::after_hand_flushed`). There is no command and no
/// IsEnding gate, so the loop runs whatever the block did. `EnergyVar(1)` at
/// both levels (`get_CanonicalVars` RVA `0xedd87` IL_0019-IL_001a).
///
/// Each written card carries the default-physical-state flag so the boundary
/// emits its cost row, and the piles are promoted to exact, as Enlightenment's
/// writer does.
pub(crate) fn expect_a_fight_exact(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let energy = match (ctx.spec.identity.id, ctx.spec.identity.upgrade, ctx.args) {
        (CardId::ExpectAFight, 0 | 1, [CompiledArg::I(1)]) => 1_i64,
        _ => return Err(EngineRefusal::MalformedArgs("expect_a_fight_exact")),
    };
    let mut eligible = Vec::new();
    for card in ctx.state.piles.get(PileId::Hand).as_slice() {
        let spec = ctx
            .catalog
            .spec(card.atom)
            .ok_or(EngineRefusal::UnknownAtom(card.atom))?;
        if spec.is_attack && !spec.x_cost {
            eligible.push(card.uid);
        }
    }
    if eligible.is_empty() {
        return Ok(());
    }
    let (piles, card_states) = (&mut ctx.state.piles, &mut ctx.state.card_states);
    for card in piles.get_mut(PileId::Hand).make_mut() {
        if !eligible.contains(&card.uid) {
            continue;
        }
        card.flags |= CARD_FLAG_DEFAULT_PHYSICAL_STATE;
        card_states.append_local_cost_modifier(
            card.uid,
            LocalCostModifier {
                kind: LocalCostModifierKind::Add,
                amount: -energy,
                expiration: LocalCostExpiration::UntilPlayed,
                reduce_only: false,
            },
        );
    }
    ctx.state.exact_piles = true;
    Ok(())
}

/// `("memento_mori_exact", damage)` — one attack on the lowest-HP enemy.
///
/// `MementoMori/<OnPlay>d__5::MoveNext` RVA `0x3f9ab8` reads
/// `CombatState.HittableEnemies` (IL_0020-IL_002b), leaves when it is empty
/// (IL_002d-IL_0034), and otherwise takes `MinBy(<>c::<OnPlay>b__5_0)`
/// (IL_0039-IL_0059; the key RVA `0x3f9aae` is `Creature.CurrentHp`), the
/// first creature in roster order on a tie. It then executes one
/// `DamageCmd.Attack(Damage.IntValue).FromCard(this, cardPlay)
/// .Targeting(that creature)` (IL_005f-IL_009d). The card is `RandomEnemy`
/// (`.ctor` RVA `0xf52aa` IL_0005 `ldc.i4.4`) but draws nothing: the target
/// is a deterministic read. `DamageVar(19, Move)` at `get_CanonicalVars` RVA
/// `0xf52bf`, +4 at `OnUpgrade` RVA `0xf5327`.
///
/// The live roster (`alive_targets`) is the pool every other random-enemy
/// step in the crate draws from.
pub(crate) fn memento_mori_exact(ctx: &mut StepCtx<'_>) -> Result<(), EngineRefusal> {
    let damage = match (ctx.spec.identity.id, ctx.spec.identity.upgrade, ctx.args) {
        (CardId::MementoMori, 0, [CompiledArg::I(19)]) => 19,
        (CardId::MementoMori, 1, [CompiledArg::I(23)]) => 23,
        _ => return Err(EngineRefusal::MalformedArgs("memento_mori_exact")),
    };
    let mut lowest: Option<usize> = None;
    for index in alive_targets(ctx.state) {
        let hp = ctx.state.monsters[index].hp;
        if lowest.is_none_or(|best| hp < ctx.state.monsters[best].hp) {
            lowest = Some(index);
        }
    }
    let Some(target) = lowest else {
        return Ok(());
    };
    player_attack_from_card(
        ctx.state,
        (ctx.catalog, ctx.spec, ctx.source_uid),
        &[target],
        damage,
        1,
        ctx.events,
    )
}

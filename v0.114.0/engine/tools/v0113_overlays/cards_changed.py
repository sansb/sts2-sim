"""v0.113.0 changes to existing (non-Fool) cards (#4181).

v0.113.0 sts2.dll sha256 d009478a54a9b7c2396924a89618c50f9dcbf1503ee3fdb1e8d4aeee3bd66f24.

The triage listed 68 existing card types with at least one changed body. Each
was diffed against v0.111.0 (the type and every nested state machine, with IL
offsets, branch targets, metadata tokens and compiler-generated ordinals
normalised away). Most are callee-signature ripples and need no row change:

* `RepeatVar` -> `HitCountVar` (`DynamicVarSet::get_Repeat` ->
  `get_HitCount`) with the same value, and a literal `WithHitCount(2)` turned
  into a `HitCountVar(2)` read; `CalculatedVar` -> `CalculatedHitCountVar`.
* `VfxCmd.PlayOnCreature*` gained a trailing `bool` (passed `false`).
* `CreatureCmd.Kill(creature, cardSource, force)` and
  `CreatureCmd.LoseMaxHp(..., cardSource)` thread the card through (the
  engine-core lane's `damage.rs` header records why no admitted listener reads
  it); `CardReward::.ctor` and `Cmd.Wait` durations are not combat state.
* Non-combat members: `IsAllowedInBlitz`, rest-site / map-quest hooks
  (Byrdonis Egg, Spoils Map, Dowsing's room counter).
* The RNG stream moves of Beat Down, Catastrophe and Uproar
  (`get_Shuffle` -> `get_CombatCardSelection`) are the engine-core lane's.

What changes a row is below, each cited at its v0.113.0 RVA and IL offsets and
cross-checked against `data/canonical_vars.v0.114.0.json` (the harness's
`MutableClone` + `UpgradeInternal` record per level). That manifest was also
diffed against `canonical_vars.v0.111.0.json` for EVERY existing card, which
is how Enlightenment (absent from the triage: its `get_CanonicalKeywords`
override was deleted, not changed) was found.

Behaviour changes that keep their row and step kind live in Rust with their
own citations: Expertise (`silent_uncommon.rs`), Forgotten Ritual
(`same_turn_history.rs`), Helix Drill (`calculated_history.rs`) and
Omnislice's spill (`shared.rs`, refused by name until `damage.rs` models a
powered, cap-only spill).
"""

import dataclasses

#: The two new step kinds, both owned by `src/steps/cards_changed.rs`.
STEP_KIND_FAMILIES: dict[str, str] = {
    "expect_a_fight_exact": "cards_changed",
    "memento_mori_exact": "cards_changed",
}
VOCABULARY: dict[str, frozenset[str]] = {
    "StepKind": frozenset(STEP_KIND_FAMILIES),
}
REMOVED: dict[str, frozenset[str]] = {}


def _replace(cards, key, expect, **changes):
    row = cards[key]
    for field, value in expect.items():
        assert getattr(row, field) == value, (
            f"cards_changed: {key} {field} is {getattr(row, field)!r}, "
            f"expected {value!r}")
    cards[key] = dataclasses.replace(row, **changes)


def _steps(row, steps):
    return type(row.steps)(steps)


def apply(registry):
    cards = dict(registry.CARDS)

    # Salvo: `Salvo::get_CanonicalVars` RVA 0xfae63 IL_0001 ldc.i4.s 10
    # (was 12) -> DamageVar; `OnUpgrade` RVA 0xfaecb IL_000c +4 (unchanged).
    # 10 / 14 per the manifest. The RetainHand step is unchanged.
    for upgrade, old, new in ((0, 12, 10), (1, 16, 14)):
        row = cards[("SALVO", upgrade)]
        _replace(cards, ("SALVO", upgrade),
                 {"steps": (("attack", old, 1), ("retain_hand", 1))},
                 steps=_steps(row, (("attack", new, 1), ("retain_hand", 1))))

    # Minion Dive Bomb: `get_CanonicalVars` RVA 0xf59ef IL_0001 ldc.i4.s 11
    # (was 13); `OnUpgrade` RVA 0xf5a5f IL_000c ldc.i4.2 (was 3). 11 / 13.
    for upgrade, old, new in ((0, 13, 11), (1, 16, 13)):
        row = cards[("MINION_DIVE_BOMB", upgrade)]
        _replace(cards, ("MINION_DIVE_BOMB", upgrade),
                 {"steps": (("attack", old, 1),)},
                 steps=_steps(row, (("attack", new, 1),)))

    # Phantom Blades: `get_CanonicalVars` RVA 0xf7dd9 IL_0001 ldc.i4.8 (was
    # ldc.i4.s 9) -> PowerVar<PhantomBladesPower>; `OnUpgrade` RVA 0xf7e37
    # IL_0011 +3 (unchanged). 8 / 11.
    for upgrade, old, new in ((0, 9, 8), (1, 12, 11)):
        row = cards[("PHANTOM_BLADES", upgrade)]
        _replace(cards, ("PHANTOM_BLADES", upgrade),
                 {"steps": (("phantom_blades", old),)},
                 steps=_steps(row, (("phantom_blades", new),)))

    # Speedster: `get_CanonicalVars` RVA 0xfd686 IL_0001 ldc.i4.3 (was
    # ldc.i4.2) -> PowerVar<SpeedsterPower>; `OnUpgrade` RVA 0xfd6e3 adds
    # Innate only (IL_0002 ldc.i4.3 -> AddKeyword), so 3 at both levels.
    for upgrade in (0, 1):
        row = cards[("SPEEDSTER", upgrade)]
        _replace(cards, ("SPEEDSTER", upgrade),
                 {"steps": (("speedster", 2),)},
                 steps=_steps(row, (("speedster", 3),)))

    # Enlightenment: v0.111.0 overrode `get_CanonicalKeywords` (IL_0001
    # ldc.i4.1, Exhaust); v0.113.0 deletes the override, so the class falls
    # back to `CardModel::get_CanonicalKeywords` RVA 0x82806 (empty) and
    # `OnUpgrade` is the base `CardModel` 0x83a39. `Enlightenment::.ctor`
    # RVA 0xed3b8 and `OnPlay` RVA 0xed3c8 are unchanged. The manifest
    # records no keyword at either level.
    for upgrade in (0, 1):
        _replace(cards, ("ENLIGHTENMENT", upgrade), {"exhausts": True},
                 exhausts=False)

    # Expect a Fight is a new card body. `ExpectAFight::.ctor` RVA 0xedd77
    # keeps cost 3 / Skill / Uncommon / Self. `get_CanonicalVars` RVA
    # 0xedd87: BlockVar(15, Move) at IL_0009-IL_0011 and EnergyVar(1) at
    # IL_0019-IL_001a; `OnUpgrade` RVA 0xeddfb raises Block by 5 (IL_000c).
    # `<OnPlay>d__5::MoveNext` RVA 0x3e7394: `CreatureCmd.GainBlock(Owner,
    # Block, cardPlay, false)` at IL_009e-IL_00bb (the shared `block` step),
    # then, over `Hand.Cards.Where(Type == Attack).ToList()` (IL_0119-IL_0153,
    # predicate `<>c::<OnPlay>b__5_0` RVA 0x3e7386), every card whose
    # `EnergyCost.CostsX` is false (IL_0169-IL_0173) takes
    # `AddUntilPlayed(-Energy, false)` (IL_017c-IL_018e):
    # `expect_a_fight_exact`. The v0.111.0 Strength-scaled CalculatedBlock is
    # gone. Block 15 / 20, Energy 1 per the manifest.
    for upgrade, old, block in ((0, (15, 5), 15), (1, (16, 8), 20)):
        row = cards[("EXPECT_A_FIGHT", upgrade)]
        _replace(cards, ("EXPECT_A_FIGHT", upgrade),
                 {"steps": (("calculated_block", "strength_power_amount")
                            + old,),
                  "cost": 3},
                 steps=_steps(row, (("block", block),
                                    ("expect_a_fight_exact", 1))))

    # Memento Mori is a new card. `MementoMori::.ctor` RVA 0xf52aa: cost 3
    # (IL_0002, was 1), Attack, Uncommon, TargetType 4 RandomEnemy (IL_0005,
    # was 2 AnyEnemy). `get_CanonicalKeywords` RVA 0xf52b7 IL_0001 ldc.i4.6:
    # Sly. `get_CanonicalVars` RVA 0xf52bf DamageVar(19, Move); `OnUpgrade`
    # RVA 0xf5327 +4. `<OnPlay>d__5::MoveNext` RVA 0x3f9ab8 attacks
    # `HittableEnemies.MinBy(CurrentHp)` once: `memento_mori_exact`. The
    # v0.111.0 discard-count CalculatedDamage is gone. 19 / 23.
    for upgrade, old, damage in ((0, (9, 4), 19), (1, (11, 5), 23)):
        row = cards[("MEMENTO_MORI", upgrade)]
        _replace(cards, ("MEMENTO_MORI", upgrade),
                 {"steps": (("calculated_attack", "discarded_cards_this_turn")
                            + old,),
                  "cost": 1, "sly": False, "target_type": "AnyEnemy",
                  "targeted": True},
                 cost=3, sly=True, target_type="RandomEnemy", targeted=False,
                 steps=_steps(row, (("memento_mori_exact", damage),)))

    # v0.114.0 IL (`sts2.dll` SHA-256 `ae309f85…`): `ExpectAFight::get_GainsBlock`
    # (RVA `0xee844`) returns `true` (`BlockVar(15, Move)`), and `Nimble::CanEnchant`
    # (RVA `0xe2f3e`) checks `get_GainsBlock`, so Expect a Fight is Nimble-eligible.
    registry.NIMBLE_ELIGIBLE_CARD_IDS = frozenset(
        registry.NIMBLE_ELIGIBLE_CARD_IDS | {"EXPECT_A_FIGHT"}
    )
    registry.CARDS = cards
    return registry

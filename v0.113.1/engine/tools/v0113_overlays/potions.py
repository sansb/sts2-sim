"""v0.113.0 potions (#4181): classification record; no registry row changes.

The three new potions (Bottled Song, Crystalline Euphoria, Precision Potion)
are `FoolPotionPool`'s; the Fool overlay adds their ids and none is modeled.

Changed potions, v0.111.0 vs v0.113.0 IL:

* Ambergris: `Apply<AmbergrisPower>` became `Apply<ExtraTurnPower>` (the
  power was renamed); the engine-core lane kept the `ambergris` field and
  rewired the extra-turn hook.
* Entropic Brew: `CombatPotionGeneration` became
  `PlayerRng.NonCombatGeneration`, ported by the engine-core lane
  (`engine::potions`, `RngStream::NonCombatGeneration`).
* Explosive Ampoule, Foul Potion: ripple only, `CreatureCmd.Damage` now
  passes `ModifyDamageHookType.All` (14) explicitly.
"""

VOCABULARY: dict[str, frozenset[str]] = {}
STEP_KIND_FAMILIES: dict[str, str] = {}
REMOVED: dict[str, frozenset[str]] = {}


def apply(registry):
    return registry

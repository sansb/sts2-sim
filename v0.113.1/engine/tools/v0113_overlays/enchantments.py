"""v0.113.0 enchantments and orbs (#4181): classification record; no
registry row changes.

* Swift, Sown: `Status = 1` moved from `OnPlay` to `AfterCardPlayed`
  (Swift 0xe2a3f, Sown 0xe290f), inside the same replay iteration. Ported in
  `engine::play::apply_enchantment_on_play`: Swift's parked Draw now
  projects the enchantment unspent.
* Glam: `_usedThisCombat` replaced by `Status == 1` (`EnchantPlayCount`
  0xe23a9, `AfterCardPlayed` 0xe23cd). Equivalent: v0.111.0 set both.
* Tezcatara's Ember: `DamageVar(3)` became `DynamicVar("Damage", 3)`; the
  value is unchanged.
* Lightning orb: ripple only, VfxCmd's new argument.
"""

VOCABULARY: dict[str, frozenset[str]] = {}
STEP_KIND_FAMILIES: dict[str, str] = {}
REMOVED: dict[str, frozenset[str]] = {}


def apply(registry):
    return registry

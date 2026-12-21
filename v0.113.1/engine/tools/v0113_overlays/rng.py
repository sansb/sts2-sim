"""v0.113.0 RNG overlay (#4181): nothing for the registry to carry.

Every v0.113.0 RNG change is engine behaviour, so it lives in the Rust crate
with its IL citations rather than in registry rows:

* ``ListExtensions.UnstableShuffle`` (v0.113.0 RVA 0x1287f0) draws one
  ``NextUnsignedLong`` from the caller's stream and runs the Fisher-Yates on a
  child ``Rng`` seeded from it: ``src/rng.rs``
  (``Xoshiro256StarStar::shuffle``, ``SHUFFLE_PARENT_DRAWS``).
* ``PlayerRngSet.NonCombatGeneration`` (``get_NonCombatGeneration`` 0x62ee6)
  is a tenth combat stream, ``non_combat_generation``: ``src/hot.rs``
  (``RngStream``), ``src/catalog.rs`` (``RNG_STREAM_COUNT``) and the entry
  projection in ``src/entry``.
* The combat stream reassignments (Beat Down, Catastrophe, Uproar and
  Stampede to ``CombatCardSelection``; Entropy to ``CombatCardGeneration``;
  Thieving Hopper's theft to ``CombatCardSelection``; Entropic Brew and
  Delicate Frond to ``NonCombatGeneration``) are in the bodies that draw.

The frozen registry records no stream per row (no ``RngStream`` axis, no
stream-naming step argument), so no row changes, no word is added to a
modeled axis and nothing is removed.
"""

VOCABULARY: dict[str, frozenset[str]] = {}
STEP_KIND_FAMILIES: dict[str, str] = {}
REMOVED: dict[str, frozenset[str]] = {}


def apply(registry):
    return registry

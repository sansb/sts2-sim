"""v0.113.0 modeling overlays, one module per family (#4181).

The frozen snapshot (`data/python_registry.v0.111.0.json`) describes
v0.111.0. Everything v0.113.0 adds or changes is layered on top of it here,
never written into the snapshot (#2827 items D and F). Each module owns one
family so parallel ports touch disjoint files, and each exports:

* `apply(registry)` -- mutate the registry in place (`registry.CARDS = ...`).
  Every changed row cites the v0.113.0 IL it was read from (RVA, IL offset).
* `VOCABULARY` -- `{axis: frozenset(words)}` this module adds to a modeled
  axis (CardId, RelicId, PotionId, PowerId, StepKind, MonsterKind, ...). The
  frozen censuses were recorded without these words, so `recorded_axes`
  strips them before a census replay.
* `STEP_KIND_FAMILIES` -- `{step_kind: family module}` for every new step
  kind, the `RUST_STEP_KIND_FAMILIES` contract.
* `REMOVED` -- `{axis: frozenset(words)}` the v0.113.0 assembly no longer
  carries; `apply` deletes their rows.
* `MOVE_KIND_FAMILIES` (optional) -- `{move_kind: family}` for every new
  monster-move kind, the move-side twin of `STEP_KIND_FAMILIES`.

`MODULES` fixes the order, so the merged registry is deterministic.
"""

import importlib

MODULES = (
    "rng",
    "monsters",
    "encounters",
    "powers",
    "relics",
    "potions",
    "enchantments",
    "cards_changed",
    "fool",
    "dread",
    "pool_census",
    "pools",
)


def _modules():
    for name in MODULES:
        try:
            yield importlib.import_module(f"{__name__}.{name}")
        except ModuleNotFoundError as exc:
            if exc.name != f"{__name__}.{name}":
                raise


def apply(registry):
    for module in _modules():
        module.apply(registry)
    return registry


def _merged(attr):
    out = {}
    for module in _modules():
        for key, value in getattr(module, attr, {}).items():
            if isinstance(value, frozenset):
                out[key] = out.get(key, frozenset()) | value
            elif key in out and out[key] != value:
                raise SystemExit(f"v0113_overlays: {attr}[{key!r}] declared "
                                 f"twice ({out[key]!r} vs {value!r})")
            else:
                out[key] = value
    return out


def vocabulary():
    return _merged("VOCABULARY")


def step_kind_families():
    return _merged("STEP_KIND_FAMILIES")


def removed():
    return _merged("REMOVED")


def solo_unplayable():
    """`{condition: frozenset(CardId)}`: optional per-module `SOLO_UNPLAYABLE`,
    for new cards a `_card_can_play` gate would have named (the conditions
    are `_SOLO_GATE_CONSTS`'s keys in generate_content)."""
    return _merged("SOLO_UNPLAYABLE")


def move_kind_families():
    """`{move_kind: family}` for every monster-move kind an overlay adds
    (`MOVE_KIND_FAMILIES`, optional): the move-side twin of
    `STEP_KIND_FAMILIES`, read by `generate_content.v0113_move_kind_families`."""
    return _merged("MOVE_KIND_FAMILIES")

"""v0.113.0 frozen generation-pool globals, re-derived (#4181).

The frozen snapshot carries a handful of pool globals that the deleted
Python simulator computed once, at v0.111.0, from the v0.111.0 pools
(`LARGESSE_MULTIPLAYER_COLORLESS_POOL_V1101` and friends). `emit_pools`
copies them into `content_tables.rs` verbatim, and the engine still reads
several of them at runtime (catalog closures in `boundary.rs`, admission).
Two v0.113.0 changes left them stale:

* `ColorlessCardPool::GenerateAllCards` (v0.113.0) is a 66-row literal
  array; v0.111.0's had 65. The one new row is `Card<MyShinies>` at
  IL_0148 (36th, between Mind Blast and Nostalgia), a Rare Attack with no
  gating epoch, `MultiplayerConstraint` None and `CanBeGeneratedInCombat`.
  Every Colorless projection below therefore gains My Shinies.
* The Fool is a sixth character (`data/card_pool_census.v0.115.0.json`, the
  live-engine probe `tools/probe_card_pools.py`): its pool joins the Splash
  concatenation and needs its own owner row in the per-owner tables.

The five existing character pools are row-for-row identical to v0.111.0
(`pool_census.py` checks that), so every pool projected from them alone is
left as the snapshot has it.

`apply` adds only the My Shinies row to the registry's Colorless census
(for the `--source python` path). Instead
`frozen_pool_overrides(cs, src)` returns the re-derived values for
`generate_content.emit_pools`, computed from the same content source the
rest of the tables come from (the Colorless rows from the DLL/manifest,
the character rows from the v0.113.0 census), using the derivation the
Rust engine runs for each (named per entry). Each override must keep every
v0.111.0 member in its v0.111.0 relative order and may only add cards: the
build suffixes in the names are historical, and renaming them would ripple
through ~60 call sites for no semantic gain.
"""

VOCABULARY: dict[str, frozenset[str]] = {}
STEP_KIND_FAMILIES: dict[str, str] = {}
REMOVED: dict[str, frozenset[str]] = {}


def apply(registry):
    """Insert My Shinies into the registry's Colorless pool census.

    The pool globals are re-derived by `frozen_pool_overrides`, but the
    `--source python` path reads its Colorless rows from the registry's
    `_COLORLESS_CARD_POOL_CENSUS` (65 v0.111.0 rows), so without this row it
    would emit the v0.111.0 pools while the DLL path emits v0.113.0's. The row
    is the IL_0148 `Card<MyShinies>` described above: the 36th entry, after
    Mind Blast, no gating epoch, `MultiplayerConstraint` None,
    `CanBeGeneratedInCombat` true. Indices after it shift by one.
    """
    census = dict(registry._COLORLESS_CARD_POOL_CENSUS)
    cards = [dict(row) for row in census["cards"]]
    ids = [row["id"] for row in cards]
    assert len(cards) == 65 and "CARD.MY_SHINIES" not in ids, \
        "pools overlay: the Colorless census is not the v0.111.0 one"
    at = ids.index("CARD.MIND_BLAST") + 1
    assert at == 35, "pools overlay: Mind Blast moved"
    cards.insert(at, {"index": at, "id": "CARD.MY_SHINIES",
                      "unlock_epoch": None, "multiplayer_constraint": "None",
                      "can_be_generated_in_combat": True})
    for index, row in enumerate(cards):
        row["index"] = index
    census["cards"] = cards
    registry._COLORLESS_CARD_POOL_CENSUS = census
    return registry


#: v0.111.0 members a later build takes out of an Attack projection, each
#: named with its IL. Every other frozen member must still be there.
#:
#: * Fear: a Skill from v0.115.0 (`Fear::.ctor` RVA 0xf1574 IL_0003
#:   ldc.i4.2, #4726; `cards_changed.py`), so `_owner_attacks` no longer
#:   reads it into the Splash or Metamorphosis Attack pools.
NAMED_ATTACK_REMOVALS = frozenset({"FEAR"})

_SPLASH_RARITIES = {"Common", "Uncommon", "Rare"}
_NOT_METAMORPHOSIS = {"Basic", "Ancient", "Event"}


def _census_rows(cs, character):
    return cs._CARD_POOL_CENSUS["pools"][character]["cards"]


def _colorless(cs, src):
    """`(card_id, solo)` for each generatable Colorless row, native order.

    The same selection `emit_splash` makes for `COLORLESS_CARD_POOL_ROWS`:
    `GetDistinctForCombat` drops the not-`CanBeGeneratedInCombat` rows on
    every path; `GetUnlockedCards` (0x7e54c) removes `MultiplayerConstraint
    == 2` only for a solo game. Every caller below reads the fully-unlocked
    profile, so the row epochs do not filter.
    """
    out = []
    for card_id, _epoch in src.colorless_card_pool(cs):
        if not src.card_can_be_generated_in_combat(cs, card_id):
            continue
        out.append((card_id,
                    src.card_multiplayer_constraint(cs, card_id) == "None"))
    return out


def _owner_attacks(cs, character, rarities=None, excluded=None):
    rows = []
    for row in _census_rows(cs, character):
        if (row["type"] != "Attack"
                or row["multiplayer_constraint"] != "None"
                or not row["can_be_generated_in_combat"]):
            continue
        if rarities is not None and row["rarity"] not in rarities:
            continue
        if excluded is not None and row["rarity"] in excluded:
            continue
        rows.append(row["id"].removeprefix("CARD."))
    return rows


def frozen_pool_overrides(cs, src):
    colorless = _colorless(cs, src)
    solo = [card for card, is_solo in colorless if is_solo]
    order = list(cs._CARD_POOL_CENSUS["character_pool_order"])
    out = {
        # `steps::neutral::colorless_generation_pool(None)`: Spectrum Shift,
        # Bundle of Joy, Manifest Authority and Quasar read the solo pool.
        "REGENT_COLORLESS_GENERATION_POOL_V1101": tuple(solo),
        # `derive_colorless_generation_pool(None, false, Some(Jack))`: Jack
        # of All Trades excludes its own runtime type.
        "JACK_OF_ALL_TRADES_POOL_V1091": tuple(
            card for card in solo if card != "JACK_OF_ALL_TRADES"),
        # `steps::neutral::largesse_colorless_pool(None)`: Largesse is
        # MultiplayerOnly, so the run is a party run and keeps every row.
        "LARGESSE_MULTIPLAYER_COLORLESS_POOL_V1101": tuple(
            card for card, _solo in colorless),
        # `steps::neutral::entropy_colorless_transform_pool(None)`: the solo
        # pool projected to Common..Rare (`GetFilteredTransformationOptions`
        # 0x112a30 IL_0039-IL_005e).
        "ENTROPY_COLORLESS_TRANSFORM_POOL_V109": tuple(
            card for card in solo
            if src.card_rarity(cs, card) in ("common", "uncommon", "rare")),
        # `steps::neutral::splash_pool(Ironclad)`: every other character's
        # Splash-eligible Attack rows in `character_pool_order`, now with
        # the Fool's (`UnlockState::get_CharacterCardPools` 0xd404).
        "SPLASH_ATTACK_POOL_V109": tuple(
            card for character in order if character != "IRONCLAD"
            for card in _owner_attacks(cs, character, rarities=_SPLASH_RARITIES)),
        # `steps::neutral::metamorphosis_owner_attack_pool(owner, None)`:
        # Attack, `FilterForCombat` (not Basic/Ancient/Event), per owner,
        # now including the Fool.
        "METAMORPHOSIS_ATTACK_POOLS_V1101": {
            character.title(): tuple(
                _owner_attacks(cs, character, excluded=_NOT_METAMORPHOSIS))
            for character in order},
    }
    for name, value in out.items():
        frozen = getattr(cs, name)
        pairs = (value.items() if isinstance(value, dict)
                 else [(None, value)])
        frozen_of = (lambda key: frozen.get(key, ())) if isinstance(frozen, dict) \
            else (lambda _key: frozen)
        if isinstance(frozen, dict) and set(frozen) - set(value):
            raise SystemExit(f"pools: {name} drops owners "
                             f"{sorted(set(frozen) - set(value))}")
        for key, derived in pairs:
            old = [card for card in frozen_of(key)
                   if card not in NAMED_ATTACK_REMOVALS]
            kept = [card for card in derived if card in old]
            if kept != old:
                raise SystemExit(
                    f"pools: {name}[{key}] does not keep the v0.111.0 members "
                    "in their v0.111.0 order; a v0.113.0 change removed or "
                    "reordered a card, which this overlay must name")
    return out

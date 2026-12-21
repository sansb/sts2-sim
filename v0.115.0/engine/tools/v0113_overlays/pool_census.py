"""The character-card pool census, re-recorded on v0.113.0 (#4181).

`data/card_pool_census.v0.115.0.json` is `tools/probe_card_pools.py` run in
the headless harness on the archived v0.113.0 `sts2.dll` (sha256
d009478a...). It agrees with the frozen v0.111.0 census row for row on the
five existing characters (order, epochs, index, id, class, unlock epoch,
type, rarity, multiplayer constraint, can-be-generated-in-combat) and with
the Fool overlay's IL-derived sixth pool (`fool._with_fool_pool`).

So this module changes no row. It checks that the merged registry equals the
live-engine census, then moves the provenance stamp
(`_CURRENT_POOL_CENSUS_BUILD` and the census's `game_build`) to the build it
was re-recorded on, which is what `emit_splash` checks against the `.mcr`
tables. Runs after `fool`, which appends the sixth pool.
"""

import json
import pathlib

CENSUS = (pathlib.Path(__file__).resolve().parents[2] / "data"
          / "card_pool_census.v0.115.0.json")

VOCABULARY = {}
STEP_KIND_FAMILIES = {}
REMOVED = {}


def apply(registry):
    live = json.loads(CENSUS.read_text())
    merged = registry._CARD_POOL_CENSUS
    for key in ("character_pool_order", "character_unlock_epochs"):
        if merged[key] != live[key]:
            raise SystemExit(f"pool_census: registry {key} differs from the "
                             f"v0.113.0 engine census")
    for character in live["character_pool_order"]:
        if merged["pools"][character]["cards"] != live["pools"][character]["cards"]:
            raise SystemExit(f"pool_census: {character} pool rows differ from "
                             "the v0.113.0 engine census")
    out = dict(merged)
    out["game_build"] = dict(live["game_build"])
    registry._CARD_POOL_CENSUS = out
    registry._CURRENT_POOL_CENSUS_BUILD = dict(live["game_build"])

"""v0.113.1 shares v0.113.0's seeded layer.

The normalized scan (`sim/meta/version-impact/v0.113.1.json`) finds no
changed, added or removed body in Rng, RunRngSet, PlayerRngSet,
ListExtensions, the act-map generator or Neow, and the ModelDb walk is
unchanged (modelIdHash 0x6834a6a5). So every seeded answer on v0.113.1 must
equal v0.113.0's, and a v0.113.0 replay must decode with the same tables.
"""

import json

import map_gen
import mcr_parser
import neow
import sts2_rng
from sts2_rng import Rng


def test_v0_113_1_seeds_and_shuffles_exactly_as_v0_113_0():
    assert sts2_rng.seeding_scheme("v0.113.1") == "v109"
    assert (sts2_rng.player_rng_streams("v0.113.1")
            == sts2_rng.player_rng_streams("v0.113.0"))
    assert "NonCombatGeneration" in sts2_rng.player_rng_streams("v0.113.1")
    for seed in (0, 1, 0xDEADBEEF, 2**63 + 12345):
        old, new = list(range(40)), list(range(40))
        a, b = Rng(seed, build="v0.113.0"), Rng(seed, build="v0.113.1")
        a.shuffle(old)
        b.shuffle(new)
        assert old == new and a.counter == b.counter
    # The child-Rng shuffle costs the parent exactly one draw on both.
    rng = Rng(7, build="v0.113.1")
    rng.shuffle(list(range(10)))
    assert rng.counter == 1


def test_v0_113_1_takes_the_v0_113_map_rules_and_character_roster():
    assert map_gen._v113_rules(Rng(1, build="v0.113.1"))
    assert (neow._character_gates("v0.113.1")
            == neow._character_gates("v0.113.0"))


def test_v0_113_0_and_v0_113_1_replays_decode_with_one_table():
    old = mcr_parser.TABLES_BY_VERSION["v0.113.0"]
    new = mcr_parser.TABLES_BY_VERSION["v0.113.1"]
    assert old == new and new.exists()
    tables = json.loads(new.read_text())
    assert tables["model_id_hash"] == 0x6834A6A5

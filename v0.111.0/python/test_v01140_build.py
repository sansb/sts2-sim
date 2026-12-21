"""v0.114.0 shares v0.113.x's seeded layer and decodes with its own tables.

The normalized scan against v0.113.1 (`sim/meta/version-impact/v0.114.0.json`)
finds no changed, added or removed body in Rng, RunRngSet, PlayerRngSet,
ListExtensions, the act-map generator, Neow or the merchant model, so every
seeded answer on v0.114.0 must equal v0.113.1's. The ModelDb walk changed
(modelIdHash 0x6834a6a5 -> 0xca7a6b67), and two serializers the replay
decoder walks changed: `ArrowSlotState` loses its bool and
`NetPickRelicAction` gains a trailing 8-bit round index.
"""

import json

import map_gen
import mcr_parser
import neow
import sts2_rng
from sts2_rng import Rng


def test_v0_114_0_seeds_and_shuffles_exactly_as_v0_113_1():
    assert sts2_rng.seeding_scheme("v0.114.0") == "v109"
    assert (sts2_rng.player_rng_streams("v0.114.0")
            == sts2_rng.player_rng_streams("v0.113.1"))
    for seed in (0, 1, 0xDEADBEEF, 2**63 + 12345):
        old, new = list(range(40)), list(range(40))
        a, b = Rng(seed, build="v0.113.1"), Rng(seed, build="v0.114.0")
        a.shuffle(old)
        b.shuffle(new)
        assert old == new and a.counter == b.counter


def test_v0_114_0_takes_the_v0_113_map_rules_and_character_roster():
    assert map_gen._v113_rules(Rng(1, build="v0.114.0"))
    assert (neow._character_gates("v0.114.0")
            == neow._character_gates("v0.113.1"))


def test_v0_114_0_replays_decode_with_their_own_tables():
    path = mcr_parser.TABLES_BY_VERSION["v0.114.0"]
    assert path != mcr_parser.TABLES_BY_VERSION["v0.113.1"] and path.exists()
    tables = json.loads(path.read_text())
    assert tables["model_id_hash"] == 0xCA7A6B67
    assert tables["game_version"] == "v0.114.0"

"""v0.115.0 shares v0.113.x's seeded layer and decodes with its own tables.

The normalized scan against v0.114.0 (`sim/meta/version-impact/v0.115.0.json`
`rng`) finds no changed, added or removed body in Rng, RunRngSet,
PlayerRngSet, ListExtensions, the act-map generator, Neow, the card-reward
factory or the merchant model, so every seeded answer on v0.115.0 must equal
v0.114.0's. The ModelDb walk changed (modelIdHash 0xca7a6b67 -> 0x20b31905:
`AbstractModelSubtypes` gains MockAfterCardDrawnPower), and one serializer
the replay decoder walks changed: `SerializableUnlockState::Serialize` (RVA
0xd6fc) appends WongoPoints as a 32-bit int (IL_006f-IL_0080).
"""

import json

import map_gen
import mcr_parser
import neow
import sts2_rng
from sts2_rng import Rng


def test_v0_115_0_seeds_and_shuffles_exactly_as_v0_114_0():
    assert sts2_rng.seeding_scheme("v0.115.0") == "v109"
    assert (sts2_rng.player_rng_streams("v0.115.0")
            == sts2_rng.player_rng_streams("v0.114.0"))
    for seed in (0, 1, 0xDEADBEEF, 2**63 + 12345):
        old, new = list(range(40)), list(range(40))
        a, b = Rng(seed, build="v0.114.0"), Rng(seed, build="v0.115.0")
        a.shuffle(old)
        b.shuffle(new)
        assert old == new and a.counter == b.counter


def test_v0_115_0_takes_the_v0_113_map_rules_and_character_roster():
    assert map_gen._v113_rules(Rng(1, build="v0.115.0"))
    assert (neow._character_gates("v0.115.0")
            == neow._character_gates("v0.114.0"))


def test_v0_115_0_replays_decode_with_their_own_tables():
    path = mcr_parser.TABLES_BY_VERSION["v0.115.0"]
    assert path != mcr_parser.TABLES_BY_VERSION["v0.114.0"] and path.exists()
    tables = json.loads(path.read_text())
    assert tables["model_id_hash"] == 0x20B31905
    assert tables["game_version"] == "v0.115.0"


#: What the game's own `PacketWriter` wrote for `SerializableUnlockState::
#: Serialize` (RVA 0xd6fc) with no epochs and no encounters, headless on the
#: v0.115.0 sts2.dll (370a9fc5...): (NumberOfRuns, WongoPoints, bytes); its
#: BitPosition was 112 each time. The Rust decoder pins the same bytes
#: (`mcr::tests::an_unlock_state_carries_its_wongo_points`).
NATIVE_UNLOCK_STATE = (
    (0, 0, bytes(14)),
    (3, 5, bytes.fromhex("0000000000000000030005000000")),
    (7, 123456, bytes.fromhex("0000000000000000070040e20100")),
    (1, -1, bytes.fromhex("00000000000000000100ffffffff")),
)


def _decoder(data, version):
    decoder = object.__new__(mcr_parser.McrDecoder)
    decoder.r = mcr_parser.BitReader(data)
    decoder.v = version
    decoder.t = json.loads(
        mcr_parser.TABLES_BY_VERSION["v0.115.0"].read_text())
    decoder.entry_bits = decoder.t["entry_bits"]
    decoder.category_bits = decoder.t["category_bits"]
    decoder.epoch_bits = decoder.t["epoch_bits"]
    return decoder


def test_v0_115_0_unlock_state_carries_wongo_points():
    for runs, wongo, data in NATIVE_UNLOCK_STATE:
        decoder = _decoder(data, (0, 115, 0))
        assert decoder.unlock_state() == {
            "unlocked_epochs": [], "encounters_seen": [],
            "number_of_runs": runs, "wongo_points": wongo}
        assert decoder.r.pos == 112
    # v0.114.0's serializer stops after the run count.
    decoder = _decoder(NATIVE_UNLOCK_STATE[1][2], (0, 114, 0))
    assert "wongo_points" not in decoder.unlock_state()
    assert decoder.r.pos == 80

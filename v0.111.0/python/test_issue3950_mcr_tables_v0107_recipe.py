"""#3950: the pre-ContentSorter net-id recipe `build_mcr_tables.py` uses on
v0.107.1.

The recipe is read from the archived v0.107.1 assembly
(`ModelIdSerializationCache.Init`, RVA 0x2052ec; `<Init>b__28_0`, RVA
0x348b60; `EpochModel.get_EpochIds`, RVA 0xe258). Its ground truth is the
engine's own `ModelIdSerializationCache.Hash`, read in the headless harness on
2026-10-13: 3954186980 with 20 categories, 1622 entries and 57 epochs.

The stub tests run everywhere. The assembly test runs only where
`sim/dll-archive/v0.107.1/` exists, which is the main checkout: the archive is
gitignored, so a worktree and CI skip it.
"""
import struct
import sys
from pathlib import Path

import pytest

pytest.importorskip("dnfile")
pytest.importorskip("dncil")

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "tools"))
import build_mcr_tables as bmt  # noqa: E402

ARCHIVED = (HERE.parents[1] / "dll-archive" / "v0.107.1"
            / "data_sts2_macos_arm64" / "sts2.dll")


class StubDll:
    """The slice of `Dll` the legacy walk reads. `types` maps rid ->
    (name, namespace, base rid or None); rid 1 is AbstractModel."""

    def __init__(self, types, model_rids, epoch_rids, epoch_ids,
                 legacy=True):
        self.types = types
        self._models, self._epochs, self._ids = model_rids, epoch_rids, epoch_ids
        self.typedef_by_name = {} if legacy else {"ContentSorter`1": [0]}

    def ldtoken_typedefs(self, type_name, method_name):
        assert (type_name, method_name) == ("AbstractModelSubtypes", ".cctor")
        return list(self._models)

    def methodspec_typedefs(self, type_name, method_name):
        assert (type_name, method_name) == ("EpochModel", "get_EpochIds")
        return list(self._epochs)

    def type_name(self, rid):
        return self.types[rid][0], self.types[rid][1]

    def full_name(self, rid):
        return f"{self.types[rid][1]}.{self.types[rid][0]}"

    def base_typedef_rid(self, rid):
        return self.types[rid][2]

    def first_ldstr(self, rid, method_name):
        assert method_name == "get_Id"
        return self._ids.get(rid)


TYPES = {
    1: ("AbstractModel", "M", None),
    2: ("MonsterModel", "M", 1),
    3: ("RelicModel", "M", 1),
    4: ("Zebra", "M.Monsters", 2),
    5: ("Byrdpip", "M.Monsters", 2),
    6: ("Byrdpip", "M.Relics", 3),
    7: ("Anchor", "M.Relics", 3),
    8: ("EpochB", "T", None),
    9: ("EpochA", "T", None),
}


def _stub(**kw):
    return StubDll(TYPES, model_rids=[4, 6, 5, 7], epoch_rids=[8, 9],
                   epoch_ids={8: "B_EPOCH", 9: "A_EPOCH"}, **kw)


def test_legacy_recipe_is_chosen_by_the_absent_content_sorter():
    assert bmt.legacy_recipe(_stub())
    assert not bmt.legacy_recipe(_stub(legacy=False))


def test_legacy_models_sort_by_type_name_and_keep_both_same_named_types():
    items, collapsed = bmt.legacy_model_items(_stub())
    assert collapsed == 0
    # One item per TYPE: both Byrdpips stay, where the ContentSorter recipe
    # walks ModelDb.All. Four items is an insertion sort, so the tie keeps
    # the generated array's order (relic before monster here).
    assert [(c, e) for c, e, _rid, _fn in items] == [
        ("RELIC", "ANCHOR"), ("RELIC", "BYRDPIP"), ("MONSTER", "BYRDPIP"),
        ("MONSTER", "ZEBRA")]


def test_legacy_epochs_keep_declaration_order():
    dll = _stub()
    assert [e for e, _fn in bmt.legacy_epoch_items(dll)] == [
        "B_EPOCH", "A_EPOCH"]
    # `epoch_items` is what dll_content.py calls; it must dispatch.
    assert bmt.epoch_items(dll) == bmt.legacy_epoch_items(dll)


def test_legacy_epoch_without_a_literal_id_refuses():
    dll = StubDll(TYPES, [4], [8, 9], {8: "B_EPOCH"})
    with pytest.raises(NotImplementedError, match="EpochA"):
        bmt.legacy_epoch_items(dll)


@pytest.mark.parametrize("blob, value, used", [
    (b"\x03", 0x03, 1),
    (b"\x7f", 0x7F, 1),
    (b"\x80\x80", 0x80, 2),
    (b"\xbf\xff", 0x3FFF, 2),
    (b"\xc0\x00\x40\x00", 0x4000, 4),
])
def test_compressed_uint_ecma_335_vectors(blob, value, used):
    assert bmt._compressed_uint(blob, 0) == (value, used)


@pytest.mark.skipif(not ARCHIVED.exists(),
                    reason="the v0.107.1 assembly is archived only in the "
                           "main checkout")
def test_v0107_tables_reproduce_the_engines_own_hash(tmp_path, monkeypatch):
    out = tmp_path / "mcr_tables.json"
    monkeypatch.setattr(sys, "argv", ["build_mcr_tables.py", "--dll",
                                      str(ARCHIVED), "-o", str(out)])
    bmt.main()
    import json
    tables = json.loads(out.read_text())
    assert tables["game_version"] == "v0.107.1"
    assert tables["model_id_hash"] == 3954186980
    assert (len(tables["categories"]), len(tables["entries"]),
            len(tables["epochs"])) == (20, 1622, 57)
    assert tables["property_names"] == []
    # The counts are the last 12 bytes the hash covers.
    assert struct.pack("<iii", 20, 1622, 57) == b"\x14\0\0\0V\x06\0\0" b"9\0\0\0"

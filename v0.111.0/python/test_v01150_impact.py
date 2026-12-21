"""#4726: the v0.115.0 version-impact triage is complete and self-consistent.

Admission criterion 2 (sim/meta/SIM_VERSIONING.md) is "every changed CIL
body classified". `sim/meta/version-impact/v0.115.0.json` holds the scan
against v0.114.0 and, in `body_classification`, one verdict per changed,
added and removed body after ordinal erasure (the v0.114.0 shape). These
tests pin what makes that claim checkable: the scan parsed both assemblies,
every delta body is classified exactly once, every combat row names where
the engine models it and what the port does, and the summary counts are the
file's own.
"""

import json
from collections import Counter
from pathlib import Path

HERE = Path(__file__).parent
IMPACT = HERE.parents[1] / "meta" / "version-impact" / "v0.115.0.json"
PREFIX = "MegaCrit.Sts2.Core."
VERDICTS = {"combat", "no_behaviour", "no_combat", "presentation"}


def _doc():
    return json.loads(IMPACT.read_text())


def _short(method):
    return method[len(PREFIX):] if method.startswith(PREFIX) else method


def test_scan_is_v0_114_0_to_v0_115_0_with_no_parse_errors():
    doc = _doc()
    assert doc["schema"] == "sts-version-impact/v0.115.0"
    assert doc["baseline"]["version"] == "v0.114.0"
    assert doc["build"]["version"] == "v0.115.0"
    assert doc["build"]["commit"] == "5b7e59a8"
    assert (doc["build"]["sts2_dll_sha256"]
            == "370a9fc5e3067839d4007b17d976cdb27a4f6ae9f9aa6714471c1ca5db77f76d")
    assert doc["managed_comparison"]["parse_errors"] == [0, 0]
    assert doc["mcr_tables"]["model_id_hash"] == "0x20b31905"


def test_every_delta_body_is_classified_exactly_once():
    doc = _doc()
    delta = doc["managed_comparison"]["ordinal_erased_bodies"]
    want = Counter((kind, _short(m))
                   for kind in ("added", "changed", "removed")
                   for m in delta[kind])
    got = Counter((row["kind"], row["method"])
                  for row in doc["body_classification"])
    assert got == want
    assert all(n == 1 for n in got.values())


def test_rows_have_valid_verdicts_and_combat_rows_name_their_port():
    for row in _doc()["body_classification"]:
        assert row["verdict"] in VERDICTS, row["method"]
        assert row["disposition"].strip(), row["method"]
        assert not row["disposition"].startswith("UNRESOLVED"), row["method"]
        if row["verdict"] == "combat":
            assert row["rust_site"].startswith("sim/v0.115.0/engine/"), \
                row["method"]
            assert ("port" in row
                    or "already matches" in row["disposition"]), row["method"]


def test_verdict_counts_are_the_files_own():
    doc = _doc()
    counts = Counter(row["verdict"] for row in doc["body_classification"])
    assert doc["verdict_counts"] == dict(sorted(counts.items()))

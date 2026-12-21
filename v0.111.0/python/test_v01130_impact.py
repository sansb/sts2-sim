"""#4182: the v0.113.0 version-impact triage is complete and self-consistent.

Admission criterion 2 (sim/meta/SIM_VERSIONING.md) is "every changed CIL
body classified behaviour-bearing or not". The classification lives in
`v0.113.0-classification.json`; `v0.113.0.json` carries its summary. These
tests pin the shape that makes the claim checkable: every reviewed type has
exactly one verdict, every behaviour change has a disposition, and the
summary counts are the file's own.
"""

import json
from collections import Counter
from pathlib import Path

HERE = Path(__file__).parent
IMPACT = HERE.parents[1] / "meta" / "version-impact"

VERDICTS = {"behaviour_bearing", "not_behaviour_bearing"}
DISPOSITIONS = {"modeled", "refused_by_name", "outside_sim_scope", "gap"}


def _load(name):
    return json.loads((IMPACT / name).read_text())


def test_classification_covers_each_type_once_with_valid_verdicts():
    doc = _load("v0.113.0-classification.json")
    assert doc["baseline"] == "v0.111.0" and doc["build"] == "v0.113.0"
    seen = Counter()
    for batch, types in doc["batches"].items():
        for entry in types:
            seen[(batch, entry["type"])] += 1
            assert entry["verdict"] in VERDICTS, entry["type"]
            changes = entry.get("changes") or []
            if entry["verdict"] == "behaviour_bearing":
                assert changes, f"{entry['type']}: behaviour change unnamed"
                for change in changes:
                    assert change["disposition"] in DISPOSITIONS
                    assert change["claim"] and change["il"] and \
                        change["where"], entry["type"]
            else:
                assert entry.get("reason"), \
                    f"{entry['type']}: no reason for not_behaviour_bearing"
    assert max(seen.values()) == 1
    reviewed = {t for (b, t) in seen if b != "presentation_semantic_touch"}
    assert len(reviewed) == doc["counts"]["reviewed_types"]
    assert len(reviewed) == sum(
        1 for (b, _) in seen if b != "presentation_semantic_touch")


def test_classification_summary_counts_are_the_files_own():
    doc = _load("v0.113.0-classification.json")
    verdicts = Counter()
    dispositions = Counter()
    for batch, types in doc["batches"].items():
        presentation = batch == "presentation_semantic_touch"
        for entry in types:
            verdicts[(presentation, entry["verdict"])] += 1
            for change in entry.get("changes") or []:
                dispositions[change["disposition"]] += 1
    counts = doc["counts"]
    assert counts["verdicts"] == {
        "types_behaviour_bearing": verdicts[(False, "behaviour_bearing")],
        "types_not_behaviour_bearing":
            verdicts[(False, "not_behaviour_bearing")],
        "presentation_methods_behaviour_bearing":
            verdicts[(True, "behaviour_bearing")],
        "presentation_methods_not_behaviour_bearing":
            verdicts[(True, "not_behaviour_bearing")],
    }
    assert counts["change_dispositions"] == dict(sorted(dispositions.items()))
    assert counts["presentation"]["semantic_touch_reviewed"] == len(
        doc["batches"]["presentation_semantic_touch"])


def test_impact_summary_matches_classification_and_names_gaps():
    impact = _load("v0.113.0.json")
    doc = _load("v0.113.0-classification.json")
    assert impact["build"]["version"] == "v0.113.0"
    assert impact["build"]["sts2_dll_sha256"] == (
        "d009478a54a9b7c2396924a89618c50f9dcbf1503ee3fdb1e8d4aeee3bd66f24")
    assert impact["baseline"]["version"] == "v0.111.0"
    assert impact["status"].startswith("CLASSIFIED.")
    assert impact["managed_comparison"]["parse_errors"] == {
        "baseline": 0, "build": 0}
    assert impact["managed_comparison"]["same_assembly_control_delta"] == 0
    assert impact["managed_comparison"]["normalized_delta"]["bodies"] == \
        doc["counts"]["ordinal_erased_bodies"]

    summary = impact["body_classification"]
    assert summary["reviewed"]["types"] == doc["counts"]["reviewed_types"]
    assert summary["reviewed"]["change_dispositions"] == \
        doc["counts"]["change_dispositions"]
    # Every gap claim is tracked by an issue the summary names.
    if doc["counts"]["change_dispositions"].get("gap"):
        assert summary["gaps"]
        assert set(impact["children"]["gaps"]) | {
            impact["children"]["event_specs"]} == {
            int(number) for number in summary["gaps"]}

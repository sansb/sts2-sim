#!/usr/bin/env python3
"""Rows for relics a build adds to ``fixtures/opening_relic_hooks_v1.json``.

The manifest was written by ``tools/gen_opening_relic_pins.py`` from the
frozen Python ``combat_sim`` relic-hook registry (deleted #2999), so its
v0.111.0 rows are frozen data pinned by ``tools/frozen_oracle_data.py`` and
cannot be regenerated. What a new build adds can still be derived, and from
the better source: the assembly.

A relic is **new to the opening** when its type (namespace
``MegaCrit.Sts2.Core.Models.Relics``) declares one of the eight hooks in
``--dll`` and declared none of them in ``--previous-dll`` (absent, or present
without one: v0.111.0 already shipped ``RingingTriangle`` with no hook body).
Its row is:

* ``window_hooks`` / ``turn_one_hooks``: the opening's eight hook names
  (the manifest's own ``opening_window_hooks`` and ``turn_one_hooks``) that
  the type declares as methods, sorted, as every existing row spells them;
* ``template``: false (``TEMPLATE_RELICS`` was the frozen registry's, and a
  new relic is hand-modelled or refused, never a template);
* ``rust_body_site``: whether ``RelicId::Relic<Type>`` is named in the
  crate's production code outside ``engine/admission.rs`` (``src/engine``,
  ``src/steps``, ``src/entry`` up to a ``mod fixture_tests;`` / test module,
  ``src/hooks.rs``) -- the deleted generator's rule, which excluded
  admission because it validates and refuses rather than runs an effect.

Relics already in the manifest are left byte for byte, and relics the
previous build already had but the oracle never listed stay out (their
omission is the frozen registry's, not this tool's to revise).

    python3.15 tools/opening_relic_hooks.py --dll NEW.dll --previous-dll OLD.dll [--write]

Without ``--write`` it prints the rows it would add and exits 1 if any are
missing (``--check`` behaviour). Needs ``dnfile``; no CI lane runs it.
"""
import argparse
import json
import re
import sys
from pathlib import Path

import dnfile

HERE = Path(__file__).resolve().parent
CRATE = HERE.parent
FIXTURE = CRATE / "fixtures" / "opening_relic_hooks_v1.json"
NAMESPACE = "MegaCrit.Sts2.Core.Models.Relics"


def relic_methods(dll):
    pe = dnfile.dnPE(str(dll))
    out = {}
    for row in pe.net.mdtables.TypeDef.rows:
        if str(row.TypeNamespace) != NAMESPACE:
            continue
        out[str(row.TypeName)] = {str(m.row.Name) for m in row.MethodList}
    return out


def relic_id(type_name):
    return "RELIC." + re.sub(r"(?<!^)(?=[A-Z])", "_", type_name).upper()


def production_text():
    texts = []
    roots = [CRATE / "src" / "engine", CRATE / "src" / "steps", CRATE / "src" / "entry"]
    files = [p for root in roots for p in sorted(root.rglob("*.rs"))]
    files.append(CRATE / "src" / "hooks.rs")
    for path in files:
        if path.name == "admission.rs" or "test" in path.name or not path.exists():
            continue
        text = path.read_text()
        for marker in ("mod fixture_tests;", "#[cfg(test)]\nmod tests"):
            if marker in text:
                text = text[: text.index(marker)]
        texts.append(text)
    return "\n".join(texts)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--dll", required=True)
    parser.add_argument("--previous-dll", required=True)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()

    text = FIXTURE.read_text()
    manifest = json.loads(text)
    assert json.dumps(manifest, indent=1) + "\n" == text, "fixture is not in its own format"
    window = set(manifest["opening_window_hooks"])
    turn_one = set(manifest["turn_one_hooks"])
    current = relic_methods(args.dll)
    previous = relic_methods(args.previous_dll)
    listed = {row["relic"] for row in manifest["relics"]}
    body = production_text()

    added = []
    hooks = window | turn_one
    for type_name in sorted(current):
        methods = current[type_name]
        if not methods & hooks or previous.get(type_name, set()) & hooks:
            continue
        relic = relic_id(type_name)
        if relic in listed:
            continue
        added.append({
            "relic": relic,
            "rust_body_site": bool(re.search(rf"RelicId::Relic{type_name}\b", body)),
            "template": False,
            "turn_one_hooks": sorted(methods & turn_one),
            "window_hooks": sorted(methods & window),
        })
    for row in added:
        print(json.dumps(row, sort_keys=True))
    if not added:
        print("the manifest lists every relic this build adds with an opening hook")
        return 0
    if not args.write:
        return 1
    manifest["relics"] = sorted(manifest["relics"] + added, key=lambda row: row["relic"])
    FIXTURE.write_text(json.dumps(manifest, indent=1) + "\n")
    print(f"wrote {len(added)} row(s) to {FIXTURE.relative_to(CRATE)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

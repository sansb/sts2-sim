"""Tests for the whole-run driver `run_env.py`.

LOCAL-ONLY, gated exactly like test_experiment.py: skipped unless `pythonnet`
imports, RUN_HARNESS=1 is set, and the local game install and the gitignored
`dotnet/` runtime are present. Each run is a fresh process (one CLR per
process, and `RunManager` is a singleton). Run it deliberately with:

    RUN_HARNESS=1 venv/bin/python -m pytest test_run_env.py -q
"""
import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

pytest.importorskip("pythonnet")

if not os.environ.get("RUN_HARNESS"):
    pytest.skip("set RUN_HARNESS=1 to run the local headless-engine harness tests",
                allow_module_level=True)

HERE = Path(__file__).resolve().parent
_GAME = (Path.home() / "Library/Application Support/Steam/steamapps/common/"
         "Slay the Spire 2/SlayTheSpire2.app/Contents/Resources/"
         "data_sts2_macos_arm64")
if not (_GAME / "sts2.dll").exists() or not (HERE / "dotnet").exists():
    pytest.skip("harness needs the local game install + the dotnet/ runtime",
                allow_module_level=True)


def _run(*args, timeout=600):
    proc = subprocess.run([sys.executable, str(HERE / "run_env.py"), "--quiet", *args],
                          capture_output=True, text=True, cwd=str(HERE), timeout=timeout)
    assert proc.returncode == 0, f"run_env.py exited {proc.returncode}\n{proc.stderr[-3000:]}"
    line = [ln for ln in proc.stdout.splitlines() if ln.startswith("RESULT ")]
    assert line, proc.stdout[-3000:]
    return json.loads(line[-1][len("RESULT "):])


def test_a_run_replays_identically_in_a_fresh_process(tmp_path):
    """The same decisions in a new process give the same options and the same end."""
    first, second = tmp_path / "a.json", tmp_path / "b.json"
    _run("--seed", "RUNENVTEST1", "--heal", "--floors", "20", "--trace-out", str(first))
    _run("--replay-trace", str(first), "--floors", "20", "--trace-out", str(second))
    a, b = json.loads(first.read_text()), json.loads(second.read_text())
    assert a["trace"] and a["trace"] == b["trace"]
    assert a["result"]["final"] == b["result"]["final"]


def test_every_decision_kind_is_plain_data(tmp_path):
    out = tmp_path / "t.json"
    _run("--seed", "RUNENVTEST2", "--heal", "--floors", "20", "--trace-out", str(out))
    trace = json.loads(out.read_text())["trace"]
    kinds = {d["kind"] for d in trace}
    assert {"event", "map", "combat", "rewards", "card_reward"} <= kinds, kinds
    json.dumps(trace)       # nothing in a trace is a .NET object

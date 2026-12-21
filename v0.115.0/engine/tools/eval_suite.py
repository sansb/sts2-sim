#!/usr/bin/env python3
"""The `.mcr` certification census and the v0.111.0 eval fixture set.

Coupled to #1283 (eval suite), #2048 (the fixture set), #1282 (Rust is the
engine authority: correctness is lockstep against the capture's own
per-action checksums, measured on the release binary) and #2999 (this tool
without the Python simulator).

Every fight is rooted, replayed and certified by the Rust engine alone:

  .mcr decode -> dedupe to the last snapshot per (seed, start_time, global
  node) -> pair with the FIRST save at that key -> `sts-sim entry --save
  --opening` (Rust's own opening) -> the capture's opening checkpoint ->
  `sts-sim diff-serve` load -> the recorded human line, resolved input by
  input to Rust's own wire actions -> every completed-action native checkpoint
  the capture carries.

Nothing here imports the Python simulator (`combat_sim`, `solve_fight`, the
content tree). The recorded-input resolution is the production review's own
(`python/rust_replay.py`, #2988): one resolver, reused, so the census and the
review cannot disagree about what a recorded input means.

Every fixture stores the capture pair it was built from, gzipped, beside its
documents (#3592): `capture.mcr.gz` and `entry.save.gz`, each the exact file
`provenance.json` names by sha256. `census --fixtures` and `verify` read those,
so the certification against the game's own checksums runs from a clone.
"""

from __future__ import annotations

import argparse
import collections
import contextlib
import gzip
import hashlib
import itertools
import json
import pathlib
import re
import subprocess
import sys
import tempfile
import time
from typing import Any, Dict, List, Optional, Tuple

HERE = pathlib.Path(__file__).resolve()
RUST_DIR = HERE.parents[1]
VERSION_DIR = RUST_DIR.parent
ROOT_DIR = VERSION_DIR.parent  # `sim/`, or the sts2-sim repo
#: The parsing layer (run parser, `.mcr` decoder, RNG) under the newest build
#: that has one; it forks with #4181 workstream B.
SOLVER_DIR = (VERSION_DIR / "python" if (VERSION_DIR / "python").is_dir()
              else ROOT_DIR / "v0.111.0" / "python")
TOOLS_DIR = RUST_DIR / "tools"

sys.path.insert(0, str(SOLVER_DIR))
sys.path.insert(0, str(TOOLS_DIR))

# Simulator-free by construction (#2827 item D, #2999): the document layer
# (digest, build id), the `.mcr` byte decoder, the RNG, the capture's own deal
# and checkpoint rows, and the production recorded-input resolver.
import canonical_document  # noqa: E402
import mcr_native  # noqa: E402
import mcr_parser  # noqa: E402
import rust_replay  # noqa: E402
from sts2_rng import RUN_RNG_STREAMS, snake_case  # noqa: E402

DEFAULT_BINARY = RUST_DIR / "target" / "debug" / "sts-sim"
RELEASE_BINARY = RUST_DIR / "target" / "release" / "sts-sim"


def find_engine_binary(override: Optional[str] = None) -> pathlib.Path:
    if override:
        path = pathlib.Path(override).resolve()
        if not path.is_file():
            raise FileNotFoundError(f"specified binary not found: {path}")
        return path
    if RELEASE_BINARY.is_file():
        return RELEASE_BINARY
    if DEFAULT_BINARY.is_file():
        return DEFAULT_BINARY
    raise FileNotFoundError(
        f"sts-sim binary not found at {RELEASE_BINARY} or {DEFAULT_BINARY}. "
        "Run `cargo build --release --bin sts-sim` first."
    )


# ---------------------------------------------------------------------------
# Corpus census and the sim/v0.111.0/eval/ fixture set (#2048, #1283)
# ---------------------------------------------------------------------------
#
# Driver facts that cost a session to learn, kept here so the next reader does
# not re-derive them:
#
#   * Event-room fights carry map node type `unknown`. Their encounter comes
#     from the NEXT save at the same global node, under `pre_finished_room`.
#   * Rust `legal` lists ONE representative uid per group of physically
#     identical cards, but `apply` accepts the human's actual uid. The replay
#     applies the RECORDED uid and only records whether it was the group
#     representative (`rust_replay._play_is_offered`).
#   * The root is Rust's own opening, UNSPLICED. The capture's first checksum
#     ("After player turn start") is compared with it, never copied into it:
#     a splice would mask an opening that consumed the wrong number of draws
#     (I6, #2511), and certification is the comparison.

class EvalRefusal(NotImplementedError):
    """The fixture cannot be stated exactly, so nothing is written (I5)."""


class RustEntryCliError(RuntimeError):
    """`sts-sim entry` refused the ARGV, not the save (#2511).

    A refused *save* is a normal answer on stdout; this is the other kind —
    an unreadable file, an unadmitted `--build`, a binary that predates the
    subcommand — and it is a tool fault, never a census measurement.
    """


def _build_id() -> str:
    """The build this tool measures (the canonical document's stamp)."""
    return canonical_document.GAME_BUILD


BUILD_ID = _build_id()
CAPTURES_DEFAULT = pathlib.Path.home() / "sts2-captures"
EVAL_DIR = VERSION_DIR / "eval"
MANIFEST_SCHEMA = "sts-eval-manifest-v1"
PROVENANCE_SCHEMA = "sts-eval-provenance-v1"
HUMAN_LINE_SCHEMA = "sts-eval-human-line-v1"
REFUSAL_SCHEMA = "sts-eval-refusal-v1"

# Refusal-detail classes. Rust entry and opening refusals carry their own
# `refusal_class`; these name a Rust LOAD refusal's detail (boundary refusals
# name one field) and are the tags the committed fixture tree already uses.
_REFUSAL_CLASSES: Tuple[Tuple[str, str], ...] = (
    (r"^GLAM on power card", "glam_on_power"),
    (r"requires an explicit .* owner", "owner_provenance"),
    (r"requires (the exact )?recorded fully[- ]unlocked", "epoch_provenance"),
    (r"recorded dispatch order places", "relic_dispatch_order"),
    (r"with same-\w+ relic peers", "relic_peer_order"),
    (r"monster-node heal not modeled|boss-combat heal not modeled",
     "unmodeled_heal"),
    (r"^JOSS_PAPER requires", "joss_paper_exhaust_provenance"),
    (r"turn-start listener callback can suspend", "suspending_listener"),
    (r'field "splash_unlock_epochs" is unrepresentable', "rust_epoch_profile"),
    (r"^player: field|^monsters\[\d+\]: field|unmodeled field",
     "rust_unmodeled_field"),
)


_MISSING_AXES: Tuple[Tuple[str, str], ...] = (
    ("card keyword on", "card_keyword"),
    ("non-deterministic AI on", "monster_ai"),
    ("loop successor/branch on", "monster_loop"),
    ("per-instance state on", "per_instance_card_state"),
    ("enchantment ", "card_enchantment"),
    ("argument shape at", "argument_shape"),
    ("power ", "power"),
    ("relic ", "relic"),
    ("potion ", "potion"),
)


def missing_axis(item: str) -> str:
    """The axis one `MissingCapability` Display form belongs to."""
    for prefix, axis in _MISSING_AXES:
        if item.startswith(prefix):
            return axis
    return "other"


def rust_refusal_class(refusal: Dict[str, Any],
                       missing: List[str]) -> str:
    """One stable class for a Rust load refusal.

    A boundary (`unrepresentable_state`) refusal names exactly one field, so
    the detail classifies it. An admission refusal carries the FULL missing
    set, so the first axis it names classifies it and the census tallies all
    of them separately.
    """
    if refusal.get("kind") == "not_admitted" and missing:
        return missing_axis(missing[0])
    return refusal_class(refusal.get("detail") or "")


def refusal_class(detail: str) -> str:
    """One stable short name for a refusal detail (fixture tag + census row)."""
    for pattern, name in _REFUSAL_CLASSES:
        if re.search(pattern, detail or ""):
            return name
    return "other"


def fixture_id(seed: str, start_time: Any, node: int) -> str:
    """An opaque, deterministic fixture id.

    Consent for these captures is recorded on #2048; fixtures are keyed by an
    opaque id and never by a player, a file name, or a capture timestamp.
    """
    material = f"{seed}|{start_time}|{node}".encode("utf-8")
    return "f" + hashlib.sha256(material).hexdigest()[:15]


def sha256_file(path: pathlib.Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


# ---------------------------------------------------------------------------
# The stored capture pair (#3592)
# ---------------------------------------------------------------------------

#: A fixture's raw inputs, gzipped beside its documents: (file name, the
#: provenance key holding the sha256 of the UNCOMPRESSED bytes, the corpus
#: file-name tag, the corpus suffix). The capture is the game's `.mcr` replay
#: and the save is the entry save `sts-sim entry` roots the fight from.
CAPTURE_FILE = "capture.mcr.gz"
SAVE_FILE = "entry.save.gz"
STORED_PAIR = (
    (CAPTURE_FILE, "capture_sha256", "mcr", ".mcr"),
    (SAVE_FILE, "save_sha256", "save", ".save"),
)
#: `provenance.entry_input` for a save that is an imported upload's capture
#: run (`entry_input`, #2915). A game save records nothing.
CAPTURE_RUN_INPUT = "--capture-run"


def stored_pair_names(provenance: Dict[str, Any]) -> List[str]:
    """The pair files a fixture with this provenance stores."""
    return [name for name, key, _tag, _suffix in STORED_PAIR
            if provenance.get(key)]


def write_stored(path: pathlib.Path, data: bytes) -> None:
    """Gzip `data` to `path`, with no timestamp or file name in the header.

    A rewrite on the same Python is byte-stable. Another zlib may compress
    differently, which is fine: the recorded sha256 is of the uncompressed
    bytes.
    """
    with path.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw,
                           compresslevel=9, mtime=0) as packed:
            packed.write(data)


def read_stored(path: pathlib.Path, digest: str) -> bytes:
    """A stored file's bytes, refused unless they are the file `digest` names."""
    try:
        data = gzip.decompress(path.read_bytes())
    except (OSError, EOFError, ValueError) as exc:
        raise EvalRefusal(f"{path.name} is unreadable "
                          f"({type(exc).__name__})") from exc
    found = hashlib.sha256(data).hexdigest()
    if found != digest:
        raise EvalRefusal(
            f"{path.name} is sha256 {found}, provenance.json records {digest}")
    return data


def stored_pair_problems(eval_dir: pathlib.Path) -> List[str]:
    """Every stored capture file that is missing, extra, or the wrong bytes.

    Needs no engine: this is the hash half of `verify`, and what
    `test_eval_suite.py` pins on every checkout.
    """
    problems: List[str] = []
    manifest = json.loads((eval_dir / "manifest.json").read_text())
    for entry in manifest["fights"]:
        directory = eval_dir / "fights" / entry["id"]
        provenance = json.loads((directory / "provenance.json").read_text())
        for name, key, _tag, _suffix in STORED_PAIR:
            path = directory / name
            if not provenance.get(key):
                if path.exists():
                    problems.append(f"{entry['id']}: {name} is stored but "
                                    f"provenance.json records no {key}")
                continue
            if not path.is_file():
                problems.append(f"{entry['id']}: {name} is missing")
                continue
            try:
                read_stored(path, provenance[key])
            except EvalRefusal as exc:
                problems.append(f"{entry['id']}: {exc}")
    return problems


def materialize_pair(directory: pathlib.Path, provenance: Dict[str, Any],
                     scratch: pathlib.Path,
                     ) -> Tuple[pathlib.Path, Optional[pathlib.Path]]:
    """Unpack one fixture's stored pair into `scratch`, in corpus shape.

    The files get the watcher's names (`<id>_mcr_<sha>.mcr`,
    `<id>_save_<sha>.save`), and an upload's capture run gets its
    `_upload_` sidecar back, so the rest of the tool reads a stored pair
    exactly as it reads a corpus one. Raises `EvalRefusal` for a missing file
    or bytes that are not what `provenance.json` names.
    """
    if not provenance.get("capture_sha256"):
        raise EvalRefusal("provenance.json records no capture_sha256")
    out = scratch / directory.name
    out.mkdir(parents=True, exist_ok=True)
    paths: Dict[str, pathlib.Path] = {}
    for name, key, tag, suffix in STORED_PAIR:
        digest = provenance.get(key)
        if not digest:
            continue
        if not (directory / name).is_file():
            raise EvalRefusal(f"{name} is missing")
        target = out / f"{directory.name}_{tag}_{digest[:12]}{suffix}"
        target.write_bytes(read_stored(directory / name, digest))
        paths[key] = target
    save_path = paths.get("save_sha256")
    if save_path is not None and (
            provenance.get("entry_input") == CAPTURE_RUN_INPUT):
        upload_sidecar_path(save_path).write_text(json.dumps({
            "encounter": provenance.get("encounter"),
            "node_type": provenance.get("node_type"),
            "entry_input": CAPTURE_RUN_INPUT}) + "\n", encoding="utf-8")
    return paths["capture_sha256"], save_path


CANONICAL_SCHEMA = "sts-sim-canonical-v2"
#: The one root source (#2999). The frozen-Python `python` source and the
#: Rust-entry/Python-opening `rust` source were retired with the simulator;
#: the name is kept because every census JSON since #2693 records it.
ROOT_SOURCES = ("rust_opening",)

# ---------------------------------------------------------------------------
# The Rust-only provenance registry (#2693, #2751)
#
# The census no longer compares against a Python root. The registry and its
# type-strict path walk stay, and `test_eval_suite_hybrid_root.py` still pins
# the registry against `boundary.rs` in the `rust port` lane. Their last
# reader, `opening_census.py` (the Python-vs-Rust opening parity census), was
# retired by #2999, so #2827 item F can drop them with that test.
# ---------------------------------------------------------------------------

#: Boundary slots the **Rust** engine can emit and the frozen Python oracle
#: never can, because `combat_sim` has no counterpart for them at all.
#:
#: A REGISTRY, not an inference: a slot is listed here because
#: `sim/v0.115.0/engine/src/boundary.rs` says so in its own words, and
#: `derive_rust_only_slots` re-derives the set from that file so the two can
#: never drift apart silently (the #1432 *new-reader-invalidates-old-shortcut*
#: class). Today the set is `power_attachments` (#2693 S1-S3), Scroll of
#: Biting's repeated-CHEW latch `scroll_chew_repeated` (#3026), the
#: session's bookkeeping record `session_bookkeeping` (#3660), and the v0.114.0
#: un-killed 0-HP Thorns receiver latch `unkilled_zero_hp`.
RUST_ONLY_PROVENANCE_SLOTS: Tuple[str, ...] = (
    "power_attachments", "scroll_chew_repeated", "session_bookkeeping",
    "unkilled_zero_hp")

BOUNDARY_RS = RUST_DIR / "src" / "boundary.rs"
#: `boundary.rs` marks such a slot with a `// Rust-only:` comment directly
#: above its `spec(...)` entry. The wire name is the spec's first string.
_RUST_ONLY_MARKER = re.compile(r"//\s*Rust-only\b")
_SPEC_WIRE_NAME = re.compile(r'spec\(\s*"([A-Za-z0-9_]+)"')


def derive_rust_only_slots(
        text: Optional[str] = None) -> Tuple[str, ...]:
    """The Rust-only wire slots `boundary.rs` itself declares.

    Read from the crate rather than restated, so `RUST_ONLY_PROVENANCE_SLOTS`
    is pinned against the file that decides the question. A `// Rust-only:`
    comment with no `spec(...)` after it is a malformed marker and raises,
    rather than being silently dropped.
    """
    if text is None:
        text = BOUNDARY_RS.read_text(encoding="utf-8")
    names: List[str] = []
    for marker in _RUST_ONLY_MARKER.finditer(text):
        spec = _SPEC_WIRE_NAME.search(text, marker.end())
        if spec is None:
            raise EvalRefusal(
                "boundary.rs marks a Rust-only slot with no spec() after it")
        names.append(spec.group(1))
    return tuple(sorted(set(names)))


def strip_rust_only_slots(
        value: Any,
        slots: Tuple[str, ...] = RUST_ONLY_PROVENANCE_SLOTS) -> Any:
    """`value` with every registered Rust-only key removed, at any depth.

    Keyed by wire NAME at any depth rather than by document path: the boundary
    tables own the name, and a name this distinctive cannot collide with an
    unrelated key. Values are never inspected — only the key is dropped.
    """
    if isinstance(value, dict):
        return {key: strip_rust_only_slots(item, slots)
                for key, item in value.items() if key not in slots}
    if isinstance(value, list):
        return [strip_rust_only_slots(item, slots) for item in value]
    return value


#: The wire-type name reported beside a path whose two sides disagree on TYPE.
#: Keyed by the exact Python type, never by `isinstance`, because `bool` is a
#: subclass of `int` and the whole point of this table is to keep them apart.
_WIRE_TYPE_NAMES: Dict[type, str] = {
    type(None): "null",
    bool: "bool",
    int: "int",
    float: "float",
    str: "str",
    list: "list",
    tuple: "tuple",
    dict: "dict",
}


def _wire_type_name(value: Any) -> str:
    """What this value is ON THE WIRE — a type name, never a value."""
    return _WIRE_TYPE_NAMES.get(type(value), type(value).__name__)


def _diff_paths(left: Any, right: Any, path: str = "") -> List[str]:
    """Dotted paths where two documents differ — paths only, never values.

    The comparison is TYPE-STRICT at every leaf (#2790): `canonical_json`, the
    bytes both engines digest, holds `1` and `true` apart even though Python's
    `==` does not. A TYPE pair is reported beside the path, in ARGUMENT order.
    """
    if isinstance(left, dict) and isinstance(right, dict):
        out: List[str] = []
        for key in sorted(set(left) | set(right)):
            if key not in left or key not in right:
                out.append(f"{path}.{key}" if path else key)
                continue
            out.extend(_diff_paths(left[key], right[key],
                                   f"{path}.{key}" if path else key))
        return out
    if isinstance(left, list) and isinstance(right, list):
        out = []
        if len(left) != len(right):
            out.append(f"{path}[]: length {len(left)} vs {len(right)}")
        for index in range(min(len(left), len(right))):
            out.extend(_diff_paths(left[index], right[index],
                                   f"{path}[{index}]"))
        return out
    if type(left) is not type(right):
        return [f"{path or '<root>'} "
                f"({_wire_type_name(left)} vs {_wire_type_name(right)})"]
    return [] if left == right else [path or "<root>"]


def type_strict_equal(left: Any, right: Any) -> bool:
    """`left == right` AND the same wire type at every leaf."""
    return not _diff_paths(left, right)


def opening_parity(python_document: Dict[str, Any],
                   rust_document: Dict[str, Any]) -> Tuple[bool, List[str]]:
    """The two-sided opening gate: `(agrees, differing_paths)`.

    Two roots agree when they are identical, TYPE-STRICTLY, except for
    `RUST_ONLY_PROVENANCE_SLOTS`. A reported type pair is `(python vs rust)`,
    this function's argument order. Its reader `opening_census.py` retired
    in #2999; the controls in `test_eval_suite_hybrid_root.py` still pin it.
    """
    paths = _diff_paths(strip_rust_only_slots(python_document),
                        strip_rust_only_slots(rust_document))
    return not paths, paths


# ---------------------------------------------------------------------------
# The root: Rust's own opening
# ---------------------------------------------------------------------------


def rust_opening_document(binary: pathlib.Path, save_path: pathlib.Path,
                          encounter: str, kind: str,
                          build: str, source: str = "--save",
                          native_checkpoints: bool = False) -> Dict[str, Any]:
    """`sts-sim entry --opening` on one save: the whole root, built by Rust.

    `source` is the input schema: `--save` for a game save, `--capture-run`
    for an imported upload's capture run (`entry_input`, #2915).

    Rust runs the entry AND the opening — the shuffle, deal, monster creation,
    room-entry and before-combat hooks and the first player turn — and what
    comes back is a `sts-sim-canonical-v2` document, byte-for-byte the thing
    `diff-serve` loads. An entry or opening refusal is a normal answer on
    stdout; a non-zero exit is an argv contract failure (`RustEntryCliError`).

    `native_checkpoints` adds `--native-checkpoints` (#3392): a built opening
    then comes back as `OPENING_CHECKPOINTS_SCHEMA`, split by
    `split_opening_checkpoints`.
    """
    argv = [str(binary), "entry", "--build", build, source, str(save_path),
            "--encounter", encounter, "--node-type", kind, "--opening"]
    if native_checkpoints:
        argv.append("--native-checkpoints")
    proc = subprocess.run(
        argv, capture_output=True, text=True, cwd=str(RUST_DIR), check=False)
    if proc.returncode != 0:
        raise RustEntryCliError(
            f"sts-sim entry --opening exited {proc.returncode}: "
            f"{proc.stderr.strip()[:200]}")
    try:
        return json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        raise RustEntryCliError(
            f"sts-sim entry --opening printed non-JSON: {exc}") from exc


#: The context of the capture's opening checkpoint (the game writes it after
#: the first player turn starts and before any input).
OPENING_CHECKPOINT = "After player turn start"

#: `sts-sim entry --opening --native-checkpoints` (#3392): the unchanged root
#: under `state`, beside the native checkpoints the opening's deal passed.
OPENING_CHECKPOINTS_SCHEMA = "sts-sim-opening-checkpoints-v1"
#: The one opening boundary: native's "After player turn start" checksum.
AFTER_PLAYER_TURN_START = "after_player_turn_start"


def split_opening_checkpoints(output: Dict[str, Any]
                              ) -> Tuple[Dict[str, Any], Optional[List[Any]]]:
    """`(root, native_checkpoints)` of one `entry --native-checkpoints` answer.

    A built opening is the wrapper; a refused entry or opening answers exactly
    as it does without the flag, so it is returned whole with `None`.
    """
    if output.get("schema") != OPENING_CHECKPOINTS_SCHEMA:
        return output, None
    return output["state"], output.get("native_checkpoints")


def opening_checkpoint_state(document: Dict[str, Any],
                             recorded: Optional[List[Any]]) -> Dict[str, Any]:
    """The Rust state the capture's opening checksum is compared against.

    Native writes "After player turn start" BEFORE turn one's
    `RunAutoPrePlayPhase` (`CombatManager/<StartTurn>d__100::MoveNext` RVA
    0x3f781c IL_096f/IL_0975, then IL_0b1e), but the root is post-AutoPre: a
    turn-one Imbued AutoPlay has already run in it (#3381). So the checksum is
    compared against the opening's recorded `after_player_turn_start` state
    (#3392). With nothing recorded -- `None`, recording not asked, or `[]`, a
    SetupPlayerTurn that paused on a choice, where native took the checksum at
    that pause and the root parks there too -- the root is the state compared.

    Nothing is skipped: an unknown kind, a kind recorded twice, a state that
    does not project, or a malformed report raises `ValueError`, which the
    caller records as the opening checkpoint's mismatch.
    """
    if recorded is None:
        return document
    if not isinstance(recorded, list):
        raise ValueError("the opening did not report its native checkpoints")
    states: Dict[str, Any] = {}
    for entry in recorded:
        kind = entry.get("kind") if isinstance(entry, dict) else None
        if kind != AFTER_PLAYER_TURN_START:
            raise ValueError(f"unknown opening native checkpoint kind {kind!r}")
        if kind in states:
            raise ValueError(f"opening native checkpoint {kind} recorded twice")
        if not isinstance(entry.get("state"), dict):
            raise ValueError(f"opening native checkpoint {kind} does not "
                             f"project: {entry.get('refusal')}")
        states[kind] = entry["state"]
    return states.get(AFTER_PLAYER_TURN_START, document)


def with_native_reset_order(document: Dict[str, Any],
                            replay: Dict[str, Any]) -> Tuple[Dict[str, Any], str]:
    """The root with the capture's own AfterEnergyReset order, and why.

    The production review root does the same (`rust_review._replay_opening`,
    #2669). The capture's opening checkpoint lists the hero's powers in
    `Creature.Powers` order, which is the order the AfterEnergyReset listeners
    fire in (`rust_replay.native_after_energy_reset_powers`, IL cited there).
    That order is recorded fact, not a proposal, so the root carries it as
    `player.after_energy_reset_order`. The order is explicit even when empty:
    no listener is live at the opening, and any later one is ordered by
    acquisition. Without it the admission gate refuses every root where Black
    Hole, a star source and another reset peer are all reachable. That
    refusal blocked every A9/A10 Regent boss capture (#3020).

    Nothing is spliced silently. The order is set only when the listener
    amounts Rust's opening built equal the checkpoint's; otherwise the root
    is returned unchanged and the status says why.
    """
    checksums = replay.get("checksums") or []
    first = checksums[0] if checksums else {}
    state = first.get("full_state") if first.get("context") == OPENING_CHECKPOINT else None
    if not state:
        return document, "no_opening_checkpoint"
    hero = next((c for c in state.get("creatures", ())
                 if c.get("player_id") is not None), None)
    if hero is None:
        return document, "no_opening_checkpoint"
    try:
        native = rust_replay.native_after_energy_reset_powers(hero)
    except ValueError:
        return document, "native_order_malformed"
    modeled = {name: document["player"].get(name, 0)
               for name in rust_replay.AFTER_ENERGY_RESET_NATIVE_IDS.values()}
    if {name: amount for name, amount in modeled.items() if amount} != dict(native):
        return document, "listener_amount_mismatch"
    order = [name for name, _ in native]
    existing = document["player"].get("after_energy_reset_order")
    if existing is not None:
        return document, ("native_checkpoint" if existing == order
                          else "rust_order_disagrees")
    player = dict(document["player"], after_energy_reset_order=order)
    return dict(document, player=player), "native_checkpoint"


def opening_checkpoint(document: Dict[str, Any],
                       replay: Dict[str, Any],
                       recorded: Optional[List[Any]] = None) -> Dict[str, Any]:
    """Compare Rust's opening with the capture's first native checkpoint.

    `recorded` is the opening's `native_checkpoints` report: the comparison
    is against `opening_checkpoint_state` (the pre-AutoPre state, #3392), and
    a malformed report is the checkpoint's mismatch, never a skip.

    The comparison is the production review's (`rust_replay.
    check_native_snapshot`, through `check_native_checkpoint` for the pet):
    player resources, the live monster roster, every pile's card ids and
    upgrades, and all nine combat RNG streams. It is a
    COMPARISON — the root is never spliced — so an opening that consumed the
    wrong draws shows here instead of being overwritten (I6).

    The per-stream RNG drift is recorded on its own as well, with the same
    meaning the Python census gave `opening_rng_drift` /
    `opening_counter_drift` before the splice (#2511): which streams' words or
    counters differ, and which counters.
    """
    checksums = replay.get("checksums") or []
    first = checksums[0] if checksums else {}
    native = first.get("full_state")
    if first.get("context") != OPENING_CHECKPOINT or not isinstance(native, dict):
        return {"checksummed": False}
    out: Dict[str, Any] = {"checksummed": True}
    report_error: Optional[str] = None
    try:
        document = opening_checkpoint_state(document, recorded)
    except ValueError as exc:
        report_error = f"{type(exc).__name__}: {exc}"[:220]
    drift: List[str] = []
    counter_drift: List[str] = []
    rng = document.get("rng") or {}
    for field, stream in mcr_native._REPRESENTED_RNG_STREAMS.items():
        try:
            recorded = mcr_native._rng_tuple(native.get("rng"), stream)
        except NotImplementedError:
            drift.append(field)
            counter_drift.append(field)
            continue
        modeled = rng.get(field) or {}
        if list(recorded[:4]) != modeled.get("words") \
                or recorded[4] != modeled.get("counter"):
            drift.append(field)
        if recorded[4] != modeled.get("counter"):
            counter_drift.append(field)
    out["opening_rng_drift"] = sorted(drift)
    out["opening_counter_drift"] = sorted(counter_drift)
    out["opening_counters_match"] = not counter_drift
    out["opening_power_mismatches"] = power_mismatch_rows(document, native)
    left_out = powers_not_compared(native)
    if left_out:
        out["opening_powers_not_compared"] = left_out
    if report_error is not None:
        out["opening_checkpoint"] = "mismatch"
        out["opening_checkpoint_detail"] = report_error
        return out
    try:
        check_native_checkpoint(document, native)
        out["opening_checkpoint"] = "match"
    except (ValueError, NotImplementedError, KeyError, TypeError,
            IndexError) as exc:
        out["opening_checkpoint"] = "mismatch"
        out["opening_checkpoint_detail"] = f"{type(exc).__name__}: {exc}"[:220]
    return out


# ---------------------------------------------------------------------------
# The engine session and the recorded human line
# ---------------------------------------------------------------------------


class EngineSession:
    """One `sts-sim diff-serve` process.

    `ask` has the production review's contract (`rust_replay.RustReplay.ask`):
    the `ok` payload, or `ValueError("Rust replay refused: ...")`. The shared
    resolver `rust_replay._selection` depends on exactly that, so the census
    passes this object where the review passes its own session.
    """

    def __init__(self, binary: pathlib.Path):
        self.process = subprocess.Popen(
            [str(binary), "diff-serve"], stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, text=True, cwd=str(RUST_DIR))
        greeting = self.process.stdout.readline()
        try:
            protocol = json.loads(greeting).get("protocol")
        except json.JSONDecodeError:
            protocol = None
        if protocol != "diff-serve-v1":
            self.close()
            raise RuntimeError(
                f"sts-sim diff-serve greeted {greeting.strip()[:80]!r}")

    def request(self, payload: Dict[str, Any]) -> Dict[str, Any]:
        self.process.stdin.write(json.dumps(payload) + "\n")
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError("sts-sim diff-serve closed stdout")
        return json.loads(line)

    def load(self, document: Dict[str, Any]) -> Dict[str, Any]:
        return self.request({"cmd": "load", "entry": document})

    def ask(self, payload: Dict[str, Any]) -> Dict[str, Any]:
        response = self.request(payload)
        if "ok" not in response:
            raise ValueError(f"Rust replay refused: {response}")
        return response["ok"]

    def close(self) -> None:
        try:
            self.process.stdin.write(json.dumps({"cmd": "quit"}) + "\n")
            self.process.stdin.flush()
        except (BrokenPipeError, OSError, ValueError):
            pass
        self.process.terminate()
        self.process.wait()


#: Relic pets: player-side creatures a relic summons that the canonical
#: document carries as the relic, not as a creature. v0.111.0 `sts2.dll`
#: (sha256 9cb4f1ad…): `Byrdpip::SummonPet` (`<SummonPet>d__18::MoveNext`
#: RVA 0x3211e4, IL_001d-IL_0023) and `PaelsLegion::SummonPet`
#: (`<SummonPet>d__38::MoveNext` RVA 0x32cc88, IL_0023) both call
#: `PlayerCmd::AddPet<T>(Owner)`, so the creature is the player's
#: pet (`Creature::get_PetOwner`, `Byrdpip::SetupSkins` IL_0015-IL_001a). Each
#: monster model fixes the creature's whole observable state: MinInitialHp =
#: MaxInitialHp = 9999 (`Byrdpip::get_MinInitialHp` RVA 0xb08b8 /
#: `get_MaxInitialHp` 0xb08bf; `PaelsLegion` 0xbb33f / 0xbb346), no health bar
#: (`get_IsHealthBarVisible` ldc.i4.0, RVA 0xb08c6 / 0xbb34d), and a move state
#: machine of the single self-looping `NOTHING_MOVE` (`GenerateMoveStateMachine`
#: RVA 0xb091c / 0xbb3a0).
#: v0.113.0 (sha256 d009478a…) adds Byrdine's `ByrdineMonster`
#: (`Byrdine/<SummonPet>d__18::MoveNext` RVA 0x35f2b4 IL_0023
#: `AddPet<ByrdineMonster>`; MinInitialHp = MaxInitialHp = 9999 at
#: 0xbb478 / 0xbb47f; `GenerateMoveStateMachine` 0xbb558 a single
#: self-looping `NOTHING_MOVE`).
RELIC_PET_MONSTER_IDS = ("BYRDINE_MONSTER", "BYRDPIP", "PAELS_LEGION")
RELIC_PET_HP = 9999

#: The Wuppy relic's pet (v0.113.0, #4181): `Wuppy/<SummonPet>d__30::MoveNext`
#: (RVA 0x373c0c) creates `Monster<Wuppy>` and adds it with
#: `PlayerCmd.AddPet` (IL_01bf). Unlike the relic pets above its HP moves:
#: the canonical document carries it as the player's `wuppy` slot,
#: `[hp, max_hp]` (`boundary.rs` `PlayerSlot::Wuppy`), with the retained
#: corpse at hp 0.
WUPPY_MONSTER_ID = "WUPPY"


def check_native_checkpoint(state: Dict[str, Any],
                            native: Dict[str, Any]) -> None:
    """`rust_replay.check_native_snapshot`, with the player's pets compared too.

    The production check lists every native creature carrying a `monster_id`
    as a monster, and a player-side pet is one. Unmapped, every checkpoint of
    a fight with a pet would read as a monster-roster divergence whatever the
    engine did, so each pet is compared with what the canonical document says
    about it and then removed before the production check runs on the rest:

    * Necrobinder's Osty (`monster_id` `OSTY`, no `player_id`) is the player's
      `ally` slot — `["OSTY", hp, max_hp]` while it lives, absent (null is
      elided) otherwise (`boundary.rs` `PlayerSlot::Ally`, `pet.rs`).
    * A relic pet (`RELIC_PET_MONSTER_IDS`) must still be in the state its
      monster model fixes — 9999/9999 HP and no Block. The document has no
      creature for it to compare against, so that fixed state is the claim.

    A comparison, never a substitution; no other creature is exempted.

    Not compared (#3335): Osty's `block` and `powers`, because the `ally`
    slot carries only `[kind, hp, max_hp]` — Rust's state has no pet Block or
    pet power list to compare them with; and a relic pet's `powers`, which
    the canonical document likewise does not represent.
    """
    creatures = native.get("creatures")
    if not isinstance(creatures, list):
        raise ValueError("native checkpoint creatures are not a list")
    osty = [c for c in creatures if c.get("monster_id") == "OSTY"]
    if len(osty) > 1:
        raise ValueError("native checkpoint carries more than one Osty")
    for pet in osty:
        expected = (["OSTY", pet["current_hp"], pet["max_hp"]]
                    if pet["current_hp"] > 0 else None)
        if state["player"].get("ally") != expected:
            raise ValueError("recorded replay differs from native Osty")
    relic_pets = [c for c in creatures
                  if c.get("monster_id") in RELIC_PET_MONSTER_IDS]
    for pet in relic_pets:
        if (pet["current_hp"], pet["max_hp"], pet["block"]) != (
                RELIC_PET_HP, RELIC_PET_HP, 0):
            raise ValueError(
                f"native relic pet {pet['monster_id']} left its fixed state")
    wuppy = [c for c in creatures if c.get("monster_id") == WUPPY_MONSTER_ID]
    if len(wuppy) > 1:
        raise ValueError("native checkpoint carries more than one Wuppy")
    for pet in wuppy:
        # No pet Block is represented (`pet::Wuppy`), so a native Block
        # would be state the document cannot carry.
        if (state["player"].get("wuppy") != [pet["current_hp"], pet["max_hp"]]
                or pet["block"] != 0):
            raise ValueError("recorded replay differs from native Wuppy")
    pets = osty + relic_pets + wuppy
    if pets:
        native = dict(native, creatures=[
            c for c in creatures if not any(c is pet for pet in pets)])
    rust_replay.check_native_snapshot(state, native)
    check_native_arrows(state, native)


#: `ImpaledPower`'s model id as the checkpoint's `PowerState.id` names it.
IMPALED_POWER_ID = "IMPALED_POWER"


def check_native_arrows(state: Dict[str, Any],
                        native: Dict[str, Any]) -> None:
    """The Fool's arrows and the monsters' `ImpaledPower` rows (#4181).

    Runs after `rust_replay.check_native_snapshot`, so the native and Rust
    living monsters already agree in number and order. Both comparisons read
    Rust's `fool_arrows` player field (`[slots, impaled, shots]`,
    `engine::arrows::ArrowState::to_wire`; null for a player with no arrow
    state). v0.113.0 `sts2.dll` (sha256 `d009478a…`):

    * `arrows` — `NetFullCombatState::FromRun` (RVA 0x12f634) fills
      `PlayerState.arrows` from `PlayerCombatState::get_Arrows` in slot order
      through `ArrowSlotState::From` (v0.114.0 RVA 0x433810: only
      `ArrowSlot::get_Status`, IL_0017) at IL_0426-IL_0452, inside the
      same `CombatManager::get_IsInProgress` gate as the piles
      (IL_0365-IL_036f). `PlayerState::Serialize` (v0.114.0 RVA 0x433834)
      writes the list after `orbs` (IL_00a2-IL_00ab) and before `rngSet`
      (IL_00b0-IL_00b9); `ArrowSlotState::Serialize` (v0.114.0 RVA
      0x4337ef) is only `WriteInt(arrowStatus, 32)` IL_0003-IL_000a (the
      v0.113.x `destroyAfterImpaled` bool is gone). `ArrowStatus` is
      Retrieved 0, Away 1, the values Rust's slot wire carries; the wire's
      second element, the retired destroy flag, is always false and is not
      compared. Rust's null field is the empty
      list (only a Fool holds a base slot; `GainArrowSlot` creates Rust's
      state for anyone else).
    * `impaled` — `FromRun` writes each creature's `Creature::get_Powers` as
      `PowerState{id, amount = PowerModel::get_Amount}` (IL_018e-IL_01cb;
      `PowerState::Serialize` RVA 0x42f471). `ArrowCmd/<ImpaleTarget>d__10`
      (RVA 0x438f70) applies a fresh `ImpaledPower` only when the target
      holds none from that applier (IL_0141-IL_0147), with `Decimal.One`
      (IL_0179) through `PowerCmd.Apply` (IL_01a4); nothing else writes its
      `Amount` (its counter is the `HitCounter` dynamic var, which is only
      `get_DisplayAmount`, RVA 0xad358). So solo, a living monster carries
      exactly one `IMPALED_POWER` row of amount 1 when Rust's ledger has an
      `applied` entry for its uid, and none otherwise. A detached instance
      (`applied` false, the Apply skipped) is on no creature.

    `HitCounter` and each ledger's arrow order are not serialized, so they
    are not compared here.
    """
    players = native.get("players") or []
    if len(players) != 1:
        raise ValueError("native checkpoint requires one player")
    wire = state["player"].get("fool_arrows")
    if wire is None:
        slots, impaled = [], []
    else:
        slots, impaled = wire[0], wire[1]
    native_arrows = players[0].get("arrows")
    if native_arrows is not None:
        expected = [a["arrow_status"] for a in native_arrows]
        actual = [s[0] for s in slots]
        if expected != actual:
            raise ValueError("recorded replay differs from native arrows: "
                             f"native {expected} rust {actual}")
    applied = {entry[0] for entry in impaled if entry[3]}
    native_monsters = [c for c in native["creatures"]
                       if c.get("monster_id") is not None
                       and c["current_hp"] > 0]
    rust_monsters = [m for m in state["monsters"] if m.get("hp", 0) > 0]
    if len(native_monsters) != len(rust_monsters):
        raise ValueError("recorded replay differs from native monsters")
    for creature, monster in zip(native_monsters, rust_monsters):
        expected = [p.get("amount") for p in creature.get("powers") or []
                    if p.get("id") == IMPALED_POWER_ID]
        actual = [1] if monster.get("uid", 0) in applied else []
        if expected != actual:
            raise ValueError(
                "recorded replay differs from native impaled: "
                f"{creature['monster_id']} native {expected} rust {actual}")


def power_mismatch_rows(state: Dict[str, Any],
                        native: Dict[str, Any]) -> List[Dict[str, Any]]:
    """The checkpoint's player-power disagreements as typed rows (#3029).

    `rust_replay.native_player_power_mismatches`, each as
    `{"class", "power", "native", "rust"}`. A checkpoint whose hero power
    list cannot be read is one `malformed_power_list` row, never a skip.
    """
    try:
        return [m.as_row() for m in
                rust_replay.native_player_power_mismatches(state, native)]
    except (ValueError, KeyError, TypeError) as exc:
        return [{"class": "malformed_power_list", "power": None,
                 "native": None, "rust": f"{exc}"[:120]}]


def powers_not_compared(native: Dict[str, Any]) -> List[str]:
    """The checkpoint's hero powers the comparison leaves out, by name (#3764).

    `rust_replay.native_player_powers_not_compared`: powers whose only hook
    runs after the combat, for which Rust carries no state. A checkpoint
    whose power list cannot be read names none here; `power_mismatch_rows`
    already reports it as `malformed_power_list`.
    """
    try:
        return rust_replay.native_player_powers_not_compared(native)
    except (ValueError, KeyError, TypeError, AttributeError):
        return []


class _CensusChecks(rust_replay.NativeChecks):
    """`rust_replay.NativeChecks`, comparing through `check_native_checkpoint`.

    `completed` is the production body with the one call swapped, so the
    checkpoint cursor, the action-identity match and the pending skip stay
    the review's own. Each compared checkpoint's player powers are also
    compared (#3029) and the FIRST disagreeing checkpoint's rows kept in
    `power_mismatch`; that comparison never raises, so it cannot change the
    certification verdict by itself. `not_compared` collects, over EVERY
    compared checkpoint, the powers that comparison leaves out (#3764,
    `powers_not_compared`).
    """

    power_mismatch: Optional[List[Dict[str, Any]]] = None

    def __init__(self, replay):
        super().__init__(replay)
        self.not_compared: set = set()

    def completed(self, state):
        if self.owner is None or state['player'].get('pending'):
            return
        if self.checks:
            if self.cursor >= len(self.checks):
                raise ValueError('recorded completed-action checkpoint missing')
            checkpoint = self.checks[self.cursor]
            if not all(part in checkpoint['context'] for part in self.owner):
                raise ValueError('recorded checkpoint action identity mismatch')
            self.cursor += 1
            if checkpoint.get('full_state'):
                self.not_compared.update(
                    powers_not_compared(checkpoint['full_state']))
                if self.power_mismatch is None:
                    rows = power_mismatch_rows(state, checkpoint['full_state'])
                    if rows:
                        self.power_mismatch = rows
                check_native_checkpoint(state, checkpoint['full_state'])
                self.validated += 1
        self.owner = None


class _RestoringSession:
    """The session `rust_replay._selection` sees, with `load` made exact.

    The shared resolver trial-applies each candidate answer and restores the
    pending state between trials by LOADING its projection. The engine
    refuses to load some suspended states (`player: field "pending" is
    unrepresentable`), which the census would report as a divergence the
    fight does not have. So a load of the current state is answered by
    re-loading the root and re-applying the line so far — the same state,
    rebuilt through the engine's own transitions rather than round-tripped
    through the boundary. Every other request passes through unchanged.
    """

    def __init__(self, session: "EngineSession", root: Dict[str, Any],
                 actions: List[Dict[str, Any]], current: Dict[str, Any]):
        self.session, self.root = session, root
        self.actions, self.current = actions, current

    def restore(self) -> None:
        self.session.ask({"cmd": "load", "entry": self.root})
        for action in self.actions:
            self.session.ask({"cmd": "apply", "action": action})

    def ask(self, payload: Dict[str, Any]) -> Dict[str, Any]:
        if payload.get("cmd") == "load" and payload.get("entry") is self.current:
            self.restore()
            return {"digest": None}
        return self.session.ask(payload)


def _multi_card_selection(session: _RestoringSession, before: Dict[str, Any],
                          uids: List[int]) -> Dict[str, Any]:
    """A recorded PlayerChoice naming MORE than one physical card.

    The production resolver takes one card (`rust_replay._selection`). The
    same rule, for k cards: the unique legal `select` whose answer the
    engine itself describes (`describe_selection`, `engine::
    selected_card_uids`) as exactly the recorded uids, in the recorded order.

    The engine applies that rule in-process (`resolve_selection`,
    `engine::recorded_selection_answer`, #3125): an ordered pick surface
    such as Gambling Chip's (326 answers for a 5-card hand) or a 3-of-8
    frame pick (336) is far past any per-answer wire budget. It also names
    Ashwater's and Gambler's Brew's ordered answers, which `legal` does not
    offer (#2524). A null answer is no match; two matches refuse in Rust.
    """
    resolved = session.ask({"cmd": "resolve_selection", "uids": uids})
    if resolved.get("action") is None:
        raise ValueError("recorded selection has no unique supported Rust answer")
    return resolved["action"]


def _offered_answer_refusal(session: _RestoringSession) -> str:
    """Why the engine will not apply a selection answer it offers, or "".

    A recorded choice with no Rust answer usually means the resolver could
    not name it. It can also mean the engine refuses the very answers
    `legal` offers (a continuation it cannot resume, a transform it does not
    carry): `engine::recorded_selection_answer` skips an answer the engine
    will not apply, so the resolver is left with none (#3756). That is an
    engine capability, not an unread choice, and the census says which.

    One probe, on the state the choice was recorded in: the first `select`
    the engine offers. A refusal returns the engine's own detail; an answer
    that applies, or no offered answer at all, returns "". The line has
    already diverged, so the probe's effect on the session is never read.
    """
    try:
        session.restore()
        offered = [wire for wire in session.session.ask({"cmd": "legal"})["actions"]
                   if wire.get("kind") == "select"]
        if not offered:
            return ""
        response = session.session.request({"cmd": "apply",
                                            "action": offered[0]})
    except (RuntimeError, BrokenPipeError):
        raise  # the engine process died: the census names that itself
    except Exception:  # noqa: BLE001 - a diagnostic never changes a verdict
        return ""
    refusal = response.get("refusal") if isinstance(response, dict) else None
    if not isinstance(refusal, dict):
        return ""
    return str(refusal.get("detail") or refusal.get("kind") or "")


class LineDiverged(Exception):
    """One recorded input has no exact Rust counterpart.

    `check` is the stable class the census tallies (`diverged:<check>`);
    `detail` is verbatim for the row. `step` counts the actions applied
    before the divergence.

    `checkpoint_mismatch` is the first native completed-action checkpoint
    the line disagreed with BEFORE it diverged (`{"step", "detail"}`, or
    None), and `native_checkpoints` how many agreed before that. A line can
    be wrong against the game several inputs before an input stops
    resolving (#3025); the divergence must not hide that earlier answer.
    `power_mismatch` is the first checkpoint whose player powers disagreed
    (`{"step", "mismatches"}`, #3029), carried the same way, and
    `powers_not_compared` the powers the comparison left out at any
    checkpoint before the divergence (#3764).
    """

    def __init__(self, step: int, turn: Optional[int], check: str,
                 detail: str,
                 checkpoint_mismatch: Optional[Dict[str, Any]] = None,
                 native_checkpoints: int = 0,
                 power_mismatch: Optional[Dict[str, Any]] = None,
                 powers_not_compared: Tuple[str, ...] = ()):
        super().__init__(detail)
        self.power_mismatch = power_mismatch
        self.powers_not_compared = sorted(powers_not_compared)
        self.step = step
        self.turn = turn
        self.check = check
        self.detail = detail
        self.checkpoint_mismatch = checkpoint_mismatch
        self.native_checkpoints = native_checkpoints


class CaptureTruncated(LineDiverged):
    """The capture stops while the combat it records is still live (#3277).

    An uploaded capture can be a snapshot of `latest.mcr` taken mid-fight.
    Rust applied every recorded input, agreed with every completed-action
    checkpoint, and the capture's own evidence says the fight had not ended
    where the file does (`_capture_ends_mid_combat`), so the missing end is
    the capture's, not the engine's. A LineDiverged subclass so every
    caller that only knows divergences still stops; the census names it
    `human = truncated`, never certified. `shape` names which evidence. A
    line that stops after an end turn is truncated on the same terms when
    the capture's final turn-start checksum agrees with Rust
    (`_final_player_turn_start`, #3764).
    """

    shape: Optional[str] = None


#: The two truncation shapes `_capture_ends_mid_combat` names, and the one
#: `_final_player_turn_start` finds (#3764).
TRUNCATED_AFTER_COMPLETED_ACTION = "after_completed_action"
TRUNCATED_INSIDE_PLAYER_DECISION = "inside_player_decision"
TRUNCATED_AT_PLAYER_TURN_START = "at_player_turn_start"
#: #3820: the capture stops because the player abandoned the run inside this
#: fight (`_run_abandoned_mid_combat`). Unlike the three above it rests on a
#: fact the capture does not hold, the `.run`'s `was_abandoned`, so it is its
#: own excluded reason (`UNUSABLE_RUN_ABANDONED`), not `capture_truncated`.
TRUNCATED_RUN_ABANDONED = "run_abandoned"

#: The checksum `CombatManager/<StartTurn>d__100::MoveNext` (v0.111.0 RVA
#: `0x3f781c`) writes on the player side at IL_096f-0975: after
#: `SetupPlayerTurn` (the hand draw, IL_06b9), `Hook::AfterSideTurnStart`
#: (IL_07bf) and `OrbQueue::AfterTurnStart` (IL_08b5), and BEFORE
#: `RunAutoPrePlayPhase` (IL_0b1e).
PLAYER_TURN_START_CONTEXT = "After player turn start"


def _native_combat_live(checkpoint: Dict[str, Any]) -> bool:
    """A living player and a living enemy in one native checkpoint.

    Pets (Osty, relic pets) are the player's, not enemies.
    """
    creatures = (checkpoint.get("full_state") or {}).get("creatures")
    if not isinstance(creatures, list):
        return False
    pets = ("OSTY", WUPPY_MONSTER_ID) + RELIC_PET_MONSTER_IDS
    players = [c for c in creatures if c.get("player_id") is not None
               and c.get("monster_id") is None]
    enemies = [c for c in creatures if c.get("monster_id")
               and c.get("player_id") is None
               and c.get("monster_id") not in pets]
    return (bool(players) and all(c.get("current_hp", 0) > 0 for c in players)
            and any(c.get("current_hp", 0) > 0 for c in enemies))


def _card_is_unplayable(before: Dict[str, Any], legal: List[Dict[str, Any]],
                        uid: Any) -> bool:
    """Whether `legal` offers no play at all of the Hand card `uid`, nor of a
    Hand card identical to it apart from its uid (#3936).

    `CardModel::CanPlay` is a property of the card and the player, never of
    a target or a selection, so a card the game cancels for it is one Rust
    offers in no form: not plain, not with any target, not with any
    selection. A card Rust does offer in some form is playable there, and a
    recorded play of it that Rust does not offer is a divergence.
    """
    hand = {c["uid"]: {k: v for k, v in c.items() if k != "uid"}
            for c in before["piles"].get("hand", [])}
    if uid not in hand:
        return False
    return not any(
        offered.get("kind") == "play" and offered.get("uid") in hand
        and hand[offered["uid"]] == hand[uid]
        for offered in legal)


def _play_cancelled_by_the_game(checks: Any, before: Dict[str, Any]) -> bool:
    """Whether a recorded play the engine does not offer is one the game
    cancelled, by the capture's own evidence (#3936).

    `PlayCardAction/<ExecuteAction>d__25::MoveNext` (v0.111.0 RVA 0x3d5458)
    re-tests the card when the queued action runs: `CardModel::CanPlay` at
    IL_018d and `IsValidTarget` at IL_01a0, and on either failure
    `GameAction::Cancel` (IL_01a8) and `leave`. A player who queues a card
    behind the one that spends their last Energy records exactly that: the
    input is in the capture, the action runs, and nothing happens. The game
    still writes the action's completed checkpoint.

    The caller asks this only for a card Rust offers in no form
    (`_card_is_unplayable`), the `CanPlay` case. A play cancelled because its
    target became invalid (IL_01a0) is not witnessed and stays `not_legal`.

    So the play is cancelled, not a divergence, exactly when that checkpoint
    is the next one, is this play's own (`checks.owner`, set by `start`),
    carries a full state, and that state is the engine's state BEFORE the
    play, by the same comparison every other checkpoint gets. The checkpoint
    is then consumed as validated. Without checksums, with another action's
    checkpoint next, or with any difference, this answers False and the
    caller reports the divergence it always did: an engine that wrongly
    refuses a play the game made would differ from the game's post-play
    state here.
    """
    if checks is None or getattr(checks, "owner", None) is None:
        return False
    recorded = getattr(checks, "checks", None) or []
    cursor = getattr(checks, "cursor", 0)
    if before["player"].get("pending") or cursor >= len(recorded):
        return False
    checkpoint = recorded[cursor]
    if not all(part in checkpoint.get("context", "") for part in checks.owner) \
            or not checkpoint.get("full_state"):
        return False
    try:
        check_native_checkpoint(before, checkpoint["full_state"])
    except _CHECKPOINT_ERRORS:
        return False
    checks.completed(before)
    return True


def _inputs_cancelled_at_combat_end(replay: Dict[str, Any], checks: Any,
                                    state: Dict[str, Any]) -> bool:
    """Whether recorded inputs after Rust's won combat were never executed.

    The replay writer records a player action when it is ENQUEUED, and a
    player can queue plays faster than they resolve. When the fight ends,
    v0.111.0 `ActionQueueSet::CombatEnded` (RVA 0x10f600) walks every queue
    and, for each combat action that is not already executing, calls
    `GameAction.Cancel` and removes it (IL_0045-IL_00b3;
    `ActionQueueSynchronizer::SetCombatState` is its caller). Those inputs
    stay in the capture's event list with no completed-action checksum.

    So trailing inputs are cancelled queue entries, not a divergence, when
    the capture itself proves all three (#3756):

    * every recorded completed-action checkpoint has already been matched
      to a Rust action and compared, with none failing (`checks` is still
      live, its cursor is at the end and no action is open);
    * the capture's own final checksum shows a living player and no living
      enemy, so the game's combat was over too; and
    * Rust's combat is over and won.

    A capture without completed-action checksums proves nothing here and
    keeps `premature_combat_end`, as does any earlier checkpoint mismatch.
    """
    if checks is None or not getattr(checks, "checks", None) \
            or checks.cursor != len(checks.checks) \
            or checks.owner is not None:
        return False
    if not _terminal(state)["won"]:
        return False
    checksums = replay.get("checksums") or []
    creatures = ((checksums[-1] if checksums else {}).get("full_state")
                 or {}).get("creatures")
    if not isinstance(creatures, list):
        return False
    pets = ("OSTY", WUPPY_MONSTER_ID) + RELIC_PET_MONSTER_IDS
    players = [c for c in creatures if c.get("player_id") is not None
               and c.get("monster_id") is None]
    enemies = [c for c in creatures if c.get("monster_id")
               and c.get("player_id") is None
               and c.get("monster_id") not in pets]
    return (bool(players) and all(c.get("current_hp", 0) > 0 for c in players)
            and not any(c.get("current_hp", 0) > 0 for c in enemies))


def _sole_offered_selection(before: Dict[str, Any], legal: List[Dict[str, Any]],
                            wire: Dict[str, Any]) -> Optional[Dict[str, Any]]:
    """The one selecting play `legal` offers for a recorded choiceless play.

    A card whose body selects from Hand opens no choice when the candidates
    do not exceed its minimum: `CardSelectCmd/<FromHand>d__28` (RVA
    0x3e7568) returns the candidate list itself (IL_0152-IL_018d; the engine
    cites the same lines at `engine/play.rs`'s `auto_resolved`). Burning Pact
    with one other card in Hand is the corpus case: the capture has the play
    and its ResumeAction and no PlayerChoice. Rust's `legal` still spells
    that play with its single possible `selection`.

    Returns the recorded wire with that selection when exactly one offered
    play matches it apart from the selection and the selected card is the
    only Hand card of its payload; None otherwise, which stays `not_legal`
    (#3756). The rule itself is `rust_replay.sole_offered_selection`, shared
    with the production review, and `recorded::sole_offered_selection` is
    its Rust port: the three resolvers must agree on it.
    """
    return rust_replay.sole_offered_selection(before, legal, wire)


def _capture_ends_mid_combat(replay: Dict[str, Any], checks: Any,
                             state: Dict[str, Any],
                             final_compare_is_last_input: bool
                             ) -> Optional[str]:
    """Which truncation shape the capture shows, or None when it shows none.

    Called only when the inputs ran out with Rust's combat live, and `checks`
    (the line's `NativeChecks`) is intact: no checkpoint disagreed. Both
    shapes need every completed-action checkpoint consumed and the
    capture's FINAL checksum, of any context, to show a living player and a
    living enemy. Then exactly one of:

    * `after_completed_action`: that final checksum IS the last
      completed-action checkpoint (`finished action execution`, nothing
      after it), and it was compared, and agreed, against Rust's state after
      the LAST applied input (`final_compare_is_last_input`: no end turn and
      no staged Void Form/AutoPost state after it). Natively the game was
      waiting on the next player input, which the file does not carry.
    * `inside_player_decision`: the last recorded input is a card play or
      potion that Rust leaves `pending` a player choice, and its own
      completed-action checkpoint is absent. The play itself shows natively
      that the combat was live when it was made, and the absent checkpoint
      shows the file stops before the action finished. Rust has not claimed
      the combat went on past it either. If the game had finished the action
      without a choice, its checkpoint would be in the file, left
      unconsumed, and this shape would not apply.

    Anything else is not claimed here: a final checkpoint that shows every
    enemy or the player dead, a turn-boundary record after the last compared
    checkpoint, or a last input that is an end turn. A line that stops after
    an end turn is `_final_player_turn_start`'s to read; the rest stay
    `combat_not_complete`.
    """
    checksums = replay.get("checksums") or []
    recorded = getattr(checks, "checks", None) or []
    if not checksums or getattr(checks, "cursor", None) != len(recorded) \
            or not _native_combat_live(checksums[-1]):
        return None
    last = checksums[-1]
    if recorded and last is recorded[-1] and final_compare_is_last_input \
            and str(last.get("context", "")).startswith(
                "finished action execution "):
        return TRUNCATED_AFTER_COMPLETED_ACTION
    owner = getattr(checks, "owner", None) or ()
    if state["player"].get("pending") and owner and owner[0] in (
            "PlayCardAction card:", "UsePotionAction "):
        return TRUNCATED_INSIDE_PLAYER_DECISION
    return None


def _final_player_turn_start(replay: Dict[str, Any], checks: Any,
                             actions: List[Dict[str, Any]]
                             ) -> Optional[Dict[str, Any]]:
    """The capture's final checksum, when the line stops at a player turn start.

    The third truncation shape (#3764): the recorded line ends with an end
    turn, and the capture's last checksum is the NEXT player turn's start
    (`PLAYER_TURN_START_CONTEXT`). Returned only when `checks` is intact with
    every completed-action checkpoint consumed, the last applied input is
    the end turn, and that final checksum carries a full state. The caller
    compares it with Rust's state after that end turn, the same comparison a
    completed-action checkpoint gets: one Rust `end` runs through the enemy
    turn to exactly this boundary whenever turn start's AutoPre phase, which
    follows the checksum natively, does nothing. Only agreement there, on a
    living player and a living enemy, is `at_player_turn_start`.

    A capture whose last checksum is `After enemy turn start` is NOT claimed,
    though it stops at a turn boundary too. That is also exactly how a
    capture of a LOST fight ends (the player dies inside the enemy turn, and
    no `After enemy turn end` is written), with the player still alive in
    the checksum. When Rust's player survives that enemy turn, the capture
    alone cannot tell a file cut short from a death Rust failed to
    reproduce, so the row stays `combat_not_complete`.
    """
    checksums = replay.get("checksums") or []
    recorded = getattr(checks, "checks", None) or []
    if not checksums or not actions or actions[-1].get("kind") != "end" \
            or getattr(checks, "cursor", None) != len(recorded):
        return None
    last = checksums[-1]
    if last.get("context") != PLAYER_TURN_START_CONTEXT \
            or not isinstance(last.get("full_state"), dict):
        return None
    return last


def _native_enemies(full_state: Dict[str, Any]) -> List[Dict[str, Any]]:
    """The living enemies one native checkpoint lists (pets are the player's)."""
    pets = ("OSTY", WUPPY_MONSTER_ID) + RELIC_PET_MONSTER_IDS
    return [c for c in full_state.get("creatures") or []
            if c.get("monster_id") and c.get("player_id") is None
            and c.get("monster_id") not in pets
            and c.get("current_hp", 0) > 0]


def _run_abandoned_mid_combat(replay: Dict[str, Any], checks: Any,
                              state: Dict[str, Any],
                              turn_start: Optional[Dict[str, Any]],
                              turn_start_agreed: bool) -> bool:
    """Whether a line that ran out is explained by the run's abandonment.

    Called only for a fight whose `.run` says the player abandoned the run
    at its node (`upload_run_abandoned`, carried by the `_upload_` sidecar),
    when the recorded inputs ran out with Rust's combat live and none of the
    capture-only truncation shapes applied. Abandoning ends the combat with
    no recorded input: v0.111.0 `RunManager/<AbandonInternal>d__216::MoveNext`
    (RVA 0x30b4c0) sets `IsAbandoned` (IL_0066-0067) and awaits
    `GuaranteeKillAllPlayers` (IL_006d), so the capture stops wherever the
    player was, with no combat end for any engine to reproduce.

    The `.run` flag alone is not enough. The capture must still show:

    * every completed-action checkpoint it holds matched to a Rust action
      and compared, with none failing (`checks` live, its cursor at the end);
    * a living enemy in its final checksum, so the game's combat was not won
      there (a fight won and then abandoned at the rewards is a complete
      capture, and Rust still fighting it is a defect); and
    * nothing after the last compared checkpoint that Rust contradicts. When
      the final checksum is the next player turn's start (`turn_start`) and
      the player lives in it, it is a full checkpoint and must have agreed
      (`turn_start_agreed`; with a living enemy that is already
      `at_player_turn_start`, so this function then answers False either
      way). When the player is at 0 HP in it, the abandon's kill landed
      first (the hand draw it interrupted is partial), and only the enemy
      side can be compared: the living enemies' kind, HP, max HP and Block
      must equal Rust's, in order.

    What stays unchecked is what no capture of an abandoned fight carries:
    the enemy turn after the last end turn, when the file stops inside it.
    """
    recorded = getattr(checks, "checks", None) or []
    checksums = replay.get("checksums") or []
    if checks is None or not recorded or checks.cursor != len(recorded) \
            or not checksums:
        return False
    final = checksums[-1].get("full_state")
    if not isinstance(final, dict) or not _native_enemies(final):
        return False
    if turn_start is None:
        return True
    players = [c for c in final.get("creatures") or []
               if c.get("player_id") is not None
               and c.get("monster_id") is None]
    if not players or any(c.get("current_hp", 0) > 0 for c in players):
        return turn_start_agreed
    native = [(rust_replay._NATIVE_MONSTER_KIND.get(c["monster_id"],
                                                    c["monster_id"]),
               c.get("current_hp"), c.get("max_hp"), c.get("block"))
              for c in _native_enemies(final)]
    rust = [(m["kind"], m.get("hp", 0), m.get("max_hp", 0), m.get("block", 0))
            for m in state["monsters"] if m.get("hp", 0) > 0]
    return native == rust


#: The recorded inputs a line consists of. After the engine reports combat
#: over, any of these still in the log is a premature end; everything else
#: (hooks, resumes, the enemy-turn ready marker) carries no player decision.
_RECORDED_INPUTS = frozenset({
    "NetPlayCardAction",
    "NetUsePotionAction",
    "NetDiscardPotionGameAction",
    "NetEndPlayerTurnAction",
})
_NO_DECISION_EVENTS = frozenset({"HookAction", "ResumeAction"})
#: What a native checkpoint comparison raises; recorded, never re-raised.
_CHECKPOINT_ERRORS = (ValueError, NotImplementedError, KeyError, TypeError,
                      IndexError)
RECORDED_INPUT_BUDGET = 2000


_WIRE_KEY_ORDER = ("kind", "uid", "slot", "target", "selection", "answer",
                   "index", "card", "choice")


def _wire_in_fixture_order(wire: Dict[str, Any]) -> Dict[str, Any]:
    """The same wire action with its keys in the fixture tree's order.

    Equal as a value either way; the order only keeps a re-seeded
    `human_line.json` byte-stable (`kind` first, as the stable v1 wire has
    always been written there) whichever resolver produced the wire.
    """
    def ordered(value: Dict[str, Any]) -> Dict[str, Any]:
        rank = {key: index for index, key in enumerate(_WIRE_KEY_ORDER)}
        return {key: (ordered(value[key]) if isinstance(value[key], dict)
                      else value[key])
                for key in sorted(value, key=lambda k: (rank.get(k, 99), k))}
    return ordered(wire)


def _turn(state: Dict[str, Any]) -> int:
    return state["player"].get("turn", 1)


def _terminal(state: Dict[str, Any]) -> Dict[str, Any]:
    """The line's end state, in the fixture's `terminal` shape."""
    player = state["player"]
    hp = player.get("hp", 0)
    over = bool(player.get("over"))
    return {"hp": hp, "turn": _turn(state), "over": over,
            "won": bool(over and hp > 0)}


def _same_card(card: Dict[str, Any], recorded) -> bool:
    """Whether a root card IS the recorded deck card, by identity.

    The id must agree. The upgrade may only have grown: an opening that
    upgrades cards (a combat-start upgrade of the dealt hand) changes the
    payload, never the physical card, and the native checkpoints compare the
    live upgrade levels pile by pile afterwards.

    Deliberately id/upgrade only, never enchantment: a root's own card does
    not carry every enchantment the capture's deck records (v0.111.0's
    canonical entry drops CLONE — a purely cosmetic "this is a duplicate"
    marker with no gameplay hook — while the capture still reports it, #3329
    census run on seed 7U6NANVCTHUE nodes 29/32/34). Requiring exact
    enchantment agreement here would refuse every one of those otherwise
    unambiguous MIND_BLAST+CLONE cards. `_dealt_uids` instead calls
    `_same_enchantment` itself, and only as a tiebreaker once id/upgrade
    alone already leaves more than one candidate.
    """
    if card.get("vanished"):
        return True
    return (card["id"] == recorded[0]
            and card.get("upgrade", 0) >= (recorded[1] or 0))


def _same_enchantment(card: Dict[str, Any], recorded_enchantment) -> bool:
    """Whether a root card's own enchantment matches the recorded one.

    `recorded_enchantment` is `(id, level)` or `None`, the third element
    `_first_cycle_instances` reports per recorded deck row. Used ONLY to
    break an id/upgrade tie in `_dealt_uids` (#3329): a Royally Approved copy
    of a card is a physically distinct card from a plain copy of the same id
    at the same upgrade (Queen fight f5549cb3085a3c2b's `BATTLE_TRANCE+0` is
    the next card in both the Innate queue's enchanted copy and the plain
    queue — id/upgrade alone ties them, and `_same_card` deliberately never
    resolves this, since not every root-modeled tie's enchantment survives
    to the wire; see `_same_card`'s docstring). Restricting this comparison
    to a tiebreaker, rather than folding it into every candidate's identity
    check, is what keeps CLONE-enchanted (root-silent) decks unaffected: an
    unambiguous id/upgrade match never reaches this function at all.
    """
    card_enchantment = card.get("enchantment")
    if recorded_enchantment is None:
        return not card_enchantment
    return (bool(card_enchantment)
            and tuple(card_enchantment) == tuple(recorded_enchantment))


def _dealt_uids(root: Dict[str, Any], instances: list) -> List[int]:
    """The uid of each recorded instance, undoing SetupPlayerTurn's rewrite.

    Rust numbers the dealt deck in its post-opening pile order (Hand, then
    Draw), and SetupPlayerTurn has already moved every IMBUED card to the
    Draw BOTTOM and every remaining Innate card to the FRONT, in reversed
    relative order. The capture's first cycle is the RAW shuffle order, so
    the two only line up position by position when no card moved (#2552).

    This is the frozen Python `mcr_replay._deal_uid_map` inversion restated
    over the canonical document: `player.innate_min_draw` is exactly the
    number of cards pulled to the front, so `dealt[:innate_min_draw]`
    reversed is those cards in their original relative order, and the IMBUED
    tail is read from each card's `enchantment`. Cards the opening created
    are left out before the split: they are not in the shuffled deck the
    capture records, and `innate_min_draw` does not count them (#3764). The
    three subsequences each
    keep their original relative order, so walking the recorded cycle
    against their heads reconstructs the raw order — exactly, because the
    walk must be the ONLY complete reading of the cycle (`_interleavings`):
    a head offered by two queues is decided by which choice completes, and
    refused when both do.
    """
    dealt = list(root["piles"].get("hand", [])) + list(
        root["piles"].get("draw", []))
    # Turn one's AutoPre phase auto-plays an IMBUED deck card out of the Draw
    # BOTTOM, where the rewrite put it (#3381,
    # `engine::play::autoplay_imbued_turn_one`), so the root holds it in its
    # result pile. Put it back at the end of the Draw, in uid order, to
    # rebuild the post-rewrite layout the inversion below undoes.
    dealt += sorted(
        (c for name, pile in root["piles"].items()
         if name not in ("hand", "draw") for c in pile
         if c.get("enchantment") and c["enchantment"][0] == "IMBUED"
         and c["uid"] < len(instances)),
        key=lambda c: c["uid"])
    innate = root["player"].get("innate_min_draw", 0)
    if type(innate) is not int or not 0 <= innate <= len(dealt):
        raise ValueError("Rust root innate_min_draw is out of range")
    # A card the opening CREATED (Gremlin Horn's Dazed, Orange Dough, Bag of
    # Preparation's draws of a generated card...) is not in the capture's
    # first cycle, which is the shuffled deck only. Created cards take uids
    # after the deck from the shared allocator, so the deck is exactly the
    # dealt cards below `len(instances)`; the created ones are matched later
    # by that allocator (#3089). They are dropped before the front/tail
    # split (#3764, below), which keeps the deck cards' relative order.
    deck_size = len(instances)
    if "RELIC.WHISPERING_EARRING" in (root["player"].get("relics_entering") or ()) or any(
        c.get("id") in ("CASCADE", "HAVOC") and c.get("enchantment") and c["enchantment"][0] == "IMBUED"
        for name, pile in root["piles"].items()
        if name not in ("hand", "draw")
        for c in pile
    ):
        # Whispering Earring's turn-one AutoPre loop (#3414,
        # `engine::turn::whispering_earring_loop_is_ahead`) AutoPlays live
        # Hand cards after the deal, so deck cards leave `hand ++ draw` for
        # their result piles, and a played Power leaves every pile. The deck
        # was numbered in the post-rewrite layout, so the deck cards in uid
        # order ARE that layout (the Jeweled Mask reading below). A uid in no
        # pile is a vanished Power: it holds its place as a placeholder that
        # `_same_card` matches to whatever the cycle records there. Every
        # other position still matches exactly, the cycle is the whole deck,
        # and `_interleavings` still refuses a second reading, so the
        # placeholder's identity is forced; the native checkpoints compare
        # the loop's effects afterwards.
        present = {c["uid"]: c for pile in root["piles"].values() for c in pile
                   if c["uid"] < deck_size}
        dealt = [present.get(uid, {"uid": uid, "id": None, "vanished": True})
                 for uid in range(deck_size)]
    elif {"RELIC.JEWELED_MASK", "RELIC.POWER_CELL"} & set(
            root["player"].get("relics_entering") or ()) \
            or (root["player"].get("pending") or [None, None])[:2] in (
                ["generation_relic_select", "KNOWLEDGE_DEMON_DOMINION"],
                ["generation_relic_select", "TOOLBOX"]):
        # #4285: a root parked on the Dread run's Knowledge Demon Dominion
        # choice sits ahead of SetupPlayerTurn's turn-one fixup
        # (`KnowledgeDemonDominion/<BeforeHandDraw>d__2`, v0.113.1 RVA
        # 0x3cf3ac, awaited at `<SetupPlayerTurn>d__104` 0x452684 IL_0177;
        # the fixup is IL_0285-IL_0360), so its Draw pile is still shuffled.
        # The deck was numbered in the fixed layout, so uid order is that
        # layout here too. Toolbox's turn-one choice
        # (`Toolbox/<BeforeHandDraw>d__4`, v0.113.1 RVA 0x372220, IL_00c1)
        # parks at the same await (#4293).
        # Jeweled Mask's turn-1 BeforeHandDraw (`JeweledMask/<BeforeHandDraw>
        # d__2::MoveNext`, v0.111.0 RVA 0x3272f4) moves one deck Power from
        # mid-Draw to the Hand AFTER the deck was numbered, and the moved card
        # keeps its uid (#3170). So the deck cards in uid order are the layout
        # before the lift, which is the layout the Innate/IMBUED inversion
        # below undoes. Power Cell's turn-1 BeforeSideTurnStart
        # (`PowerCell/<BeforeSideTurnStart>d__4::MoveNext`, RVA 0x32e780) is
        # the same shape with up to two zero-cost deck cards, lifted to the
        # Hand before the deal with their uids kept (#3767). Only these two
        # relics take the reorder; every other root keeps the layout exactly
        # as Rust laid it out.
        dealt = sorted((c for c in dealt if c["uid"] < deck_size),
                       key=lambda c: c["uid"])
    else:
        # #3764: drop the opening-created cards BEFORE the split.
        # `innate_min_draw` counts the DECK's Innate cards
        # (`entry::opening` writes it from the pile fixup's second group),
        # so the front is the first `innate` deck cards of `hand ++ draw`. A
        # created card ahead of them (Radiant Pearl's Luminesce, added to
        # the Hand before the turn-one draw: Hand index 0) is not one of
        # them; sliced with them it pushed the last Innate card into the
        # tail and no reading completed.
        dealt = [c for c in dealt if c["uid"] < deck_size]
        if innate > len(dealt):
            raise ValueError("Rust root innate_min_draw is out of range")
    front = list(reversed(dealt[:innate]))
    tail = dealt[innate:]
    if sorted(c["uid"] for c in front + tail) != list(range(deck_size)):
        raise ValueError("recorded deck size differs from the Rust deal")
    queues = [front]
    imbued = [bool(c.get("enchantment")) and c["enchantment"][0] == "IMBUED"
              for c in tail]
    queues.append([c for c, flag in zip(tail, imbued) if not flag])
    if any(imbued):
        queues.append([c for c, flag in zip(tail, imbued) if flag])
    solutions = _interleavings(queues, instances)
    if len(solutions) != 1:
        raise ValueError("recorded initial physical card identities differ")
    return solutions[0]


#: Search nodes `_interleavings` may visit before it refuses a deal.
DEAL_SEARCH_BUDGET = 100_000


def _interleavings(queues: List[List[Dict[str, Any]]],
                   instances: list) -> List[List[int]]:
    """Every way (at most two) to read `instances` off the queue heads.

    Each recorded card must be the head of some queue (`_same_card`). When a
    card could be the head of two queues, this function first narrows by
    enchantment (#3329, below). If more than one head is still left, it tries
    each one. A tie is often settled a few cards later, when only one choice
    can read the whole cycle. For example, an Innate BIG_BANG+1 was upgraded
    from +0 at the opening, so it heads the Innate queue and matches a
    recorded +0 as well as the plain queue's +0 does. Only the choice that
    puts the plain +0 first reads the rest of the cycle (UE7YGG9XC3ZB node 29,
    #3152).

    Search is exhaustive. It stops once it has found a second complete
    reading, and the caller refuses unless there is exactly one. So a deal
    with one reading gets the uids a greedy walk would give, and a deal with
    two genuine readings still refuses. Going over `DEAL_SEARCH_BUDGET`
    also refuses.
    """
    solutions: List[List[int]] = []
    heads = [0] * len(queues)
    uids: List[int] = []
    visited = 0

    def walk(index: int) -> None:
        nonlocal visited
        visited += 1
        if visited > DEAL_SEARCH_BUDGET:
            raise ValueError("recorded initial physical card identities differ")
        if index == len(instances):
            solutions.append(list(uids))
            return
        recorded = instances[index]
        matched = [q for q, queue in enumerate(queues)
                   if heads[q] < len(queue)
                   and _same_card(queue[heads[q]], recorded)]
        if len(matched) > 1 and len(recorded) > 2:
            # An id/upgrade tie across queue heads (#3329): narrow by each
            # candidate's own enchantment, but only commit if that leaves
            # exactly one — a genuine physical tie (both candidates share
            # the same enchantment too) is left for the search, which
            # refuses it when both readings complete.
            narrowed = [q for q in matched
                        if _same_enchantment(queues[q][heads[q]], recorded[2])]
            if len(narrowed) == 1:
                matched = narrowed
        for q in matched:
            uids.append(queues[q][heads[q]]["uid"])
            heads[q] += 1
            walk(index + 1)
            heads[q] -= 1
            uids.pop()
            if len(solutions) > 1:
                return

    walk(0)
    return solutions


def _first_cycle_instances(replay: Dict[str, Any],
                           root: Optional[Dict[str, Any]] = None
                           ) -> List[Tuple[Any, ...]]:
    """`mcr_native.first_cycle_from_replay`, extended with each card's own
    enchantment identity: `(id, upgrade, enchantment)` per recorded deck row,
    in first-cycle order.

    `mcr_native.first_cycle_from_replay` (shared with the production replay,
    `rust_replay.py`) reports only `(id, upgrade)`; the third element here is
    local to this harness (#3329) rather than a change to that shared
    function's return shape, which other consumers key on positionally.
    `enchantment` is `(id, level)` from the capture's own `card.enchantment`
    (`mcr_parser.McrDecoder.enchantment`), or `None` when the row carries
    none — the same identity `_same_card` now compares.

    The rows index the deck the combat was built from, which is the
    capture's deck after the one room-entry change it predates
    (`mcr_native.combat_deck`, #3791: a Dowsing that became an Abundance
    on entering this room, read off `root`).
    """
    player = mcr_native.require_single_player(replay["run"], "MCR replay")
    deck = mcr_native.combat_deck(player["deck"], root)
    rows = mcr_native.first_cycle_rows_from_replay(replay)

    def enchantment(card: Dict[str, Any]) -> Optional[Tuple[str, int]]:
        found = card.get("enchantment")
        return (found["id"], found.get("level", 0)) if found else None

    return [(deck[row]["id"].removeprefix("CARD."),
             deck[row].get("upgrade_level")
             or deck[row].get("current_upgrade_level") or 0,
             enchantment(deck[row]))
            for row in rows]


def _opening_created_uids_are_exact(root: Dict[str, Any],
                                    deck_size: int) -> bool:
    """Whether a Thieving Hopper root's uids past the deck are exactly the
    cards its opening created.

    The Hopper form numbers the deck by master-deck row, `0..deck_size`
    (#2805). A card created during the opening (Vexing Puzzlebox's card,
    Y3NULJSNND7N node 21) takes the next allocator uid after the deck, the
    same numbering the capture gives it. So `next_card_uid` is `deck_size`
    plus the number of cards created. Every uid from `deck_size` up to
    `next_card_uid` must be held by exactly one root card, and no card may
    hold a uid outside the deck and that range. With nothing created, this
    is the old `next_card_uid == deck_size` check.
    """
    next_uid = root["player"].get("next_card_uid")
    if type(next_uid) is not int or next_uid < deck_size:
        return False
    created = sorted(c["uid"] for pile in root["piles"].values()
                     for c in pile if c["uid"] >= deck_size)
    return created == list(range(deck_size, next_uid))


def _deal_uid_map(root: Dict[str, Any], replay: Dict[str, Any]):
    """`combat_card_index -> physical uid`, authenticated against the deal.

    The capture's own first cycle (`_first_cycle_instances`) must name the
    card the Rust root holds at every deck uid before a uid is trusted — the
    production review's rule (`rust_replay.recorded_witness`), including its
    Thieving Hopper form where deck uids are master-deck rows (#2805), and
    extended by `_dealt_uids` to the Innate/IMBUED pile rewrite the
    production rule refuses.  Cards created in combat share the allocator
    after the deck either way.
    """
    instances = _first_cycle_instances(replay, root)
    cards = {c["uid"]: c for pile in root["piles"].values() for c in pile}
    if "hopper_master_deck" in root["player"]:
        rows = mcr_native.first_cycle_rows_from_replay(replay)
        master = root["player"]["hopper_master_deck"]
        if (sorted(row for row, _ in master) != list(range(len(rows)))
                or not _opening_created_uids_are_exact(root, len(rows))):
            raise ValueError(
                "recorded master-deck rows differ from the Rust root")
        for index, card in enumerate(instances):
            if rows[index] not in cards \
                    or not _same_card(cards[rows[index]], card):
                raise ValueError(
                    "recorded initial physical card identities differ")
        deck = list(rows)
    else:
        deck = _dealt_uids(root, instances)

    def uid_map(index: Any) -> int:
        if type(index) is not int or index < 0:
            raise ValueError("invalid recorded physical card index")
        # Past the entry deck, instances are creation-ordered, and so is the
        # allocator: the j-th card created in combat is uid len(deck) + j.
        return deck[index] if index < len(deck) else index
    return uid_map


#: Whole-line retries spent on interchangeable answers to unrecorded choices
#: (`UNRECORDED_CHOICE_RETRIES` in `src/recorded.rs`).
UNRECORDED_CHOICE_RETRIES = 64

_COMPLETED_INPUT_CONTEXTS = ("finished action execution PlayCardAction ",
                             "finished action execution UsePotionAction ")


def _paused_action_checkpoint(replay: Dict[str, Any],
                              actions: List[Dict[str, Any]],
                              owner: Tuple[str, str], ahead: int = 0
                              ) -> Optional[Dict[str, Any]]:
    """The completed-action checkpoint of the play or potion Rust is paused in.

    `paused_action_checkpoint` in `src/recorded.rs`, which states the rule:
    the n-th `finished action execution` checksum of a play or potion, n
    being the plays and potions applied so far, and only when its context
    names the recorded input. Read from the capture, never from the census's
    own cursor, so the site's resolver and this one pick the same row.
    `ahead=1` is the row of a play not applied yet.
    """
    applied = ahead + sum(
        1 for a in actions if a.get("kind") in ("play", "potion"))
    rows = [c for c in replay.get("checksums") or []
            if str(c.get("context", "")).startswith(_COMPLETED_INPUT_CONTEXTS)]
    if not 0 < applied <= len(rows):
        return None
    row = rows[applied - 1]
    if not all(part in row["context"] for part in owner):
        return None
    full_state = row.get("full_state")
    return full_state if isinstance(full_state, dict) else None


def replay_recorded_line(session: EngineSession, root: Dict[str, Any],
                         replay: Dict[str, Any],
                         run_abandoned: bool = False) -> Dict[str, Any]:
    """`_resolve_recorded_line`, settling interchangeable unrecorded answers.

    An unrecorded choice between identical physical cards has several
    answers (`recorded::unrecorded_choice_answers`). The first is taken until
    the line diverges after it; then the last such choice with another answer
    left takes its next one, depth first. An attempt is the line when it
    resolves every input and, after an answer that had alternatives, every
    play and potion finishes in the state its checkpoint shows.

    When no attempt is, and none had a choice between identical cards, the
    one attempt's own divergence is raised. Otherwise nothing says which card
    was taken and the line diverges as `unrecorded_choice`, naming how the
    first attempt failed and whether the retries ran out. This is
    `settle_interchangeable` in `src/recorded.rs`, attempt for attempt, where
    the reason for the checkpoint condition is stated.
    """
    forced: List[int] = []
    first: Optional[LineDiverged] = None
    alternatives = False
    tried = 0
    untried = True
    while tried <= UNRECORDED_CHOICE_RETRIES:
        tried += 1
        ties: List[int] = []
        off_checkpoint: List[Tuple[int, Optional[int]]] = []
        try:
            line = _resolve_recorded_line(session, root, replay, run_abandoned,
                                          forced, ties, off_checkpoint)
            if not off_checkpoint:
                return line
            failed = LineDiverged(
                off_checkpoint[0][0], off_checkpoint[0][1], "checkpoint",
                "a later play finished in a state its checkpoint does not "
                "show")
        except CaptureTruncated:
            # Every recorded input resolved and agreed with its checkpoint;
            # the file ends early, which is this attempt's answer.
            raise
        except LineDiverged as exc:
            failed = exc
        alternatives = alternatives or any(n > 1 for n in ties)
        if first is None:
            first = failed
        taken = [forced[at] if at < len(forced) else 0
                 for at in range(len(ties))]
        at = next((at for at in reversed(range(len(ties)))
                   if taken[at] + 1 < ties[at]), None)
        if at is None:
            untried = False
            break
        forced = taken[:at] + [taken[at] + 1]
    assert first is not None
    if not alternatives:
        raise first
    tried_all = (f"the first {tried} ways to take them were tried and more "
                 "remain" if untried
                 else f"all {tried} ways to take them were tried")
    raise LineDiverged(
        first.step, first.turn, "unrecorded_choice",
        (f"an unrecorded choice was among identical cards and {tried_all}; "
         f"the first: {first.check}: {first.detail}")[:220],
        checkpoint_mismatch=first.checkpoint_mismatch,
        native_checkpoints=first.native_checkpoints,
        power_mismatch=first.power_mismatch) from first


def _resolve_recorded_line(session: EngineSession, root: Dict[str, Any],
                           replay: Dict[str, Any], run_abandoned: bool,
                           forced: List[int], ties: List[int],
                           off_checkpoint: List[Tuple[int, Optional[int]]]
                           ) -> Dict[str, Any]:
    """Resolve every recorded input to a Rust action and apply it, in order.

    `forced[k]` is which interchangeable answer the k-th unrecorded choice
    takes, and `ties` receives how many each one had
    (`replay_recorded_line`). `off_checkpoint` receives the step of each play
    or potion that, after an answer with alternatives, finished in a state
    its checkpoint does not show, with the turn.

    This is `rust_replay.recorded_witness` (the production review's replay,
    #2988) made into a MEASUREMENT: the same identity rules (the deal map,
    creation-ordinal targets, representative-uid fallback, adjacent
    one-card play choices, `_selection` for every PlayerChoice), but a
    divergence is returned by name instead of raised as a refusal, and every
    completed-action checkpoint the capture carries is compared as the line
    goes (`rust_replay.NativeChecks`). No outcome from the `.run` is needed:
    the census certifies the replay against the capture alone.

    `run_abandoned` is the one outside fact: the fight's `.run` says the
    player abandoned the run at this fight's node (#3820). It is read only
    where the inputs run out with Rust's combat live
    (`_run_abandoned_mid_combat`).

    Returns the wire actions, Rust's own `differential_digest` after each,
    the terminal state, and the checkpoint verdict. Raises `LineDiverged`
    when an input cannot be reproduced; the checkpoint verdict never raises,
    so a line can be exact while its state disagrees with the game.
    """
    events = replay.get("events")
    if not isinstance(events, list) or not events \
            or len(events) > RECORDED_INPUT_BUDGET:
        raise LineDiverged(0, _turn(root), "recorded_input_budget",
                           "recorded input count outside the replay budget")
    try:
        uid_map = _deal_uid_map(root, replay)
    except Exception as exc:  # noqa: BLE001 - every deal failure is one class
        raise LineDiverged(0, _turn(root), "entry_deal",
                           f"{type(exc).__name__}: {exc}"[:200]) from exc
    loaded = session.load(root)
    if "ok" not in loaded:
        raise LineDiverged(0, _turn(root), "root_refused",
                           json.dumps(loaded.get("refusal"))[:200])

    native: Optional[_CensusChecks] = _CensusChecks(replay)
    checkpoint: Dict[str, Any] = {"validated": 0, "mismatch": None,
                                  "powers": None}
    actions: List[Dict[str, Any]] = []
    digests: List[str] = []
    nonrepresentative = 0
    # Inputs the game cancelled: at its own combat end, or on arrival while
    # a hand choice was open (`rust_replay.input_behind_open_choice`, #3756).
    cancelled = 0
    consumed: set = set()
    # Inputs waiting behind an open hook choice, as (index, event), and the
    # events still to resolve: a waiting input goes back to the front once
    # the choice is answered.
    queued: List[Tuple[int, Dict[str, Any]]] = []
    todo = collections.deque(enumerate(events))
    not_compared: set = set()
    before = root
    # The play or potion Rust is paused inside, as the two parts of its
    # completed-action checkpoint's context (`_paused_action_checkpoint`).
    owner: Optional[Tuple[str, str]] = None
    # (step, compared against the post-apply state) of the last checkpoint
    # comparison, for the truncated-capture rule (#3277).
    last_compare: Optional[Tuple[int, bool]] = None

    def mismatch(exc: Exception) -> None:
        nonlocal native
        checkpoint["validated"] = native.validated
        checkpoint["mismatch"] = {"step": len(actions),
                                  "detail": f"{exc}"[:220]}
        native = None

    def note_powers(checks: _CensusChecks) -> None:
        not_compared.update(getattr(checks, "not_compared", ()))
        powers = getattr(checks, "power_mismatch", None)
        if checkpoint["powers"] is None and powers is not None:
            checkpoint["powers"] = {"step": len(actions),
                                    "mismatches": powers}

    def diverged(check: str, detail: str) -> LineDiverged:
        # Carry any checkpoint the line already got wrong (#3025).
        validated = (native.validated if native is not None
                     else checkpoint["validated"])
        return LineDiverged(len(actions), _turn(before), check, detail[:220],
                            checkpoint_mismatch=checkpoint["mismatch"],
                            native_checkpoints=validated,
                            power_mismatch=checkpoint["powers"],
                            powers_not_compared=tuple(not_compared))

    while todo:
        index, event = todo.popleft()
        if index in consumed:
            continue
        action = event.get("action", {}) or {}
        kind = action.get("type")
        if before["player"].get("over"):
            if kind in _RECORDED_INPUTS:
                if _inputs_cancelled_at_combat_end(replay, native, before):
                    cancelled += 1
                    continue
                raise diverged("premature_combat_end", kind)
            continue
        behind = rust_replay.input_behind_open_choice(before, kind)
        if behind == rust_replay.CANCELLED_BY_OPEN_CHOICE:
            # Never started natively: it owns no checkpoint either.
            cancelled += 1
            continue
        if behind == rust_replay.QUEUED_BEHIND_OPEN_CHOICE:
            queued.append((index, event))
            continue
        if native is not None:
            native.start(event)
        if kind in ("NetPlayCardAction", "NetUsePotionAction"):
            if kind == "NetPlayCardAction":
                try:
                    uid = uid_map(action["combat_card_index"])
                except (KeyError, ValueError) as exc:
                    raise diverged("card_identity", str(exc)) from exc
                card = next((c for c in before["piles"].get("hand", [])
                             if c["uid"] == uid), None)
                if card is None or card["id"] != str(
                        action.get("card_id", "")).removeprefix("CARD."):
                    raise diverged(
                        "card_identity",
                        f"recorded card identity mismatch at input {index}")
                wire: Dict[str, Any] = {"kind": "play", "uid": uid}
                owner = ("PlayCardAction card:",
                         f" index: {action['combat_card_index']} targetid:")
            else:
                wire = {"kind": "potion", "slot": action.get("potion_index")}
                owner = ("UsePotionAction ",
                         f" index: {action.get('potion_index')} target:")
            tid = action.get("target_id")
            if tid and action.get("target_player_id") is None:
                targets = [i for i, m in enumerate(before["monsters"])
                           if m.get("uid", 0) == tid - 1]
                if len(targets) != 1:
                    raise diverged("target_identity",
                                   f"recorded target {tid} at input {index}")
                wire["target"] = targets[0]
            legal = session.ask({"cmd": "legal"})["actions"]
            if kind == "NetPlayCardAction":
                offered = rust_replay._play_is_offered(before, legal, wire)
            else:
                offered = wire in legal
            if not offered and kind == "NetPlayCardAction":
                # An immediate one-card choice belongs to the play wire
                # (Burning Pact); consume only its adjacent recorded choice.
                following_index, following = todo[0] if todo else (None, {})
                selected = (following.get("result") or {}).get(
                    "combat_card_indexes", [])
                if following.get("event_type") == "PlayerChoice" \
                        and isinstance(selected, list) and len(selected) == 1:
                    try:
                        combined = dict(wire, selection=uid_map(selected[0]))
                    except ValueError as exc:
                        raise diverged("card_identity", str(exc)) from exc
                    if rust_replay._play_is_offered(before, legal, combined):
                        wire = combined
                        consumed.add(following_index)
                        offered = True
                elif following.get("event_type") != "PlayerChoice":
                    # No choice was recorded at all: the game resolved the
                    # body's selection without asking.
                    sole = _sole_offered_selection(before, legal, wire)
                    if sole is not None:
                        wire = sole
                        offered = True
                    elif following.get("event_type") == "ResumeAction":
                        # The play's own selection was answered and not
                        # recorded (`recorded::unrecorded_choice_answers`).
                        # A play with no such answer stays `not_legal`.
                        full_state = _paused_action_checkpoint(
                            replay, actions, owner, ahead=1)
                        answers: List[Dict[str, Any]] = []
                        if full_state is not None:
                            try:
                                answers = session.ask({
                                    "cmd": "unrecorded_choice",
                                    "checkpoint": full_state,
                                    "play": wire})["actions"]
                            except ValueError:
                                answers = []
                        taken = forced[len(ties)] if len(ties) < len(forced) \
                            else 0
                        if taken < len(answers):
                            ties.append(len(answers))
                            wire = answers[taken]
                            offered = True
            if not offered:
                if kind == "NetPlayCardAction" \
                        and _card_is_unplayable(before, legal, wire["uid"]) \
                        and _play_cancelled_by_the_game(native, before):
                    # The game cancelled the play itself and its own
                    # checkpoint says nothing changed (#3936).
                    cancelled += 1
                    owner = None
                    note_powers(native)
                    last_compare = (len(actions), True)
                    continue
                raise diverged("not_legal",
                               f"{kind} is not legal at input {index}")
            if kind == "NetPlayCardAction" and wire not in legal:
                nonrepresentative += 1
        elif kind == "NetDiscardPotionGameAction":
            slot = action.get("potion_slot_index")
            slots = before["player"].get("potion_slots") or []
            if (not isinstance(slot, int)
                    or slot < 0
                    or slot >= len(slots)
                    or slots[slot] is None
                    or before["player"].get("pending")):
                raise diverged("not_legal",
                               f"{kind} is not legal at input {index}")
            wire = {"kind": "discard_potion", "slot": slot}
        elif kind == "NetEndPlayerTurnAction":
            if action.get("turn_number") != _turn(before):
                raise diverged(
                    "turn_number",
                    f"recorded turn {action.get('turn_number')} at engine "
                    f"turn {_turn(before)}")
            wire = {"kind": "end"}
        elif event.get("event_type") == "PlayerChoice":
            result = event.get("result") or {}
            indexes = result.get("combat_card_indexes")
            restoring = _RestoringSession(session, root, actions, before)
            try:
                if result.get("type") == "CombatCard" \
                        and isinstance(indexes, list) and len(indexes) > 1:
                    wire = _multi_card_selection(
                        restoring, before, [uid_map(i) for i in indexes])
                else:
                    wire = rust_replay._selection(
                        restoring, before, result, uid_map)
            except ValueError as exc:
                refused = _offered_answer_refusal(restoring)
                raise diverged(
                    "selection",
                    str(exc) + ("; Rust refuses the answers it offers: "
                                + refused if refused else "")) from exc
        elif event.get("event_type") == "ResumeAction" \
                and owner is not None and before["player"].get("pending") \
                and not any(
                    following.get("event_type") == "PlayerChoice"
                    for _, following in itertools.takewhile(
                        lambda item: item[1].get("event_type") != "GameAction",
                        todo)):
            # The paused action resumed and the capture holds no answer to
            # its open choice before the next input: the answer is read from
            # the checkpoint the action wrote when it finished
            # (`recorded::unrecorded_choice_answers`, where the rule and its
            # evidence are stated).
            full_state = _paused_action_checkpoint(replay, actions, owner)
            if full_state is None:
                raise diverged(
                    "unrecorded_choice",
                    f"no checkpoint for the action paused at input {index}")
            try:
                answers = session.ask({"cmd": "unrecorded_choice",
                                       "checkpoint": full_state})["actions"]
            except ValueError as exc:
                # `OVER_BUDGET` in `src/recorded.rs`, named as it is there.
                check = ("selection_budget"
                         if "is over the answer budget" in str(exc)
                         else "unrecorded_choice")
                raise diverged(check,
                               f"{exc} at input {index}"[-220:]) from exc
            taken = forced[len(ties)] if len(ties) < len(forced) else 0
            ties.append(len(answers))
            if taken >= len(answers):
                raise diverged("unrecorded_choice",
                               f"no such answer at input {index}")
            wire = answers[taken]
        elif event.get("event_type") in _NO_DECISION_EVENTS \
                or kind == "NetReadyToBeginEnemyTurnAction":
            # A HookAction may name the AutoPost dispatch checkpoint the
            # last apply ran through (#3242, `NativeChecks.no_decision`).
            if native is not None:
                checks = native
                cursor = getattr(checks, "cursor", None)
                try:
                    checks.no_decision(event, before)
                except _CHECKPOINT_ERRORS as exc:
                    mismatch(exc)
                if getattr(checks, "cursor", None) != cursor:
                    # Compared against a STAGED mid-apply state (#3242), or,
                    # for a hook that resumed with no choice (#3936), against
                    # the live post-step state.
                    last_compare = (
                        len(actions),
                        event.get("event_type") == "ResumeAction")
                note_powers(checks)
            continue
        else:
            raise diverged("unsupported_event",
                           f"{event.get('event_type')}/{kind} at input {index}")
        try:
            applied = session.ask({"cmd": "apply", "action": wire,
                                   "native_checkpoints": True})
        except ValueError as exc:
            raise diverged("rust_apply_refused", str(exc)) from exc
        before = session.ask({"cmd": "project"})["state"]
        actions.append(_wire_in_fixture_order(wire))
        digests.append(applied["digest"])
        if not before["player"].get("pending"):
            if owner is not None and any(n > 1 for n in ties):
                full_state = _paused_action_checkpoint(replay, actions, owner)
                if full_state is not None and not session.ask({
                        "cmd": "reaches_checkpoint",
                        "checkpoint": full_state})["reaches"]:
                    off_checkpoint.append(
                        (len(actions), before["player"].get("turn")))
            owner = None
        if native is not None:
            # The apply may have run past a native checkpoint (#3242): the
            # wire's own checkpoint is then compared at that boundary.
            checks = native
            cursor = getattr(checks, "cursor", None)
            played = None
            try:
                played = checks.stage(applied)
                if wire["kind"] != "end":
                    checks.completed(played if played is not None else before)
            except _CHECKPOINT_ERRORS as exc:
                mismatch(exc)
            if getattr(checks, "cursor", None) != cursor:
                # Which step's checkpoint was compared, and whether against
                # the state after the whole apply (not a staged one).
                last_compare = (len(actions), played is None)
            note_powers(checks)
        if queued:
            # The choice the inputs waited behind has just been answered.
            if before["player"].get("pending"):
                raise diverged(
                    "not_legal",
                    f"{queued[0][1]['action']['type']} at input "
                    f"{queued[0][0]} waits behind a second open choice")
            todo.extendleft(reversed(queued))
            queued = []
    if queued:
        raise diverged(
            "not_legal",
            f"{queued[0][1]['action']['type']} at input {queued[0][0]} waits "
            "behind a choice the capture never answers")
    if not before["player"].get("over"):
        # #3277: a capture archived mid-fight, proved by its own evidence.
        shape = None if native is None else _capture_ends_mid_combat(
            replay, native, before, last_compare == (len(actions), True))
        note = ""
        turn_start = None if native is None or shape is not None \
            else _final_player_turn_start(replay, native, actions)
        turn_start_agreed = False
        if turn_start is not None:
            # #3764: the line stops after an end turn. The capture's final
            # turn-start checksum is compared like any other checkpoint;
            # only agreement on a live combat is a truncation.
            full_state = turn_start["full_state"]
            try:
                check_native_checkpoint(before, full_state)
            except _CHECKPOINT_ERRORS as exc:
                note = ("; the capture's final turn-start checksum differs "
                        f"from Rust's state: {exc}")
            else:
                not_compared.update(powers_not_compared(full_state))
                if checkpoint["powers"] is None:
                    rows = power_mismatch_rows(before, full_state)
                    if rows:
                        checkpoint["powers"] = {"step": len(actions),
                                                "mismatches": rows}
                turn_start_agreed = True
                if _native_combat_live(turn_start):
                    shape = TRUNCATED_AT_PLAYER_TURN_START
        if shape is None and run_abandoned and native is not None \
                and _run_abandoned_mid_combat(replay, native, before,
                                              turn_start, turn_start_agreed):
            shape = TRUNCATED_RUN_ABANDONED
        if shape is not None:
            truncated = CaptureTruncated(
                len(actions), _turn(before), "capture_truncated",
                ("the run was abandoned inside this fight: the capture "
                 "stops with a living enemy and every checkpoint it holds "
                 "agreed" if shape == TRUNCATED_RUN_ABANDONED else
                 f"capture ends mid-fight ({shape}): its final checkpoint "
                 "shows a living enemy and player"),
                checkpoint_mismatch=None, native_checkpoints=native.validated,
                power_mismatch=checkpoint["powers"],
                powers_not_compared=tuple(not_compared))
            truncated.shape = shape
            raise truncated
        raise diverged("combat_not_complete",
                       "recorded inputs ended before the engine's combat"
                       + note)
    if native is not None:
        try:
            native.finish()
            checkpoint["validated"] = native.validated
        except ValueError as exc:
            mismatch(exc)
    return {
        "actions": actions,
        "step_digests": digests,
        "terminal": _terminal(before),
        "nonrepresentative_uids": nonrepresentative,
        "cancelled_inputs": cancelled,
        "native_checkpoints": checkpoint["validated"],
        "checkpoint_mismatch": checkpoint["mismatch"],
        "power_mismatch": checkpoint["powers"],
        "powers_not_compared": sorted(not_compared),
    }


# ---------------------------------------------------------------------------
# Corpus discovery (capture pairing), stdlib only
#
# Verbatim from the simulator-importing modules they used to be read from
# (`tools/mcr_validate.py` capture scanning, `tools/live_coach.py` node
# helpers), so the census pairs exactly the fights it paired before #2999.
# ---------------------------------------------------------------------------

SNAKE_TO_STREAM = {snake_case(n): n for n in RUN_RNG_STREAMS}


def global_node_index(data: dict) -> int:
    """Node index in the .run's GLOBAL numbering for a save/.mcr snapshot.

    visited_map_coords resets at each act transition, so its length only
    gives the PER-ACT index. Prior acts' node lists stay behind in
    map_point_history (one completed list per finished act), so the
    global index is their summed length plus the per-act index. Act-0
    snapshots need no offset (distilled fixtures may omit the
    history)."""
    act = data.get("current_act_index") or 0
    prior = sum(len(a) for a in data["map_point_history"][:act]) if act else 0
    return prior + len(data["visited_map_coords"]) - 1


def rng_counters(rng_doc: dict) -> dict:
    """Per-stream counters from either save schema: < 19 stores
    rng.counters = {stream: int}; >= 19 stores rng.rngs =
    {stream: {counter, s0..s3}}."""
    if "counters" in rng_doc:
        return dict(rng_doc["counters"])
    return {k: v["counter"] for k, v in rng_doc["rngs"].items()}


#: The key `scan_saves` carries a save's `used_debug_command` under.
DEBUG_COMMAND_KEY = "used_debug_command"


def save_used_debug_command(save: Dict[str, Any]) -> bool:
    """A save's `extra_fields.used_debug_command`, the run's sticky mark that
    a debug-only console command ran (`ExtraRunFields::MarkDebugToolUsed`)."""
    extra = save.get("extra_fields")
    return isinstance(extra, dict) and extra.get("used_debug_command") is True


def debug_command_window(key, replay: Dict[str, Any],
                         run_saves: List[Dict[str, Any]]) -> bool:
    """Whether a debug console command may have run during this fight (#4294).

    In singleplayer a console command is not a game action:
    `DevConsole::ProcessCommand(string)` (v0.113.1 RVA 0x138234) tests
    `RunManager::get_IsSingleplayerOrFakeMultiplayer` at IL_004c and branches
    past the `ConsoleCmdGameAction` it would enqueue (IL_008e) to a direct
    `ProcessCommandInternal` call (IL_00e9). The capture records no event for
    it, so a `block 15` shows only as Block the recorded line cannot explain.
    The console takes debug-only commands whenever a mod is loaded
    (`NDevConsole::_Ready`, RVA 0x2dd184, `ModManager::IsRunningModded` at
    IL_0166).

    What the run does keep is `used_debug_command`.
    `DevConsole::ProcessCommand(Player, string, string[])` (RVA 0x1383ec)
    calls `ExtraRunFields::MarkDebugToolUsed` (RVA 0x4ce83) for any
    debug-only command (`get_DebugOnly`, IL_0084), before `Process` (IL_00a9)
    and after it (IL_00cc), so a mistyped one or one that changes no combat
    state sets it too. So does dropping a `.run` onto the game
    (`FileDropHandler/<OnRunHistoryDropped>d__1`). Nothing sets it back to
    false in a running game. `ExtraRunFields::FromSerializable` (RVA 0x4cec3)
    reads it from the save on load, so a command used in a fight the player
    then quits out of before the next save is lost; that capture stops
    mid-fight. A save is written at room entry, so the first fight a command
    is used in still reads false in its own entry save and true in the next
    node's. The window is therefore:

    - the fight's own run (the capture's, or any save at its node) reads
      true: a command was used by then, and nothing says it was not used
      again here; or
    - every save at the next node the corpus holds for this run reads true:
      a command was used in this fight or between it and that node's entry
      save. The mark only ever goes false to true, so the entry save reads
      true exactly when all of that node's saves do, in any file order.

    A fight whose own saves read false and whose next save reads false is
    outside it. So is a run's last fight when its own saves read false: the
    corpus holds no later save, and a command used there is not detected.
    A stored fixture pair is judged on the same terms with only its own
    capture and entry save, so the first fight a command is used in is not
    detected there either; `seed` never stores one from a corpus that holds
    the next node.
    """
    node = key[2]
    if save_used_debug_command(replay.get("run") or {}):
        return True
    if any(save["node_index"] == node and save.get(DEBUG_COMMAND_KEY)
           for save in run_saves):
        return True
    later = [save for save in run_saves if save["node_index"] > node]
    if not later:
        return False
    next_node = min(save["node_index"] for save in later)
    return all(save.get(DEBUG_COMMAND_KEY) for save in later
               if save["node_index"] == next_node)


def capture_rewound(replay: Dict[str, Any]) -> bool:
    """Whether the capture's own game state goes back mid-fight (#4318).

    True when two of the capture's checkpoints carry the same action id.

    In the game's own play that cannot happen (v0.113.1 IL):

    - an action's id comes only from `ActionQueueSet::GetAndIncrementActionId`
      (RVA 0x1254b4), on enqueue and again when a paused action resumes
      (`ResumeActionWithoutSynchronizing`, RVA 0x125014, IL_001f), so no two
      actions ever hold the same id, and `ActionQueueSet::Reset` leaves the
      counter alone;
    - one checkpoint is written per finished action
      (`RunManager::SendPostActionChecksum`, RVA 0x50194), carrying that
      action's own id (`NetFullCombatState::FromRun`, RVA 0x12f6ec,
      IL_00ab-00c0); the turn-boundary checkpoints carry none;
    - a reload starts a new counter and a new capture file, so one file
      never holds both halves.

    The game has no rewind either: its only undo is
    `NetUndoEndPlayerTurnAction`, an ordinary action with a fresh id. A
    capture that repeats an id was restored to an earlier state from outside
    the game, by a mod, counter included: play goes on from there, the next
    recorded play names a card the previous checkpoint held in Discard or
    Exhaust, and no event records the restore.

    A FALLING id is not the sign. An action that pauses for a player choice
    resumes under a new, higher id, and an action queued behind it while it
    waited (a potion, say) then finishes under its own lower one; that is
    ordinary play and certifies. A rewind that happens to reuse no id (the
    ids it gave back belonged to actions that write no checkpoint, and the
    fight ended first) is not detected and stays eligible.

    The Dread corpus, measured 2026-11-21: 41 of 768 fights repeat an id,
    all of them diverged, from 5 players, and none of the 705 certified
    fights does.
    """
    seen: set = set()
    for check in replay.get("checksums") or []:
        action = (check.get("full_state") or {}).get(
            "last_executed_action_id")
        if not isinstance(action, int) or isinstance(action, bool):
            continue
        if action in seen:
            return True
        seen.add(action)
    return False


def not_the_games_play(row: Dict[str, Any]) -> bool:
    """A fight whose capture holds more than the game's own play of the
    recorded line: a debug console command may have run in it (#4294), or
    its state was rewound (#4318). It is out of the eligible count, never
    certified, and never a fixture."""
    return bool(row.get("debug_command_window") or row.get("capture_rewound"))


def scan_saves(captures: pathlib.Path) -> list:
    """All parseable captured saves, in capture order (filename sort)."""
    out = []
    for path in sorted(captures.glob("*/*_save_*.save")):
        try:
            data = json.loads(path.read_text())
        except ValueError:
            continue                     # partial write caught mid-copy
        try:
            out.append({
                "path": path,
                "seed": data["rng"]["seed"],
                "start_time": data["start_time"],
                "node_index": global_node_index(data),
                DEBUG_COMMAND_KEY: save_used_debug_command(data),
                "counters": {SNAKE_TO_STREAM.get(k, k): v
                             for k, v in rng_counters(data["rng"]).items()},
                # An imported upload's run (#2915) keeps the capture's own
                # `player_rng` spelling; `rng_counters` reads either shape.
                "player_counters": (rng_counters(
                    data["players"][0].get("rng")
                    or data["players"][0]["player_rng"])
                                    if data.get("players") else {}),
            })
        except (KeyError, IndexError):
            continue
    return out


#: A save's act map keeps its boss nodes OUTSIDE `points` (#3426): the act
#: boss under `saved_map.boss`, act 3's second boss under
#: `saved_map.second_boss`. Each names its encounter in its own `rooms` slot.
#: Verified over ~/sts2-captures on 2026-09-27: 212 saves sit at `boss` and
#: 19 at `second_boss`, and each of the 103 that a later save resolves
#: (`pre_finished_room.encounter_id`) agrees with this pairing.
BOSS_MAP_ROOMS = (("boss", "boss_id"), ("second_boss", "second_boss_id"))


def boss_room_slot(save) -> Optional[str]:
    """The `rooms` slot naming the current node's boss, or None off a boss."""
    m = save["acts"][save["current_act_index"]].get("saved_map")
    cur = save["visited_map_coords"][-1]
    for map_key, room_key in BOSS_MAP_ROOMS:
        point = (m or {}).get(map_key)
        if isinstance(point, dict) and point.get("coord") == cur:
            return room_key
    return None


def node_type(save):
    """Map point type of the current node, from the saved act map."""
    m = save["acts"][save["current_act_index"]].get("saved_map")
    cur = save["visited_map_coords"][-1]
    if not m:
        return None
    for pt in m["points"]:
        if pt["coord"] == cur:
            t = str(pt.get("point_type") or pt.get("type") or "")
            return t.lower()
    if boss_room_slot(save):
        return "boss"
    return None


def next_encounter(save, kind):
    r = save["acts"][save["current_act_index"]]["rooms"]
    if kind == "elite":
        return r["elite_encounter_ids"][r["elite_encounters_visited"]]
    if kind == "boss":
        slot = boss_room_slot(save)
        if slot is None:
            raise EvalRefusal("boss node is neither saved_map.boss nor "
                              "saved_map.second_boss")
        return r[slot]
    return r["normal_encounter_ids"][r["normal_encounters_visited"]]


def discover_fights(captures: pathlib.Path) -> Dict[str, Any]:
    """Every unique v0.111.0 fight in the corpus, paired with its entry save.

    A watcher copies `latest.mcr` on every write, so a fight appears many
    times; the LAST snapshot per (seed, start_time, global node) is the
    complete one. The FIRST save at that key is the node-entry save — later
    saves at the same node are mid-combat and break the deal map.

    `fights` maps each key to the capture's PATH, not to its decoded replay
    (#3756). A decoded replay carries a full native state per checksum, a
    megabyte or so of Python objects, and a census needs one at a time:
    holding all of them cost about 5.5 GB over the 5,000-fight site corpus,
    enough for several concurrent censuses to starve the CI runner on the
    same host. Every capture is still decoded here once, to read its key and
    to count the ones that do not decode, and `run_census` decodes each
    fight's own capture again when it reaches it.
    """
    saves = scan_saves(captures)
    first_save: Dict[Tuple[Any, Any, int], pathlib.Path] = {}
    run_saves: Dict[Tuple[Any, Any], List[Dict[str, Any]]] = {}
    for save in saves:
        key = (save["seed"], save["start_time"], save["node_index"])
        first_save.setdefault(key, save["path"])
        run_saves.setdefault((save["seed"], save["start_time"]), []).append(save)

    fights: Dict[Tuple[Any, Any, int], pathlib.Path] = {}
    skipped: Dict[str, int] = {}
    for path in sorted(captures.glob("*/*_mcr_*.mcr")):
        try:
            replay = mcr_parser.decode(path)
        except Exception as exc:  # noqa: BLE001 - a corpus census reports these
            reason = f"{type(exc).__name__}: {str(exc)[:60]}"
            skipped[reason] = skipped.get(reason, 0) + 1
            continue
        if replay["version"] != BUILD_ID:
            reason = f"build {replay['version']}"
            skipped[reason] = skipped.get(reason, 0) + 1
            continue
        run = replay["run"]
        key = (run["rng"]["seed"], run["start_time"], global_node_index(run))
        fights[key] = path
    return {"fights": fights, "first_save": first_save,
            "run_saves": run_saves, "skipped": skipped, "saves": len(saves)}


def upload_sidecar_path(save_path: pathlib.Path) -> pathlib.Path:
    """The sidecar `import-uploads` writes beside an upload's capture run."""
    return save_path.with_name(
        save_path.name.replace("_save_", "_upload_", 1)).with_suffix(".json")


def upload_sidecar_record(save_path: pathlib.Path) -> Dict[str, Any]:
    """An imported upload's `_upload_` sidecar, or `{}` for any other save."""
    sidecar = upload_sidecar_path(save_path)
    if not sidecar.is_file():
        return {}
    recorded = json.loads(sidecar.read_text())
    return recorded if isinstance(recorded, dict) else {}


def entry_input(save_path: pathlib.Path) -> str:
    """`sts-sim entry` input flag for one paired save (#2915).

    A game save is `--save`. An imported upload's "save" is the capture's own
    embedded run with the uploader's unlock state, which is exactly what prod
    reviews root with `--capture-run` (`rust_review.replay_capture_run`).
    """
    return "--capture-run" if upload_sidecar_path(save_path).is_file() else "--save"


def derive_encounter(save: Dict[str, Any], key, spath: pathlib.Path,
                     run_saves) -> Tuple[Optional[str], Optional[str]]:
    """(encounter id, node kind) for a fight's entry save.

    Combat nodes carry their encounter in the act's room lists. Event-room
    fights report map node type `unknown`; their encounter is recorded by the
    NEXT save at the same global node, under `pre_finished_room`.

    An imported upload (#2915) names its encounter in a sidecar instead: its
    capture run's map does not carry the room kind, and the `.run` the import
    resolved it against already names the fight, an event-room one included
    (`upload_combat_room`, #3756).
    """
    sidecar = upload_sidecar_path(spath)
    if sidecar.is_file():
        recorded = json.loads(sidecar.read_text())
        return recorded["encounter"], recorded["node_type"]
    kind = node_type(save)
    if kind in ("monster", "elite", "boss"):
        return next_encounter(save, kind), kind
    for later in run_saves.get((key[0], key[1]), []):
        if str(later["path"]) <= str(spath) or later["node_index"] != key[2]:
            continue
        room = json.loads(later["path"].read_text()).get("pre_finished_room")
        if isinstance(room, dict) and room.get("encounter_id"):
            return room["encounter_id"], room.get("room_type") or "monster"
    return None, kind


# ---------------------------------------------------------------------------
# One census row
# ---------------------------------------------------------------------------


#: Whether a player-power disagreement (#3029) fails certification. OFF:
#: the census reports it (`power_check`, `player_powers`) beside an
#: unchanged `lockstep` verdict until the drift it finds is triaged; the
#: `--powers-verdict` flag turns it on for a run.
POWERS_VERDICT_DEFAULT = False


def census_row(key, capture: pathlib.Path, replay: Dict[str, Any],
               state: Dict[str, Any], session: EngineSession,
               binary: pathlib.Path,
               encounter_override: Optional[Tuple[str, str]] = None,
               powers_verdict: bool = POWERS_VERDICT_DEFAULT,
               encounter_recorded: Optional[Tuple[str, str]] = None,
               ) -> Dict[str, Any]:
    """One fight, walked from capture to certification verdict.

    `encounter_recorded` is a fixture's own `provenance.json` encounter and
    node type (#3592). It is used only where the entry save cannot name the
    fight: an event-room combat's encounter is recorded by a LATER save at
    the same node, and a stored pair carries the entry save alone. Unlike
    `encounter_override` it never replaces an encounter the save derives.

    Stages, in pipeline order: capture pairing (`unpaired`, `no_encounter`),
    Rust's entry (`entry_refused`, `entry_error`), Rust's opening
    (`opening_refused`), then `rooted`. A rooted fight is compared with the
    capture's opening checkpoint, loaded (`rust`: admitted/refused), and —
    when admitted — its recorded human line is replayed (`human`:
    exact/diverged, or `truncated` for a capture archived mid-fight, #3277)
    and certified against every completed-action checkpoint
    (`lockstep`: `lockstep_ok`, `checkpoint_mismatch`, or
    `no_native_checkpoints` for a capture that predates them).
    """
    run = replay["run"]
    player = run["players"][0]
    row: Dict[str, Any] = {
        "id": fixture_id(key[0], key[1], key[2]),
        "seed": key[0],
        "node": key[2],
        "character": player.get("character") or player.get("character_id"),
        "ascension": run.get("ascension"),
        "deck": len(player["deck"]),
        "potions": sum(1 for p in player.get("potions", []) if p.get("id")),
        "relics": len(player.get("relics", [])),
        "capture_sha256": sha256_file(capture),
        "_capture_path": capture,
    }
    if debug_command_window(
            key, replay, state["run_saves"].get((key[0], key[1]), [])):
        row["debug_command_window"] = True
    if capture_rewound(replay):
        row["capture_rewound"] = True
    spath = state["first_save"].get(key)
    if spath is None:
        row["stage"] = "unpaired"
        return with_unusable_capture(row, replay)
    row["save_sha256"] = sha256_file(spath)
    row["_save_path"] = spath
    if entry_input(spath) == CAPTURE_RUN_INPUT:
        row["entry_input"] = CAPTURE_RUN_INPUT
    save = json.loads(spath.read_text())
    try:
        inferred = derive_encounter(save, key, spath, state["run_saves"])
        if encounter_override and inferred[0] and inferred != encounter_override:
            raise EvalRefusal(f"explicit encounter {encounter_override} conflicts with {inferred}")
        encounter, kind = encounter_override or inferred
        if encounter_override:
            row["encounter_source"] = "explicit_capture_pair"
        elif not encounter and encounter_recorded and encounter_recorded[0]:
            encounter, kind = encounter_recorded
    except Exception as exc:  # noqa: BLE001
        row.update(stage="no_encounter", detail=f"{type(exc).__name__}: {exc}"[:160])
        return with_unusable_capture(row, replay)
    row["node_type"] = kind
    if not encounter:
        row["stage"] = "no_encounter"
        return with_unusable_capture(row, replay)
    row["encounter"] = encounter

    try:
        document, recorded = split_opening_checkpoints(rust_opening_document(
            binary, spath, encounter, kind, replay["version"],
            source=entry_input(spath), native_checkpoints=True))
    except RustEntryCliError as exc:
        row.update(stage="entry_error", detail=str(exc)[:220],
                   refusal_class="rust_entry_cli_error")
        return row
    if "refusal" in document:
        row.update(stage="entry_refused",
                   detail=(document["refusal"].get("detail") or "")[:220],
                   refusal_class=document.get("refusal_class", "other"))
        return row
    if document.get("schema") != CANONICAL_SCHEMA:
        opening = document.get("opening") or {}
        row.update(stage="opening_refused",
                   detail=(opening.get("detail") or "")[:220],
                   refusal_class=opening.get("refusal_class", "other"))
        return row
    row["stage"] = "rooted"
    row["root_source"] = "rust_opening"
    row.update(opening_checkpoint(document, replay, recorded))
    # #3756: the verdict exists only here, where Rust's opening was built
    # and compared. A won-at-open capture refused before this point keeps
    # its refusal and stays eligible: there the engine has shown nothing.
    won_at_open = capture_won_at_open(replay) and "opening_checkpoint" in row
    if won_at_open:
        row["won_at_open"] = (WON_AT_OPEN_MATCH
                              if row["opening_checkpoint"] == "match"
                              else WON_AT_OPEN_MISMATCH)
    # #3820: the same judgement for a capture that stops before the first
    # input with the fight still on.
    no_input = capture_has_no_input(replay) and "opening_checkpoint" in row
    if no_input:
        row["no_recorded_input"] = (WON_AT_OPEN_MATCH
                                    if row["opening_checkpoint"] == "match"
                                    else WON_AT_OPEN_MISMATCH)
    document, row["reset_order"] = with_native_reset_order(document, replay)
    row["entry_digest"] = canonical_document.differential_digest(document)
    row["_document"] = document

    response = session.load(document)
    if "ok" in response:
        row["rust"] = "admitted"
        row["entry_digest_match"] = response["ok"]["digest"] == row["entry_digest"]
    else:
        refusal = response.get("refusal", {})
        detail = refusal.get("detail") or ""
        # The FULL blocker set, not just the first one: an admission refusal
        # carries every missing capability it found, while a boundary
        # (`unrepresentable_state`) refusal names exactly one field by
        # construction.
        missing = list(response.get("missing", []))
        row.update(rust="refused", rust_kind=refusal.get("kind"),
                   rust_detail=detail[:220], rust_missing=missing,
                   rust_class=rust_refusal_class(refusal, missing))
        return row
    if won_at_open or no_input:
        # No recorded input, so no line to replay, whatever admission said.
        return row

    # #3820: the `.run` fact is offered only to a fight whose opening agreed,
    # so an opening mismatch stays a failure whatever the run did next.
    abandoned = (upload_sidecar_record(spath).get(RUN_ABANDONED_KEY) is True
                 and row.get("opening_checkpoint") == "match")
    try:
        line = replay_recorded_line(session, document, replay,
                                    run_abandoned=abandoned)
    except CaptureTruncated as exc:
        row.update(truncated_row_fields(row, exc))
        row.update(power_check_fields(row, exc.power_mismatch,
                                      exc.powers_not_compared))
        return row
    except LineDiverged as exc:
        row.update(human="diverged",
                   human_detail=f"t{exc.turn} {exc.check}: {exc.detail}"[:220],
                   human_class=f"diverged:{exc.check}",
                   human_step=exc.step)
        row.update(divergence_checkpoint_verdict(row, exc))
        row.update(power_check_fields(row, exc.power_mismatch,
                                      exc.powers_not_compared))
        return row
    except Exception as exc:  # noqa: BLE001 - a transport fault is reported
        row.update(human="error",
                   human_detail=f"{type(exc).__name__}: {exc}"[:220],
                   human_class=f"error:{type(exc).__name__}")
        return row
    terminal = line["terminal"]
    row.update(human="exact", turns=terminal["turn"],
               action_count=len(line["actions"]), hp=terminal["hp"],
               over=terminal["over"], won=terminal["won"],
               nonrepresentative_uids=line["nonrepresentative_uids"],
               native_checkpoints=line["native_checkpoints"])
    row["_line"] = line
    if line.get("cancelled_inputs"):
        row["cancelled_inputs"] = line["cancelled_inputs"]

    row.update(power_check_fields(row, line["power_mismatch"],
                                  line.get("powers_not_compared", ())))
    row.update(certification_verdict(row, line, powers_verdict))
    return row


#: Why a capture can never be certified, whatever the engine does (#3421).
#: The census headline is certified / eligible, and eligible is every fight
#: less these. A reason is set only on positive evidence from the capture
#: itself. A real combat the harness fails to pair or name an encounter
#: for stays eligible, so the failure shows in the headline.
UNUSABLE_NO_COMBAT = "no_combat_in_capture"
UNUSABLE_TRUNCATED = "capture_truncated"
#: #3756: a fight won before any player input (`capture_won_at_open`) has no
#: line to certify. The census compares Rust's opening with the capture's one
#: checksum instead, and records the result as the row's `won_at_open`. Only
#: a match leaves the eligible count; a mismatch is an engine failure and
#: stays in it.
UNUSABLE_WON_AT_OPEN = "won_at_open"
WON_AT_OPEN_MATCH = "opening_match"
WON_AT_OPEN_MISMATCH = "opening_mismatch"
#: #3820: a capture that stops before the first player input with the fight
#: still on (`capture_has_no_input`) has no line either. It is judged the
#: same way, on its one checksum, under the row's `no_recorded_input`
#: (`WON_AT_OPEN_MATCH` / `WON_AT_OPEN_MISMATCH`); only a match is excluded.
UNUSABLE_NO_INPUT = "no_recorded_input"
#: #3820: the capture stops because the player abandoned the run inside the
#: fight, and everything it does hold agreed (`_run_abandoned_mid_combat`).
UNUSABLE_RUN_ABANDONED = "run_abandoned"
#: The `_upload_` sidecar key `import-uploads` sets, to true and only then,
#: for a fight `upload_run_abandoned` names.
RUN_ABANDONED_KEY = "run_abandoned_at_fight"
#: #4294: a debug console command may have run during the fight
#: (`debug_command_window`). In singleplayer it leaves no event in the
#: capture, so a disagreement cannot be told from an engine defect and an
#: agreement does not show the recorded line was all that happened. The
#: fight is out of the eligible count either way, is never certified, and
#: never seeds a fixture.
UNUSABLE_DEBUG_COMMAND = "debug_command_used"
#: #4318: the capture's state was rewound mid-fight (`capture_rewound`). What
#: the recorded line did to the game is not what the capture's checkpoints
#: show, so the fight is out on the same terms.
UNUSABLE_REWOUND = "capture_rewound"


def capture_holds_no_combat(replay: Dict[str, Any]) -> bool:
    """True when the capture recorded no combat at all: no event, no checksum.

    A combat capture always carries both: the recorded actions, and the
    native checksum every completed action writes. A capture with neither
    is a watcher copy taken at a node that held no fight (#3421).
    """
    return not replay.get("events") and not replay.get("checksums")


def capture_won_at_open(replay: Dict[str, Any]) -> bool:
    """True when the fight was won before the player could act (#3756).

    The capture holds no recorded input and exactly one checksum, the opening
    checkpoint, and in it the player lives and no enemy does: the roster died
    inside turn one's start (a Fur Coat roster at 1 HP under a turn-start
    damage relic is the observed case). There is no line to replay, so the
    fight can never certify; what the capture does carry is the opening
    state, and the census compares that (`WON_AT_OPEN_*`).

    A capture archived on turn one with an enemy alive has the same shape
    otherwise and is not this. Pets (Osty, relic pets) are the player's, not
    enemies, as in the truncation rule's `_native_combat_live`.
    """
    checks = replay.get("checksums") or []
    if replay.get("events") or len(checks) != 1:
        return False
    if checks[0].get("context") != OPENING_CHECKPOINT:
        return False
    creatures = (checks[0].get("full_state") or {}).get("creatures")
    if not isinstance(creatures, list):
        return False
    pets = ("OSTY", WUPPY_MONSTER_ID) + RELIC_PET_MONSTER_IDS
    players = [c for c in creatures if c.get("player_id") is not None
               and c.get("monster_id") is None]
    enemies = [c for c in creatures if c.get("monster_id")
               and c.get("player_id") is None
               and c.get("monster_id") not in pets]
    return (bool(players) and all(c.get("current_hp", 0) > 0 for c in players)
            and not any(c.get("current_hp", 0) > 0 for c in enemies))


def capture_has_no_input(replay: Dict[str, Any]) -> bool:
    """True when the capture stops before the first input of a live fight.

    No recorded event and exactly one checksum, the opening checkpoint, with
    a living player and a living enemy in it (#3820). A fight cannot end
    from there without an input the replay records (at the least an end
    turn), so the capture is incomplete on its own evidence, whatever came
    next: the file was archived on turn one, the run was abandoned there, or
    the combat was ended from outside the replay. It is `capture_won_at_open`
    with the enemy alive, and like it there is no line to replay; the census
    compares Rust's opening with the one checksum.

    A second checksum of any kind, or any event, is not this shape.
    """
    checks = replay.get("checksums") or []
    if replay.get("events") or len(checks) != 1:
        return False
    return (checks[0].get("context") == OPENING_CHECKPOINT
            and _native_combat_live(checks[0]))


def with_unusable_capture(row: Dict[str, Any],
                          replay: Dict[str, Any]) -> Dict[str, Any]:
    """A capture-pairing row, marked unusable when its capture holds no combat.

    Only `unpaired` and `no_encounter` rows come here. A pairing failure
    whose capture does hold a combat is left unmarked: it is a harness gap,
    and it stays in the eligible count (#3421).
    """
    if capture_holds_no_combat(replay):
        row["unusable"] = UNUSABLE_NO_COMBAT
    return row


def unusable_reason(row: Dict[str, Any]) -> Optional[str]:
    """Why this fight is out of the eligible count, or None when it is in.

    A truncated capture (#3277) is real but incomplete, so it can never
    certify. A row with an `unusable` mark holds no combat. A fight won
    before any input (#3756) is out once its opening matched the capture,
    and so is one whose capture stops before the first input (#3820). A
    capture that stops because the run was abandoned in the fight (#3820) is
    truncated too, under its own reason: that one rests on the `.run`.
    A fight a debug console command may have run in (#4294) is out whatever
    the rest of its row says.
    """
    if row.get("debug_command_window"):
        return UNUSABLE_DEBUG_COMMAND
    if row.get("capture_rewound"):
        return UNUSABLE_REWOUND
    if row.get("human") == "truncated":
        return (UNUSABLE_RUN_ABANDONED
                if row.get("truncation_shape") == TRUNCATED_RUN_ABANDONED
                else UNUSABLE_TRUNCATED)
    if row.get("won_at_open") == WON_AT_OPEN_MATCH:
        return UNUSABLE_WON_AT_OPEN
    if row.get("no_recorded_input") == WON_AT_OPEN_MATCH:
        return UNUSABLE_NO_INPUT
    return row.get("unusable")


def truncated_row_fields(row: Dict[str, Any],
                         exc: CaptureTruncated) -> Dict[str, Any]:
    """The census fields of a capture that stops mid-fight (#3277).

    `human = truncated`, `human_class = capture_truncated`: its own class,
    out of the engine-divergence bucket, and never a `lockstep` verdict — a
    partial line is not a certified fight. `prefix_lockstep` says what the
    checkpoints the capture does carry said: `prefix_agrees` when the
    opening and every completed-action checkpoint agreed (the truncation
    rule requires the latter), `checkpoint_mismatch` when the opening did
    not, `no_native_checkpoints` never (the rule needs a checkpoint).
    """
    out: Dict[str, Any] = {
        "human": "truncated", "human_class": "capture_truncated",
        "human_detail": f"t{exc.turn} {exc.check}: {exc.detail}"[:220],
        "human_step": exc.step,
        "truncation_shape": exc.shape,
        "native_checkpoints_before_truncation": exc.native_checkpoints,
    }
    if row.get("opening_checkpoint") != "match":
        out.update(prefix_lockstep="checkpoint_mismatch",
                   prefix_mismatch_step=0,
                   prefix_mismatch_detail=row.get("opening_checkpoint_detail"))
    else:
        out["prefix_lockstep"] = "prefix_agrees"
    return out


def power_check_fields(row: Dict[str, Any],
                       power_mismatch: Optional[Dict[str, Any]],
                       not_compared: Any = ()) -> Dict[str, Any]:
    """The player-power comparison of a replayed line, as typed row fields.

    `power_check` is `match` when every compared checkpoint's hero powers
    agree with Rust's player, `mismatch` at the first that does not, and
    `no_native_checkpoints` for a capture without them. Whatever the
    verdict, `player_powers_not_compared` names every native power the
    comparison left out at any checkpoint it read (#3764: a power whose only
    hook runs after the combat, which Rust carries no state for); the key is
    absent when it left none out, so `match` beside it reads "every power
    that could be compared agrees". On a mismatch
    `power_mismatch_step` is that checkpoint's step (the opening is 0),
    `player_powers` every disagreeing row there (`{"class", "power",
    "native", "rust"}`), and `power_mismatch_class` / `power_mismatch_power`
    the first row's, for tallies. For a diverged line this covers the
    checkpoints before the divergence.
    """
    if not row.get("checksummed"):
        return {"power_check": "no_native_checkpoints"}
    left_out = sorted(set(not_compared)
                      | set(row.get("opening_powers_not_compared") or ()))
    out: Dict[str, Any] = (
        {"player_powers_not_compared": left_out} if left_out else {})
    if row.get("opening_power_mismatches"):
        step, rows = 0, row["opening_power_mismatches"]
    elif power_mismatch is not None:
        step, rows = power_mismatch["step"], power_mismatch["mismatches"]
    else:
        return dict(out, power_check="match")
    return dict(out, power_check="mismatch", power_mismatch_step=step,
                power_mismatch_class=rows[0]["class"],
                power_mismatch_power=rows[0]["power"],
                player_powers=rows)


def _power_detail(row: Dict[str, Any]) -> str:
    first = row["player_powers"][0]
    if first["class"] in ("amount", "instances"):
        return (f"recorded replay differs from native player powers: "
                f"{first['power']} native {first['native']} "
                f"rust {first['rust']}")
    return (f"recorded replay cannot compare native player power "
            f"{first['power']} ({first['class']})")


def certification_verdict(row: Dict[str, Any],
                          line: Dict[str, Any],
                          powers_verdict: bool = POWERS_VERDICT_DEFAULT
                          ) -> Dict[str, Any]:
    """The lockstep fields for an exactly replayed line.

    Certified (`lockstep_ok`) means the opening AND every completed-action
    checkpoint agree with the game. A capture without checkpoints — or whose
    checksums hold no completed-action state, so nothing was compared — is
    measured and named `no_native_checkpoints`, never certified vacuously.
    With `powers_verdict`, a player-power disagreement (`row["power_check"]`)
    is a checkpoint mismatch too, at whichever step disagreed first.
    """
    if not row.get("checksummed"):
        return {"lockstep": "no_native_checkpoints", "lockstep_step": 0}
    power_step = (row.get("power_mismatch_step")
                  if powers_verdict and row.get("power_check") == "mismatch"
                  else None)
    if row.get("opening_checkpoint") != "match":
        return {"lockstep": "checkpoint_mismatch", "lockstep_step": 0,
                "lockstep_detail": row.get("opening_checkpoint_detail")}
    if power_step is not None and (
            line["checkpoint_mismatch"] is None
            or power_step < line["checkpoint_mismatch"]["step"]):
        return {"lockstep": "checkpoint_mismatch",
                "lockstep_step": power_step,
                "lockstep_detail": _power_detail(row)}
    if line["checkpoint_mismatch"] is not None:
        return {"lockstep": "checkpoint_mismatch",
                "lockstep_step": line["checkpoint_mismatch"]["step"],
                "lockstep_detail": line["checkpoint_mismatch"]["detail"]}
    if not line["native_checkpoints"]:
        return {"lockstep": "no_native_checkpoints", "lockstep_step": 0}
    return {"lockstep": "lockstep_ok", "lockstep_step": len(line["actions"])}


def checkpoint_mismatch_field(detail: Optional[str]) -> str:
    """The state field a checkpoint mismatch names, from its message.

    `rust_replay.check_native_snapshot` raises `recorded replay differs from
    native <field>` (`player powers: ...` names `player_powers`; a power it
    cannot compare is `power_not_projected` or
    `power_instances_not_projected`, #3029); anything else (a missing or misattributed checkpoint,
    a pet, an unmodeled RNG row) is `other`, never guessed.
    """
    text = detail or ""
    if "cannot compare native player power" in text:
        return ("power_instances_not_projected"
                if "power_instances_not_projected" in text
                else "power_not_projected")
    marker = "differs from native "
    if marker in text:
        return (text.split(marker, 1)[1].split(":", 1)[0].strip()
                .replace(" ", "_") or "other")
    if "checkpoint action identity" in text:
        return "action_identity"
    if "checkpoint missing" in text:
        return "checkpoint_missing"
    return "other"


def divergence_checkpoint_verdict(row: Dict[str, Any],
                                  exc: LineDiverged) -> Dict[str, Any]:
    """What the native checkpoints said about a line BEFORE it diverged (#3025).

    New fields beside the divergence, never a `lockstep` verdict: that name
    stays the certification of a completed line. `pre_divergence_lockstep`
    is `checkpoint_mismatch` when the opening or any completed-action
    checkpoint before the divergence disagreed with the game — step, field
    and detail of the first one — `no_mismatch_before_divergence` when every
    checkpoint reached agreed, and `no_native_checkpoints` for a capture
    without them. The same precedence as `certification_verdict`: the
    opening checkpoint is step 0.
    """
    if not row.get("checksummed"):
        return {"pre_divergence_lockstep": "no_native_checkpoints"}
    out: Dict[str, Any] = {
        "native_checkpoints_before_divergence": exc.native_checkpoints}
    if row.get("opening_checkpoint") != "match":
        step, detail = 0, row.get("opening_checkpoint_detail")
    elif exc.checkpoint_mismatch is not None:
        step = exc.checkpoint_mismatch["step"]
        detail = exc.checkpoint_mismatch["detail"]
    else:
        out["pre_divergence_lockstep"] = "no_mismatch_before_divergence"
        return out
    out.update(pre_divergence_lockstep="checkpoint_mismatch",
               pre_divergence_mismatch_step=step,
               pre_divergence_mismatch_field=checkpoint_mismatch_field(detail),
               pre_divergence_mismatch_detail=detail)
    return out


#: The in-memory payload a census row carries only for the fixture writers
#: (`seed`, `add`): the root document and the replayed line.
FIXTURE_PAYLOAD_KEYS = ("_document", "_line")


def drop_fixture_payload(row: Dict[str, Any]) -> Dict[str, Any]:
    """`row` without the documents only a fixture writer reads (#3756).

    The census verdict is complete without them (`census_json` already
    leaves every `_` key out of the file), and over a large corpus they are
    most of what the rows hold.
    """
    for key in FIXTURE_PAYLOAD_KEYS:
        row.pop(key, None)
    return row


def run_census(captures: pathlib.Path, binary: pathlib.Path,
               progress: bool = False,
               powers_verdict: bool = POWERS_VERDICT_DEFAULT,
               keep_fixture_payload: bool = True) -> Dict[str, Any]:
    """Walk the whole corpus and return rows plus an aggregate summary.

    One capture is decoded at a time (`discover_fights`). A caller that only
    reports the census passes `keep_fixture_payload=False`; `seed` needs the
    payload and keeps the default.
    """
    state = discover_fights(captures)
    session = EngineSession(binary)
    rows: List[Dict[str, Any]] = []
    crashed: List[Dict[str, Any]] = []
    started = time.time()
    try:
        for index, (key, capture) in enumerate(
                sorted(state["fights"].items())):
            # Decoded here, one fight at a time, and released with the loop
            # variable: `discover_fights` already decoded this file once.
            replay = mcr_parser.decode(capture)
            try:
                row = census_row(key, capture, replay, state, session,
                                 binary, powers_verdict=powers_verdict)
                rows.append(row if keep_fixture_payload
                            else drop_fixture_payload(row))
            except (RuntimeError, BrokenPipeError) as exc:
                # The engine process died on this fight (a panic or a stack
                # overflow, not a refusal). Name the fight, start a fresh
                # process, and carry on: one crash must not hide the corpus.
                crashed.append({"seed": key[0], "node": key[-1],
                                "capture": str(capture),
                                "error": str(exc)[:120]})
                print(f"  ENGINE CRASHED: seed {key[0]} node {key[-1]} "
                      f"{capture.name}", file=sys.stderr, flush=True)
                session.close()
                session = EngineSession(binary)
            if progress and (index + 1) % 50 == 0:
                print(f"  {index + 1}/{len(state['fights'])} "
                      f"({time.time() - started:.0f}s)", file=sys.stderr,
                      flush=True)
    finally:
        session.close()
    return {
        "captures": str(captures),
        "crashed": crashed,
        "build": BUILD_ID,
        "root_with": "rust_opening",
        "powers_verdict": powers_verdict,
        "saves_scanned": state["saves"],
        "captures_skipped": state["skipped"],
        "seconds": round(time.time() - started, 1),
        "rows": rows,
        "summary": census_summary(rows),
    }


def _tally(rows: List[Dict[str, Any]], key: str) -> Dict[str, int]:
    counts: Dict[str, int] = {}
    for row in rows:
        value = row.get(key)
        if value is None:
            continue
        counts[str(value)] = counts.get(str(value), 0) + 1
    return dict(sorted(counts.items(), key=lambda item: (-item[1], item[0])))


def census_summary(rows: List[Dict[str, Any]]) -> Dict[str, Any]:
    """Aggregate one census."""
    rooted = [r for r in rows if r.get("stage") == "rooted"]
    admitted = [r for r in rooted if r.get("rust") == "admitted"]
    exact = [r for r in admitted if r.get("human") == "exact"]
    # #4294, #4318: a fight a debug command may have run in, or a rewound
    # one, certifies nothing, so `certified` never exceeds `eligible`.
    certified = [r for r in admitted if r.get("lockstep") == "lockstep_ok"
                 and not not_the_games_play(r)]
    checksummed = [r for r in rooted if r.get("checksummed")]
    missing: Dict[str, int] = {}
    for row in rooted:
        for item in row.get("rust_missing", []) or []:
            missing[item] = missing.get(item, 0) + 1
    drifting: Dict[str, int] = {}
    for row in checksummed:
        for field in row.get("opening_counter_drift", []) or []:
            drifting[field] = drifting.get(field, 0) + 1
    excluded = _tally([{"reason": unusable_reason(r)} for r in rows], "reason")
    return {
        "fights": len(rows),
        # #3421: the headline is certified / eligible. Eligible is every
        # fight less the captures that can never certify, whose reasons are
        # counted in `excluded_unusable`.
        "certified": len(certified),
        # #4294: every checkpoint agreed, and the fight is still not counted.
        "lockstep_ok_in_debug_command_window": sum(
            1 for r in admitted if r.get("lockstep") == "lockstep_ok"
            and r.get("debug_command_window")),
        # #4318: the same for a rewound capture. One that agrees at every
        # checkpoint is the sign of a false mark, so it is counted in sight.
        "lockstep_ok_in_rewound_capture": sum(
            1 for r in admitted if r.get("lockstep") == "lockstep_ok"
            and r.get("capture_rewound")
            and not r.get("debug_command_window")),
        "eligible": len(rows) - sum(excluded.values()),
        "excluded_unusable": excluded,
        "stages": _tally(rows, "stage"),
        "entry_refusal_classes": _tally(
            [r for r in rows if r.get("stage") in
             ("entry_refused", "entry_error")], "refusal_class"),
        "opening_refusal_classes": _tally(
            [r for r in rows if r.get("stage") == "opening_refused"],
            "refusal_class"),
        "rooted": len(rooted),
        "opening_checkpoints": _tally(rooted, "opening_checkpoint"),
        # #3756: fights won before any input, by what their one checksum
        # said about Rust's opening.
        "won_at_open": _tally(rooted, "won_at_open"),
        # #3820: captures that stop before the first input, the same way.
        "no_recorded_input": _tally(rooted, "no_recorded_input"),
        # I6: the unspliced opening's consumed counters against the capture's.
        "opening_counters_checked": len(checksummed),
        "opening_counters_match": sum(
            1 for r in checksummed if r.get("opening_counters_match")),
        "opening_counter_drift_streams": dict(
            sorted(drifting.items(), key=lambda item: (-item[1], item[0]))),
        "rust_admitted": len(admitted),
        "rust_refusal_classes": _tally(rooted, "rust_class"),
        "rust_missing_capabilities": dict(
            sorted(missing.items(), key=lambda item: (-item[1], item[0]))),
        "human": _tally(admitted, "human"),
        # A truncated capture (#3277) is counted apart, never as a divergence.
        "human_divergence_classes": _tally(
            [r for r in admitted if r.get("human") != "truncated"],
            "human_class"),
        "human_exact_characters": _tally(exact, "character"),
        "lockstep": _tally(admitted, "lockstep"),
        # #3025: a diverged line's checkpoints before the divergence.
        "lockstep_before_divergence": _tally(
            [r for r in admitted if r.get("human") == "diverged"],
            "pre_divergence_lockstep"),
        # #3277: captures archived mid-fight, out of the divergence bucket.
        "capture_truncated": sum(
            1 for r in admitted if r.get("human") == "truncated"),
        "capture_truncated_shapes": _tally(
            [r for r in admitted if r.get("human") == "truncated"],
            "truncation_shape"),
        "lockstep_before_truncation": _tally(
            [r for r in admitted if r.get("human") == "truncated"],
            "prefix_lockstep"),
        "checkpoint_mismatch_before_divergence_fields": _tally(
            [r for r in admitted
             if r.get("pre_divergence_lockstep") == "checkpoint_mismatch"],
            "pre_divergence_mismatch_field"),
        # Every fight a native checkpoint proves wrong, certifiable or not.
        "checkpoint_mismatch_known": sum(
            1 for r in admitted
            if r.get("lockstep") == "checkpoint_mismatch"
            or r.get("pre_divergence_lockstep") == "checkpoint_mismatch"),
        "native_checkpoints_validated": sum(
            r.get("native_checkpoints", 0) for r in exact),
        "lockstep_characters": _tally(certified, "character"),
        "lockstep_encounters": _tally(certified, "encounter"),
        # #3029: the player-power comparison, reported beside `lockstep`.
        "power_check": _tally(
            [r for r in admitted if r.get("human") == "exact"], "power_check"),
        "power_check_before_divergence": _tally(
            [r for r in admitted if r.get("human") == "diverged"],
            "power_check"),
        "power_mismatch_classes": _tally(admitted, "power_mismatch_class"),
        "power_mismatch_powers": _tally(admitted, "power_mismatch_power"),
        "lockstep_ok_with_power_mismatch": sum(
            1 for r in certified if r.get("power_check") == "mismatch"),
        # #3764: powers the comparison leaves out, by name, per fight.
        "powers_not_compared": dict(sorted(
            collections.Counter(
                name for r in admitted
                for name in r.get("player_powers_not_compared") or ()
            ).items(), key=lambda item: (-item[1], item[0]))),
        "lockstep_ok_with_powers_not_compared": sum(
            1 for r in certified if r.get("player_powers_not_compared")),
    }


def census_headline(summary: Dict[str, Any]) -> str:
    """`**certified / eligible: C / E** (P%)`, the census headline (#3421)."""
    certified = summary.get("certified", 0)
    eligible = summary.get("eligible", 0)
    share = f" ({100 * certified / eligible:.1f}%)" if eligible else ""
    return f"**certified / eligible: {certified} / {eligible}**{share}"


def census_excluded_line(summary: Dict[str, Any]) -> str:
    """The unusable captures left out of the eligible count, by reason."""
    excluded = summary.get("excluded_unusable") or {}
    reasons = ", ".join(f"`{name}` {count}"
                        for name, count in excluded.items())
    return (f"excluded as unusable captures: {sum(excluded.values())}"
            + (f" ({reasons})" if reasons else ""))


def census_markdown(census: Dict[str, Any]) -> str:
    """The standing "done per encounter" report, as a pasteable table."""
    summary = census["summary"]
    stages = summary["stages"]
    lines: List[str] = []
    lines.append(f"### Real-fight census — `{census['captures']}`, "
                 f"build {census['build']}")
    lines.append("")
    lines.append("Every root is Rust's own opening (`sts-sim entry --save "
                 "--opening`), unspliced; every recorded line is replayed by "
                 "Rust and certified against the capture's native "
                 "checkpoints (#1282, #2999).")
    lines.append("")
    lines.append(census_headline(summary))
    lines.append("")
    lines.append(census_excluded_line(summary))
    lines.append("")
    lines.append("| stage | fights |")
    lines.append("|---|---:|")
    lines.append(f"| unique {census['build']} fights | {summary['fights']} |")
    lines.append(f"| no encounter derivable / unpaired | "
                 f"{stages.get('no_encounter', 0) + stages.get('unpaired', 0)} |")
    lines.append(f"| Rust entry refusals | "
                 f"{stages.get('entry_refused', 0) + stages.get('entry_error', 0)} |")
    lines.append(f"| Rust opening refusals | "
                 f"{stages.get('opening_refused', 0)} |")
    lines.append(f"| Rust builds the root | {summary['rooted']} |")
    lines.append(f"| opening matches the capture's first checkpoint | "
                 f"{summary['opening_checkpoints'].get('match', 0)} / "
                 f"{summary['opening_counters_checked']} |")
    won = summary.get("won_at_open") or {}
    if won:
        lines.append(f"| won before any player input: opening matches its "
                     f"one checkpoint (not certifiable, #3756) | "
                     f"{won.get(WON_AT_OPEN_MATCH, 0)} / "
                     f"{sum(won.values())} |")
    unplayed = summary.get("no_recorded_input") or {}
    if unplayed:
        lines.append(f"| capture stops before the first input: opening "
                     f"matches its one checkpoint (not certifiable, #3820) | "
                     f"{unplayed.get(WON_AT_OPEN_MATCH, 0)} / "
                     f"{sum(unplayed.values())} |")
    lines.append(f"| **Rust admits the root** | "
                 f"**{summary['rust_admitted']}** |")
    lines.append(f"| human line replays exactly through Rust | "
                 f"{summary['human'].get('exact', 0)} |")
    lines.append(f"| capture ends mid-fight (truncated, uncertified, "
                 f"#3277) | {summary.get('capture_truncated', 0)} |")
    abandoned = (summary.get("capture_truncated_shapes") or {}).get(
        TRUNCATED_RUN_ABANDONED, 0)
    if abandoned:
        lines.append(f"| of those, the run was abandoned inside the fight "
                     f"(#3820) | {abandoned} |")
    lines.append(f"| **certified: every native checkpoint agrees** | "
                 f"**{summary['certified']}** |")
    in_window = summary.get("lockstep_ok_in_debug_command_window", 0)
    if in_window:
        lines.append(f"| every checkpoint agrees, but a debug command may "
                     f"have run (#4294, not certified) | {in_window} |")
    in_rewound = summary.get("lockstep_ok_in_rewound_capture", 0)
    if in_rewound:
        lines.append(f"| every checkpoint agrees, but the capture was "
                     f"rewound (#4318, not certified) | {in_rewound} |")
    lines.append(f"| completed-action checkpoints validated | "
                 f"{summary['native_checkpoints_validated']} |")
    lines.append(f"| certified, but player powers disagree (#3029) | "
                 f"{summary['lockstep_ok_with_power_mismatch']} |")
    lines.append(f"| certified, with a player power not compared (#3764) | "
                 f"{summary.get('lockstep_ok_with_powers_not_compared', 0)} |")
    lines.append(f"| native checkpoint mismatch (exact lines + before a "
                 f"divergence) | "
                 f"{summary['lockstep'].get('checkpoint_mismatch', 0)} + "
                 f"{summary['lockstep_before_divergence'].get('checkpoint_mismatch', 0)}"
                 f" = {summary['checkpoint_mismatch_known']} |")
    lines.append("")

    def table(title: str, counts: Dict[str, int], head: str) -> None:
        if not counts:
            return
        lines.append(f"**{title}**")
        lines.append("")
        lines.append(f"| {head} | fights |")
        lines.append("|---|---:|")
        for name, count in list(counts.items())[:12]:
            lines.append(f"| `{name}` | {count} |")
        lines.append("")

    table("Rust entry refusals", summary["entry_refusal_classes"], "class")
    table("Rust opening refusals", summary["opening_refusal_classes"], "class")
    table("Opening counter drift (unspliced)",
          summary["opening_counter_drift_streams"], "stream")
    table("Rust root refusals", summary["rust_refusal_classes"], "class")
    table("Rust missing capabilities (full blocker set, rooted fights)",
          summary["rust_missing_capabilities"], "missing")
    table("Human-line divergences", summary["human_divergence_classes"],
          "class")
    table("Lockstep verdicts", summary["lockstep"], "verdict")
    table("Checkpoints before a line divergence",
          summary["lockstep_before_divergence"], "verdict")
    table("Checkpoint mismatch before a divergence, by field",
          summary["checkpoint_mismatch_before_divergence_fields"], "field")
    table("Player-power mismatch classes (#3029)",
          summary["power_mismatch_classes"], "class")
    table("Player-power mismatches, first power",
          summary["power_mismatch_powers"], "power")
    table("Player powers not compared: post-combat only, no Rust state "
          "(#3764)", summary.get("powers_not_compared") or {}, "power")
    table("Certified characters", summary["lockstep_characters"], "character")
    table("Certified encounters", summary["lockstep_encounters"], "encounter")
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# Fixtures: sim/v0.111.0/eval/
# ---------------------------------------------------------------------------


def categories_for(row: Dict[str, Any], kind: str) -> List[str]:
    """Category tags for one fixture (#2048, amended 2026-09-05).

    `human` — the baseline tag that licenses a "solver vs human" statement —
    goes only on fights whose ascension makes the comparison meaningful. That
    is A9/A10 for every character (Sean, 2026-09-23, #2915; it was A10
    Ironclad only while the other characters' captures were low-ascension).
    Every fixture carries its ascension, so a low-A gap can never be reported
    as a baseline.
    """
    tags = [f"multi:{row['character']}"]
    if row.get("node_type") in ("monster", "elite", "boss"):
        tags.append(f"node:{row['node_type']}")
    if kind == "refusal":
        facet = refusal_facet(row) or {}
        tags.append("refusal")
        if facet.get("surface"):
            tags.append(f"refusal:{facet['surface']}")
        if facet.get("class"):
            tags.append(f"class:{facet['class']}")
    else:
        turns = row.get("turns") or 0
        if turns <= 3:
            tags.append("short")
        if turns >= 5:
            tags.append("long")
        if row.get("potions"):
            tags.append("potions")
        if row.get("won") is False and row.get("over"):
            tags.append("death")
        if (row.get("ascension") or 0) >= SEED_MIN_ASCENSION:
            tags.append("human")
    if row.get("rust") == "admitted":
        tags.append("solvable")
    if row.get("lockstep") == "lockstep_ok":
        tags.append("certified")
    return sorted(set(tags))


#: The refusal surfaces a fixture can name, in pipeline order. The last four
#: `python-*` names are the frozen-oracle surfaces the tree seeded before #2999
#: records; nothing writes them any more.
REFUSAL_SURFACES = (
    "capture-pairing", "rust-entry", "rust-opening", "rust-load",
    "rust-line", "rust-lockstep",
)


def refusal_facet(row: Dict[str, Any]) -> Optional[Dict[str, Any]]:
    """The single refusal this fight is a fixture FOR.

    A fight can refuse on more than one surface; the earliest surface in the
    pipeline is the one that stops the fight, so that is the one the fixture
    records — and the census keeps the rest.
    """
    if not_the_games_play(row):
        # #4294, #4318: a debug command may have run, or the capture was
        # rewound, so the fight is no fixture on any surface.
        return None
    if row.get("stage") in ("no_encounter", "unpaired"):
        return {"surface": "capture-pairing", "class": row["stage"],
                "kind": None,
                "detail": row.get("detail")
                or f"{row['stage']} for map node type {row.get('node_type')!r}",
                "missing": []}
    if row.get("stage") in ("entry_refused", "entry_error"):
        return {"surface": "rust-entry", "class": row.get("refusal_class"),
                "kind": None, "detail": row.get("detail"), "missing": []}
    if row.get("stage") == "opening_refused":
        return {"surface": "rust-opening", "class": row.get("refusal_class"),
                "kind": None, "detail": row.get("detail"), "missing": []}
    if row.get("rust") == "refused":
        return {"surface": "rust-load", "class": row.get("rust_class"),
                "kind": row.get("rust_kind"), "detail": row.get("rust_detail"),
                "missing": row.get("rust_missing") or []}
    if row.get("human") == "truncated":
        # A capture archived mid-fight (#3277) refuses on no engine surface:
        # it is excluded from the seed set, neither a line nor a refusal.
        return None
    if row.get("human") in ("diverged", "error"):
        return {"surface": "rust-line", "class": row.get("human_class"),
                "kind": None, "detail": row.get("human_detail"), "missing": []}
    lockstep = row.get("lockstep")
    if lockstep and lockstep != "lockstep_ok":
        return {"surface": "rust-lockstep", "class": lockstep,
                "kind": None,
                "detail": row.get("lockstep_detail")
                or f"{lockstep} after {row.get('lockstep_step')} actions",
                "missing": []}
    return None


def fixture_documents(row: Dict[str, Any], kind: str) -> Dict[str, Any]:
    """The files one fixture owns, keyed by file name.

    These are the JSON documents: the canonical entry, the sha256 provenance
    of the pair it came from, and the recorded line. The pair itself is
    written beside them by `write_fixture` (`STORED_PAIR`, #3592).
    """
    if row.get("debug_command_window"):
        raise EvalRefusal(
            f"{row['id']}: a debug console command may have run in this "
            "fight; it is neither a line nor a refusal fixture (#4294)")
    if row.get("capture_rewound"):
        raise EvalRefusal(
            f"{row['id']}: the capture's state was rewound mid-fight; it is "
            "neither a line nor a refusal fixture (#4318)")
    provenance = {
        "schema": PROVENANCE_SCHEMA,
        "build": BUILD_ID,
        "seed": row["seed"],
        "node": row["node"],
        "encounter": row.get("encounter"),
        "node_type": row.get("node_type"),
        "character": row["character"],
        "ascension": row["ascension"],
        "capture_sha256": row["capture_sha256"],
        "save_sha256": row.get("save_sha256"),
        "entry_digest": row.get("entry_digest"),
        # The capture carries the opening checkpoint the root was compared
        # with (never spliced into it since #2999).
        "checksummed": row.get("checksummed"),
    }
    if row.get("encounter_source"):
        provenance["encounter_source"] = row["encounter_source"]
    if row.get("entry_input"):
        # The save is an upload's capture run, rooted with `--capture-run`.
        provenance["entry_input"] = row["entry_input"]
    files: Dict[str, Any] = {"provenance.json": provenance}
    if row.get("human") == "truncated":
        raise EvalRefusal(
            f"{row['id']}: the capture stops mid-fight ({row.get('human_detail')}); "
            "a truncated capture is neither a line nor a refusal fixture (#3277)")
    if kind == "line":
        if not row.get("_line") or not row.get("_document"):
            raise EvalRefusal(f"{row['id']}: no exact human line to record")
        files["entry.canonical.json"] = row["_document"]
        line = row["_line"]
        files["human_line.json"] = {
            "schema": HUMAN_LINE_SCHEMA,
            "entry_digest": row["entry_digest"],
            "turns": row["turns"],
            # The canonical wire action list, plus the engine's own
            # `differential_digest` after each one: that per-step pin is what
            # lets the Rust replay test re-check a line with no capture on
            # disk.
            "actions": line["actions"],
            "step_digests": line["step_digests"],
            "terminal": line["terminal"],
        }
    else:
        facet = refusal_facet(row)
        if not facet or not facet.get("detail") or not facet.get("class"):
            raise EvalRefusal(
                f"{row['id']}: no refusal to record on any surface")
        files["refusal.json"] = dict(facet, schema=REFUSAL_SCHEMA,
                                     stage=row["stage"])
        if row.get("_document"):
            files["entry.canonical.json"] = row["_document"]
    return files


def manifest_entry(row: Dict[str, Any], kind: str,
                   files: Dict[str, Any]) -> Dict[str, Any]:
    entry = {
        "id": row["id"],
        "kind": kind,
        "categories": categories_for(row, kind),
        "files": sorted(list(files) + stored_pair_names(row)),
        "seed": row["seed"],
        "node": row["node"],
        "encounter": row.get("encounter"),
        "character": row["character"],
        "ascension": row["ascension"],
        "entry_digest": row.get("entry_digest"),
        "rust_root": row.get("rust"),
        "rust_refusal_class": row.get("rust_class"),
        "lockstep": row.get("lockstep"),
    }
    if kind == "line":
        entry.update(
            turns=row["turns"],
            actions=row["action_count"],
            terminal_hp=row["hp"],
            won=row["won"],
        )
    else:
        entry["refusal_class"] = files["refusal.json"]["class"]
        entry["refusal_surface"] = files["refusal.json"]["surface"]
        entry["refusal_detail"] = files["refusal.json"]["detail"]
    return entry


def write_fixture(row: Dict[str, Any], kind: str,
                  eval_dir: pathlib.Path) -> Dict[str, Any]:
    """Write one fixture directory and return its manifest entry.

    Refuses (I5) rather than writing a partial fixture: `fixture_documents`
    raises before anything is created. The capture pair the row was built
    from is stored beside the documents (#3592).
    """
    files = fixture_documents(row, kind)
    entry = manifest_entry(row, kind, files)
    pair = {name: row[source].read_bytes() for name, source in (
        (CAPTURE_FILE, "_capture_path"), (SAVE_FILE, "_save_path"))
        if name in entry["files"]}
    directory = eval_dir / "fights" / row["id"]
    directory.mkdir(parents=True, exist_ok=True)
    for name in sorted(directory.iterdir()):
        if name.name not in entry["files"]:
            name.unlink()
    for name, document in files.items():
        (directory / name).write_text(
            json.dumps(document, indent=1, sort_keys=False) + "\n",
            encoding="utf-8")
    for name, data in pair.items():
        write_stored(directory / name, data)
    return entry


def write_manifest(entries: List[Dict[str, Any]], summary: Dict[str, Any],
                   eval_dir: pathlib.Path) -> Dict[str, Any]:
    categories: Dict[str, List[str]] = {}
    for entry in entries:
        for tag in entry["categories"]:
            categories.setdefault(tag, []).append(entry["id"])
    manifest = {
        "schema": MANIFEST_SCHEMA,
        "build": BUILD_ID,
        "generated_by": "sim/v0.115.0/engine/tools/eval_suite.py",
        "consent": (
            "Sean's own fights, published with their raw capture pairs "
            "(#3592). Fixtures carry opaque ids; each capture.mcr.gz and "
            "entry.save.gz is the file its provenance sha256 names."),
        "census": summary,
        "categories": {name: sorted(ids)
                       for name, ids in sorted(categories.items())},
        "fights": sorted(entries, key=lambda entry: entry["id"]),
    }
    eval_dir.mkdir(parents=True, exist_ok=True)
    (eval_dir / "manifest.json").write_text(
        json.dumps(manifest, indent=1) + "\n", encoding="utf-8")
    return manifest


SEED_LINE_TARGET = 27
#: The suite holds A9/A10 fights only (Sean, 2026-09-23, #2915): a low-A human
#: line is too easy a target to say anything about solver quality, and the
#: A0-A1 Defect set hid a review-search weakness a single A10 run exposed.
SEED_MIN_ASCENSION = 9
#: Certified fights are taken per (character, encounter) up to this many, so a
#: character with hundreds of A10 hallway captures cannot crowd out the bosses
#: and elites the breadth policy exists for.
SEED_CERTIFIED_PER_ENCOUNTER = 3


def _line_facets(row: Dict[str, Any]) -> List[str]:
    """The coverage axes one fixture contributes (breadth, not frequency)."""
    turns = row.get("turns") or 0
    facets = [
        f"character:{row['character']}",
        f"encounter:{row.get('encounter')}",
        f"node:{row.get('node_type')}",
        f"turns:{turns}",
        f"ascension:{row.get('ascension')}",
        f"rust:{row.get('rust')}",
        f"rust_class:{row.get('rust_class')}",
    ]
    if row.get("potions"):
        facets.append("potions")
    if row.get("won") is False:
        facets.append("death")
    return facets


def content_kinds(document: Optional[Dict[str, Any]]) -> set:
    """The card, enchantment, relic, potion and monster kinds a root holds.

    This is what a certified fixture certifies beyond its encounter, so the
    per-encounter cap never drops the only fixture exercising a kind (#2915).
    """
    document = document or {}
    kinds = set()
    for pile in (document.get("piles") or {}).values():
        for card in pile or ():
            kinds.add(f"card:{card.get('id')}")
            if card.get("enchantment"):
                kinds.add(f"enchantment:{card['enchantment']}")
    player = document.get("player") or {}
    kinds.update(f"relic:{relic}" for relic in player.get("relics_entering") or ())
    kinds.update(f"potion:{potion}" for potion in player.get("potions") or ()
                 if potion)
    kinds.update(f"monster:{monster.get('kind')}"
                 for monster in document.get("monsters") or ())
    return kinds


def select_line_rows(rooted: List[Dict[str, Any]],
                     target: int = SEED_LINE_TARGET,
                     prefer: frozenset = frozenset()) -> List[Dict[str, Any]]:
    """The seed set policy (#2048): breadth over frequency, never usage weight.

    In order, and deterministic at every step:

    1. Fights whose recorded line is certified (every native checkpoint
       agrees): every one already in the tree (`prefer`), then new ones up to
       `SEED_CERTIFIED_PER_ENCOUNTER` per (character, encounter), then any further certified fight whose root holds a card,
       enchantment, relic, potion or monster kind no fixture so far certifies
       (`content_kinds`).
    2. Every recorded death. They are rare, and a suite of wins would report a
       solver-versus-human gap the corpus cannot support.
    3. Quotas: every boss and elite encounter per character that the corpus
       can supply at all (certified first, #2915); at least five fights with
       potions in the belt; at least one per character and per node kind.
    4. A greedy fill to `target`, each step taking the candidate that adds the
       most unseen coverage facets (character, encounter, node kind, turn
       count, ascension, Rust admission class, potions, death), ties broken by
       the opaque id so the set is reproducible.
    """
    exact = [row for row in rooted
             if row.get("human") == "exact" and row.get("_line")
             # #4294, #4318: nor is a fight a debug command may have run
             # in, or a rewound one.
             and not not_the_games_play(row)]
    # Fixtures already in the tree come first wherever the policy has a
    # choice (the per-encounter cap, the quotas, the greedy fill), so a
    # re-seed replaces a fixture only when it must (#2915 follow-up: the
    # id-ordered cap swapped ten still-certified fixtures for lower-id twins).
    exact.sort(key=lambda row: (row["id"] not in prefer, row["id"]))
    chosen: Dict[str, Dict[str, Any]] = {}

    def take(row: Dict[str, Any]) -> None:
        chosen.setdefault(row["id"], row)

    def certified(row: Dict[str, Any]) -> bool:
        return row.get("lockstep") == "lockstep_ok"

    per_encounter: Dict[Tuple[str, str], int] = {}
    for row in exact:
        group = (row["character"], str(row.get("encounter")))
        # A committed certified fixture stays while it certifies; the cap
        # limits only what a re-seed adds, so the suite a solver is measured
        # on changes only when it must.
        if certified(row) and (row["id"] in prefer or per_encounter.get(
                group, 0) < SEED_CERTIFIED_PER_ENCOUNTER):
            per_encounter[group] = per_encounter.get(group, 0) + 1
            take(row)
    certified_kinds: set = set()
    for row in chosen.values():
        certified_kinds |= content_kinds(row.get("_document"))
    for row in exact:
        if certified(row) and row["id"] not in chosen:
            new_kinds = content_kinds(row.get("_document")) - certified_kinds
            if new_kinds:
                certified_kinds |= new_kinds
                take(row)
    for row in exact:
        if row.get("won") is False:
            take(row)

    def quota(predicate, minimum: int) -> None:
        have = sum(1 for row in chosen.values() if predicate(row))
        for row in exact:
            if have >= minimum:
                return
            if row["id"] in chosen or not predicate(row):
                continue
            take(row)
            have += 1

    for node in ("boss", "elite"):
        groups = sorted({(row["character"], str(row.get("encounter")))
                         for row in exact if row.get("node_type") == node})
        for character, encounter in groups:
            def same(row, c=character, e=encounter, n=node):
                return (row["character"] == c and row.get("node_type") == n
                        and str(row.get("encounter")) == e)
            quota(lambda row, same=same: same(row) and certified(row), 1)
            quota(same, 1)
    quota(lambda row: bool(row.get("potions")), 5)
    for character in sorted({row["character"] for row in exact}):
        quota(lambda row, c=character: row["character"] == c, 1)
    for node in sorted({str(row.get("node_type")) for row in exact}):
        quota(lambda row, n=node: str(row.get("node_type")) == n, 1)

    seen: set = set()
    for row in chosen.values():
        seen.update(_line_facets(row))
    while len(chosen) < target:
        best = None
        best_score = -1
        for row in exact:
            if row["id"] in chosen:
                continue
            score = len(set(_line_facets(row)) - seen)
            if score > best_score:
                best, best_score = row, score
        if best is None:
            break
        seen.update(_line_facets(best))
        take(best)
    return [chosen[key] for key in sorted(chosen)]


def select_seed_rows(rows: List[Dict[str, Any]],
                     prefer: frozenset = frozenset()) -> List[Tuple[Dict[str, Any], str]]:
    """Line fixtures by the policy above, plus one fixture per refusal class.

    Refusal classes are taken across every surface — capture pairing, Rust
    entry, opening, load, line replay and lockstep — because the eval set has
    to be able to say what the engine refuses as precisely as what it plays
    (#2048: the refusal-path fixtures).

    Both halves see only fights at or above `SEED_MIN_ASCENSION`.
    """
    chosen: Dict[str, Tuple[Dict[str, Any], str]] = {}
    rows = [row for row in rows
            if (row.get("ascension") or 0) >= SEED_MIN_ASCENSION]
    rooted = [row for row in rows if row.get("stage") == "rooted"]
    for row in select_line_rows(rooted, prefer=prefer):
        chosen[row["id"]] = (row, "line")

    refusals: Dict[str, Dict[str, Any]] = {}
    for row in sorted(rows, key=lambda r: r["id"]):
        if row["id"] in chosen:
            continue
        facet = refusal_facet(row)
        if not facet or not facet.get("class") or not facet.get("detail"):
            continue
        refusals.setdefault(f"{facet['surface']}/{facet['class']}", row)
    for row in refusals.values():
        chosen[row["id"]] = (row, "refusal")
    return [chosen[key] for key in sorted(chosen)]


def explicit_fixtures(eval_dir: pathlib.Path) -> Dict[str, Dict[str, Any]]:
    """Manifest entries `add` landed with an explicit encounter, by id.

    The census cannot reproduce these: their save carries no room kind, and
    the encounter came from capture/run evidence on the `add` command line
    (`encounter_source: explicit_capture_pair`). `seed` therefore keeps them
    as they are, subject to the same ascension floor, rather than deleting
    what it cannot re-derive (#2915: it had silently dropped Insatiable
    `f143c7e6993ed27c`, which the search suites name). Their node and
    baseline tags follow `categories_for`.
    """
    path = eval_dir / "manifest.json"
    if not path.is_file():
        return {}
    kept = {}
    for entry in json.loads(path.read_text())["fights"]:
        provenance = eval_dir / "fights" / entry["id"] / "provenance.json"
        if not provenance.is_file():
            continue
        recorded = json.loads(provenance.read_text())
        if (recorded.get("encounter_source") != "explicit_capture_pair"
                or (entry.get("ascension") or 0) < SEED_MIN_ASCENSION):
            continue
        tags = set(entry["categories"])
        if recorded.get("node_type") in ("monster", "elite", "boss"):
            tags.add(f"node:{recorded['node_type']}")
        if entry.get("kind") == "line":
            tags.add("human")
        kept[entry["id"]] = dict(entry, categories=sorted(tags))
    return kept


def seed_eval_set(census: Dict[str, Any],
                  eval_dir: pathlib.Path) -> Dict[str, Any]:
    explicit = explicit_fixtures(eval_dir)
    manifest_path = eval_dir / "manifest.json"
    prefer = frozenset(
        entry["id"] for entry in json.loads(manifest_path.read_text())["fights"]
    ) if manifest_path.is_file() else frozenset()
    selection = [(row, kind) for row, kind in select_seed_rows(census["rows"], prefer)
                 if row["id"] not in explicit]
    fights_dir = eval_dir / "fights"
    keep = {row["id"] for row, _ in selection} | set(explicit)
    if fights_dir.is_dir():
        for directory in sorted(fights_dir.iterdir()):
            if directory.is_dir() and directory.name not in keep:
                for path in sorted(directory.iterdir()):
                    path.unlink()
                directory.rmdir()
    entries = [write_fixture(row, kind, eval_dir) for row, kind in selection]
    entries.extend(explicit.values())
    manifest = write_manifest(entries, census["summary"], eval_dir)
    refresh_coverage(eval_dir, census["rows"])
    return manifest


def refresh_coverage(eval_dir: pathlib.Path,
                     rows: Optional[List[Dict[str, Any]]] = None) -> None:
    """Regenerate the committed coverage artifacts after a manifest write.

    Only for the committed tree: a scratch `--eval-dir` has no artifacts to
    keep fresh. `rows` is the census the tree was seeded from, which re-measures
    the grid's captured / not-captured split; without it (`add`) the committed
    split is carried forward (`eval/eval_coverage.py`).
    """
    if eval_dir.resolve() != EVAL_DIR.resolve():
        return
    sys.path.insert(0, str(EVAL_DIR))
    import eval_coverage  # noqa: PLC0415 - lives beside the fixtures it reads
    eval_coverage.write(rows)


def index_by_sha(captures: pathlib.Path,
                 patterns: Tuple[str, ...] = ("*/*.mcr", "*/*.save"),
                 ) -> Dict[str, pathlib.Path]:
    """`sha256 -> path` over the capture files a fixture's provenance names.

    Explicitly added captures may use descriptive names; identity is the
    SHA, not the watcher's filename convention. `verify` locates a fixture's
    pair through this one index (so did the roster-pin generator until #2999
    froze those pins, #2787).
    """
    by_sha: Dict[str, pathlib.Path] = {}
    for pattern in patterns:
        for path in sorted(captures.glob(pattern)):
            by_sha.setdefault(sha256_file(path), path)
    return by_sha


UPLOAD_ARCHIVE_DEFAULT = (pathlib.Path.home() / "Library" / "Application Support"
                          / "SlayTheSpire2" / "relay_the_spire_uploader"
                          / "review_provenance")
RUN_HISTORY_DEFAULT = (pathlib.Path.home() / "Library" / "Application Support"
                       / "SlayTheSpire2" / "steam")
UPLOADS_SUBDIR = "uploads"


def _upload_records(run_dir: pathlib.Path) -> List[Dict[str, Any]]:
    """One archived run's provenance records, in capture order.

    The uploader names archive files with a timestamp prefix and assigns
    `capture_index` in that sorted order (ReviewProvenanceCapture), which is
    what `analyze_bundle` needs to choose between save/quit retries.
    """
    records = []
    for index, path in enumerate(sorted(run_dir.glob("*.json"))):
        record = json.loads(path.read_text())
        record.setdefault("capture_index", index)
        records.append(record)
    return records


COMBAT_ROOM_TYPES = ("monster", "elite", "boss")


def upload_combat_room(point: Dict[str, Any], fight: Any,
                       ) -> Tuple[Optional[str], Optional[str]]:
    """`(room type, None)` for the combat an upload's `.run` node names, or
    `(None, skip reason)` (#3756).

    The room type is what `sts-sim entry --node-type` takes. A fight at a
    monster, elite or boss map point is that type. A fight at an `unknown`
    point (`relay_parser` calls it `event`) is not: the point either rolled a
    plain combat room (`rooms == [monster]`) or hosts an event that starts a
    fight (`rooms == [event, monster]`), and either way the combat reaches the
    opening under its own room's type (`entry/node.rs`, `map_point_type`). The
    watcher census reads that room from a LATER save's `pre_finished_room`,
    which an upload does not have; the `.run` node records the same room, with
    the encounter it fought, and `review_provenance._encounter_matches` has
    already required the capture's first checkpoint to hold only that
    encounter's monsters.

    So an `unknown` point is imported when its `.run` node names exactly one
    combat room and that room is the fight `relay_parser` parsed. A node with
    no combat room, or with several (nothing would say which one a capture
    recorded), is skipped by name.
    """
    if fight.node_type in COMBAT_ROOM_TYPES:
        return fight.node_type, None
    if fight.node_type != "event":
        return None, f"node_type_{fight.node_type}"
    combats = [room for room in point.get("rooms") or []
               if isinstance(room, dict)
               and room.get("room_type") in COMBAT_ROOM_TYPES]
    if len(combats) != 1:
        return None, f"event_node_names_{len(combats)}_combat_rooms"
    if combats[0].get("model_id") != fight.encounter_id:
        return None, "event_node_room_is_not_the_parsed_fight"
    return combats[0]["room_type"], None


def upload_run_abandoned(raw_run: Dict[str, Any], node_index: int,
                         fight: Any) -> bool:
    """Whether the `.run` says the player abandoned the run at this fight.

    Three facts of the run file, all required (#3820): `was_abandoned` is
    true; the fight's node is the last map point the run reached; and
    `killed_by_encounter` names the fight's encounter. The game sets the
    first from `RunManager.IsAbandoned`, which only `AbandonInternal` raises
    (`<AbandonInternal>d__216::MoveNext`, v0.111.0 RVA 0x30b4c0,
    IL_0066-0067).

    They place the abandon at the fight's node, not inside the fight: a run
    abandoned at the rewards of a fight it had just won records the same
    three (the site corpus has two, both complete captures). Whether the
    fight was still on is the capture's to say, and the census asks it
    (`_run_abandoned_mid_combat`).

    The census cannot see the run file: it reads the capture, and the
    capture of an abandoned fight simply stops. So the import, which already
    pairs the capture with its `.run`, carries the answer in the sidecar.
    """
    points = [point for act in raw_run.get("map_point_history") or []
              for point in act]
    return (raw_run.get("was_abandoned") is True
            and node_index == len(points) - 1
            and bool(fight.encounter_id)
            and raw_run.get("killed_by_encounter") == fight.encounter_id)


def upload_sidecar(point: Dict[str, Any], fight: Any, kind: str,
                   run_abandoned: bool = False) -> Dict[str, Any]:
    """The `_upload_` sidecar for one imported fight.

    `encounter` and `node_type` are what `derive_encounter` returns. A fight
    at an `unknown` map point also records that point type and the event room
    beside the combat, if the node has one: its capture run is the node-entry
    snapshot, taken before the event ran. `run_abandoned`
    (`upload_run_abandoned`) adds `RUN_ABANDONED_KEY`, and only when true, so
    every other sidecar is what it was.
    """
    sidecar = {"encounter": fight.encounter_id, "node_type": kind,
               "entry_input": CAPTURE_RUN_INPUT,
               "source": "uploaded .run (#2915)"}
    if run_abandoned:
        sidecar[RUN_ABANDONED_KEY] = True
    if fight.node_type == "event":
        sidecar["map_point_type"] = point.get("map_point_type")
        sidecar["event"] = next(
            (room.get("model_id") for room in point.get("rooms") or []
             if isinstance(room, dict) and room.get("room_type") == "event"),
            None)
    return sidecar


def import_uploads(archive: pathlib.Path, history: pathlib.Path,
                   captures: pathlib.Path) -> Dict[str, Any]:
    """Write the mod uploader's archived fights into the corpus (#2915).

    This is the `add --upload` source #2048 planned. Each fight the review
    pipeline would resolve (`review_provenance.analyze_bundle` over the
    archive plus the run's `.run`) is written under `captures/uploads/` as a
    watcher-shaped triple:

    * `_mcr_<sha>.mcr`, the capture's exact bytes;
    * `_save_<sha>.save`, the capture run `rust_review.replay_capture_run`
      builds, the same input prod reviews root with `--capture-run`;
    * `_upload_<sha>.json`, the `.run` fight's encounter. `derive_encounter`
      reads it, and its presence makes `entry_input` choose `--capture-run`.

    `census` and `seed` then treat an upload like any other capture, and
    `verify` finds it by sha256. Nothing is guessed: a fight is skipped, by
    name, when its provenance does not resolve, when the adapter rejects its
    entry projection, when its `.run` node does not name exactly one combat
    room (`upload_combat_room`), or when the watcher corpus already holds a
    capture of the same fight.
    """
    import review_provenance  # noqa: PLC0415 - the review pipeline's resolver
    import rust_review  # noqa: PLC0415

    out = captures / UPLOADS_SUBDIR
    runs: Dict[Tuple[Any, Any], pathlib.Path] = {}
    for path in sorted(history.glob("**/history/*.run")):
        try:
            raw = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        runs.setdefault((raw.get("seed"), raw.get("start_time")), path)
    watcher = {
        key for key, path in discover_fights(captures)["fights"].items()
        if path.parent != out}

    written: List[Dict[str, Any]] = []
    skipped: Dict[str, int] = {}

    def skip(reason: str) -> None:
        skipped[reason] = skipped.get(reason, 0) + 1

    for run_dir in sorted(p for p in archive.iterdir() if p.is_dir()):
        records = _upload_records(run_dir)
        if not records:
            continue
        identity = None
        for record in records:
            try:
                replay_run = review_provenance._decode_mcr(
                    review_provenance._mcr_bytes(record))["run"]
            except Exception:  # noqa: BLE001 - analyze_bundle names it below
                continue
            identity = (replay_run["rng"]["seed"], replay_run["start_time"])
            break
        run_path = runs.get(identity) if identity else None
        if run_path is None:
            skip("run_file_missing" if identity else "no_decodable_capture")
            continue
        raw_run = json.loads(run_path.read_text())
        points = [point for act in raw_run.get("map_point_history") or []
                  for point in act]
        provenance = review_provenance.analyze_bundle(
            raw_run, {"schema_version": 2, "fights": records})
        for issue in provenance.issues:
            if issue.reason == "replay_decode_failed":
                skip(issue.reason)
        for index, fight in enumerate(provenance.fights):
            if fight.replay is None:
                skip("no_capture")
                continue
            if fight.tier != "provenance_resolved":
                skip(fight.tier)
                continue
            try:
                run, parsed, capture_run = rust_review.replay_capture_run(
                    run_path, index, fight.replay, fight.entry,
                    build=BUILD_ID)
            except (ValueError, KeyError, TypeError, NotImplementedError) as exc:
                skip(f"translation_refused: {type(exc).__name__}")
                continue
            point = (points[parsed.node_index]
                     if 0 <= parsed.node_index < len(points) else {})
            kind, reason = upload_combat_room(point, parsed)
            if kind is None:
                skip(reason)
                continue
            node = global_node_index(capture_run)
            key = (capture_run["rng"]["seed"], capture_run["start_time"], node)
            if key in watcher:
                skip("watcher_capture_exists")
                continue
            capture = review_provenance._mcr_bytes(
                next(r for r in records
                     if r.get("capture_index") == fight.capture_index))
            digest = hashlib.sha256(capture).hexdigest()[:12]
            stem = f"{key[0]}-{node:03d}"
            out.mkdir(parents=True, exist_ok=True)
            (out / f"{stem}_mcr_{digest}.mcr").write_bytes(capture)
            save_path = out / f"{stem}_save_{digest}.save"
            save_path.write_text(json.dumps(capture_run, indent=1) + "\n",
                                 encoding="utf-8")
            upload_sidecar_path(save_path).write_text(json.dumps(
                upload_sidecar(point, parsed, kind, upload_run_abandoned(
                    raw_run, parsed.node_index, parsed)), indent=1) + "\n",
                encoding="utf-8")
            written.append({"id": fixture_id(*key), "character": run.character,
                            "node_type": kind,
                            "map_point_type": point.get("map_point_type"),
                            "encounter": parsed.encounter_id})
    return {"archive": str(archive), "out": str(out), "written": written,
            "skipped": dict(sorted(skipped.items()))}


@contextlib.contextmanager
def fixture_pairs(eval_dir: pathlib.Path,
                  captures: Optional[pathlib.Path] = None):
    """Yield `locate(fixture id, provenance) -> (capture, entry save | None)`.

    With no `captures` the pair is the one stored beside the fixture,
    unpacked into a scratch directory that lives as long as the context
    (#3592). With a corpus directory it is found there by sha256, as it was
    before the pairs were stored. Either way `locate` raises `EvalRefusal`
    naming what is missing or wrong, and an unpaired-capture fixture, which
    records no `save_sha256`, has no save.
    """
    if captures is None:
        with tempfile.TemporaryDirectory(prefix="sts-eval-pairs-") as scratch:
            yield lambda fixture, provenance: materialize_pair(
                eval_dir / "fights" / fixture, provenance,
                pathlib.Path(scratch))
        return
    by_sha = index_by_sha(captures)

    def locate(_fixture: str, provenance: Dict[str, Any]):
        capture = by_sha.get(provenance.get("capture_sha256") or "")
        if capture is None:
            raise EvalRefusal(f"capture not in {captures}")
        save_path = None
        if provenance.get("save_sha256"):
            save_path = by_sha.get(provenance["save_sha256"])
            if save_path is None:
                raise EvalRefusal(f"entry save not in {captures}")
        return capture, save_path

    yield locate


def _recorded_encounter(provenance: Dict[str, Any], explicit: bool,
                        ) -> Optional[Tuple[str, str]]:
    """A fixture's recorded (encounter, node type), for one of two readers.

    `explicit` asks for the `add --encounter` override, present only on a
    fixture that was added with one. Otherwise it is the fallback a stored
    pair needs when its save cannot name the fight (`census_row`).
    """
    is_explicit = provenance.get("encounter_source") == "explicit_capture_pair"
    if explicit != is_explicit or not provenance.get("encounter"):
        return None
    return provenance["encounter"], provenance.get("node_type")


def run_fixture_census(eval_dir: pathlib.Path, binary: pathlib.Path,
                       progress: bool = False,
                       powers_verdict: bool = POWERS_VERDICT_DEFAULT,
                       ) -> Dict[str, Any]:
    """The census over the fixtures' own stored capture pairs (#3592).

    Each fixture's `capture.mcr.gz` and `entry.save.gz` are checked against
    the sha256 pair in its `provenance.json`, then walked through
    `census_row`, the same code the corpus census runs: Rust's entry and
    opening, the recorded line, and every native checkpoint the capture
    carries. Nothing is read from the fixture's `entry.canonical.json` or
    `human_line.json`, so the verdict is the game's checksums against the
    engine, not the engine against its own stored output.

    `fixture_check` compares the result with the manifest: every fixture
    must reach the `lockstep` verdict the manifest records, and a stored
    file that is missing or the wrong bytes is a problem, never a skip.
    """
    manifest = json.loads((eval_dir / "manifest.json").read_text())
    rows: List[Dict[str, Any]] = []
    problems: List[str] = []
    saves = 0
    started = time.time()
    session = EngineSession(binary)
    try:
        with fixture_pairs(eval_dir) as locate:
            for index, entry in enumerate(manifest["fights"]):
                provenance = json.loads((eval_dir / "fights" / entry["id"]
                                         / "provenance.json").read_text())
                try:
                    capture, save_path = locate(entry["id"], provenance)
                    row, _kind = pair_row(
                        capture, save_path, binary, session,
                        encounter_override=_recorded_encounter(provenance, True),
                        encounter_recorded=_recorded_encounter(provenance, False),
                        run_saves=[], powers_verdict=powers_verdict)
                except EvalRefusal as exc:
                    problems.append(f"{entry['id']}: {exc}")
                    continue
                saves += save_path is not None
                rows.append(row)
                if row["id"] != entry["id"]:
                    problems.append(f"{entry['id']}: the stored capture is "
                                    f"fight {row['id']}")
                elif row.get("lockstep") != entry.get("lockstep"):
                    problems.append(
                        f"{entry['id']}: lockstep {row.get('lockstep')}, "
                        f"the manifest records {entry.get('lockstep')}")
                if progress and (index + 1) % 50 == 0:
                    print(f"  {index + 1}/{len(manifest['fights'])} "
                          f"({time.time() - started:.0f}s)", file=sys.stderr,
                          flush=True)
    finally:
        session.close()
    summary = census_summary(rows)
    return {
        "captures": "stored fixture pairs",
        "build": BUILD_ID,
        "root_with": "rust_opening",
        "powers_verdict": powers_verdict,
        "saves_scanned": saves,
        "captures_skipped": {},
        "seconds": round(time.time() - started, 1),
        "rows": rows,
        "summary": summary,
        "fixture_check": {
            "fixtures": len(manifest["fights"]),
            "manifest_certified": sum(
                1 for entry in manifest["fights"]
                if entry.get("lockstep") == "lockstep_ok"),
            "certified": summary["certified"],
            "problems": problems,
        },
    }


def fixture_check_line(check: Dict[str, Any]) -> str:
    """One line: the stored-pair census against the manifest."""
    verdict = ("reproduced" if not check["problems"]
               else f"NOT reproduced, {len(check['problems'])} problem(s)")
    return (f"stored pairs: {check['certified']} certified of "
            f"{check['fixtures']} fixtures; the manifest records "
            f"{check['manifest_certified']} certified: {verdict}")


def store_captures(eval_dir: pathlib.Path,
                   captures: pathlib.Path) -> Dict[str, Any]:
    """Store every fixture's capture pair from a corpus, found by sha256.

    The backfill for a tree written before #3592, and the repair for a
    fixture whose stored pair `verify` reports: `add` and `seed` store the
    pair themselves. It also records `entry_input` for a save that is an
    upload's capture run (its `_upload_` sidecar is beside it in the corpus)
    and lists the pair in the manifest entry's `files`. A fixture whose files
    are not in the corpus is reported by id and left as it was.
    """
    manifest_path = eval_dir / "manifest.json"
    manifest = json.loads(manifest_path.read_text())
    by_sha = index_by_sha(captures, ("**/*.mcr", "**/*.save"))
    stored: List[str] = []
    missing: List[str] = []
    raw = compressed = 0
    for entry in manifest["fights"]:
        directory = eval_dir / "fights" / entry["id"]
        provenance_path = directory / "provenance.json"
        provenance = json.loads(provenance_path.read_text())
        sources = {name: by_sha.get(provenance[key])
                   for name, key, _tag, _suffix in STORED_PAIR
                   if provenance.get(key)}
        absent = sorted(name for name, path in sources.items() if path is None)
        if absent:
            missing.append(f"{entry['id']}: no corpus file for "
                           f"{', '.join(absent)}")
            continue
        for name, source in sources.items():
            data = source.read_bytes()
            write_stored(directory / name, data)
            raw += len(data)
            compressed += (directory / name).stat().st_size
        save_source = sources.get(SAVE_FILE)
        provenance.pop("entry_input", None)
        if save_source is not None and (
                entry_input(save_source) == CAPTURE_RUN_INPUT):
            provenance["entry_input"] = CAPTURE_RUN_INPUT
        provenance_path.write_text(
            json.dumps(provenance, indent=1, sort_keys=False) + "\n",
            encoding="utf-8")
        entry["files"] = sorted(
            {name for name in entry["files"] if name.endswith(".json")}
            | set(sources))
        stored.append(entry["id"])
    manifest_path.write_text(json.dumps(manifest, indent=1) + "\n",
                             encoding="utf-8")
    return {"fixtures": len(manifest["fights"]), "stored": len(stored),
            "raw_bytes": raw, "compressed_bytes": compressed,
            "missing": missing}


def verify_fixtures(eval_dir: pathlib.Path, captures: Optional[pathlib.Path],
                    binary: pathlib.Path) -> Dict[str, Any]:
    """Re-derive every rooted fixture from its provenance through Rust.

    The capture and entry save are the pair stored beside the fixture, each
    checked against the sha256 its provenance records (`captures=None`), or
    are located in a corpus directory by that sha256 pair. They are walked
    through exactly the calls the census makes: Rust's opening, then the
    recorded line through Rust. A fixture whose canonical root, action line,
    step digests or terminal no longer reproduce is reported, never repaired.

    A fixture whose stored root no longer reproduces from Rust's opening is a
    `problem` like any other: since #2999 there is no second root builder to
    fall back to, and a tree seeded from the frozen Python root is exactly
    what this check must flag rather than excuse.
    """
    manifest = json.loads((eval_dir / "manifest.json").read_text())

    checked = 0
    lines_checked = 0
    problems: List[str] = []
    session = EngineSession(binary)
    pairs = contextlib.ExitStack()
    try:
        locate = pairs.enter_context(fixture_pairs(eval_dir, captures))
        for entry in manifest["fights"]:
            directory = eval_dir / "fights" / entry["id"]
            provenance = json.loads((directory / "provenance.json").read_text())
            try:
                capture, save_path = locate(entry["id"], provenance)
            except EvalRefusal as exc:
                problems.append(f"{entry['id']}: {exc}")
                continue
            if save_path is None:
                # An unpaired-capture fixture records exactly that: there is
                # no entry save at its node, which is the refusal it pins.
                continue
            if not (directory / "entry.canonical.json").is_file():
                continue
            checked += 1
            replay = mcr_parser.decode(capture)
            try:
                document = rust_opening_document(
                    binary, save_path, provenance["encounter"],
                    provenance["node_type"], replay["version"],
                    source=entry_input(save_path))
            except RustEntryCliError as exc:
                problems.append(f"{entry['id']}: {exc}")
                continue
            if document.get("schema") != CANONICAL_SCHEMA:
                problems.append(f"{entry['id']}: Rust no longer opens the root")
                continue
            document, _ = with_native_reset_order(document, replay)
            digest = canonical_document.differential_digest(document)
            if digest != provenance["entry_digest"]:
                problems.append(
                    f"{entry['id']}: root digest {digest} != recorded "
                    f"{provenance['entry_digest']}")
                continue
            line_path = directory / "human_line.json"
            if not line_path.is_file():
                continue
            lines_checked += 1
            recorded = json.loads(line_path.read_text())
            try:
                line = replay_recorded_line(session, document, replay)
            except LineDiverged as exc:
                problems.append(
                    f"{entry['id']}: recorded line diverged: "
                    f"{exc.check}: {exc.detail}")
                continue
            if line["actions"] != recorded["actions"]:
                problems.append(f"{entry['id']}: recorded action line changed")
            elif line["step_digests"] != recorded["step_digests"]:
                problems.append(f"{entry['id']}: recorded step digests changed")
            elif line["terminal"] != recorded["terminal"]:
                problems.append(f"{entry['id']}: recorded terminal state changed")
    finally:
        session.close()
        pairs.close()
    return {"fixtures": len(manifest["fights"]), "rooted_checked": checked,
            "lines_checked": lines_checked, "problems": problems}


#: Files whose content is compared as one value: a canonical root, and a
#: recorded line's per-action lists. A difference names the file or field,
#: without printing the value.
_BULK_FIELDS = frozenset({
    "entry.canonical.json", "human_line.json.actions",
    "human_line.json.step_digests", "human_line.json.terminal"})


def _label_value(value: Any) -> str:
    text = json.dumps(value, sort_keys=True)
    return text if len(text) <= 160 else text[:157] + "..."


def _field_differences(where: str, committed: Dict[str, Any],
                       current: Dict[str, Any]) -> List[str]:
    out = []
    for key in sorted(set(committed) | set(current)):
        name = f"{where}.{key}"
        if key not in current:
            out.append(f"{name}: committed {_label_value(committed[key])}, "
                       "not written from the census")
        elif key not in committed:
            out.append(f"{name}: missing, census says "
                       f"{_label_value(current[key])}")
        elif committed[key] != current[key]:
            if name in _BULK_FIELDS:
                out.append(f"{name}: changed")
            else:
                out.append(f"{name}: committed "
                           f"{_label_value(committed[key])} != census "
                           f"{_label_value(current[key])}")
    return out


def label_differences(entry: Dict[str, Any], files: Dict[str, Any],
                      row: Dict[str, Any], kind: str) -> List[str]:
    """Every way one committed fixture differs from what `add` writes (#3270).

    `entry` is the fixture's manifest entry and `files` its committed
    documents by file name; `row` and `kind` are `pair_row`'s for the same
    capture pair. The expected fixture comes from `fixture_documents` and
    `manifest_entry`, the functions `add` and `seed` write with, so there is
    one definition of what a fixture says: kind, categories, `rust_root`,
    `rust_refusal_class`, `lockstep`, `entry_digest`, the refusal's
    class/surface/detail, the turns/actions/HP/won summary, and every file.

    One kind choice is `seed`'s rather than `add`'s: `seed` records a fight
    whose line replays but whose checkpoints disagree as a `rust-lockstep`
    refusal. A committed refusal therefore stays a refusal while the census
    still names one; a fight that now certifies is a difference.
    """
    if (kind == "line" and entry.get("kind") == "refusal"
            and refusal_facet(row) is not None):
        kind = "refusal"
    try:
        expected_files = fixture_documents(row, kind)
    except EvalRefusal as exc:
        return [f"census row cannot be written as a {kind} fixture: {exc}"]
    expected = manifest_entry(row, kind, expected_files)
    out = _field_differences("manifest", entry, expected)
    for name in sorted(set(files) | set(expected_files)):
        if name not in expected_files:
            out.append(f"{name}: committed, not written from the census")
        elif name not in files:
            out.append(f"{name}: missing, the census writes it")
        elif name in _BULK_FIELDS:
            if files[name] != expected_files[name]:
                out.append(f"{name}: changed")
        else:
            out.extend(_field_differences(name, files[name],
                                          expected_files[name]))
    return out


def verify_labels(eval_dir: pathlib.Path, captures: Optional[pathlib.Path],
                  binary: pathlib.Path) -> Dict[str, Any]:
    """Compare every fixture with what `add` writes from the census (#3270).

    Unlike the digest walk in `verify_fixtures`, this covers every fixture:
    explicit-capture-pair fixtures (re-rooted with their recorded
    encounter, as `add --encounter` did), refusal fixtures with no
    `entry.canonical.json`, and unpaired captures. A difference is reported
    by fixture and field, never repaired: refresh with `add`.

    `captures=None` reads each fixture's stored pair (#3592). An event-room
    fight's encounter then comes from the fixture's own provenance, since the
    later save a corpus derives it from is not part of the pair; with a
    corpus directory it is derived from that save, as before.
    """
    manifest = json.loads((eval_dir / "manifest.json").read_text())
    run_saves = scan_saves(captures) if captures is not None else []
    checked = 0
    differences: List[str] = []
    session = EngineSession(binary)
    pairs = contextlib.ExitStack()
    try:
        locate = pairs.enter_context(fixture_pairs(eval_dir, captures))
        for entry in manifest["fights"]:
            directory = eval_dir / "fights" / entry["id"]
            files = {path.name: json.loads(path.read_text())
                     for path in sorted(directory.glob("*.json"))}
            provenance = files.get("provenance.json") or {}
            try:
                capture, save_path = locate(entry["id"], provenance)
                row, kind = pair_row(
                    capture, save_path, binary, session,
                    encounter_override=_recorded_encounter(provenance, True),
                    encounter_recorded=(
                        _recorded_encounter(provenance, False)
                        if captures is None else None),
                    run_saves=run_saves)
            except EvalRefusal as exc:
                differences.append(f"{entry['id']}: {exc}")
                continue
            checked += 1
            differences.extend(f"{entry['id']}: {text}" for text in
                               label_differences(entry, files, row, kind))
    finally:
        session.close()
        pairs.close()
    return {"fixtures": len(manifest["fights"]), "labels_checked": checked,
            "label_differences": differences}


def census_json(census: Dict[str, Any]) -> Dict[str, Any]:
    """The census without the in-memory documents the fixtures consume."""
    rows = [{key: value for key, value in row.items()
             if not key.startswith("_")} for row in census["rows"]]
    return dict(census, rows=rows)


def pair_row(capture: pathlib.Path, entry_save: Optional[pathlib.Path],
             binary: pathlib.Path, session: EngineSession, *,
             encounter_override: Optional[Tuple[str, str]] = None,
             run_saves: Optional[List[Dict[str, Any]]] = None,
             encounter_recorded: Optional[Tuple[str, str]] = None,
             powers_verdict: bool = POWERS_VERDICT_DEFAULT,
             ) -> Tuple[Dict[str, Any], str]:
    """The census row and fixture kind `add` writes for one capture pair.

    This is the single definition of "what a fixture should say": `add`
    writes it, and `verify`'s label pass (#3270) compares every committed
    fixture with it. `entry_save=None` is a capture with no entry save at its
    node, the `unpaired` row `seed` records as a capture-pairing refusal;
    the `add` command line always names a save. `run_saves` is the capture
    corpus's parsed saves (`scan_saves`), scanned from the entry save's
    corpus directory when not supplied.
    """
    replay = mcr_parser.decode(capture)
    if replay["version"] != BUILD_ID:
        raise EvalRefusal(
            f"{capture.name} is build {replay['version']}, not {BUILD_ID}")
    run = replay["run"]
    key = (run["rng"]["seed"], run["start_time"], global_node_index(run))
    first_save: Dict[Tuple[Any, Any, int], pathlib.Path] = {}
    if entry_save is not None:
        save = json.loads(entry_save.read_text())
        save_key = (save["rng"]["seed"], save["start_time"],
                    global_node_index(save))
        if save_key != key:
            raise EvalRefusal(
                f"{entry_save.name} is at {save_key}, the capture at {key}: "
                "pair a capture with the FIRST save at its own "
                "(seed, start_time, node)")
        first_save[key] = entry_save
        if run_saves is None:
            run_saves = scan_saves(entry_save.parent.parent)
    state = {
        "first_save": first_save,
        "run_saves": {(key[0], key[1]): [
            item for item in run_saves or []
            if (item["seed"], item["start_time"]) == (key[0], key[1])]},
    }
    row = census_row(key, capture, replay, state, session, binary,
                     encounter_override=encounter_override,
                     powers_verdict=powers_verdict,
                     encounter_recorded=encounter_recorded)
    return row, ("line" if row.get("_line") else "refusal")


def add_fixture(capture: pathlib.Path, entry_save: pathlib.Path,
                binary: pathlib.Path, eval_dir: pathlib.Path, *,
                encounter_override: Optional[Tuple[str, str]] = None) -> Dict[str, Any]:
    """Write ONE fixture from a capture/entry-save pair (#2048 `add`).

    Refuses rather than writing a partial fixture: a pair whose root Rust
    cannot build or admit, or whose recorded line does not replay exactly,
    becomes a refusal fixture with its class and verbatim detail, never a
    half-written line fixture.
    """
    session = EngineSession(binary)
    try:
        row, kind = pair_row(capture, entry_save, binary, session,
                             encounter_override=encounter_override)
    finally:
        session.close()
    entry = write_fixture(row, kind, eval_dir)
    manifest_path = eval_dir / "manifest.json"
    entries: List[Dict[str, Any]] = []
    summary: Dict[str, Any] = {}
    if manifest_path.is_file():
        existing = json.loads(manifest_path.read_text())
        summary = existing.get("census", {})
        entries = [item for item in existing.get("fights", [])
                   if item["id"] != entry["id"]]
    entries.append(entry)
    write_manifest(entries, summary, eval_dir)
    refresh_coverage(eval_dir)
    return entry


# ---------------------------------------------------------------------------
# Self-test: no binary, no corpus
# ---------------------------------------------------------------------------


class _ScriptedSession:
    """A diff-serve stand-in for the self-test: a tiny deterministic fight.

    One monster (uid 0, 5 HP) and a hand of Strikes (uids 0..n). A `play` of
    any Strike deals 3; the player's turn advances on `end`; the fight is
    over when the monster dies. `legal` offers ONE representative Strike (the
    lowest uid), exactly as the engine dedupes payload-identical copies.
    """

    def __init__(self, hand: int = 3, monster_hp: int = 5,
                 refuse_apply: bool = False, refuse_load: bool = False,
                 native: Optional[Dict[int, Any]] = None):
        self.hand, self.monster_hp = hand, monster_hp
        self.refuse_apply, self.refuse_load = refuse_apply, refuse_load
        self.state: Optional[Dict[str, Any]] = None
        # apply ordinal -> the `native_checkpoints` that apply reports (#3242)
        self.native, self.applies = native or {}, 0

    def _document(self) -> Dict[str, Any]:
        return json.loads(json.dumps(self.state))

    def load(self, document: Dict[str, Any]) -> Dict[str, Any]:
        if self.refuse_load:
            return {"refusal": {"kind": "selftest", "detail": "x"}}
        self.state = json.loads(json.dumps(document))
        return {"ok": {"digest": canonical_document.differential_digest(
            self.state)}}

    def ask(self, payload: Dict[str, Any]) -> Dict[str, Any]:
        cmd = payload["cmd"]
        if cmd == "project":
            return {"state": self._document()}
        if cmd == "legal":
            hand = self.state["piles"]["hand"]
            plays = [{"kind": "play", "uid": hand[0]["uid"], "target": 0}] \
                if hand else []
            return {"actions": plays + [{"kind": "end"}]}
        if cmd == "apply":
            if self.refuse_apply:
                raise ValueError("Rust replay refused: {'refusal': 'x'}")
            action = payload["action"]
            player, monster = self.state["player"], self.state["monsters"][0]
            if action["kind"] == "play":
                hand = self.state["piles"]["hand"]
                hand[:] = [c for c in hand if c["uid"] != action["uid"]]
                self.state["piles"]["discard"].append(
                    {"id": "STRIKE_IRONCLAD", "uid": action["uid"]})
                monster["hp"] = max(0, monster["hp"] - 3)
                if monster["hp"] == 0:
                    player["over"] = True
            else:
                player["turn"] = player.get("turn", 1) + 1
            out = {"digest": canonical_document.differential_digest(
                self.state)}
            if payload.get("native_checkpoints") is True:
                out["native_checkpoints"] = self.native.get(self.applies, [])
            self.applies += 1
            return out
        raise AssertionError(cmd)


def _scripted_root(hand: int = 3, monster_hp: int = 5) -> Dict[str, Any]:
    return {
        "schema": CANONICAL_SCHEMA,
        "player": {"hp": 70, "turn": 1},
        "monsters": [{"uid": 0, "kind": "SHRINKER_BEETLE", "hp": monster_hp,
                      "max_hp": monster_hp}],
        "piles": {"hand": [{"id": "STRIKE_IRONCLAD", "uid": uid}
                           for uid in range(hand)],
                  "draw": [], "discard": [], "exhaust": [], "play": []},
    }


def _scripted_replay(events: List[Dict[str, Any]],
                     hand: int = 3) -> Dict[str, Any]:
    """A decoded-capture stand-in whose deal is `hand` Strikes."""
    return {"version": BUILD_ID, "events": events, "checksums": [],
            "run": {"rng": {"seed": "SELFTEST", "counters": {"Shuffle": 0}},
                    "players": [{"deck": [{"id": "CARD.STRIKE_IRONCLAD"}]
                                 * hand}]}}


def _play(index: int, target: Optional[int] = 1) -> Dict[str, Any]:
    action = {"type": "NetPlayCardAction", "combat_card_index": index,
              "card_id": "STRIKE_IRONCLAD"}
    if target is not None:
        action["target_id"] = target
    return {"event_type": "GameAction", "action": action}


def _end(turn: int) -> Dict[str, Any]:
    return {"event_type": "GameAction",
            "action": {"type": "NetEndPlayerTurnAction", "turn_number": turn}}


def _expect_divergence(events, check: str, **session_args) -> LineDiverged:
    session = _ScriptedSession(**session_args)
    try:
        replay_recorded_line(session, _scripted_root(), _scripted_replay(events))
    except LineDiverged as exc:
        assert exc.check == check, (exc.check, exc.detail)
        return exc
    raise AssertionError(f"expected {check}")


def _native_pair() -> Tuple[Dict[str, Any], Dict[str, Any]]:
    """A canonical state and a native checkpoint that agree on every field
    `rust_replay.check_native_snapshot` compares, with an Osty and a relic
    pet on the native side."""
    streams = mcr_native._REPRESENTED_RNG_STREAMS
    state = {
        "player": {"hp": 50, "max_hp": 70, "block": 3, "energy": 2,
                   "turn": 2, "ally": ["OSTY", 4, 9], "player_weak": 2,
                   "gold": 99, "potion_slots": [None, "FIRE_POTION", None],
                   "orbs": [["FROST", None]]},
        "monsters": [{"kind": "NIBBIT", "hp": 12, "max_hp": 44, "block": 0}],
        "piles": {"hand": [{"id": "STRIKE_NECROBINDER", "upgrade": 1,
                            "uid": 0}]},
        "rng": {field: {"words": [1, 2, 3, 4], "counter": 5}
                for field in streams},
    }
    native = {
        "players": [{"energy": 2, "turn_number": 2, "gold": 99, "stars": 0,
                     "max_potion_count": 3, "potions": ["FIRE_POTION"],
                     "orbs": [{"id": "FROST_ORB", "passive": 2, "evoke": 5}],
                     "piles": [
            {"pile_type": "Hand", "cards": [
                {"card": {"id": "STRIKE_NECROBINDER", "upgrade_level": 1}}]}]}],
        "creatures": [
            {"player_id": 1, "current_hp": 50, "max_hp": 70, "block": 3,
             "powers": [{"id": "WEAK_POWER", "amount": 2}]},
            {"monster_id": "OSTY", "current_hp": 4, "max_hp": 9, "block": 0},
            {"monster_id": "BYRDPIP", "current_hp": RELIC_PET_HP,
             "max_hp": RELIC_PET_HP, "block": 0},
            {"monster_id": "NIBBIT", "current_hp": 12, "max_hp": 44,
             "block": 0}],
        "rng": {"states": {stream: [1, 2, 3, 4] for stream in streams.values()},
                "counters": {stream: 5 for stream in streams.values()}},
    }
    return state, native


def _expect_checkpoint_refusal(state, native, words: str) -> None:
    try:
        check_native_checkpoint(state, native)
    except ValueError as exc:
        assert words in str(exc), exc
        return
    raise AssertionError(f"expected a checkpoint refusal naming {words!r}")


class _RecordingSession:
    """Records requests; answers `legal` with three generic select options
    whose described uids are [5, 6], [6, 5] and [5], and `resolve_selection`
    with the one option describing the recorded uids (null when none does)."""

    DESCRIBED = [[5, 6], [6, 5], [5]]

    def __init__(self):
        self.calls: List[Dict[str, Any]] = []

    def ask(self, payload: Dict[str, Any]) -> Dict[str, Any]:
        self.calls.append(payload)
        if payload["cmd"] == "resolve_selection":
            index = next((i for i, uids in enumerate(self.DESCRIBED)
                          if uids == payload["uids"]), None)
            return {"action": None if index is None else {
                "kind": "select",
                "answer": {"kind": "option_index", "index": index}}}
        if payload["cmd"] == "legal":
            return {"actions": [
                {"kind": "select", "answer": {"kind": "option_index",
                                              "index": index}}
                for index in range(3)] + [{"kind": "end"}]}
        if payload.get("describe_selection"):
            index = payload["action"]["answer"]["index"]
            return {"digest": "d",
                    "selected_uids": [[5, 6], [6, 5], [5]][index]}
        return {"digest": "d"}


def _card(uid: int, name: str, upgrade: int = 0,
          enchantment: Optional[list] = None) -> Dict[str, Any]:
    out: Dict[str, Any] = {"uid": uid, "id": name, "upgrade": upgrade}
    if enchantment:
        out["enchantment"] = enchantment
    return out


def _self_test_opening_pre_auto_pre(state: Dict[str, Any],
                                    native: Dict[str, Any]) -> None:
    """#3392: the opening checksum is compared against the recorded
    pre-AutoPre state, never skipped. `state` agrees with `native`; the root
    below does not (turn one's AutoPre moved a card), so a match proves the
    recorded state was the one compared."""
    replay = {"checksums": [{"context": OPENING_CHECKPOINT,
                             "full_state": native}]}
    root = json.loads(json.dumps(state))
    moved = next(pile for pile in root["piles"].values() if pile)
    root["piles"].setdefault("exhaust", []).append(moved.pop())
    before = {"kind": AFTER_PLAYER_TURN_START, "state": state}

    out = opening_checkpoint(root, replay, [before])
    assert out["opening_checkpoint"] == "match", out
    # Nothing recorded compares the root itself: `None` (not asked) and `[]`
    # (a paused SetupPlayerTurn, whose checksum is the parked root's).
    for recorded in (None, []):
        out = opening_checkpoint(root, replay, recorded)
        assert out["opening_checkpoint"] == "mismatch", (recorded, out)
        assert "card piles" in out["opening_checkpoint_detail"], out
    assert opening_checkpoint(state, replay, [])["opening_checkpoint"] \
        == "match"

    # A malformed report is the checkpoint's mismatch, by name.
    for recorded, words in (
            ([before, before], "recorded twice"),
            ([dict(before, kind="void_form_end_turn_request")],
             "unknown opening native checkpoint kind"),
            ([{"kind": AFTER_PLAYER_TURN_START, "state": None,
               "refusal": "boundary says no"}], "boundary says no"),
            ({"kind": AFTER_PLAYER_TURN_START}, "did not report")):
        out = opening_checkpoint(state, replay, recorded)
        assert out["opening_checkpoint"] == "mismatch", (words, out)
        assert words in out["opening_checkpoint_detail"], (words, out)

    # The wrapper splits; a refusal answers exactly as without the flag.
    wrapper = {"schema": OPENING_CHECKPOINTS_SCHEMA, "state": root,
               "native_checkpoints": [before]}
    assert split_opening_checkpoints(wrapper) == (root, [before])
    refused = {"schema": "sts-sim-entry-v1", "opening": {"built": False}}
    assert split_opening_checkpoints(refused) == (refused, None)


def _self_test_spanned_checkpoints() -> None:
    """#3242: a native checkpoint INSIDE one apply is compared at its own
    boundary, never skipped. The staged state agrees with the checkpoint's
    `full_state`; the scripted projection does not, so a pass proves the
    staged state was the one compared."""
    agreeing, full_state = _native_pair()
    play0 = {"context": "finished action execution PlayCardAction card: "
             "STRIKE index: 0 targetid: 1"}
    play1 = {"context": "finished action execution PlayCardAction card: "
             "STRIKE index: 1 targetid: 1"}
    hook = {"context": "finished action execution GenericHookGameAction "
            "id 0 owner 1 source  last involved "}
    hook_event = {"event_type": "HookAction", "hook_id": 0}
    ready = {"event_type": "GameAction",
             "action": {"type": "NetReadyToBeginEnemyTurnAction"}}

    def run(events, checksums, native):
        replay = _scripted_replay(events)
        replay["checksums"] = checksums
        return replay_recorded_line(_ScriptedSession(native=native),
                                    _scripted_root(), replay)

    def staged(kind, state=agreeing):
        return [{"kind": kind, "state": state}]

    # Void Form: the play's own checkpoint precedes the EndTurn it requested.
    void = staged(rust_replay.VOID_FORM_END_TURN_REQUEST)
    line = run([_play(0), _play(1)],
               [dict(play0, full_state=full_state), play1], {0: void})
    assert line["checkpoint_mismatch"] is None, line
    assert line["native_checkpoints"] == 1, line
    line = run([_play(0), _play(1)],
               [dict(play0, full_state=full_state), play1], {})
    assert line["checkpoint_mismatch"]["step"] == 1, line

    # The AutoPost dispatch: the HookAction after the end names the staged
    # state. Without it the hook checkpoint is never consumed (the Stampede
    # failure); after the enemy-turn marker a HookAction is another hook's.
    events = [_play(0), _end(1), hook_event, ready, _play(1)]
    checksums = [play0, dict(hook, full_state=full_state), play1]
    auto_post = staged(rust_replay.AUTO_POST_HOOK_FINISHED)
    line = run(events, checksums, {1: auto_post})
    assert line["checkpoint_mismatch"] is None, line
    assert line["native_checkpoints"] == 1, line
    for order, native in (
            (events, {}),
            ([_play(0), _end(1), ready, hook_event, _play(1)],
             {1: auto_post})):
        line = run(order, checksums, native)
        assert "action identity" in line["checkpoint_mismatch"]["detail"], line
    # An unclaimed state (no listener yielded) is dropped, never compared.
    line = run([_play(0), _end(1), ready, _play(1)], [play0, play1],
               {1: auto_post})
    assert line["checkpoint_mismatch"] is None, line

    # Nothing is skipped: every malformed report is a named mismatch.
    for native, words in (
            ({0: void + void}, "recorded twice"),
            ({0: staged("mystery")}, "unknown native checkpoint kind"),
            ({0: [{"kind": rust_replay.VOID_FORM_END_TURN_REQUEST,
                   "state": None, "refusal": "boundary says no"}]},
             "boundary says no"),
            ({0: None}, "did not report")):
        line = run([_play(0), _play(1)], [play0, play1], native)
        assert words in line["checkpoint_mismatch"]["detail"], (words, line)


def _label_row(**fields) -> Dict[str, Any]:
    row = {"id": "f000000000000001", "seed": "SEED", "node": 7,
           "character": "IRONCLAD", "ascension": 10, "potions": 0,
           "capture_sha256": "c" * 64, "save_sha256": "s" * 64,
           "node_type": "boss", "encounter": "ENCOUNTER.X",
           "checksummed": True}
    row.update(fields)
    return row


def _certified_row(**fields) -> Dict[str, Any]:
    line = {"actions": [{"kind": "end"}], "step_digests": ["d1"],
            "terminal": {"hp": 50, "turn": 2, "over": True, "won": True}}
    return _label_row(**dict(
        dict(stage="rooted", rust="admitted", human="exact",
             lockstep="lockstep_ok", entry_digest="e" * 64,
             turns=2, action_count=1, hp=50, over=True, won=True,
             _document={"schema": CANONICAL_SCHEMA, "root": 1}, _line=line),
        **fields))


def _committed(row: Dict[str, Any], kind: str
               ) -> Tuple[Dict[str, Any], Dict[str, Any]]:
    """A fixture as `add` wrote it, round-tripped through its JSON files."""
    files = fixture_documents(row, kind)
    entry = manifest_entry(row, kind, files)
    return (json.loads(json.dumps(entry)),
            {name: json.loads(json.dumps(doc)) for name, doc in files.items()})


def _self_test_labels() -> None:
    """`verify`'s label pass (#3270): one definition of what a fixture says."""
    # In sync: a certified line, and seed's lockstep refusal of a fight
    # whose line replays but whose checkpoints disagree.
    row = _certified_row()
    assert label_differences(*_committed(row, "line"), row, "line") == []
    mismatch = _certified_row(lockstep="checkpoint_mismatch",
                              lockstep_detail="differs from native hp")
    assert label_differences(*_committed(mismatch, "refusal"), mismatch,
                             "line") == []
    # ... and once that fight certifies, the refusal is stale.
    stale = label_differences(*_committed(mismatch, "refusal"), row, "line")
    assert "manifest.kind: committed \"refusal\" != census \"line\"" in stale, stale

    # A stale class label: the root now refuses for a different reason.
    before = _label_row(stage="rooted", rust="refused", rust_class="power",
                        rust_kind="missing_capability", rust_detail="power X",
                        rust_missing=["power:X"], entry_digest="e" * 64,
                        _document={"schema": CANONICAL_SCHEMA})
    after = dict(before, rust_class="relic", rust_detail="relic Y",
                 rust_missing=["relic:Y"])
    names = {text.split(":", 1)[0]
             for text in label_differences(*_committed(before, "refusal"),
                                           after, "refusal")}
    assert names == {"manifest.rust_refusal_class", "manifest.refusal_class",
                     "manifest.refusal_detail", "manifest.categories",
                     "refusal.json.class", "refusal.json.detail",
                     "refusal.json.missing"}, names

    # A stale explicit-capture-pair opening refusal: no entry.canonical.json,
    # so the digest walk never reaches it, and the fight now certifies.
    explicit = dict(encounter_source="explicit_capture_pair")
    refused = _label_row(stage="opening_refused",
                         refusal_class="boundary_unrepresentable",
                         detail="field z", **explicit)
    entry, files = _committed(refused, "refusal")
    assert "entry.canonical.json" not in files
    now = _certified_row(**explicit)
    out = label_differences(entry, files, now, "line")
    for expected in ("manifest.kind: committed \"refusal\" != census \"line\"",
                     "manifest.lockstep: committed null != census "
                     "\"lockstep_ok\"",
                     "entry.canonical.json: missing, the census writes it",
                     "human_line.json: missing, the census writes it",
                     "refusal.json: committed, not written from the census",
                     "provenance.json.entry_digest: committed null != census "
                     f"\"{'e' * 64}\""):
        assert expected in out, (expected, out)
    # The same fixture, still refusing identically, is in sync.
    assert label_differences(entry, files, refused, "refusal") == []
    # A census row that cannot be written at all is named, not skipped.
    assert label_differences(entry, files, _label_row(stage="rooted"),
                             "refusal")[0].startswith(
        "census row cannot be written as a refusal fixture")
    # Bulk content is named without printing it.
    moved = _certified_row()
    moved["_line"] = dict(moved["_line"], step_digests=["d2"])
    assert label_differences(*_committed(row, "line"), moved, "line") == [
        "human_line.json.step_digests: changed"]


def _boss_save(cur: Dict[str, int], second: Optional[str]) -> Dict[str, Any]:
    """A minimal act save whose map carries both boss nodes (#3426)."""
    return {"current_act_index": 0, "visited_map_coords": [cur], "acts": [{
        "saved_map": {
            "points": [{"coord": {"col": 1, "row": 1}, "type": "monster"}],
            "boss": {"coord": {"col": 3, "row": 16}, "type": "boss"},
            "second_boss": ({"coord": {"col": 3, "row": 17}, "type": "boss"}
                            if second else None)},
        "rooms": {"boss_id": "ENCOUNTER.A_BOSS", "second_boss_id": second,
                  "normal_encounter_ids": ["ENCOUNTER.N"],
                  "normal_encounters_visited": 0}}]}


def _self_test_boss_nodes() -> None:
    """The act boss and the second boss resolve from their own map keys."""
    nowhere = pathlib.Path("no-such-save")
    boss = _boss_save({"col": 3, "row": 16}, "ENCOUNTER.B_BOSS")
    assert node_type(boss) == "boss" and boss_room_slot(boss) == "boss_id"
    assert derive_encounter(boss, ("s", 0, 16), nowhere, {}) == (
        "ENCOUNTER.A_BOSS", "boss")
    second = _boss_save({"col": 3, "row": 17}, "ENCOUNTER.B_BOSS")
    assert node_type(second) == "boss"
    assert boss_room_slot(second) == "second_boss_id"
    assert derive_encounter(second, ("s", 0, 17), nowhere, {}) == (
        "ENCOUNTER.B_BOSS", "boss")
    # An ordinary point still reads `points`; an absent second boss matches
    # nothing, and a boss kind off every boss node refuses by name.
    plain = _boss_save({"col": 1, "row": 1}, None)
    assert node_type(plain) == "monster" and boss_room_slot(plain) is None
    assert derive_encounter(plain, ("s", 0, 1), nowhere, {}) == (
        "ENCOUNTER.N", "monster")
    off_map = _boss_save({"col": 3, "row": 17}, None)
    assert node_type(off_map) is None and boss_room_slot(off_map) is None
    try:
        next_encounter(off_map, "boss")
    except EvalRefusal as exc:
        assert "saved_map.second_boss" in str(exc)
    else:
        raise AssertionError("a boss kind off every boss node must refuse")


def self_test() -> None:
    """Every census branch that needs no binary and no corpus."""
    # 1. The registry pin against boundary.rs, and the type-strict walk.
    assert derive_rust_only_slots() == tuple(sorted(
        RUST_ONLY_PROVENANCE_SLOTS)), (
        "RUST_ONLY_PROVENANCE_SLOTS and boundary.rs's own `// Rust-only:` "
        "markers disagree")
    assert strip_rust_only_slots(
        {"monsters": [{"hp": 3, "power_attachments": [{"power": "STRENGTH"}]}]}
    ) == {"monsters": [{"hp": 3}]}
    assert opening_parity({"monsters": [{"hp": 3}]}, {"monsters": [
        {"hp": 3, "power_attachments": [{"p": 1}]}]}) == (True, [])
    agrees, paths = opening_parity(
        {"monsters": [{"shriek": True}]}, {"monsters": [{"shriek": 1}]})
    assert agrees is False and paths == ["monsters[0].shriek (bool vs int)"]
    assert not type_strict_equal({"a": 0}, {"a": False})

    # 2. One root source; the retired ones are gone.
    assert ROOT_SOURCES == ("rust_opening",)

    # 3. The recorded line through a scripted engine. The deal check reads the
    # capture's shuffle through `sts2_rng`: three identical Strikes make every
    # permutation the same list, so uid k is instance k.
    session = _ScriptedSession()
    line = replay_recorded_line(session, _scripted_root(), _scripted_replay(
        [_play(1), _end(1),
         {"event_type": "GameAction",
          "action": {"type": "NetReadyToBeginEnemyTurnAction"}},
         _play(0)]))
    assert line["actions"] == [{"kind": "play", "uid": 1, "target": 0},
                               {"kind": "end"},
                               {"kind": "play", "uid": 0, "target": 0}], line
    # uid 1 is not the representative `legal` offers (uid 0 is), and is
    # applied as recorded.
    assert line["nonrepresentative_uids"] == 1, line
    assert len(line["step_digests"]) == 3
    assert line["terminal"] == {"hp": 70, "turn": 2, "over": True,
                                "won": True}, line
    assert line["checkpoint_mismatch"] is None
    assert line["native_checkpoints"] == 0

    _expect_divergence([_play(0), _end(2)], "turn_number")
    _expect_divergence([_play(0, target=7)], "target_identity")
    _expect_divergence([_play(5)], "card_identity")
    _expect_divergence([_play(0)], "combat_not_complete")
    _expect_divergence([_play(0), _play(1), _play(2)], "premature_combat_end")

    # #3756: inputs queued behind the killing blow are cancelled queue
    # entries only when the capture proves the game's combat ended too.
    class _Cursor:
        def __init__(self, total, cursor, owner=None):
            self.checks, self.cursor, self.owner = [{}] * total, cursor, owner

    def _final(enemy_hp, hero_hp=5):
        return {"checksums": [{"full_state": {"creatures": [
            {"player_id": 1, "current_hp": hero_hp},
            {"monster_id": "OSTY", "current_hp": 3},
            {"monster_id": "NIBBIT", "current_hp": enemy_hp}]}}]}

    won = {"player": {"hp": 5, "over": True}}
    assert _inputs_cancelled_at_combat_end(_final(0), _Cursor(2, 2), won)
    for replay_, checks_, state_ in (
            (_final(4), _Cursor(2, 2), won),             # an enemy still lives
            (_final(0, hero_hp=0), _Cursor(2, 2), won),  # the player does not
            (_final(0), _Cursor(2, 1), won),             # a checkpoint remains
            (_final(0), _Cursor(0, 0), won),             # no checkpoints at all
            (_final(0), None, won),                      # an earlier mismatch
            (_final(0), _Cursor(2, 2, owner=("x",)), won),   # an action is open
            (_final(0), _Cursor(2, 2), {"player": {"hp": 0, "over": True}}),
            (_final(0), _Cursor(2, 2), {"player": {"hp": 5}}),
            ({"checksums": []}, _Cursor(2, 2), won)):
        assert not _inputs_cancelled_at_combat_end(replay_, checks_, state_)
    # A recorded play with no recorded choice takes the one selection
    # `legal` offers for it, and nothing when that is not unique.
    pact_hand = {"piles": {"hand": [{"id": "BURNING_PACT", "uid": 6},
                                    {"id": "DEFEND_IRONCLAD", "uid": 5}]}}
    pact_legal = [{"kind": "play", "uid": 6, "selection": 5},
                  {"kind": "play", "uid": 5}, {"kind": "end"}]
    assert _sole_offered_selection(
        pact_hand, pact_legal, {"kind": "play", "uid": 6}) == {
            "kind": "play", "uid": 6, "selection": 5}
    assert _sole_offered_selection(
        pact_hand, pact_legal + [{"kind": "play", "uid": 6, "selection": 7}],
        {"kind": "play", "uid": 6}) is None
    assert _sole_offered_selection(
        pact_hand, pact_legal, {"kind": "play", "uid": 6, "target": 0}) is None
    assert _sole_offered_selection(
        pact_hand, pact_legal, {"kind": "play", "uid": 5}) is None
    # One offered selection that stands for two identical Hand cards is not
    # a selection the game made without asking; nor is a card outside Hand.
    twin_hand = {"piles": {"hand": pact_hand["piles"]["hand"]
                           + [{"id": "DEFEND_IRONCLAD", "uid": 4}]}}
    assert _sole_offered_selection(
        twin_hand, pact_legal, {"kind": "play", "uid": 6}) is None
    assert _sole_offered_selection(
        pact_hand, [{"kind": "play", "uid": 6, "selection": 9}],
        {"kind": "play", "uid": 6}) is None
    print("self-test: cancelled trailing inputs and sole selections passed")
    _expect_divergence([{"event_type": "Mystery"}], "unsupported_event")
    _expect_divergence([_play(0)], "rust_apply_refused", refuse_apply=True)
    _expect_divergence([_play(0)], "root_refused", refuse_load=True)
    _expect_divergence([], "recorded_input_budget")
    _expect_divergence([_play(0)] * (RECORDED_INPUT_BUDGET + 1),
                       "recorded_input_budget")
    # A targetless play of a card `legal` offers only with a target, and no
    # adjacent one-card choice to combine with, is not legal.
    _expect_divergence([_play(0, target=None)], "not_legal")
    _expect_divergence([{"event_type": "PlayerChoice",
                         "result": {"type": "Index", "indexes": [0]}}],
                       "selection")
    try:
        replay_recorded_line(_ScriptedSession(), _scripted_root(hand=2),
                             _scripted_replay([_play(0)], hand=3))
    except LineDiverged as exc:
        assert exc.check == "entry_deal", exc.check
    else:
        raise AssertionError("a deal the root does not hold must diverge")

    # A completed-action checkpoint that disagrees is recorded, not raised:
    # the line stays exact and names the step.
    replay = _scripted_replay([_play(0), _play(1)])
    replay["checksums"] = [{"context": "finished action execution "
                            "PlayCardAction card: STRIKE index: 0 targetid: 1",
                            "full_state": {"players": [], "creatures": []}},
                           {"context": "finished action execution "
                            "PlayCardAction card: STRIKE index: 1 targetid: 1"}]
    line = replay_recorded_line(_ScriptedSession(), _scripted_root(), replay)
    assert line["checkpoint_mismatch"]["step"] == 1, line
    assert "one player" in line["checkpoint_mismatch"]["detail"], line

    _self_test_spanned_checkpoints()

    # The player's pets are compared, then removed, never miscounted.
    state, native = _native_pair()
    check_native_checkpoint(state, native)
    dead = json.loads(json.dumps(native))
    dead["creatures"][1]["current_hp"] = 0
    state_without_ally = json.loads(json.dumps(state))
    del state_without_ally["player"]["ally"]
    check_native_checkpoint(state_without_ally, dead)
    _expect_checkpoint_refusal(state_without_ally, native, "native Osty")
    moved = json.loads(json.dumps(native))
    moved["creatures"][2]["current_hp"] = 9000
    _expect_checkpoint_refusal(state, moved, "relic pet BYRDPIP")
    two = json.loads(json.dumps(native))
    two["creatures"].append(dict(two["creatures"][1]))
    _expect_checkpoint_refusal(state, two, "more than one Osty")
    # Nothing else is exempted: an unknown creature is still a monster.
    stranger = json.loads(json.dumps(native))
    stranger["creatures"].append({"monster_id": "STRANGER", "current_hp": 1,
                                  "max_hp": 1, "block": 0})
    _expect_checkpoint_refusal(state, stranger, "native monsters")
    # Each player field native serializes and Rust carries exactly is its
    # own named mismatch (#3335).
    for slot, value, named, words in (
            ("gold", 98, "gold", "gold: native 99 rust 98"),
            ("stars", 1, "stars", "stars: native 0 rust 1"),
            ("potion_slots", [None, "FIRE_POTION"], "potion_slots",
             "potion_slots: native 3 rust 2"),
            ("potion_slots", [None, "BLOCK_POTION", None], "potions",
             "potions: native ['FIRE_POTION'] rust ['BLOCK_POTION']"),
            ("orbs", [["LIGHTNING", None]], "orbs",
             "orbs: native ['FROST'] rust ['LIGHTNING']")):
        drifted = json.loads(json.dumps(state))
        drifted["player"][slot] = value
        detail = "recorded replay differs from native " + words
        _expect_checkpoint_refusal(drifted, native, detail)
        assert checkpoint_mismatch_field(detail) == named, detail

    # The opening checkpoint compares and records drift; it never splices.
    replay = {"checksums": [{"context": OPENING_CHECKPOINT,
                             "full_state": native}]}
    assert opening_checkpoint(state, replay) == {
        "checksummed": True, "opening_rng_drift": [],
        "opening_counter_drift": [], "opening_counters_match": True,
        "opening_power_mismatches": [], "opening_checkpoint": "match"}
    # #3029: player powers are reported beside the verdict, never in it.
    ticked = json.loads(json.dumps(state))
    ticked["player"]["player_weak"] = 1
    out = opening_checkpoint(ticked, replay)
    assert out["opening_checkpoint"] == "match", out
    assert out["opening_power_mismatches"] == [
        {"class": "amount", "power": "WEAK_POWER", "native": 2,
         "rust": 1}], out
    powers = power_check_fields(dict(out), None)
    assert (powers["power_check"], powers["power_mismatch_step"]) == (
        "mismatch", 0), powers
    drifted = json.loads(json.dumps(state))
    drifted["rng"]["rng"]["counter"] = 6
    drifted["rng"]["niche"]["words"] = [9, 9, 9, 9]
    out = opening_checkpoint(drifted, replay)
    assert out["opening_rng_drift"] == ["niche", "rng"], out
    assert out["opening_counter_drift"] == ["rng"], out
    assert out["opening_checkpoint"] == "mismatch", out
    assert drifted["rng"]["rng"]["counter"] == 6, "the root was spliced"
    _self_test_opening_pre_auto_pre(state, native)

    # The deal: SetupPlayerTurn's Innate front block (reversed) and IMBUED
    # tail are undone, and a combat-start upgrade keeps the physical card.
    root = {"player": {"innate_min_draw": 2}, "piles": {
        "hand": [_card(0, "INNATE_B"), _card(1, "INNATE_A"),
                 _card(2, "S", 1)],
        "draw": [_card(3, "D"), _card(4, "I", 0, ["IMBUED", 1])]}}
    raw = [("I", 0), ("S", 0), ("INNATE_A", 0), ("D", 0), ("INNATE_B", 0)]
    assert _dealt_uids(root, raw) == [4, 2, 1, 3, 0]
    # #3381: turn one's AutoPre played the IMBUED card out of the Draw
    # bottom into Discard; the deal map is unchanged.
    played = json.loads(json.dumps(root))
    played["piles"]["discard"] = [played["piles"]["draw"].pop()]
    assert _dealt_uids(played, raw) == [4, 2, 1, 3, 0]
    # #4293: a root parked on Toolbox's turn-one choice holds the shuffled
    # Draw pile (the fixup has not run), so it is read in uid order, which is
    # the fixed layout; any other relic selector keeps the pile reading.
    parked = {"player": {"innate_min_draw": 2,
                         "pending": ["generation_relic_select", "TOOLBOX", []]},
              "piles": {"hand": [], "draw": [
                  _card(2, "S", 1), _card(1, "INNATE_A"), _card(3, "D"),
                  _card(0, "INNATE_B"), _card(4, "I", 0, ["IMBUED", 1])]}}
    assert _dealt_uids(parked, raw) == [4, 2, 1, 3, 0]
    parked["player"]["pending"][1] = "CHOICES_PARADOX"
    try:
        misread = _dealt_uids(parked, raw)
    except ValueError:
        misread = None
    assert misread != [4, 2, 1, 3, 0], "only the turn-one pauses read in uid order"
    for bad in ([("S", 1)] * 5, raw[:4], [("S", 2)] + raw[1:]):
        try:
            _dealt_uids(root, bad)
        except ValueError:
            continue
        raise AssertionError(f"deal {bad} must refuse")
    twins = {"player": {"innate_min_draw": 1}, "piles": {
        "hand": [_card(0, "X")], "draw": [_card(1, "X")]}}
    try:
        _dealt_uids(twins, [("X", 0), ("X", 0)])
    except ValueError:
        pass
    else:
        raise AssertionError("an ambiguous head must refuse, not guess")

    # #3329: an Innate/plain same-id, same-upgrade tie (Queen fight
    # f5549cb3085a3c2b's `BATTLE_TRANCE+0`) is resolved once `_same_card`
    # compares enchantments — the Royally Approved copy is a different
    # physical card from the plain one at the same id/upgrade.
    enchanted_tie = {"player": {"innate_min_draw": 1}, "piles": {
        "hand": [_card(0, "BATTLE_TRANCE", 0, ["ROYALLY_APPROVED", 1])],
        "draw": [_card(1, "BATTLE_TRANCE", 0)]}}
    assert _dealt_uids(enchanted_tie, [
        ("BATTLE_TRANCE", 0, None),
        ("BATTLE_TRANCE", 0, ("ROYALLY_APPROVED", 1)),
    ]) == [1, 0]
    # Without enchantment info in the recorded tuple (the pre-#3329 shape),
    # the same tie is still unresolvable and must still refuse, not guess.
    try:
        _dealt_uids(enchanted_tie, [("BATTLE_TRANCE", 0), ("BATTLE_TRANCE", 0)])
    except ValueError:
        pass
    else:
        raise AssertionError(
            "an id/upgrade-only tie without enchantment info must still refuse")
    # A GENUINE tie — same id, upgrade AND enchantment on both physical
    # cards — stays unresolvable even with enchantment identity available:
    # comparing enchantments narrows real ambiguity, it never manufactures a
    # distinction that is not there.
    true_twins = {"player": {"innate_min_draw": 1}, "piles": {
        "hand": [_card(0, "BATTLE_TRANCE", 0, ["ROYALLY_APPROVED", 1])],
        "draw": [_card(1, "BATTLE_TRANCE", 0, ["ROYALLY_APPROVED", 1])]}}
    try:
        _dealt_uids(true_twins, [
            ("BATTLE_TRANCE", 0, ("ROYALLY_APPROVED", 1)),
            ("BATTLE_TRANCE", 0, ("ROYALLY_APPROVED", 1)),
        ])
    except ValueError:
        pass
    else:
        raise AssertionError("a genuine physical tie must still refuse, not guess")

    # #3152 (UE7YGG9XC3ZB node 29): the Innate BIG_BANG was upgraded +0 -> +1
    # at the opening, so it and the plain BIG_BANG+0 both head a queue when
    # the first recorded BIG_BANG+0 arrives. Only the plain choice reads the
    # rest of the cycle, so the tie is settled by the search. Because the
    # recorded cycle has one reading, its uids are fixed by the recording.
    grown = {"player": {"innate_min_draw": 1}, "piles": {
        "hand": [_card(0, "BIG_BANG", 1), _card(1, "STRIKE"),
                 _card(2, "BIG_BANG")],
        "draw": [_card(3, "GLOW")]}}
    assert _dealt_uids(grown, [("STRIKE", 0), ("BIG_BANG", 0), ("GLOW", 0),
                               ("BIG_BANG", 0)]) == [1, 2, 3, 0]
    # Both readings complete when the plain copy is last: still refused.
    grown_tie = {"player": {"innate_min_draw": 1}, "piles": {
        "hand": [_card(0, "BIG_BANG", 1), _card(1, "STRIKE"),
                 _card(2, "BIG_BANG")], "draw": []}}
    try:
        _dealt_uids(grown_tie, [("STRIKE", 0), ("BIG_BANG", 0),
                                ("BIG_BANG", 0)])
    except ValueError:
        pass
    else:
        raise AssertionError("two complete readings must refuse, not guess")
    # A recorded +1 never reads a +0 root card, so no reading completes.
    try:
        _dealt_uids(grown, [("STRIKE", 0), ("BIG_BANG", 1), ("GLOW", 0),
                            ("BIG_BANG", 1)])
    except ValueError:
        pass
    else:
        raise AssertionError("a downgraded identity must refuse")

    # Y3NULJSNND7N node 21: a Hopper root's opening-created card takes the
    # allocator uid right after the master-deck rows.
    hopper = {"player": {"next_card_uid": 3}, "piles": {
        "hand": [_card(0, "A"), _card(2, "VICIOUS")], "draw": [_card(1, "B")]}}
    assert _opening_created_uids_are_exact(hopper, 2)
    assert _opening_created_uids_are_exact(
        {"player": {"next_card_uid": 2}, "piles": {
            "hand": [_card(0, "A"), _card(1, "B")]}}, 2)
    for bad_next, piles in (
            (4, hopper["piles"]),  # an allocated uid no card holds
            (2, hopper["piles"]),  # a card past the allocator
            (1, {"hand": [_card(0, "A")]}),  # the allocator behind the deck
            (3, {"hand": [_card(0, "A"), _card(2, "V"), _card(2, "W")],
                 "draw": [_card(1, "B")]})):  # a duplicated created uid
        assert not _opening_created_uids_are_exact(
            {"player": {"next_card_uid": bad_next}, "piles": piles}, 2), (
                bad_next, piles)

    # Exact restoration between trial selections, and the k-card rule.
    recording = _RecordingSession()
    current: Dict[str, Any] = {"player": {}}
    restoring = _RestoringSession(recording, {"root": True},
                                  [{"kind": "end"}], current)
    restoring.ask({"cmd": "load", "entry": current})
    assert recording.calls == [{"cmd": "load", "entry": {"root": True}},
                               {"cmd": "apply", "action": {"kind": "end"}}]
    chosen = _multi_card_selection(restoring, current, [6, 5])
    assert chosen["answer"]["index"] == 1, chosen
    try:
        _multi_card_selection(restoring, current, [7, 8])
    except ValueError:
        pass
    else:
        raise AssertionError("an unmatched k-card choice must diverge")
    assert list(_wire_in_fixture_order(
        {"answer": {"index": 1, "kind": "option_index"}, "kind": "select"}
    )) == ["kind", "answer"]
    assert list(_wire_in_fixture_order(
        {"answer": {"index": 1, "kind": "option_index"}, "kind": "select"}
    )["answer"]) == ["kind", "index"]

    # The verdict, branch by branch.
    exact = {"actions": [{"kind": "end"}] * 3, "checkpoint_mismatch": None,
             "native_checkpoints": 2}
    matched = {"checksummed": True, "opening_checkpoint": "match"}
    assert certification_verdict({}, exact)["lockstep"] == \
        "no_native_checkpoints"
    assert certification_verdict(
        {"checksummed": True, "opening_checkpoint": "mismatch",
         "opening_checkpoint_detail": "d"}, exact) == {
        "lockstep": "checkpoint_mismatch", "lockstep_step": 0,
        "lockstep_detail": "d"}
    assert certification_verdict(matched, dict(
        exact, checkpoint_mismatch={"step": 2, "detail": "x"})) == {
        "lockstep": "checkpoint_mismatch", "lockstep_step": 2,
        "lockstep_detail": "x"}
    assert certification_verdict(matched, dict(
        exact, native_checkpoints=0))["lockstep"] == "no_native_checkpoints"
    assert certification_verdict(matched, exact) == {
        "lockstep": "lockstep_ok", "lockstep_step": 3}

    # 4. A capture with no opening checkpoint is never compared.
    assert opening_checkpoint({}, {"checksums": []}) == {"checksummed": False}

    # 5. The certification verdict and its tallies.
    rows = [
        {"stage": "rooted", "rust": "admitted", "human": "exact",
         "lockstep": "lockstep_ok", "checksummed": True,
         "opening_checkpoint": "match", "opening_counters_match": True,
         "native_checkpoints": 4, "character": "IRONCLAD",
         "encounter": "ENCOUNTER.X"},
        {"stage": "rooted", "rust": "admitted", "human": "diverged",
         "human_class": "diverged:selection", "checksummed": True,
         "opening_checkpoint": "match", "opening_counters_match": False,
         "opening_counter_drift": ["rng"]},
        {"stage": "rooted", "rust": "refused", "rust_class": "power"},
        {"stage": "opening_refused", "refusal_class": "boundary_unrepresentable"},
        {"stage": "entry_refused", "refusal_class": "epoch_provenance"},
    ]
    summary = census_summary(rows)
    assert summary["rust_admitted"] == 2 and summary["rooted"] == 3
    assert summary["lockstep"] == {"lockstep_ok": 1}, summary
    assert summary["human"] == {"diverged": 1, "exact": 1}, summary
    assert summary["native_checkpoints_validated"] == 4
    assert summary["opening_counters_checked"] == 2
    assert summary["opening_counters_match"] == 1
    assert summary["opening_counter_drift_streams"] == {"rng": 1}
    assert summary["opening_refusal_classes"] == {"boundary_unrepresentable": 1}
    assert summary["entry_refusal_classes"] == {"epoch_provenance": 1}
    assert "Rust opening refusals" in census_markdown(
        {"captures": "c", "build": BUILD_ID, "summary": summary})
    # Nothing here is unusable: every fight is eligible (#3421).
    assert summary["certified"] == 1 and summary["eligible"] == len(rows)
    assert summary["excluded_unusable"] == {}

    # 5b. #3421: certified / eligible. Only captures proven unusable leave
    # the eligible count; a combat the harness failed to pair stays in it.
    empty = {"events": [], "checksums": []}
    fought = {"events": [{"event_type": "GameAction"}], "checksums": [{}]}
    assert capture_holds_no_combat(empty)
    assert not capture_holds_no_combat(fought)
    assert not capture_holds_no_combat({"events": [], "checksums": [{}]})
    assert with_unusable_capture({"stage": "no_encounter"}, empty) == {
        "stage": "no_encounter", "unusable": UNUSABLE_NO_COMBAT}
    assert with_unusable_capture({"stage": "no_encounter"}, fought) == {
        "stage": "no_encounter"}
    assert with_unusable_capture({"stage": "unpaired"}, fought) == {
        "stage": "unpaired"}
    eligible_rows = rows + [
        {"stage": "no_encounter", "unusable": UNUSABLE_NO_COMBAT},
        {"stage": "no_encounter"},        # a real fight the harness missed
        {"stage": "unpaired"},            # a real fight with no entry save
        {"stage": "rooted", "rust": "admitted", "human": "truncated"},
        {"stage": "rooted", "rust": "admitted", "human": "truncated"},
    ]
    assert unusable_reason(eligible_rows[-1]) == UNUSABLE_TRUNCATED
    assert unusable_reason(eligible_rows[-3]) is None
    split = census_summary(eligible_rows)
    assert split["fights"] == len(rows) + 5
    assert split["eligible"] == len(rows) + 2, split
    assert split["certified"] == 1
    assert split["excluded_unusable"] == {
        UNUSABLE_TRUNCATED: 2, UNUSABLE_NO_COMBAT: 1}, split
    # Every existing field is unchanged by the new rows' marks.
    assert split["stages"]["no_encounter"] == 2
    assert split["capture_truncated"] == 2
    report = census_markdown(
        {"captures": "c", "build": BUILD_ID, "summary": split})
    assert "**certified / eligible: 1 / 7** (14.3%)" in report, report
    assert ("excluded as unusable captures: 3 (`capture_truncated` 2, "
            "`no_combat_in_capture` 1)") in report, report
    assert census_headline({"certified": 0, "eligible": 0}) == \
        "**certified / eligible: 0 / 0**"
    # 5c. #3820: a capture that stops before the first input is out of the
    # eligible count only when Rust's opening matched its one checksum, and
    # an abandoned run is its own reason, apart from `capture_truncated`.
    unplayed = {"stage": "rooted", "rust": "admitted",
                "no_recorded_input": WON_AT_OPEN_MATCH}
    assert unusable_reason(unplayed) == UNUSABLE_NO_INPUT
    assert unusable_reason(
        dict(unplayed, no_recorded_input=WON_AT_OPEN_MISMATCH)) is None
    assert unusable_reason(
        {"human": "truncated", "truncation_shape": TRUNCATED_RUN_ABANDONED}
    ) == UNUSABLE_RUN_ABANDONED
    assert unusable_reason(
        {"human": "diverged", "truncation_shape": TRUNCATED_RUN_ABANDONED}
    ) is None
    # 5d. #4294: a fight a debug console command may have run in is out of
    # the eligible count whatever its row says, is never certified, and never
    # seeds a fixture.
    def flagged(value: Any) -> Dict[str, Any]:
        return {"extra_fields": {"used_debug_command": value}}
    assert save_used_debug_command(flagged(True))
    assert not save_used_debug_command(flagged(False))
    assert not save_used_debug_command(flagged("true"))
    assert not save_used_debug_command({})
    assert not save_used_debug_command({"extra_fields": None})

    def saves_at(*marks: Tuple[int, bool]) -> List[Dict[str, Any]]:
        return [{"node_index": node, "used_debug_command": used}
                for node, used in marks]
    clean_run = {"run": flagged(False)}
    window_key = ("S", 0, 16)
    # The first fight a command is used in: false here, true at the next node.
    assert debug_command_window(
        window_key, clean_run, saves_at((14, False), (16, False), (18, True)))
    # The fight before it: its next save still reads false.
    assert not debug_command_window(
        ("S", 0, 14), clean_run,
        saves_at((14, False), (16, False), (18, True)))
    # The next node's entry save decides, not a later save at that node.
    assert not debug_command_window(
        window_key, clean_run, saves_at((16, False), (18, False), (18, True)))
    # Nor a node further on.
    assert not debug_command_window(
        window_key, clean_run, saves_at((16, False), (18, False), (20, True)))
    # A fight entered with the mark set, by the capture's run or by a save.
    assert debug_command_window(window_key, {"run": flagged(True)}, [])
    assert debug_command_window(
        window_key, clean_run, saves_at((16, False), (16, True)))
    # A run's last fight with no mark is not detected, and no saves at all.
    assert not debug_command_window(
        window_key, clean_run, saves_at((14, False), (16, False)))
    assert not debug_command_window(window_key, clean_run, [])
    assert not debug_command_window(window_key, {}, [])

    # Two saves at the next node sort by hash in an upload corpus: the entry
    # save decides in either order.
    for order in (((18, False), (18, True)), ((18, True), (18, False))):
        assert not debug_command_window(
            window_key, clean_run, saves_at((16, False), *order))
    # `scan_saves` carries the mark under the key the window reads.
    with tempfile.TemporaryDirectory() as raw:
        day = pathlib.Path(raw) / "uploads"
        day.mkdir()
        for name, used in (("S-016_save_a.save", False),
                           ("S-018_save_b.save", True)):
            (day / name).write_text(json.dumps({
                "rng": {"seed": "S", "counters": {}}, "start_time": 0,
                "map_point_history": [],
                "visited_map_coords": [0] * (int(name[2:5]) + 1),
                "extra_fields": {"used_debug_command": used}}))
        scanned = scan_saves(pathlib.Path(raw))
        assert [(s["node_index"], s[DEBUG_COMMAND_KEY]) for s in scanned] == [
            (16, False), (18, True)], scanned
        assert debug_command_window(window_key, clean_run, scanned)

    marked = {"id": "f000000000000002", "seed": "S", "node": 16,
              "stage": "rooted", "rust": "admitted", "human": "exact",
              "lockstep": "checkpoint_mismatch", "debug_command_window": True}
    unmarked = {k: v for k, v in marked.items() if k != "debug_command_window"}
    assert unusable_reason(unmarked) is None
    assert refusal_facet(unmarked) is not None
    assert refusal_facet(marked) is None
    # No surface makes a marked fight a fixture, and none writes one.
    for surface in ({"stage": "unpaired"}, {"stage": "entry_refused"},
                    {"stage": "opening_refused"}, {"rust": "refused"},
                    {"human": "diverged"}):
        assert refusal_facet(dict(unmarked, **surface)) is not None, surface
        assert refusal_facet(dict(marked, **surface)) is None, surface
    marked_line = dict(marked, lockstep="lockstep_ok", character="C",
                       encounter="E", _line={"x": 1}, _document={})
    assert select_line_rows([marked_line]) == []
    assert [r["id"] for r in select_line_rows(
        [dict(marked_line, debug_command_window=False)])] == [marked["id"]]
    for kind in ("line", "refusal"):
        try:
            fixture_documents(marked_line, kind)
        except EvalRefusal as exc:
            assert "#4294" in str(exc), exc
        else:
            raise AssertionError("a marked fight was written as a fixture")
    for marked_row in (marked, dict(marked, lockstep="lockstep_ok"),
                       dict(marked, human="truncated")):
        assert unusable_reason(marked_row) == UNUSABLE_DEBUG_COMMAND
        marked_split = census_summary(rows + [marked_row])
        assert marked_split["eligible"] == len(rows), marked_split
        assert marked_split["certified"] == 1, marked_split
        assert marked_split["excluded_unusable"] == {
            UNUSABLE_DEBUG_COMMAND: 1}, marked_split
        marked_report = census_markdown(
            {"captures": "c", "build": BUILD_ID, "summary": marked_split})
        assert ("| **certified: every native checkpoint agrees** | **1** |"
                in marked_report), marked_report
        agreed = marked_row.get("lockstep") == "lockstep_ok" and \
            marked_row.get("human") == "exact"
        assert marked_split["lockstep_ok_in_debug_command_window"] == int(
            agreed), marked_split
        assert ("a debug command may have run" in marked_report) == agreed
    # 5e. #4318: a capture that repeats an action id was rewound, and is out
    # on the same terms. A falling id alone is ordinary play.
    def checks_at(*actions: Any) -> Dict[str, Any]:
        return {"checksums": [
            {"context": "c", "full_state": {"last_executed_action_id": a}}
            for a in actions]}
    assert not capture_rewound({})
    assert not capture_rewound({"checksums": [{"context": "c"}]})
    assert not capture_rewound(checks_at(None, 223, 224, None, 225))
    # 870WFD181NSV node 12's shape: 223..227, then 224 again.
    assert capture_rewound(checks_at(223, 224, 225, 226, 227, 224))
    # A one-action undo: the next action takes the id just given back.
    assert capture_rewound(checks_at(1, 2, 2))
    # A checkpoint with no id between the two does not hide the repeat.
    assert capture_rewound(checks_at(64, None, 64))
    # Ordinary play: hook 331 pauses for a choice, a potion queues as 332,
    # the hook resumes and finishes as 333, then the potion finishes.
    assert not capture_rewound(checks_at(330, 333, 332, 334))
    assert not capture_rewound(checks_at(True, True))
    assert not capture_rewound(checks_at("7", "7"))

    rewound = dict(unmarked, capture_rewound=True)
    assert not_the_games_play(rewound) and not_the_games_play(marked)
    assert not not_the_games_play(unmarked)
    assert refusal_facet(rewound) is None
    for surface in ({"stage": "unpaired"}, {"stage": "entry_refused"},
                    {"rust": "refused"}, {"human": "diverged"}):
        assert refusal_facet(dict(rewound, **surface)) is None, surface
    rewound_line = dict(marked_line, debug_command_window=False,
                        capture_rewound=True)
    assert select_line_rows([rewound_line]) == []
    for kind in ("line", "refusal"):
        try:
            fixture_documents(rewound_line, kind)
        except EvalRefusal as exc:
            assert "#4318" in str(exc), exc
        else:
            raise AssertionError("a rewound fight was written as a fixture")
    for rewound_row in (rewound, dict(rewound, lockstep="lockstep_ok"),
                        dict(rewound, human="diverged")):
        assert unusable_reason(rewound_row) == UNUSABLE_REWOUND
        rewound_split = census_summary(rows + [rewound_row])
        assert rewound_split["eligible"] == len(rows), rewound_split
        assert rewound_split["certified"] == 1, rewound_split
        assert rewound_split["excluded_unusable"] == {
            UNUSABLE_REWOUND: 1}, rewound_split
        agreed = rewound_row.get("lockstep") == "lockstep_ok" and \
            rewound_row.get("human") == "exact"
        assert rewound_split["lockstep_ok_in_rewound_capture"] == int(
            agreed), rewound_split
        assert ("the capture was rewound" in census_markdown(
            {"captures": "c", "build": BUILD_ID,
             "summary": rewound_split})) == agreed
    # Both marks on one fight count once, under the debug command.
    assert unusable_reason(
        dict(marked, capture_rewound=True)) == UNUSABLE_DEBUG_COMMAND

    # 6. Each surface a refusal fixture can name, earliest first.
    surfaces = [
        ({"stage": "unpaired"}, "capture-pairing"),
        ({"stage": "entry_refused", "refusal_class": "x", "detail": "d"},
         "rust-entry"),
        ({"stage": "opening_refused", "refusal_class": "x", "detail": "d"},
         "rust-opening"),
        ({"stage": "rooted", "rust": "refused", "rust_class": "x"},
         "rust-load"),
        ({"stage": "rooted", "rust": "admitted", "human": "diverged"},
         "rust-line"),
        ({"stage": "rooted", "rust": "admitted", "human": "exact",
          "lockstep": "checkpoint_mismatch"}, "rust-lockstep"),
    ]
    for row, surface in surfaces:
        assert refusal_facet(row)["surface"] == surface, (row, surface)
    assert [surface for _, surface in surfaces] == list(REFUSAL_SURFACES)
    assert refusal_facet({"stage": "rooted", "rust": "admitted",
                          "human": "exact", "lockstep": "lockstep_ok"}) is None

    _self_test_labels()
    _self_test_boss_nodes()

    print("self-test: registry and gate passed")
    print("self-test: recorded line decoder passed")
    print("self-test: certification tallies passed")
    # #3756: a census holds one decoded capture at a time. The discovery
    # result names paths, and a reporting census drops the fixture payload.
    with tempfile.TemporaryDirectory() as raw:
        empty = discover_fights(pathlib.Path(raw))
    assert empty["fights"] == {} and empty["skipped"] == {} \
        and empty["saves"] == 0
    payload = {"seed": "S", "_document": {"a": 1}, "_line": {"b": 2},
               "_capture_path": pathlib.Path("c.mcr")}
    assert drop_fixture_payload(payload) is payload
    assert payload == {"seed": "S", "_capture_path": pathlib.Path("c.mcr")}
    assert drop_fixture_payload({"seed": "S"}) == {"seed": "S"}
    print("self-test: census memory shape passed")
    print("self-test: all checks passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true", help="Run self-tests and exit")
    parser.add_argument("--binary", type=str, help="Path to sts-sim binary (release)")
    parser.add_argument("--json", action="store_true", help="Output results as JSON")
    parser.add_argument(
        "command", nargs="?",
        choices=["census", "add", "seed", "verify", "import-uploads",
                 "store-captures"],
        help="census: walk a capture corpus end to end (#2048), or with "
             "--fixtures the capture pairs stored in the fixture tree; "
             "add: write one fixture from an --mcr/--save pair; "
             "import-uploads: write the mod uploader's archived fights "
             "into the corpus (#2915); "
             "seed: rebuild the fixture tree from a census; "
             "verify: check every stored capture pair against its recorded "
             "sha256, re-derive every fixture from it, and compare its "
             "labels with what `add` writes from the census; "
             "store-captures: store every fixture's pair from a corpus.")
    parser.add_argument("--captures", type=str,
                        help="Capture corpus directory (census, seed, "
                             "import-uploads, store-captures: default "
                             f"{CAPTURES_DEFAULT}). verify: locate each "
                             "pair here by sha256 instead of reading the "
                             "stored pair")
    parser.add_argument("--fixtures", action="store_true",
                        help="census: run over the capture pairs stored in "
                             "the fixture tree, and compare the verdicts "
                             "with the manifest (#3592)")
    parser.add_argument("--eval-dir", type=str, default=str(EVAL_DIR),
                        help="Fixture tree written by add/seed")
    parser.add_argument("--census-json", type=str,
                        help="Write the census rows and summary here")
    parser.add_argument("--markdown", action="store_true",
                        help="census: print the pasteable summary table")
    parser.add_argument("--mcr", type=str, help="add: capture file")
    parser.add_argument("--entry-save", type=str,
                        help="add: the FIRST save at the capture's node")
    parser.add_argument("--encounter", help="add: explicit recorded encounter when the save has no map node type")
    parser.add_argument("--node-type", choices=("monster", "elite", "boss"),
                        help="add: node type paired with --encounter")
    parser.add_argument("--no-labels", dest="labels", action="store_false",
                        help="verify: skip the label pass, which compares "
                             "every fixture's labels and files with what "
                             "`add` writes from the current census, including "
                             "fixtures the digest walk skips (#3270)")
    parser.add_argument("--no-digests", dest="digests", action="store_false",
                        help="verify: skip the digest walk and run the label "
                             "pass alone. The label pass compares the same "
                             "root, line, step digests and terminal, so this "
                             "is one walk over the fixtures instead of two "
                             "(the `rust port` lane's form)")
    parser.add_argument("--progress", action="store_true",
                        help="census: per-50-fight progress on stderr")
    parser.add_argument("--powers-verdict", action="store_true",
                        default=POWERS_VERDICT_DEFAULT,
                        help="census: a player-power disagreement fails "
                             "certification (default: reported only, #3029)")
    parser.add_argument("--upload-archive", type=str,
                        default=str(UPLOAD_ARCHIVE_DEFAULT),
                        help="import-uploads: the uploader's review_provenance directory")
    parser.add_argument("--run-history", type=str,
                        default=str(RUN_HISTORY_DEFAULT),
                        help="import-uploads: searched recursively for */history/*.run")
    args = parser.parse_args()

    if args.self_test:
        self_test()
        return
    if args.command is None:
        parser.error("name a command (census, add, seed, verify, "
                     "import-uploads, store-captures) or --self-test")

    def corpus(required: bool = True) -> Optional[pathlib.Path]:
        if args.captures is None and not required:
            return None
        captures = pathlib.Path(
            args.captures or CAPTURES_DEFAULT).expanduser().resolve()
        if not captures.is_dir():
            sys.exit(f"capture corpus not found: {captures}")
        return captures

    if args.fixtures and (args.command != "census" or args.captures):
        parser.error("--fixtures is `census --fixtures`, without --captures")
    if not args.digests and not args.labels:
        parser.error("--no-digests with --no-labels leaves verify nothing "
                     "that needs an engine")

    if args.command == "store-captures":
        report = store_captures(pathlib.Path(args.eval_dir).resolve(), corpus())
        print(json.dumps(report, indent=1))
        sys.exit(1 if report["missing"] else 0)

    if args.command == "import-uploads":
        captures = corpus()
        report = import_uploads(
            pathlib.Path(args.upload_archive).expanduser(),
            pathlib.Path(args.run_history).expanduser(), captures)
        print(json.dumps({**report, "written": len(report["written"])}, indent=1))
        return

    binary = find_engine_binary(args.binary)

    if args.command in ("census", "seed"):
        if args.fixtures:
            census = run_fixture_census(
                pathlib.Path(args.eval_dir).resolve(), binary,
                progress=args.progress, powers_verdict=args.powers_verdict)
        else:
            census = run_census(corpus(), binary, progress=args.progress,
                                powers_verdict=args.powers_verdict,
                                keep_fixture_payload=args.command == "seed")
        if args.census_json:
            pathlib.Path(args.census_json).write_text(
                json.dumps(census_json(census), indent=1) + "\n",
                encoding="utf-8")
        if args.command == "seed":
            manifest = seed_eval_set(
                census, pathlib.Path(args.eval_dir).resolve())
            print(f"wrote {len(manifest['fights'])} fixtures to "
                  f"{args.eval_dir}")
        if args.markdown or not args.json:
            print(census_markdown(census))
        if args.json:
            print(json.dumps(census_json(census), indent=1))
        check = census.get("fixture_check")
        if check:
            # stderr, so `--json` stays one document on stdout.
            print(fixture_check_line(check), file=sys.stderr)
            for problem in check["problems"]:
                print(f"  {problem}", file=sys.stderr)
            sys.exit(1 if check["problems"] else 0)
        return

    if args.command == "verify":
        captures = corpus(required=False)
        eval_dir = pathlib.Path(args.eval_dir).resolve()
        report: Dict[str, Any] = {
            "pairs": str(captures) if captures else "stored",
            "stored_pair_problems": stored_pair_problems(eval_dir)}
        if args.digests:
            report.update(verify_fixtures(eval_dir, captures, binary))
        if args.labels:
            report.update(verify_labels(eval_dir, captures, binary))
        print(json.dumps(report, indent=1))
        sys.exit(1 if report["stored_pair_problems"] or report.get("problems")
                 or report.get("label_differences") else 0)

    if args.command == "add":
        if not args.mcr or not args.entry_save:
            sys.exit("add needs --mcr PATH and --entry-save PATH")
        if bool(args.encounter) != bool(args.node_type):
            sys.exit("--encounter and --node-type must be supplied together")
        entry = add_fixture(
            pathlib.Path(args.mcr).expanduser().resolve(),
            pathlib.Path(args.entry_save).expanduser().resolve(),
            binary, pathlib.Path(args.eval_dir).resolve(),
            encounter_override=(args.encounter, args.node_type) if args.encounter else None)
        print(json.dumps(entry, indent=1))
        return


if __name__ == "__main__":
    main()

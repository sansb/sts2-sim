# Native traces: v0.114.0 Timber

Recorded on the installed Steam game, v0.114.0 (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`), with the
headless harness (`sim/v0.111.0/python/harness`). Scenarios are in
`v0114_timber.spec.json`; they use only the committed `../probe.py` steps.
`probe.py` reads the spec files beside itself, so it was copied (unchanged)
into this directory for the recording and removed afterwards:

    export STS2_HARNESS_DIR=<main checkout>/sim/v0.111.0/python/harness
    cp ../probe.py .
    $STS2_HARNESS_DIR/venv/bin/python ./probe.py drive --out . NAME...
    rm probe.py

They were first recorded through a patched scratch harness
(`record114.py`/`probe114.py`, since removed); the ported harness (#4475)
re-records all six byte-identical this way. Every
scenario is Ironclad against `TOADPOLES_WEAK` (Toadpole max HP 23 and 24),
Timber played on the first Toadpole (combat id 1).
`tests/v0114_timber_witnesses.rs` pins the facts; the engine side is
`damage::tests::timber_matches_the_live_engine`.

| scenario | shows |
|---|---|
| `v0114_timber_no_kill` | 23 -> 3, one damage entry: no kill, no second hit |
| `v0114_timber_kill_weak` | Weak 2: 5 HP target dies, the other Toadpole 24 -> 2 (OnKillDamage 30 x 0.75) |
| `v0114_timber_kill_weak_strength` | as above with Strength 1: 24 -> 1 |
| `v0114_timber_kill_weak_vigor` | as above with Vigor 1: 24 -> 1, Vigor gone after (one context) |
| `v0114_timber_kill_weak_thorns` | Thorns 3 on the target, 2 on the other: player 80 -> 75, other 24 -> 2 |
| `v0114_timber_kill_both` | second Toadpole at 20 dies to the 30: the combat ends |

Timber+ is not recorded. Its upgrade step failed on v0.114.0 because
`CardModel.UpgradeInternal` gained a `silent` bool; `host.upgrade_internal`
passes it since #4475, but Timber+ has not been recorded. Its 25 / 35 are the IL's
(`Timber::OnUpgrade` `0x101adf`) and the content table's.

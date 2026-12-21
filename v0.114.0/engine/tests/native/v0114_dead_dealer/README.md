# Native traces: v0.114.0 dead dealer (#4472)

These were recorded on the installed Steam game, v0.114.0 (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`). They
used the main checkout's headless harness (`sim/v0.111.0/python/harness`),
which does not yet run on v0.114.0 unpatched (#4475). `../record114.py` runs
`../probe114.py`, which patches the harness's v0.114.0 API calls in memory.
The scenarios are in `v0114_dead_dealer.spec.json` and use only the
committed `../probe.py` steps. `probe.py` reads the spec files beside it, so
it was copied unchanged next to this spec in a scratch directory for the
recording:

    export STS2_HARNESS_DIR=<main checkout>/sim/v0.111.0/python/harness
    cp ../probe.py ../probe114.py ../record114.py v0114_dead_dealer.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/record114.py <scratch>/probe.py NAME...

Every scenario is Ironclad at 80 max HP against `TOADPOLES_WEAK`. The seed
`PROBE_DEADDEALER` gives Toadpole max HP 22 and 21. Thorns 2 is on the first
Toadpole (combat id 1), and the card is played on it.
`tests/v0114_dead_dealer_witnesses.rs` pins the facts. The engine side is
`damage::tests::dead_dealer_gate_matches_the_live_engine`.

| scenario | shows |
|---|---|
| `v0114_dead_dealer_omnislice` | Player at 2 HP, Toadpoles at 20 / 20. The retaliation kills the player. The target still takes 8 (12), the spill is gone (20), and the combat is lost |
| `v0114_dead_dealer_omnislice_live` | Player at 3 HP lives on 1. The spill lands: 12 / 12 |
| `v0114_dead_dealer_omnislice_lizard` | Player at 2 HP with Lizard Tail, revived to 40. The spill lands: 12 / 12 |
| `v0114_dead_dealer_timber` | Toadpoles at 5 / 21, player at 2 HP. The first hit kills the target and the retaliation kills the player. No wave: the second Toadpole keeps 21 |
| `v0114_dead_dealer_timber_live` | The same at 3 HP. The wave of 30 kills the second Toadpole, and the player wins on 1 HP |

`v0114_dead_dealer_omnislice` logs one `DamageReceivedEntry` where `_live`
logs three; which one survives was not investigated. The witness test reads
HP, not entry counts, in the losing scenarios.

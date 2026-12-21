# Native traces: Hand Drill on a pending kill (#4495)

These were recorded on the archived v0.114.0 build (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`,
`STS2_GAME_DIR` pointed at `sim/dll-archive/v0.114.0/data_sts2_macos_arm64`).
They use the worktree's headless harness (`sim/v0.111.0/python/harness`) with
the main checkout's `venv`, `dotnet` and `spike.runtimeconfig.json` linked in
and an empty `mock_saves`. `probe.py` reads the spec files beside it, so it
was copied unchanged next to this spec in a scratch directory:

    export STS2_HARNESS_DIR=<worktree>/sim/v0.111.0/python/harness
    export STS2_GAME_DIR=<main checkout>/sim/dll-archive/v0.114.0/data_sts2_macos_arm64
    cp ../probe.py v0114_hand_drill_pending_kill.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/probe.py drive --out <scratch>/out

The `block` step was added to `probe.py` for these recordings. It writes raw
Block with `Creature.GainBlockInternal`, so no Block hook runs.

Every scenario is Ironclad at 80 HP against `TOADPOLES_WEAK` (Toadpoles 1 and
2, 24 and 21 max HP), seed `NATIVE`, A0. Toadpole 1 has 3 Block, and one
Strike (6) breaks it. `tests/v0114_hand_drill_pending_kill_witnesses.rs` reads
every recording and replays the engine-reachable ones.

| scenario | shows |
|---|---|
| `v0114_hand_drill_vicious_lethal_break` | Toadpole 1 at 3 HP dies to the break. Its corpse takes Hand Drill's Vulnerable (one more `PowerReceivedEntry`), and Vicious 1 draws a Defend |
| `v0114_hand_drill_lethal_break_no_vicious` | The same kill without Vicious: the same `PowerReceivedEntry`, no draw |
| `v0114_lethal_break_no_hand_drill` | The same kill with Vicious and no Hand Drill: no entry, no draw |
| `v0114_hand_drill_vicious_lethal_break_last_enemy` | Toadpole 2 dies first, so the break kills the last enemy. `IsEnding` holds: nothing is drawn and the fight ends |
| `v0114_hand_drill_vicious_lethal_break_die_for_you` | Bound Phylactery's Osty is out. Die For You vetoes hitting every dead creature, so the corpse cannot receive powers: no entry, no draw |
| `v0114_hand_drill_vicious_break_survives` | Toadpole 1 at 10 HP lives at 7 with Vulnerable 2, and Vicious draws (the live path) |
| `v0114_hand_drill_sleight_lethal_break` | Sleight of Flesh 5 and the lethal break: the corpse takes the Vulnerable but no Sleight hit (one `DamageReceivedEntry`) |
| `v0114_hand_drill_sleight_break_survives` | Sleight of Flesh 5 and a surviving Toadpole: 10 -> 7 -> 2, two `DamageReceivedEntry`s |

The live break with Vicious (#4498) adds five. Except for the Hellraiser
one, their Draw pile is two Defends over a Strike, so the number of draws
shows in the Hand:

| scenario | shows |
|---|---|
| `v0114_hand_drill_vicious_aoe_two_live_breaks` | Breakthrough (9 to all) breaks both Toadpoles' 3 Block. Both live (18, 15) with Vulnerable 2, and two Defends are drawn, one per break |
| `v0114_hand_drill_vicious_aoe_lethal_and_live_break` | The same batch with Toadpole 1 at 3 HP: it dies, the survivor has Vulnerable 2, and two Defends are drawn (the corpse's Vulnerable draws too) |
| `v0114_hand_drill_vicious_expose` | Expose on Toadpole 1's 3 Block: LoseBlock's break gives Hand Drill's Vulnerable 2 and a draw, then Expose's Vulnerable 2 a second draw (Vulnerable 4, two Defends) |
| `v0114_hand_drill_vicious_hellraiser_mid_batch` | Hellraiser 1 too, a Strike on top of the Draw pile, Toadpole 1 at 3 HP. Toadpole 1's break draws the Strike and Hellraiser plays it at Toadpole 2 before Toadpole 2's own result dispatches: 21 -> 15 -> 9 (6, not the Vulnerable 9), then Vulnerable 2 and a Defend drawn. The Strike is discarded before Breakthrough. This is where the draw lands |
| `v0114_hand_drill_vicious_card_then_live_break` | No Vicious at the root: the Vicious card is played, then a Strike breaks Toadpole 1's Block (10 -> 7, Vulnerable 2) and one Defend is drawn |

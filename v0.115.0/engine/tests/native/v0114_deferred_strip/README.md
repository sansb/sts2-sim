# Native traces: v0.114.0 deferred death strip (#4473)

These were recorded on the installed Steam game, v0.114.0 (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`). They use
the main checkout's headless harness (`sim/v0.111.0/python/harness`, ported to
v0.114.0 in #4475) and the committed `../probe.py`. `probe.py` skips the
Kaiser Crab arms' display-only `BeforeDeath`, as `run_env.boot()` does.
Without that skip, the dying arm's move faults headless on a null
`NAudioManager.Instance` and the enemy turn never ends. `probe.py` reads the
spec files beside it, so it was copied unchanged next to this spec in a scratch
directory for the recording:

    export STS2_HARNESS_DIR=<main checkout>/sim/v0.111.0/python/harness
    cp ../probe.py v0114_deferred_strip.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/probe.py drive --out <scratch>/out

Every scenario is Ironclad at 80 HP with Thorns 9 against `KAISER_CRAB_BOSS`
at A8 (Crusher 219, Rocket 209), seed `PROBE_KAISER`, and ends one turn.
`tests/v0114_deferred_strip_witnesses.rs` replays each one through the engine
and compares the results.

| scenario | shows |
|---|---|
| `v0114_kaiser_crusher_thorns_mid_move` | Crusher at 4 HP dies to Thorns inside its first attack, and its hit lands nothing. The Rocket rages (Strength 6, Block 99) and attacks into Thorns: Block 90, player 53 |
| `v0114_kaiser_rocket_thorns_mid_move` | The Crusher attacks first (player 59, Crusher 210). The Rocket at 4 HP dies to Thorns inside its own move. The Crusher rages: Strength 6, Block 99 |
| `v0114_kaiser_thorns_control` | Both arms attack into Thorns and live, and nothing rages |
| `v0114_kaiser_thunderclap_kills_both_arms` | (#4485) No Thorns. Both arms at 4 HP; Thunderclap kills both in one batch and the fight ends with only the player left. The first death's walk reaches the second arm's Crab Rage on a corpse that is still in the combat state, while `IsEnding` holds |

`v0114_kaiser_thunderclap_kills_both_arms` was recorded later, for #4485, from
the worktree's harness with the main checkout's `venv`, `dotnet`,
`mock_saves` and `spike.runtimeconfig.json` linked in. The game clears
`CombatHistory` at combat end, so its last snapshot cannot show whether the
corpse took a `PowerReceivedEntry`. It witnesses the end state; the IL reads
in `monsters::crab_rage_after_death` carry the gate order.

# Native traces: Osty dying inside its own AttackCommand (#4488)

These were recorded on the installed Steam game, v0.114.0 (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`). They use
the headless harness (`sim/v0.111.0/python/harness`) and the committed
`../probe.py`. `probe.py` reads the spec files beside it, so it was copied
unchanged next to this spec in a scratch directory for the recording:

    export STS2_HARNESS_DIR=<checkout>/sim/v0.111.0/python/harness
    cp ../probe.py v0114_osty_window.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/probe.py drive --out <scratch>/out

Every scenario is Ironclad at 80 HP with Bound Phylactery against
`TOADPOLES_WEAK`, seed `PROBE_OSTYWINDOW`. Osty is combat id 3, at 1 of 1 HP.
Both Toadpoles (combat ids 1 and 2) are at 20 HP. Thorns 2 is on the first
Toadpole unless the name says `no_thorns`. `tests/v0114_osty_window_witnesses.rs`
pins the facts. The engine side is
`steps::necrobinder_osty::tests::osty_dying_in_its_own_attack_command_matches_the_live_engine`.

`AttackCommand::FromOsty` sets Osty's own `IsAttacking`, so an Osty killed
inside the command keeps its powers until the command ends. Osty can hold
nothing this crate represents except Die For You, which is never stripped. The
`strength` scenarios show the deferral with a Strength 3 that the harness
applies to Osty directly. The engine cannot hold that state, so those two are
native-only.

| scenario | shows |
|---|---|
| `v0114_osty_window_high_five` | High Five (11, Vulnerable 2). The first Toadpole's Thorns kills Osty. Both Toadpoles still take 11 (9 / 9) and Vulnerable 2. The corpse keeps Die For You. The player keeps 80 HP |
| `v0114_osty_window_high_five_no_thorns` | The same with no Thorns. Osty lives, 9 / 9 |
| `v0114_osty_window_high_five_strength` | Osty with Strength 3. The second Toadpole, reached after Osty's death, still takes 14: 6 / 6. The corpse ends with Die For You alone |
| `v0114_osty_window_high_five_strength_no_thorns` | The same with no Thorns. Osty lives, 6 / 6, Strength kept |
| `v0114_osty_window_poke` | Poke (6) on the Thorns Toadpole: 14 / 20, Osty dead |

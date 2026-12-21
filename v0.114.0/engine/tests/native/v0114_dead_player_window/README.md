# Native traces: powers on a dead player before LoseCombat (#4494)

These were recorded on the archived v0.114.0 build (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`,
`STS2_GAME_DIR` pointed at `sim/dll-archive/v0.114.0/data_sts2_macos_arm64`).
They use the worktree's headless harness (`sim/v0.111.0/python/harness`), with
the main checkout's `venv`, `dotnet` and `spike.runtimeconfig.json` linked in
and an empty `mock_saves`. `probe.py` reads the spec files beside it, so it
was copied unchanged next to this spec in a scratch directory:

    export STS2_HARNESS_DIR=<worktree>/sim/v0.111.0/python/harness
    export STS2_GAME_DIR=<main checkout>/sim/dll-archive/v0.114.0/data_sts2_macos_arm64
    cp ../probe.py v0114_dead_player_window.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/probe.py drive --out <scratch>/out

Every scenario is Ironclad with 80 max HP set to 45 HP, against
`TOADPOLES_WEAK`, seed `NATIVE`, A0. Each Toadpole gets 60 Strength, so the
first enemy attack is lethal. The player ends the turn and the enemy turn runs.

At 45 of 80 HP, Red Skull is inactive. The lethal hit's `AfterCurrentHpChanged`
(`<Damage>d__13` `0x448958` IL_0a4f) runs before the `Kill` (IL_0d24), with
the player at 0 HP. Red Skull then applies 3 Strength
(`RedSkull/<ModifyStrengthIfNecessary>d__14` `0x372a68` IL_013b) and sets
`StrengthApplied` (IL_0196-IL_0198), whether or not the Apply landed. Both
revives leave the player at or below half HP, so their heal applies nothing
more. If the player ends with Strength 3, the Apply landed at 0 HP.

| scenario | shows |
|---|---|
| `v0114_red_skull_lizard_tail_lethal` | Lizard Tail revives to 40. Strength 3, and one more `PowerReceivedEntry` than the control |
| `v0114_red_skull_fairy_lethal` | Fairy in a Bottle revives to 24. Strength 3 |
| `v0114_lizard_tail_lethal_no_red_skull` | The control: Lizard Tail alone revives to 40 with no powers |
| `v0114_red_skull_lethal_no_revive` | No reviver: the fight is lost. The Strength still landed (the same extra `PowerReceivedEntry`), and the strip (`<KillWithoutCheckingWinCondition>d__21` `0x44b358` IL_0517) leaves the corpse with no powers |

`tests/v0114_dead_player_window_witnesses.rs` reads every recording. The
engine side is
`damage::red_skull_tests::red_skull_strength_lands_on_the_zero_hp_player_and_a_revive_keeps_it`.

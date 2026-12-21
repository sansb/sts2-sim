# Native traces: Sleight of Flesh breaking Block under Hand Drill + Vicious (#4508)

These were recorded on the archived v0.114.0 build (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`,
`STS2_GAME_DIR` pointed at `sim/dll-archive/v0.114.0/data_sts2_macos_arm64`),
the same way as `../v0114_hand_drill_pending_kill/`: the worktree's headless
harness (`sim/v0.111.0/python/harness`) with the main checkout's `venv`,
`dotnet` and `spike.runtimeconfig.json` linked in and an empty `mock_saves`,
and `../probe.py` copied unchanged next to this spec in a scratch directory:

    export STS2_HARNESS_DIR=<worktree>/sim/v0.111.0/python/harness
    export STS2_GAME_DIR=<main checkout>/sim/dll-archive/v0.114.0/data_sts2_macos_arm64
    cp ../probe.py v0114_sleight_catalog.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/probe.py drive --out <scratch>/out

Every scenario is Ironclad at 80 HP with Hand Drill against `TOADPOLES_WEAK`
(Toadpoles 1 and 2, 24 and 21 max HP), seed `NATIVE`, A0, with Vicious 1 and
Sleight of Flesh 5 applied in that order (one scenario reverses it). The Draw
pile is two Defends over a Strike, so the Hand shows the number of draws.
Sleight's hit is unpowered (`CreatureCmd.Damage` with `ValueProp` 4,
`SleightOfFleshPower/<AfterPowerAmountChanged>d__6` `0x38be20` IL_00ae), so
Vulnerable does not scale it: each hit is 5.
`tests/v0114_sleight_catalog_witnesses.rs` reads and replays every recording.

| scenario | shows |
|---|---|
| `v0114_sleight_break_leg_sweep` | Leg Sweep's Weak 2 fires Sleight, which breaks Toadpole 1's 3 Block (24 -> 22). Hand Drill's Vulnerable 2 draws a Defend and fires Sleight again (22 -> 17) |
| `v0114_sleight_break_leg_sweep_sleight_first` | The same with Sleight of Flesh before Vicious in the listener order: the same result |
| `v0114_sleight_break_tremble` | Tremble's Vulnerable 3 draws a Defend and fires Sleight, which breaks the Block. Hand Drill's Vulnerable 2 draws the second Defend and fires Sleight again: 24 -> 22 -> 17, Vulnerable 5 |
| `v0114_sleight_break_malaise` | Malaise at X = 2: Strength -2 fires Sleight and breaks the Block (24 -> 22 -> 17, one draw), then Weak 2 fires Sleight a third time (17 -> 12) |
| `v0114_sleight_break_piercing_wail` | Piercing Wail on both Toadpoles at 3 Block: each nested Strength -6 fires Sleight and breaks that Toadpole's Block, so each draws once (24 -> 17, 21 -> 14) |
| `v0114_sleight_break_knockdown` | Knockdown's 10 leaves 2 of Toadpole 1's 12 Block. Knockdown 2 fires Sleight, which breaks it (24 -> 21), and Hand Drill's Vulnerable draws and fires Sleight again (21 -> 16) |
| `v0114_sleight_break_shackling_potion` | Shackling Potion (AllEnemies, so the `use` step gives no target) on both Toadpoles at 3 Block: each Strength -7 fires Sleight, which breaks that Toadpole's Block, and Hand Drill's Vulnerable 2 draws a Defend and fires Sleight again (24 -> 22 -> 17, 21 -> 19 -> 14, two Defends) |

The Shackling Potion witness was recorded once the probe's `use` step
stopped crashing the headless harness (#4510). The crash was a cancel: the
first spec gave the potion a target, `UsePotionAction` cancels a use whose
target `PotionModel.IsValidTarget` rejects, and `GameAction.Cancel`'s Godot
`CallDeferred` segfaulted headless. `host.install_headless_cancel` now
handles the cancel, and the probe records it as `Canceled`.

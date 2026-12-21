# Native traces: what a player death removes (#4513)

These were recorded on the archived v0.111.0 build (`sts2.dll` SHA-256
`9cb4f1ad8c9f284aa8fec3122ffd6d780bbf543d875c817abdd12ff63fbf12b4`,
`STS2_GAME_DIR` pointed at `sim/dll-archive/v0.111.0/data_sts2_macos_arm64`).
They use the worktree's headless harness (`sim/v0.111.0/python/harness`), with
the main checkout's `venv`, `dotnet` and `spike.runtimeconfig.json` linked in
and an empty `mock_saves`. `probe.py` reads the spec files beside it, so it
was copied unchanged next to this spec in a scratch directory:

    export STS2_HARNESS_DIR=<worktree>/sim/v0.111.0/python/harness
    export STS2_GAME_DIR=<main checkout>/sim/dll-archive/v0.111.0/data_sts2_macos_arm64
    cp ../probe.py v0111_corpse_strip.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/probe.py drive --out <scratch>/out

The spec is v0.114.0's (`sim/v0.114.0/engine/tests/native/v0114_corpse_strip`)
with the scenario names changed. Every scenario is Ironclad, seed `NATIVE`,
A0, with no relic. The player's powers are applied with `PowerCmd.Apply` (the
player as its own applier). The death strip is
`Creature::RemoveAllPowersAfterDeath` (`0x11dbac`), called from
`<KillWithoutCheckingWinCondition>d__15` (`0x3ebe90` IL_04f1) with no
`IsAttacking` deferral. Its filter (`0x3dad34`) keeps a power that Illusion's
`ShouldPowerBeRemovedOnDeath` (`0xa3a80`) vetoes, which is every power that is
not Type 2, and every `ITemporaryPower`.

| scenario | death | shows |
|---|---|---|
| `v0111_corpse_strip_mixed` | Toadpoles at 60 Strength, enemy turn | No veto: Strength, Dexterity, Vigor, Flex, Ritual, Weak, Vulnerable and Frail all go |
| `v0111_corpse_strip_temporary` | Bloodletting at 2 HP, in the player's turn | No veto: Flex and Speed Potion (temporary) go with their Strength and Dexterity |
| `v0111_corpse_strip_illusion` | The Obscura's Parafright on the roster, enemy turn | Veto: Dexterity, Ritual, Strength and Vigor stay; Weak, Vulnerable and Frail go. Flex has ended with the turn, and Ritual has added 2 |
| `v0111_corpse_strip_illusion_temporary` | Parafright, Bloodletting at 2 HP | Veto: Flex and Speed Potion stay with their Strength and Dexterity; Weak goes |

The four corpses are the same as v0.114.0's. `tests/v0111_corpse_strip_witnesses.rs`
reads every recording and drives the engine through a lethal `EndTurn` with
and without the veto. The engine side is `damage::corpse_strip_tests`.

`v0111_snecko_corpse.spec.json` (#4514) holds three more, each with Snecko Eye
owned and recorded the same way, from that spec. Each kills or nearly kills
the player with Bloodletting at 2 HP:

| scenario | death | shows |
|---|---|---|
| `v0111_snecko_corpse` | Toadpoles, no veto | `ConfusedPower` 1 goes with the player |
| `v0111_snecko_corpse_illusion` | The Obscura's Parafright on the roster | Veto: Strength 5 stays and `ConfusedPower` still goes (Type 2, no `ITemporaryPower`) |
| `v0111_snecko_lizard_revive` | Lizard Tail | No death: the player revives at 40 HP and keeps `ConfusedPower` 1 |

The engine projects Confused from relic ownership, so the boundary projects it
false on a corpse (`boundary.rs` `player_relic_scalar_value`).

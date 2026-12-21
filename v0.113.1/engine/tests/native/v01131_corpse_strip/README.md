# Native traces: what a player death removes (#4513)

These were recorded on the archived v0.113.1 build (`sts2.dll` SHA-256
`a671e9efb86a7b80405133105665867b053c787670d475b4347cf5ccc15cb5fb`,
`STS2_GAME_DIR` pointed at `sim/dll-archive/v0.113.1/data_sts2_macos_arm64`).
They use the worktree's headless harness (`sim/v0.111.0/python/harness`), with
the main checkout's `venv`, `dotnet` and `spike.runtimeconfig.json` linked in
and an empty `mock_saves`. `probe.py` reads the spec files beside it, so it
was copied next to this spec in a scratch directory:

    export STS2_HARNESS_DIR=<worktree>/sim/v0.111.0/python/harness
    export STS2_GAME_DIR=<main checkout>/sim/dll-archive/v0.113.1/data_sts2_macos_arm64
    cp ../probe.py v01131_corpse_strip.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/probe.py drive --out <scratch>/out

When these were recorded, this crate's `probe.py` stamped every recording
`build: "v0.111.0"` with the v0.111.0 DLL hash, whatever DLL it loaded. The
scratch copy had only those two constants changed (`build="v0.113.1"`,
`DLL_SHA256 = "a671e9ef…5cb5fb"`), and the loaded DLL's hash was checked by
hand. Since #4521 `probe.py` stamps `BUILD = "v0.113.1"` and refuses to drive
unless the loaded `sts2.dll` hashes to v0.113.1's, so a fresh recording needs
no edited copy.

The spec is v0.114.0's (`sim/v0.114.0/engine/tests/native/v0114_corpse_strip`)
with the scenario names changed. Every scenario is Ironclad, seed `NATIVE`,
A0, with no relic. The player's powers are applied with `PowerCmd.Apply` (the
player as its own applier). The death strip is
`Creature::RemoveAllPowersAfterDeath` (`0x134d3c`), called from
`<KillWithoutCheckingWinCondition>d__18` (`0x44760c` IL_04f7) with no
`IsAttacking` deferral. Its filter (`0x432db0`) keeps a power that Illusion's
`ShouldPowerBeRemovedOnDeath` (`0xad06b`) vetoes, which is every power that is
not Type 2, and every `ITemporaryPower`.

| scenario | death | shows |
|---|---|---|
| `v01131_corpse_strip_mixed` | Toadpoles at 60 Strength, enemy turn | No veto: Strength, Dexterity, Vigor, Flex, Ritual, Weak, Vulnerable and Frail all go |
| `v01131_corpse_strip_temporary` | Bloodletting at 2 HP, in the player's turn | No veto: Flex and Speed Potion (temporary) go with their Strength and Dexterity |
| `v01131_corpse_strip_illusion` | The Obscura's Parafright on the roster, enemy turn | Veto: Dexterity, Ritual, Strength and Vigor stay; Weak, Vulnerable and Frail go. Flex has ended with the turn, and Ritual has added 2 |
| `v01131_corpse_strip_illusion_temporary` | Parafright, Bloodletting at 2 HP | Veto: Flex and Speed Potion stay with their Strength and Dexterity; Weak goes |

The four corpses are the same as v0.114.0's. `tests/v01131_corpse_strip_witnesses.rs`
reads every recording and drives the engine through a lethal `EndTurn` with
and without the veto. The engine side is `damage::corpse_strip_tests`.

`v01131_snecko_corpse.spec.json` (#4514) holds three more, each with Snecko Eye
owned and recorded the same way, from that spec. Each kills or nearly kills
the player with Bloodletting at 2 HP:

| scenario | death | shows |
|---|---|---|
| `v01131_snecko_corpse` | Toadpoles, no veto | `ConfusedPower` 1 goes with the player |
| `v01131_snecko_corpse_illusion` | The Obscura's Parafright on the roster | Veto: Strength 5 stays and `ConfusedPower` still goes (Type 2, no `ITemporaryPower`) |
| `v01131_snecko_lizard_revive` | Lizard Tail | No death: the player revives at 40 HP and keeps `ConfusedPower` 1 |

The engine projects Confused from relic ownership, so the boundary projects it
false on a corpse (`boundary.rs` `player_relic_scalar_value`).

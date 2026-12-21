# Native traces: what a player death removes (#4502)

These were recorded on the archived v0.114.0 build (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`,
`STS2_GAME_DIR` pointed at `sim/dll-archive/v0.114.0/data_sts2_macos_arm64`).
They use the worktree's headless harness (`sim/v0.111.0/python/harness`), with
the main checkout's `venv`, `dotnet` and `spike.runtimeconfig.json` linked in
and an empty `mock_saves`. `probe.py` reads the spec files beside it, so it
was copied unchanged next to this spec in a scratch directory (`v0114_aeonglass_corpse` was recorded after #4517 added `power_displays` to it):

    export STS2_HARNESS_DIR=<worktree>/sim/v0.111.0/python/harness
    export STS2_GAME_DIR=<main checkout>/sim/dll-archive/v0.114.0/data_sts2_macos_arm64
    cp ../probe.py v0114_corpse_strip.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/probe.py drive --out <scratch>/out

Every scenario is Ironclad, seed `NATIVE`, A0, with no relic. The player's
powers are applied with `PowerCmd.Apply` (the player as its own applier).
The death strip is `Creature::RemoveAllPowersAfterDeath` (`0x1358b0`), called
from `<KillWithoutCheckingWinCondition>d__21` (`0x44b358` IL_0517). Its filter
(`0x436c84`) keeps a power that Illusion's
`ShouldPowerBeRemovedOnDeath` (`0xad86b`) vetoes, which is every power that is
not Type 2, and every `ITemporaryPower`.

| scenario | death | shows |
|---|---|---|
| `v0114_corpse_strip_mixed` | Toadpoles at 60 Strength, enemy turn | No veto: Strength, Dexterity, Vigor, Flex, Ritual, Weak, Vulnerable and Frail all go |
| `v0114_corpse_strip_temporary` | Bloodletting at 2 HP, in the player's turn | No veto: Flex and Speed Potion (temporary) go with their Strength and Dexterity |
| `v0114_corpse_strip_illusion` | The Obscura's Parafright on the roster, enemy turn | Veto: Dexterity, Ritual, Strength and Vigor stay; Weak, Vulnerable and Frail go. Flex has ended with the turn, and Ritual has added 2 |
| `v0114_corpse_strip_illusion_temporary` | Parafright, Bloodletting at 2 HP | Veto: Flex and Speed Potion stay with their Strength and Dexterity; Weak goes |
| `v0114_aeonglass_corpse` | Aeonglass, Defend then Bloodletting at 2 HP | The player never holds Withering Presence. The Aeonglass does, and its countdown (`power_displays`) is 6, 5 after Defend, and still 5 after the killing Bloodletting (#4517) |

`tests/v0114_corpse_strip_witnesses.rs` reads every recording and drives the
engine through a lethal `EndTurn` with and without the veto. The engine side
is `damage::corpse_strip_tests`.

`v0114_snecko_corpse.spec.json` (#4514) holds three more, each with Snecko Eye
owned and recorded the same way, from that spec. Each kills or nearly kills
the player with Bloodletting at 2 HP:

| scenario | death | shows |
|---|---|---|
| `v0114_snecko_corpse` | Toadpoles, no veto | `ConfusedPower` 1 goes with the player |
| `v0114_snecko_corpse_illusion` | The Obscura's Parafright on the roster | Veto: Strength 5 stays and `ConfusedPower` still goes (Type 2, no `ITemporaryPower`) |
| `v0114_snecko_lizard_revive` | Lizard Tail | No death: the player revives at 40 HP and keeps `ConfusedPower` 1 |

The engine projects Confused from relic ownership, so the boundary projects it
false on a corpse (`boundary.rs` `player_relic_scalar_value`).

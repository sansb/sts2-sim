# Native traces: v0.114.0 attacker death window (#4480)

These were recorded on the installed Steam game, v0.114.0 (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`). They use
the headless harness (`sim/v0.111.0/python/harness`, ported to v0.114.0 in
#4475) and the committed `../probe.py`. `probe.py` reads the spec files beside
it, so it was copied unchanged next to this spec in a scratch directory for the
recording:

    export STS2_HARNESS_DIR=<checkout>/sim/v0.111.0/python/harness
    cp ../probe.py v0114_attacker_window.spec.json <scratch>/
    $STS2_HARNESS_DIR/venv/bin/python <scratch>/probe.py drive --out <scratch>/out

Every scenario is Ironclad at 80 max HP against `TOADPOLES_WEAK`, seed
`PROBE_DEADDEALER`. Thorns 2 is on the first Toadpole (combat id 1). The second
Toadpole is at 20 HP. A player at 2 HP dies to the retaliation, and one at 3
HP lives on 1. `tests/v0114_attacker_window_witnesses.rs` pins the facts. The
engine side is `damage::tests::the_attacking_players_window_matches_the_live_engine`.

A player killed inside its own `AttackCommand` keeps its hooks and powers until
that command ends. Timber and Echoing Slash open an `AttackContext` instead,
which never sets `IsAttacking`, so their player is deactivated at once.

| scenario | shows |
|---|---|
| `v0114_attacker_window_strike_melancholy` | Strike on the first Toadpole at 5 HP, player at 2 HP. Both die. Melancholy in Hand goes 3 -> 1, one discount for each death |
| `v0114_attacker_window_strike_melancholy_live` | The same at 3 HP. Only the Toadpole dies: Melancholy 2 |
| `v0114_attacker_window_timber_melancholy` | Timber instead of Strike at 2 HP. The Toadpole's death comes after the deactivation: Melancholy 2 |
| `v0114_attacker_window_thunderclap_boot` | Thunderclap with The Boot, the first Toadpole at 20, player at 2 HP. The second receiver comes after the player's death and still takes The Boot's 5: 15 / 15 |
| `v0114_attacker_window_thunderclap_boot_live` | The same at 3 HP: 15 / 15 |
| `v0114_attacker_window_thunderclap_cannon` | Thunderclap+ (7) with Miniature Cannon at 2 HP: 10 / 10 |
| `v0114_attacker_window_thunderclap_cannon_live` | The same at 3 HP: 10 / 10 |
| `v0114_attacker_window_thunderclap_shrink` | Thunderclap with a self-applied `ShrinkPower` 1 on the player at 2 HP. The second receiver is still shrunk: 18 / 18. The player ends with no powers |
| `v0114_attacker_window_thunderclap_shrink_live` | The same at 3 HP: 18 / 18, Shrink kept |
| `v0114_attacker_window_echoing_slash_shrink` | Echoing Slash (10) with the same Shrink at 2 HP. The first receiver is shrunk (13), and the second, after the immediate strip, is not (10) |

`ShrinkPower/<AfterDeath>d__16::MoveNext` (`0x38b2e4`) keeps a Shrink whose
applier is the dead player (IL_002a-IL_004a), so the self-applied instance
here goes only with `RemoveAllPowersAfterDeath`.

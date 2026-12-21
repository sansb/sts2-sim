# v0.115.0 damage-path witnesses (lane A, #4726)

Recorded on the installed Steam game, v0.115.0 (`sts2.dll` SHA-256
`370a9fc5e3067839d4007b17d976cdb27a4f6ae9f9aa6714471c1ca5db77f76d`, the copy
in `sim/dll-archive/v0.115.0/`), with the headless harness and `../probe.py
drive --out . NAME`, from `v0115_damage_path.spec.json`. Snapshots carry
`rows`, the combat history's `DamageReceivedEntry` list as `["dmg",
receiver, dealer, blocked, unblocked, overkill, killed, props]`, which this
lane adds to `probe.py`. The spec's `["block", id, n]` step sets Block
before the root snapshot. The Suck and Tainted scenarios run at ascension
10, which is the sweep root's, so `replay::compare` drives them; the Thorns
scenarios run at ascension 0 and are driven on hand-built states.

| Recording | Pins |
|---|---|
| `v0115_thorns_inferno_strike`, `_twin_strike`, `_thunderclap`, `_strike_horn`, `_strike_ends` | Toadpole 3 HP, Thorns 2, Inferno 6: Inferno kills the receiver mid-hit and the recomputed hit is all zero and unkilled (`0x457504` IL_04b2) |
| `v0115_thorns_inferno_strike_live` | receiver 20 -> 14 -> 8, an unkilled 6 |
| `v0115_thorns_inferno_strike_survives`, `_zero` | receiver 10 (8) -> Inferno 4 (2) -> killed by the recomputed 6 (v0.114.0 left it dead, never killed) |
| `v0115_thorns_inferno_omnislice` | the corpse's zero result spills 0 |
| `v0115_thorns_inferno_echoing_slash` | the moved receiver is killed, earning a second wave |
| `v0115_thorns_zombie_*` | v0.114.0's un-killed 0-HP shapes, now ordinary kills (Gremlin Horn grants; the corpse skips Twin Strike's second hit, Thunderclap and the enemy turn) |
| `v0115_player_thorns_explosive`, `_osty` | the player's Thorns kills the dealer, then the dealer's hit is recomputed and lands (through Osty's redirect) |
| `v0115_thorns_boot_dead_dealer` | a Thorns-killed player's Thunderclap still lands on both Toadpoles |
| `v0115_suck_*` | Suck counts the player's own unblocked loss only (`0x39c250`): Osty absorbing or dying does not count |
| `v0115_tainted_prism` | Tainted adds to the enemy hit and is removed at the player's next turn start (`0x39d344`) |

Tests: `tests/v0115_damage_path_witnesses.rs`.

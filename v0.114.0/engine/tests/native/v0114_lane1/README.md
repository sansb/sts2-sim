# Native traces: v0.114.0 shared damage path and deaths (lane 1)

Recorded on the installed Steam game, v0.114.0 (`sts2.dll` SHA-256
`ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310`, the copy
in `sim/dll-archive/v0.114.0/`), with the headless harness
(`sim/v0.111.0/python/harness`) and `../probe.py`. Scenarios are in
`v0114_lane1_damage.spec.json`; each `*.native.json` is `probe.py drive`
output (`v0114_unmovable_distinct_plays` holds only answer `0`, the one answer
its script can follow). `tests/v0114_lane1_witnesses.rs` pins the facts the
engine's doc comments cite.

The spec file sits in this subdirectory, not beside `probe.py`, because it
uses three setup steps the committed probe does not have: `["block", id, n]`
(`Creature::set_Block`), `["kill", id]` (`CreatureCmd.Kill`) and a scenario
key `relic_set` (`{"WUPPY": {"MaxHp": 60, "CurrentHp": 0}}`, the relic's
setters before the fight). The snapshots also carry `rows`, the combat
history with each `DamageReceivedEntry` as `["dmg", receiver, dealer,
blocked, unblocked, overkill, killed, props]`.

The harness and probe needed three v0.114.0 API fixes to run at all.
These traces were recorded with a patched scratch copy; the fixes are now in
the harness's `host.py` (#4475):

- `RunState.CreateForTest` gained an `isCustomGame` parameter.
- The `CombatState` constructor now takes `runModels` and `dominion` after
  `badgeModels`, in place of `MultiplayerScalingModel`.
- `CardSelectCmd.PushSelector` is gone; the local selector is
  `RunManager.Instance.CardSelectorStack.UseLocalSelector(selector)`.

| scenario | shows |
|---|---|
| `v0114_thorns_inferno_strike`, `_twin_strike`, `_thunderclap` | Toadpole 3 HP, Thorns 2, Inferno 6: the receiver dies to Inferno and then takes the dry run's killed result (3, overkill 3/2/1, `Move`) |
| `v0114_thorns_inferno_strike_horn` | the same with Gremlin Horn: energy 3, one death walk |
| `v0114_thorns_inferno_strike_ends` | the same ending the combat |
| `v0114_thorns_inferno_strike_live` | receiver 20 -> Inferno 14 -> 8, an unkilled 6 |
| `v0114_thorns_inferno_strike_survives`, `_zero` | receiver 10 (8) -> Inferno 4 (2) -> 0 under an unkilled 6: dead, never killed, still in combat with Thorns |
| `v0114_thorns_inferno_echoing_slash` | the corpse's killed row earns a second wave |
| `v0114_thorns_inferno_omnislice` | the dry run's 3 + 5 spills 8 |
| `v0114_hard_to_kill_block_5`, `_block_12` | HardToKill 9 caps HP lost after Block |
| `v0114_necro_scroll_*` | the player's result before Osty's; three Paper Cuts |
| `v0114_thorns_kills_scroll_mid_attack`, `_lone_` | a Scroll killed by Thorns in its own attack still cuts, even as the combat ends |
| `v0114_wuppy_saved_dead` | a saved 0-HP Wuppy is added dead with no death (Melancholy 3) |
| `v0114_unmovable_distinct_plays` | Unmovable 2 counts Evil Eye's two gains as one play |
| `v0114_osty_pending_lethal` | WHIRL 7 kills the player (2 HP) and Osty (1 HP): Necro Mastery, dealt by the dead player, hits nothing (both Toadpoles stay at 1); Melancholy 3 -> 2. Its snapshots add `pile_costs`, every pile's resolved costs |

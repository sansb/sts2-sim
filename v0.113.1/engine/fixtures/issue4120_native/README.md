# Native trace: a Waterfall Giant revived on its own move (#4120)

Recorded from the archived v0.111.0 `sts2.dll` (SHA-256 `9cb4f1ad…`) with
`python/harness/probe_relic_hook_choice.py drive`, the scenario given through
`STS2_PROBE_SPECS` (the file's `spec` is the script that ran), headless mode.
It runs `ENCOUNTER.WATERFALL_GIANT_BOSS` on seed `RV3921A`, as an Ironclad at
80 HP with ten Defends and Thorns 3, the Giant set to 2 HP. It is replayed by
`src/engine/puzzle/tests/after_card_played.rs`.

| file | what it records |
|---|---|
| `wfg_thorns_own_move.json` | Four turn ends. PRESSURIZE applies Steam Eruption 15. STOMP hits the player, Thorns kills the Giant, and Steam Eruption revives it as the sentinel at 18. ABOUT_TO_BLOW performs and leaves the player at 65. EXPLODE hits for 18 and the fight ends. |

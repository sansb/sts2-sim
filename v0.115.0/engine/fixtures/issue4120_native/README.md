# Native trace: a Waterfall Giant revived on its own move (#4120)

Recorded natively from the archived v0.115.0 `sts2.dll` (SHA-256
`370a9fc5e3067839d4007b17d976cdb27a4f6ae9f9aa6714471c1ca5db77f76d`, #4726)
with `python/harness/probe_relic_hook_choice.py drive`, the scenario given
through `STS2_PROBE_SPECS` (the file's `spec` is the script that ran),
headless mode. The probe stamps `build` and `dll_sha256` with v0.111.0's
constants; the file carries the build that ran. It runs
`ENCOUNTER.WATERFALL_GIANT_BOSS` on seed `RV3921A`, as an Ironclad at 80 HP
with ten Defends and Thorns 3, the Giant set to 2 HP. It is replayed by
`src/engine/puzzle/tests/after_card_played.rs`.

This recording replaces the v0.113.0 Rust-derived re-pin of the v0.111.0
native trace, which is in git history. The two agree at every point except
the `rng.rng` (Shuffle) stream, at counter 1 here and 9 in the re-pin.

| file | what it records |
|---|---|
| `wfg_thorns_own_move.json` | Four turn ends. PRESSURIZE applies Steam Eruption 15. STOMP hits the player, Thorns kills the Giant, and Steam Eruption revives it as the sentinel at 999999999 HP. v0.115.0 strips the revived Giant at once (`<KillWithoutCheckingWinCondition>d__21` `0x459f34` IL_050a-IL_0519) and keeps Steam Eruption, which reads 18 after STOMP. ABOUT_TO_BLOW performs and leaves the player at 65. EXPLODE hits for 18 and the fight ends at 47. |

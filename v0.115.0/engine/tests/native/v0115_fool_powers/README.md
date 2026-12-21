# v0.115.0 Fool power witnesses (lane A, #4726)

Recorded on the archived v0.115.0 `sts2.dll` with `probe.py drive --out .
NAME` (every run stamps `build: v0.115.0` and the DLL's sha256), from
`v0115_fool_powers.spec.json`. This lane adds one snapshot field to `tests/native/probe.py`,
`show_off_aim`: each Show Off card's `CurrentAim` by pile. Every spec runs at ascension 10, which is the sweep root's.

| Recording | Pins |
|---|---|
| `v0115_dislike_you_next_turn_arrow` | Dislike You survives the end turn; the next Quick Shot is x1.5 and removes it |
| `v0115_rain_shot_removes_dislike_you` | Rain Shot removes the primary target's Dislike You (`0x4e3120` IL_0266-IL_0271) |
| `v0115_ki_verse_next_turn` | Ki Verse survives the end turn; Wah Blast spends it next turn |
| `v0115_show_off_arrow_kill` | An arrow kill grows Show Off (Aim 5 -> 8) and removes the instance |
| `v0115_show_off_arrow_no_kill` | An arrow with no kill removes the instance, no growth |
| `v0115_show_off_persists` | An unused Show Off survives the end turn |
| `v0115_show_off_strike_kill` | A non-arrow kill leaves Show Off alone |
| `v0115_show_off_minion_kill` | A Minion kill (Fabricator's Zapbot) counts. Native-only, because the engine's Fabricator spawns a different pair from this root |
| `v0115_compost_osty_death` | Compost grants energy when Osty dies (Bone Shards) |

Tests: `tests/v0115_fool_powers_witnesses.rs`.

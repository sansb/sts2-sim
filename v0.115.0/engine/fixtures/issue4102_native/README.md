# Native traces: a choice inside Brightest Flame's Draw (#4102)

Recorded from the archived v0.111.0 `sts2.dll` (SHA-256 `9cb4f1ad…`) with
`python/harness/probe_relic_hook_choice.py drive`, the scenarios given
through `STS2_PROBE_SPECS` (each file's `spec` is the script that ran),
headless mode. Every scenario runs `ENCOUNTER.TOADPOLES_WEAK` on the probe's
default seed, as an Ironclad at 80 HP with 9 Energy, with the game's
`TestCardSelector` as the local selector. They are replayed by
`src/engine/puzzle/tests/after_card_played/brightest_flame_native.rs`.

| file | what it records |
|---|---|
| `bf_stratagem.json`, `bf_stratagem_plus.json` | Stratagem played first. Brightest Flame's Draw takes the one Draw-pile card, then reshuffles five Discard cards against Amount 1: the pick pauses the play with the Energy already gained. Each of the five answers finishes the Draw, then loses 2 max HP. |
| `bf_seeker.json`, `bf_seeker_plus.json` | Hellraiser live. The first drawn card is Seeker Strike, AutoPlayed; its pick from the Draw pile pauses the play. Each of the three answers finishes the Strike, the rest of the Draw and then the max-HP loss. |
| `bf_seeker_kill.json` | As above, with a Strike first killing one Toadpole and the other at 5 HP: the AutoPlayed Seeker Strike kills the last enemy, the game opens no pick, and the max-HP loss still lands. |

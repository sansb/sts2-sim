"""The Dread run mode's powers (#4285).

v0.113.0 `GameMode.Dread` (3) gives every non-boss fight of an act that
act's boss `DominionModel` as a hook listener (`DreadRunModel::
ApplyCurrentDominion` RVA 0xe2f1c, `CombatState/<IterateHookListeners>d__74`
RVA 0x455184 IL_029a-IL_02a8). Six Dominions act through a power no
standard fight applies; the behaviour is in the Rust crate
(`src/engine/dread/`), cited there. This module only names the fields:

* `aeonglass_dominion` -- `AeonglassDominionPower` (RVA 0xa7e02 ff.), on the
  player: one Wither on top of the draw pile before every hand draw.
* `insatiable_dominion` -- `InsatiableDominionPower` (0xad997 ff.), on the
  player: `2 + TurnNumber` unpowered damage after each of its turns.
* `lagavulin_matriarch_dominion` -- `LagavulinMatriarchDominionPower`
  (0xae1d7 ff.), on the player: minus one Strength and Dexterity at the end
  of its first turn, then gone.
* `you_are_mine` -- `YouAreMinePower` (0xb5e42 ff.), on the player: Weak,
  Vulnerable and Frail of its amount at the start of turn two, then gone.
* `explosive` -- `ExplosivePower` (0xab567 ff.), on a monster: its amount as
  unpowered damage to the living players when the owner dies.
* `amnesia` -- `AmnesiaPower` (0xa81bf ff.), on the player, from the
  Knowledge Demon Dominion's Sloth-or-Amnesia choice: two fewer cards in the
  hand draw and one energy lost at the turn start, gone at the end of the
  player's side.

The player spellings are the ones `rust_replay.NATIVE_PLAYER_POWER_FIELDS`
derives from the model id.
"""

POWER_FIELDS = frozenset({
    "aeonglass_dominion",
    "amnesia",
    "explosive",
    "insatiable_dominion",
    "lagavulin_matriarch_dominion",
    "you_are_mine",
})

VOCABULARY = {"PowerId": POWER_FIELDS}
STEP_KIND_FAMILIES: dict[str, str] = {}
REMOVED: dict[str, frozenset[str]] = {}


def apply(registry):
    assert not (POWER_FIELDS & registry.MODELED_POWER_FIELDS), \
        "dread power fields already modeled"
    registry.MODELED_POWER_FIELDS = frozenset(
        registry.MODELED_POWER_FIELDS | POWER_FIELDS)
    return registry

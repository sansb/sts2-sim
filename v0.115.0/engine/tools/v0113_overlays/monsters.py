"""v0.113.0 monster move tables (#4181): the rows the bump changed.

Every rewrite below asserts the frozen v0.111.0 row it replaces, so a stale
assumption about the snapshot fails here instead of shipping a silent merge,
and cites the v0.113.0 IL (`sts2.dll` v0.113.0) it was read from. Constant
numbers are not the overlay's to choose: each `AscensionTier` here is joined
by name to the assembly's own triple (`tools/move_constant_sites.py`), and a
disagreement fails codegen.

Monsters the bump touched only by a callee-signature ripple (the reshaped
`CreatureCmd.Damage/Kill`, `AttackCommand` VFX/SFX arguments, `VfxCmd`'s new
argument, generic-instantiation tokens) have no row here; the port's report
lists them. `AscensionHelper.IsDread` branches are the Dread run mode's. They
were refused at entry until #4285, which models them: the getter values come
from the assembly (`dll_content.monster_dread_getters`), and the one table
change they need is the Queen's DREAD_INITIAL_MOVE row below.

Classification of the 33 changed monster types (v0.111.0 vs v0.113.0 IL,
normalized for tokens, offsets and local slots):

* Table change, here: Rocket, Tunneler, Infested Prism, Queen.
* Body change in `src/`: Aeonglass (Withers to a random Discard position),
  Ceremonial Beast (Plow's Strength needs PlowPower), Thieving Hopper
  (CombatCardSelection stream, Quest cards excluded), Axebot (HP now one
  value; read from the assembly by `dll_content`).
* Dread only (modeled by #4285 in `src/`, from generated values): Crusher
  and Rocket Plating, Lagavulin Matriarch, Soul Fysh's third Beckon, Test
  Subject, The Insatiable HP and Sandpit, Torch Head Amalgam, Vantom
  Slippery and Prepare, Kin Follower's third index, Ceremonial Beast
  HP/Ritual/Plow Strength, Aeonglass's Wither pile and count, Knowledge
  Demon's Disintegration array, Waterfall Giant's Steam boost, the Queen's
  opening state and Burn Bright Strength.
* Blitz only: Gremlin Merc's no-steal.
* Ripple only: Corpse Slug, Devoted Sculptor (field 9 became a literal 9),
  Fat Gremlin, Gas Bomb (its new `IsDead` guard is the engine's existing
  `hp > 0`), Haunted Ship, Knowledge Demon (same Disintegration array
  outside Dread), Living Shield, Mawler, Nibbit, Noisebot, Osty, Snapping
  Jaxfruit, Terror Eel, Twig Slime S, Waterfall Giant (Steam boost still 3
  outside Dread), Vantom Prepare (still 2 outside Dread), The Insatiable
  Sandpit (still 4 outside Dread).
* Tough Egg's Hatch filter also spares `ImpaledPower`, a v0.113.0 power the
  engine does not carry yet; inert until it does.
"""

import dataclasses  # noqa: F401 - kept for parity with the sibling overlays

#: Move kinds the overlays below introduce.
VOCABULARY = {
    "MoveKind": frozenset({"attack_vuln_vital"}),
}

#: Card step kinds: none (monster moves only).
STEP_KIND_FAMILIES = {}

#: Monster-move kinds the overlays below introduce -> the `src/moves` family
#: that owns the body. Infested Prism is an elite-pool monster
#: (`content/encounters/elite.py::_prisms`), which is where its v0.111.0
#: `attack_block_vital` body lived.
MOVE_KIND_FAMILIES = {
    "attack_vuln_vital": "elite",
}

#: Vocabulary v0.113.0 no longer carries. `attack_block_vital` was Infested
#: Prism's v0.111.0 Pulsate; no v0.113.0 row uses it.
REMOVED = {
    "MoveKind": frozenset({"attack_block_vital"}),
}


def _replace_loop(loops, kind, expected, rows):
    assert loops[kind] == expected, f"{kind} v0.111.0 loop changed under us"
    loops[kind] = rows


def apply(registry):
    tier = registry.AscensionTier
    loops = dict(registry.LOOPS)

    # Rocket (Kaiser Crab's right claw). v0.113.0
    # `Rocket::GenerateMoveStateMachine` RVA 0xc79e8 builds six states:
    # CALCULATING_MOVE (IL_0012, SingleAttackIntent(get_CalculatingDamage)),
    # PRECISE_SMASH_MOVE (IL_003d) and PRECISE_SMASH_MOVE_2 (IL_0068), both
    # `PreciseSmashMove` with SingleAttackIntent(get_PreciseSmashDamage),
    # CHARGE_UP_MOVE (IL_0093, BuffIntent), ROCKET_CLAW_MOVE (IL_00b9,
    # SingleAttackIntent(get_RocketClawDamage)) and RECHARGE_MOVE (IL_00e5,
    # SleepIntent). Only five are reachable (#4202): the follow-up chain
    # IL_010b-IL_012f is CALCULATING (loc1) -> PRECISE_SMASH (loc2) ->
    # CHARGE_UP (loc4) -> ROCKET_CLAW (loc5) -> RECHARGE (loc6) -> CALCULATING,
    # and the machine starts on loc1 (IL_0161-IL_0163). PRECISE_SMASH_MOVE_2
    # (loc3) is added to the state list (IL_0142-IL_0144) but no
    # `set_FollowUpState` targets it, and its id string occurs once in the
    # user-string heap, so no rotation row is generated for it. The move
    # bodies are the v0.111.0 ones renamed: `<CalculatingMove>d__35` RVA
    # 0x3ac56c, `<PreciseSmashMove>d__36` RVA 0x3ac87c and
    # `<RocketClawMove>d__38` RVA 0x3acb04 differ from TargetingReticle /
    # PrecisionBeam / Laser only in the damage getter they call, each one
    # `DamageCmd.Attack(getter).FromMonster(...).Execute`. The getters are
    # `GetValueIfAscension(9, 4, 3)` RVA 0xc799e, `(9, 20, 18)` RVA 0xc79a9 and
    # `(9, 35, 31)` RVA 0xc79b6 (RocketClaw adds 5 under IsDread only,
    # IL_000c-IL_0017). The rotation is v0.111.0's (RVA 0xbc944) renamed.
    _replace_loop(
        loops, "ROCKET",
        (("TARGETING_RETICLE_MOVE", "attack", (tier(9, 4, 3), 1)),
         ("PRECISION_BEAM_MOVE", "attack", (tier(9, 20, 18), 1)),
         ("CHARGE_UP_MOVE", "buff_strength", (tier(9, 3, 2),)),
         ("LASER_MOVE", "attack", (tier(9, 35, 31), 1)),
         ("RECHARGE_MOVE", "none", ())),
        (("CALCULATING_MOVE", "attack", (tier(9, 4, 3), 1)),
         ("PRECISE_SMASH_MOVE", "attack", (tier(9, 20, 18), 1)),
         ("CHARGE_UP_MOVE", "buff_strength", (tier(9, 3, 2),)),
         ("ROCKET_CLAW_MOVE", "attack", (tier(9, 35, 31), 1)),
         ("RECHARGE_MOVE", "none", ())))

    # Tunneler. v0.113.0 `Tunneler::GenerateMoveStateMachine` RVA 0xce738
    # renames BELOW_MOVE to FROM_BELOW_MOVE (IL_006a, `FromBelowMove`,
    # SingleAttackIntent(get_FromBelowDamage) IL_0084), still its own
    # follow-up (IL_00c9-IL_00cb). `<FromBelowMove>d__31` RVA 0x3b784c is the
    # v0.111.0 `<BelowMove>` body with the getter renamed, and
    # `get_FromBelowDamage` RVA 0xce712 is `GetValueIfAscension(9, 28, 24)`
    # (v0.111.0 `get_BelowDamage` was (9, 26, 23)). The trailing 2 is the
    # loop-back index (FROM_BELOW follows itself).
    old = loops["TUNNELER"]
    assert old[2] == ("BELOW", "attack", (tier(9, 26, 23), 1), 2), \
        "Tunneler BELOW row"
    loops["TUNNELER"] = old[:2] + (
        ("FROM_BELOW", "attack", (tier(9, 28, 24), 1), 2),)

    # Infested Prism. v0.113.0 `InfestedPrism::GenerateMoveStateMachine`
    # RVA 0xc190c: JAB_MOVE (IL_0012) -> JAB_MOVE_2 (IL_003d, the same
    # `JabMove` with SingleAttackIntent(get_JabDamage)) -> WHIRLWIND_MOVE
    # (IL_0068) -> PULSATE_MOVE (IL_0099) -> JAB_MOVE (IL_00d6-IL_00ef).
    # RADIATE_MOVE and its getters are gone. PULSATE's intents are now
    # SingleAttack + Debuff + Buff (IL_00aa-IL_00c9), and
    # `<PulsateMove>d__29::MoveNext` RVA 0x3a349c attacks for
    # get_PulsateDamage (IL_002d, `GetValueIfAscension(9, 10, 8)` RVA
    # 0xc18ab), then `PowerCmd.Apply<VulnerablePower>(targets, 1, prism)`
    # (IL_00c6-IL_00de, `Decimal.One`) where v0.111.0 gained PulsateBlock,
    # then `Apply<VitalSparkPower>(self, get_VitalSparkAmount)`
    # (IL_0139-IL_0157, `GetValueIfAscension(9, 3, 2)` RVA 0xc18a0).
    _replace_loop(
        loops, "INFESTED_PRISM",
        (("JAB", "attack", (tier(9, 17, 15), 1)),
         ("RADIATE", "attack_block",
          (tier(9, 13, 11), 1, tier(9, 13, 11))),
         ("WHIRLWIND", "attack", (tier(9, 6, 5), 3)),
         ("PULSATE", "attack_block_vital",
          (tier(9, 10, 8), 1, tier(8, 22, 20), tier(9, 3, 2)))),
        (("JAB", "attack", (tier(9, 17, 15), 1)),
         ("JAB_2", "attack", (tier(9, 17, 15), 1)),
         ("WHIRLWIND", "attack", (tier(9, 6, 5), 3)),
         ("PULSATE", "attack_vuln_vital",
          (tier(9, 10, 8), 1, 1, tier(9, 3, 2)))))

    # Queen. v0.113.0 `<BurnBrightForMeMove>d__47::MoveNext` RVA 0x3ab598
    # stores `IsDread ? 2 : 1` into `strengthAmount` (IL_00a6-IL_00b1) where
    # v0.111.0 stored `GetValueIfAscension(9, 1, 1)`; outside Dread the
    # Strength is the constant 1. The Block (20) is unchanged. The registry
    # row holds the Standard 1, and `move_constant_sites` joins the argument
    # to that inline ternary, so the generated row is an `Arg::DreadTier`
    # (#4285).
    old = loops["QUEEN"]
    burn = old[2]
    assert burn == ("BURN_BRIGHT_FOR_ME_MOVE", "queen_burn_bright",
                    (tier(9, 1, 1), 20), ("queen_amalgam_alive", 2, 3)), \
        "Queen BURN_BRIGHT row"
    #
    # Dread (#4285). `Queen::GenerateMoveStateMachine` RVA 0xc73dc builds a
    # third opening state, DREAD_INITIAL_MOVE (IL_005d-IL_008a,
    # `DreadInitialMove`, CardDebuffIntent + DebuffIntent), follows it with
    # YOURE_MINE_NOW_BRANCH (IL_0195-IL_0198), the same conditional state
    # YOU_ARE_MINE_MOVE is followed by (IL_015f-IL_0162), and makes it the
    # machine's initial state when `AscensionHelper.IsDread` (IL_0249-IL_0254,
    # PUPPET_STRINGS_MOVE otherwise). `<DreadInitialMove>d__46::MoveNext` is
    # PUPPET_STRINGS_MOVE's body followed by YOU_ARE_MINE_MOVE's:
    # `Apply<ChainsOfBindingPower>(targets, get_ChainsOfBindingAmount)`
    # (IL_00d3-IL_00e5, the getter RVA 0xc72d2 is `ldc.i4.3`), then
    # `Apply<FrailPower>`, `Apply<WeakPower>` and `Apply<VulnerablePower>` of
    # 99 each (IL_014e-IL_015d, IL_01c6-IL_01d5, IL_023e-IL_024d). So the row
    # is the Puppet Strings kind with the debuff amount as a second argument,
    # and YOU_ARE_MINE_MOVE's conditional successor. It is appended, so the
    # six v0.111.0 positions keep their indices; nothing follows into it.
    assert old[0] == ("PUPPET_STRINGS_MOVE", "queen_puppet_strings", (3,)), \
        "Queen PUPPET_STRINGS row"
    assert old[1] == ("YOU_ARE_MINE_MOVE", "queen_youre_mine", (99,),
                      ("queen_amalgam_alive", 2, 3)), "Queen YOU_ARE_MINE row"
    assert len(old) == 6, "Queen v0.111.0 loop length"
    loops["QUEEN"] = old[:2] + (
        (burn[0], burn[1], (1, 20), burn[3]),) + old[3:] + (
        ("DREAD_INITIAL_MOVE", "queen_puppet_strings", (3, 99),
         ("queen_amalgam_alive", 2, 3)),)

    registry.LOOPS = loops

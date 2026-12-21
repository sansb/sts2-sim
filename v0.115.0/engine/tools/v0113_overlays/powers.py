"""v0.113.0 powers (#4181): classification record; no registry row changes.

The 37 changed power types, v0.111.0 vs v0.113.0 IL (normalized for tokens,
offsets and local slots). Behaviour lives in the Rust crate, cited there.

* Ported: Buffer (spares a Brightest Flame-sourced loss,
  `BufferPower::ModifyHpLostAfterOstyLate` RVA 0xa8a69,
  `damage::commit_player_hp_loss_buffered`); One For All (an AutoPlay reads
  `Resources.EnergyValue`, 0xaf3b4, `damage::one_for_all_additive`);
  Nightmare (`EndOfTurnCleanup` on its clone, 0xaef04,
  `selection::apply_nightmare`).
* Ported by the engine-core lane: Entropy (CombatCardGeneration) and
  Stampede (CombatCardSelection) stream moves.
* Equivalent on the represented surface: Doom (`DoomKill` now skips a dead
  or removed creature, which `turn::doom_enemy_side_end_apply` already
  does); Ritual (`WasJustAppliedByEnemy` only on the enemy side; every
  represented Ritual apply is an enemy move); Shrink (no removal when the
  dead applier is a player: solo only); Sic Em (`InstancedPerApplier`: one
  applier in solo); Thorns (the `Omnislice` arm is gone because Omnislice's
  v0.113.0 spill is powered, props 8: the cards lane owns Omnislice);
  Pale Blue Dot (display only).
* Ripple only: Artifact, Borrowed Time, Corruption, Curious, Free Attack,
  Free Power, Free Skill, Tangled, Veilpiercer, Void Form (stobj tokens);
  Disintegration, Galvanic, Serpent Form (VfxCmd's new argument); Haunt,
  Thunder (`CreatureCmd.Damage` `ModifyDamageHookType.All` = 14, the old
  default); Paper Cuts (`LoseMaxHp` card source null); Personal Hive,
  Rolling Boulder (tokens); Reattach (node interactability calls and the
  `AfterDeath` source parameter); Sandpit (a null argument and the tween
  awaiter type).
* Ported by the remainders lane: Phantom Blades (Retain through
  `TryModifyKeywordsInCombat` 0xafa0e: every owner Shiv in all five piles
  is stamped, `steps::templates::phantom_blades`); Imitation Learning
  (`Hook.ShouldPlay` on the clone before the Decrement, 0x37e414
  IL_008e-IL_00a2, `allies::imitation_after_local_power_inner`); Intercept
  (InterceptPower.AfterRemoved 0x37f524 removes the dead owner's Covered
  from teammates: the local Player's death empties the covered mask,
  `damage` at the actual-death cleanup; the remote Player never dies
  in-engine, so CoveredPower.AfterRemoved 0x378238 has no represented
  reach).
* Equivalent, audited: Lethality (the in-Play adjustment now also needs a
  non-null CardPlay, 0xae294 IL_009b-IL_00a3; every card-sourced powered
  AttackCommand and Damage passes its CardPlay on v0.113.0, audit cited at
  `damage::lethality_multiplier`).
* Ported by the Fool 3b lane: Juggling's clone (count and the
  `cardToClone` latch in `BeforeCardPlayed` 0xade68, clone in
  `<AfterCardPlayed>d__8` 0x37fa5c). The latch is a per-play bit
  (`CardPlayRecord.juggling`, the frame's optional `juggling_clone`), and
  Juggling holds an AfterCardPlayed power-order token sharing its
  AfterSideTurnEnd uid (`play::juggling_after_card_played`).
* AmbergrisPower became ExtraTurnPower; the engine-core lane kept the
  `ambergris` field.
"""

VOCABULARY: dict[str, frozenset[str]] = {}
STEP_KIND_FAMILIES: dict[str, str] = {}
REMOVED: dict[str, frozenset[str]] = {}


def apply(registry):
    return registry

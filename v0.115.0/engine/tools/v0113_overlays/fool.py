"""The Fool: v0.113.0's new character (#4181), re-read on v0.115.0.

v0.115.0 sts2.dll sha256 370a9fc5e3067839d4007b17d976cdb27a4f6ae9f9aa6714471c1ca5db77f76d.
`CARD_FACTS` and `FOOL_POOL` are regenerated from that assembly through
`dll_content.DllFacts` (v0.114.0 dropped Rapid Shot, added Optimism and Twin
Shot, and moved five rarities and four level-0 keyword sets; v0.115.0 gives
Locked In Exhaust, takes it from Optimism, and makes Steady Cadence a Self
Skill with Exhaust, #4726).

`FoolCardPool` adds 121 cards. This module gives every one of them a `CARDS`
row at every upgrade level the harness recorded, so the assembly's card
identities reconcile with the modeled registry:

* The identity columns (type, rarity, target type, level-0 keywords, tags)
  are the assembly's own: `CardModel::.ctor(cost, type, rarity, target,
  show)` at each class's `.ctor` RVA in `CARD_FACTS`, plus its
  `get_CanonicalKeywords` and `get_CanonicalTags`, named through the
  v0.113.0 `CardType` / `CardRarity` / `TargetType` / `CardKeyword` /
  `CardTag` enums exactly as `dll_content.DllFacts._read_card` names them.
  `--source dll` reads the same values itself and fails codegen on any
  disagreement, so the table below is checked, not trusted.
* Every per-level number (cost, keywords, vars) is read from
  `data/canonical_vars.v0.115.0.json`, the headless harness's record of each
  card's `MutableClone` + `UpgradeInternal` per level. A step program names a
  var (`V("Damage")`) and `apply` resolves it per level, so no number is
  transcribed here.
* A card whose `OnPlay` is exactly an existing command (`DamageCmd.Attack`
  ... `Targeting(target)`, `CreatureCmd.GainBlock`, `PlayerCmd.GainEnergy`,
  `CardPileCmd.Draw`) uses the existing step kind; the IL read is cited on its
  `PROGRAMS` entry.
* Every other card has its own step kind `fool_<card>` whose arguments are
  that level's canonical vars, sorted by var name. Its body lives in
  `src/steps/fool_*.rs`; a body that is not ported yet stays the generated
  `StepKindNotModeled` refusal and out of its family's `IMPLEMENTED`, so a
  fight holding the card refuses by name at admission (I5) instead of
  approximating.
"""

import dataclasses
import decimal
import json
import pathlib

CANONICAL_VARS = (pathlib.Path(__file__).resolve().parents[2] / "data"
                  / "canonical_vars.v0.115.0.json")

#: (card id, class, `.ctor` RVA, type, rarity, target type, L0 keywords, tags)
CARD_FACTS = (
    ('ALL_IS_WELL', 'AllIsWell', '0xe7e6c', 'power', 'uncommon', 'Self', (), ()),
    ('AMNESIA', 'Amnesia', '0xe7f18', 'status', 'status', 'None', (), ()),
    ('ANGUISH', 'Anguish', '0xe8027', 'attack', 'uncommon', 'AnyEnemy', (), ()),
    ('ARCHERY', 'Archery', '0xe8374', 'power', 'rare', 'Self', (), ()),
    ('ARROW_STAB', 'ArrowStab', '0xe8497', 'attack', 'common', 'AnyEnemy', (), ()),
    ('BLOSSOM_SHOT', 'BlossomShot', '0xe9acf', 'attack', 'uncommon', 'AnyEnemy', (), ('Shoot',)),
    ('BLOT_OUT_THE_SKY', 'BlotOutTheSky', '0xe9baf', 'skill', 'uncommon', 'Self', ('Exhaust',), ()),
    ('BOUNCE', 'Bounce', '0xea35b', 'skill', 'rare', 'Self', (), ()),
    ('BOW_SMACK', 'BowSmack', '0xea53e', 'attack', 'common', 'AnyEnemy', (), ()),
    ('BRACE', 'Brace', '0xea633', 'skill', 'uncommon', 'Self', (), ()),
    ('BRIGHTEN_UP', 'BrightenUp', '0xea937', 'skill', 'rare', 'Self', ('Exhaust',), ()),
    ('CHO_BARBS', 'ChoBarbs', '0xebb90', 'skill', 'common', 'Self', (), ('Cho',)),
    ('CHO_CHORUS', 'ChoChorus', '0xebc89', 'skill', 'rare', 'Self', (), ('Cho',)),
    ('CHO_FIRM', 'ChoFirm', '0xebd5b', 'skill', 'common', 'Self', (), ('Cho',)),
    ('CHO_KI', 'ChoKi', '0xebe23', 'skill', 'uncommon', 'Self', (), ('Cho', 'Ki')),
    ('CHO_LIMBS', 'ChoLimbs', '0xebf0f', 'skill', 'uncommon', 'Self', (), ('Cho',)),
    ('CHO_READY', 'ChoReady', '0xec04b', 'skill', 'common', 'Self', (), ('Cho',)),
    ('CODA', 'Coda', '0xec5f5', 'attack', 'rare', 'AnyEnemy', (), ()),
    ('COMPOST', 'Compost', '0xecbd7', 'power', 'uncommon', 'Self', (), ()),
    ('COVERING_FIRE', 'CoveringFire', '0xed498', 'power', 'rare', 'Self', (), ()),
    ('DEATH', 'Death', '0xedf43', 'skill', 'token', 'AnyEnemy', ('Exhaust',), ()),
    ('DEEP_STRETCH', 'DeepStretch', '0xee57f', 'skill', 'common', 'Self', (), ()),
    ('DEFEND_FOOL', 'DefendFool', '0xee6cf', 'skill', 'basic', 'Self', (), ('Defend',)),
    ('DINGY_DAGGER', 'DingyDagger', '0xef0d3', 'attack', 'event', 'AnyEnemy', (), ()),
    ('DISLIKE_YOU', 'DislikeYou', '0xef4bb', 'attack', 'uncommon', 'AnyEnemy', (), ()),
    ('DIVINE_SHOT', 'DivineShot', '0xef6e9', 'attack', 'ancient', 'AnyEnemy', ('Retain',), ('Shoot',)),
    ('ECSTASY', 'Ecstasy', '0xf0133', 'power', 'rare', 'Self', (), ()),
    ('ENCORE', 'Encore', '0xf0245', 'skill', 'rare', 'Self', (), ()),
    ('ENNUI', 'Ennui', '0xf0550', 'power', 'rare', 'Self', (), ()),
    ('ENRAPTURE', 'Enrapture', '0xf05e3', 'skill', 'uncommon', 'AnyAlly', (), ()),
    ('ENSEMBLE', 'Ensemble', '0xf06e3', 'skill', 'rare', 'Self', ('Exhaust',), ()),
    ('EPIC_RETRIEVAL', 'EpicRetrieval', '0xf0963', 'attack', 'uncommon', 'AnyEnemy', (), ()),
    ('EXPLOSIVE_ARROWS', 'ExplosiveArrows', '0xf0f96', 'power', 'uncommon', 'Self', (), ()),
    ('FLORESCENCE', 'Florescence', '0xf245b', 'skill', 'rare', 'Self', (), ()),
    ('FOOLISH_SHOT', 'FoolishShot', '0xf25e1', 'attack', 'basic', 'AnyEnemy', (), ('Shoot',)),
    ('GOD_BYRD', 'GodByrd', '0xf35f2', 'skill', 'event', 'None', (), ()),
    ('GROWTH', 'Growth', '0xf3a90', 'skill', 'uncommon', 'Self', (), ()),
    ('HARMONIC_SHIELD', 'HarmonicShield', '0xf40b7', 'skill', 'uncommon', 'Self', (), ()),
    ('HEAVY_SHOT', 'HeavyShot', '0xf45cb', 'attack', 'uncommon', 'AnyEnemy', (), ('Shoot',)),
    ('HIDDEN_ROOTS', 'HiddenRoots', '0xf4d7f', 'power', 'uncommon', 'Self', (), ()),
    ('HOBBLING_SHOT', 'HobblingShot', '0xf4f2c', 'attack', 'uncommon', 'AnyEnemy', (), ('Shoot',)),
    ('HONING', 'Honing', '0xf50f2', 'power', 'rare', 'Self', (), ()),
    ('JEST', 'Jest', '0xf5f57', 'skill', 'common', 'Self', (), ()),
    ('JOY', 'Joy', '0xf5fff', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('JUDGEMENT', 'Judgement', '0xf6096', 'skill', 'token', 'AnyEnemy', ('Exhaust',), ()),
    ('JUSTICE', 'Justice', '0xf622c', 'attack', 'token', 'AnyEnemy', ('Exhaust',), ()),
    ('KI_CHANT', 'KiChant', '0xf62c3', 'skill', 'common', 'Self', (), ('Ki',)),
    ('KI_HOP', 'KiHop', '0xf6366', 'attack', 'common', 'AnyEnemy', (), ('Ki',)),
    ('KI_REST', 'KiRest', '0xf66a0', 'skill', 'uncommon', 'Self', (), ('Ki',)),
    ('KI_VERSE', 'KiVerse', '0xf679a', 'skill', 'rare', 'Self', (), ('Ki',)),
    ('KI_WHIP', 'KiWhip', '0xf685b', 'attack', 'common', 'AnyEnemy', (), ()),
    ('LOCKED_IN', 'LockedIn', '0xf71af', 'skill', 'uncommon', 'Self', ('Exhaust',), ()),
    ('LOST_LUTE', 'LostLute', '0xf72a3', 'power', 'ancient', 'Self', (), ()),
    ('LULLABY', 'Lullaby', '0xf7355', 'power', 'rare', 'Self', (), ()),
    ('MELODIC_SHOT', 'MelodicShot', '0xf8169', 'attack', 'rare', 'AnyEnemy', (), ('Shoot',)),
    ('MIGHTY_SHIELD', 'MightyShield', '0xf8686', 'skill', 'event', 'Self', (), ()),
    ('MIGHTY_WEAPON', 'MightyWeapon', '0xf872f', 'attack', 'event', 'AllEnemies', (), ()),
    ('MOTIF', 'Motif', '0xf9094', 'power', 'rare', 'Self', (), ()),
    ('MOURNING_BLOW', 'MourningBlow', '0xf9145', 'attack', 'common', 'AnyEnemy', (), ()),
    ('MYTHIC_FORM', 'MythicForm', '0xf942e', 'power', 'rare', 'Self', ('Ethereal',), ()),
    ('MY_SHINIES', 'MyShinies', '0xf9335', 'attack', 'rare', 'AnyEnemy', (), ()),
    ('NAIL', 'Nail', '0xf94ac', 'attack', 'rare', 'AnyEnemy', (), ()),
    ('NOCK', 'Nock', '0xf9af1', 'skill', 'common', 'Self', (), ()),
    ('OPTIMISM', 'Optimism', '0xfa34f', 'skill', 'rare', 'Self', (), ()),
    ('PUNCH_OF_JOY', 'PunchOfJoy', '0xfbe8b', 'attack', 'uncommon', 'AnyEnemy', (), ()),
    ('QUICK_SHOT', 'QuickShot', '0xfc263', 'attack', 'common', 'AnyEnemy', (), ('Shoot',)),
    ('QUIETUS', 'Quietus', '0xfc31f', 'skill', 'rare', 'Self', ('Exhaust',), ()),
    ('QUIVER', 'Quiver', '0xfc3bb', 'power', 'uncommon', 'Self', (), ()),
    ('RAIN_SHOT', 'RainShot', '0xfc660', 'attack', 'common', 'AnyEnemy', (), ('Shoot',)),
    ('RECALL', 'Recall', '0xfcd3b', 'skill', 'common', 'AnyEnemy', ('Exhaust', 'Retain'), ()),
    ('REPEAT_SHOT', 'RepeatShot', '0xfd35e', 'attack', 'rare', 'AnyEnemy', (), ('Shoot',)),
    ('RHYTHM_STRIKE', 'RhythmStrike', '0xfd59d', 'attack', 'uncommon', 'AnyEnemy', (), ('Strike',)),
    ('RUMMAGE', 'Rummage', '0xfdbcc', 'skill', 'uncommon', 'Self', (), ()),
    ('SADNESS', 'Sadness', '0xfddd5', 'status', 'status', 'None', ('Retain', 'Unplayable'), ()),
    ('SELF_DEPRECATE', 'SelfDeprecate', '0xfe55b', 'skill', 'rare', 'AllAllies', (), ()),
    ('SERRATED_ARROWS', 'SerratedArrows', '0xfe758', 'power', 'uncommon', 'Self', (), ()),
    ('SHOW_OFF', 'ShowOff', '0xff140', 'skill', 'rare', 'Self', ('Exhaust',), ()),
    ('SIMPLETON', 'Simpleton', '0xff625', 'power', 'rare', 'Self', (), ()),
    ('SKY_SHOT', 'SkyShot', '0xff7ba', 'attack', 'rare', 'AnyEnemy', ('Exhaust', 'Innate'), ('Shoot',)),
    ('SONG_PATH', 'SongPath', '0xffdcf', 'power', 'uncommon', 'Self', (), ()),
    ('SORROWFUL_STRIKE', 'SorrowfulStrike', '0xffe9b', 'attack', 'common', 'AnyEnemy', (), ('Strike',)),
    ('STEADY_CADENCE', 'SteadyCadence', '0x1011e3', 'skill', 'uncommon', 'Self', ('Exhaust',), ()),
    ('STRENGTH', 'Strength', '0x1017a5', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('STRIKE_FOOL', 'StrikeFool', '0x1018f3', 'attack', 'basic', 'AnyEnemy', (), ('Strike',)),
    ('TEMPERANCE', 'Temperance', '0x102947', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_CHARIOT', 'TheChariot', '0x102df5', 'attack', 'token', 'AllEnemies', ('Exhaust',), ()),
    ('THE_DEVIL', 'TheDevil', '0x102e8b', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_EMPEROR', 'TheEmperor', '0x102efe', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_EMPRESS', 'TheEmpress', '0x102f7a', 'skill', 'token', 'AnyEnemy', ('Exhaust',), ()),
    ('THE_FOOL', 'TheFool', '0x103053', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_HANGED_MAN', 'TheHangedMan', '0x10316c', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_HERMIT', 'TheHermit', '0x103200', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_HIEROPHANT', 'TheHierophant', '0x10328e', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_HIGH_PRIESTESS', 'TheHighPriestess', '0x10330a', 'skill', 'token', 'Self', ('Exhaust', 'Retain'), ()),
    ('THE_LOVERS', 'TheLovers', '0x103447', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_MAGICIAN', 'TheMagician', '0x1034c2', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_MOON', 'TheMoon', '0x10355a', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_SHOT', 'TheShot', '0x10376d', 'attack', 'token', 'AnyEnemy', ('Exhaust',), ('Shoot',)),
    ('THE_STAR', 'TheStar', '0x1038b0', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_SUN', 'TheSun', '0x10395b', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('THE_TOWER', 'TheTower', '0x103a1f', 'attack', 'token', 'AnyEnemy', ('Exhaust',), ()),
    ('THE_WORLD', 'TheWorld', '0x103afe', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('TIMBER', 'Timber', '0x103f4b', 'attack', 'uncommon', 'AnyEnemy', (), ()),
    ('TRICK_SHOT', 'TrickShot', '0x1044de', 'attack', 'uncommon', 'AnyEnemy', (), ('Shoot',)),
    ('TUNE', 'Tune', '0x10465b', 'power', 'uncommon', 'Self', (), ()),
    ('TWIN_SHOT', 'TwinShot', '0x104811', 'attack', 'common', 'AnyEnemy', (), ('Shoot',)),
    ('UPROOT', 'Uproot', '0x105103', 'skill', 'uncommon', 'AnyEnemy', (), ()),
    ('VIOLENT_CHORD', 'ViolentChord', '0x1053ae', 'power', 'uncommon', 'Self', (), ()),
    ('VITRIOL', 'Vitriol', '0x105448', 'skill', 'uncommon', 'AnyEnemy', (), ()),
    ('WAH_BLAST', 'WahBlast', '0x1057a4', 'attack', 'uncommon', 'AllEnemies', (), ('Wah',)),
    ('WAH_CHO', 'WahCho', '0x105897', 'attack', 'uncommon', 'AnyEnemy', (), ('Cho', 'Wah')),
    ('WAH_CHO_KI', 'WahChoKi', '0x10598d', 'attack', 'rare', 'AnyEnemy', (), ('Cho', 'Ki', 'Wah')),
    ('WAH_HAMMER', 'WahHammer', '0x105ac2', 'attack', 'common', 'AnyEnemy', (), ('Wah',)),
    ('WAH_KI', 'WahKi', '0x105be3', 'attack', 'uncommon', 'AnyEnemy', (), ('Ki', 'Wah')),
    ('WAH_SWEEP', 'WahSweep', '0x105cba', 'attack', 'common', 'AllEnemies', (), ('Wah',)),
    ('WAH_SYMPHONY', 'WahSymphony', '0x105d6b', 'attack', 'rare', 'AllEnemies', (), ('Wah',)),
    ('WAH_TOUCH', 'WahTouch', '0x105e87', 'attack', 'common', 'AnyEnemy', (), ('Wah',)),
    ('WHEEL_OF_FORTUNE', 'WheelOfFortune', '0x106043', 'skill', 'token', 'Self', ('Exhaust',), ()),
    ('WHISTLING_ARROWS', 'WhistlingArrows', '0x106204', 'skill', 'uncommon', 'Self', (), ()),
    ('WREST', 'Wrest', '0x106773', 'skill', 'uncommon', 'AnyEnemy', (), ()),
    ('YAH', 'Yah', '0x106931', 'power', 'rare', 'Self', (), ()),
    ('YOGA', 'Yoga', '0x1069b1', 'skill', 'uncommon', 'AllAllies', (), ()),
)


class V:
    """A step argument named by its canonical var; resolved per level."""

    __slots__ = ("name",)

    def __init__(self, name):
        self.name = name

    def __repr__(self):
        return f"V({self.name!r})"


#: Step programs for the cards whose `OnPlay` is exactly an existing command.
#: Every card absent here runs its own `fool_<card>` kind (see the module
#: docstring).
PROGRAMS = {
    # StrikeFool.<OnPlay>d__5::MoveNext RVA 0x410578: IL_0045 DamageCmd.Attack
    # (Damage.BaseValue) -> FromCard IL_0051 -> Targeting(cardPlay.Target)
    # IL_0061 -> Execute IL_0078; one hit, nothing else. OnUpgrade RVA
    # 0xfe9db: Damage +3.
    "STRIKE_FOOL": (("attack", V("Damage"), 1),),
    # DefendFool.<OnPlay>d__7::MoveNext RVA 0x3e16fc: IL_003a
    # CreatureCmd.GainBlock(owner creature, Block var, cardPlay, false).
    # OnUpgrade RVA 0xeb617: Block +3.
    "DEFEND_FOOL": (("block", V("Block")),),
    # Justice.<OnPlay>d__5::MoveNext RVA 0x3f4ab4: IL_0045 DamageCmd.Attack
    # -> FromCard IL_0051 -> Targeting(cardPlay.Target) IL_0061 -> Execute
    # IL_0078. OnUpgrade RVA 0xf3293: Damage +5.
    "JUSTICE": (("attack", V("Damage"), 1),),
    # TheChariot.<OnPlay>d__5::MoveNext RVA 0x41352c: IL_002d
    # DamageCmd.Attack -> FromCard IL_0039 -> TargetingAllOpponents
    # (CombatState) IL_0044 -> Execute IL_005f. OnUpgrade RVA 0xffefb:
    # Damage +5.
    "THE_CHARIOT": (("attack_all", V("Damage"), 1),),
    # Temperance.<OnPlay>d__7::MoveNext RVA 0x412c38: IL_003a
    # CreatureCmd.GainBlock(owner creature, Block var, cardPlay, false).
    # OnUpgrade RVA 0xffa47: Block +5.
    "TEMPERANCE": (("block", V("Block")),),
    # TheEmperor.<OnPlay>d__7::MoveNext RVA 0x413828: IL_0038
    # PlayerCmd.GainEnergy(Energy.IntValue, owner). OnUpgrade RVA 0xffffb:
    # Energy +2.
    "THE_EMPEROR": (("energy", V("Energy")),),
    # TheHighPriestess.<OnPlay>d__5::MoveNext RVA 0x414480: IL_003a
    # CardPileCmd.Draw(choiceContext, Cards.BaseValue, owner). OnUpgrade
    # RVA 0x10041f: Cards +1.
    "THE_HIGH_PRIESTESS": (("draw", V("Cards")),),
    # DingyDagger.<OnPlay>d__14::MoveNext RVA 0x3e2bf0: IL_0045
    # DamageCmd.Attack -> FromCard IL_0051 -> Targeting(cardPlay.Target)
    # IL_0061 -> Execute IL_0078. get_MaxUpgradeLevel RVA 0xec161 returns
    # 999999999 and OnUpgrade RVA 0xec1cf raises Damage by 3 +
    # CurrentUpgradeLevel (IL_000c-IL_0013), so every level is an ordinary
    # attack of that level's Damage; the rows cover the ten levels the
    # harness recorded (7, 11, 16, ... 79). A deeper dagger has no row and is
    # refused at admission rather than extrapolated.
    "DINGY_DAGGER": (("attack", V("Damage"), 1),),
    # Joy.<OnPlay>d__7::MoveNext RVA 0x3f44b4: PlayerCmd.GainEnergy
    # (Energy.IntValue) IL_003f, then CardPileCmd.Draw(Cards.BaseValue)
    # IL_00b6. OnUpgrade: Energy +1.
    "JOY": (("energy", V("Energy")), ("draw", V("Cards"))),
    # TheEmpress.<OnPlay>d__8::MoveNext RVA 0x413904: a cosmetic Cast
    # TriggerAnim (IL_004c-IL_0061), then amount = Power.IntValue
    # (IL_00bd-IL_00d1), Apply<WeakPower>(target, amount, owner, card)
    # IL_00ff, then Apply<VulnerablePower>(target, amount, ...) IL_0183.
    "THE_EMPRESS": (("weak", V("Power")), ("vulnerable", V("Power"))),
    # TheStar.<OnPlay>d__7::MoveNext RVA 0x415344: a cosmetic Cast
    # TriggerAnim, then Apply<EnergyNextTurnPower>(owner, Energy.IntValue)
    # IL_00d9, then Apply<DrawCardsNextTurnPower>(owner, Cards.BaseValue)
    # IL_0162.
    "THE_STAR": (("energy_next_turn", V("Energy")),
                 ("fool_draw_cards_next_turn", V("Cards"))),
    # Strength.<OnPlay>d__7::MoveNext RVA 0x4102d4: a cosmetic PowerUp
    # TriggerAnim, then Apply<StrengthPower>(owner, StrengthPower.BaseValue,
    # owner, card) IL_00d1. Its own kind: the shared `strength` body
    # allowlists its sources by identity.
    "STRENGTH": (("fool_strength", V("StrengthPower")),),
    # Death.<OnPlay>d__7::MoveNext RVA 0x3e06a4: a cosmetic Cast
    # TriggerAnim, then Apply<DoomPower>(target, Doom.BaseValue, owner,
    # card) IL_00e1. Its own kind: the `doom` body allowlists Scourge.
    "DEATH": (("fool_death", V("DoomPower")),),
    # The melody attacks below open with MelodyCmd.PlayMelodyVfx per tag
    # (`<PlayMelodyVfx>d__7` RVA 0x448b04: NWahVfx/NChoVfx/NKiVfx and a
    # scaled wait, presentation only); their tags reach the play history
    # through the row. Everything after the vfx:
    # WahTouch.<OnPlay>d__9::MoveNext RVA 0x41b088: Attack(Damage) FromCard
    # Targeting(target) Execute IL_00ee, then Apply<VulnerablePower>(target,
    # Vulnerable.BaseValue, owner, card) IL_0177.
    "WAH_TOUCH": (("attack", V("Damage"), 1),
                  ("vulnerable", V("VulnerablePower"))),
    # WahSweep.<OnPlay>d__7::MoveNext RVA 0x41ad14: Attack(Damage) FromCard
    # TargetingAllOpponents Execute IL_00c8.
    "WAH_SWEEP": (("attack_all", V("Damage"), 1),),
    # WahCho.<OnPlay>d__9::MoveNext RVA 0x41a22c: CreatureCmd.GainBlock(Block,
    # cardPlay) IL_012e, then Attack(Damage) FromCard Targeting(target)
    # Execute IL_01cf.
    "WAH_CHO": (("block", V("Block")), ("attack", V("Damage"), 1)),
    # v0.114.0 WahChoKi.<OnPlay>d__9::MoveNext RVA 0x41e5c8: the Wah / Cho /
    # Ki PlayMelodyVfx (IL_004e-IL_0124, presentation), then Attack(Damage)
    # FromCard Targeting(target) Execute IL_0183-IL_01c5, then
    # CreatureCmd.GainBlock(owner creature, Block, cardPlay, false)
    # IL_0224-IL_0240, then CardPileCmd.Draw(Cards) IL_02a5-IL_02bb. v0.113.1
    # (0x41a4b4) gained the Block before the attack.
    "WAH_CHO_KI": (("attack", V("Damage"), 1), ("block", V("Block")),
                   ("draw", V("Cards"))),
    # v0.114.0 WahKi/<OnPlay>d__7::MoveNext RVA 0x41eaec: the Wah / Ki
    # PlayMelodyVfx (presentation), then Attack(Damage) Targeting(target)
    # WithHitCount(HitCount.IntValue) FromCard Execute IL_011c-IL_0173, then
    # FromCombatPile(prefs SelectionScreenPrompt 1, Discard (3), owner, no
    # filter) IL_01d1-IL_01f8 and, for a pick, `CardPileCmd.Add(card, Draw
    # (1), Top (2), null, false)` IL_0266-IL_026c: v0.113.1 Recall's select
    # (0x405c50 IL_00f6-IL_018e), offset for offset. The v0.113.1
    # EnergyNextTurn / DrawCardsNextTurn applications and their vars are gone.
    "WAH_KI": (("attack", V("Damage"), V("HitCount")),
               ("select", "discard", 1, 1, None, ("move", "draw", "top"))),
    # KiWhip.<OnPlay>d__9::MoveNext RVA 0x3f5a60: Attack(Damage) FromCard
    # Targeting(target) Execute IL_00ea, then Apply<EnergyNextTurnPower>
    # (owner, Energy.BaseValue) IL_0173. KiWhip::get_Tags (RVA 0xf3862)
    # returns {Ki} although it declares no CanonicalTags: melody tracking
    # must read that override, not the row's tags.
    "KI_WHIP": (("attack", V("Damage"), 1),
                ("energy_next_turn", V("Energy"))),
    # fool3b select. The generic `select` step is
    # `("select", pile, min, max, filter, effect)`; every one below is
    # `CardSelectorPrefs(prompt, 1)` (MinSelect = MaxSelect = 1).
    # The "shoot" filter is `<>c::<OnPlay>b__N_0`: `card.Tags.Contains(9)`
    # (`CardTag` field 9 is Shoot), `engine::selection::FilterMode::Shoot`.
    #
    # v0.114.0 ArrowStab drops its v0.113.1 Discard select and its Shoot
    # filter: it attacks, then gains Aim, its own `fool_arrow_stab` kind
    # (`steps::fool_common`).
    # v0.115.0 LockedIn.<OnPlay>d__3::MoveNext RVA 0x4093c4 (body unchanged
    # but for the state-machine ordinal): FromCombatPile(prefs 1 IL_002f,
    # Draw (1), Shoot filter `<>c::<OnPlay>b__3_0` 0x4093b2) IL_006d, then
    # `CardPileCmd.Add(card, Hand (2), Bottom (1))` IL_00dd-IL_00e1.
    # v0.115.0 `.ctor` 0xf71af IL_0002 cost 0 (was 1); new
    # `get_CanonicalKeywords` 0xf71bc {Exhaust}; OnUpgrade 0xf720f
    # RemoveKeyword(Exhaust) (was cost -1). The cost and keywords are the
    # identity row's.
    "LOCKED_IN": (("select", "draw", 1, 1, "shoot",
                   ("move", "hand", "bottom")),),
    # v0.114.0 Recall/<OnPlay>d__7::MoveNext RVA 0x4096bc: only the dislodge
    # loop (the `fool_recall` body); v0.113.1's Discard -> Draw top select
    # after it is gone. OnUpgrade 0xfa87b: RemoveKeyword(Exhaust).
    "RECALL": (("fool_recall",),),
    # v0.114.0 Florescence/<OnPlay>d__3::MoveNext RVA 0x3ee6c0:
    # CardSelectorPrefs(TransformSelectionPrompt, 1) IL_0026-IL_002c,
    # CardSelectCmd.FromHand(choiceContext, owner, prefs, null, this) IL_0040,
    # FirstOrDefault IL_00a3 (null ends the body, IL_00ac), then
    # CombatState.CreateCard<TheShot>(owner) IL_00bd, CardCmd.Upgrade(shot)
    # when IsUpgraded IL_00c5-IL_00cf, and CardCmd.Transform(selected, shot)
    # IL_00d9: Begone's body (v0.114.0 0x3d7ae0) with TheShot for
    # MinionStrike, `engine::selection`'s `Operation::RegentHandTransform`.
    "FLORESCENCE": (("select", "hand", 1, 1, None,
                     ("fixed_transform", "florescence")),),
    # TheHermit.<OnPlay>d__7::MoveNext RVA 0x414008: FromHandForDiscard(prefs
    # DiscardSelectionPrompt 1) IL_0049; per selected card a Curse
    # (`get_Type == 5`, IL_00d5-IL_00db) is `CardCmd.Exhaust` IL_00e7, any
    # other `CardCmd.Discard` IL_014f; then `CardPileCmd.Draw(Cards)` IL_01fa.
    # The effect word is `engine::selection`'s `Operation::HermitDiscard`.
    "THE_HERMIT": (("select", "hand", 1, 1, None, "hermit_discard"),
                   ("draw", V("Cards"))),
    # KiChant.<OnPlay>d__7::MoveNext RVA 0x3f4bfc (Fool 5a, #4181): `count =
    # Cards.IntValue` (IL_00af-IL_00be); the conditional pre-shuffle and the
    # reverse Draw/Top re-add (IL_00db-IL_024b) are the `fool_ki_chant` body;
    # then `topCards = Draw.Cards.Take(count).ToList()` (IL_02b2-IL_02d1),
    # FromCombatPile(Draw (1), prefs 1, `topCards.Contains`) IL_02e9-IL_031d,
    # each pick `CardPileCmd.Add(card, Hand (2), Bottom (1))` IL_03ae-IL_03b4,
    # and `CardCmd.Discard(topCards.Except(picked).Where(Pile == Draw))`
    # IL_0444-IL_0470: `engine::selection`'s `Operation::KiChant`.
    "KI_CHANT": (("fool_ki_chant", V("Cards")),
                 ("select", "draw", 1, 1, None,
                  ("ki_chant_top", V("Cards")))),
}

# DeepStretch.<OnPlay>d__5::MoveNext RVA 0x3e1498: Apply<StretchPower>
# (owner, StretchPower, owner, card) IL_0057 (the card's own kind), then
# CardPileCmd.Draw(Cards.BaseValue, owner) IL_00cf.
PROGRAMS["DEEP_STRETCH"] = (("fool_deep_stretch", V("StretchPower")),
                            ("draw", V("Cards")))

# MythicForm.<OnPlay>d__5::MoveNext RVA 0x3fc64c: a cosmetic PowerUp
# TriggerAnim, then `PowerCmd.Apply<MythicFormPower>(owner, Decimal.One,
# owner, card)` IL_009e-IL_00c1 (the card has no CanonicalVars, so the
# amount is the literal 1), then `if (IsUpgraded && power != null)
# power.IncrementUpgraded()` IL_0120-IL_012c (Fool 4c,
# `steps::fool_rare::fool_mythic_form`).
PROGRAMS["MYTHIC_FORM"] = (("fool_mythic_form", 1),)

#: Fool step kinds shared by several cards, with their family module.
HELPER_KINDS = {
    # Apply<DrawCardsNextTurnPower>(owner, n): The Star (v0.114.0 Wah Ki no
    # longer applies it).
    "fool_draw_cards_next_turn": "fool_shared",
}

#: Family module (`src/steps/<family>.rs`) of each card's own step kind.
FAMILY_BY_RARITY = {
    "basic": "fool_special",
    "common": "fool_common",
    "uncommon": "fool_uncommon",
    "rare": "fool_rare",
    "token": "fool_token",
    "event": "fool_special",
    "ancient": "fool_special",
    "status": "fool_special",
}

#: Cards whose `get_GainsBlock` override returns the constant true
#: (`ldc.i4.1; ret`), Nimble's `CanEnchant` predicate (see `engine::play` on
#: Nimble): ChoBarbs 0xe8a51, ChoChorus 0xe8b4a, ChoFirm 0xe8c19, ChoKi
#: 0xe8cb8, ChoLimbs 0xe8da4, ChoReady 0xe8ee0, DefendFool 0xeb5a4,
#: HarmonicShield 0xf10a4, Jest 0xf2f4d, MightyShield 0xf5677, Temperance
#: 0xff9dc, WahCho 0x102910, WahChoKi 0x102a06, WhistlingArrows 0x10329e.
#: v0.114.0 adds Growth (`get_GainsBlock` 0xf14a1, `ldc.i4.1; ret`).
NIMBLE_ELIGIBLE = frozenset({
    "CHO_BARBS", "CHO_CHORUS", "CHO_FIRM", "CHO_KI", "CHO_LIMBS",
    "CHO_READY", "DEFEND_FOOL", "GROWTH", "HARMONIC_SHIELD", "JEST",
    "MIGHTY_SHIELD", "TEMPERANCE", "WAH_CHO", "WAH_CHO_KI",
    "WHISTLING_ARROWS",
})

#: Cards whose `OnPlay` opens a `CardSelectCmd` selection: KiChant,
#: LockedIn, WahKi (`FromCombatPile`), Florescence (`FromHand`) and TheHermit
#: (`FromHandForDiscard`). v0.114.0 drops the ArrowStab and Recall selects.
SELECTS = frozenset({
    "FLORESCENCE", "KI_CHANT", "LOCKED_IN", "THE_HERMIT", "WAH_KI",
})

_KEYWORD_COLUMNS = frozenset({"Exhaust", "Ethereal", "Innate", "Retain",
                              "Sly", "Unplayable"})


def own_step_kind(card_id):
    """The card's own step kind: `fool_<card id, lower case>`."""
    return f"fool_{card_id.lower()}"


def _facts(card_id):
    for row in CARD_FACTS:
        if row[0] == card_id:
            return row
    raise KeyError(card_id)


def _levels():
    payload = json.loads(CANONICAL_VARS.read_text())["cards"]
    return {card_id: payload[f"CARD.{card_id}"]["levels"]
            for card_id, *_ in CARD_FACTS}


def _int_var(card_id, level, name, value):
    number = decimal.Decimal(value)
    if number != number.to_integral_value():
        raise SystemExit(f"fool overlay: {card_id}+{level} var {name} = "
                         f"{value} is not an integer")
    return int(number)


def _resolve(card_id, level, levels, arg):
    if isinstance(arg, tuple):
        return tuple(_resolve(card_id, level, levels, item) for item in arg)
    if not isinstance(arg, V):
        return arg
    vars_ = levels[level]["vars"]
    if arg.name not in vars_:
        raise SystemExit(f"fool overlay: {card_id}+{level} has no canonical "
                         f"var {arg.name!r}")
    return _int_var(card_id, level, arg.name, vars_[arg.name]["value"])


def _program(card_id, level, levels):
    if card_id in PROGRAMS:
        return tuple(
            (step[0],) + tuple(_resolve(card_id, level, levels, arg)
                               for arg in step[1:])
            for step in PROGRAMS[card_id])
    if _facts(card_id)[3] == "status":
        # Sadness (Unplayable) and Amnesia: neither declares OnPlay; Amnesia
        # acts only through OnChosen (<OnChosen>d__7 RVA 0x3d104c).
        return ()
    vars_ = levels[level]["vars"]
    return ((own_step_kind(card_id),) + tuple(
        _int_var(card_id, level, name, vars_[name]["value"])
        for name in sorted(vars_)),)


def _name(card_id, level):
    if level == 0:
        return card_id
    if level == 1:
        return f"{card_id}+"
    return f"{card_id}+{level}"


def _rows(card_cls):
    levels_by_id = _levels()
    rows = {}
    for card_id, _cls, _rva, card_type, _rarity, target, keywords0, tags \
            in CARD_FACTS:
        levels = levels_by_id[card_id]
        for level, record in enumerate(levels):
            keywords = set(record["keywords"])
            if level == 0 and keywords != set(keywords0):
                raise SystemExit(f"fool overlay: {card_id} level-0 keywords "
                                 f"{sorted(keywords0)} != harness "
                                 f"{record['keywords']}")
            if keywords - _KEYWORD_COLUMNS:
                raise SystemExit(f"fool overlay: {card_id}+{level} keywords "
                                 f"{sorted(keywords - _KEYWORD_COLUMNS)} "
                                 "have no row column")
            rows[(card_id, level)] = card_cls(
                name=_name(card_id, level),
                cost=record["cost"],
                steps=_program(card_id, level, levels),
                pool=None,
                star_cost=record["star_cost"],
                star_x=record["star_x"],
                playable=card_type != "status",
                play_condition=None,
                ethereal="Ethereal" in keywords,
                on_draw_energy_loss=0,
                is_power=card_type == "power",
                is_skill=card_type == "skill",
                strike_tag="Strike" in tags,
                tags=frozenset(tags),
                exhausts="Exhaust" in keywords,
                targeted=target in ("AnyEnemy", "AnyAlly"),
                target_type=target,
                heal=0,
                turn_end_dmg=0,
                turn_end_hp_loss=0,
                turn_end_weak=0,
                turn_end_frail=0,
                turn_end_hp_loss_hand=False,
                is_status_curse=False,
                selects=card_id in SELECTS,
                innate="Innate" in keywords,
                x_cost=record["x_cost"],
                retain="Retain" in keywords,
                sly="Sly" in keywords,
            )
    return rows


def _own_step_kinds():
    levels_by_id = _levels()
    kinds = {}
    for card_id, _cls, _rva, _type, rarity, *_ in CARD_FACTS:
        levels = levels_by_id[card_id]
        for level in range(len(levels)):
            for step in _program(card_id, level, levels):
                if step[0] in HELPER_KINDS:
                    kinds[step[0]] = HELPER_KINDS[step[0]]
                elif step[0].startswith("fool_"):
                    kinds[step[0]] = FAMILY_BY_RARITY[rarity]
    return kinds


CARD_IDS = frozenset(row[0] for row in CARD_FACTS)

#: `FoolCardPool.GenerateAllCards` (RVA 0x10596c) in its array order, each
#: card with the epoch `FoolCardPool.FilterThroughEpochs` (RVA 0x105cac)
#: gates it behind (None: always unlocked), as `dll_content.DllFacts.
#: character_card_pools` reads both. 91 cards: the 31 Fool cards the pool
#: never offers (tokens, statuses, event cards) are not in it.
FOOL_POOL = (
    ('ALL_IS_WELL', None), ('ANGUISH', None), ('ARCHERY', None),
    ('ARROW_STAB', 'FOOL2_EPOCH'), ('BLOSSOM_SHOT', 'FOOL2_EPOCH'),
    ('BLOT_OUT_THE_SKY', None), ('BOUNCE', None), ('BOW_SMACK', None),
    ('BRACE', None), ('BRIGHTEN_UP', None), ('CHO_BARBS', None),
    ('CHO_CHORUS', None), ('CHO_FIRM', None), ('CHO_KI', None),
    ('CHO_LIMBS', 'FOOL5_EPOCH'), ('CHO_READY', None), ('CODA', None),
    ('COMPOST', None), ('COVERING_FIRE', None), ('DEEP_STRETCH', None),
    ('DEFEND_FOOL', None), ('DISLIKE_YOU', None), ('DIVINE_SHOT', None),
    ('ECSTASY', None), ('ENCORE', None), ('ENNUI', 'FOOL7_EPOCH'),
    ('ENRAPTURE', None), ('ENSEMBLE', None), ('EPIC_RETRIEVAL', None),
    ('EXPLOSIVE_ARROWS', None), ('FLORESCENCE', None),
    ('GROWTH', 'FOOL7_EPOCH'), ('HARMONIC_SHIELD', None), ('HEAVY_SHOT', None),
    ('HIDDEN_ROOTS', None), ('HOBBLING_SHOT', None), ('HONING', 'FOOL2_EPOCH'),
    ('JEST', None), ('KI_CHANT', None), ('KI_HOP', None), ('KI_REST', None),
    ('KI_VERSE', 'FOOL5_EPOCH'), ('KI_WHIP', None), ('LOCKED_IN', None),
    ('FOOLISH_SHOT', None), ('LOST_LUTE', None), ('LULLABY', None),
    ('MELODIC_SHOT', None), ('MOTIF', None), ('MOURNING_BLOW', None),
    ('MYTHIC_FORM', None), ('NAIL', None), ('NOCK', None), ('OPTIMISM', None),
    ('PUNCH_OF_JOY', None), ('QUICK_SHOT', None), ('QUIETUS', None),
    ('QUIVER', None), ('RAIN_SHOT', None), ('TWIN_SHOT', None),
    ('RECALL', None), ('REPEAT_SHOT', None), ('RHYTHM_STRIKE', None),
    ('RUMMAGE', None), ('SELF_DEPRECATE', None), ('SERRATED_ARROWS', None),
    ('SHOW_OFF', None), ('SIMPLETON', None), ('SKY_SHOT', None),
    ('SONG_PATH', None), ('SORROWFUL_STRIKE', 'FOOL7_EPOCH'),
    ('STEADY_CADENCE', None), ('STRIKE_FOOL', None), ('TIMBER', None),
    ('TRICK_SHOT', None), ('TUNE', None), ('UPROOT', None),
    ('VIOLENT_CHORD', None), ('VITRIOL', None), ('WAH_BLAST', None),
    ('WAH_CHO', None), ('WAH_CHO_KI', None), ('WAH_HAMMER', None),
    ('WAH_KI', None), ('WAH_SYMPHONY', None), ('WAH_SWEEP', None),
    ('WAH_TOUCH', 'FOOL5_EPOCH'), ('WHISTLING_ARROWS', None), ('WREST', None),
    ('YAH', None), ('YOGA', None),
)

#: `CharacterModel.UnlockEpochs` of the Fool, in order (the reader behind
#: `dll_content.DllFacts.character_unlock_epochs`).
FOOL_UNLOCK_EPOCHS = ("FOOL1_EPOCH", "FOOL2_EPOCH", "FOOL3_EPOCH",
                      "FOOL4_EPOCH", "FOOL5_EPOCH", "FOOL6_EPOCH",
                      "FOOL7_EPOCH")

#: `get_MultiplayerConstraint` overrides returning the constant 1
#: (`MultiplayerOnly`), v0.114.0 RVAs: Compost 0xea52c, CoveringFire 0xeae21,
#: Enrapture 0xedfa4, Ensemble 0xee0a4, SelfDeprecate 0xfbff8, Yoga
#: 0x1044af. Every other Fool card inherits `CardModel`'s `None`.
MULTIPLAYER_ONLY = frozenset({"COMPOST", "COVERING_FIRE", "ENRAPTURE",
                              "ENSEMBLE", "SELF_DEPRECATE", "YOGA"})

#: Amnesia (fool3b genpow, #4181) stays unadmitted (it is in no inert
#: admission row): its only body is `<OnChosen>d__7` (RVA 0x3d104c),
#: `Apply<AmnesiaPower>(owner, AmnesiaPower.IntValue)` (IL_001d-IL_0054), and
#: `AmnesiaPower` (an `AfterPlayerTurnStart` LoseEnergy, 0x374d18; a
#: `ModifyHandDraw` subtraction clamped at 0, 0xa81df; an `AfterSideTurnEnd`
#: removal, 0x374e04) and the `OnChosen` call site are not modeled.
#: fool3b ecstasy: a scan of every v0.113.0 `MoveNext` body finds one
#: `Amnesia` reference outside its own type,
#: `KnowledgeDemonDominion/<BeforeHandDraw>d__2` (RVA 0x3ceffc): on
#: `TurnNumber > 1` and a living player it builds `[CreateCard<Sloth>,
#: CreateCard<Amnesia>]` (IL_004f-IL_0088), offers them through
#: `CardSelectCmd.FromChooseACardScreen` (IL_009c) and calls the pick's
#: `KnowledgeDemon.IChoosable.OnChosen` (IL_0102-IL_0107). That is a
#: `DominionModel` hook, which no engine entry carries, and Knowledge Demon's
#: own choice table (`.cctor` 0xc2dc4) offers only Disintegration, Mind Rot,
#: Sloth and Waste Away. So no admitted fight reaches Amnesia; it stays
#: refused by name.
#: `get_CanBeGeneratedInCombat` overrides returning the constant 0 on
#: v0.114.0: Amnesia 0xe582c, Sadness 0xfb886. v0.114.0 deletes MythicForm's
#: override (v0.113.x 0xf6434), so Mythic Form is generated in combat again
#: (the live pool census agrees).
NOT_GENERATED_IN_COMBAT = frozenset({"AMNESIA", "SADNESS"})

#: `FoolPotionPool.GenerateAllPotions` (RVA 0xb8b08) is
#: `Fool4Epoch.get_Potions` (RVA 0x106bc): PrecisionPotion (IL_002c),
#: BottledSong (IL_003e), CrystallineEuphoria (IL_0050). The ids join the
#: registry so the assembly's potion identities reconcile; their bodies are
#: `engine::potions` (all three are in `SUPPORTED`).
#: `Fool4Epoch::get_Potions` (RVA `0x106bc`) in native order: `Potion<T>` at
#: IL_002c, IL_003e, IL_0050.
FOOL_POTION_POOL = ("PRECISION_POTION", "BOTTLED_SONG", "CRYSTALLINE_EUPHORIA")
POTION_IDS = frozenset({"PRECISION_POTION", "BOTTLED_SONG",
                        "CRYSTALLINE_EUPHORIA"})

#: Player power state fields the Fool's powers add, in the stripped-lowercase
#: spelling `rust_replay.NATIVE_PLAYER_POWER_FIELDS` derives from the model id
#: (`AIM_POWER` -> `aim`), as #3427 did for `curious`.
#:
#: * `aim`: `AimPower` (`get_Type` `0xa7f3f` Buff 1, `get_StackType`
#:   `0xa7f42` Counter 1). Its damage term is `engine::damage::AimCommand`.
#:
#: * `archery`: `ArcheryPower` (`get_Type` `0xa826a` Buff, `get_StackType`
#:   `0xa826d` Counter). `AfterSideTurnStart` applies Aim (`turn.rs`).
#: * `honing`: `HoningPower` (`0xacf4f` Buff, `0xacf52` Counter); its
#:   `ModifyDamageMultiplicative` (`0xacf58`) is a term of `damage.rs`'s fold.
#: * `serrated_arrows`: `SerratedArrowsPower` (`0xb17ff` Buff, `0xb1802`
#:   Counter); `ModifyDamageMultiplicative` (`0xb1828`), the same fold.
#: * `tune`: `TunePower` (`0xb4d6b` Buff, `0xb4d6e` Counter); its
#:   `AfterSideTurnEnd` (`0x38d7f4`) is the side-end carrier's `Tune` token.
#: * `free_card`: `FreeCardPower` (`0xabdcb` Buff, `0xabdce` Counter): the
#:   any-type sibling of Free Attack / Skill / Power in `engine::play`.
#:
#: * `covering_fire`, `explosive_arrows`, `quietus`, `yah` (fool3b arrows):
#:   `CoveringFirePower` (`0xa9a83` Buff, `0xa9a86` Counter),
#:   `ExplosiveArrowsPower` (`0xab493` Buff, `0xab496` Counter),
#:   `QuietusPower` (`0xb0331` Buff, `0xb0334` Counter), `YahPower`
#:   (`0xb5d26` Buff, `0xb5d29` Counter); their arrow-hook listeners are
#:   `engine::arrow_hooks`.
#: Part 3c's `AfterCardPlayed` powers (each `get_Type` Buff 1,
#: `get_StackType` Counter 1; the carrier is `engine::play::
#: apply_fool_after_card_played`):
#:
#: * `cho_barbs`: `ChoBarbsPower`, a `TemporaryThornsPower` (`0xb449b` Buff,
#:   `0xb449e` Counter); its side-end expiry is a side-end token.
#: * `conductors_baton`: `ConductorsBatonPower` (`0xa937f` Buff, `0xa9382`
#:   StackType 2), applied by the Conductor's Baton relic; an incoming-attack
#:   factor in `engine::damage` and an `AfterSideTurnStart` removal token.
#: * `hidden_roots`: `HiddenRootsPower` (`0xace4f`, `0xace52`); an
#:   `AfterSideTurnStart` token.
#: * `lost_lute`: `LostLutePower` (`0xae48b`, `0xae48e`).
#: * `lullaby`: `LullabyPower` (`0xae5c9`, `0xae5cc`); its
#:   `_proccdThisTurn` rides on the melody set (`engine::melody`).
#: * `motif`: `MotifPower` (`0xaeb89`, `0xaeb8c`).
#: * `song_path`: `SongPathPower` (`0xb278d`, `0xb2790`).
#: * `stretch`: `StretchPower` (`0xb2f0f`, `0xb2f12`); its private data is
#:   `engine::stretch`.
#: * `violent_chord`: `ViolentChordPower` (`0xb5326`, `0xb5329`).
#: * `god_byrd` (fool3b closure): `GodByrdPower` (`get_Type` `0xac3bf` Buff
#:   1, `get_StackType` `0xac3c2` Counter 1); its `AfterPlayerTurnStart`
#:   listener is `engine::turn::tick_god_byrd`.
#:
#: Part 3d:
#:
#: * `dislike_you`: `DislikeYouPower`, a monster debuff (`get_Type`
#:   `0xaa633` Debuff 2, `get_StackType` `0xaa636` Counter 1); its
#:   `ModifyDamageMultiplicative` (`0xaa63c`) is a target-side term of
#:   `damage.rs`'s fold, its `AfterSideTurnEnd` (`0x379748`) a player-side-end
#:   removal (`turn.rs`), and Misery clones it (`MiseryToken::DislikeYou`).
#: * `ki_verse`: `KiVersePower` (`get_Type` `0xadf95` Buff 1,
#:   `get_StackType` `0xadf98` Counter 1); a `GeneratePlayCount` modifier
#:   (`engine::fool_powers::ki_verse_applies`) and a side-end token.
#: * `encore`: `EncorePower` (`get_Type` `0xaaedf` Debuff 2, `get_StackType`
#:   `0xaaee2` Counter 1); a `ShouldPlay` veto with private data
#:   (`engine::fool_powers::EncoreData`) and a side-end token.
#: * `compost`: `CompostPower` (`get_Type` `0xa9223` Buff 1, `get_StackType`
#:   `0xa9226` Counter 1); an enemy-death Energy listener
#:   (`engine::fool_powers::compost_after_enemy_death`).
#: * `ensemble`: `EnsemblePower` (`get_Type` `0xab23f` Buff 1,
#:   `get_StackType` `0xab242` Counter 1); acts only on a teammate's cards.
#:
#: `ImpaledPower` is not a field here: it is the arrow ledger
#: (`engine::arrows`, the `fool_arrows` player field), which carries its
#: `HitCounter` and arrows per impaled creature.
POWER_FIELDS = frozenset({"aim", "archery", "free_card", "honing",
                          "serrated_arrows", "tune",
                          # fool3b arrows: the arrow-hook powers.
                          "covering_fire", "explosive_arrows", "quietus",
                          "yah",
                          # part 3c
                          "cho_barbs", "conductors_baton", "hidden_roots",
                          "lost_lute",
                          "lullaby", "stretch", "motif", "song_path",
                          "violent_chord",
                          # fool3b genpow: `AllIsWellPower` (`0xa80e7` Buff,
                          # `0xa810e` Counter), an AfterCardGeneratedForCombat
                          # listener; `EnnuiPower` (`0xab121` Buff, `0xab124`
                          # Counter), a BeforeHandDraw / ModifyHandDraw
                          # listener.
                          "all_is_well", "ennui",

                          # fool3b closure
                          "god_byrd",

                          # part 3d
                          "dislike_you", "ki_verse", "encore", "compost",
                          "ensemble",

                          # fool3b ecstasy: `EcstasyPower` (`get_Type`
                          # `0xaae65` Buff 1, `get_StackType` `0xaae68`
                          # Counter 1); its `AfterPlayerTurnStart` listener
                          # is `engine::turn::tick_ecstasy`.
                          "ecstasy",

                          # fool4b autoplay: `SimpletonPower` (`get_Type`
                          # `0xb1f1f` Buff 1, `get_StackType` `0xb1f22`
                          # Counter 1); its `AfterAutoPostPlayPhaseEntered`
                          # listener is `engine::play::run_simpleton_auto_post`.
                          "simpleton",

                          # fool4c: `MythicFormPower` (`get_Type` `0xaec8d`
                          # Buff 1, `get_StackType` `0xaec90` Counter 1); its
                          # `BeforeHandDraw` listener is
                          # `engine::turn::run_mythic_form_before_hand_draw`
                          # and its `Upgraded` var the player field
                          # `fool_mythic_form_upgraded`.
                          "mythic_form"})

STEP_KIND_FAMILIES = _own_step_kinds()

VOCABULARY = {
    "CardId": CARD_IDS,
    "PotionId": POTION_IDS,
    "PowerId": POWER_FIELDS,
    "StepKind": frozenset(STEP_KIND_FAMILIES),
    # fool3b select: the Shoot filter and Hermit's discard-or-exhaust effect.
    "FilterMode": frozenset({"shoot"}),
    "StepWord": frozenset({"shoot", "hermit_discard", "ki_chant_top",
                           # v0.114.0 Florescence's fixed transform.
                           "florescence"}),
}

REMOVED = {}


def _with_fool_pool(census):
    """The card-pool census with the Fool's pool appended.

    `character_pool_order` follows `UnlockState.CharacterCardPools`, which
    on v0.113.0 lists the Fool sixth, after the Defect (the order
    `DllFacts.character_pool_order` reads and `--source dll` reconciles).
    The census's `game_build` stamp is not this overlay's to move: the other
    five pools are unchanged in size but were recorded on v0.111.0.
    """
    assert "FOOL" not in census["character_pool_order"], "fool pool census"
    by_id = {row[0]: row for row in CARD_FACTS}
    rows = []
    for index, (card_id, epoch) in enumerate(FOOL_POOL):
        _cid, cls, _rva, card_type, rarity, *_ = by_id[card_id]
        rows.append({
            "index": index,
            "id": f"CARD.{card_id}",
            "class": cls,
            "unlock_epoch": epoch,
            "type": card_type.capitalize(),
            "rarity": rarity.capitalize(),
            "multiplayer_constraint": ("MultiplayerOnly"
                                       if card_id in MULTIPLAYER_ONLY
                                       else "None"),
            "can_be_generated_in_combat":
                card_id not in NOT_GENERATED_IN_COMBAT,
        })
    out = dict(census)
    out["character_pool_order"] = (
        list(census["character_pool_order"]) + ["FOOL"])
    out["character_unlock_epochs"] = dict(census["character_unlock_epochs"])
    out["character_unlock_epochs"]["FOOL"] = list(FOOL_UNLOCK_EPOCHS)
    out["pools"] = dict(census["pools"])
    out["pools"]["FOOL"] = {
        "pool_type": "MegaCrit.Sts2.Core.Models.CardPools.FoolCardPool",
        "generate_all_cards_rva": "0x10596c",
        "filter_through_epochs_rva": "0x105cac",
        "cards": rows,
    }
    return out


def apply(registry):
    cards = dict(registry.CARDS)
    card_cls = type(cards[("STRIKE_IRONCLAD", 0)])
    assert dataclasses.is_dataclass(card_cls), "fool overlay: Card dataclass"
    for key, row in _rows(card_cls).items():
        assert key not in cards, f"fool overlay: {key} is already modeled"
        cards[key] = row
    registry.CARDS = cards

    rarity = dict(registry._CARD_RARITY_BY_ID)
    card_type = dict(registry._CARD_TYPE_BY_ID)
    for card_id, _cls, _rva, type_, rarity_, *_ in CARD_FACTS:
        assert card_id not in rarity and card_id not in card_type, card_id
        rarity[card_id] = rarity_
        card_type[card_id] = type_
    registry._CARD_RARITY_BY_ID = rarity
    registry._CARD_TYPE_BY_ID = card_type

    registry.NIMBLE_ELIGIBLE_CARD_IDS = frozenset(
        registry.NIMBLE_ELIGIBLE_CARD_IDS | NIMBLE_ELIGIBLE)

    # Every Fool row whose canonical keywords carry `CardKeyword.Unplayable`
    # (Sadness, `0xfae21`) joins the native-unplayable set at upgrade 0, the
    # same rule `dll_content.DllContent.native_unplayable_keys` reads from the
    # DLL, so the registry and the manifest agree fact by fact.
    unplayable = {(card_id, 0) for card_id, _cls, _rva, _t, _r, _mp, keywords, *_
                  in CARD_FACTS if "Unplayable" in keywords}
    assert not (unplayable & set(registry._NATIVE_UNPLAYABLE_CARD_KEYS)), \
        "fool overlay: native-unplayable row already modeled"
    registry._NATIVE_UNPLAYABLE_CARD_KEYS = type(
        registry._NATIVE_UNPLAYABLE_CARD_KEYS)(
            set(registry._NATIVE_UNPLAYABLE_CARD_KEYS) | unplayable)

    registry._CARD_POOL_CENSUS = _with_fool_pool(registry._CARD_POOL_CENSUS)

    # `FoolPotionPool::GenerateAllPotions` (RVA `0xb8b08`) is
    # `return Fool4Epoch.Potions`, and `GetUnlockedPotions` (`0xb8b10`
    # IL_000d) gates the whole pool on `IsEpochRevealed<Fool4Epoch>`: the same
    # shape as the five frozen pools. `Fool4Epoch::get_Potions` (`0x106bc`)
    # builds the three-row list in this order (IL_000c count 3).
    potion_census = dict(registry._CHARACTER_POTION_POOL_CENSUS)
    pools = dict(potion_census["pools"])
    assert "FOOL" not in pools, "fool overlay: Fool potion pool already modeled"
    pools["FOOL"] = {"epoch": "FOOL4_EPOCH",
                     "potions": [f"POTION.{p}" for p in FOOL_POTION_POOL]}
    potion_census["pools"] = pools
    # Each row's columns: `get_Rarity` returns `PotionRarity` 1/2/3
    # (PrecisionPotion `0xb80d3`, BottledSong `0xb6a27`, CrystallineEuphoria
    # `0xb6bdb`, IL_0001); none overrides `CanBeGeneratedInCombat`, so each
    # keeps the `PotionModel` default `true`.
    rows = dict(potion_census["rows"])
    for potion_id, rarity in zip(FOOL_POTION_POOL,
                                 ("Common", "Uncommon", "Rare")):
        key = f"POTION.{potion_id}"
        assert key not in rows, f"fool overlay: {key} already has a row"
        rows[key] = {"rarity": rarity, "can_be_generated_in_combat": True}
    potion_census["rows"] = rows
    registry._CHARACTER_POTION_POOL_CENSUS = potion_census

    assert not (POWER_FIELDS & registry.MODELED_POWER_FIELDS), \
        "fool overlay: power field already modeled"
    registry.MODELED_POWER_FIELDS = frozenset(
        registry.MODELED_POWER_FIELDS | POWER_FIELDS)

    # Union, not insert: the potions family overlay may name them too.
    registry.KNOWN_POTIONS = type(registry.KNOWN_POTIONS)(
        set(registry.KNOWN_POTIONS) | POTION_IDS)

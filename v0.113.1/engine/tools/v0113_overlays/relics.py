"""v0.113.0 relics (#4181): identity of the 17 new relics, and the record of
which of the changed relics needed a model change.

Identity. `RelicId` reconciles the assembly's relic set against
`KNOWN_RELICS`, and `generate_content.emit_relic_ledger` partitions that set
into CensusInert, TemplateOnly and HandAuthoredActive rows. Every new relic
here has a combat body, so each joins `_HAND_KNOWN_RELICS` (HandAuthoredActive)
and none joins `CENSUS_INERT_RELICS`. A HandAuthoredActive relic is admitted
only when the Rust engine models it: those are listed in `IMPLEMENTED` (the
ledger's `implemented` column, mirrored by `engine::admission::
IMPLEMENTED_RELICS`). The rest are refused by name at admission.

The eight `FoolRelicPool` relics (`FoolRelicPool.GenerateAllRelics` RVA
0xa72bc: BizarreLamp, ConductorsBaton, ExerciseMat, Fertilizer, Ocarina,
SongBow, Twine, WhittlingKnife) get identity only; the Fool lane owns their
bodies.

Changed relics (67), v0.111.0 vs v0.113.0 IL normalized for tokens,
offsets and local slots:

* Ported in Rust, cited there: Power Cell (two StableShuffles, non-Innate
  first, 0x36d664), Jeweled Mask (free for the combat, 0x365ba8), Brilliant
  Scarf (Cards 6, 0x990a6), Pael's Legion (doubling latched to one card
  play, 0xa0684), Velvet Choker (counts CardPlaysStarted this turn,
  0xa5ca2), Joss Paper (modulo before the draw, 0x36613c), Burning Sticks
  (latch before the clone, 0x35ee44).
* Equivalent on the represented surface: Permafrost (the latch moved before
  the block; the engine already clears it first), Rainbow Ring (activation
  counted before the Strength/Dexterity, unobservable), Book Repair Knife
  (`IsEnemy` replaces `!= Owner.Creature`; the doomed set is enemies),
  Bing Bong (the CardsToSkip set is gone; `clonedBy` alone skips the
  clone), Kusarigama (also reset at combat end), Letter Opener (display
  latch order), Pael's Eye (`ShouldTakeExtraTurn` renamed
  `ShouldTakeExtraTurnEarly`, body unchanged; the engine-core lane owns the
  hook), Delicate Frond (stream move ported by the engine-core lane).
* Run layer only (no combat effect): the `get_Rarity`/`IsAllowedInternal`/
  `IsLateInAct3` moves (Book of Five Rings, Dragon Fruit, Girya, Juzu
  Bracelet, Lucky Fysh, Meal Ticket, Old Coin, Planisphere, Potion Belt,
  White Star and the rest), the `AfterObtained`/reward/shop bodies whose
  streams moved to PlayerRng (Alchemical Coffer, Astrolabe, Beautiful
  Bracelet, Distinguished Cape, Fishing Rod, Fragrant Mushroom,
  Kaleidoscope, Neow's Bones, New Leaf, Pandora's Box, Phial Holster,
  Royal Stamp, Sand Castle, War Hammer, War Paint, Whetstone, Wing Charm),
  Archaic Tooth and Touch of Orobas (Fool transforms), Byrdpip (swoop
  counter for the rest-site Evolve), Calling Bell, Dusty Tome, Large
  Capsule, Lord's Parasol, Lost Coffer, Membership Card, Orrery, Pael's
  Wing, Scroll Boxes, Toy Box, Whispering Earring (selector stack),
  Yummy Cookie (Fool skin).
* Ripple only: Forgotten Soul, Fur Coat, Parrying Shield, Tingsha (VfxCmd
  argument); Dream Catcher, Glass Eye, Leafy Poultice, Prayer Wheel, Sere
  Talon (null arguments of re-signatured commands); Ruined Helmet, Spiked
  Gauntlets (tokens).
"""

#: All 17 relics v0.113.0 adds (`impact.json` new_content.relics).
NEW_RELICS = frozenset({
    "RELIC.BATH_ROBES", "RELIC.BATH_TOWEL", "RELIC.BIZARRE_LAMP",
    "RELIC.BYRDINE", "RELIC.CONDUCTORS_BATON", "RELIC.EXERCISE_MAT",
    "RELIC.FERTILIZER", "RELIC.MIGHTY_WINGS", "RELIC.OBSIDIAN_VICE",
    "RELIC.OCARINA", "RELIC.SONG_BOW", "RELIC.STORYTELLER",
    "RELIC.THUMBSCREW", "RELIC.TORMENTOUS_COLLAR", "RELIC.TWINE",
    "RELIC.WHITTLING_KNIFE", "RELIC.WUPPY",
})

#: `FoolRelicPool.GenerateAllRelics` (RVA 0xa72bc). Identity only here.
FOOL_POOL_RELICS = frozenset({
    "RELIC.BIZARRE_LAMP", "RELIC.CONDUCTORS_BATON", "RELIC.EXERCISE_MAT",
    "RELIC.FERTILIZER", "RELIC.OCARINA", "RELIC.SONG_BOW", "RELIC.TWINE",
    "RELIC.WHITTLING_KNIFE",
})

#: New relics the Rust engine models (admitted). Each has its IL cite at
#: its Rust body. Every other NEW_RELICS member is refused by name.
#:
#: * Bath Towel: `BathTowel/<AfterPlayerTurnStartLate>d__4` RVA 0x35cdec,
#:   `relics::bath_towel_after_player_turn_start_late`.
#: * Mighty Wings: `MightyWings/<AfterDamageGiven>d__7` RVA 0x369594,
#:   `damage::mighty_wings_after_damage_given`.
#: * Obsidian Vice: `ObsidianVice/<BeforeSideTurnEnd>d__4` RVA 0x36a71c,
#:   `relics::obsidian_vice_before_side_turn_end` (refuses beside another
#:   BeforeSideTurnEnd relic).
#: * Bath Robes (`<BeforeCombatStart>d__9` RVA 0x35cca8): in a Boss room
#:   (`RoomType == 3`, IL_0044-IL_005a) and not `WasUsed`, heals
#:   `MaxHp - CurrentHp` (IL_0067-IL_0099) then sets `WasUsed`
#:   (IL_00f0-IL_00f2). `entry::opening::bath_robes_boss_heal` and
#:   `bath_robes_before_combat_start`; the saved `WasUsed` is read like
#:   Lizard Tail's (`entry::relics`), and `entry::post_fight`'s boss-room
#:   latch writes it back.
#: * Thumbscrew (`ModifyAttackHitCount` RVA 0xa49d8): an owner Attack card's
#:   multi-hit command (`hitCount > 1`, IL_000c-IL_000e) gets one more hit
#:   (IL_003a-IL_003e). `damage::thumbscrew_modify_attack_hit_count`, at
#:   `AttackCommand/<Execute>d__91` RVA 0x44d090 IL_0132-IL_0145.
#: * Tormentous Collar (`<BeforeSideTurnStart>d__6` RVA 0x372058): in an
#:   Elite room (`RoomType == 2`, IL_0020-IL_0042), on `TurnNumber <= 1`
#:   (IL_0066-IL_0077), `Apply<WeakPower>(HittableEnemies, 2, Owner)`
#:   (IL_0085-IL_00b2). The fourth row of
#:   `relics::TURN_ONE_ALL_ENEMY_DEBUFFS`, gated on the fight's
#:   `reward_card_rarity_odds`.
#:
#: Wuppy (ported by the Wuppy lane, #4181; the record of the reads that
#: led there follows):
#:
#: * Wuppy is NOT inert. `<SummonPet>d__30` (RVA 0x373c0c) creates the
#:   `Wuppy` monster (50 HP, `get_MinInitialHp` 0xd09cf), applies
#:   `WuppysLoyaltyPower` and `SetMaxHp(MaxHp)`, and the relic carries the
#:   pet's HP across combats (`CurrentHp`/`MaxHp`, `AfterCurrentHpChanged`
#:   0xa6a33). `WuppysLoyaltyPower::ModifyPreBlockDamageTarget` (0xb5cc7)
#:   redirects every powered attack aimed at the pet's owner to the living
#:   pet. Needs a damage-absorbing pet with persistent HP.
#:   Fool 3b re-read (#4181): `<SummonPet>d__30` creates the creature
#:   (IL_0030-IL_0063), applies `WuppysLoyaltyPower` 1 (IL_007b), then
#:   `CreatureCmd.SetMaxHp(MaxHp)` (IL_00e7) and `SetCurrentHp(CurrentHp)`
#:   (IL_0156) from the relic's saved props, then `PlayerCmd.AddPet`
#:   (IL_01bf); `AfterObtained` (0x373a48) seeds MaxHp 60 when unset. The
#:   power redirects (IL_0003-IL_0038) only while the pet lives
#:   (`ShouldAllowHitting` 0xb5d05 `IsAlive`), the dead pet stays in combat
#:   (`ShouldCreatureBeRemovedFromCombatAfterDeath` 0xb5d0d), and
#:   `AfterCurrentHpChanged` writes the pet's HP back to the relic (0xa6a33).
#:   The engine has no player-side creature with HP, Block, powers and death
#:   in the damage pipeline, no ModifyPreBlockDamageTarget hook, and no
#:   per-fight relic-prop write-back for the exit save, so Wuppy stayed
#:   refused by name at that point.
#:   Fool 5a re-read (#4181) of the redirect site, for the port:
#:   `CreatureCmd/<Damage>d__13::MoveNext` (RVA 0x444470) computes
#:   `ModifyDamage` / `BeforeDamageReceived` for the ORIGINAL target first
#:   (IL_01da, IL_0289), then asks `Hook.ModifyPreBlockDamageTarget`
#:   (IL_02e7-IL_033c, passing the original target's pet-owner creature).
#:   A non-null redirect (IL_034e-IL_0353) takes the WHOLE modified amount
#:   off the pet's HP with no Block step: `Hook.ModifyHpLost(.., originalTarget
#:   .., type 1)` (IL_0359-IL_038a, the original target's listeners),
#:   `preBlockTarget.LoseHpInternal` (IL_0392-IL_03a4), a DamageResult with
#:   `IntendedHpLoss` and `OriginalTarget` (IL_03ab-IL_03d2), and only the
#:   pet's `OverkillDamage` continues as `damageRemaining` (IL_03d8-IL_03e4)
#:   into the original target's Block / ModifyHpLost / Osty path. So a hit
#:   can produce two receivers' results (pet, then owner), each reaching
#:   `CombatHistory.DamageReceived`, `AfterDamageReceived`, the dealer's
#:   `AfterDamageGiven` and `Kill`. Porting it needs a second solo pet slot
#:   (`pet.rs` holds Osty only) on the boundary wire, that two-receiver
#:   result list in `engine::damage`, the pet's retained corpse, the
#:   `AfterCurrentHpChanged` HP mirror, `src/entry/**` reading the relic's
#:   CurrentHp/MaxHp props and `entry::post_fight` writing them back.
IMPLEMENTED = frozenset({
    "RELIC.BATH_ROBES", "RELIC.BATH_TOWEL", "RELIC.MIGHTY_WINGS",
    "RELIC.OBSIDIAN_VICE", "RELIC.THUMBSCREW", "RELIC.TORMENTOUS_COLLAR",
    # Fool lane (#4181): `SongBow/<AfterRoomEntered>d__6` RVA 0x37074c and
    # `Storyteller/<AfterRoomEntered>d__7` 0x370fec /
    # `<BeforeSideTurnEnd>d__8` 0x3710f8, all `Apply<AimPower>`;
    # `entry::opening::song_bow_after_room_entered`,
    # `relics::storyteller_before_side_turn_end`.
    "RELIC.SONG_BOW", "RELIC.STORYTELLER",
    # fool3b arrows (#4181): `Twine/<AfterArrowDislodged>d__6` RVA 0x372bd4,
    # `GainBlock(owner, Block 4, props 4)` per dislodged owner arrow;
    # `engine::arrow_hooks::after_arrows_dislodged`.
    "RELIC.TWINE",
    # fool3b prim (#4181): `WhittlingKnife/<AfterShuffle>d__6` RVA 0x3738fc,
    # `Apply<AimPower>(owner, 5)` after the owner's shuffle;
    # `relics::whittling_knife_after_shuffle`.
    "RELIC.WHITTLING_KNIFE",
    # Fool 3b lane (#4181): Byrdine (`<BeforeCombatStart>d__17` RVA
    # 0x35f1f0, `<SummonPet>d__18` RVA 0x35f2b4 `AddPet<ByrdineMonster>`), a
    # 9999 HP inert pet (`ByrdineMonster` 0xbb478/0xbb47f, NOTHING_MOVE
    # 0xbb558): one more passive relic-pet roster row,
    # `engine::passive_relic_pets_before_combat_start`.
    "RELIC.BYRDINE",
    # fool3b gen (#4181): `Fertilizer/<AfterCardGeneratedForCombat>d__6`
    # RVA 0x36332c, owner-created Sadness -> `Apply<StrengthPower>(1)`;
    # `engine::cards::after_local_card_generated_inner` (refuses beside
    # Regalite).
    "RELIC.FERTILIZER",
    # fool3b gen (#4181): `BizarreLamp/<BeforeHandDraw>d__4` RVA 0x35dcc4,
    # turn-one [Joy, Sadness] into Hand; `relics::bizarre_lamp_before_hand_draw`.
    "RELIC.BIZARRE_LAMP",
    # Fool part 3c (#4181): `ExerciseMat/<AfterSideTurnStart>d__6` RVA
    # 0x362664, Apply<StretchPower>(6) on any turn but the first;
    # `relics::after_side_turn_start_body`.
    "RELIC.EXERCISE_MAT",
    # `ConductorsBaton/<AfterCardPlayed>d__6` RVA 0x3606ac and
    # `ConductorsBatonPower` (0xa93a1 damage factor, 0x3775d0 side-start
    # removal); `relics::conductors_baton_after_card_played`.
    "RELIC.CONDUCTORS_BATON",
    # Fool 4c (#4181): `Ocarina/<BeforeHandDraw>d__5` RVA 0x36a8d0, one
    # turn-one card of the melody pool on CombatCardGeneration into Hand;
    # `relics::ocarina_before_hand_draw`.
    "RELIC.OCARINA",
    # Wuppy lane (#4181): `Wuppy/<SummonPet>d__30` RVA 0x373c0c (the pet at
    # the saved CurrentHp/MaxHp, `engine::wuppy_before_combat_start`),
    # `WuppysLoyaltyPower::ModifyPreBlockDamageTarget` 0xb5cc7 at
    # `CreatureCmd/<Damage>d__13` 0x444470 IL_0337-IL_03e4
    # (`damage::wuppy_pre_block_redirect`), the `AfterCurrentHpChanged`
    # mirror 0xa6a33 (`entry::post_fight`'s `WuppyHp`). Refused beside an
    # Osty and under a Test Subject's Painful Stabs.
    "RELIC.WUPPY",
})

VOCABULARY = {"RelicId": NEW_RELICS}

STEP_KIND_FAMILIES = {}

REMOVED = {}


def apply(registry):
    known = set(registry.KNOWN_RELICS)
    hand = set(registry._HAND_KNOWN_RELICS)
    assert not (NEW_RELICS & known), "relics overlay: new relic already known"
    assert FOOL_POOL_RELICS <= NEW_RELICS
    assert IMPLEMENTED <= NEW_RELICS
    registry.KNOWN_RELICS = type(registry.KNOWN_RELICS)(known | NEW_RELICS)
    registry._HAND_KNOWN_RELICS = type(registry._HAND_KNOWN_RELICS)(
        hand | NEW_RELICS)

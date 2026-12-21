//! The Dread run mode's per-act Dominion (#4285).
//!
//! v0.113.0 adds `GameMode.Dread` (3). All IL below is read from the v0.113.1
//! assembly (`sts2.dll` sha256 `a671e9ef…`, commit `d09d48e5`).
//!
//! # What a Dread fight has that a Standard one does not
//!
//! * **Monster bodies.** `AscensionHelper::IsDread` (RVA `0x11b570`,
//!   `RunManager::IsDread`, `GameMode == 3`) is read by monster getters and
//!   move bodies only. The generated `content_tables::dread_constants` holds
//!   every such getter evaluated both ways, and the document's
//!   `player.dread_run` selects the value
//!   ([`crate::encounters::dread_tier`]).
//! * **A Dominion.** `DreadRunModel` is one of the run's `RunModels`
//!   (`RunState.CreateShared`, `GameMode == 3`). Its
//!   `ApplyCurrentDominion` (RVA `0xe2f1c`) takes the current act's
//!   `SecondBossEncounter ?? BossEncounter` (IL_000c-IL_0038), asks it for
//!   `EncounterModel::GetDominion` (IL_0039-IL_003f) and stores a mutable
//!   clone on the run (`RunState::SetDominion` RVA `0x530d5`). It runs when
//!   an act is entered (`<AfterActEntered>d__0::MoveNext` RVA `0x3cea98`
//!   IL_0170), when a run is loaded (`AfterRunLoaded` RVA `0xe2df3`) and on
//!   the first room of a run that has none (`BeforeRoomEntered` RVA
//!   `0xe2e08` IL_0017-IL_0042).
//!
//!   `DreadRunModel::BeforeRoomEntered` first calls
//!   `RemoveDominionIfRoomIsBoss` (RVA `0xe2e78`): a `CombatRoom` whose
//!   encounter's `RoomType` is Boss (3, IL_0018-IL_0024) and whose id is the
//!   act's `BossEncounter` or `SecondBossEncounter` (IL_0028-IL_007b) clears
//!   the run's Dominion and the combat's (IL_0088-IL_009b). So a boss fight
//!   has no Dominion, and every other combat of the act has the act's.
//!
//!   `CombatRoom::.ctor` copies the run's Dominion onto the `CombatState`,
//!   and `CombatState/<IterateHookListeners>d__74::MoveNext` (RVA
//!   `0x455184`) yields it last: after every creature's powers and the
//!   players' relics, potions, orbs and cards (IL_0033-IL_020d), the run
//!   modifiers (IL_0219), the badge models (IL_0246) and the run models
//!   (IL_0273), at IL_029a-IL_02a8. Every Dominion hook therefore runs after
//!   every other listener of the same hook.
//!
//! # The twelve Dominions
//!
//! `EncounterModel::GetDominion` (RVA `0x85e42`) returns null; the twelve
//! boss encounters override it (RVAs on [`Dominion::from_boss_encounter`]).
//! Each Dominion's body is cited on its variant; the engine runs them in
//! `crate::engine::dread`.

/// One act boss's `DominionModel`, by the boss it belongs to.
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Dominion {
    /// `AeonglassDominion::AfterRoomEntered` (`<AfterRoomEntered>d__2`
    /// RVA `0x3ceea0`): in a `CombatRoom`, `PowerCmd.Apply
    /// <AeonglassDominionPower>(players' creatures, 1m, null, null)`
    /// (IL_002d-IL_0069).
    Aeonglass = 1,
    /// `CeremonialBeastDominion::AfterEnemiesEnteredCombat` (RVA `0xe30d4`):
    /// `PowerCmd.Apply<RitualPower>(creatures, Decimal.One, null, null)`.
    CeremonialBeast = 2,
    /// `InsatiableDominion::AfterRoomEntered` (`<AfterRoomEntered>d__3` RVA
    /// `0x3cefcc`): `Apply<InsatiableDominionPower>(players' creatures, 1m)`
    /// (IL_002d-IL_0069).
    Insatiable = 3,
    /// `KaiserCrabDominion::AfterEnemiesEnteredCombat`
    /// (`<AfterEnemiesEnteredCombat>d__3` RVA `0x3cf0dc`):
    /// `Apply<PlatingPower>(creatures, 7m, null, null)` (IL_0016-IL_002a).
    KaiserCrab = 4,
    /// `KinDominion::AfterRoomEntered` (`<AfterRoomEntered>d__3` RVA
    /// `0x3cf1d0`): `Apply<WeakPower>(players' creatures, 2m)`
    /// (IL_003e-IL_0080), then `Apply<FrailPower>(…, 2m)` (IL_00db-IL_011d).
    Kin = 5,
    /// `KnowledgeDemonDominion::BeforeHandDraw` (`<BeforeHandDraw>d__2` RVA
    /// `0x3cf3ac`): on the player's first turn (`TurnNumber <= 1`,
    /// IL_0020-IL_0031) with a living creature (IL_0038-IL_0048), a
    /// `CardSelectCmd.FromChooseACardScreen` between a created Sloth and a
    /// created Amnesia, not skippable (IL_004f-IL_009c), then the chosen
    /// card's `KnowledgeDemon.IChoosable.OnChosen` (IL_0101-IL_010c).
    KnowledgeDemon = 6,
    /// `LagavulinMatriarchDominion::AfterRoomEntered` (`<AfterRoomEntered>
    /// d__3` RVA `0x3cf584`): `Apply<LagavulinMatriarchDominionPower>
    /// (players' creatures, 1m)` (IL_002d-IL_0069).
    LagavulinMatriarch = 7,
    /// `QueenDominion::AfterRoomEntered` (`<AfterRoomEntered>d__3` RVA
    /// `0x3cf6b0`): `Apply<YouAreMinePower>(players' creatures, 3m)`
    /// (IL_002d-IL_0071).
    Queen = 8,
    /// `SoulFyshDominion::AfterPlayersEnteredCombat`
    /// (`<AfterPlayersEnteredCombat>d__2` RVA `0x3cf7c8`): for each player,
    /// `CardPileCmd.AddToCombatAndPreview<Beckon>(creature, PileType.Draw
    /// (1), 1, player, CardPilePosition.Random (3))` (IL_0046-IL_0050).
    /// `DominionModel/<BeforeCombatStart>d__14::MoveNext` (RVA `0x3ce9b0`)
    /// is what calls it, with the players `DominionModel::AfterRoomEntered`
    /// (RVA `0xe2cf4`) recorded.
    SoulFysh = 9,
    /// `TestSubjectDominion::AfterEnemiesEnteredCombat` (RVA `0xe3447`):
    /// `Apply<StrengthPower>(creatures, 3m, null, null)`.
    TestSubject = 10,
    /// `VantomDominion::AfterRoomEntered` (`<AfterRoomEntered>d__2` RVA
    /// `0x3cfa4c`): after the base body, `Apply<SlipperyPower>(room.Enemies,
    /// RoomType == Elite (2) ? 2 : 1)` (IL_009c-IL_00c2). And
    /// `<AfterCreatureAddedToCombat>d__3` (RVA `0x3cf8f8`): after the base
    /// body, a creature not on `CombatSide.Player` (1) takes
    /// `Apply<SlipperyPower>(creature, Decimal.One)` (IL_0086-IL_00ab).
    Vantom = 11,
    /// `WaterfallGiantDominion::AfterRoomEntered` (`<AfterRoomEntered>d__4`
    /// RVA `0x3cfbe4`): `Apply<ExplosivePower>(CombatState.Enemies,
    /// GetExplosiveAmount(room.Encounter))` (IL_0031-IL_0055). And
    /// `AfterEnemiesEnteredCombat` (RVA `0xe3584`), reached for an enemy
    /// added later: the creatures without `MinionPower` (IL_000c-IL_0036,
    /// `<>c::<AfterEnemiesEnteredCombat>b__5_0` RVA `0x3cfbd6`) take the
    /// same amount (IL_0069-IL_0083). `GetExplosiveAmount` is on
    /// [`explosive_amount`].
    WaterfallGiant = 12,
}

impl Dominion {
    /// Every Dominion, in discriminant order.
    pub const ALL: [Self; 12] = [
        Self::Aeonglass,
        Self::CeremonialBeast,
        Self::Insatiable,
        Self::KaiserCrab,
        Self::Kin,
        Self::KnowledgeDemon,
        Self::LagavulinMatriarch,
        Self::Queen,
        Self::SoulFysh,
        Self::TestSubject,
        Self::Vantom,
        Self::WaterfallGiant,
    ];

    /// The document spelling (`player.dominion`): the native model id's
    /// entry without its `_DOMINION` suffix, as `DominionModel::
    /// get_Description` (RVA `0xe2ca0`) itself derives the key.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Aeonglass => "AEONGLASS",
            Self::CeremonialBeast => "CEREMONIAL_BEAST",
            Self::Insatiable => "INSATIABLE",
            Self::KaiserCrab => "KAISER_CRAB",
            Self::Kin => "KIN",
            Self::KnowledgeDemon => "KNOWLEDGE_DEMON",
            Self::LagavulinMatriarch => "LAGAVULIN_MATRIARCH",
            Self::Queen => "QUEEN",
            Self::SoulFysh => "SOUL_FYSH",
            Self::TestSubject => "TEST_SUBJECT",
            Self::Vantom => "VANTOM",
            Self::WaterfallGiant => "WATERFALL_GIANT",
        }
    }

    /// The Dominion `name` spells, exactly.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|dominion| dominion.as_str() == name)
    }

    /// The Dominion with this discriminant; `0` is no Dominion.
    pub const fn from_index(index: u8) -> Option<Self> {
        match index {
            1 => Some(Self::Aeonglass),
            2 => Some(Self::CeremonialBeast),
            3 => Some(Self::Insatiable),
            4 => Some(Self::KaiserCrab),
            5 => Some(Self::Kin),
            6 => Some(Self::KnowledgeDemon),
            7 => Some(Self::LagavulinMatriarch),
            8 => Some(Self::Queen),
            9 => Some(Self::SoulFysh),
            10 => Some(Self::TestSubject),
            11 => Some(Self::Vantom),
            12 => Some(Self::WaterfallGiant),
            _ => None,
        }
    }

    /// The Dominion a boss encounter's `GetDominion` returns, by the
    /// encounter's wire id (`ENCOUNTER.<ENTRY>` or the bare entry).
    ///
    /// | encounter | `GetDominion` RVA | returns |
    /// |---|---|---|
    /// | `AeonglassBoss` | `0xdf1f3` | `AeonglassDominion` |
    /// | `CeremonialBeastBoss` | `0xdf675` | `CeremonialBeastDominion` |
    /// | `KaiserCrabBoss` | `0xe046a` | `KaiserCrabDominion` |
    /// | `KnowledgeDemonBoss` | `0xe05b5` | `KnowledgeDemonDominion` |
    /// | `LagavulinMatriarchBoss` | `0xe0618` | `LagavulinMatriarchDominion` |
    /// | `QueenBoss` | `0xe0dbe` | `QueenDominion` |
    /// | `SoulFyshBoss` | `0xe1822` | `SoulFyshDominion` |
    /// | `TestSubjectBoss` | `0xe1916` | `TestSubjectDominion` |
    /// | `TheInsatiableBoss` | `0xe1994` | `InsatiableDominion` |
    /// | `TheKinBoss` | `0xe1c2f` | `KinDominion` |
    /// | `VantomBoss` | `0xe207d` | `VantomDominion` |
    /// | `WaterfallGiantBoss` | `0xe2126` | `WaterfallGiantDominion` |
    ///
    /// Each body is `call ModelDb.Dominion<T>; ret`. Any other encounter
    /// inherits `EncounterModel::GetDominion` (`0x85e42`, `ldnull; ret`),
    /// where `ApplyCurrentDominion` logs an error and sets none
    /// (IL_0040-IL_00de).
    pub fn from_boss_encounter(encounter: &str) -> Option<Self> {
        let entry = encounter.strip_prefix("ENCOUNTER.").unwrap_or(encounter);
        Some(match entry {
            "AEONGLASS_BOSS" => Self::Aeonglass,
            "CEREMONIAL_BEAST_BOSS" => Self::CeremonialBeast,
            "KAISER_CRAB_BOSS" => Self::KaiserCrab,
            "KNOWLEDGE_DEMON_BOSS" => Self::KnowledgeDemon,
            "LAGAVULIN_MATRIARCH_BOSS" => Self::LagavulinMatriarch,
            "QUEEN_BOSS" => Self::Queen,
            "SOUL_FYSH_BOSS" => Self::SoulFysh,
            "TEST_SUBJECT_BOSS" => Self::TestSubject,
            "THE_INSATIABLE_BOSS" => Self::Insatiable,
            "THE_KIN_BOSS" => Self::Kin,
            "VANTOM_BOSS" => Self::Vantom,
            "WATERFALL_GIANT_BOSS" => Self::WaterfallGiant,
            _ => return None,
        })
    }
}

/// `KaiserCrabDominion`'s Plating: `ldc.i4.7` (`<AfterEnemiesEnteredCombat>
/// d__3::MoveNext` RVA `0x3cf0dc` IL_0021).
pub const KAISER_CRAB_PLATING: i32 = 7;
/// `CeremonialBeastDominion`'s Ritual: `Decimal.One` (RVA `0xe30d4`
/// IL_0007).
pub const CEREMONIAL_BEAST_RITUAL: i32 = 1;
/// `TestSubjectDominion`'s Strength: `ldc.i4.3` (RVA `0xe3447` IL_0007).
pub const TEST_SUBJECT_STRENGTH: i32 = 3;
/// `KinDominion`'s Weak and Frail: `ldc.i4.2` twice (`<AfterRoomEntered>
/// d__3::MoveNext` RVA `0x3cf1d0` IL_0077, IL_0114).
pub const KIN_DEBUFF: i32 = 2;
/// `QueenDominion`'s `YouAreMinePower` amount: `ldc.i4.3`
/// (`<AfterRoomEntered>d__3::MoveNext` RVA `0x3cf6b0` IL_0068).
pub const QUEEN_YOU_ARE_MINE: i32 = 3;
/// `VantomDominion`'s Slippery in an Elite room and in any other: `ldc.i4.2`
/// / `ldc.i4.1` (`<AfterRoomEntered>d__2::MoveNext` RVA `0x3cfa4c` IL_009c,
/// IL_00ac).
pub const VANTOM_SLIPPERY_ELITE: i32 = 2;
/// See [`VANTOM_SLIPPERY_ELITE`]; also the amount an enemy added later takes
/// (`<AfterCreatureAddedToCombat>d__3::MoveNext` RVA `0x3cf8f8` IL_00a3,
/// `Decimal.One`).
pub const VANTOM_SLIPPERY: i32 = 1;
/// `InsatiableDominionPower::get_DisplayAmount` (RVA `0xad9a0`): `2 +
/// TurnNumber` (IL_000c, IL_003b-IL_004d). `RefreshDamage` (RVA `0xada26`)
/// writes it to the power's `Damage` var when applied and at each player
/// `AfterSideTurnStart` (RVA `0xada0f`).
pub const INSATIABLE_BASE_DAMAGE: i32 = 2;

/// `WaterfallGiantDominion::GetExplosiveAmount` (RVA `0xe3610`):
///
/// * `encounter.MonstersWithSlots.Count > 1` -> 3 (IL_000c-IL_001a);
/// * else `encounter.IsWeak` -> 4 (IL_001e-IL_0026);
/// * else `encounter.RoomType == Elite (2)` -> 7 (IL_002a-IL_0033);
/// * else 5 (IL_0037).
///
/// `monsters_with_slots` is the encounter's generated roster size, not the
/// living count: `get_MonstersWithSlots` is what `GenerateMonstersWithSlots`
/// stored when the room was built.
pub const fn explosive_amount(monsters_with_slots: usize, is_weak: bool, is_elite: bool) -> i32 {
    if monsters_with_slots > 1 {
        3
    } else if is_weak {
        4
    } else if is_elite {
        7
    } else {
        5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_indices_round_trip() {
        for dominion in Dominion::ALL {
            assert_eq!(Dominion::from_name(dominion.as_str()), Some(dominion));
            assert_eq!(Dominion::from_index(dominion as u8), Some(dominion));
        }
        assert_eq!(Dominion::from_index(0), None);
        assert_eq!(Dominion::from_index(13), None);
        assert_eq!(Dominion::from_name(""), None);
    }

    #[test]
    fn the_twelve_bosses_each_name_their_own_dominion() {
        let bosses = [
            ("ENCOUNTER.AEONGLASS_BOSS", Dominion::Aeonglass),
            ("CEREMONIAL_BEAST_BOSS", Dominion::CeremonialBeast),
            ("ENCOUNTER.THE_INSATIABLE_BOSS", Dominion::Insatiable),
            ("ENCOUNTER.KAISER_CRAB_BOSS", Dominion::KaiserCrab),
            ("ENCOUNTER.THE_KIN_BOSS", Dominion::Kin),
            ("ENCOUNTER.KNOWLEDGE_DEMON_BOSS", Dominion::KnowledgeDemon),
            (
                "ENCOUNTER.LAGAVULIN_MATRIARCH_BOSS",
                Dominion::LagavulinMatriarch,
            ),
            ("ENCOUNTER.QUEEN_BOSS", Dominion::Queen),
            ("ENCOUNTER.SOUL_FYSH_BOSS", Dominion::SoulFysh),
            ("ENCOUNTER.TEST_SUBJECT_BOSS", Dominion::TestSubject),
            ("ENCOUNTER.VANTOM_BOSS", Dominion::Vantom),
            ("ENCOUNTER.WATERFALL_GIANT_BOSS", Dominion::WaterfallGiant),
        ];
        for (encounter, dominion) in bosses {
            assert_eq!(Dominion::from_boss_encounter(encounter), Some(dominion));
        }
        assert_eq!(
            Dominion::from_boss_encounter("ENCOUNTER.KNIGHTS_ELITE"),
            None
        );
    }

    #[test]
    fn explosive_amount_follows_the_four_arms() {
        assert_eq!(explosive_amount(2, true, true), 3);
        assert_eq!(explosive_amount(1, true, false), 4);
        assert_eq!(explosive_amount(1, false, true), 7);
        assert_eq!(explosive_amount(1, false, false), 5);
    }
}

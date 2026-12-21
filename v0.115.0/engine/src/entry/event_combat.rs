//! Event-started combats: the pre-combat half of the event (#3248).
//!
//! # Why the entry needs this
//!
//! Every root is built from the save the game writes when the player moves
//! onto a map node — before the room is entered. For a map combat that is the
//! state entering the fight. For a combat an **event** starts it is not: the
//! game first enters an `EventRoom`, runs the event's opening, and runs the
//! option the player picked, and only that option's body calls
//! `EventModel::EnterCombatWithoutExitingEvent` (`0x8068c`). Whatever the room
//! entry and the option did to the player happened after the save and before
//! the fight. The capture's decoded run (`--capture-run`) is the same pre-node
//! snapshot, so it does not help either.
//!
//! Before this module the entry built every event root from that snapshot and
//! admitted it. `ZU7KKADQBNCR` node 10 (Dense Vegetation) is the witness: the
//! Rest option heals before the fight, so native opens at 29 HP where the save
//! says 8, and the root was admitted anyway. That is an I5 hole — the root must
//! be exact or refused — and the census could only notice it after the fact,
//! at the capture's opening checkpoint.
//!
//! # The rule
//!
//! An event root is admitted only when [`EVENT_COMBATS`] names its encounter
//! with an IL-read option chain whose every pre-combat effect is modeled here.
//! Anything else refuses by name: an encounter the table does not know, an
//! option chain nobody read, a listener of a hook the chain fires, or a run
//! modifier. It is an explicit allow-list, not a blanket rule.
//!
//! # Which encounters an event starts
//!
//! Every generic instantiation of `EnterCombatWithoutExitingEvent<T>` inside
//! `MegaCrit.Sts2.Core.Models.Events` (a MethodSpec scan of the v0.111.0
//! assembly, sha256 `9cb4f1ad…`) names one of exactly the seven
//! `*_EVENT_ENCOUNTER` keys this crate registers:
//!
//! | event | option chain | call site |
//! |---|---|---|
//! | `BattlewornDummy` | `Setting1` / `Setting2` / `Setting3` | `0xc70c6` / `0xc70de` / `0xc70f6` IL_000d |
//! | `DenseVegetation` | `Rest` → `Fight` | `0xc8537` IL_0008 |
//! | `FakeMerchant` | `FoulPotionThrown` | `<FoulPotionThrown>d__23` `0x37c738` IL_014b |
//! | `TheLanternKey` | `KeepTheKey` → `Fight` | `0xd0320` IL_0052 |
//! | `PunchOff` | `TakeThem` → `Fight` | `0xcc278` IL_0054 |
//!
//! (`TheArchitect::get_CanonicalEncounter` names a `TheArchitectEventEncounter`
//! but never enters combat with it; the crate registers no such key, so it
//! would refuse here as an unknown event encounter anyway.)
//!
//! # What every event path shares: the room entry
//!
//! The `EventRoom` is entered through `Hook::BeforeRoomEntered` (`0x10484c`)
//! and `Hook::AfterRoomEntered` (`0x104898`) before any option runs, and the
//! opening models neither for an `EventRoom`. Rather than read each of their
//! bodies against an `EventRoom`, an event root refuses when the player holds
//! any model that overrides either hook ([`ROOM_ENTRY_LISTENERS`], the complete
//! override set in the assembly's MethodDef table), except the listeners whose
//! body is IL-read to return at a room-type guard the `EventRoom` fails
//! ([`EVENT_ROOM_INERT_LISTENERS`], #3351). `EventModel::BeforeEventStarted`
//! (`0x805d2`) and `AfterEventStarted` (`0x805d9`) are both a bare
//! `Task.CompletedTask`, so an event that does not override them adds nothing
//! there; only `FakeMerchant` and `PunchOff` of the five do.
//!
//! Run modifiers are hook listeners too (`Modifiers.Murderous` and `Terminal`
//! override `AfterRoomEntered`; `Modifiers.NightTerrors` overrides the rest-site
//! hooks). Every combat root first passes
//! [`crate::entry::modifiers::combat_gate`] (#3760), which settles the
//! modifiers whose hooks run inside a fight. An event root then applies a
//! second, wider rule here, because the event's room entry and option chain
//! raise hooks that table does not read (the rest-site heal `NightTerrors`
//! listens to is Dense Vegetation's): a modifier is admitted only when every
//! method it overrides is one the event path provably never calls
//! ([`EVENT_PATH_INERT_MODIFIER_OVERRIDES`], #3937), and refuses otherwise.

use crate::entry::deck::DeckEntry;
use crate::entry::refusal::EntryRefusal;

/// What an admitted event option does to the player before the fight.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreCombat {
    /// The option's body enters combat directly; nothing to apply.
    Nothing,
    /// `PlayerCmd::MimicRestSiteHeal` — see [`mimic_rest_site_heal`].
    MimicRestSiteHeal,
}

/// One event encounter's verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    Admitted(PreCombat),
    /// The option chain has a pre-combat effect this module does not model.
    Refused(&'static str),
}

/// One row of the allow-list.
#[derive(Clone, Copy, Debug)]
pub struct EventCombat {
    pub encounter: &'static str,
    /// The `EventModel` whose option starts the fight.
    pub event: &'static str,
    pub verdict: Verdict,
}

/// The allow-list: every registered event encounter, with the IL-read verdict
/// on the option chain that starts it.
///
/// * **Battleworn Dummy (V1-V3).** `BattlewornDummy::Setting1`/`2`/`3`
///   (`0xc70c6`/`0xc70de`/`0xc70f6`) are each `Encounter<T>`,
///   `Array.Empty<Reward>`, `EnterCombatWithoutExitingEvent` and return — no
///   effect on the player. `GenerateInitialOptions` (`0xc6f8c`) only writes the
///   three display HP `DynamicVars`. The event overrides neither start hook.
/// * **The Lantern Key (Mysterious Knight).** `KeepTheKey` (`0xd02e7`) only
///   sets the next page. `Fight` (`0xd0320`) builds the post-combat reward list
///   around `RunState::CreateCard<LanternKey>` (IL_003d; `RunState::CreateCard`
///   `0x4e904` is `ToMutable`, `AddCard`, `AfterCreated`, and `LanternKey` does
///   not override the no-op `CardModel::AfterCreated` `0x7d3aa`) and enters
///   combat at IL_0052. The card goes into a reward, never a combat pile.
/// * **Dense Vegetation.** `<Rest>d__8::MoveNext` (`0x37acb0`) calls
///   `PlayerCmd::MimicRestSiteHeal(owner, false)` at IL_002b, then only plays
///   audio and sets the page whose one option is `Fight` (`0xc8537`, enters
///   combat at IL_0008). `TrudgeOn` ends the event without a fight. Modeled by
///   [`mimic_rest_site_heal`].
/// * **Fake Merchant.** The fight starts from `<FoulPotionThrown>d__23`
///   (`0x37c738`, IL_014b): the player threw a Foul Potion at a merchant whose
///   stock `BeforeEventStarted` (`0xc94f8`) rolled on the event's RNG and which
///   they may have bought from first. Neither the potion spent nor any purchase
///   is in the pre-event save.
/// * **Punch Off (#3937).** The option chain is `TakeThem` → `Fight`, and
///   nothing in it or beside it touches the player:
///   - `AfterEventStarted` (`0xcc13b`) subscribes `OnRoomExited` to
///     `RunManager.RoomExited` (IL_0001-IL_0012), stores a new
///     `CancellationTokenSource` (IL_0018-IL_001d) and starts `PunchEachOther`
///     under `TaskHelper::RunSafely` (IL_0023-IL_0028).
///   - `<PunchEachOther>d__12::MoveNext` (`0x37e890`) is presentation to its
///     end: it reads the two layout enemies (`EventCombatSynchronizer::
///     get_CombatStateForLayout`, IL_0047/IL_0063), and loops
///     `CreatureCmd::TriggerAnim` (`Attack` IL_0106, `Hit` IL_01fd, and again
///     at IL_02dd/IL_03da), `Cmd::Wait` (IL_0166, IL_0260, IL_0340, IL_043d),
///     `VfxCmd::PlayOnCreatureCenter` (IL_01cb, IL_03a8) and
///     `NHitSparkVfx::Create` until the token is cancelled (IL_02c3,
///     IL_04a0). It calls no damage, power, card, relic, potion or RNG
///     command.
///   - `CalculateVars` (`0xcc1b3`) sets the Nab option's display gold from
///     `EventModel.Rng.NextInt(91, 99)` (IL_000c-IL_0020). That stream is the
///     event's own: `EventModel/<BeginEvent>d__28::MoveNext` builds it as
///     `new Rng(RunState.Rng.Seed + … + hash(Id.Entry))` (IL_0051-IL_0095), a
///     fresh generator and none of the run's streams.
///   - `TakeThem` (`0xcc220`) cancels the token (IL_000c-IL_0018) and sets the
///     page whose one option is `Fight` (IL_001d-IL_004a).
///   - `Fight` (`0xcc278`) builds a two-element reward list,
///     `new RelicReward(Owner)` (IL_002c-IL_0032) and
///     `new PotionReward(Owner)` (IL_0044-IL_004a), and enters combat with it
///     (IL_0051-IL_0054). Both one-argument constructors (`0x5d3ec`,
///     `0x5d264`) are `Reward::.ctor(player)` and `ret`: nothing is rolled or
///     granted until the rewards are offered after the fight.
///
///   The other option, `Nab` (`<Nab>d__14` `0x37e688`), ends the event with no
///   fight. The event overrides `get_IsShared` and `get_LayoutType` like the
///   Battleworn Dummy, whose roots the census certifies.
pub const EVENT_COMBATS: [EventCombat; 7] = [
    EventCombat {
        encounter: "ENCOUNTER.BATTLEWORN_DUMMY_EVENT_V1_ENCOUNTER",
        event: "BattlewornDummy",
        verdict: Verdict::Admitted(PreCombat::Nothing),
    },
    EventCombat {
        encounter: "ENCOUNTER.BATTLEWORN_DUMMY_EVENT_V2_ENCOUNTER",
        event: "BattlewornDummy",
        verdict: Verdict::Admitted(PreCombat::Nothing),
    },
    EventCombat {
        encounter: "ENCOUNTER.BATTLEWORN_DUMMY_EVENT_V3_ENCOUNTER",
        event: "BattlewornDummy",
        verdict: Verdict::Admitted(PreCombat::Nothing),
    },
    EventCombat {
        encounter: "ENCOUNTER.MYSTERIOUS_KNIGHT_EVENT_ENCOUNTER",
        event: "TheLanternKey",
        verdict: Verdict::Admitted(PreCombat::Nothing),
    },
    EventCombat {
        encounter: "ENCOUNTER.DENSE_VEGETATION_EVENT_ENCOUNTER",
        event: "DenseVegetation",
        verdict: Verdict::Admitted(PreCombat::MimicRestSiteHeal),
    },
    EventCombat {
        encounter: "ENCOUNTER.FAKE_MERCHANT_EVENT_ENCOUNTER",
        event: "FakeMerchant",
        verdict: Verdict::Refused(
            "the fight starts when a Foul Potion is thrown (<FoulPotionThrown>d__23 \
             0x37c738 IL_014b) at a merchant the player may have bought from first; \
             the spent potion and any purchase are not in the pre-event save",
        ),
    },
    EventCombat {
        encounter: "ENCOUNTER.PUNCH_OFF_EVENT_ENCOUNTER",
        event: "PunchOff",
        verdict: Verdict::Admitted(PreCombat::Nothing),
    },
];

/// The marker every event encounter key carries (`..._EVENT_ENCOUNTER`, or
/// `..._EVENT_V<n>_ENCOUNTER` for the Battleworn Dummy). A key with it that
/// [`EVENT_COMBATS`] does not name refuses rather than being taken for a map
/// combat; no map encounter key contains it.
const EVENT_ENCOUNTER_MARKER: &str = "_EVENT_";

/// Every model the v0.111.0 assembly declares an override of
/// `AbstractModel::BeforeRoomEntered` (`0x7a197`) or `AfterRoomEntered`
/// (`0x7a19e`) on, that a player can hold: `(IL type name, model id)`.
///
/// The two `Achievements` overrides only reset their own tracking fields
/// (`SkillIronclad1Achievement` `0xf4f65` stores `_cardsExhaustedThisCombat = 0`;
/// `SkillSilent1Achievement` `0xf5202` clears `_firstCardOnStack` and
/// `_slyCardsPlayed`), which no combat state reads, and
/// the power/monster overriders cannot exist outside combat, so they are not
/// listed. `Modifiers.Murderous`/`Terminal` are covered by the modifier rule.
pub const ROOM_ENTRY_LISTENERS: [(&str, &str); 34] = [
    ("BigMushroom", "RELIC.BIG_MUSHROOM"),
    ("BronzeScales", "RELIC.BRONZE_SCALES"),
    ("BurningSticks", "RELIC.BURNING_STICKS"),
    ("DataDisk", "RELIC.DATA_DISK"),
    ("DivineRight", "RELIC.DIVINE_RIGHT"),
    ("EmberTea", "RELIC.EMBER_TEA"),
    ("EternalFeather", "RELIC.ETERNAL_FEATHER"),
    ("FakeVenerableTeaSet", "RELIC.FAKE_VENERABLE_TEA_SET"),
    ("GhostSeed", "RELIC.GHOST_SEED"),
    ("Girya", "RELIC.GIRYA"),
    ("Gorget", "RELIC.GORGET"),
    ("LavaLamp", "RELIC.LAVA_LAMP"),
    ("LordsParasol", "RELIC.LORDS_PARASOL"),
    ("MawBank", "RELIC.MAW_BANK"),
    ("MealTicket", "RELIC.MEAL_TICKET"),
    ("Metronome", "RELIC.METRONOME"),
    ("OddlySmoothStone", "RELIC.ODDLY_SMOOTH_STONE"),
    ("Pantograph", "RELIC.PANTOGRAPH"),
    ("Permafrost", "RELIC.PERMAFROST"),
    ("PhilosophersStone", "RELIC.PHILOSOPHERS_STONE"),
    ("Planisphere", "RELIC.PLANISPHERE"),
    ("RedSkull", "RELIC.RED_SKULL"),
    ("RegalPillow", "RELIC.REGAL_PILLOW"),
    ("SilverCrucible", "RELIC.SILVER_CRUCIBLE"),
    ("SlingOfCourage", "RELIC.SLING_OF_COURAGE"),
    ("StoneCalendar", "RELIC.STONE_CALENDAR"),
    ("StoneCracker", "RELIC.STONE_CRACKER"),
    ("SwordOfJade", "RELIC.SWORD_OF_JADE"),
    ("ThrowingAxe", "RELIC.THROWING_AXE"),
    ("Vajra", "RELIC.VAJRA"),
    ("VelvetChoker", "RELIC.VELVET_CHOKER"),
    ("VenerableTeaSet", "RELIC.VENERABLE_TEA_SET"),
    ("WingedBoots", "RELIC.WINGED_BOOTS"),
    // `Cards.Dowsing::BeforeRoomEntered` (`0xde13c`): a deck card.
    ("Dowsing", "CARD.DOWSING"),
];

/// The [`ROOM_ENTRY_LISTENERS`] whose room-entry body is IL-read to be an
/// exact no-op on the `EventRoom` (#3351, #3353): `(IL type name, model id, the
/// room test its body fails on the `EventRoom`, or what an unguarded body
/// touches)`. The gate lets these through; every other listener still refuses.
///
/// IL read on the v0.111.0 DLL (sha256 `9cb4f1ad…`). Each relic declares only
/// `AfterRoomEntered` among the room-entry and combat-start hooks (its other
/// members are `get_Rarity`, `get_CanonicalVars`, `get_ExtraHoverTips` and the
/// constructor), and each `MoveNext` opens with the async resume test
/// (`IL_001b`, taken only on re-entry after an `await`) and then a room-type
/// guard whose failure `leave`s to `SetResult` with nothing done:
///
/// * `BronzeScales/<AfterRoomEntered>d__6::MoveNext` (`0x320b74`):
///   `room isinst CombatRoom` at `IL_0023`, `leave` at `IL_002a`; the
///   `ThornsPower` apply is after it (`IL_0067`).
/// * `OddlySmoothStone/<AfterRoomEntered>d__6::MoveNext` (`0x32bb9c`):
///   `isinst CombatRoom` at `IL_0023`, `leave` at `IL_002a`; the Dexterity
///   apply is at `IL_0062`.
/// * `Gorget/<AfterRoomEntered>d__6::MoveNext` (`0x326064`): `isinst
///   CombatRoom` at `IL_0023`, `leave` at `IL_002a`; the `PlatingPower` apply
///   is at `IL_0067`.
/// * `EternalFeather/<AfterRoomEntered>d__4::MoveNext` (`0x323ea8`): `isinst
///   RestSiteRoom` at `IL_0026`, `leave` at `IL_002d`; the heal is at
///   `IL_0093`. Dense Vegetation's rest (`PlayerCmd::MimicRestSiteHeal`)
///   enters no room, so it does not reach this body either.
///
/// `EventRoom` extends `AbstractRoom` directly (TypeDef `Extends`), so it is
/// neither a `CombatRoom` nor a `RestSiteRoom`, and all four bodies return at
/// the guard for the event's room entry.
///
/// The fight itself is then entered as an ordinary room.
/// `EventCombatSynchronizer::EnterCombat` (`0x6d3d8`) builds a `CombatRoom`
/// (`IL_021b`) and passes it to `RunManager::EnterRoomWithoutExitingCurrentRoom`
/// (`IL_02d7`), whose `MoveNext` (`0x30ca70`) calls `EnterRoomInternal`
/// (`IL_017c`). That is the same `<EnterRoomInternal>d__203::MoveNext`
/// (`0x30c7f4`) a map combat enters through `EnterRoom` (`0x30c2d8`,
/// `IL_0087`): `Hook::BeforeRoomEntered` at `IL_00c5`, then `room.Enter`.
/// `CombatRoom`'s `<EnterInternal>d__40::MoveNext` (`0x31078c`) calls
/// `StartCombat` at `IL_0109` on every path but the pre-finished one, and
/// `<StartCombat>d__46` fires `Hook::AfterRoomEntered` with the `CombatRoom`.
/// So the Thorns, Dexterity and Plating these relics apply at an event-started
/// fight are the ones the opening already seeds for every root
/// (`entry::opening`'s owner-state table), and Eternal Feather stays inert
/// there as it is for a map combat.
///
/// # The rest of the sweep (#3353)
///
/// Every other relic in [`ROOM_ENTRY_LISTENERS`] was read the same way. None of
/// them overrides `BeforeRoomEntered` (only `Cards.Dowsing` does), so the
/// `EventRoom` entry reaches only their `AfterRoomEntered`. The third column
/// names the room test the body fails on an `EventRoom`, or, for the four
/// unguarded bodies, what they touch.
///
/// **A `CombatRoom` guard** (`room isinst CombatRoom`, returning `Task.CompletedTask`
/// or `leave`-ing to `SetResult` on failure, before any write):
///
/// * `BurningSticks::AfterRoomEntered` (`0x91a9a`): `isinst` `IL_0002`, `ret`
///   `IL_000e`; the `WasUsedThisCombat`/`Status` writes follow.
/// * `DataDisk/<AfterRoomEntered>d__6::MoveNext` (`0x322798`): `IL_0023`,
///   `leave` `IL_002a`.
/// * `DivineRight/<AfterRoomEntered>d__4::MoveNext` (`0x3232c0`): `IL_0023`,
///   `leave` `IL_002a`; `GainStars` is at `IL_0045`.
/// * `EmberTea/<AfterRoomEntered>d__17::MoveNext` (`0x3239cc`): an
///   `IsUsedUp` exit (`IL_001e`, `leave` `IL_0025`), then `isinst` `IL_0030`,
///   `leave` `IL_0037`; `CombatsLeft` is only decremented after the apply
///   (`IL_00c8`).
/// * `GhostSeed::AfterRoomEntered` (`0x9453c`): `isinst` `IL_000d`, `ret`
///   `IL_0019`, before the `AllCards` walk.
/// * `Girya/<AfterRoomEntered>d__14::MoveNext` (`0x325a60`): a `TimesLifted > 0`
///   exit (`IL_0021`, `leave` `IL_0029`), then `isinst` `IL_0034`, `leave`
///   `IL_003b`.
/// * `Metronome::AfterRoomEntered` (`0x96d7f`): `isinst` `IL_0002`, `ret`
///   `IL_000e`, before `OrbsChanneled = 0`.
/// * `Permafrost::AfterRoomEntered` (`0x9931c`): `isinst` `IL_0002`, `ret`
///   `IL_000e`, before `ActivatedThisCombat = false`.
/// * `PhilosophersStone/<AfterRoomEntered>d__8::MoveNext` (`0x32dff0`):
///   `isinst` `IL_0026`, `leave` `IL_002d`.
/// * `RedSkull/<AfterRoomEntered>d__11::MoveNext` (`0x32f6bc`): `isinst`
///   `IL_0023`, `leave` `IL_002a`, before `ModifyStrengthIfNecessary`
///   (`IL_002d`). (Its `AfterCurrentHpChanged` still refuses Dense Vegetation's
///   rest heal through [`REST_HEAL_LISTENERS`].)
/// * `StoneCalendar::AfterRoomEntered` (`0x9befb`): `isinst` `IL_0002`, `ret`
///   `IL_000e`.
/// * `StoneCracker/<AfterRoomEntered>d__4::MoveNext` (`0x331b0c`): `isinst`
///   `IL_0026`, `leave` `IL_002d`, before the draw-pile upgrade.
/// * `SwordOfJade/<AfterRoomEntered>d__6::MoveNext` (`0x33207c`): `isinst`
///   `IL_0023`, `leave` `IL_002a`.
/// * `ThrowingAxe::AfterRoomEntered` (`0x9c79c`): `isinst` `IL_0002`, `ret`
///   `IL_000e`, before `UsedThisCombat = false`.
/// * `Vajra/<AfterRoomEntered>d__6::MoveNext` (`0x333abc`): `isinst`
///   `IL_0023`, `leave` `IL_002a`.
/// * `VelvetChoker::AfterRoomEntered` (`0x9d9ce`): `isinst` `IL_0002`, `ret`
///   `IL_000e`, before `_cardsPlayedThisTurn = 0`.
///
/// **Another room-type guard** the `EventRoom` fails:
///
/// * `FakeVenerableTeaSet::AfterRoomEntered` (`0x93823`) and
///   `VenerableTeaSet::AfterRoomEntered` (`0x9da89`): `isinst RestSiteRoom`
///   `IL_0002`, `ret` `IL_000e`, before `GainEnergyInNextCombat = true`.
/// * `LordsParasol::AfterRoomEntered` (`0x96644`): `isinst MerchantRoom`
///   `IL_000d`, `ret` `IL_001b`, before `PurchaseEverything`.
/// * `MealTicket/<AfterRoomEntered>d__5::MoveNext` (`0x32a63c`): an `IsDead`
///   exit (`IL_0028`, `leave` `IL_002f`), then `isinst MerchantRoom` `IL_003a`,
///   `leave` `IL_0041`, before the heal (`IL_0068`).
/// * `SilverCrucible::AfterRoomEntered` (`0x9b8b0`): `isinst TreasureRoom`
///   `IL_000d`, `brfalse` `IL_0012` to the `ret` at `IL_0024`, before
///   `TreasureRoomsEntered += 1`.
/// * `SlingOfCourage/<AfterRoomEntered>d__6::MoveNext` (`0x331284`):
///   `room.RoomType` `IL_0023` compared with `2` (`IL_0028`, `beq` `IL_0029`),
///   `leave` `IL_002b`. `EventRoom::get_RoomType` (`0x58e37`) is `ldc.i4.6`.
///
/// **No guard, and nothing the fight can see:**
///
/// * `Pantograph::AfterRoomEntered` (`0x98cb4`) sets `Status` (`IL_005c`) from
///   the owner's `IsDead` (`IL_0017`) and whether the boss point's parents
///   contain `CurrentMapPoint` (`IL_004e`). `RegalPillow::AfterRoomEntered`
///   (`0x9a5c0`) sets `Status` (`IL_000e`) to `room isinst RestSiteRoom`
///   (`IL_0003`). `RelicModel::get_Status` is read only by
///   `RelicModel::UpdateTexture`, `NRelicInventoryHolder::RefreshStatus` and
///   `PaelsFlesh` on its own instance (a whole-DLL call scan), so both writes
///   are display state. The fight's own `CombatRoom` entry reruns both bodies
///   anyway. (Regal Pillow's rest-heal hooks still refuse Dense Vegetation
///   through [`REST_HEAL_LISTENERS`].)
/// * `LavaLamp::AfterRoomEntered` (`0x95f87`) sets `TookDamageThisCombat =
///   false` (`IL_0003`) unconditionally. The fight's `CombatRoom` entry writes
///   the same `false` again before any combat hook runs, so the event's write
///   leaves no trace.
/// * `BigMushroom::AfterRoomEntered` (`0x90a9b`) calls `Grow` (`0x90ae5`):
///   `NCombatRoom::get_Instance` (`IL_0001`, returning at `IL_000a` when null)
///   and `NCreature::ScaleTo` (`IL_002e`). That is a scene-node scale and no
///   model state.
/// * `WingedBoots::AfterRoomEntered` (v0.114.0 RVA `0xa6f20`) increments
///   `_timesUsed` (`set_TimesUsed` RVA `0xa6ed8`), updating its `Rooms`
///   DynamicVar, display amount, and used-up status. That is map free-travel
///   state only — never read by any combat hook or state.
///
/// These stay refused, because their `EventRoom` body does something:
///
/// * `MawBank/<AfterRoomEntered>d__12::MoveNext` (`0x32a534`) gains gold
///   (`IL_0064`) when `room` is the run's `BaseRoom` (`IL_0028`/`IL_0033`),
///   which the `EventRoom` is.
/// * `Planisphere/<AfterRoomEntered>d__5::MoveNext` (`0x32e318`) heals
///   (`IL_009a`) when `CurrentMapPoint.PointType == 1` (`IL_004e`), the `?`
///   node an event is entered from.
/// * `Cards.Dowsing::BeforeRoomEntered` (`0xde13c`) counts rooms entered.
pub const EVENT_ROOM_INERT_LISTENERS: [(&str, &str, &str); 31] = [
    (
        "BigMushroom",
        "RELIC.BIG_MUSHROOM",
        "NCombatRoom visual only",
    ),
    ("BronzeScales", "RELIC.BRONZE_SCALES", "CombatRoom"),
    ("BurningSticks", "RELIC.BURNING_STICKS", "CombatRoom"),
    ("DataDisk", "RELIC.DATA_DISK", "CombatRoom"),
    ("DivineRight", "RELIC.DIVINE_RIGHT", "CombatRoom"),
    ("EmberTea", "RELIC.EMBER_TEA", "CombatRoom"),
    ("EternalFeather", "RELIC.ETERNAL_FEATHER", "RestSiteRoom"),
    (
        "FakeVenerableTeaSet",
        "RELIC.FAKE_VENERABLE_TEA_SET",
        "RestSiteRoom",
    ),
    ("GhostSeed", "RELIC.GHOST_SEED", "CombatRoom"),
    ("Girya", "RELIC.GIRYA", "CombatRoom"),
    ("Gorget", "RELIC.GORGET", "CombatRoom"),
    (
        "LavaLamp",
        "RELIC.LAVA_LAMP",
        "TookDamageThisCombat, rewritten at the CombatRoom entry",
    ),
    ("LordsParasol", "RELIC.LORDS_PARASOL", "MerchantRoom"),
    ("MealTicket", "RELIC.MEAL_TICKET", "MerchantRoom"),
    ("Metronome", "RELIC.METRONOME", "CombatRoom"),
    ("OddlySmoothStone", "RELIC.ODDLY_SMOOTH_STONE", "CombatRoom"),
    ("Pantograph", "RELIC.PANTOGRAPH", "Status (display only)"),
    ("Permafrost", "RELIC.PERMAFROST", "CombatRoom"),
    (
        "PhilosophersStone",
        "RELIC.PHILOSOPHERS_STONE",
        "CombatRoom",
    ),
    ("RedSkull", "RELIC.RED_SKULL", "CombatRoom"),
    ("RegalPillow", "RELIC.REGAL_PILLOW", "Status (display only)"),
    ("SilverCrucible", "RELIC.SILVER_CRUCIBLE", "TreasureRoom"),
    ("SlingOfCourage", "RELIC.SLING_OF_COURAGE", "RoomType 2"),
    ("StoneCalendar", "RELIC.STONE_CALENDAR", "CombatRoom"),
    ("StoneCracker", "RELIC.STONE_CRACKER", "CombatRoom"),
    ("SwordOfJade", "RELIC.SWORD_OF_JADE", "CombatRoom"),
    ("ThrowingAxe", "RELIC.THROWING_AXE", "CombatRoom"),
    ("Vajra", "RELIC.VAJRA", "CombatRoom"),
    ("VelvetChoker", "RELIC.VELVET_CHOKER", "CombatRoom"),
    ("VenerableTeaSet", "RELIC.VENERABLE_TEA_SET", "RestSiteRoom"),
    (
        "WingedBoots",
        "RELIC.WINGED_BOOTS",
        "map free-travel counter only (never read in combat)",
    ),
];

/// The [`ROOM_ENTRY_LISTENERS`] whose `EventRoom` body is IL-read and modeled
/// directly by [`hp_entering`]:
///
/// * `Planisphere` (`Planisphere/<AfterRoomEntered>d__4::MoveNext`, v0.114.0
///   RVA `0x37155c`): when `!Owner.Creature.IsDead` (IL_0020-IL_0032),
///   `CurrentMapPoint?.PointType == Unknown` (IL_0037-IL_005b), and
///   `CurrentRoomCount <= 1` (IL_0060-IL_0073), calls `CreatureCmd::Heal(5)`
///   (IL_007e-IL_009a; `Planisphere::get_CanonicalVars` `0xa1fb6` is
///   `HealVar(5m)`). Its heal runs on `EventRoom` entry (`CurrentRoomCount ==
///   1`, outside combat, so `RedSkull::AfterCurrentHpChanged` `0x3728c4`,
///   `MeatOnTheBone::AfterCurrentHpChanged` `0x9f258`, and
///   `Wuppy::AfterCurrentHpChanged` `0xa734b` are all no-ops) and does not
///   re-fire when the event enters the `CombatRoom` (`CurrentRoomCount == 2`).
pub const EVENT_ROOM_MODELED_LISTENERS: [(&str, &str, &str); 1] = [(
    "Planisphere",
    "RELIC.PLANISPHERE",
    "heals 5 on an unknown (?) map point",
)];

/// `Planisphere`'s `Heal` var (`Planisphere::get_CanonicalVars`, v0.114.0 RVA
/// `0xa1fb6` IL_0001 `ldc.i4.5`).
pub const PLANISPHERE_HEAL: i64 = 5;

/// The [`ROOM_ENTRY_LISTENERS`] whose `EventRoom` body is IL-read to act
/// (#3353) and is not yet modeled here, with what it does; see
/// [`EVENT_ROOM_INERT_LISTENERS`] and [`EVENT_ROOM_MODELED_LISTENERS`].
/// Together the three tables partition [`ROOM_ENTRY_LISTENERS`].
pub const EVENT_ROOM_ACTIVE_LISTENERS: [(&str, &str, &str); 2] = [
    ("MawBank", "RELIC.MAW_BANK", "gains gold on the BaseRoom"),
    ("Dowsing", "CARD.DOWSING", "counts rooms entered"),
];

/// Whether `id` is a room-entry listener the `EventRoom` entry leaves
/// untouched ([`EVENT_ROOM_INERT_LISTENERS`]).
fn inert_on_event_room(id: &str) -> bool {
    EVENT_ROOM_INERT_LISTENERS
        .iter()
        .any(|(_, inert, _)| *inert == id)
}

/// Whether `id` is a room-entry listener modeled by [`hp_entering`]
/// ([`EVENT_ROOM_MODELED_LISTENERS`]).
fn modeled_on_event_room(id: &str) -> bool {
    EVENT_ROOM_MODELED_LISTENERS
        .iter()
        .any(|(_, modeled, _)| *modeled == id)
}

/// Every model the assembly declares an override of a hook that
/// `PlayerCmd::MimicRestSiteHeal` reaches: `(IL type name, model id, hook)`.
///
/// The chain, all read for this module:
///
/// * `<MimicRestSiteHeal>d__16::MoveNext` (`0x3eedc4`) calls
///   `HealRestSiteOption::ExecuteRestSiteHeal(player, true)` at IL_002a.
/// * `<ExecuteRestSiteHeal>d__13::MoveNext` (`0x3d841c`): `CreatureCmd::Heal`
///   with `HealRestSiteOption::GetHealAmount` (IL_0036/IL_003c), then
///   `Hook::AfterRestSiteHeal` (IL_00ad), then `Hook::ModifyRestSiteHealRewards`
///   into a fresh list (IL_0125) and `RewardsCmd::OfferCustom` on it (IL_0132).
/// * `GetHealAmount` (`0x11533a`) is `Hook::ModifyRestSiteHealAmount` over
///   `GetBaseHealAmount` (`0x1154ea`, `MaxHp * 0.3m`).
/// * `<Heal>d__20::MoveNext` (`0x3eb4b0`) heals through
///   `Creature::HealInternal` (IL_00f5) and ends in `Hook::AfterCurrentHpChanged`
///   (IL_0549).
/// * `OfferCustom` (`<OfferCustom>d__1` `0x3f1694`) offers a `RewardsSet` whose
///   `GenerateWithoutOffering` (`<GenerateWithoutOffering>d__32`) runs
///   `Hook::ModifyRewards` (IL_0092) and `Hook::AfterModifyingRewards`
///   (IL_00ed) even over a custom list.
///
/// Every other listener of those six hooks refuses: its effect is either a player
/// choice the pre-event save cannot see (Tiny Mailbox's two `PotionReward`s,
/// `TryModifyRestSiteHealRewards` `0x9c88a` IL_000e/IL_001a, taken or not on a
/// rewards screen) or a body nobody ported here.
///
/// One override of those hooks is not listed, because its body is read to
/// return before any write on this path (#3937). `LavaRock::TryModifyRewards`
/// (`0x960f8`) returns `false` unless the player is its owner (IL_000c-IL_0016)
/// and the room is non-null with `RoomType == 3` (IL_0017-IL_002c), and only
/// past that does it test the act, read `HasTriggered` or add a reward. The
/// room `RewardsSet` hands the hook for the rest's custom rewards is the
/// event's or none: `EventRoom::get_RoomType` (`0x58e37`) is `ldc.i4.6`. So
/// the body returns at the room test with `HasTriggered` untouched, and the
/// relic's fight is the one the save describes.
///
/// Regal Pillow's two overrides, `ModifyRestSiteHealAmount` and
/// `AfterRestSiteHeal`, are not listed either: [`mimic_rest_site_heal`] ports
/// both (#4106).
pub const REST_HEAL_LISTENERS: [(&str, &str, &str); 10] = [
    (
        "StoneHumidifier",
        "RELIC.STONE_HUMIDIFIER",
        "AfterRestSiteHeal",
    ),
    (
        "DreamCatcher",
        "RELIC.DREAM_CATCHER",
        "TryModifyRestSiteHealRewards",
    ),
    (
        "TinyMailbox",
        "RELIC.TINY_MAILBOX",
        "TryModifyRestSiteHealRewards",
    ),
    (
        "MeatOnTheBone",
        "RELIC.MEAT_ON_THE_BONE",
        "AfterCurrentHpChanged",
    ),
    ("RedSkull", "RELIC.RED_SKULL", "AfterCurrentHpChanged"),
    (
        "AmethystAubergine",
        "RELIC.AMETHYST_AUBERGINE",
        "TryModifyRewards",
    ),
    ("BlackStar", "RELIC.BLACK_STAR", "TryModifyRewards"),
    ("PrayerWheel", "RELIC.PRAYER_WHEEL", "TryModifyRewards"),
    ("WhiteStar", "RELIC.WHITE_STAR", "TryModifyRewards"),
    (
        "WongosMysteryTicket",
        "RELIC.WONGOS_MYSTERY_TICKET",
        "TryModifyRewards",
    ),
];

/// The `ModifierModel` overrides an event root admits (#3937): methods no
/// part of an admitted event path calls, each by its callers in the v0.111.0
/// assembly (a whole-DLL scan for `call`/`callvirt`/`ldftn` of the name).
///
/// * `GenerateNeowOption`: only `Neow::GenerateInitialOptions`. The Neow
///   event starts no fight.
/// * `get_ClearsPlayerDeck`: `ModifierModel::OnRunCreated` and one static
///   lambda of the custom-run setup; both run when the run is created.
/// * `ModifyGeneratedMap`: `Hook::ModifyGeneratedMap`, raised only by
///   `RunManager/<GenerateMap>d__188::MoveNext` (`0x30d3dc`, IL_0169), at act
///   entry.
/// * `ModifyCardRewardCreationOptions`: `Hook` RVA `0x104f6c`, raised only by
///   `CardFactory::CreateForReward` (`0x112b10`, IL_001a) and
///   `ScrollBoxes::GenerateRandomBundles` (`0x9adbc`). `CreateForReward`'s
///   callers are `CardReward::Populate`, `LastingCandy::
///   TryModifyCardRewardOptions`, seven relic `AfterObtained` bodies, the
///   Neow-option modifiers' `ObtainCards`/`ChooseCards`, and five event
///   options (`ShareKnowledge`, `FriedEel`, `Study`, `TouchCore`, `Gorge`),
///   none of them an option of an event in [`EVENT_COMBATS`]. No admitted
///   chain offers a `CardReward` before its fight: the Battleworn Dummy enters
///   with `Array.Empty<Reward>`, the Lantern Key's reward is built around
///   `RunState::CreateCard`, Punch Off's two rewards are a relic and a potion,
///   and Dense Vegetation's rest offers only what a
///   [`REST_HEAL_LISTENERS`] relic adds, each of which refuses.
///
/// * `AfterActEntered`: raised only by `RunManager/<EnterAct>` at act entry
///   (`CursedRun::AfterActEntered` v0.114.0 RVA `0xd1e1c`).
/// * `ModifyMerchantCardPool`: raised only by `CardFactory::CreateForMerchant`
///   (`CharacterCards::ModifyMerchantCardPool` v0.114.0 RVA `0xd1d28`).
///
/// A modifier that overrides anything else keeps the refusal unless it is
/// explicitly IL-audited as a room-guarded no-op on `EventRoom` in
/// [`EVENT_PATH_INERT_MODIFIERS`]:
///
/// * `MURDEROUS`: `Murderous/<AfterRoomEntered>d__1::MoveNext` (v0.114.0 RVA
///   `0x3c042c`) opens with `room isinst CombatRoom` (`IL_001c`) and `leave`s
///   untouched on `EventRoom` (`IL_0025`); its `CombatRoom` body and
///   `AfterCreatureAddedToCombat` (`0xd21b7`) are already modeled by the
///   opening and engine.
/// * `VINTAGE`: `Vintage::TryModifyRewardsLate` (v0.114.0 RVA `0xd2504`) opens
///   with `room isinst CombatRoom` (`IL_000d`) and returns `false` untouched on
///   `EventRoom` or null (`IL_0016-IL_0017`).
pub const EVENT_PATH_INERT_MODIFIER_OVERRIDES: [&str; 6] = [
    "AfterActEntered",
    "GenerateNeowOption",
    "ModifyCardRewardCreationOptions",
    "ModifyGeneratedMap",
    "ModifyMerchantCardPool",
    "get_ClearsPlayerDeck",
];

/// Modifiers whose overrides include hooks fired on the event path
/// (`AfterRoomEntered`, `TryModifyRewardsLate`), IL-audited above to guard on
/// `isinst CombatRoom` and therefore act as exact no-ops on the `EventRoom`.
pub const EVENT_PATH_INERT_MODIFIERS: [&str; 2] = ["MURDEROUS", "VINTAGE"];

/// Whether a run modifier is inert on every admitted event path: a row of
/// [`crate::entry::modifiers::RUN_MODIFIERS`] whose every override is in
/// [`EVENT_PATH_INERT_MODIFIER_OVERRIDES`], or an explicitly IL-audited
/// room-guarded modifier in [`EVENT_PATH_INERT_MODIFIERS`]. A modifier the
/// table does not know is not inert (the combat gate has already refused it by
/// then).
fn modifier_inert_on_event_path(id: &str) -> bool {
    crate::entry::modifiers::run_modifier(id).is_some_and(|row| {
        EVENT_PATH_INERT_MODIFIERS.contains(&row.entry)
            || row
                .overrides
                .iter()
                .all(|name| EVENT_PATH_INERT_MODIFIER_OVERRIDES.contains(name))
    })
}

/// The event-combat facts the gate reads.
#[derive(Clone, Copy, Debug)]
pub struct EventRootFacts<'a> {
    pub relics: &'a [String],
    pub deck: &'a [DeckEntry],
    pub modifiers: &'a [String],
    pub hp: i64,
    pub max_hp: i64,
    pub map_point_type: Option<&'a str>,
}

/// The row [`EVENT_COMBATS`] holds for an encounter, `Ok(None)` for a map
/// combat, and a refusal for an event encounter the table does not name.
pub fn event_combat(encounter_id: &str) -> Result<Option<&'static EventCombat>, EntryRefusal> {
    if let Some(row) = EVENT_COMBATS
        .iter()
        .find(|row| row.encounter == encounter_id)
    {
        return Ok(Some(row));
    }
    if encounter_id.contains(EVENT_ENCOUNTER_MARKER) {
        return Err(EntryRefusal::EventCombatPathNotModeled {
            encounter: encounter_id.to_string(),
            event: "<unregistered>",
            reason: "no event option chain for this encounter has been read",
        });
    }
    Ok(None)
}

/// The HP entering the fight: the save's HP for a map combat, or the HP after
/// the admitted event option's pre-combat effect, or a named refusal.
pub fn hp_entering(encounter_id: &str, facts: &EventRootFacts<'_>) -> Result<i64, EntryRefusal> {
    let Some(row) = event_combat(encounter_id)? else {
        return Ok(facts.hp);
    };
    let pre_combat = match row.verdict {
        Verdict::Refused(reason) => {
            return Err(EntryRefusal::EventCombatPathNotModeled {
                encounter: encounter_id.to_string(),
                event: row.event,
                reason,
            });
        }
        Verdict::Admitted(pre_combat) => pre_combat,
    };
    let acting: Vec<String> = facts
        .modifiers
        .iter()
        .filter(|id| !modifier_inert_on_event_path(id))
        .cloned()
        .collect();
    if !acting.is_empty() {
        return Err(EntryRefusal::EventCombatRunModifiers {
            encounter: encounter_id.to_string(),
            modifiers: acting,
        });
    }
    let held = |id: &str| {
        facts.relics.iter().any(|relic| relic == id) || facts.deck.iter().any(|card| card.id == id)
    };
    if let Some((_, id)) = ROOM_ENTRY_LISTENERS
        .iter()
        .find(|(_, id)| held(id) && !inert_on_event_room(id) && !modeled_on_event_room(id))
    {
        return Err(EntryRefusal::EventCombatListenerNotModeled {
            encounter: encounter_id.to_string(),
            listener: (*id).to_string(),
            hook: "BeforeRoomEntered/AfterRoomEntered on the EventRoom",
        });
    }
    let mut hp = facts.hp;
    let planispheres = facts
        .relics
        .iter()
        .filter(|relic| relic.as_str() == "RELIC.PLANISPHERE")
        .count();
    if planispheres > 0 {
        match facts.map_point_type {
            Some("unknown") => {
                if hp > 0 {
                    let heal = i64::try_from(planispheres)
                        .unwrap_or(i64::MAX)
                        .saturating_mul(PLANISPHERE_HEAL);
                    hp = hp.saturating_add(heal).min(facts.max_hp);
                }
            }
            Some(_) => {}
            None => {
                return Err(EntryRefusal::EventCombatListenerNotModeled {
                    encounter: encounter_id.to_string(),
                    listener: "RELIC.PLANISPHERE".to_string(),
                    hook: "AfterRoomEntered on the EventRoom (map point type unknown)",
                });
            }
        }
    }
    match pre_combat {
        PreCombat::Nothing => Ok(hp),
        PreCombat::MimicRestSiteHeal => {
            if let Some((_, id, hook)) = REST_HEAL_LISTENERS.iter().find(|(_, id, _)| held(id)) {
                return Err(EntryRefusal::EventCombatListenerNotModeled {
                    encounter: encounter_id.to_string(),
                    listener: (*id).to_string(),
                    hook,
                });
            }
            Ok(mimic_rest_site_heal(hp, facts.max_hp, facts.relics))
        }
    }
}

/// `RegalPillow`'s `Heal` var: `get_CanonicalVars` (`0x9a4d7`) builds
/// `new HealVar(15m)` (`ldc.i4.s 15` at IL_0001).
pub const REGAL_PILLOW_HEAL: i64 = 15;

/// `PlayerCmd::MimicRestSiteHeal` with no listener of any hook it reaches
/// (see [`REST_HEAL_LISTENERS`] for the chain) other than Regal Pillow's.
///
/// The amount is `HealRestSiteOption::GetHealAmount` (`0x11533a`):
/// `Hook::ModifyRestSiteHealAmount(runState, creature, GetBaseHealAmount(creature))`
/// on the player's own creature (IL_0001-IL_0018). `GetBaseHealAmount`
/// (`0x1154ea`) is `(decimal)MaxHp * new decimal(3, 0, 0, false, 1)` —
/// `0.3m`, exact in decimal. `Hook::ModifyRestSiteHealAmount` (`0x105d04`)
/// folds the amount through each `IterateHookListeners(null)` listener's
/// override (IL_000c-IL_0042), and does nothing after the walk.
///
/// The one listener of it a player can hold is
/// `RegalPillow::ModifyRestSiteHealAmount` (`0x9a4ea`). It returns the amount
/// unchanged unless the creature's `Player` (IL_0001-IL_000d) or `PetOwner`
/// (IL_000f-IL_001b) is its owner, and otherwise returns
/// `amount + DynamicVars.Heal.BaseValue` (IL_001f-IL_0035), that is
/// [`REGAL_PILLOW_HEAL`]. The creature here is the owner's own, so the
/// `Player` test passes and the `PetOwner` arm is never reached. Each held
/// copy is its own listener and adds its own 15; addition commutes, so the
/// walk's order does not matter. The other override, `Modifiers.NightTerrors`
/// (`0xc669c`), is a run modifier, which [`hp_entering`] refuses before this
/// runs.
///
/// Regal Pillow's `AfterRestSiteHeal` (`0x9a520`) is display only. For the
/// owner it calls `RelicModel::Flash` (IL_0011) and `set_Status(0)`
/// (IL_0018). `Flash` (`0x84709`) only invokes the `Flashed` event, and a
/// whole-DLL `add_Flashed` scan finds two subscribers for a relic:
/// `Player::AddRelicInternal`'s `OnRelicFlashed` (`0x117b9c`, `SfxCmd::Play`
/// and an `NRelicFlashVfx` per creature) and `NRelicInventoryHolder`.
/// `set_Status` (`0x846c2`) stores `_status` and raises `StatusChanged`, which
/// only `NRelicInventoryHolder::OnModelChanged` subscribes to. Neither
/// reaches combat state.
///
/// `CreatureCmd::Heal` (`<Heal>d__20` `0x3eb4b0`) hands it to
/// `Creature::HealInternal` (`0x11d6dc`), which calls
/// `SetCurrentHpInternal((decimal)CurrentHp + amount)`, and
/// `SetCurrentHpInternal` (`0x11d734`) stores
/// `(int)Math.Min(value, (decimal)MaxHp)`. `decimal -> int` truncates toward
/// zero, and every term is non-negative, so the new HP is
/// `min(hp + floor(3 * max_hp / 10), max_hp)` in integers.
///
/// The `IsEnding`/`!IsPlayer` early return (IL_0041-IL_005f) cannot fire for
/// the player outside combat.
pub fn mimic_rest_site_heal(hp: i64, max_hp: i64, relics: &[String]) -> i64 {
    let pillows = relics
        .iter()
        .filter(|id| *id == "RELIC.REGAL_PILLOW")
        .count() as i64;
    (hp + (3 * max_hp) / 10 + pillows * REGAL_PILLOW_HEAL).min(max_hp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{CardId, EncounterId, RelicId};

    fn facts<'a>(
        relics: &'a [String],
        deck: &'a [DeckEntry],
        modifiers: &'a [String],
    ) -> EventRootFacts<'a> {
        EventRootFacts {
            relics,
            deck,
            modifiers,
            hp: 8,
            max_hp: 70,
            map_point_type: Some("unknown"),
        }
    }

    fn card(id: &str) -> DeckEntry {
        DeckEntry {
            id: id.to_string(),
            upgrade_level: 0,
            props: None,
            enchantment: None,
            enchant_amount: None,
        }
    }

    const DV: &str = "ENCOUNTER.DENSE_VEGETATION_EVENT_ENCOUNTER";
    const BW2: &str = "ENCOUNTER.BATTLEWORN_DUMMY_EVENT_V2_ENCOUNTER";
    const KNIGHT: &str = "ENCOUNTER.MYSTERIOUS_KNIGHT_EVENT_ENCOUNTER";
    const PUNCH: &str = "ENCOUNTER.PUNCH_OFF_EVENT_ENCOUNTER";

    fn class(result: Result<i64, EntryRefusal>) -> &'static str {
        result.expect_err("the event root refuses").class()
    }

    #[test]
    fn every_registered_event_encounter_is_on_the_allow_list() {
        let registered: Vec<String> = EncounterId::NAMES
            .iter()
            .filter(|name| name.contains(EVENT_ENCOUNTER_MARKER))
            .map(|name| format!("ENCOUNTER.{name}"))
            .collect();
        let mut listed: Vec<String> = EVENT_COMBATS
            .iter()
            .map(|row| row.encounter.to_string())
            .collect();
        listed.sort();
        let mut registered = registered;
        registered.sort();
        assert_eq!(listed, registered);
    }

    fn snake(il: &str) -> String {
        let mut out = String::new();
        for (index, ch) in il.chars().enumerate() {
            if ch.is_ascii_uppercase() && index > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_uppercase());
        }
        out
    }

    #[test]
    fn every_listener_id_is_its_il_type_name_and_a_known_model() {
        for (il, id) in ROOM_ENTRY_LISTENERS {
            let (category, name) = id.split_once('.').unwrap();
            assert_eq!(name, snake(il), "{il}");
            match category {
                "RELIC" => assert!(RelicId::from_str(id).is_some(), "{id}"),
                "CARD" => assert!(CardId::from_str(name).is_some(), "{id}"),
                other => panic!("unexpected category {other}"),
            }
        }
        for (il, id, _) in REST_HEAL_LISTENERS {
            assert_eq!(id.strip_prefix("RELIC.").unwrap(), snake(il), "{il}");
            assert!(RelicId::from_str(id).is_some(), "{id}");
        }
    }

    #[test]
    fn a_map_combat_keeps_the_saved_hp() {
        let relics = ["RELIC.TINY_MAILBOX".to_string()];
        let modifiers = ["MODIFIER.X".to_string()];
        assert_eq!(
            hp_entering("ENCOUNTER.TOADPOLES_WEAK", &facts(&relics, &[], &modifiers)),
            Ok(8)
        );
    }

    #[test]
    fn an_unregistered_event_encounter_refuses_by_name() {
        let refusal = hp_entering(
            "ENCOUNTER.THE_ARCHITECT_EVENT_ENCOUNTER",
            &facts(&[], &[], &[]),
        )
        .expect_err("refuses");
        assert_eq!(refusal.class(), "event_combat_path_not_modeled");
        assert!(refusal.to_string().contains("<unregistered>"));
    }

    #[test]
    fn a_direct_option_admits_the_saved_hp() {
        for encounter in [
            "ENCOUNTER.BATTLEWORN_DUMMY_EVENT_V1_ENCOUNTER",
            BW2,
            "ENCOUNTER.BATTLEWORN_DUMMY_EVENT_V3_ENCOUNTER",
            KNIGHT,
            // #3937: Punch Off's chain was read to the end.
            PUNCH,
        ] {
            assert_eq!(
                hp_entering(encounter, &facts(&[], &[], &[])),
                Ok(8),
                "{encounter}"
            );
        }
    }

    #[test]
    fn an_unread_option_chain_refuses_by_name() {
        let refusal = hp_entering(
            "ENCOUNTER.FAKE_MERCHANT_EVENT_ENCOUNTER",
            &facts(&[], &[], &[]),
        )
        .expect_err("refuses");
        assert_eq!(refusal.class(), "event_combat_path_not_modeled");
        assert!(refusal.to_string().contains("FakeMerchant"));
        // The one refused chain left in the table.
        let refused: Vec<&str> = EVENT_COMBATS
            .iter()
            .filter(|row| matches!(row.verdict, Verdict::Refused(_)))
            .map(|row| row.event)
            .collect();
        assert_eq!(refused, ["FakeMerchant"]);
    }

    /// #3937: Punch Off shares every event path's room-entry rule. A listener
    /// whose `EventRoom` body acts still refuses it, and one whose body
    /// returns at its room guard does not.
    #[test]
    fn punch_off_keeps_the_room_entry_rule() {
        for (_, id, _) in EVENT_ROOM_ACTIVE_LISTENERS {
            let (relics, deck) = holding(id);
            let refusal = hp_entering(PUNCH, &facts(&relics, &deck, &[])).expect_err("refuses");
            assert_eq!(refusal.class(), "event_combat_listener_not_modeled");
            assert!(refusal.to_string().contains(id), "{id}");
        }
        let inert: Vec<String> = EVENT_ROOM_INERT_LISTENERS
            .iter()
            .map(|(_, id, _)| id.to_string())
            .collect();
        assert_eq!(hp_entering(PUNCH, &facts(&inert, &[], &[])), Ok(8));
        // The rest-heal listeners are Dense Vegetation's alone.
        let mailbox = ["RELIC.TINY_MAILBOX".to_string()];
        assert_eq!(hp_entering(PUNCH, &facts(&mailbox, &[], &[])), Ok(8));
    }

    #[test]
    fn a_run_modifier_refuses_an_event_root() {
        let modifiers = ["MODIFIER.NIGHT_TERRORS".to_string()];
        assert_eq!(
            class(hp_entering(DV, &facts(&[], &[], &modifiers))),
            "event_combat_run_modifiers"
        );
        assert_eq!(
            class(hp_entering(BW2, &facts(&[], &[], &modifiers))),
            "event_combat_run_modifiers"
        );
    }

    /// #3937: the modifiers an event root admits are exactly those whose
    /// every override is a method the event path never calls. The expected
    /// set is spelled out so a new override on any row, or a new name in the
    /// list, has to move this test.
    #[test]
    fn an_event_root_admits_exactly_the_modifiers_with_no_event_path_hook() {
        let admitted: Vec<&str> = crate::entry::modifiers::RUN_MODIFIERS
            .iter()
            .filter(|row| modifier_inert_on_event_path(row.entry))
            .map(|row| row.entry)
            .collect();
        assert_eq!(
            admitted,
            [
                "ALL_STAR",
                "BIG_GAME_HUNTER",
                "CHARACTER_CARDS",
                "CURSED_RUN",
                "DEPRECATED_MODIFIER",
                "DRAFT",
                "INSANITY",
                "MURDEROUS",
                "SEALED_DECK",
                "SPECIALIZED",
                "VINTAGE",
            ]
        );
        assert!(EVENT_PATH_INERT_MODIFIER_OVERRIDES.is_sorted());
        assert!(EVENT_PATH_INERT_MODIFIERS.is_sorted());
        for row in crate::entry::modifiers::RUN_MODIFIERS {
            // Both spellings, on a direct option and on the rest path.
            for id in [row.entry.to_string(), format!("MODIFIER.{}", row.entry)] {
                let modifiers = [id.clone()];
                let direct = hp_entering(BW2, &facts(&[], &[], &modifiers));
                let rest = hp_entering(DV, &facts(&[], &[], &modifiers));
                if admitted.contains(&row.entry) {
                    assert_eq!(direct, Ok(8), "{id}");
                    assert_eq!(rest, Ok(29), "{id}");
                } else {
                    assert_eq!(class(direct), "event_combat_run_modifiers", "{id}");
                    assert_eq!(class(rest), "event_combat_run_modifiers", "{id}");
                }
            }
        }
        // A modifier the table has never read is not inert.
        assert!(!modifier_inert_on_event_path("MODIFIER.NOT_READ"));
        // The daily run of #3756 whose event fight this admits, and the same
        // run beside one acting modifier: the refusal names only that one.
        let daily = [
            "MODIFIER.ALL_STAR".to_string(),
            "MODIFIER.SEALED_DECK".to_string(),
            "MODIFIER.BIG_GAME_HUNTER".to_string(),
        ];
        assert_eq!(
            hp_entering(
                "ENCOUNTER.BATTLEWORN_DUMMY_EVENT_V3_ENCOUNTER",
                &facts(&[], &[], &daily)
            ),
            Ok(8)
        );
        let mut mixed = daily.to_vec();
        mixed.push("MODIFIER.MIDAS".to_string());
        let refusal = hp_entering(BW2, &facts(&[], &[], &mixed)).expect_err("refuses");
        let detail = refusal.to_string();
        assert!(detail.contains("MODIFIER.MIDAS"), "{detail}");
        assert!(!detail.contains("ALL_STAR"), "{detail}");
    }

    /// #3937: Lava Rock's `TryModifyRewards` returns at its room test on the
    /// rest's custom rewards, so it does not refuse Dense Vegetation; the
    /// reward listeners nobody read still do.
    #[test]
    fn lava_rock_does_not_refuse_dense_vegetation() {
        let relics = [
            "RELIC.BURNING_BLOOD".to_string(),
            "RELIC.LAVA_ROCK".to_string(),
        ];
        assert_eq!(hp_entering(DV, &facts(&relics, &[], &[])), Ok(29));
        assert!(
            !REST_HEAL_LISTENERS
                .iter()
                .any(|(_, id, _)| *id == "RELIC.LAVA_ROCK")
        );
        for other in ["RELIC.BLACK_STAR", "RELIC.WHITE_STAR", "RELIC.PRAYER_WHEEL"] {
            let relics = [other.to_string()];
            assert_eq!(
                class(hp_entering(DV, &facts(&relics, &[], &[]))),
                "event_combat_listener_not_modeled",
                "{other}"
            );
        }
    }

    /// The relics and deck that hold one listener (a card goes in the deck).
    fn holding(id: &str) -> (Vec<String>, Vec<DeckEntry>) {
        if id.starts_with("CARD.") {
            (vec!["RELIC.BURNING_BLOOD".to_string()], vec![card(id)])
        } else {
            (
                vec!["RELIC.BURNING_BLOOD".to_string(), id.to_string()],
                vec![],
            )
        }
    }

    /// Each listener whose `EventRoom` body acts (#3353) refuses every
    /// admitted event, naming itself.
    #[test]
    fn a_room_entry_listener_refuses_every_admitted_event() {
        for (_, id, _) in EVENT_ROOM_ACTIVE_LISTENERS {
            let (relics, deck) = holding(id);
            for encounter in [BW2, KNIGHT, DV] {
                let refusal =
                    hp_entering(encounter, &facts(&relics, &deck, &[])).expect_err("refuses");
                assert_eq!(refusal.class(), "event_combat_listener_not_modeled");
                assert!(refusal.to_string().contains(id), "{id} on {encounter}");
            }
        }
    }

    /// #3353: every room-entry listener was read, and sits in exactly one of
    /// the inert, modeled, and active tables.
    #[test]
    fn the_inert_and_active_tables_partition_the_room_entry_listeners() {
        for (il, id) in ROOM_ENTRY_LISTENERS {
            let inert = EVENT_ROOM_INERT_LISTENERS
                .iter()
                .filter(|(i, m, _)| (*i, *m) == (il, id))
                .count();
            let modeled = EVENT_ROOM_MODELED_LISTENERS
                .iter()
                .filter(|(i, m, _)| (*i, *m) == (il, id))
                .count();
            let active = EVENT_ROOM_ACTIVE_LISTENERS
                .iter()
                .filter(|(i, m, _)| (*i, *m) == (il, id))
                .count();
            assert_eq!(inert + modeled + active, 1, "{id}");
        }
        assert_eq!(
            EVENT_ROOM_INERT_LISTENERS.len()
                + EVENT_ROOM_MODELED_LISTENERS.len()
                + EVENT_ROOM_ACTIVE_LISTENERS.len(),
            ROOM_ENTRY_LISTENERS.len()
        );
    }

    #[test]
    fn planisphere_heals_five_on_unknown_event_room_and_refuses_when_point_unknown() {
        let relics = ["RELIC.PLANISPHERE".to_string()];
        assert_eq!(hp_entering(BW2, &facts(&relics, &[], &[])), Ok(13));
        assert_eq!(hp_entering(DV, &facts(&relics, &[], &[])), Ok(34));
        let non_unknown = EventRootFacts {
            map_point_type: Some("monster"),
            ..facts(&relics, &[], &[])
        };
        assert_eq!(hp_entering(BW2, &non_unknown), Ok(8));
        let undated = EventRootFacts {
            map_point_type: None,
            ..facts(&relics, &[], &[])
        };
        let refusal = hp_entering(BW2, &undated).expect_err("refuses without map point");
        assert_eq!(refusal.class(), "event_combat_listener_not_modeled");
        assert!(refusal.to_string().contains("RELIC.PLANISPHERE"));
    }

    #[test]
    fn every_event_room_inert_listener_is_a_room_entry_listener() {
        for (il, id, _) in EVENT_ROOM_INERT_LISTENERS {
            assert!(
                ROOM_ENTRY_LISTENERS.contains(&(il, id)),
                "{id} is not a room-entry listener"
            );
        }
    }

    /// One witness per relic (#3351, #3353): each is admitted on every
    /// allow-listed event, with the saved HP (or the rest heal) unchanged,
    /// alone and beside the others. A relic that also listens on the rest
    /// heal (Regal Pillow, Red Skull) still refuses Dense Vegetation, naming
    /// its rest-heal hook rather than the room entry.
    #[test]
    fn an_event_room_inert_listener_admits_every_admitted_event() {
        for (_, id, _) in EVENT_ROOM_INERT_LISTENERS {
            let relics = ["RELIC.BURNING_BLOOD".to_string(), id.to_string()];
            for encounter in [BW2, KNIGHT] {
                assert_eq!(
                    hp_entering(encounter, &facts(&relics, &[], &[])),
                    Ok(8),
                    "{id} on {encounter}"
                );
            }
            match REST_HEAL_LISTENERS.iter().find(|(_, rest, _)| *rest == id) {
                // Eternal Feather's rest-site heal is not reached by the rest;
                // Regal Pillow's is ported (#4106): 8 + 21 + 15.
                None => {
                    let healed = if id == "RELIC.REGAL_PILLOW" { 44 } else { 29 };
                    assert_eq!(
                        hp_entering(DV, &facts(&relics, &[], &[])),
                        Ok(healed),
                        "{id}"
                    );
                }
                Some((_, _, hook)) => {
                    let refusal = hp_entering(DV, &facts(&relics, &[], &[])).expect_err("refuses");
                    assert_eq!(refusal.class(), "event_combat_listener_not_modeled");
                    assert!(refusal.to_string().contains(hook), "{id}");
                    assert!(!refusal.to_string().contains("EventRoom"), "{id}");
                }
            }
        }
        // All thirty together, minus the one unported rest-heal listener
        // (Red Skull) on DV; Regal Pillow stays and adds its 15.
        let all: Vec<String> = EVENT_ROOM_INERT_LISTENERS
            .iter()
            .map(|(_, id, _)| id.to_string())
            .collect();
        assert_eq!(hp_entering(KNIGHT, &facts(&all, &[], &[])), Ok(8));
        assert_eq!(hp_entering(BW2, &facts(&all, &[], &[])), Ok(8));
        let off_rest: Vec<String> = all
            .iter()
            .filter(|id| !REST_HEAL_LISTENERS.iter().any(|(_, rest, _)| rest == id))
            .cloned()
            .collect();
        assert_eq!(off_rest.len(), all.len() - 1);
        assert_eq!(hp_entering(DV, &facts(&off_rest, &[], &[])), Ok(44));
    }

    /// The exemption is per relic: an inert listener beside any listener
    /// whose `EventRoom` body acts still refuses, naming the other one, and
    /// so does the whole inert table held together beside it.
    #[test]
    fn an_inert_listener_does_not_shield_another_listener() {
        for (_, active, _) in EVENT_ROOM_ACTIVE_LISTENERS {
            let (mut extra, deck) = holding(active);
            extra.retain(|id| id != "RELIC.BURNING_BLOOD");
            for (_, id, _) in EVENT_ROOM_INERT_LISTENERS {
                let mut relics = vec![id.to_string()];
                relics.extend(extra.iter().cloned());
                let refusal = hp_entering(BW2, &facts(&relics, &deck, &[])).expect_err("refuses");
                assert_eq!(refusal.class(), "event_combat_listener_not_modeled");
                assert!(refusal.to_string().contains(active), "{id} beside {active}");
            }
            let mut all: Vec<String> = EVENT_ROOM_INERT_LISTENERS
                .iter()
                .map(|(_, id, _)| id.to_string())
                .collect();
            all.extend(extra.iter().cloned());
            let refusal = hp_entering(KNIGHT, &facts(&all, &deck, &[])).expect_err("refuses");
            assert!(refusal.to_string().contains(active), "all beside {active}");
        }
    }

    /// Tiny Mailbox stays refused on Dense Vegetation (its two potion rewards
    /// are picked on a rewards screen), and never mattered off the rest path.
    #[test]
    fn tiny_mailbox_still_refuses_dense_vegetation() {
        let relics = ["RELIC.TINY_MAILBOX".to_string()];
        let refusal = hp_entering(DV, &facts(&relics, &[], &[])).expect_err("refuses");
        assert_eq!(refusal.class(), "event_combat_listener_not_modeled");
        assert!(refusal.to_string().contains("TryModifyRestSiteHealRewards"));
        assert_eq!(hp_entering(KNIGHT, &facts(&relics, &[], &[])), Ok(8));
    }

    #[test]
    fn dense_vegetation_rest_heals_thirty_percent_truncated_and_capped() {
        let relics = ["RELIC.BURNING_BLOOD".to_string()];
        // ZU7KKADQBNCR node 10: 8 of 70 opens at 29 natively.
        assert_eq!(hp_entering(DV, &facts(&relics, &[], &[])), Ok(29));
        // 75 * 0.3 = 22.5; `(int)` truncates.
        assert_eq!(mimic_rest_site_heal(10, 75, &relics), 32);
        // `Math.Min` against MaxHp.
        assert_eq!(mimic_rest_site_heal(60, 70, &relics), 70);
        assert_eq!(mimic_rest_site_heal(70, 70, &relics), 70);
    }

    /// #4106: Regal Pillow adds its 15 to the rest heal before the cap, once
    /// per held copy, and does nothing to a direct option.
    #[test]
    fn regal_pillow_adds_fifteen_to_the_dense_vegetation_heal() {
        let relics = [
            "RELIC.BURNING_BLOOD".to_string(),
            "RELIC.REGAL_PILLOW".to_string(),
        ];
        // 8E8LLXE560X5 floor 14: 34 of 80 opened at 73 natively
        // (34 + 24 + 15).
        let held = EventRootFacts {
            hp: 34,
            max_hp: 80,
            ..facts(&relics, &[], &[])
        };
        assert_eq!(hp_entering(DV, &held), Ok(73));
        assert_eq!(hp_entering(BW2, &held), Ok(34));
        // The cap applies to the sum: 60 + 24 + 15 > 80.
        assert_eq!(mimic_rest_site_heal(60, 80, &relics), 80);
        // 75 * 0.3 truncates to 22 before the 15 is added.
        assert_eq!(mimic_rest_site_heal(10, 75, &relics), 47);
        let two = [
            "RELIC.REGAL_PILLOW".to_string(),
            "RELIC.REGAL_PILLOW".to_string(),
        ];
        assert_eq!(mimic_rest_site_heal(10, 75, &two), 62);
    }

    #[test]
    fn every_rest_heal_listener_refuses_dense_vegetation_but_not_a_direct_option() {
        for (_, id, hook) in REST_HEAL_LISTENERS {
            if ROOM_ENTRY_LISTENERS.iter().any(|(_, room)| *room == id) {
                continue; // refused by the room-entry rule first
            }
            let relics = [id.to_string()];
            let refusal = hp_entering(DV, &facts(&relics, &[], &[])).expect_err("refuses");
            assert_eq!(refusal.class(), "event_combat_listener_not_modeled", "{id}");
            assert!(refusal.to_string().contains(hook), "{id}");
            assert_eq!(hp_entering(BW2, &facts(&relics, &[], &[])), Ok(8), "{id}");
        }
    }
}

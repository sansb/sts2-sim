//! Dominions that act on the enemies (#4285): Ceremonial Beast, Kaiser Crab,
//! Test Subject, Vantom and Waterfall Giant, and `ExplosivePower`.
//!
//! All IL is the v0.113.1 assembly's (`sts2.dll` sha256 `a671e9ef…`). Each
//! Dominion's own body is cited on its [`crate::dread::Dominion`] variant.
//! What is shared is cited here.
//!
//! # The two moments
//!
//! * **Room entry.** `DominionModel::AfterRoomEntered` (RVA `0xe2cf4`) and
//!   its overrides run with `room.Enemies`, the encounter's generated roster.
//!   No enemy has joined or left by then: `CreatureCmd.Add` has thirteen
//!   non-mock call sites in the assembly (`Fabricator/<SpawnBot>d__25`,
//!   `Fogmog/<IllusionMove>d__15`, `InfestedPower/<AfterDeath>d__4`,
//!   `LivingFog/<BloatMove>d__26`, `Ovicopter/<LayEggsMove>d__26`,
//!   `PlayerCmd/<AddPet>d__15`, `StockPower/<AfterDeath>d__4`,
//!   `SurprisePower/<AfterDeath>d__4` twice, `TheObscura/<IllusionMove>d__25`,
//!   `TwoTailedRat/<CallForBackup>d__41` and the two `CreatureCmd` overloads
//!   that forward), and none is an `AfterAddedToRoom` body. So the living
//!   roster at this hook is `room.Enemies`, `CombatState.Enemies` and
//!   `Encounter.MonstersWithSlots` at once.
//!
//!   The hook also runs before any enemy's own `AfterAddedToRoom`.
//!   `CombatRoom/<StartCombat>d__46::MoveNext` (RVA `0x34e8a0`) raises
//!   `Hook.AfterRoomEntered` at IL_01aa, straight after
//!   `CombatManager.SetUpCombat` (IL_0196), and only
//!   `CombatManager/<StartCombatInternal>d__100::MoveNext` (RVA `0x452bc8`)
//!   awaits `AfterCreatureAdded` per creature (IL_016a), before
//!   `Hook.BeforeCombatStart` (IL_024e). So on an enemy of the initial
//!   roster the Dominion's power is the first in its power list, and the
//!   enemy's own spawn power of the same type stacks onto the Dominion's
//!   instance. The Dread captures show that order (a Corpse Slug's Explosive
//!   before its Ravenous, a Phrog Parasite's Slippery before its Infested).
//!   The amounts are the same either way, and the opening applies the
//!   Dominion's after the spawn powers its roster already carries.
//! * **An enemy added later.** `CreatureCmd/<Add>d__2::MoveNext` (RVA
//!   `0x444384`) awaits `CombatManager.AfterCreatureAdded` (IL_00af, the
//!   newcomer's own `AfterAddedToRoom`,
//!   `CombatManager/<AfterCreatureAdded>d__116::MoveNext` RVA `0x44e8b8`
//!   IL_001c) and only then raises `Hook.AfterCreatureAddedToCombat`
//!   (IL_01f0). So the Dominion's power lands after the newcomer's spawn
//!   powers, and before anything its spawner applies once `Add` returns.
//!
//! # `PowerCmd.Apply` with a null applier and a null card
//!
//! `PowerCmd/<Apply>d__2::MoveNext` (RVA `0x44b614`):
//!
//! * returns while `CombatManager.IsEnding` (IL_0039-IL_0045), for a zero
//!   amount (IL_004a-IL_005c) and for a target that cannot receive powers
//!   (IL_0061-IL_006e). `Creature::get_CanReceivePowers` (RVA `0x134445`) is
//!   `Hook.ShouldAllowHitting`. Its five non-mock overrides (Adaptable
//!   `0xa7dd0`, Die For You `0xaa601`, Illusion `0xad108`, Reattach
//!   `0xb09b0`, Wuppy's Loyalty `0xb5d8d`) each veto only a dead or reviving
//!   creature. Neither moment above can meet one: nothing has died at room
//!   entry, and a newcomer is alive.
//! * `FindExistingInstanceForStacking` (RVA `0x14d110`): the four powers
//!   here and `StrengthPower` inherit `PowerModel::get_InstanceType` (RVA
//!   `0x899e5`, 0), so the lookup is `Creature.GetPower(Id)` (IL_0058-IL_005f)
//!   whatever the applier. An existing instance takes `PowerCmd.ModifyAmount`
//!   (IL_00ac-IL_00c6) and the command leaves: it stacks, keeps its place in
//!   the owner's power list, and `AfterApplied` does not run again.
//! * a fresh instance (IL_0126 on): `Hook.BeforePowerAmountChanged`
//!   (IL_0166), whose overrides are `UnsettlingLamp` (RVA `0xa588c`, returns
//!   for a null card at IL_0028-IL_0031) and `VoidFormPower` (RVA `0xb5773`,
//!   its own instance only); `Hook.ModifyPowerAmountGiven` is skipped for a
//!   null applier (IL_01d3-IL_01d9); `Hook.ModifyPowerAmountReceived`
//!   (IL_0248), whose overrides are `RuinedHelmet` (RVA `0xa2aac`, its owner's
//!   creature only) and `ArtifactPower` (RVA `0xa83b8`, IL_001f-IL_0027: only
//!   a power whose `GetTypeForAmount` is 2). All five powers are Buffs
//!   (`get_Type` 1: Ritual `0xb1052`, Plating `0xafc7f`, Slippery `0xb2174`,
//!   Explosive `0xab567`, Strength `0xb2f23`), and
//!   `PowerModel::GetTypeForAmount` (RVA `0x89d28`) turns a Buff into 2 only
//!   for a negative amount of an `AllowNegative` power. So an enemy's
//!   Artifact is not spent and the amount is not changed.
//! * the multiplayer scale (IL_0252-IL_02b6) needs more than one player.
//!   Plating and Slippery have `ShouldScaleInMultiplayer`, so every body
//!   here refuses beside a represented teammate.
//! * `ApplyInternal` (IL_0360) appends the instance to the owner's powers
//!   (`Creature::ApplyPowerInternal` RVA `0x134b9c` IL_0063-IL_006f), then
//!   `AfterApplied` (IL_056c) and `Hook.AfterPowerAmountChanged` (IL_05ed).
//!   Every override of that hook is inert for a null applier and a positive
//!   Buff: Possess Speed and Possess Strength (`0xb0098`, `0xb01e0`,
//!   IL_000c-IL_0014) and Sleight of Flesh, Shroud and Vicious want their
//!   owner as applier; the four temporary wrappers, Sandpit, Sword Sage and
//!   Vital Spark read only their own instance; the Debuffer badge
//!   (`0x107118`) wants a Type 2 amount.

use super::super::{EngineRefusal, Event, Subject};
use super::DominionRoom;
use crate::catalog::Catalog;
use crate::dread::{
    self, CEREMONIAL_BEAST_RITUAL, Dominion, KAISER_CRAB_PLATING, TEST_SUBJECT_STRENGTH,
    VANTOM_SLIPPERY, VANTOM_SLIPPERY_ELITE,
};
use crate::hot::{HotMonster, HotState};
use crate::ids::{MonsterKind, PowerId};
use crate::powers::SlotWire;

/// What an enemy-side Dominion refuses beside a represented teammate. With
/// more than one player `PowerCmd/<Apply>d__2::MoveNext` (RVA `0x44b614`
/// IL_0252-IL_02b6) scales Plating and Slippery
/// (`get_ShouldScaleInMultiplayer` RVAs `0xafc85`, `0xb217a`), Plating's
/// `Decrement` is the player count (`PlatingPower::AfterApplied` RVA
/// `0xafcb0` IL_001a-IL_0049) and `ExplosivePower` damages every living
/// player creature. None of that is modeled.
const MULTIPLAYER: &str = "enemy Dominion beside a multiplayer teammate";

/// The room-entry body of an enemy-side Dominion. See
/// [`super::after_room_entered`] for the position and
/// [`crate::dread::Dominion`] for each body's IL.
///
/// Every body is one `PowerCmd.Apply<T>(creatures, amount, null, null)` over
/// the roster in `Enemies` order
/// (`PowerCmd/<Apply>d__0`1::MoveNext` RVA `0x44b244` walks the list and
/// awaits the single-target overload per creature, IL_0037-IL_00fb).
///
/// `CombatState::.ctor` (RVA `0x150904` IL_0055-IL_0057) starts
/// `CurrentSide` at Player (1) and only `CombatManager.SwitchSides` writes it
/// afterwards, so `HotState::player_side_active` is still true here and
/// [`apply_enemy_buff`] leaves Ritual's latch clear: the Ceremonial Beast
/// Dominion's Ritual gives its Strength at the end of the first enemy turn.
pub(crate) fn after_room_entered(
    catalog: &Catalog,
    state: &mut HotState,
    dominion: Dominion,
    room: DominionRoom,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    if state.multiplayer_ally_key != 0 {
        return Err(EngineRefusal::DreadNotModeled(MULTIPLAYER));
    }
    let (power, amount) = match dominion {
        // `TestSubjectDominion::AfterEnemiesEnteredCombat` (RVA `0xe3447`):
        // the Murderous modifier's enemy half
        // (`entry::opening`'s `murderous_after_room_entered`), through the
        // same monster-Strength command and its null-applier row.
        Dominion::TestSubject => {
            for target in super::super::damage::alive_targets(state) {
                super::super::damage::apply_monster_strength_delta_after_type_two_gate(
                    state,
                    Some(catalog),
                    target,
                    TEST_SUBJECT_STRENGTH,
                    crate::hot::Applier::None,
                    events,
                )?;
            }
            return Ok(());
        }
        Dominion::CeremonialBeast => (PowerId::Ritual, CEREMONIAL_BEAST_RITUAL),
        Dominion::KaiserCrab => (PowerId::Mplating, KAISER_CRAB_PLATING),
        // `VantomDominion/<AfterRoomEntered>d__2::MoveNext` (RVA `0x3cfa4c`
        // IL_009c-IL_00c2): 2 in an Elite room, else 1.
        Dominion::Vantom => (
            PowerId::Slippery,
            if room.is_elite {
                VANTOM_SLIPPERY_ELITE
            } else {
                VANTOM_SLIPPERY
            },
        ),
        // `WaterfallGiantDominion/<AfterRoomEntered>d__4::MoveNext` (RVA
        // `0x3cfbe4` IL_0031-IL_0055): every enemy, Minions included, takes
        // `GetExplosiveAmount(room.Encounter)`.
        Dominion::WaterfallGiant => (
            PowerId::Explosive,
            dread::explosive_amount(room.monsters_with_slots, room.is_weak, room.is_elite),
        ),
        Dominion::Aeonglass
        | Dominion::Insatiable
        | Dominion::Kin
        | Dominion::KnowledgeDemon
        | Dominion::LagavulinMatriarch
        | Dominion::Queen
        | Dominion::SoulFysh => {
            return Err(EngineRefusal::MalformedArgs(
                "enemy Dominion room-entry dispatch",
            ));
        }
    };
    if matches!(dominion, Dominion::Vantom | Dominion::WaterfallGiant) {
        // An enemy added later reads the same room: the fight carries what
        // the room-entry body read (`player.dominion_amount`).
        state.fanouts.set_dominion_amount(amount);
    }
    for target in super::super::damage::alive_targets(state) {
        apply_enemy_buff(state, target, power, amount, Some(&mut *events))?;
    }
    Ok(())
}

/// The enemy-added body of an enemy-side Dominion. See
/// [`super::after_opponent_added`] for the position and the module doc for
/// what the newcomer already holds.
///
/// * Ceremonial Beast, Kaiser Crab and Test Subject: the base
///   `DominionModel::AfterCreatureAddedToCombat` (RVA `0xe2d34`) hands the
///   one creature to the same `AfterEnemiesEnteredCombat` as room entry.
/// * Vantom: `<AfterCreatureAddedToCombat>d__3::MoveNext` (RVA `0x3cf8f8`
///   IL_0086-IL_00ab) applies `Decimal.One`, whatever the room.
/// * Waterfall Giant: `AfterEnemiesEnteredCombat` (RVA `0xe3584`) drops a
///   creature that holds `MinionPower` (IL_000c-IL_0036) and gives the rest
///   `GetExplosiveAmount(CombatState.Encounter)` (IL_0069-IL_0083), the
///   amount room entry computed. See [`holds_minion_when_added`].
///
/// A newcomer is alive, and Fur Coat's row before this one leaves it at 1
/// HP, so the `hp > 0` test below only declines a document native cannot
/// produce, as the Murderous row beside it does.
pub(crate) fn after_opponent_added(
    state: &mut HotState,
    dominion: Dominion,
    monster_uid: u32,
) -> Result<(), EngineRefusal> {
    if state.multiplayer_ally_key != 0 {
        return Err(EngineRefusal::DreadNotModeled(MULTIPLAYER));
    }
    let target = state
        .monsters
        .iter()
        .position(|monster| monster.uid == monster_uid)
        .ok_or(EngineRefusal::MalformedArgs("Dominion added enemy uid"))?;
    if state.monsters[target].hp <= 0 {
        return Ok(());
    }
    let (power, amount) = match dominion {
        Dominion::TestSubject => {
            let upkeep = state.fanouts.misery_attachment_upkeep();
            let monster = &mut state.monsters_mut()[target];
            let strength = monster
                .powers
                .value(PowerId::Strength)
                .checked_add(TEST_SUBJECT_STRENGTH)
                .ok_or(EngineRefusal::CounterOverflow(
                    "Test Subject Dominion strength",
                ))?;
            // A null applier, as room entry: the row records
            // `Applier::None`.
            super::super::damage::write_monster_strength(
                monster,
                strength,
                crate::hot::Applier::None,
                upkeep,
            );
            return Ok(());
        }
        Dominion::CeremonialBeast => (PowerId::Ritual, CEREMONIAL_BEAST_RITUAL),
        Dominion::KaiserCrab => (PowerId::Mplating, KAISER_CRAB_PLATING),
        Dominion::Vantom => (PowerId::Slippery, VANTOM_SLIPPERY),
        Dominion::WaterfallGiant => {
            if holds_minion_when_added(state.monsters[target].kind) {
                return Ok(());
            }
            let amount = state.fanouts.dominion_amount();
            if !matches!(amount, 3 | 4 | 5 | 7) {
                // The room-entry body always writes one of the four
                // `GetExplosiveAmount` values; a document without it cannot
                // say which.
                return Err(EngineRefusal::MalformedArgs(
                    "Waterfall Giant Dominion amount",
                ));
            }
            (PowerId::Explosive, amount)
        }
        Dominion::Aeonglass
        | Dominion::Insatiable
        | Dominion::Kin
        | Dominion::KnowledgeDemon
        | Dominion::LagavulinMatriarch
        | Dominion::Queen
        | Dominion::SoulFysh => {
            return Err(EngineRefusal::MalformedArgs(
                "enemy Dominion enemy-added dispatch",
            ));
        }
    };
    apply_enemy_buff(state, target, power, amount, None)
}

/// Whether a creature added mid-combat already holds `MinionPower` when
/// `Hook.AfterCreatureAddedToCombat` reaches the Waterfall Giant Dominion.
///
/// `MinionPower` has seven appliers in the assembly. Three run inside the
/// newcomer's own `AfterAddedToRoom`, which `CreatureCmd.Add` awaits before
/// the hook: `GasBomb/<AfterAddedToRoom>d__9` (RVA `0x3a181c` IL_0097), and
/// `IllusionPower::AfterApplied` (RVA `0xad084` IL_0027) for the Illusion
/// that `EyeWithTeeth/<AfterAddedToRoom>d__9` (RVA `0x39e810` IL_0097) and
/// `Parafright/<AfterAddedToRoom>d__15` (RVA `0x3aa554` IL_0097) apply. Two
/// run in the spawner's move after `Add` has returned, so the newcomer has
/// no Minion yet and takes Explosive: `Fabricator/<SpawnBot>d__25` (`Add` at
/// IL_0092, `Apply<MinionPower>` at IL_0109) and
/// `Ovicopter/<LayEggsMove>d__26` (`Add` at IL_00e7, `Apply<MinionPower>` at
/// IL_015e). The last two (`KinFollower`, `TorchHeadAmalgam`) are boss-room
/// creatures, where there is no Dominion.
///
/// This is by kind on purpose. The engine's spawn bodies write
/// `PowerId::Secondary` on a bot or an egg before they raise the enemy-added
/// listener, so `monsters::is_secondary_enemy` would answer for the wrong
/// instant.
pub(crate) const fn holds_minion_when_added(kind: MonsterKind) -> bool {
    matches!(
        kind,
        MonsterKind::GasBomb | MonsterKind::EyeWithTeeth | MonsterKind::Parafright
    )
}

/// One `PowerCmd.Apply<T>(creature, amount, null, null)` of a Ritual,
/// Plating, Slippery or Explosive Buff on a living enemy. The module doc
/// carries the command's IL: it stacks onto an existing instance, no
/// modifier touches the amount, and no `AfterPowerAmountChanged` listener
/// acts.
///
/// The one `AfterApplied` body that writes combat state for an enemy is
/// `RitualPower::AfterApplied` (RVA `0xb1093`): for an enemy owner while
/// `CombatState.CurrentSide` is Enemy (2, IL_0001-IL_0028) it sets
/// `WasJustAppliedByEnemy` (IL_002a-IL_002c), which the first
/// `AfterSideTurnEnd` consumes instead of giving Strength
/// (`RitualPower/<AfterSideTurnEnd>d__11::MoveNext` RVA `0x385928`
/// IL_0038-IL_0047). It reads the side, not the applier, so the Dominion's
/// null applier changes nothing. It runs only for a fresh instance.
/// `PlatingPower::AfterApplied` (RVA `0xafcb0`) only sets `Decrement` to the
/// player count, which is one here.
fn apply_enemy_buff(
    state: &mut HotState,
    target: usize,
    power: PowerId,
    amount: i32,
    events: Option<&mut Vec<Event>>,
) -> Result<(), EngineRefusal> {
    debug_assert!(matches!(
        power,
        PowerId::Ritual | PowerId::Mplating | PowerId::Slippery | PowerId::Explosive
    ));
    if amount <= 0 {
        return Err(EngineRefusal::MalformedArgs("enemy Dominion power amount"));
    }
    // The walk is inert for a null applier, but a malformed listener order
    // still refuses before the write, as Conqueror's null-applier decrement
    // does.
    super::super::damage::null_applier_power_amount_changed_is_exact(state)?;
    let enemy_side = !state.player_side_active;
    let monster = &mut state.monsters_mut()[target];
    let current = monster.powers.value(power);
    if current < 0 {
        return Err(EngineRefusal::MalformedArgs("enemy Dominion power state"));
    }
    let updated = current
        .checked_add(amount)
        .ok_or(EngineRefusal::CounterOverflow("enemy Dominion power"))?;
    if power == PowerId::Ritual && current == 0 {
        // A fresh instance joins the end of the owner's power list
        // (`Creature::ApplyPowerInternal` RVA `0x134b9c` IL_0063-IL_006f),
        // so a Demise already there ticks first at the side end, as it does
        // for a cultist's own first Ritual (`moves::shared::ritual`).
        if monster.powers.value(PowerId::Demise) > 0 {
            monster.set_demise_before_ritual(true);
        }
        monster.ritual_fresh = enemy_side;
    }
    monster.powers.set(power, SlotWire::Int, updated);
    let uid = monster.uid;
    if let Some(events) = events {
        super::super::damage::note_power(events, Subject::Monster(uid), power, updated);
    }
    Ok(())
}

/// The Buffs of this slice a dying illusion keeps, read before the shared
/// death cleanup zeroes them: `(Plating, Slippery, Explosive)`.
///
/// `Creature::RemoveAllPowersAfterDeath` (RVA `0x134d3c`) keeps every power
/// its filter (`<RemoveAllPowersAfterDeath>b__136_0` RVA `0x432db0`) selects:
/// one whose own `ShouldPowerBeRemovedAfterOwnerDeath` is false, or one
/// `Hook.ShouldPowerBeRemovedOnDeath` vetoes. The hook's one override is
/// `IllusionPower::ShouldPowerBeRemovedOnDeath` (RVA `0xad06b`), which
/// answers false for every power whose `get_Type` is not 2 (IL_0001-IL_0008,
/// IL_0017). Ritual, Plating, Slippery and Explosive are all Type 1, so a
/// Parafright or an Eye With Teeth that dies keeps them through its revive.
/// Ritual needs nothing here: the cleanup never clears it.
///
/// A corpse that leaves combat loses nothing observable by keeping or
/// dropping them, so only the two kinds whose corpse stays are restored.
pub(crate) fn illusion_kept_buffs(monster: &HotMonster) -> Option<(i32, i32, i32)> {
    super::super::monsters::is_illusion(monster.kind).then(|| {
        (
            monster.powers.value(PowerId::Mplating),
            monster.powers.value(PowerId::Slippery),
            monster.powers.value(PowerId::Explosive),
        )
    })
}

/// Put back what [`illusion_kept_buffs`] read, after the shared death
/// cleanup.
pub(crate) fn restore_illusion_kept_buffs(monster: &mut HotMonster, kept: Option<(i32, i32, i32)>) {
    let Some((plating, slippery, explosive)) = kept else {
        return;
    };
    for (power, amount) in [
        (PowerId::Mplating, plating),
        (PowerId::Slippery, slippery),
        (PowerId::Explosive, explosive),
    ] {
        if amount > 0 {
            monster.powers.set(power, SlotWire::Int, amount);
        }
    }
}

/// `ExplosivePower/<AfterDeath>d__4::MoveNext` (RVA `0x37b3ec`) for the
/// death of the monster at `dying`, which held `amount` Explosive when it
/// died. The caller reads the amount before its own cleanup: by the time the
/// walk reaches this listener the row may be cleared, or replaced by a Stock
/// respawn that has taken its own Explosive.
///
/// * It answers only its own owner's death (IL_0020-IL_002e) and leaves
///   when `wasRemovalPrevented` (IL_0033-IL_003b). The one caller of
///   `Hook.AfterDeath` on a death passes a literal false:
///   `CreatureCmd/<KillWithoutCheckingWinCondition>d__18::MoveNext` (RVA
///   `0x44760c`) loads `ldc.i4.0` at IL_03bf before the call at IL_03c2,
///   whatever `ShouldCreatureBeRemovedFromCombatAfterDeath` answered at
///   IL_0330. So a reviving illusion and a Decimillipede segment explode
///   too.
/// * The targets are `CombatState.PlayerCreatures` (RVA `0x150829`:
///   `Creatures.Where(IsPlayer)`, so no pet) that are alive
///   (`<AfterDeath>b__4_0` RVA `0x37b3e2`), IL_0040-IL_0074.
/// * `CreatureCmd.Damage(choiceContext, targets, Amount, 20, null, null,
///   null, 14)` (IL_00a2-IL_00bb): `ValueProp` 20 is `Unpowered |
///   SkipHurtAnim`, so the damage is blockable and reads no Strength, Weak
///   or Vulnerable; the dealer and the card are null; the hook type is
///   `ModifyDamageHookType.All`. `CreatureCmd/<Damage>d__13::MoveNext` (RVA
///   `0x444820`) has no `IsEnding` gate before its hooks (the only test, at
///   IL_0884-IL_089a, guards the history row), so the last enemy's death
///   still damages the player.
///
/// The engine's command for that is the unpowered owner damage that monster
/// Thorns and Constrict already take
/// ([`super::super::damage::damage_player_from_enemy_power`]).
///
/// # Where it sits in the death walk
///
/// `Hook/<AfterDeath>d__31::MoveNext` (RVA `0x4233a4`) walks
/// `IterateHookListeners`: the allies and their relics and cards, then each
/// enemy's powers in its own list order. On an enemy of the initial roster
/// Explosive is the first power in that list (the module doc's "The two
/// moments"), so it runs before Infested's and Surprise's spawns and before
/// anything applied in combat (Impaled). The caller places it there. On an
/// enemy added later it follows the spawn powers; the one such power with a
/// death body is a respawned Axebot's Stock, whose respawn the engine has
/// already run by then. An initial Axebot's Stock follows its Explosive, so
/// the death body defers that one respawn until this has run.
///
/// Another enemy's listener for this death (a sibling Corpse Slug's
/// `RavenousPower`) sits before or after this one by roster position, and
/// the engine runs it after. The two commute unless the explosion ends the
/// combat, so that one case refuses rather than skip a listener native had
/// already run. The Possess powers' restoration is a player power's and is
/// in the same position: native runs it before any enemy power and the
/// engine after.
///
/// # What is cleared
///
/// `RemoveAllPowersAfterDeath` follows the walk (IL_04f7) and removes the
/// instance, except on an illusion ([`illusion_kept_buffs`]), which keeps it
/// and explodes again at its next death. The death body's cleanup does that,
/// not this function.
pub(crate) fn explosive_after_death(
    state: &mut HotState,
    catalog: Option<&Catalog>,
    dying: usize,
    kind: MonsterKind,
    amount: i32,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    if amount == 0 {
        return Ok(());
    }
    if amount < 0 {
        return Err(EngineRefusal::MalformedArgs("Explosive amount"));
    }
    if state.multiplayer_ally_key != 0 {
        return Err(EngineRefusal::DreadNotModeled(MULTIPLAYER));
    }
    if state.history.over || state.hp <= 0 {
        // No living player creature: `Damage` over an empty list.
        return Ok(());
    }
    super::super::damage::damage_player_from_enemy_power(
        state,
        catalog,
        i64::from(amount),
        events,
    )?;
    if state.history.over && state.hp <= 0 && lethal_order_is_observable(state, dying, kind) {
        return Err(EngineRefusal::DreadNotModeled(
            "Explosive killing the player before an earlier death listener",
        ));
    }
    Ok(())
}

/// Whether a death listener the engine runs after
/// [`explosive_after_death`] precedes it in native's walk. See that
/// function's position section.
fn lethal_order_is_observable(state: &HotState, dying: usize, kind: MonsterKind) -> bool {
    matches!(kind, MonsterKind::TheLost | MonsterKind::TheForgotten)
        || state
            .monsters
            .iter()
            .take(dying)
            .any(|monster| monster.hp > 0 && monster.powers.value(PowerId::Ravenous) > 0)
}

/// The amounts an enemy may hold of a Dominion's power above what its own
/// kind gives it, for the admission validators.
///
/// * Ceremonial Beast: Ritual on any enemy.
/// * Kaiser Crab: [`KAISER_CRAB_PLATING`] more Plating, on any enemy.
/// * Vantom: Slippery up to what the room-entry body applied
///   (`player.dominion_amount`), on any enemy.
/// * Waterfall Giant: exactly the room's Explosive amount.
pub(crate) fn admits_ritual_on_any_enemy(state: &HotState) -> bool {
    state.fanouts.dominion() == Some(Dominion::CeremonialBeast)
}

/// The Plating a Kaiser Crab Dominion adds to an enemy's own entry amount;
/// zero under any other Dominion. See [`admits_ritual_on_any_enemy`].
pub(crate) fn extra_plating_cap(state: &HotState) -> i32 {
    if state.fanouts.dominion() == Some(Dominion::KaiserCrab) {
        KAISER_CRAB_PLATING
    } else {
        0
    }
}

/// The Slippery a Vantom Dominion adds to an enemy's own entry amount, or
/// `None` under any other Dominion. See [`admits_ritual_on_any_enemy`].
pub(crate) fn extra_slippery_cap(state: &HotState) -> Option<i32> {
    (state.fanouts.dominion() == Some(Dominion::Vantom)).then(|| {
        state
            .fanouts
            .dominion_amount()
            .clamp(VANTOM_SLIPPERY, VANTOM_SLIPPERY_ELITE)
    })
}

/// Whether `amount` Explosive on `monster` is a state the Waterfall Giant
/// Dominion produces: the room's one amount, on a living enemy or on an
/// illusion's kept corpse. Only that Dominion applies the power
/// (`Apply<ExplosivePower>` has two call sites in the assembly, both in
/// `WaterfallGiantDominion`), each enemy takes it once, and nothing changes
/// the amount afterwards.
pub(crate) fn explosive_state_is_valid(
    state: &HotState,
    monster: &HotMonster,
    amount: i32,
) -> bool {
    state.fanouts.dominion() == Some(Dominion::WaterfallGiant)
        && matches!(amount, 3 | 4 | 5 | 7)
        && amount == state.fanouts.dominion_amount()
        && (monster.hp > 0 || super::super::monsters::is_illusion(monster.kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CatalogBuilder;

    fn roster(dominion: Dominion, kinds: &[MonsterKind]) -> HotState {
        let mut state = HotState::at_defaults();
        state.fanouts.set_dread(true);
        state.fanouts.set_dominion(Some(dominion));
        for (uid, kind) in kinds.iter().enumerate() {
            let mut monster = HotMonster::new(*kind, 30);
            monster.uid = uid as u32;
            monster.slot = uid as i32;
            state.monsters_mut().push(monster);
        }
        state
    }

    fn enter(state: &mut HotState, dominion: Dominion, room: DominionRoom) -> Vec<Event> {
        let catalog = CatalogBuilder::new().build();
        let mut events = Vec::new();
        after_room_entered(&catalog, state, dominion, room, &mut events).unwrap();
        events
    }

    const MONSTER_ROOM: DominionRoom = DominionRoom {
        is_elite: false,
        is_weak: false,
        monsters_with_slots: 2,
    };

    fn add(state: &mut HotState, dominion: Dominion, kind: MonsterKind) -> usize {
        let uid = state.monsters.len() as u32 + 20;
        let mut monster = HotMonster::new(kind, 12);
        monster.uid = uid;
        state.monsters_mut().push(monster);
        after_opponent_added(state, dominion, uid).unwrap();
        state.monsters.len() - 1
    }

    #[test]
    fn ceremonial_beast_gives_every_enemy_one_ritual_with_no_latch_at_room_entry() {
        let dominion = Dominion::CeremonialBeast;
        let mut state = roster(
            dominion,
            &[MonsterKind::Toadpole, MonsterKind::CalcifiedCultist],
        );
        let events = enter(&mut state, dominion, MONSTER_ROOM);
        for monster in state.monsters.iter() {
            assert_eq!(monster.powers.value(PowerId::Ritual), 1);
            assert!(!monster.ritual_fresh);
        }
        assert_eq!(events.len(), 2);
        assert_eq!(state.fanouts.dominion_amount(), 0);
    }

    #[test]
    fn ceremonial_beast_latches_ritual_only_on_an_enemy_added_on_the_enemy_side() {
        let dominion = Dominion::CeremonialBeast;
        let mut state = roster(dominion, &[MonsterKind::Toadpole]);
        state.player_side_active = false;
        let enemy_side = add(&mut state, dominion, MonsterKind::Toadpole);
        assert_eq!(state.monsters[enemy_side].powers.value(PowerId::Ritual), 1);
        assert!(state.monsters[enemy_side].ritual_fresh);
        state.player_side_active = true;
        let player_side = add(&mut state, dominion, MonsterKind::Toadpole);
        assert_eq!(state.monsters[player_side].powers.value(PowerId::Ritual), 1);
        assert!(!state.monsters[player_side].ritual_fresh);
    }

    #[test]
    fn a_second_ritual_application_stacks_and_keeps_the_latch_it_found() {
        let mut state = roster(Dominion::CeremonialBeast, &[MonsterKind::Toadpole]);
        state.monsters_mut()[0]
            .powers
            .set(PowerId::Ritual, SlotWire::Int, 2);
        state.monsters_mut()[0].ritual_fresh = true;
        state.player_side_active = true;
        apply_enemy_buff(&mut state, 0, PowerId::Ritual, 1, None).unwrap();
        assert_eq!(state.monsters[0].powers.value(PowerId::Ritual), 3);
        assert!(state.monsters[0].ritual_fresh);
        assert!(!state.monsters[0].demise_before_ritual());
    }

    #[test]
    fn a_fresh_ritual_behind_a_live_demise_records_the_order() {
        let mut state = roster(Dominion::CeremonialBeast, &[MonsterKind::Toadpole]);
        state.monsters_mut()[0]
            .powers
            .set(PowerId::Demise, SlotWire::Int, 4);
        apply_enemy_buff(&mut state, 0, PowerId::Ritual, 1, None).unwrap();
        assert!(state.monsters[0].demise_before_ritual());
        assert_eq!(state.monsters[0].powers.value(PowerId::Ritual), 1);
    }

    #[test]
    fn kaiser_crab_stacks_seven_plating_onto_a_native_owner() {
        let dominion = Dominion::KaiserCrab;
        let mut state = roster(dominion, &[MonsterKind::SewerClam, MonsterKind::Toadpole]);
        state.monsters_mut()[0]
            .powers
            .set(PowerId::Mplating, SlotWire::Int, 9);
        enter(&mut state, dominion, MONSTER_ROOM);
        assert_eq!(state.monsters[0].powers.value(PowerId::Mplating), 16);
        assert_eq!(state.monsters[1].powers.value(PowerId::Mplating), 7);
        let added = add(&mut state, dominion, MonsterKind::Toadpole);
        assert_eq!(state.monsters[added].powers.value(PowerId::Mplating), 7);
        assert_eq!(extra_plating_cap(&state), 7);
        assert_eq!(extra_plating_cap(&HotState::at_defaults()), 0);
    }

    #[test]
    fn test_subject_gives_three_strength_with_a_null_applier_at_both_moments() {
        let dominion = Dominion::TestSubject;
        let mut state = roster(dominion, &[MonsterKind::Toadpole]);
        state.monsters_mut()[0]
            .powers
            .set(PowerId::Strength, SlotWire::Int, 2);
        enter(&mut state, dominion, MONSTER_ROOM);
        assert_eq!(state.monsters[0].powers.value(PowerId::Strength), 5);
        // The player takes none: the body is enemies only.
        assert_eq!(state.powers.value(PowerId::Strength), 0);
        let added = add(&mut state, dominion, MonsterKind::Toadpole);
        assert_eq!(state.monsters[added].powers.value(PowerId::Strength), 3);
    }

    #[test]
    fn vantom_gives_two_slippery_in_an_elite_room_and_one_to_a_late_enemy() {
        let dominion = Dominion::Vantom;
        let mut elite = roster(dominion, &[MonsterKind::Toadpole]);
        enter(
            &mut elite,
            dominion,
            DominionRoom {
                is_elite: true,
                is_weak: false,
                monsters_with_slots: 1,
            },
        );
        assert_eq!(elite.monsters[0].powers.value(PowerId::Slippery), 2);
        assert_eq!(elite.fanouts.dominion_amount(), 2);
        assert_eq!(extra_slippery_cap(&elite), Some(2));
        let added = add(&mut elite, dominion, MonsterKind::Toadpole);
        assert_eq!(elite.monsters[added].powers.value(PowerId::Slippery), 1);

        let mut normal = roster(dominion, &[MonsterKind::Inklet]);
        normal.monsters_mut()[0]
            .powers
            .set(PowerId::Slippery, SlotWire::Int, 1);
        enter(&mut normal, dominion, MONSTER_ROOM);
        assert_eq!(normal.monsters[0].powers.value(PowerId::Slippery), 2);
        assert_eq!(normal.fanouts.dominion_amount(), 1);
        assert_eq!(extra_slippery_cap(&HotState::at_defaults()), None);
    }

    #[test]
    fn waterfall_giant_gives_the_room_amount_and_skips_only_a_minion_at_the_hook() {
        let dominion = Dominion::WaterfallGiant;
        let mut state = roster(dominion, &[MonsterKind::Toadpole, MonsterKind::Toadpole]);
        enter(&mut state, dominion, MONSTER_ROOM);
        assert_eq!(state.fanouts.dominion_amount(), 3);
        for monster in state.monsters.iter() {
            assert_eq!(monster.powers.value(PowerId::Explosive), 3);
            assert!(explosive_state_is_valid(&state, monster, 3));
            assert!(!explosive_state_is_valid(&state, monster, 5));
        }
        // A Gas Bomb and an illusion already hold Minion at the hook.
        for kind in [
            MonsterKind::GasBomb,
            MonsterKind::EyeWithTeeth,
            MonsterKind::Parafright,
        ] {
            let added = add(&mut state, dominion, kind);
            assert_eq!(state.monsters[added].powers.value(PowerId::Explosive), 0);
        }
        // An egg takes it although the engine has already marked it
        // secondary: native applies Minion after `Add` returns.
        let uid = 90;
        let mut egg = HotMonster::new(MonsterKind::ToughEgg, 10);
        egg.uid = uid;
        egg.powers.set(PowerId::Secondary, SlotWire::Bool, 1);
        state.monsters_mut().push(egg);
        after_opponent_added(&mut state, dominion, uid).unwrap();
        assert_eq!(
            state
                .monsters
                .last()
                .unwrap()
                .powers
                .value(PowerId::Explosive),
            3
        );
    }

    #[test]
    fn waterfall_giant_room_amounts_follow_the_room() {
        let dominion = Dominion::WaterfallGiant;
        for (room, expected) in [
            (
                DominionRoom {
                    is_elite: false,
                    is_weak: true,
                    monsters_with_slots: 1,
                },
                4,
            ),
            (
                DominionRoom {
                    is_elite: true,
                    is_weak: false,
                    monsters_with_slots: 1,
                },
                7,
            ),
            (
                DominionRoom {
                    is_elite: false,
                    is_weak: false,
                    monsters_with_slots: 1,
                },
                5,
            ),
        ] {
            let mut state = roster(dominion, &[MonsterKind::Toadpole]);
            enter(&mut state, dominion, room);
            assert_eq!(state.monsters[0].powers.value(PowerId::Explosive), expected);
        }
    }

    #[test]
    fn a_late_enemy_without_the_room_amount_refuses() {
        let dominion = Dominion::WaterfallGiant;
        let mut state = roster(dominion, &[MonsterKind::Toadpole]);
        let mut monster = HotMonster::new(MonsterKind::Toadpole, 12);
        monster.uid = 40;
        state.monsters_mut().push(monster);
        assert_eq!(
            after_opponent_added(&mut state, dominion, 40),
            Err(EngineRefusal::MalformedArgs(
                "Waterfall Giant Dominion amount"
            ))
        );
        assert_eq!(
            after_opponent_added(&mut state, dominion, 41),
            Err(EngineRefusal::MalformedArgs("Dominion added enemy uid"))
        );
    }

    #[test]
    fn a_dead_added_enemy_takes_nothing_and_a_teammate_refuses() {
        let dominion = Dominion::KaiserCrab;
        let mut state = roster(dominion, &[MonsterKind::Toadpole]);
        let mut corpse = HotMonster::new(MonsterKind::Toadpole, 0);
        corpse.uid = 50;
        state.monsters_mut().push(corpse);
        after_opponent_added(&mut state, dominion, 50).unwrap();
        assert_eq!(state.monsters[1].powers.value(PowerId::Mplating), 0);

        state.multiplayer_ally_key = 1;
        assert_eq!(
            after_opponent_added(&mut state, dominion, 0),
            Err(EngineRefusal::DreadNotModeled(MULTIPLAYER))
        );
        let catalog = CatalogBuilder::new().build();
        assert_eq!(
            after_room_entered(
                &catalog,
                &mut state,
                dominion,
                MONSTER_ROOM,
                &mut Vec::new()
            ),
            Err(EngineRefusal::DreadNotModeled(MULTIPLAYER))
        );
    }

    #[test]
    fn a_player_side_dominion_is_not_dispatched_here() {
        let mut state = roster(Dominion::Kin, &[MonsterKind::Toadpole]);
        let catalog = CatalogBuilder::new().build();
        assert!(matches!(
            after_room_entered(
                &catalog,
                &mut state,
                Dominion::Kin,
                MONSTER_ROOM,
                &mut Vec::new()
            ),
            Err(EngineRefusal::MalformedArgs(_))
        ));
        assert!(matches!(
            after_opponent_added(&mut state, Dominion::Kin, 0),
            Err(EngineRefusal::MalformedArgs(_))
        ));
    }

    #[test]
    fn a_nonpositive_amount_or_a_negative_slot_refuses() {
        let mut state = roster(Dominion::KaiserCrab, &[MonsterKind::Toadpole]);
        assert!(apply_enemy_buff(&mut state, 0, PowerId::Mplating, 0, None).is_err());
        state.monsters_mut()[0]
            .powers
            .set(PowerId::Mplating, SlotWire::Int, -1);
        assert!(apply_enemy_buff(&mut state, 0, PowerId::Mplating, 7, None).is_err());
    }

    #[test]
    fn explosive_damages_the_player_through_block() {
        let mut state = roster(Dominion::WaterfallGiant, &[MonsterKind::Toadpole]);
        state.hp = 40;
        state.max_hp = 40;
        state.block = 2;
        state.monsters_mut()[0].hp = 0;
        let mut events = Vec::new();
        explosive_after_death(&mut state, None, 0, MonsterKind::Toadpole, 5, &mut events).unwrap();
        assert_eq!(state.block, 0);
        assert_eq!(state.hp, 37);
        // No instance, no command.
        explosive_after_death(&mut state, None, 0, MonsterKind::Toadpole, 0, &mut events).unwrap();
        assert_eq!(state.hp, 37);
    }

    #[test]
    fn an_illusion_keeps_its_dominion_buffs_through_the_death_cleanup() {
        let mut state = roster(Dominion::WaterfallGiant, &[MonsterKind::EyeWithTeeth]);
        state.fanouts.set_dominion_amount(3);
        let monster = &mut state.monsters_mut()[0];
        monster.powers.set(PowerId::Explosive, SlotWire::Int, 3);
        monster.powers.set(PowerId::Mplating, SlotWire::Int, 6);
        monster.powers.set(PowerId::Slippery, SlotWire::Int, 1);
        let kept = illusion_kept_buffs(&state.monsters[0]);
        assert_eq!(kept, Some((6, 1, 3)));
        let monster = &mut state.monsters_mut()[0];
        monster.hp = 0;
        for power in [PowerId::Mplating, PowerId::Slippery, PowerId::Explosive] {
            monster.powers.set(power, SlotWire::Int, 0);
        }
        restore_illusion_kept_buffs(monster, kept);
        assert_eq!(monster.powers.value(PowerId::Mplating), 6);
        assert_eq!(monster.powers.value(PowerId::Slippery), 1);
        assert_eq!(monster.powers.value(PowerId::Explosive), 3);
        assert!(explosive_state_is_valid(&state, &state.monsters[0], 3));
        // An ordinary corpse keeps nothing, and a kept zero writes no slot.
        let mut toadpole = HotMonster::new(MonsterKind::Toadpole, 0);
        assert_eq!(illusion_kept_buffs(&toadpole), None);
        restore_illusion_kept_buffs(&mut toadpole, None);
        restore_illusion_kept_buffs(&mut toadpole, Some((0, 0, 0)));
        assert!(toadpole.powers.as_slice().is_empty());
        assert!(!explosive_state_is_valid(&state, &toadpole, 3));
    }

    #[test]
    fn explosive_does_nothing_to_a_dead_player_and_refuses_a_teammate() {
        let mut state = roster(Dominion::WaterfallGiant, &[MonsterKind::Toadpole]);
        state.monsters_mut()[0].hp = 0;
        let mut over = state.clone();
        over.history.over = true;
        over.hp = 9;
        explosive_after_death(
            &mut over,
            None,
            0,
            MonsterKind::Toadpole,
            5,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(over.hp, 9);

        state.multiplayer_ally_key = 1;
        assert_eq!(
            explosive_after_death(
                &mut state,
                None,
                0,
                MonsterKind::Toadpole,
                5,
                &mut Vec::new()
            ),
            Err(EngineRefusal::DreadNotModeled(MULTIPLAYER))
        );
        state.multiplayer_ally_key = 0;
        assert!(
            explosive_after_death(
                &mut state,
                None,
                0,
                MonsterKind::Toadpole,
                -1,
                &mut Vec::new()
            )
            .is_err()
        );
    }

    /// The cross-field rules of [`super::super::fields_are_coherent`], and
    /// the admission name a document that breaks one refuses under.
    #[test]
    fn admission_refuses_dread_fields_that_disagree() {
        use super::super::fields_are_coherent;
        let coherent = |forge: fn(&mut HotState)| {
            let mut state = roster(Dominion::Kin, &[MonsterKind::Toadpole]);
            forge(&mut state);
            fields_are_coherent(&state)
        };
        assert!(coherent(|_| {}));
        assert!(coherent(|state| {
            state.fanouts.set_dread(false);
            state.fanouts.set_dominion(None);
        }));
        assert!(!coherent(|state| state.fanouts.set_dread(false)));
        assert!(!coherent(|state| state.fanouts.set_dominion_amount(1)));
        for (dominion, amount, valid) in [
            (Dominion::Vantom, 0, false),
            (Dominion::Vantom, 1, true),
            (Dominion::Vantom, 2, true),
            (Dominion::Vantom, 3, false),
            (Dominion::WaterfallGiant, 0, false),
            (Dominion::WaterfallGiant, 5, true),
            (Dominion::WaterfallGiant, 6, false),
            (Dominion::WaterfallGiant, 7, true),
        ] {
            let mut state = roster(dominion, &[MonsterKind::Toadpole]);
            state.fanouts.set_dominion_amount(amount);
            assert_eq!(fields_are_coherent(&state), valid, "{dominion:?} {amount}");
        }
        for (power, owner) in [
            (PowerId::AeonglassDominion, Dominion::Aeonglass),
            (PowerId::InsatiableDominion, Dominion::Insatiable),
            (
                PowerId::LagavulinMatriarchDominion,
                Dominion::LagavulinMatriarch,
            ),
            (PowerId::YouAreMine, Dominion::Queen),
        ] {
            let mut state = roster(owner, &[MonsterKind::Toadpole]);
            state.powers.set(power, SlotWire::Int, 1);
            assert!(fields_are_coherent(&state), "{power:?}");
            state.fanouts.set_dominion(Some(Dominion::Kin));
            assert!(!fields_are_coherent(&state), "{power:?}");
        }

        let mut state = roster(Dominion::Kin, &[MonsterKind::Toadpole]);
        state.fanouts.set_dominion_amount(1);
        let catalog = CatalogBuilder::new().build();
        let document = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog).unwrap();
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document).unwrap();
        let state = crate::boundary::HotBoundary::from_canonical(&document, &catalog).unwrap();
        let refusal = crate::engine::admit(&document, &state, &catalog).unwrap_err();
        assert!(
            refusal.contains(crate::engine::MissingCapability::ArgumentShape(
                "Dread run and Dominion fields"
            )),
            "{refusal:?}"
        );
    }

    #[test]
    fn a_lethal_explosion_refuses_only_behind_an_earlier_listener() {
        let lethal = |kinds: &[MonsterKind], dying: usize, ravenous: Option<usize>| {
            let mut state = roster(Dominion::WaterfallGiant, kinds);
            state.hp = 3;
            state.max_hp = 40;
            if let Some(index) = ravenous {
                state.monsters_mut()[index]
                    .powers
                    .set(PowerId::Ravenous, SlotWire::Int, 4);
            }
            state.monsters_mut()[dying].hp = 0;
            explosive_after_death(&mut state, None, dying, kinds[dying], 5, &mut Vec::new())
        };
        let slugs = [MonsterKind::CorpseSlug, MonsterKind::CorpseSlug];
        assert!(matches!(
            lethal(&slugs, 1, Some(0)),
            Err(EngineRefusal::DreadNotModeled(_))
        ));
        // A later sibling's listener follows in native too.
        assert_eq!(lethal(&slugs, 0, Some(1)), Ok(()));
        assert_eq!(lethal(&[MonsterKind::Toadpole], 0, None), Ok(()));
        assert!(matches!(
            lethal(&[MonsterKind::TheLost, MonsterKind::TheForgotten], 0, None),
            Err(EngineRefusal::DreadNotModeled(_))
        ));
    }

    /// The shared validators' Dominion arms: the Plating ceiling
    /// (`monsters::monster_plating_cap`), the dead illusion's kept Plating
    /// and the Burrowed refusal (`monsters::require_monster_turn_entry_state`).
    #[test]
    fn kaiser_crab_moves_the_plating_ceiling_for_every_enemy() {
        use super::super::super::monsters::{
            monster_plating_cap, require_monster_turn_entry_state,
        };
        let plain = HotState::at_defaults();
        assert_eq!(monster_plating_cap(&plain, MonsterKind::Toadpole), None);
        let own = monster_plating_cap(&plain, MonsterKind::SewerClam).unwrap();

        let mut state = roster(Dominion::KaiserCrab, &[MonsterKind::Toadpole]);
        assert_eq!(monster_plating_cap(&state, MonsterKind::Toadpole), Some(7));
        assert_eq!(
            monster_plating_cap(&state, MonsterKind::SewerClam),
            Some(own + 7)
        );
        state.monsters_mut()[0]
            .powers
            .set(PowerId::Mplating, SlotWire::Int, 7);
        assert!(require_monster_turn_entry_state(&state).is_ok());
        state.monsters_mut()[0]
            .powers
            .set(PowerId::Mplating, SlotWire::Int, 8);
        assert_eq!(
            require_monster_turn_entry_state(&state),
            Err(EngineRefusal::MalformedArgs("monster Plating owner/state"))
        );

        // A dead illusion keeps its Plating; any other corpse may not.
        let mut dead = roster(Dominion::KaiserCrab, &[MonsterKind::EyeWithTeeth]);
        dead.monsters_mut()[0].hp = 0;
        dead.monsters_mut()[0]
            .powers
            .set(PowerId::Mplating, SlotWire::Int, 5);
        assert!(require_monster_turn_entry_state(&dead).is_ok());
        dead.monsters_mut()[0].kind = MonsterKind::Toadpole;
        assert_eq!(
            require_monster_turn_entry_state(&dead),
            Err(EngineRefusal::MalformedArgs("monster Plating owner/state"))
        );

        // A burrowed Tunneler holds the Dominion's Plating; without the
        // Dominion the pair is still not a native state.
        let mut burrowed = roster(Dominion::KaiserCrab, &[MonsterKind::Tunneler]);
        burrowed.monsters_mut()[0]
            .powers
            .set(PowerId::Mplating, SlotWire::Int, 7);
        burrowed.monsters_mut()[0]
            .powers
            .set(PowerId::Burrowed, SlotWire::Bool, 1);
        assert!(require_monster_turn_entry_state(&burrowed).is_ok());
        burrowed.fanouts.set_dominion(None);
        assert_eq!(
            require_monster_turn_entry_state(&burrowed),
            Err(EngineRefusal::MalformedArgs("monster Plating owner/state"))
        );
    }

    #[test]
    fn the_admission_helpers_answer_only_under_their_own_dominion() {
        let plain = HotState::at_defaults();
        assert!(!admits_ritual_on_any_enemy(&plain));
        assert!(admits_ritual_on_any_enemy(&roster(
            Dominion::CeremonialBeast,
            &[]
        )));
        assert!(!admits_ritual_on_any_enemy(&roster(Dominion::Vantom, &[])));
        // A Vantom document without the room amount still admits the one
        // Slippery an enemy added later takes.
        assert_eq!(extra_slippery_cap(&roster(Dominion::Vantom, &[])), Some(1));
        let toadpole = HotMonster::new(MonsterKind::Toadpole, 10);
        assert!(!explosive_state_is_valid(&plain, &toadpole, 5));
    }

    #[test]
    fn the_room_amount_round_trips_through_the_document() {
        use crate::boundary::HotBoundary;
        let catalog = CatalogBuilder::new().build();
        let mut state = HotState::at_defaults();
        state.fanouts.set_dominion(Some(Dominion::WaterfallGiant));
        state.fanouts.set_dominion_amount(7);
        let document = HotBoundary::to_canonical(&state, &catalog);
        assert_eq!(
            document.player.get("dominion_amount"),
            Some(&serde_json::json!(7))
        );
        let reloaded = HotBoundary::from_canonical(&document, &catalog).unwrap();
        assert_eq!(reloaded.fanouts.dominion_amount(), 7);
        let absent = HotBoundary::to_canonical(&HotState::at_defaults(), &catalog);
        assert!(!absent.player.contains_key("dominion_amount"));
    }
}

//! The Fool's arrows: `ArrowCmd`, `ArrowSlot`, `ArrowStatus` and the arrow
//! ledger of `ImpaledPower` (v0.113.0, #4181; v0.114.0 deletes the destroyed
//! arrow).
//!
//! Authority: v0.113.0 `sts2.dll`, SHA-256
//! `d009478a54a9b7c2396924a89618c50f9dcbf1503ee3fdb1e8d4aeee3bd66f24`, and
//! for every v0.114.0 change below the archived v0.114.0 `sts2.dll`
//! (`sim/dll-archive/v0.114.0`, commit `a7b9a9c0`).
//!
//! # v0.114.0
//!
//! v0.114.0 removes `ArrowSlot.DestroyAfterImpaled`, `ArrowStatus.Destroyed`
//! (the enum's fields are `value__`, `Retrieved`, `Away`), `ArrowCmd.
//! DestroyArrow` and `ImpaledPower.ForceRemoveArrow`; the `ArrowCmd` dump has
//! no `DestroyArrow` and `QuietusPower` no `AfterArrowShot`. So no arrow is
//! ever destroyed:
//!
//! * `ArrowCmd.RetrieveArrow` (`0x149af9`) throws only for `Status ==
//!   Retrieved` (IL_0002-IL_0013), then `Status = Retrieved` (IL_0014-IL_0016).
//! * `ArrowCmd/<DislodgeArrow>d__13::MoveNext` (`0x43d0c4`):
//!   `RemoveFirstArrow` (IL_0024), then always `Hook.AfterArrowDislodged`
//!   (IL_004c) and `RetrieveArrow` (IL_00ac).
//! * `ArrowCmd/<ImpaleTarget>d__10::MoveNext` (`0x43d24c`; `d__11`
//!   `0x43d618` the same): a target dead at entry now retrieves the shot slot
//!   (IL_0061-IL_0073; `d__11` IL_004b-IL_005d) before it returns, and after
//!   `Hook.AfterArrowImpaled` (IL_023e) the tail is only "target dead
//!   (IL_02a3) and the instance still holds the slot (IL_02c3) -> dislodge it
//!   (IL_02ec)".
//!
//! The bullets of the native model below that name `DestroyAfterImpaled`,
//! `Destroyed` or `DestroyArrow` describe v0.113.0 and are kept for the
//! diff; [`ArrowState`] implements the v0.114.0 commands.
//!
//! # The native model
//!
//! * `PlayerCombatState::.ctor` (IL_00d8-IL_00fd) creates the player's
//!   `_arrows` list and calls `GainArrow` (`0x12dd1b`) once per
//!   `CharacterModel.BaseArrowSlotCount`. `Fool::get_BaseArrowSlotCount`
//!   (`0xe39ad`) returns 1; the other characters inherit the base model's
//!   count, so only a Fool starts a combat holding an arrow. `GainArrow`
//!   appends a fresh `ArrowSlot` (`0x133ad2`: owner only, so `_status` is
//!   `Retrieved` and `DestroyAfterImpaled` false). The list lives for one
//!   combat; `ArrowCmd.GainArrowSlot` (`0x1484eb`) is the only other writer.
//! * `ArrowStatus` is `Retrieved` 0, `Away` 1, `Destroyed` 2 (its field
//!   constants). `ArrowSlot::get_IsAvailable` (`0x133a95`) is `Status ==
//!   Retrieved`.
//! * `ArrowCmd.TryGetNextArrowToShoot` (`0x148552`) is
//!   `Arrows.LastOrDefault(IsAvailable)`: the LAST available slot.
//! * `ArrowCmd/<TryShootArrow>d__9::MoveNext` (`0x439b6c`): no combat state
//!   -> null (IL_001a-IL_002d); otherwise the next slot (IL_0036-IL_0040); if
//!   there is one, `Status = Away` (IL_004e-IL_0054), a
//!   `CombatHistory.ArrowShot` entry (IL_0059-IL_006a) and
//!   `Hook.AfterArrowShot` (IL_0071-IL_0088), then the slot is returned.
//! * `ArrowCmd/<ShootArrowAtTarget>d__7` (`0x439830`) and `d__8`
//!   (`0x4399cc`): a dead target returns false before anything is shot
//!   (IL_001e-IL_002a); otherwise `TryShootArrow`; with no slot the call
//!   returns false and the attack never runs (IL_00a6-IL_00ab); with one it
//!   awaits `ImpaleTarget` and returns true.
//! * `ArrowCmd/<ImpaleTarget>d__10::MoveNext` (`0x438f70`, the
//!   `AttackCommand` form; `d__11` `0x4393c4` is the same with a caller
//!   action in place of the command): a dead target returns before the
//!   command runs (IL_005a-IL_006c); otherwise the command executes
//!   (IL_0091-IL_00ba), then the target's `ImpaledPower` whose `Applier` is
//!   the slot owner's creature is looked up (IL_0115-IL_013c); with none, a
//!   fresh one is applied with amount 1, that creature as applier and the
//!   playing card as source (IL_014c-IL_01a4). The slot is appended to its
//!   arrows (`ImpaledPower::AddArrow` `0xad3f2`, IL_01fe-IL_020f) and
//!   `Hook.AfterArrowImpaled` fires (IL_0214-IL_0232). Then a
//!   `DestroyAfterImpaled` slot is destroyed (IL_028c-IL_02ba); otherwise,
//!   when the target is now dead and still holds the slot, that arrow is
//!   dislodged at once (IL_031c-IL_0370).
//! * `ImpaledPower`: `HitCounter` starts at 3 (`get_CanonicalVars`
//!   `0xad386` IL_0008-IL_000f). `<AfterDamageReceived>d__24::MoveNext`
//!   (`0x37e600`) acts only when the receiver is the owner (IL_0027-IL_0033),
//!   the dealer is non-null (IL_003a-IL_0040) and is the applier
//!   (IL_0047-IL_0053), and the damage is a powered attack (IL_005a-IL_0065):
//!   `HitCounter -= 1` (IL_006d-IL_0077); at zero or below it is reset to 3
//!   (IL_008f-IL_0090) and the first arrow is dislodged (IL_009c-IL_00ae),
//!   then `RemoveIfNoArrows` (IL_0109). `<AfterDeath>d__25::MoveNext`
//!   (`0x37e7c0`), for the owner's own death while the applier lives
//!   (IL_0024-IL_0042), dislodges every arrow (`DislodgeAllArrows`
//!   `0x37e918`, first-to-last until none is left) and removes the power
//!   (IL_00b1).
//! * `ArrowCmd/<DislodgeArrow>d__13::MoveNext` (`0x438dc8`) removes the FIRST
//!   arrow (`ImpaledPower::RemoveFirstArrow` `0xad40c`). A
//!   `DestroyAfterImpaled` arrow becomes `Destroyed` and the command returns
//!   (IL_0037-IL_004a); any other fires `Hook.AfterArrowDislodged`
//!   (IL_004f-IL_006d) and is retrieved (`ArrowCmd.RetrieveArrow` `0x1484fd`:
//!   `Status = Retrieved`, `DestroyAfterImpaled = false`). The card-facing
//!   overload `d__12` (`0x438c1c`) throws when the target holds no
//!   `ImpaledPower` (IL_0038-IL_0049), picks the instance the player applied
//!   (IL_004a-IL_0067), runs `d__13`, then `RemoveIfNoArrows` (IL_00e9).
//! * `ImpaledPower/<RemoveIfNoArrows>d__22::MoveNext` (`0x37ead8`) removes the
//!   power only once its arrow list is empty and it is still on its owner.
//! * `ArrowCmd/<DestroyArrow>d__14::MoveNext` (`0x438b28`) returns for an
//!   already-destroyed slot; otherwise a living target drops the slot from
//!   its ledger (`ImpaledPower::ForceRemoveArrow` `0x37e9fc`, which also runs
//!   `RemoveIfNoArrows`), and the slot becomes `Destroyed` (IL_0099-IL_00a0).
//!
//! # This module
//!
//! [`ArrowState`] is the exact data those commands touch, for one player:
//! the ordered slots and, per impaled creature, the FIFO arrow ledger and
//! `HitCounter` of the `ImpaledPower` that player applied. Each command
//! returns the hook events it fires, in order, so the caller can dispatch
//! the listeners (`AfterArrowShot`, `AfterArrowImpaled`,
//! `AfterArrowDislodged`) and the power add/remove at the native points.
//! `engine::arrow_hooks` runs those listeners. The attack command itself (which `ImpaleTarget` awaits
//! between the shot and the impale), Aim's damage term and the creature's
//! `ImpaledPower` slot are the damage pipeline's and are not here.
//!
//! The state is not yet carried on `HotState`; see [`ArrowState`] for where
//! it is meant to live.

/// `ArrowStatus`: the slot's field constants. v0.114.0 has only `Retrieved`
/// and `Away` (v0.113.x's `Destroyed` 2 is gone with `ArrowCmd.DestroyArrow`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ArrowStatus {
    /// 0: in the quiver, available to shoot.
    Retrieved = 0,
    /// 1: shot, stuck in a creature (or in flight).
    Away = 1,
}

/// One `ArrowSlot`. v0.114.0's `ArrowSlot` holds only its owner, `_status`
/// and the `ArrowStatusUpdated` event (`DestroyAfterImpaled` is removed).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ArrowSlot {
    /// `ArrowSlot._status`.
    pub status: ArrowStatus,
}

impl ArrowSlot {
    /// `new ArrowSlot(owner)`: Retrieved.
    pub const FRESH: Self = Self {
        status: ArrowStatus::Retrieved,
    };

    /// `ArrowSlot::get_IsAvailable` (`0x133a95`).
    pub fn is_available(self) -> bool {
        self.status == ArrowStatus::Retrieved
    }
}

/// The player's `ImpaledPower` on one creature: its ordered arrows and its
/// `HitCounter`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Impaled {
    /// The impaled creature (`Monster.uid`, creation order).
    pub target_uid: u32,
    /// `ImpaledPower.Data.arrowSources`, in insertion order (slot indices).
    pub arrows: Vec<u8>,
    /// `ImpaledPower.HitCounter`.
    pub hit_counter: i32,
    /// Whether the instance is on the creature. `ImpaleTarget` builds the
    /// instance before `PowerCmd.Apply`, and `PowerCmd/<Apply>d__2::MoveNext`
    /// (`0x44b264`) returns without adding it while the combat is ending
    /// (IL_0039-IL_0045) or the target cannot receive powers
    /// (IL_0062-IL_006e); the arrow is still added to that detached
    /// instance (IL_01fe-IL_020f) and, the target being dead, dislodged
    /// from it at once.
    pub applied: bool,
}

/// `ImpaledPower`'s canonical `HitCounter` (`get_CanonicalVars` `0xad386`
/// IL_0008-IL_000f) and its reset value (`<AfterDamageReceived>d__24`
/// IL_008f).
pub const IMPALED_HIT_COUNTER: i32 = 3;

/// A hook or power command an arrow command fires, in native order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowEvent {
    /// `Hook.AfterArrowShot` (`TryShootArrow` IL_0088), after the
    /// `CombatHistory.ArrowShot` entry.
    Shot { slot: u8 },
    /// `PowerCmd.Apply(ImpaledPower, 1)` onto `target_uid`
    /// (`ImpaleTarget` IL_01a4): the creature gains the power.
    ImpaledApplied { target_uid: u32 },
    /// `Hook.AfterArrowImpaled` (`ImpaleTarget` IL_0232).
    Impaled { target_uid: u32, slot: u8 },
    /// `Hook.AfterArrowDislodged` (`DislodgeArrow` IL_006d), before the
    /// slot is retrieved. `applied` is whether the dislodged-from
    /// `ImpaledPower` instance was ever applied: only then does its
    /// `Applier` hold the player's creature (`PowerCmd/<Apply>d__2::MoveNext`
    /// `0x44b264` sets it at IL_013d, after the IsEnding and
    /// CanReceivePowers gates), which Epic Retrieval's listener tests.
    Dislodged {
        target_uid: u32,
        slot: u8,
        applied: bool,
    },
    /// `PowerCmd.Remove(ImpaledPower)` from `target_uid`
    /// (`RemoveIfNoArrows` IL_0046, `AfterDeath` IL_00b1).
    ImpaledRemoved { target_uid: u32 },
}

/// A refused arrow command: the native one throws, or the state is not one
/// the native command could have produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowError {
    /// `ArrowCmd.RetrieveArrow` (v0.114.0 `0x149af9`) throws on an
    /// already-retrieved slot (IL_0002-IL_0013).
    NotRetrievable { slot: u8 },
    /// `ArrowCmd/<DislodgeArrow>d__12` throws when the target holds no
    /// `ImpaledPower` of this player (IL_0038-IL_0049, IL_0062 `First`).
    NotImpaled { target_uid: u32 },
    /// A slot index past the player's slots.
    NoSuchSlot { slot: u8 },
    /// More slots than the `u8` index space.
    TooManySlots,
}

/// The arrow state of one player for one combat.
///
/// Meant to live on the player's combat state next to the piles (it is
/// `PlayerCombatState._arrows` plus the player's `ImpaledPower` ledgers),
/// as an additive `HotState` field in `src/hot.rs`; until that field and its
/// boundary projection exist, a Fool fight (the only character with a base
/// slot) is refused before any of this runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ArrowState {
    /// `PlayerCombatState._arrows`, in order.
    pub slots: Vec<ArrowSlot>,
    /// One entry per creature that holds this player's `ImpaledPower`, in
    /// application order.
    pub impaled: Vec<Impaled>,
    /// `CombatHistory.ArrowShot` entries this combat (`TryShootArrow`
    /// IL_0059-IL_006a).
    pub shots_this_combat: u32,
    /// `YahPower.Data.triggeredThisTurn` (v0.113.0 `YahPower::
    /// InitInternalData` `0xb5d39`): set by its `AfterArrowDislodged`
    /// (`<AfterArrowDislodged>d__8` `0x38eb44` IL_0052-IL_0053), cleared by
    /// its `BeforeSideTurnStart` on the owner's side (`0xb5d8b`
    /// IL_0016-IL_001c). Kept here because only a dislodge, which needs
    /// these arrows, can set it; see `engine::arrow_hooks`.
    pub yah_triggered_this_turn: bool,
}

impl ArrowState {
    /// `PlayerCombatState::.ctor` IL_00d8-IL_00fd: `base_slot_count` fresh
    /// slots (`Fool::get_BaseArrowSlotCount` `0xe39ad` = 1).
    pub fn new(base_slot_count: u8) -> Self {
        Self {
            slots: vec![ArrowSlot::FRESH; usize::from(base_slot_count)],
            impaled: Vec::new(),
            shots_this_combat: 0,
            yah_triggered_this_turn: false,
        }
    }

    /// `ArrowCmd.GainArrowSlot` (`0x1484eb`) -> `PlayerCombatState::GainArrow`
    /// (`0x12dd1b`): append one fresh slot.
    pub fn gain_slot(&mut self) -> Result<(), ArrowError> {
        if self.slots.len() >= usize::from(u8::MAX) {
            return Err(ArrowError::TooManySlots);
        }
        self.slots.push(ArrowSlot::FRESH);
        Ok(())
    }

    /// `PlayerCombatState::get_AvailableArrowCount` (`0x12db3a`).
    pub fn available_count(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_available()).count()
    }

    /// `ArrowCmd.TryGetNextArrowToShoot` (`0x148552`): the last available
    /// slot.
    pub fn next_to_shoot(&self) -> Option<u8> {
        self.slots
            .iter()
            .rposition(|slot| slot.is_available())
            .and_then(|index| u8::try_from(index).ok())
    }

    /// `ArrowCmd.PlayerHasAnyArrows` (`0x148534`).
    pub fn has_any_arrows(&self) -> bool {
        self.next_to_shoot().is_some()
    }

    fn slot_mut(&mut self, slot: u8) -> Result<&mut ArrowSlot, ArrowError> {
        self.slots
            .get_mut(usize::from(slot))
            .ok_or(ArrowError::NoSuchSlot { slot })
    }

    fn impaled_index(&self, target_uid: u32) -> Option<usize> {
        self.impaled
            .iter()
            .position(|entry| entry.target_uid == target_uid)
    }

    /// This player's `ImpaledPower` on `target_uid`, if any
    /// (`ArrowCmd.CreatureIsImpaledByPlayersArrow` `0x148598`).
    pub fn impaled_on(&self, target_uid: u32) -> Option<&Impaled> {
        self.impaled_index(target_uid)
            .map(|index| &self.impaled[index])
    }

    /// `ArrowCmd/<TryShootArrow>d__9::MoveNext` (`0x439b6c`) for a player in
    /// combat: the shot slot, now `Away`, or `None` with nothing changed.
    pub fn try_shoot(&mut self, events: &mut Vec<ArrowEvent>) -> Option<u8> {
        let slot = self.next_to_shoot()?;
        self.slots[usize::from(slot)].status = ArrowStatus::Away;
        self.shots_this_combat = self.shots_this_combat.saturating_add(1);
        events.push(ArrowEvent::Shot { slot });
        Some(slot)
    }

    /// The part of `ArrowCmd/<ImpaleTarget>d__10::MoveNext` (`0x438f70`)
    /// after the attack command has executed (IL_0115 onward), with no
    /// `AfterArrowImpaled` listener in between: [`Self::impale_attach`] then
    /// [`Self::impale_settle`].
    pub fn impale(
        &mut self,
        target_uid: u32,
        slot: u8,
        target_dead: bool,
        power_applies: bool,
        events: &mut Vec<ArrowEvent>,
    ) -> Result<(), ArrowError> {
        self.impale_attach(target_uid, slot, power_applies, events)?;
        self.impale_settle(target_uid, slot, target_dead, events)
    }

    /// `ImpaleTarget` IL_0115-IL_0232: find or apply the player's
    /// `ImpaledPower` on the target, append the slot (`ImpaledPower::
    /// AddArrow` `0xad3f2`, IL_01fe-IL_020f), then `Hook.AfterArrowImpaled`
    /// (IL_0214-IL_0232), whose listeners the caller runs before
    /// [`Self::impale_settle`].
    ///
    /// `power_applies` is whether a fresh `PowerCmd.Apply` would add the
    /// power now (not ending, target can receive powers); the caller reads
    /// it. A target already dead before the command never reaches here
    /// (IL_005a-IL_006c returns first).
    pub fn impale_attach(
        &mut self,
        target_uid: u32,
        slot: u8,
        power_applies: bool,
        events: &mut Vec<ArrowEvent>,
    ) -> Result<(), ArrowError> {
        self.slot_mut(slot)?;
        let index = match self.impaled_index(target_uid) {
            Some(index) => index,
            None => {
                self.impaled.push(Impaled {
                    target_uid,
                    arrows: Vec::new(),
                    hit_counter: IMPALED_HIT_COUNTER,
                    applied: power_applies,
                });
                if power_applies {
                    events.push(ArrowEvent::ImpaledApplied { target_uid });
                }
                self.impaled.len() - 1
            }
        };
        self.impaled[index].arrows.push(slot);
        events.push(ArrowEvent::Impaled { target_uid, slot });
        Ok(())
    }

    /// v0.114.0 `ArrowCmd/<ImpaleTarget>d__10::MoveNext` (`0x43d24c`)
    /// after the `AfterArrowImpaled` listeners (IL_023e): when the target is
    /// now dead (IL_0299-IL_02a8, read after the listeners) and the instance
    /// still holds the slot (IL_02ad-IL_02c8), that arrow is dislodged
    /// (IL_02ca-IL_02ec). The v0.113.x `DestroyAfterImpaled -> DestroyArrow`
    /// arm before it is gone. A listener's kill already ran
    /// `ImpaledPower.AfterDeath`, which emptied the instance: then it holds
    /// nothing and nothing more happens here.
    pub fn impale_settle(
        &mut self,
        target_uid: u32,
        slot: u8,
        target_dead: bool,
        events: &mut Vec<ArrowEvent>,
    ) -> Result<(), ArrowError> {
        self.slot_mut(slot)?;
        if let Some(index) = self.impaled_index(target_uid)
            && target_dead
            && self.impaled[index].arrows.contains(&slot)
        {
            self.dislodge_first_at(index, events)?;
            self.remove_if_no_arrows(target_uid, events);
        }
        Ok(())
    }

    /// v0.114.0 `ArrowCmd/<DislodgeArrow>d__13::MoveNext` (`0x43d0c4`) on
    /// the ledger at `index`: `ImpaledPower::RemoveFirstArrow` (IL_0024),
    /// `Hook.AfterArrowDislodged` (IL_004c), then `ArrowCmd.RetrieveArrow`
    /// (IL_00ac). Every dislodged arrow fires the hook and is retrieved; the
    /// v0.113.x destroyed-arrow early return is gone.
    fn dislodge_first_at(
        &mut self,
        index: usize,
        events: &mut Vec<ArrowEvent>,
    ) -> Result<(), ArrowError> {
        let target_uid = self.impaled[index].target_uid;
        if self.impaled[index].arrows.is_empty() {
            // `ImpaledPower::RemoveFirstArrow` (`0xad40c`) throws.
            return Err(ArrowError::NotImpaled { target_uid });
        }
        let slot = self.impaled[index].arrows.remove(0);
        self.slot_mut(slot)?;
        let applied = self.impaled[index].applied;
        events.push(ArrowEvent::Dislodged {
            target_uid,
            slot,
            applied,
        });
        self.retrieve(slot)
    }

    /// v0.114.0 `ArrowCmd.RetrieveArrow` (`0x149af9`): throws for a
    /// `Retrieved` slot (IL_0002-IL_0013), else `Status = Retrieved`
    /// (IL_0014-IL_0016). It is also what `ImpaleTarget` now calls for a
    /// target already dead at entry (`<ImpaleTarget>d__10` IL_0061-IL_0073).
    pub fn retrieve(&mut self, slot: u8) -> Result<(), ArrowError> {
        let entry = self.slot_mut(slot)?;
        if entry.status != ArrowStatus::Away {
            return Err(ArrowError::NotRetrievable { slot });
        }
        entry.status = ArrowStatus::Retrieved;
        Ok(())
    }

    /// `ImpaledPower/<RemoveIfNoArrows>d__22::MoveNext` (`0x37ead8`): an
    /// empty ledger leaves; only an applied one is a `PowerCmd.Remove`
    /// (IL_0031-IL_0046 test that the owner still holds it).
    fn remove_if_no_arrows(&mut self, target_uid: u32, events: &mut Vec<ArrowEvent>) {
        if let Some(index) = self.impaled_index(target_uid)
            && self.impaled[index].arrows.is_empty()
        {
            let applied = self.impaled.remove(index).applied;
            if applied {
                events.push(ArrowEvent::ImpaledRemoved { target_uid });
            }
        }
    }

    /// `ArrowCmd/<DislodgeArrow>d__12::MoveNext` (`0x438c1c`), the
    /// card-facing dislodge (Recall, Uproot, Wrest).
    pub fn dislodge(
        &mut self,
        target_uid: u32,
        events: &mut Vec<ArrowEvent>,
    ) -> Result<(), ArrowError> {
        let index = self
            .impaled_index(target_uid)
            .ok_or(ArrowError::NotImpaled { target_uid })?;
        self.dislodge_first_at(index, events)?;
        self.remove_if_no_arrows(target_uid, events);
        Ok(())
    }

    /// `ImpaledPower/<AfterDamageReceived>d__24::MoveNext` (`0x37e600`) for
    /// one damage result on `target_uid` whose dealer is this player and
    /// whose props are a powered attack; the caller applies the other three
    /// gates (receiver is the owner, non-null dealer, dealer is the applier).
    pub fn after_powered_hit(
        &mut self,
        target_uid: u32,
        events: &mut Vec<ArrowEvent>,
    ) -> Result<(), ArrowError> {
        let Some(index) = self.impaled_index(target_uid) else {
            return Ok(());
        };
        let entry = &mut self.impaled[index];
        entry.hit_counter -= 1;
        if entry.hit_counter > 0 {
            return Ok(());
        }
        entry.hit_counter = IMPALED_HIT_COUNTER;
        self.dislodge_first_at(index, events)?;
        self.remove_if_no_arrows(target_uid, events);
        Ok(())
    }

    /// `ImpaledPower/<AfterDeath>d__25::MoveNext` (`0x37e7c0`) for the death
    /// of `target_uid` while this player lives: every arrow is dislodged,
    /// first to last, then the power is removed.
    pub fn after_target_death(
        &mut self,
        target_uid: u32,
        events: &mut Vec<ArrowEvent>,
    ) -> Result<(), ArrowError> {
        let Some(index) = self.impaled_index(target_uid) else {
            return Ok(());
        };
        while !self.impaled[index].arrows.is_empty() {
            self.dislodge_first_at(index, events)?;
        }
        if self.impaled.remove(index).applied {
            events.push(ArrowEvent::ImpaledRemoved { target_uid });
        }
        Ok(())
    }
}

impl ArrowState {
    /// The boundary wire form `[slots, impaled, shots]`, with a fourth
    /// `true` while [`Self::yah_triggered_this_turn`] holds (see the
    /// `fool_arrows` player field in `boundary.rs`).
    pub fn to_wire(&self) -> serde_json::Value {
        let slots = self
            .slots
            .iter()
            // v0.114.0: the second element was `DestroyAfterImpaled`, which no
            // longer exists; it stays a constant `false` so the wire's shape
            // (and every pinned Fool document) is unchanged.
            .map(|slot| serde_json::json!([slot.status as u8, false]))
            .collect::<Vec<_>>();
        let impaled = self
            .impaled
            .iter()
            .map(|entry| {
                serde_json::json!([
                    entry.target_uid,
                    entry.arrows,
                    entry.hit_counter,
                    entry.applied
                ])
            })
            .collect::<Vec<_>>();
        if self.yah_triggered_this_turn {
            // Only while Yah has fired this turn, so every other state keeps
            // its three-element form.
            serde_json::json!([slots, impaled, self.shots_this_combat, true])
        } else {
            serde_json::json!([slots, impaled, self.shots_this_combat])
        }
    }

    /// Parse [`Self::to_wire`], refusing a state no arrow command leaves
    /// between actions: an `Away` slot is held by exactly one ledger and
    /// every held slot is `Away` (`ImpaleTarget` appends only a shot slot;
    /// a dislodge takes it out before it leaves `Away`), a ledger is
    /// never empty (`RemoveIfNoArrows`), and `HitCounter` is in `1..=3`
    /// (`<AfterDamageReceived>d__24` resets it at zero).
    pub fn from_wire(value: &serde_json::Value) -> Result<Self, &'static str> {
        let rows = value.as_array().ok_or("expected [slots, impaled, shots]")?;
        let (slots, impaled, shots, yah) = match rows.as_slice() {
            [slots, impaled, shots] => (slots, impaled, shots, false),
            [slots, impaled, shots, yah] => {
                if yah.as_bool() != Some(true) {
                    return Err("the Yah flag is written only as true");
                }
                (slots, impaled, shots, true)
            }
            _ => return Err("expected exactly [slots, impaled, shots(, yah)]"),
        };
        let mut state = Self {
            yah_triggered_this_turn: yah,
            ..Self::default()
        };
        for slot in slots.as_array().ok_or("arrow slots must be a list")? {
            let pair = slot
                .as_array()
                .ok_or("arrow slot must be [status, destroy]")?;
            let [status, destroy] = pair.as_slice() else {
                return Err("arrow slot must be exactly [status, destroy]");
            };
            // v0.114.0 `ArrowStatus` is Retrieved 0 / Away 1 only.
            let status = match status.as_u64() {
                Some(0) => ArrowStatus::Retrieved,
                Some(1) => ArrowStatus::Away,
                _ => return Err("arrow status outside Retrieved/Away"),
            };
            // No v0.114.0 arrow is destroy-marked (`DestroyAfterImpaled` is
            // removed), so the retired second element is only ever false.
            if destroy.as_bool() != Some(false) {
                return Err("the retired destroy flag is written only as false");
            }
            if state.slots.len() >= usize::from(u8::MAX) {
                return Err("too many arrow slots");
            }
            state.slots.push(ArrowSlot { status });
        }
        let mut held = vec![false; state.slots.len()];
        for entry in impaled.as_array().ok_or("impaled ledgers must be a list")? {
            let row = entry
                .as_array()
                .ok_or("impaled ledger must be [uid, arrows, hit_counter, applied]")?;
            let [uid, arrows, hit_counter, applied] = row.as_slice() else {
                return Err("impaled ledger must be exactly [uid, arrows, hit_counter, applied]");
            };
            let target_uid = uid
                .as_u64()
                .and_then(|uid| u32::try_from(uid).ok())
                .ok_or("impaled target uid out of range")?;
            if state.impaled_index(target_uid).is_some() {
                return Err("two impaled ledgers for one creature");
            }
            let mut slots_held = Vec::new();
            for arrow in arrows.as_array().ok_or("impaled arrows must be a list")? {
                let slot = arrow
                    .as_u64()
                    .and_then(|slot| u8::try_from(slot).ok())
                    .filter(|slot| usize::from(*slot) < state.slots.len())
                    .ok_or("impaled arrow names no slot")?;
                if held[usize::from(slot)]
                    || state.slots[usize::from(slot)].status != ArrowStatus::Away
                {
                    return Err("impaled arrow is held twice or is not Away");
                }
                held[usize::from(slot)] = true;
                slots_held.push(slot);
            }
            if slots_held.is_empty() {
                return Err("an empty impaled ledger is removed natively");
            }
            let hit_counter = hit_counter
                .as_i64()
                .and_then(|value| i32::try_from(value).ok())
                .filter(|value| (1..=IMPALED_HIT_COUNTER).contains(value))
                .ok_or("impaled hit counter outside 1..=3")?;
            state.impaled.push(Impaled {
                target_uid,
                arrows: slots_held,
                hit_counter,
                applied: applied
                    .as_bool()
                    .ok_or("impaled applied flag must be boolean")?,
            });
        }
        if state
            .slots
            .iter()
            .zip(&held)
            .any(|(slot, held)| (slot.status == ArrowStatus::Away) != *held)
        {
            return Err("an Away arrow is held by no impaled ledger");
        }
        state.shots_this_combat = shots
            .as_u64()
            .and_then(|shots| u32::try_from(shots).ok())
            .ok_or("arrow shot count out of range")?;
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v0.114.0: an arrow impaled on a target that survives stays impaled
    /// (no `DestroyAfterImpaled` arm); a dead target's arrow is dislodged,
    /// fires `AfterArrowDislodged` and is retrieved.
    #[test]
    fn v0114_an_impaled_arrow_stays_or_is_dislodged_and_retrieved() {
        let mut arrows = ArrowState::new(1);
        let mut events = Vec::new();
        let slot = arrows.try_shoot(&mut events).unwrap();
        arrows.impale(5, slot, false, true, &mut events).unwrap();
        assert_eq!(arrows.slots[0].status, ArrowStatus::Away);
        assert_eq!(arrows.impaled_on(5).unwrap().arrows, [slot]);
        assert_eq!(
            events,
            [
                ArrowEvent::Shot { slot },
                ArrowEvent::ImpaledApplied { target_uid: 5 },
                ArrowEvent::Impaled {
                    target_uid: 5,
                    slot
                },
            ]
        );

        let mut arrows = ArrowState::new(1);
        let mut events = Vec::new();
        let slot = arrows.try_shoot(&mut events).unwrap();
        arrows.impale(5, slot, true, false, &mut events).unwrap();
        assert_eq!(arrows.slots[0].status, ArrowStatus::Retrieved);
        assert!(arrows.impaled_on(5).is_none());
        assert_eq!(
            events.last(),
            Some(&ArrowEvent::Dislodged {
                target_uid: 5,
                slot,
                applied: false
            })
        );
    }

    /// v0.114.0 `DislodgeArrow` (`0x43d0c4`) always fires the hook, then
    /// retrieves; `RetrieveArrow` (`0x149af9`) throws only for a Retrieved
    /// slot.
    #[test]
    fn v0114_every_dislodge_fires_and_retrieves() {
        let mut arrows = ArrowState::new(2);
        let mut events = Vec::new();
        for _ in 0..2 {
            let slot = arrows.try_shoot(&mut events).unwrap();
            arrows.impale(9, slot, false, true, &mut events).unwrap();
        }
        events.clear();
        arrows.after_target_death(9, &mut events).unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, ArrowEvent::Dislodged { .. }))
                .count(),
            2
        );
        assert!(arrows.slots.iter().all(|slot| slot.is_available()));
        assert_eq!(
            arrows.retrieve(0),
            Err(ArrowError::NotRetrievable { slot: 0 })
        );
    }

    /// The wire keeps `[status, false]`: status 2 (v0.113.x `Destroyed`) and
    /// a true destroy flag are not v0.114.0 states.
    #[test]
    fn v0114_the_slot_wire_has_no_destroyed_arrow() {
        let arrows = ArrowState::new(1);
        let wire = arrows.to_wire();
        assert_eq!(wire, serde_json::json!([[[0, false]], [], 0]));
        assert_eq!(ArrowState::from_wire(&wire), Ok(arrows));
        assert_eq!(
            ArrowState::from_wire(&serde_json::json!([[[2, false]], [], 1])),
            Err("arrow status outside Retrieved/Away")
        );
        assert_eq!(
            ArrowState::from_wire(&serde_json::json!([[[0, true]], [], 1])),
            Err("the retired destroy flag is written only as false")
        );
    }
}

//! The Fool's play-count, play-veto and death-listener powers (v0.113.0,
//! #4181, Fool part 3d).
//!
//! Authority: v0.113.0 `sts2.dll`, SHA-256
//! `d009478a54a9b7c2396924a89618c50f9dcbf1503ee3fdb1e8d4aeee3bd66f24`.
//!
//! * `KiVersePower` (`get_Type` `0xadf95` Buff 1, `get_StackType` `0xadf98`
//!   Counter 1) is a `GeneratePlayCount` modifier ([`ki_verse_applies`]).
//!   `Hook::ModifyCardPlayCount` (`0x1194c4`) folds every listener's answer
//!   and collects the ones that changed the count (IL_0037-IL_003f) for
//!   `AfterModifyingCardPlayCount`, so Ki Verse's `PowerCmd.Decrement` runs
//!   exactly for the plays it added a body to, as One-Two Punch's does.

use crate::catalog::CardSpec;
use crate::engine::{EngineRefusal, Event, Subject};
use crate::hot::HotState;
use crate::ids::PowerId;
use crate::powers::SlotWire;

/// `KiVersePower::ModifyCardPlayCount` (`0xadf9c`): the play count unchanged
/// unless the card's owner is the power's owner (IL_000c-IL_001f; solo every
/// played card is the owner's) and its live `CardModel.Tags` contain Wah 6,
/// Cho 7 or Ki 8 (IL_0021-IL_004c, through `get_Tags`, so Ki Whip's override
/// counts: [`crate::engine::melody::card_tag_bits`]); then `playCount + 1`
/// (IL_004d-IL_0050), whatever the amount. Its
/// `<AfterModifyingCardPlayCount>d__5::MoveNext` (`0x37fba4`) is a cosmetic
/// Flash and `PowerCmd.Decrement(this)` IL_0024, so a power at one is
/// removed after its one extra body.
///
/// v0.114.0 `KiVersePower::ModifyCardPlayCount` (RVA `0xae79f`): the same
/// owner test (IL_0001-IL_0015), then only Wah 6 (IL_0016-IL_0022) or Cho 7
/// (IL_0024-IL_0030) through `get_Tags`; the v0.113.x Ki 8 test is gone, so
/// a Ki-only card (Ki Whip's override included) gets no extra body and no
/// Decrement.
pub(crate) fn ki_verse_applies(state: &HotState, spec: &CardSpec) -> bool {
    use crate::engine::melody::MelodyTag;
    state.powers.value(PowerId::KiVerse) > 0
        && crate::engine::melody::card_tag_bits(spec)
            & (MelodyTag::Wah.bit() | MelodyTag::Cho.bit())
            != 0
}

/// `CompostPower/<AfterDeath>d__8::MoveNext` (v0.115.0 `0x38992c`) for any
/// actual death: an enemy's, or a player-side pet's (Wuppy, Osty).
///
/// v0.115.0 `CompostPower::AfterDeath` (`0xac080`) stores
/// `wasRemovalPrevented` in place of the target, and the body returns only
/// when the removal was prevented (IL_001d-IL_0025). v0.114.0 (`0x37b544`
/// IL_001d-IL_0035) returned for a dead creature on the owner's side
/// instead, so a pet's death now grants. The engine calls this only from
/// actual-death walks (`Hook.AfterDeath` with `wasRemovalPrevented` false,
/// `KillWithoutCheckingWinCondition` `0x459f34` IL_03bf); a `ShouldDie`
/// veto (IL_082e passes true) never reaches it. Then a cosmetic Flash, and
/// for each creature of `CombatState.GetTeammatesOf(owner)` (the owner's
/// whole side, the owner included) that `<>c::<AfterDeath>b__8_0` keeps
/// (non-null, alive, `IsPlayer`), `PlayerCmd.GainEnergy(Amount,
/// creature.Player)` (IL_002a-IL_0095). `<GainEnergy>d__3` returns while the
/// combat is ending, and `NoEnergyGainPower` (`Hook.ModifyEnergyGain`)
/// zeroes the owner's gain. Recipients are
/// [`crate::engine::allies::living_keys`], owner then the remote teammate,
/// the order Energy Surge uses: the two gains touch disjoint resources and
/// commute.
pub(crate) fn compost_after_death(state: &mut HotState) -> Result<(), EngineRefusal> {
    let amount = state.powers.value(PowerId::Compost);
    if amount <= 0 || crate::engine::damage::damage_combat_is_ending(state) {
        return Ok(());
    }
    let recipients = crate::engine::allies::living_keys(state).collect::<Vec<_>>();
    for key in recipients {
        if key == 0 && state.fanouts.no_energy_gain() {
            continue;
        }
        crate::engine::allies::gain_energy(state, key, amount)?;
    }
    Ok(())
}

/// One `ShowOffPower` instance: its `Amount`, its `ShowOffInstance` (the
/// Show Off card that applied it, named by uid) and its v0.115.0
/// `ShowOffPower/Data` (`InitInternalData` `0xb4617`, `.ctor` `0x399196`).
///
/// `ShowOffPower` (`get_Type` `0xb45f7` Buff 1, `get_StackType` `0xb45fa`
/// Counter 1, `get_InstanceType` `0xb45fd` 1) is instanced: every
/// `PowerCmd.Apply<ShowOffPower>` is a new object with fresh data, so the
/// instances are kept in acquisition order rather than summed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShowOffInstance {
    /// The linked Show Off card's uid (`ShowOffPower::_showOffInstance`).
    pub card_uid: u32,
    /// The instance's `Amount`.
    pub amount: i32,
    /// `Data.shotSource`: the card whose arrow shot latched this instance
    /// ([`show_off_after_arrow_shot`]).
    pub shot_source: Option<u32>,
    /// Whether `Data.shotCommand` is set: an `AttackCommand` of
    /// `shot_source` began after the shot ([`show_off_before_attack`]).
    pub shot_bound: bool,
}

impl ShowOffInstance {
    /// A freshly applied instance: no latch.
    pub fn new(card_uid: u32, amount: i32) -> Self {
        Self {
            card_uid,
            amount,
            shot_source: None,
            shot_bound: false,
        }
    }
}

/// `Show Off`'s `CurrentAim` for card `uid`: `BaseAim + IncreasedAim`
/// (`ShowOff::UpdateAim` `0xfc304`), the `AimPower` var its `OnPlay` reads.
///
/// `IncreasedAim` is the card object's own field: a grown card keeps it in
/// combat and pushes it to its `DeckVersion` (`ShowOff::IncreaseAim`
/// `0xfc2cf`), and `MutableClone` copies it to a clone. The growth ledger
/// names the grown card by uid, so a Show Off that is not in it while some
/// other Show Off has grown could be a copy of a grown one, which the
/// ledger cannot tell: that play refuses by name.
pub(crate) fn show_off_current_aim(
    state: &HotState,
    uid: u32,
    base_aim: i32,
) -> Result<i32, EngineRefusal> {
    let growth = state.fanouts.fool_show_off_growth();
    match growth.iter().find(|(card, _)| *card == uid) {
        Some((_, increased)) => base_aim
            .checked_add(*increased)
            .ok_or(EngineRefusal::CounterOverflow("Show Off Aim")),
        None if growth.is_empty() => Ok(base_aim),
        None => Err(EngineRefusal::MalformedArgs(
            "Show Off copy of a grown Show Off",
        )),
    }
}

/// `PowerCmd.Apply<ShowOffPower>(owner, amount, owner, card)` then
/// `set_ShowOffInstance(card)` on the returned instance (`ShowOff/<OnPlay>
/// d__17::MoveNext` `0x40b56c` IL_00b3-IL_0149): a new instance, linked to
/// the card. `PowerCmd/<Apply>d__1`1` returns null while the combat is
/// ending, and the link is set only on a non-null result (IL_0141-IL_0145).
/// The Type-1 `AfterPowerAmountChanged` walk is inert for an owner-applied
/// owner Buff and is elided only on an exact listener set.
pub(crate) fn apply_show_off_power(
    state: &mut HotState,
    card_uid: u32,
    amount: i32,
) -> Result<(), EngineRefusal> {
    if amount == 0 || crate::engine::damage::damage_combat_is_ending(state) {
        return Ok(());
    }
    if amount < 0 {
        return Err(EngineRefusal::MalformedArgs("Show Off amount"));
    }
    if !crate::engine::damage::player_type_one_listener_order_is_exact(state) {
        return Err(EngineRefusal::MalformedArgs(
            "Show Off AfterPowerAmountChanged order",
        ));
    }
    let mut instances = state.fanouts.fool_show_off().to_vec();
    instances.push(ShowOffInstance::new(card_uid, amount));
    state.fanouts.set_fool_show_off(instances);
    Ok(())
}

/// Every `ShowOffPower::AfterArrowShot` (v0.115.0 `0xb4620`) for the owner's
/// arrow shot by card `source_uid`.
///
/// Each instance: nothing unless the shooter is the owner (IL_000c-IL_0018;
/// every modeled shot is the player's card), the slot is non-null
/// (IL_0020; `TryShootArrow` raises the hook only for a shot slot), the card
/// source is non-null (IL_0029) and `Data.shotSource` is still null
/// (IL_0033-IL_0040); then `shotSource = card` (IL_0048-IL_004b). The caller
/// runs it inside the `Hook.AfterArrowShot` walk, whose IsEnding gate it
/// shares (`arrow_hooks::after_arrow_shot`): a player power listener, before
/// the relic and card listeners, and it writes only its own data.
pub(crate) fn show_off_after_arrow_shot(state: &mut HotState, source_uid: u32) {
    if state
        .fanouts
        .fool_show_off()
        .iter()
        .all(|instance| instance.shot_source.is_some())
    {
        return;
    }
    let instances = state
        .fanouts
        .fool_show_off()
        .iter()
        .map(|instance| ShowOffInstance {
            shot_source: instance.shot_source.or(Some(source_uid)),
            ..*instance
        })
        .collect();
    state.fanouts.set_fool_show_off(instances);
}

/// Every `ShowOffPower::BeforeAttack` (v0.115.0 `0xb4678`) for an
/// `AttackCommand` the player's creature starts with card source
/// `source_uid`. Returns whether this command bound an instance.
///
/// Each instance: nothing unless `command.Attacker` is the owner
/// (IL_000c-IL_0018), `Data.shotSource` is set (IL_0027-IL_002d) and
/// `Data.shotCommand` is still null (IL_002f-IL_0035), and the command's
/// `ModelSource` is that card (IL_003d-IL_0049); then `shotCommand =
/// command` (IL_0051-IL_0053). No props test: Rain Shot's props-8
/// `AttackContext` command binds as an arrow command does. An Osty command's
/// `Attacker` is the pet, never the owner.
pub(crate) fn show_off_before_attack(state: &mut HotState, source_uid: Option<u32>) -> bool {
    let Some(source_uid) = source_uid else {
        return false;
    };
    if !state
        .fanouts
        .fool_show_off()
        .iter()
        .any(|instance| instance.shot_source == Some(source_uid) && !instance.shot_bound)
        || crate::engine::damage::damage_combat_is_ending(state)
        || !crate::engine::damage::player_hooks_live(state)
    {
        return false;
    }
    let instances = state
        .fanouts
        .fool_show_off()
        .iter()
        .map(|instance| ShowOffInstance {
            shot_bound: instance.shot_bound || instance.shot_source == Some(source_uid),
            ..*instance
        })
        .collect();
    state.fanouts.set_fool_show_off(instances);
    true
}

/// Every `ShowOffPower/<AfterAttack>d__15::MoveNext` (v0.115.0 `0x3991c4`)
/// for the command [`show_off_before_attack`] bound (`bound_here`): the
/// instances whose `Data.shotCommand` is that command (IL_0024-IL_0030) are
/// removed (`PowerCmd.Remove(this)` IL_0035). `Hook.AfterAttack` is gated as
/// every AfterAttack listener of the player's (no walk while the combat is
/// ending or the player's hooks are off).
pub(crate) fn show_off_after_attack(
    state: &mut HotState,
    source_uid: Option<u32>,
    bound_here: bool,
) {
    let Some(source_uid) = source_uid else {
        return;
    };
    if !bound_here
        || crate::engine::damage::damage_combat_is_ending(state)
        || !crate::engine::damage::player_hooks_live(state)
    {
        return;
    }
    let instances: Vec<_> = state
        .fanouts
        .fool_show_off()
        .iter()
        .filter(|instance| !(instance.shot_bound && instance.shot_source == Some(source_uid)))
        .copied()
        .collect();
    state.fanouts.set_fool_show_off(instances);
}

/// After a card's whole arrow shot (shot, attack command, impale), no
/// instance may still be latched to it.
///
/// `ShowOffPower/<AfterCardPlayed>d__16::MoveNext` (v0.115.0 `0x3992a0`)
/// removes an instance whose `Data.shotSource` is the played card
/// (IL_0024-IL_0042). Every modeled shot is followed at once by an
/// `AttackCommand` of the same card, which binds every instance the shot
/// latched ([`show_off_before_attack`]), and that command's `AfterAttack`
/// removes them ([`show_off_after_attack`]); so `AfterCardPlayed` finds
/// nothing, except while the combat is ending, when its walk does not run
/// either. A latch that outlived its arrow command anyway is a shape this
/// engine does not carry to `AfterCardPlayed`: refused by name.
pub(crate) fn show_off_require_released(
    state: &HotState,
    source_uid: u32,
) -> Result<(), EngineRefusal> {
    if crate::engine::damage::damage_combat_is_ending(state)
        || !crate::engine::damage::player_hooks_live(state)
        || !state
            .fanouts
            .fool_show_off()
            .iter()
            .any(|instance| instance.shot_source == Some(source_uid))
    {
        return Ok(());
    }
    Err(EngineRefusal::PowerOrderNotModeled(
        "Show Off latch outlived its arrow command",
    ))
}

/// Every `ShowOffPower/<AfterDeath>d__14::MoveNext` (v0.115.0 `0x399388`)
/// for the actual death of the monster at `target`, in acquisition order.
///
/// `kill_source` is the `source` argument of `Hook.AfterDeath`, the kill's
/// card source (`CreatureCmd/<KillWithoutCheckingWinCondition>d__21`
/// `0x459f34` IL_03b9-IL_03c2): `Some(Some(card))`, `Some(None)` for a null
/// source, `None` when this death walk does not know it.
///
/// Each instance: nothing unless `Data.shotCommand` is set (IL_0027-IL_002f),
/// `source == Data.shotSource` (IL_0034-IL_0042), the dead creature is not on
/// the owner's side (IL_0047-IL_005f; the walk reaches this only for a
/// monster), the removal was not prevented (IL_0064-IL_006c; this is the
/// actual-death walk) and `CountsAsKill(target)` (IL_0071-IL_007e). Then both
/// data fields are cleared (IL_0083-IL_008c), a cosmetic Flash,
/// `ShowOffInstance?.IncreaseAim(Amount)` (IL_0097-IL_00a9; no ending guard)
/// and `PowerCmd.Remove(this)` (IL_00af). The growth lands on the card's
/// ledger row, which also marks its `DeckVersion` grown.
///
/// `ShowOffPower::CountsAsKill` (`0xb47cb`): false for an `IllusionPower`
/// holder (IL_0001-IL_000a: Parafright and Eye With Teeth,
/// [`crate::engine::monsters::is_illusion`]); otherwise
/// `Powers.All(p => p is MinionPower || p.ShouldOwnerDeathTriggerFatal())`
/// (`<CountsAsKill>b__17_0` `0x3991b2`). The only `ShouldOwnerDeathTriggerFatal`
/// overrides are `MinionPower` (`0xb1632`, now accepted by the `isinst`) and
/// `ReattachPower` (`0xb35c9`, Decimillipede segments, whose answer depends
/// on the siblings at that instant: a segment death with a bound instance
/// refuses by name). So a minion's death now counts (v0.114.0 required every
/// power's `ShouldOwnerDeathTriggerFatal`, which `MinionPower` answers false).
/// The power is no longer removed at the owner's side end (v0.114.0
/// `<AfterSideTurnEnd>d__11` `0x38b074` is gone).
pub(crate) fn show_off_after_enemy_death(
    state: &mut HotState,
    target: usize,
    kill_source: Option<Option<u32>>,
) -> Result<(), EngineRefusal> {
    if !state
        .fanouts
        .fool_show_off()
        .iter()
        .any(|instance| instance.shot_bound)
    {
        return Ok(());
    }
    let Some(kill_source) = kill_source else {
        return Err(EngineRefusal::PowerOrderNotModeled(
            "Show Off AfterDeath from a death whose source is not carried",
        ));
    };
    let Some(kill_source) = kill_source else {
        return Ok(());
    };
    let matching = |instance: &ShowOffInstance| {
        instance.shot_bound && instance.shot_source == Some(kill_source)
    };
    if !state.fanouts.fool_show_off().iter().any(matching) {
        return Ok(());
    }
    let monster = state
        .monsters
        .get(target)
        .ok_or(EngineRefusal::MalformedArgs("Show Off death target"))?;
    if crate::engine::monsters::is_illusion(monster.kind) {
        return Ok(());
    }
    if monster.kind == crate::ids::MonsterKind::DecimillipedeSegment {
        return Err(EngineRefusal::MalformedArgs(
            "Show Off on a Decimillipede segment death",
        ));
    }
    let mut growth = state.fanouts.fool_show_off_growth().to_vec();
    let mut kept = Vec::new();
    for instance in state.fanouts.fool_show_off().iter().copied() {
        if !matching(&instance) {
            kept.push(instance);
            continue;
        }
        match growth
            .iter_mut()
            .find(|(card, _)| *card == instance.card_uid)
        {
            Some((_, increased)) => {
                *increased = increased
                    .checked_add(instance.amount)
                    .ok_or(EngineRefusal::CounterOverflow("Show Off growth"))?;
            }
            None => growth.push((instance.card_uid, instance.amount)),
        }
    }
    state.fanouts.set_fool_show_off(kept);
    state.fanouts.set_fool_show_off_growth(growth);
    Ok(())
}

/// The boundary wire form of the live Show Off instances, in acquisition
/// order: `[card uid, amount]` for an unlatched instance, `[card uid, amount,
/// shot source uid, shot command bound]` for a latched one (v0.115.0
/// `ShowOffPower/Data`).
pub fn show_off_instances_to_wire(instances: &[ShowOffInstance]) -> serde_json::Value {
    serde_json::Value::Array(
        instances
            .iter()
            .map(|instance| match instance.shot_source {
                None => serde_json::json!([instance.card_uid, instance.amount]),
                Some(source) => serde_json::json!([
                    instance.card_uid,
                    instance.amount,
                    source,
                    instance.shot_bound
                ]),
            })
            .collect(),
    )
}

/// Parse [`show_off_instances_to_wire`].
pub fn show_off_instances_from_wire(
    value: &serde_json::Value,
) -> Result<Vec<ShowOffInstance>, &'static str> {
    let rows = value
        .as_array()
        .ok_or("expected [[card uid, amount, ...], ...]")?;
    rows.iter()
        .map(|row| {
            let row = row.as_array().ok_or("expected a Show Off instance row")?;
            let (card_uid, amount) = match row.as_slice() {
                [uid, amount] | [uid, amount, _, _] => (uid, amount),
                _ => return Err("expected [card uid, amount] or [.., shot source, bound]"),
            };
            let mut instance = ShowOffInstance::new(
                card_uid
                    .as_u64()
                    .and_then(|uid| u32::try_from(uid).ok())
                    .ok_or("Show Off card uid outside u32")?,
                amount
                    .as_i64()
                    .and_then(|amount| i32::try_from(amount).ok())
                    .filter(|amount| *amount > 0)
                    .ok_or("Show Off amount is not a positive i32")?,
            );
            if let [_, _, source, bound] = row.as_slice() {
                instance.shot_source = Some(
                    source
                        .as_u64()
                        .and_then(|uid| u32::try_from(uid).ok())
                        .ok_or("Show Off shot source uid outside u32")?,
                );
                instance.shot_bound = bound.as_bool().ok_or("Show Off bound is not a bool")?;
            }
            Ok(instance)
        })
        .collect()
}

/// The boundary wire form of a `(uid, amount)` list: `[[uid, amount], ...]`.
pub fn uid_amounts_to_wire(rows: impl IntoIterator<Item = (u32, i32)>) -> serde_json::Value {
    serde_json::Value::Array(
        rows.into_iter()
            .map(|(uid, amount)| serde_json::json!([uid, amount]))
            .collect(),
    )
}

/// Parse [`uid_amounts_to_wire`]; every amount is positive.
pub fn uid_amounts_from_wire(value: &serde_json::Value) -> Result<Vec<(u32, i32)>, &'static str> {
    let rows = value
        .as_array()
        .ok_or("expected [[card uid, amount], ...]")?;
    rows.iter()
        .map(|row| {
            let [uid, amount] = row
                .as_array()
                .map(Vec::as_slice)
                .and_then(|row| <&[serde_json::Value; 2]>::try_from(row).ok())
                .ok_or("expected a [card uid, amount] row")?;
            Ok((
                uid.as_u64()
                    .and_then(|uid| u32::try_from(uid).ok())
                    .ok_or("Show Off card uid outside u32")?,
                amount
                    .as_i64()
                    .and_then(|amount| i32::try_from(amount).ok())
                    .filter(|amount| *amount > 0)
                    .ok_or("Show Off amount is not a positive i32")?,
            ))
        })
        .collect()
}

/// Capacity of [`EncoreData::being_played`]: owner CardPlays started under
/// Encore and not yet finished, nested in one another. A deeper nest
/// refuses by name rather than dropping an entry.
pub const ENCORE_OPEN_PLAYS: usize = 8;

/// `EncorePower/Data` (`.ctor` `0x37a4ba`): `numberOfCardsPlayedSinceApplied`
/// and the `cardsBeingPlayed` collection.
///
/// `EncorePower` (`get_Type` `0xaaedf` Debuff 2, `get_StackType` `0xaaee2`
/// Counter 1) is the Fool's own cap on further card plays:
///
/// * `BeforeCardPlayed` (`0xaaf4b`): for the owner's card (IL_0001-IL_001e),
///   `cardsBeingPlayed.Add(cardPlay.Card)` (IL_001f-IL_0030).
/// * `ShouldPlay` (`0xaaf88`): true for another owner's card
///   (IL_000c-IL_0020); otherwise `numberOfCardsPlayedSinceApplied +
///   cardsBeingPlayed.Count < Amount` (IL_0021-IL_0042). No `AutoPlayType`
///   read, so it vetoes AutoPlays too.
/// * `AfterCardPlayed` (`0xaafcc`): for the owner's card (IL_000c-IL_0029),
///   when `cardsBeingPlayed.Remove(card)` succeeds (IL_002a-IL_0047),
///   `numberOfCardsPlayedSinceApplied += 1` (IL_0048-IL_0056); the rest is the
///   displayed `PlaysRemaining` (presentation).
/// * `<AfterSideTurnEnd>d__17::MoveNext` (`0x37a4d0`): with the owner among
///   the participants (IL_001d-IL_002e), a cosmetic Flash and
///   `PowerCmd.Remove(this)` IL_0039 (side-end token `Encore`).
///
/// A card is added at its own BeforeCardPlayed and removed at its own
/// AfterCardPlayed; a nested play is another card (the outer one is in Play)
/// and a replayed body starts only after the previous body's
/// AfterCardPlayed, so each uid is in the set at most once and names exactly
/// one in-flight CardPlay. The removal and the increment happen together,
/// so `played + being_played.len()` — the only thing `ShouldPlay` reads —
/// is the same at every point between a play's `CardPlayFinished` and its
/// Encore `AfterCardPlayed`; the engine applies both at `CardPlayFinished`.
/// A fresh instance (`InitInternalData` `0xaaf1d`) starts empty; a restack
/// keeps the instance and its data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EncoreData {
    /// `numberOfCardsPlayedSinceApplied`.
    pub played: u16,
    /// `cardsBeingPlayed`, by card uid, in insertion order.
    pub being_played: [u32; ENCORE_OPEN_PLAYS],
    /// Live entries of [`Self::being_played`].
    pub len: u8,
}

impl EncoreData {
    fn open(&self) -> &[u32] {
        &self.being_played[..usize::from(self.len)]
    }

    /// The boundary wire form `[played since applied, [card uids being
    /// played]]`.
    pub fn to_wire(self) -> serde_json::Value {
        serde_json::json!([self.played, self.open()])
    }

    /// Parse [`Self::to_wire`].
    pub fn from_wire(value: &serde_json::Value) -> Result<Self, &'static str> {
        let [played, open] = value
            .as_array()
            .map(Vec::as_slice)
            .and_then(|rows| <&[serde_json::Value; 2]>::try_from(rows).ok())
            .ok_or("expected [played since applied, [card uids being played]]")?;
        let played = played
            .as_u64()
            .and_then(|played| u16::try_from(played).ok())
            .ok_or("Encore played count outside u16")?;
        let open = open
            .as_array()
            .ok_or("Encore cards being played is not a list")?;
        if open.len() > ENCORE_OPEN_PLAYS {
            return Err("Encore cards being played exceeds its capacity");
        }
        let mut data = Self {
            played,
            ..Self::default()
        };
        for uid in open {
            let uid = uid
                .as_u64()
                .and_then(|uid| u32::try_from(uid).ok())
                .ok_or("Encore card uid outside u32")?;
            if data.open().contains(&uid) {
                return Err("Encore cards being played repeats a card");
            }
            data.being_played[usize::from(data.len)] = uid;
            data.len += 1;
        }
        Ok(data)
    }
}

/// `EncorePower::ShouldPlay` (`0xaaf88`) for the owner's card: whether the
/// live Encore vetoes it.
pub(crate) fn encore_blocks_card_play(state: &HotState) -> bool {
    let amount = state.powers.value(PowerId::Encore);
    if amount <= 0 {
        return false;
    }
    let data = state.fanouts.fool_encore();
    i32::from(data.played) + i32::from(data.len) >= amount
}

/// `EncorePower::BeforeCardPlayed` (`0xaaf4b`) for the owner's play of card
/// `uid`.
pub(crate) fn encore_before_card_played(
    state: &mut HotState,
    uid: u32,
) -> Result<(), EngineRefusal> {
    if state.powers.value(PowerId::Encore) <= 0 {
        return Ok(());
    }
    let mut data = state.fanouts.fool_encore();
    if data.open().contains(&uid) {
        return Ok(());
    }
    if usize::from(data.len) == ENCORE_OPEN_PLAYS {
        return Err(EngineRefusal::CounterOverflow("Encore cards being played"));
    }
    data.being_played[usize::from(data.len)] = uid;
    data.len += 1;
    state.fanouts.set_fool_encore(data);
    Ok(())
}

/// `EncorePower::AfterCardPlayed` (`0xaafcc`) for the owner's play of card
/// `uid` (see [`EncoreData`] for why it runs at `CardPlayFinished`).
pub(crate) fn encore_after_card_played(
    state: &mut HotState,
    uid: u32,
) -> Result<(), EngineRefusal> {
    if state.powers.value(PowerId::Encore) <= 0 {
        return Ok(());
    }
    let mut data = state.fanouts.fool_encore();
    let Some(index) = data.open().iter().position(|open| *open == uid) else {
        return Ok(());
    };
    let len = usize::from(data.len);
    data.being_played.copy_within(index + 1..len, index);
    data.len -= 1;
    data.being_played[usize::from(data.len)] = 0;
    data.played = data
        .played
        .checked_add(1)
        .ok_or(EngineRefusal::CounterOverflow("Encore played"))?;
    state.fanouts.set_fool_encore(data);
    Ok(())
}

/// `PowerCmd.Apply<EncorePower>(owner creature, amount, owner creature,
/// card)`: Encore's `OnPlay` (`<OnPlay>d__5` `0x3e58bc` IL_019a-IL_01d2).
///
/// `PowerCmd/<Apply>d__1`1` returns while the combat is ending before the
/// power exists. A first stack is a fresh instance with empty data and joins
/// the side-end walk; a restack keeps both. Player Artifact is never
/// represented (`admission`'s Knowledge Demon wall), so the Type-2 power
/// lands whole, as Bullet Time's self-applied `NoDrawPower` does.
pub(crate) fn apply_owner_encore(
    state: &mut HotState,
    amount: i32,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    if amount == 0 || crate::engine::damage::damage_combat_is_ending(state) {
        return Ok(());
    }
    let old = state.powers.value(PowerId::Encore);
    if amount < 0 || old < 0 {
        return Err(EngineRefusal::MalformedArgs("Encore amount"));
    }
    let updated = old
        .checked_add(amount)
        .ok_or(EngineRefusal::CounterOverflow("Encore"))?;
    crate::engine::turn::prepare_after_side_turn_end_scalar_write(
        state,
        PowerId::Encore,
        old,
        updated,
    )?;
    if old == 0 {
        state.fanouts.set_fool_encore(EncoreData::default());
    }
    state.powers.set(PowerId::Encore, SlotWire::Int, updated);
    crate::engine::damage::note_power(events, Subject::Player, PowerId::Encore, updated);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{CardIdentity, CatalogBuilder};
    use crate::engine::melody::{MelodyTag, card_tag_bits};
    use crate::ids::CardId;

    /// v0.114.0 `KiVersePower::ModifyCardPlayCount` (`0xae79f`) tests Wah or
    /// Cho only: a Ki-only card (Ki Rest, Ki Whip's override) gets no extra
    /// body.
    #[test]
    fn v0114_ki_verse_adds_a_body_for_wah_or_cho_only() {
        let mut builder = CatalogBuilder::new();
        let cards = [
            CardId::WahBlast,
            CardId::ChoLimbs,
            CardId::KiRest,
            CardId::KiWhip,
            CardId::StrikeIronclad,
        ]
        .map(|id| {
            builder
                .intern(CardIdentity {
                    id,
                    upgrade: 0,
                    enchantment: None,
                })
                .unwrap()
        });
        let catalog = builder.build();
        let mut state = HotState::at_defaults();
        state.powers.set(PowerId::KiVerse, SlotWire::Int, 1);
        let applies = cards.map(|atom| {
            let spec = catalog.spec(atom).unwrap();
            (
                spec.identity.id,
                card_tag_bits(spec),
                ki_verse_applies(&state, spec),
            )
        });
        for (id, bits, applied) in applies {
            let wah_or_cho = bits & (MelodyTag::Wah.bit() | MelodyTag::Cho.bit()) != 0;
            assert_eq!(applied, wah_or_cho, "{id:?} bits {bits:03b}");
        }
        // The fixture holds one card of each kind.
        assert!(applies[0].2 && applies[1].2);
        assert_eq!(applies[2].1 & MelodyTag::Ki.bit(), MelodyTag::Ki.bit());
        assert!(!applies[2].2, "a Ki card gets no extra body");
        assert_eq!(applies[3].1, MelodyTag::Ki.bit());
        assert!(!applies[3].2, "Ki Whip's override is Ki only");
        assert!(!applies[4].2);
        state.powers.set(PowerId::KiVerse, SlotWire::Int, 0);
        assert!(!ki_verse_applies(&state, catalog.spec(cards[0]).unwrap()));
    }
}

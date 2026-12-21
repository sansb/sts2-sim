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

/// `CompostPower/<AfterDeath>d__8::MoveNext` (`0x377234`) for a dead enemy.
///
/// Native: nothing when the dead creature is on the owner's side
/// (IL_001d-IL_0035); otherwise a cosmetic Flash, then for each creature of
/// `CombatState.GetTeammatesOf(owner)` (`0x137397`: the owner's whole side,
/// the owner included) that `<>c::<AfterDeath>b__8_0` (`0x37721e`: non-null,
/// alive, `IsPlayer`) keeps, `PlayerCmd.GainEnergy(Amount, creature.Player)`
/// (IL_0089-IL_00a5). `<GainEnergy>d__3` returns while the combat is ending,
/// and `NoEnergyGainPower` (`Hook.ModifyEnergyGain`) zeroes the owner's gain.
/// The engine's death walk only reaches this for a monster, which is never on
/// the player's side. Recipients are [`crate::engine::allies::living_keys`],
/// owner then the remote teammate, the order Energy Surge uses: the two gains
/// touch disjoint resources and commute.
pub(crate) fn compost_after_enemy_death(state: &mut HotState) -> Result<(), EngineRefusal> {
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

/// One `ShowOffPower` instance: its `Amount` and its `ShowOffInstance`, the
/// Show Off card that applied it, named by uid.
///
/// `ShowOffPower` (`get_Type` `0xb19b7` Buff 1, `get_StackType` `0xb19ba`
/// Counter 1, `get_InstanceType` `0xb19bd` 1) is instanced: every
/// `PowerCmd.Apply<ShowOffPower>` is a new object, so the instances are kept
/// in acquisition order rather than summed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShowOffInstance {
    /// The linked Show Off card's uid (`ShowOffPower::_showOffInstance`).
    pub card_uid: u32,
    /// The instance's `Amount`.
    pub amount: i32,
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
    instances.push(ShowOffInstance { card_uid, amount });
    state.fanouts.set_fool_show_off(instances);
    Ok(())
}

/// Every `ShowOffPower/<AfterDeath>d__10::MoveNext` (`0x386e50`) for the
/// death of the monster at `target`, in acquisition order.
///
/// Each instance: nothing for a creature on the owner's side
/// (IL_0020-IL_0038; the engine's death walk only reaches this for a
/// monster) or unless every power of the dead creature answers
/// `ShouldOwnerDeathTriggerFatal` (IL_003d-IL_006e). Only `MinionPower`
/// (`0xae92a`, the engine's secondary enemies) and `ReattachPower`
/// (`0xb0989`, Decimillipede segments) override it, and the segment's answer
/// depends on its siblings at that instant, so a segment death with a live
/// instance refuses by name. Otherwise a cosmetic Flash,
/// `ShowOffInstance?.IncreaseAim(Amount)` (IL_0079-IL_008b; no ending
/// guard) and `PowerCmd.Remove(this)` IL_0091. The growth lands on the
/// card's ledger row, which also marks its `DeckVersion` grown.
pub(crate) fn show_off_after_enemy_death(
    state: &mut HotState,
    target: usize,
) -> Result<(), EngineRefusal> {
    let instances = state.fanouts.fool_show_off().to_vec();
    if instances.is_empty() {
        return Ok(());
    }
    let monster = state
        .monsters
        .get(target)
        .ok_or(EngineRefusal::MalformedArgs("Show Off death target"))?;
    if crate::engine::monsters::is_secondary_enemy(monster) {
        return Ok(());
    }
    if monster.kind == crate::ids::MonsterKind::DecimillipedeSegment {
        return Err(EngineRefusal::MalformedArgs(
            "Show Off on a Decimillipede segment death",
        ));
    }
    let mut growth = state.fanouts.fool_show_off_growth().to_vec();
    for instance in instances {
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
    state.fanouts.set_fool_show_off(Vec::new());
    state.fanouts.set_fool_show_off_growth(growth);
    Ok(())
}

/// Every `ShowOffPower/<AfterSideTurnEnd>d__11::MoveNext` (`0x386f88`): with
/// the owner among the participants (IL_001d-IL_002e), `PowerCmd.Remove(
/// this)` IL_0033.
///
/// The engine removes them before the captured player-power side-end walk.
/// That is exact because a removal is observable only by a later death in
/// the same walk, and the one represented side-end listener that can kill
/// an enemy is Consuming Shadow's Evoke: beside a live instance it refuses
/// by name. Relics run after every power in the walk.
pub(crate) fn show_off_after_player_side_end(state: &mut HotState) -> Result<(), EngineRefusal> {
    if state.fanouts.fool_show_off().is_empty() {
        return Ok(());
    }
    if state.powers.value(PowerId::ConsumingShadow) != 0 {
        return Err(EngineRefusal::MalformedArgs(
            "Show Off side-end order beside Consuming Shadow",
        ));
    }
    state.fanouts.set_fool_show_off(Vec::new());
    Ok(())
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

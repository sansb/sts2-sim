//! The Fool's `StretchPower` private data (v0.113.0, #4181).
//!
//! Authority: v0.113.0 `sts2.dll`, SHA-256
//! `d009478a54a9b7c2396924a89618c50f9dcbf1503ee3fdb1e8d4aeee3bd66f24`.
//!
//! `StretchPower` (`get_Type` `0xb2f0f` Buff 1, `get_StackType` `0xb2f12`
//! Counter 1) keeps `StretchPower/Data` (`InitInternalData` `0xb2f27`): the
//! `CardPlay` it is tracking, the `Amount` when that play started, and
//! whether it gave that play's Block its bonus.
//!
//! * `BeforeCardPlayed` (`0xb2f30`): for the owner's play (IL_000c-IL_001d)
//!   of a card whose `GainsBlock` is true (IL_0025-IL_0030; every override
//!   is the constant `true`, the generated row's `nimble_eligible`), and
//!   only while no play is tracked (IL_0039-IL_0045), track it and record
//!   `amountWhenCardStarted = Amount` (IL_004d-IL_005b).
//! * `ModifyBlockAdditive` (`0xb2f98`): zero without a card source or for
//!   another owner's card (IL_000c-IL_0028); zero when a play is tracked and
//!   the gain names another `cardPlay` (IL_0031-IL_0047); zero unless the
//!   props are a powered card or monster-move gain (IL_004f-IL_0055); with no
//!   `cardPlay`, `Amount` (IL_005d-IL_006c); with one but nothing tracked,
//!   zero (IL_006d-IL_0073); otherwise `gaveBonusBlock = true` and `Amount`
//!   (IL_007b-IL_00a7).
//!
//! **v0.113.1** (`sts2.dll` SHA-256
//! `a671e9efb86a7b80405133105665867b053c787670d475b4347cf5ccc15cb5fb`) asks
//! a new `StretchPower::GainsBlock(CardModel)` (`0xb309c`) in place of
//! `CardModel.GainsBlock`: the card's own `GainsBlock` (IL_000c-IL_0012), or
//! else its enchantment's new `EnchantmentModel.GainsBlock` (IL_0014-IL_0024;
//! the base getter `0x8542a` is `false`, and only `Adroit::get_GainsBlock`
//! `0xe2337` overrides it, to `true`). `BeforeCardPlayed` (`0xb2f80`)
//! IL_0025-IL_0030 tracks a play only when it is true, and
//! `ModifyBlockAdditive` (`0xb2fe8`) IL_005d-IL_0078 returns `Amount` on the
//! no-`cardPlay` path only when it is true, else zero. Every other branch is
//! unchanged ([`gains_block`]).
//! * `AfterCardPlayed` (`<AfterCardPlayed>d__10` `0x389b38`): for the
//!   tracked play only (IL_001e-IL_0030), untrack it (IL_0037-IL_0039); when
//!   it gave its bonus (IL_003e-IL_0044), clear the flag and
//!   `PowerCmd.ModifyAmount(this, -amountWhenCardStarted, null, null)`
//!   IL_0068.
//!
//! A tracked play is named by its card's uid. The play is tracked from its
//! `BeforeCardPlayed` to its own `AfterCardPlayed`; a play nested inside it
//! is another card (the tracked card is in Play throughout), and a later
//! play of the same card starts only after that `AfterCardPlayed`. So the
//! uid names exactly one `CardPlay` while tracked, including across a choice
//! the play pauses on, since this record is projected on the boundary.

use crate::engine::{EngineRefusal, Event, Subject};
use crate::hot::HotState;
use crate::ids::PowerId;
use crate::powers::SlotWire;

/// `PowerCmd.Apply<StretchPower>(owner, amount, owner, source)`: Deep
/// Stretch's and Cho Ki's `OnPlay`, Hidden Roots' `AfterSideTurnStart`.
///
/// `PowerCmd/<Apply>d__1`1` returns while the combat is ending before the
/// power exists; the Type-1 `AfterPowerAmountChanged` walk is inert for an
/// owner-applied owner Buff and is elided only on an exact listener set; a
/// first stack joins the AfterCardPlayed carrier
/// ([`crate::engine::play::prepare_after_card_played_scalar_write`]) and is
/// a fresh instance, whose `InitInternalData` (`0xb2f27`) tracks nothing.
pub(crate) fn apply_owner_stretch(
    state: &mut HotState,
    amount: i32,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    if amount == 0 || crate::engine::damage::damage_combat_is_ending(state) {
        return Ok(());
    }
    if amount < 0 {
        return Err(EngineRefusal::MalformedArgs("Stretch amount"));
    }
    if !crate::engine::damage::player_type_one_listener_order_is_exact(state) {
        return Err(EngineRefusal::MalformedArgs(
            "Stretch AfterPowerAmountChanged order",
        ));
    }
    let old = state.powers.value(PowerId::Stretch);
    let updated = old
        .checked_add(amount)
        .ok_or(EngineRefusal::CounterOverflow("Stretch"))?;
    let mut prepared = state.clone();
    crate::engine::play::prepare_after_card_played_scalar_write(
        &mut prepared,
        PowerId::Stretch,
        old,
        updated,
    )?;
    if old <= 0 {
        prepared.fanouts.set_fool_stretch(None);
    }
    *state = prepared;
    state.powers.set(PowerId::Stretch, SlotWire::Int, updated);
    crate::engine::damage::note_power(events, Subject::Player, PowerId::Stretch, updated);
    Ok(())
}

/// `StretchPower::GainsBlock` (v0.113.1 `0xb309c`): the card's own
/// `GainsBlock` (the generated row's `nimble_eligible`, every override being
/// the constant `true`), or its enchantment's (`Adroit` only).
pub(crate) fn gains_block(spec: &crate::catalog::CardSpec) -> bool {
    spec.row.nimble_eligible
        || spec
            .identity
            .enchantment
            .is_some_and(|enchantment| enchantment.id == crate::ids::EnchantmentId::Adroit)
}

/// `StretchPower::BeforeCardPlayed` (v0.113.1 `0xb2f80`) for the owner's
/// play of card `uid` whose [`gains_block`] is `gains_block`.
pub(crate) fn before_card_played(state: &mut HotState, uid: u32, gains_block: bool) {
    let amount = state.powers.value(PowerId::Stretch);
    if amount > 0 && gains_block && state.fanouts.fool_stretch().is_none() {
        state.fanouts.set_fool_stretch(Some(StretchPlay {
            uid,
            amount_at_start: amount,
            gave: false,
        }));
    }
}

/// `StretchPower::ModifyBlockAdditive` (v0.113.1 `0xb2fe8`) for a powered
/// card Block gain from the owner's card, named by the innermost active
/// play's card uid (`None`: no `cardPlay`), whose [`gains_block`] is
/// `gains_block`. Returns the additive term and whether the gain sets
/// `gaveBonusBlock`.
///
/// v0.114.0 (`0xb3708`) changes only the tracked arm: it sets
/// `gaveBonusBlock` (IL_00a1-IL_00a3) and returns
/// `Data.amountWhenCardStarted` (IL_00a8-IL_00b3), the `Amount` that
/// `BeforeCardPlayed` recorded, where v0.113.x returned the live `Amount`. So
/// Stretch applied during the tracked play no longer raises that play's own
/// bonus. The no-`cardPlay` arm still returns the live `Amount`
/// (IL_006d-IL_0078). The `amount <= 0` return below is "not a listener": a
/// Counter power at zero has been removed.
pub(crate) fn block_additive(
    state: &HotState,
    play: Option<u32>,
    gains_block: bool,
) -> (i32, bool) {
    let amount = state.powers.value(PowerId::Stretch);
    if amount <= 0 {
        return (0, false);
    }
    match (state.fanouts.fool_stretch(), play) {
        // IL_005d-IL_0078: no `cardPlay` adds `Amount` only for a card that
        // gains block.
        (None, None) if gains_block => (amount, false),
        (None, None) => (0, false),
        (Some(tracked), Some(uid)) if tracked.uid == uid => (tracked.amount_at_start, true),
        _ => (0, false),
    }
}

/// Record `gaveBonusBlock` for the gain [`block_additive`] answered.
pub(crate) fn note_bonus_given(state: &mut HotState) {
    if let Some(mut tracked) = state.fanouts.fool_stretch()
        && !tracked.gave
    {
        tracked.gave = true;
        state.fanouts.set_fool_stretch(Some(tracked));
    }
}

/// `StretchPower/<AfterCardPlayed>d__10::MoveNext` (`0x389b38`) for the play
/// of card `uid`: untrack it, and when it gave its bonus,
/// `PowerCmd.ModifyAmount(this, -amountWhenCardStarted)` (IL_0068), which
/// returns while the combat is ending (`<ModifyAmount>d__6` `0x44b9f4`
/// IL_003a). A Counter power that reaches zero is removed.
pub(crate) fn after_card_played(
    state: &mut HotState,
    uid: u32,
    events: &mut Vec<Event>,
) -> Result<(), EngineRefusal> {
    let Some(tracked) = state
        .fanouts
        .fool_stretch()
        .filter(|tracked| tracked.uid == uid)
    else {
        return Ok(());
    };
    state.fanouts.set_fool_stretch(None);
    if !tracked.gave || crate::engine::damage::damage_combat_is_ending(state) {
        return Ok(());
    }
    if !crate::engine::damage::player_type_one_listener_order_is_exact(state) {
        return Err(EngineRefusal::MalformedArgs(
            "Stretch AfterPowerAmountChanged order",
        ));
    }
    let old = state.powers.value(PowerId::Stretch);
    let updated = old
        .checked_sub(tracked.amount_at_start)
        .filter(|updated| *updated >= 0)
        .ok_or(EngineRefusal::MalformedArgs(
            "Stretch below its started amount",
        ))?;
    crate::engine::play::prepare_after_card_played_scalar_write(
        state,
        PowerId::Stretch,
        old,
        updated,
    )?;
    state.powers.set(PowerId::Stretch, SlotWire::Int, updated);
    crate::engine::damage::note_power(events, Subject::Player, PowerId::Stretch, updated);
    Ok(())
}

/// The tracked `CardPlay` of `StretchPower/Data`. `None` is `cardPlay ==
/// null` (with `gaveBonusBlock` false, the only value it holds untracked).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StretchPlay {
    /// The tracked play's card uid.
    pub uid: u32,
    /// `amountWhenCardStarted`.
    pub amount_at_start: i32,
    /// `gaveBonusBlock`.
    pub gave: bool,
}

impl StretchPlay {
    /// The boundary wire form `[card uid, amount when started, gave bonus]`.
    pub fn to_wire(self) -> serde_json::Value {
        serde_json::json!([self.uid, self.amount_at_start, self.gave])
    }

    /// Parse [`Self::to_wire`]; the recorded amount is a live Stretch's,
    /// so positive.
    pub fn from_wire(value: &serde_json::Value) -> Result<Self, &'static str> {
        let rows = value
            .as_array()
            .ok_or("expected null or [card uid, amount when started, gave bonus]")?;
        let [uid, amount, gave] = rows.as_slice() else {
            return Err("expected exactly [card uid, amount when started, gave bonus]");
        };
        Ok(Self {
            uid: uid
                .as_u64()
                .and_then(|uid| u32::try_from(uid).ok())
                .ok_or("Stretch card uid outside u32")?,
            amount_at_start: amount
                .as_i64()
                .and_then(|amount| i32::try_from(amount).ok())
                .filter(|amount| *amount > 0)
                .ok_or("Stretch amount when started is not a positive i32")?,
            gave: gave.as_bool().ok_or("Stretch gave bonus is not a bool")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v0.114.0 `StretchPower::ModifyBlockAdditive` (`0xb3708`): the tracked
    /// play's gain adds `amountWhenCardStarted` (IL_00a8-IL_00b3), not the
    /// live `Amount`; the no-`cardPlay` arm still reads the live `Amount`.
    #[test]
    fn v0114_the_tracked_play_adds_the_amount_it_started_with() {
        let mut state = HotState::at_defaults();
        state.powers.set(PowerId::Stretch, SlotWire::Int, 2);
        before_card_played(&mut state, 7, true);
        assert_eq!(
            state
                .fanouts
                .fool_stretch()
                .map(|play| play.amount_at_start),
            Some(2)
        );
        // The play applies more Stretch before its Block gain.
        state.powers.set(PowerId::Stretch, SlotWire::Int, 5);
        assert_eq!(block_additive(&state, Some(7), true), (2, true));
        // Another play's gain, or a gain with no CardPlay, while tracked: 0.
        assert_eq!(block_additive(&state, Some(8), true), (0, false));
        assert_eq!(block_additive(&state, None, true), (0, false));
        // Untracked, no CardPlay: the live Amount.
        state.fanouts.set_fool_stretch(None);
        assert_eq!(block_additive(&state, None, true), (5, false));
        assert_eq!(block_additive(&state, None, false), (0, false));
        assert_eq!(block_additive(&state, Some(7), true), (0, false));
    }
}

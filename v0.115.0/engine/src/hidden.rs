//! Hidden information: what the player observes of a combat state (#3436).
//!
//! The engine steps concrete worlds: a [`HotState`] knows the draw pile's
//! order and every RNG stream's words, which the player does not. This module
//! is the search-layer observation model over that engine. It changes no
//! engine semantics: a sampled world is an ordinary state, stepped by the
//! certified transition.
//!
//! # The observation model
//!
//! **Hidden:**
//!
//! - the **order** of the draw pile, except positions the player knows
//!   ([`DrawKnowledge`]); its multiset is visible;
//! - the **words** of all nine combat RNG streams ([`STREAMS`]). Their draw
//!   counters are kept: they are bookkeeping the player could count, and the
//!   engine reads them.
//!
//! **Visible:** everything else in the state — hand, discard, exhaust and play
//! piles in order, energy, HP, block, powers, every monster's HP, powers and
//! current intent, potions, relic counters.
//!
//! # What the player knows about positions
//!
//! A card placed on the draw pile **deterministically** (top or bottom, e.g.
//! Shining Strike, Rebound, Glimmer's put-back, Perfect Fit's post-reshuffle
//! move) has a known position until it is drawn or a reshuffle randomizes the
//! pile. Every production draw-pile insertion emits [`Event::CardEnteredDraw`]
//! with its [`DrawPlacement`] (#3984), and in-place draw-pile transforms
//! (`Charge!!`, `Seance`) emit [`Event::DrawCardReplacedInPlace`];
//! [`observe_step`] replays those events chronologically rather than inferring
//! placements from RNG counters:
//!
//! - [`DrawPlacement::Top`] / [`DrawPlacement::Bottom`] extend the known top
//!   or bottom run.
//! - [`DrawPlacement::Random`] leaves the entering card unknown, and refuses
//!   ([`HiddenRefusal::RandomInsertOverKnownPositions`]) if known positions
//!   exist at that point in the step.
//! - [`Event::DrawCardReplacedInPlace`] substitutes `old_uid -> new_uid` in
//!   known positions and leaves unknown interior replacements unknown.
//! - [`Event::Reshuffled`] clears prior knowledge. Subsequent deterministic
//!   placements in the same step are tracked accurately:
//!   - Discard-pile Perfect Fit listeners (`DrawPlacement::Top`) fire in
//!     visible discard order and extend `know.top`.
//!   - Pre-shuffle Draw-pile Perfect Fit listeners
//!     ([`DrawPlacement::PerfectFitFromDraw`]) are exact when at most one of
//!     them lived in the pre-shuffle unknown segment, and refuse
//!     ([`HiddenRefusal::ReshufflePlacesKnownCards`]) when two or more did.
//!   - [`DrawPlacement::KiChantRestore`] restores the pre-shuffle Draw prefix
//!     and refuses when two or more pre-shuffle Draw cards had unknown order.
//! - Any card entering the draw pile without a reshuffle and without a
//!   matching [`Event::CardEnteredDraw`] or [`Event::DrawCardReplacedInPlace`]
//!   refuses ([`HiddenRefusal::UnexplainedDrawInsertion`]).
//!
//! # What the IL says the player sees (v0.111.0, DLL `9cb4f1ad`)
//!
//! - The draw-pile view sorts its cards (rarity, then model id) before
//!   display: `NCardPileScreen::OnPileContentsChanged` RVA `0x1a7268`. Order is
//!   hidden. (`List.Sort` is unstable, so ties between identical-rank cards
//!   could in principle leak a trace of order; not modelled.)
//! - Choosing a card from the draw pile (`CardSelectCmd.FromCombatPile`,
//!   `0x3e5e84`; Tutor, Seeker Strike, Stratagem, ...) opens
//!   `NCombatPileCardSelectScreen`, whose `UpdatePileContents` (`0x24935c`)
//!   sorts likewise. Order is hidden.
//! - No card, relic or power reveals the top of the draw pile or its order,
//!   and the intent display shows only the next move.
//!
//! # Information-set key
//!
//! [`info_key`] hashes the state with the draw pile's unknown segment sorted
//! by uid and the stream words zeroed, plus the knowledge. Two worlds of one
//! information set always share a key. A key does **not** merge observationally
//! identical copies of a card (two Strikes with different uids): that is a
//! finer partition than the player's, so it costs search efficiency, never
//! correctness.

use std::hash::{Hash, Hasher};

use sha2::{Digest, Sha256};

use crate::catalog::Catalog;
use crate::engine::{DrawPlacement, Event};
use crate::hot::{HotCard, HotPile, HotState, LEGACY_CARD_UID, PileId, RngStream, RngStreamState};

/// The ten combat RNG streams, all hidden (v0.113.0 adds the player's
/// `NonCombatGeneration`, see [`RngStream`]).
pub const STREAMS: [RngStream; 10] = [
    RngStream::Ai,
    RngStream::CombatOrbs,
    RngStream::EnergyCosts,
    RngStream::Generation,
    RngStream::Niche,
    RngStream::NonCombatGeneration,
    RngStream::PotionGeneration,
    RngStream::Rng,
    RngStream::Sel,
    RngStream::Targets,
];

/// Draw-pile positions the player knows, beyond the pile's multiset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct DrawKnowledge {
    /// uids known to sit at the top, top-most first.
    pub top: Vec<u32>,
    /// uids known to sit at the bottom, bottom-most last.
    pub bottom: Vec<u32>,
}

impl DrawKnowledge {
    /// No known positions.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// Whether the player knows no positions.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.top.is_empty() && self.bottom.is_empty()
    }
}

/// Why a state or transition cannot be represented in the observation model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HiddenRefusal {
    /// The knowledge does not match the state's draw pile: a known uid is
    /// absent, or the known cards are not where the knowledge says.
    KnowledgeInconsistent,
    /// A random draw insertion while positions are known: the insert could
    /// land above a known card, so its position becomes conditional.
    RandomInsertOverKnownPositions,
    /// A reshuffle in a fight where the Perfect Fit enchantment can be live:
    /// it places cards on top after every shuffle, which this model cannot
    /// see.
    ReshufflePlacesKnownCards,
    /// A deterministic draw insertion landed between unknown cards: neither
    /// a top nor a bottom placement, so the model has no position for it.
    UnexplainedDrawInsertion,
    /// Two worlds of one information set offered different legal actions.
    ActionSetDependsOnHiddenState,
    /// A state carrying an action-replay receipt did not project to its
    /// canonical document, so its information set cannot be identified.
    ReceiptNotProjectable,
    /// The search root carries a receipt whose resumption replays the true
    /// predecessor (a parked draw): a sampled world would resume from the
    /// true, hidden draw order.
    RootReceiptReplaysTruePredecessor,
    /// A pending selection froze a Draw-pile view (Stratagem, Foregone
    /// Conclusion, Droplet of Precognition) while the Draw pile holds two
    /// distinguishable cards that tie on `selection::sort_native_draw_view`
    /// (for example `Goopy 2` vs `Goopy 3` or an unsettled X-cost tie).
    /// Observationally identical copies (`Strike` vs `Strike`) are
    /// canonicalized instead of refusing.
    FrozenDrawViewTies,
    /// Draw-pile knowledge would survive a step that consumed the `Rng`
    /// stream without adding a card or reshuffling: an unrecognized random
    /// reorder could have moved a known card.
    RngConsumedOverKnownPositions,
}

/// The draw pile's uids, top first.
#[cfg(test)]
fn draw_uids(state: &HotState) -> Vec<u32> {
    state
        .piles
        .get(PileId::Draw)
        .as_slice()
        .iter()
        .map(|card| card.uid)
        .collect()
}

fn check_knowledge_pile(draw: &[HotCard], know: &DrawKnowledge) -> Result<(), HiddenRefusal> {
    if know.is_empty() {
        return Ok(());
    }
    let top_len = know.top.len();
    let bot_len = know.bottom.len();
    if top_len + bot_len > draw.len()
        || draw[..top_len]
            .iter()
            .zip(&know.top)
            .any(|(card, &uid)| card.uid != uid)
        || draw[draw.len() - bot_len..]
            .iter()
            .zip(&know.bottom)
            .any(|(card, &uid)| card.uid != uid)
    {
        return Err(HiddenRefusal::KnowledgeInconsistent);
    }
    Ok(())
}

/// Check that `know` describes `state`'s draw pile.
///
/// # Errors
///
/// [`HiddenRefusal::KnowledgeInconsistent`] when it does not.
pub fn check_knowledge(state: &HotState, know: &DrawKnowledge) -> Result<(), HiddenRefusal> {
    check_knowledge_pile(state.piles.get(PileId::Draw).as_slice(), know)
}

/// The bounds of the unknown middle of a draw pile of `len` cards.
fn unknown_span(len: usize, know: &DrawKnowledge) -> std::ops::Range<usize> {
    know.top.len()..len - know.bottom.len()
}

fn draw_uid_index(draw: &[HotCard], uid: u32) -> Option<usize> {
    draw.iter().position(|card| card.uid == uid)
}

fn sync_frozen_cards_to_draw(
    cards: &mut [HotCard],
    draw: &[HotCard],
    card_states: &crate::hot::CardStates,
) -> bool {
    if cards.len() < 2 {
        return false;
    }
    let mut changed = false;
    let mut start = 0usize;
    while start < cards.len() {
        let head = cards[start];
        let head_state = card_states.get_ref(head.uid);
        let mut end = start + 1;
        while end < cards.len()
            && cards[end].atom == head.atom
            && cards[end].flags == head.flags
            && card_states.get_ref(cards[end].uid) == head_state
        {
            end += 1;
        }
        if end - start > 1
            && cards[start..end]
                .iter()
                .all(|card| draw_uid_index(draw, card.uid).is_some())
        {
            let before: Vec<u32> = cards[start..end].iter().map(|card| card.uid).collect();
            cards[start..end]
                .sort_by_key(|card| draw_uid_index(draw, card.uid).unwrap_or(usize::MAX));
            if cards[start..end]
                .iter()
                .zip(&before)
                .any(|(card, &uid)| card.uid != uid)
            {
                changed = true;
            }
        }
        start = end;
    }
    changed
}

fn sync_frozen_batch_to_draw(
    entries: &mut [crate::hot::FrozenAutoBatchEntry],
    draw: &[HotCard],
) -> bool {
    if entries.len() < 2 {
        return false;
    }
    let mut changed = false;
    let mut start = 0usize;
    while start < entries.len() {
        let head = &entries[start];
        let mut end = start + 1;
        while end < entries.len()
            && entries[end].card.atom == head.card.atom
            && entries[end].card.flags == head.card.flags
            && entries[end].state == head.state
        {
            end += 1;
        }
        if end - start > 1
            && entries[start..end]
                .iter()
                .all(|entry| draw_uid_index(draw, entry.card.uid).is_some())
        {
            let before: Vec<u32> = entries[start..end].iter().map(|e| e.card.uid).collect();
            entries[start..end]
                .sort_by_key(|entry| draw_uid_index(draw, entry.card.uid).unwrap_or(usize::MAX));
            if entries[start..end]
                .iter()
                .zip(&before)
                .any(|(entry, &uid)| entry.card.uid != uid)
            {
                changed = true;
            }
        }
        start = end;
    }
    changed
}

/// Align contiguous runs of observationally identical cards inside a pending
/// frozen Draw-pile view (`Stratagem`, `Foregone Conclusion`, `Droplet of
/// Precognition`) to the current `PileId::Draw` order.
///
/// Called by [`canonical_representative`] (after sorting `Draw[unknown_span]`
/// by `uid`) so tied identical copies never leak hidden draw order into node
/// identity, and by [`sample_world`] (after shuffling `Draw[unknown_span]`) so
/// sampled worlds keep `frozen == live` and remain resumable.
fn sync_frozen_draw_view(state: &mut HotState) {
    let Some(pending) = state.pending.as_deref() else {
        return;
    };
    if let Some(view) = pending.stratagem_potion_record(&state.frames) {
        let mut record = view.to_owned();
        let draw = state.piles.get(PileId::Draw).as_slice();
        if sync_frozen_cards_to_draw(&mut record.candidates, draw, &state.card_states) {
            let _ = state.frames.replace_top_potion_finish(&record);
        }
    } else if let Some(view) = pending.stratagem_draw_record(&state.frames) {
        let mut record = view.to_owned();
        let draw = state.piles.get(PileId::Draw).as_slice();
        if sync_frozen_cards_to_draw(&mut record.shuffle_candidates, draw, &state.card_states) {
            let _ = state.frames.replace_top_draw(&record);
        }
    } else if let Some(view) = pending.foregone_before_hand_draw_record(&state.frames) {
        let mut record = view.to_owned();
        let draw = state.piles.get(PileId::Draw).as_slice();
        if sync_frozen_batch_to_draw(&mut record.candidates, draw) {
            let _ = state.frames.replace_top_before_hand_draw_power(&record);
        }
    } else if let Some(view) = pending
        .potion_finish_record(&state.frames)
        .filter(|record| record.name == crate::ids::PotionId::DropletOfPrecognition)
    {
        let mut record = view.to_owned();
        let draw = state.piles.get(PileId::Draw).as_slice();
        if sync_frozen_cards_to_draw(&mut record.candidates, draw, &state.card_states) {
            let _ = state.frames.replace_top_potion_finish(&record);
        }
    }
}

/// The information set's canonical representative: unknown draw segment
/// sorted by uid, tied identical copies inside any frozen Draw-pile view
/// aligned to that canonical draw order, and stream words zeroed (counters
/// kept).
///
/// The result is for hashing. It is **not** a playable world: zero words are
/// the xoshiro absorbing state.
#[must_use]
pub fn canonical_representative(state: &HotState, know: &DrawKnowledge) -> HotState {
    let mut rep = state.clone();
    let span = unknown_span(rep.piles.get(PileId::Draw).len(), know);
    if span.len() > 1 {
        rep.piles.get_mut(PileId::Draw).make_mut()[span].sort_by_key(|card| card.uid);
    }
    sync_frozen_draw_view(&mut rep);
    for stream in STREAMS {
        let counter = rep.rng.get(stream).counter;
        rep.rng.set(
            stream,
            RngStreamState {
                words: [0; 4],
                counter,
            },
        );
    }
    rep
}

/// Whether `state` carries an action-replay receipt.
///
/// A receipt (`frame::Frame::ActionReplay`) holds the predecessor state
/// whole: its draw order and stream words included. The
/// fast representative ([`canonical_representative`]) does not reach inside
/// it, so such a state is identified by [`receipt_aware_key`] instead.
#[must_use]
pub fn has_replay_receipt(state: &HotState) -> bool {
    matches!(
        state.frames.as_slice().first(),
        Some(crate::frame::Frame::ActionReplay { .. })
    )
}

/// Whether the search may start from `root`: a receipt whose resumption
/// replays its embedded predecessor would let every sampled world resume
/// from the true draw order.
///
/// # Errors
///
/// [`HiddenRefusal::RootReceiptReplaysTruePredecessor`].
pub fn check_root(root: &HotState) -> Result<(), HiddenRefusal> {
    if has_replay_receipt(root) && crate::engine::puzzle::parked_draw_depth(root).is_some() {
        return Err(HiddenRefusal::RootReceiptReplaysTruePredecessor);
    }
    Ok(())
}

/// Whether `state` may be represented: refuses a frozen Draw-pile view
/// (`Stratagem`, `Foregone Conclusion`, `Droplet of Precognition`) when the
/// Draw pile contains two distinguishable cards that tie under
/// `selection::sort_native_draw_view` (so their option order would encode
/// hidden draw order and swap which card an `OptionIndex` selects).
///
/// Potions whose frozen view is Hand or Discard (`Ashwater`, `Gambler's Brew`,
/// `Touch of Insanity`, `Liquid Memories`) are unaffected, and observationally
/// identical Draw-pile copies (`Strike` vs `Strike`) are canonicalized by
/// [`canonical_representative`] and [`sample_world`].
///
/// # Errors
///
/// [`HiddenRefusal::FrozenDrawViewTies`].
pub fn check_frozen_views(state: &HotState, catalog: &Catalog) -> Result<(), HiddenRefusal> {
    let Some(pending) = state.pending.as_deref() else {
        return Ok(());
    };
    let frames = &state.frames;
    let frozen_draw_view = pending.stratagem_potion_record(frames).is_some()
        || pending.stratagem_draw_record(frames).is_some()
        || pending.foregone_before_hand_draw_record(frames).is_some()
        || pending
            .potion_finish_record(frames)
            .is_some_and(|record| record.name == crate::ids::PotionId::DropletOfPrecognition);
    if !frozen_draw_view {
        return Ok(());
    }
    if crate::engine::selection::has_distinguishable_draw_view_tie(state, catalog) {
        return Err(HiddenRefusal::FrozenDrawViewTies);
    }
    Ok(())
}

/// Sort a canonical document's draw pile by uid over `span` (all of it when
/// `None`) and zero its stream words, recursing into every embedded
/// predecessor (whose draw pile is sorted whole: the predecessor's own
/// knowledge is not recorded, which merges information sets that differ only
/// in known positions of a past state — coarser, never leaking).
fn sanitize_document(value: &mut serde_json::Value, span: Option<(usize, usize)>) {
    use serde_json::Value;
    if let Some(Value::Array(draw)) = value.pointer_mut("/piles/draw") {
        let (top, bottom) = span.unwrap_or((0, 0));
        let end = draw.len().saturating_sub(bottom);
        if top < end {
            draw[top..end].sort_by_key(|card| card.get("uid").and_then(Value::as_u64));
        }
    }
    if let Some(Value::Object(streams)) = value.get_mut("rng") {
        for stream in streams.values_mut() {
            if let Some(words) = stream.get_mut("words") {
                *words = Value::Array(Vec::new());
            }
        }
    }
    fn nested(value: &mut Value) {
        match value {
            Value::Object(map) => {
                for (key, child) in map.iter_mut() {
                    if key == "predecessor" {
                        sanitize_document(child, None);
                    } else {
                        nested(child);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(nested),
            _ => {}
        }
    }
    if let Value::Object(map) = value {
        for (key, child) in map.iter_mut() {
            if key != "piles" && key != "rng" {
                nested(child);
            }
        }
    }
}

/// The information-set key of a state that carries a replay receipt: its
/// canonical document with the hidden parts — the draw pile's unknown
/// segment's order and every stream's words, in the state and in every
/// embedded predecessor — erased.
///
/// # Errors
///
/// [`HiddenRefusal::ReceiptNotProjectable`] when the state does not project.
pub fn receipt_aware_key(
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
) -> Result<InfoKey, HiddenRefusal> {
    let mut synced = state.clone();
    let span = unknown_span(synced.piles.get(PileId::Draw).len(), know);
    if span.len() > 1 {
        synced.piles.get_mut(PileId::Draw).make_mut()[span].sort_by_key(|card| card.uid);
    }
    sync_frozen_draw_view(&mut synced);
    let document = crate::boundary::HotBoundary::try_to_canonical(&synced, catalog)
        .map_err(|_| HiddenRefusal::ReceiptNotProjectable)?;
    let value =
        serde_json::to_value(&document).map_err(|_| HiddenRefusal::ReceiptNotProjectable)?;
    document_key(value, know)
}

/// [`receipt_aware_key`] over an already projected document.
fn document_key(
    mut value: serde_json::Value,
    know: &DrawKnowledge,
) -> Result<InfoKey, HiddenRefusal> {
    sanitize_document(&mut value, Some((know.top.len(), know.bottom.len())));
    let bytes = serde_json::to_vec(&value).map_err(|_| HiddenRefusal::ReceiptNotProjectable)?;
    let mut digest = Sha256::new();
    digest.update(b"sts-sim-infoset-receipt-v1");
    digest.update(&bytes);
    let mut knowledge = BufferWriter(Vec::new());
    know.hash(&mut knowledge);
    digest.update(&knowledge.0);
    Ok(InfoKey(digest.finalize().into()))
}

/// The fast identity parts of a state carrying a bottom receipt: the canonical
/// representative of the state with the receipt removed (every later record
/// rebased, `HotState::without_action_replay_root`), and the receipt's action
/// and answers. `None` when the state carries no receipt or the receipt
/// cannot be lifted out (use [`receipt_aware_key`] then).
///
/// The receipt's predecessor is left out on purpose: the caller pairs
/// these parts with the identity of the search node the predecessor *was*
/// (its origin), which is the predecessor's information set already
/// sanitized — no projection, no JSON.
#[must_use]
pub fn sole_receipt_parts(
    state: &HotState,
    know: &DrawKnowledge,
) -> Option<(HotState, ReceiptParts)> {
    if !has_replay_receipt(state) {
        return None;
    }
    let (rest, record) = state.without_action_replay_root()?;
    Some((
        canonical_representative(&rest, know),
        ReceiptParts {
            action: record.action,
            answers: record.answers,
        },
    ))
}

/// A receipt's action and answers: what [`sole_receipt_parts`] keeps of it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ReceiptParts {
    action: crate::hot::ActionReplayRootAction,
    answers: Vec<crate::hot::ActionReplayAnswer>,
}

/// The predecessor of `state`'s receipt, for telling a carried receipt from
/// a new one.
#[must_use]
pub fn receipt_predecessor(state: &HotState) -> Option<std::sync::Arc<HotState>> {
    let Some(crate::frame::Frame::ActionReplay { record }) =
        state.frames.as_slice().first().copied()
    else {
        return None;
    };
    state
        .frames
        .action_replay(record)
        .map(|record| record.predecessor)
}

/// A 256-bit information-set key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InfoKey(pub [u8; 32]);

/// Collects a derived `Hash` stream into one buffer, so SHA-256 runs once
/// over contiguous bytes instead of once per field (most writes are a few
/// bytes, and per-call digest overhead dominated the search profile).
struct BufferWriter(Vec<u8>);

impl Hasher for BufferWriter {
    fn write(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
    fn finish(&self) -> u64 {
        unreachable!("the key is the full digest")
    }
}

/// SHA-256 over `domain` and a value's derived `Hash` stream.
#[must_use]
pub fn digest_of(domain: &[u8], value: &impl Hash) -> InfoKey {
    thread_local! {
        static BUFFER: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    BUFFER.with(|buffer| {
        let mut writer = BufferWriter(std::mem::take(&mut *buffer.borrow_mut()));
        writer.0.clear();
        writer.0.extend_from_slice(domain);
        value.hash(&mut writer);
        let key = InfoKey(Sha256::digest(&writer.0).into());
        *buffer.borrow_mut() = writer.0;
        key
    })
}

/// The information-set key of `state` under `know`.
#[must_use]
pub fn info_key(state: &HotState, know: &DrawKnowledge) -> InfoKey {
    let rep = canonical_representative(state, know);
    digest_of(b"sts-sim-infoset-v1", &(&rep, know))
}

/// SplitMix64: search-policy randomness, never a game stream.
#[derive(Clone, Debug)]
pub struct PolicyRng(pub u64);

impl PolicyRng {
    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..bound` (`bound > 0`).
    pub fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// One world consistent with the information set of `state` under `know`.
///
/// The unknown draw segment is first put in canonical (uid) order, so the
/// true order cannot leak through the permutation, then Fisher-Yates shuffled
/// from `rng`. Every stream gets fresh nonzero words; counters are kept.
#[must_use]
pub fn sample_world(state: &HotState, know: &DrawKnowledge, rng: &mut PolicyRng) -> HotState {
    let mut world = state.clone();
    let span = unknown_span(world.piles.get(PileId::Draw).len(), know);
    if span.len() > 1 {
        let middle = &mut world.piles.get_mut(PileId::Draw).make_mut()[span];
        middle.sort_by_key(|card| card.uid);
        for i in (1..middle.len()).rev() {
            middle.swap(i, rng.below(i + 1));
        }
    }
    sync_frozen_draw_view(&mut world);
    for stream in STREAMS {
        let counter = world.rng.get(stream).counter;
        let words = [
            rng.next_u64() | 1,
            rng.next_u64(),
            rng.next_u64(),
            rng.next_u64(),
        ];
        world.rng.set(stream, RngStreamState { words, counter });
    }
    world
}

/// Whether a reshuffle in this fight can be followed by a deterministic top
/// placement: a reachable card carries the Perfect Fit enchantment.
#[must_use]
#[inline]
pub fn reshuffle_places_known_cards(catalog: &Catalog) -> bool {
    catalog.perfect_fit_reachable()
}

/// Incorporate any draw-pile prefix revealed by `state`'s currently parked
/// selection (currently `KiChant`, which presents the top 3/4 cards of Draw
/// as its modal candidates: `KiChant/<OnPlay>d__7` `0x3f4bfc` IL_02b2-IL_031d).
///
/// Validates `know` against `state` first, then extends `know.top` to cover
/// any revealed prefix so `canonical_representative` never merges distinct
/// pending modals (`ActionSetDependsOnHiddenState`) and `sample_world` never
/// shuffles the player's pending choices.
pub fn observe_pending_reveal(
    catalog: &Catalog,
    state: &HotState,
    know: &DrawKnowledge,
) -> Result<DrawKnowledge, HiddenRefusal> {
    check_knowledge(state, know)?;
    let reveal = if state.pending.is_some() {
        crate::engine::selection::ki_chant_revealed_draw_count(state, catalog).unwrap_or(0)
    } else {
        0
    };
    if reveal == 0 {
        return Ok(know.clone());
    }
    let after: Vec<u32> = state
        .piles
        .get(PileId::Draw)
        .as_slice()
        .iter()
        .map(|card| card.uid)
        .collect();
    let mut top = know.top.clone();
    let mut bottom = know.bottom.clone();
    let revealed = &after[..reveal.min(after.len())];
    if top.len() < revealed.len() {
        top = revealed.to_vec();
    }
    bottom.retain(|uid| !top.contains(uid));
    if top.len() + bottom.len() >= after.len() && !after.is_empty() {
        let split = DrawKnowledge { top, bottom };
        check_knowledge(state, &split)?;
        Ok(DrawKnowledge {
            top: after,
            bottom: Vec::new(),
        })
    } else {
        let split = DrawKnowledge { top, bottom };
        check_knowledge(state, &split)?;
        Ok(split)
    }
}

/// Update the player's draw-pile knowledge across one transition (#3984).
///
/// `pre` is the state the action was applied to, under `know`; `post` and
/// `events` are what the transition produced. Every production draw-pile
/// insertion emits [`Event::CardEnteredDraw`] (and in-place draw-pile
/// transforms emit [`Event::DrawCardReplacedInPlace`]), so this function
/// replays the event stream chronologically rather than inferring placements
/// from RNG counters.
///
/// # Errors
///
/// The named refusals of the module documentation.
pub fn observe_step(
    catalog: &Catalog,
    pre: &HotState,
    know: &DrawKnowledge,
    post: &HotState,
    events: &[Event],
) -> Result<DrawKnowledge, HiddenRefusal> {
    observe_step_parts(
        Some(catalog),
        pre.piles.get(PileId::Draw),
        know,
        post,
        events,
    )
}

/// [`observe_step`] taking only the pre-step draw pile so callers can move
/// `pre` into `apply_offered_action_owned` (#4539).
pub fn observe_step_from_draw(
    catalog: &Catalog,
    pre_draw_pile: &HotPile,
    _pre_rng_counter: u64,
    know: &DrawKnowledge,
    post: &HotState,
    events: &[Event],
) -> Result<DrawKnowledge, HiddenRefusal> {
    observe_step_parts(Some(catalog), pre_draw_pile, know, post, events)
}

#[cfg(test)]
fn observe_step_events(
    pre: &HotState,
    know: &DrawKnowledge,
    post: &HotState,
    events: &[Event],
) -> Result<DrawKnowledge, HiddenRefusal> {
    observe_step_parts(None, pre.piles.get(PileId::Draw), know, post, events)
}

fn remove_one(vec: &mut Vec<u32>, uid: u32) {
    if let Some(pos) = vec.iter().position(|&item| item == uid) {
        vec.remove(pos);
    }
}

fn replace_one(vec: &mut [u32], old_uid: u32, new_uid: u32) {
    if let Some(slot) = vec.iter_mut().find(|uid| **uid == old_uid) {
        *slot = new_uid;
    }
}

fn observe_step_parts(
    catalog: Option<&Catalog>,
    pre_draw_pile: &HotPile,
    know: &DrawKnowledge,
    post: &HotState,
    events: &[Event],
) -> Result<DrawKnowledge, HiddenRefusal> {
    let post_draw_pile = post.piles.get(PileId::Draw);
    let ki_chant_reveal = if post.pending.is_some() {
        catalog
            .and_then(|cat| crate::engine::selection::ki_chant_revealed_draw_count(post, cat))
            .unwrap_or(0)
    } else {
        0
    };
    let has_draw_event = events.iter().any(|event| {
        matches!(
            event,
            Event::Reshuffled { .. }
                | Event::CardEnteredDraw { .. }
                | Event::DrawCardReplacedInPlace { .. }
        )
    });
    // Fast path (#4539): when no positions are known, no draw-changing event
    // fired, and no pending selection reveals top-of-draw cards, an untouched
    // COW buffer or pure removal keeps knowledge empty with zero allocations.
    if know.is_empty() && !has_draw_event && ki_chant_reveal == 0 {
        if pre_draw_pile.ptr_eq(post_draw_pile) {
            return Ok(DrawKnowledge::none());
        }
        let before = pre_draw_pile.as_slice();
        let after = post_draw_pile.as_slice();
        let any_entered = after.iter().any(|a| !before.iter().any(|b| b.uid == a.uid));
        return if any_entered {
            Err(HiddenRefusal::UnexplainedDrawInsertion)
        } else {
            Ok(DrawKnowledge::none())
        };
    }

    let before_slice = pre_draw_pile.as_slice();
    check_knowledge_pile(before_slice, know)?;
    let before: Vec<u32> = before_slice.iter().map(|card| card.uid).collect();
    let after: Vec<u32> = post_draw_pile
        .as_slice()
        .iter()
        .map(|card| card.uid)
        .collect();
    let span = unknown_span(before.len(), know);

    let mut top = know.top.clone();
    let mut bottom = know.bottom.clone();
    let mut unknown = before[span].to_vec();
    let mut unknown_complete = true;

    let mut pre_reshuffle_unknown: Vec<u32> = Vec::new();
    let mut pre_reshuffle_unknown_complete = true;
    let mut pf_from_draw_unknown_hits: usize = 0;
    let mut ki_chant_checked = false;

    let mut reshuffled = false;
    let mut accounted = before;

    for event in events {
        match *event {
            Event::CardDrawn { uid } | Event::CardPlayed { uid, .. } => {
                remove_one(&mut top, uid);
                remove_one(&mut bottom, uid);
                remove_one(&mut unknown, uid);
            }
            Event::CardResolved { uid, pile } if pile != PileId::Draw => {
                remove_one(&mut top, uid);
                remove_one(&mut bottom, uid);
                remove_one(&mut unknown, uid);
            }
            Event::Reshuffled { .. } => {
                pre_reshuffle_unknown = std::mem::take(&mut unknown);
                pre_reshuffle_unknown_complete = unknown_complete;
                top.clear();
                bottom.clear();
                unknown_complete = false;
                pf_from_draw_unknown_hits = 0;
                ki_chant_checked = false;
                reshuffled = true;
            }
            Event::DrawCardReplacedInPlace { old_uid, new_uid } => {
                if !reshuffled {
                    let Some(slot) = accounted.iter_mut().find(|uid| **uid == old_uid) else {
                        return Err(HiddenRefusal::UnexplainedDrawInsertion);
                    };
                    *slot = new_uid;
                }
                replace_one(&mut top, old_uid, new_uid);
                replace_one(&mut bottom, old_uid, new_uid);
                replace_one(&mut unknown, old_uid, new_uid);
            }
            Event::CardEnteredDraw { uid, placement } => {
                accounted.push(uid);
                match placement {
                    DrawPlacement::Top => {
                        if uid == LEGACY_CARD_UID {
                            return Err(HiddenRefusal::UnexplainedDrawInsertion);
                        }
                        remove_one(&mut top, uid);
                        remove_one(&mut bottom, uid);
                        remove_one(&mut unknown, uid);
                        top.insert(0, uid);
                    }
                    DrawPlacement::Bottom => {
                        if uid == LEGACY_CARD_UID {
                            return Err(HiddenRefusal::UnexplainedDrawInsertion);
                        }
                        remove_one(&mut top, uid);
                        remove_one(&mut bottom, uid);
                        remove_one(&mut unknown, uid);
                        bottom.push(uid);
                    }
                    DrawPlacement::Random => {
                        if !top.is_empty() || !bottom.is_empty() {
                            return Err(HiddenRefusal::RandomInsertOverKnownPositions);
                        }
                        unknown.push(uid);
                    }
                    DrawPlacement::PerfectFitFromDraw => {
                        if uid == LEGACY_CARD_UID {
                            return Err(HiddenRefusal::UnexplainedDrawInsertion);
                        }
                        let was_unknown =
                            !pre_reshuffle_unknown_complete || pre_reshuffle_unknown.contains(&uid);
                        if was_unknown {
                            pf_from_draw_unknown_hits += 1;
                            if pf_from_draw_unknown_hits >= 2 {
                                return Err(HiddenRefusal::ReshufflePlacesKnownCards);
                            }
                        }
                        remove_one(&mut top, uid);
                        remove_one(&mut bottom, uid);
                        remove_one(&mut unknown, uid);
                        top.insert(0, uid);
                    }
                    DrawPlacement::KiChantRestore => {
                        if !ki_chant_checked {
                            ki_chant_checked = true;
                            if !pre_reshuffle_unknown_complete || pre_reshuffle_unknown.len() >= 2 {
                                return Err(HiddenRefusal::ReshufflePlacesKnownCards);
                            }
                        }
                        if uid == LEGACY_CARD_UID {
                            return Err(HiddenRefusal::UnexplainedDrawInsertion);
                        }
                        remove_one(&mut top, uid);
                        remove_one(&mut bottom, uid);
                        remove_one(&mut unknown, uid);
                        top.insert(0, uid);
                    }
                }
            }
            _ => {}
        }
    }

    // Verify every card that newly entered Draw without a reshuffle was
    // accounted for by an explicit CardEnteredDraw or DrawCardReplacedInPlace event.
    if !reshuffled {
        for &uid in &after {
            if let Some(pos) = accounted.iter().position(|&item| item == uid) {
                accounted.remove(pos);
            } else {
                return Err(HiddenRefusal::UnexplainedDrawInsertion);
            }
        }
    }

    // Cards removed from Draw without an explicit removal event (e.g. Power
    // Cell, Jeweled Mask, Anointed) drop out of the surviving knowledge.
    top.retain(|uid| after.contains(uid));
    bottom.retain(|uid| after.contains(uid));

    // Ki Chant (`KiChant/<OnPlay>d__7` `0x3f4bfc` IL_02b2-IL_031d) reveals the
    // top `count` cards of Draw as its modal candidates. Record them in
    // `know.top` so `canonical_representative` never merges distinct offers
    // (`ActionSetDependsOnHiddenState`) and `sample_world` never reshuffles
    // the player's pending modal choices.
    if ki_chant_reveal > 0 {
        if !after.starts_with(&top) {
            return Err(HiddenRefusal::KnowledgeInconsistent);
        }
        let revealed = &after[..ki_chant_reveal.min(after.len())];
        if top.len() < revealed.len() {
            top = revealed.to_vec();
        }
        bottom.retain(|uid| !top.contains(uid));
    }

    let next = if top.len() + bottom.len() >= after.len() && !after.is_empty() {
        // Every card's position is known; canonicalize it all into `top` after
        // checking consistency with `after`.
        let split = DrawKnowledge { top, bottom };
        check_knowledge(post, &split)?;
        DrawKnowledge {
            top: after,
            bottom: Vec::new(),
        }
    } else {
        let split = DrawKnowledge { top, bottom };
        check_knowledge(post, &split)?;
        split
    };
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hot::{HotCard, HotPile};

    fn with_draw(uids: &[u32]) -> HotState {
        let mut state = HotState::at_defaults();
        state.piles.set(
            PileId::Draw,
            HotPile::from_cards(
                uids.iter()
                    .map(|&uid| HotCard {
                        uid,
                        atom: Default::default(),
                        flags: 0,
                    })
                    .collect(),
            ),
        );
        for stream in STREAMS {
            state.rng.set(
                stream,
                RngStreamState {
                    words: [7, 8, 9, 10],
                    counter: 3,
                },
            );
        }
        state
    }

    #[test]
    fn a_receipt_key_ignores_hidden_order_and_words_inside_the_predecessor() {
        use serde_json::json;
        let doc = |draw: [u64; 3], words: u64, pred_draw: [u64; 3], pred_words: u64| {
            json!({
                "piles": {"draw": draw.map(|uid| json!({"id": "STRIKE", "uid": uid})),
                          "hand": [{"id": "DEFEND", "uid": 9}]},
                "rng": {"ai": {"counter": 2, "words": [words, 1, 2, 3]}},
                "continuations": [{
                    "tag": "action_replay",
                    "predecessor": {
                        "piles": {"draw": pred_draw.map(|uid| json!({"id": "STRIKE", "uid": uid}))},
                        "rng": {"ai": {"counter": 1, "words": [pred_words, 4, 5, 6]}},
                    },
                    "action": {"kind": "end"},
                    "answers": [],
                }],
            })
        };
        let none = DrawKnowledge::none();
        let a = document_key(doc([1, 2, 3], 7, [1, 2, 3], 8), &none).unwrap();
        let b = document_key(doc([3, 1, 2], 70, [2, 3, 1], 80), &none).unwrap();
        assert_eq!(a, b, "hidden order and words, outer and nested, are erased");
        // Visible differences still separate information sets: a counter,
        // and a known top position.
        let mut counted = doc([1, 2, 3], 7, [1, 2, 3], 8);
        counted["rng"]["ai"]["counter"] = json!(3);
        assert_ne!(a, document_key(counted, &none).unwrap());
        let top = DrawKnowledge {
            top: vec![3],
            bottom: vec![],
        };
        assert_ne!(
            document_key(doc([3, 1, 2], 7, [1, 2, 3], 8), &top).unwrap(),
            document_key(doc([1, 3, 2], 7, [1, 2, 3], 8), &top).unwrap(),
            "a different known top card is a different information set"
        );
    }

    /// `HotState::without_action_replay_root` is the exact inverse of
    /// `install_action_replay_root` on every receipt-carrying state reached
    /// by seeded walks over action-replay eval fixtures, and the walks reach
    /// some (the fast receipt identity in `ismcts` rests on it).
    #[test]
    fn lifting_a_receipt_out_and_back_in_is_the_identity() {
        use crate::boundary::HotBoundary;
        use crate::canonical::CanonicalStateV2;
        let fights =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../v0.111.0/eval/fights");
        let (mut lifted, mut receipts) = (0usize, 0usize);
        let mut legal = crate::engine::LegalActionBuffer::new();
        let mut events = Vec::new();
        for id in [
            "f232d07ae4f96a5b",
            "f960d49055bd158f",
            "fdeafdfe845c3ff1",
            "f59ded663025a445",
        ] {
            let mut document: CanonicalStateV2 = serde_json::from_slice(
                &std::fs::read(fights.join(id).join("entry.canonical.json")).unwrap(),
            )
            .unwrap();
            // v0.113.0 (#4181): a v0.111.0 capture's entry, restamped; this
            // walk checks a structural inverse, not replay parity.
            document.game_build = Some("v0.115.0".to_string());
            let catalog = HotBoundary::catalog_from_canonical(&document).unwrap();
            let root = HotBoundary::from_canonical(&document, &catalog).unwrap();
            for walk in 0..12u64 {
                let mut rng = PolicyRng(walk);
                let mut state = root.clone();
                for _ in 0..60 {
                    if state.history.over {
                        break;
                    }
                    let actions = crate::engine::legal_actions_into(&state, &catalog, &mut legal);
                    if actions.is_empty() {
                        break;
                    }
                    let action = actions[rng.below(actions.len())];
                    let Ok(next) =
                        crate::engine::apply_action_into(&state, &catalog, &action, &mut events)
                    else {
                        break;
                    };
                    state = next;
                    if !has_replay_receipt(&state) {
                        continue;
                    }
                    receipts += 1;
                    if let Some((rest, record)) = state.without_action_replay_root() {
                        assert!(!has_replay_receipt(&rest));
                        let mut back = rest;
                        assert_eq!(back.install_action_replay_root(&record), Some(()));
                        assert!(back == state, "{id}: lift and reinstall changed the state");
                        lifted += 1;
                    }
                }
            }
        }
        eprintln!("receipt lift: {lifted} of {receipts} receipt states round-tripped");
        assert!(receipts > 20, "the walks reached only {receipts} receipts");
        // Every receipt lifts: a failure would silently send the search back
        // to the slow document key.
        assert_eq!(lifted, receipts, "a receipt did not lift out");
    }

    #[test]
    fn sampling_keeps_the_multiset_and_the_known_positions() {
        let state = with_draw(&[5, 1, 9, 3, 7, 2]);
        let know = DrawKnowledge {
            top: vec![5],
            bottom: vec![2],
        };
        let mut rng = PolicyRng(11);
        let mut orders = std::collections::BTreeSet::new();
        for _ in 0..200 {
            let world = sample_world(&state, &know, &mut rng);
            let draw = draw_uids(&world);
            assert_eq!(draw.first(), Some(&5));
            assert_eq!(draw.last(), Some(&2));
            let mut sorted = draw.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, [1, 2, 3, 5, 7, 9]);
            for stream in STREAMS {
                let live = world.rng.get(stream);
                assert_eq!(live.counter, 3, "counters are kept");
                assert_ne!(live.words, [7, 8, 9, 10], "words are resampled");
                assert_ne!(live.words, [0; 4]);
            }
            orders.insert(draw);
        }
        assert_eq!(
            orders.len(),
            24,
            "every order of the 4 unknown cards occurs"
        );
    }

    #[test]
    fn the_key_and_the_sample_ignore_the_true_hidden_order_and_words() {
        let know = DrawKnowledge::none();
        let a = with_draw(&[1, 2, 3, 4]);
        let mut b = with_draw(&[3, 1, 4, 2]);
        b.rng.set(
            RngStream::Ai,
            RngStreamState {
                words: [1, 1, 1, 1],
                counter: 3,
            },
        );
        assert_eq!(info_key(&a, &know), info_key(&b, &know));
        assert_eq!(
            sample_world(&a, &know, &mut PolicyRng(5)),
            sample_world(&b, &know, &mut PolicyRng(5))
        );
        // A different counter or a different known position is a different
        // observation.
        let mut c = a.clone();
        c.rng.set(
            RngStream::Ai,
            RngStreamState {
                words: [7, 8, 9, 10],
                counter: 4,
            },
        );
        assert_ne!(info_key(&a, &know), info_key(&c, &know));
        let top = DrawKnowledge {
            top: vec![1],
            bottom: vec![],
        };
        assert_ne!(info_key(&a, &know), info_key(&a, &top));
    }

    #[test]
    fn knowledge_follows_draws_and_deterministic_placements() {
        let pre = with_draw(&[1, 2, 3, 4]);
        // A deterministic top placement is known.
        let post = with_draw(&[9, 1, 2, 3, 4]);
        let top_ev = [Event::CardEnteredDraw {
            uid: 9,
            placement: DrawPlacement::Top,
        }];
        let know = observe_step_events(&pre, &DrawKnowledge::none(), &post, &top_ev).unwrap();
        assert_eq!(know.top, [9]);
        assert!(know.bottom.is_empty());
        // Drawing the known card consumes the knowledge.
        let drawn = with_draw(&[1, 2, 3, 4]);
        let after_draw =
            observe_step_events(&post, &know, &drawn, &[Event::CardDrawn { uid: 9 }]).unwrap();
        assert!(after_draw.is_empty());
        // A deterministic bottom placement is known too.
        let bottom = with_draw(&[1, 2, 3, 4, 8]);
        let bot_ev = [Event::CardEnteredDraw {
            uid: 8,
            placement: DrawPlacement::Bottom,
        }];
        let know = observe_step_events(&pre, &DrawKnowledge::none(), &bottom, &bot_ev).unwrap();
        assert_eq!(know.bottom, [8]);
        // A card entering Draw without an event refuses as unexplained.
        let middle = with_draw(&[1, 2, 8, 3, 4]);
        assert_eq!(
            observe_step_events(&pre, &DrawKnowledge::none(), &middle, &[]),
            Err(HiddenRefusal::UnexplainedDrawInsertion)
        );
    }

    #[test]
    fn random_inserts_are_unknown_and_refuse_over_known_positions() {
        let pre = with_draw(&[1, 2, 3, 4]);
        let post = with_draw(&[1, 2, 8, 3, 4]);
        let rand_ev = [Event::CardEnteredDraw {
            uid: 8,
            placement: DrawPlacement::Random,
        }];
        assert_eq!(
            observe_step_events(&pre, &DrawKnowledge::none(), &post, &rand_ev),
            Ok(DrawKnowledge::none())
        );
        // Even a random insert that lands on top is not knowledge.
        let on_top = with_draw(&[8, 1, 2, 3, 4]);
        assert_eq!(
            observe_step_events(&pre, &DrawKnowledge::none(), &on_top, &rand_ev),
            Ok(DrawKnowledge::none())
        );
        let known = DrawKnowledge {
            top: vec![1],
            bottom: vec![],
        };
        assert_eq!(
            observe_step_events(&pre, &known, &post, &rand_ev),
            Err(HiddenRefusal::RandomInsertOverKnownPositions)
        );
        // A deterministic top placement AFTER a random insert in the same step
        // is tracked as known (#3984).
        let rand_then_top = with_draw(&[9, 1, 2, 8, 3, 4]);
        let events = [
            Event::CardEnteredDraw {
                uid: 8,
                placement: DrawPlacement::Random,
            },
            Event::CardEnteredDraw {
                uid: 9,
                placement: DrawPlacement::Top,
            },
        ];
        assert_eq!(
            observe_step_events(&pre, &DrawKnowledge::none(), &rand_then_top, &events),
            Ok(DrawKnowledge {
                top: vec![9],
                bottom: vec![],
            })
        );
    }

    #[test]
    fn reshuffle_tracks_perfect_fit_and_post_reshuffle_placements() {
        let pre = with_draw(&[1]);
        let known = DrawKnowledge {
            top: vec![1],
            bottom: vec![],
        };
        // Plain reshuffle clears prior knowledge.
        let post = with_draw(&[5, 4]);
        assert_eq!(
            observe_step_events(&pre, &known, &post, &[Event::Reshuffled { cards: 2 }]),
            Ok(DrawKnowledge::none())
        );
        // Perfect Fit from Discard places cards deterministically on top; the
        // last listener to fire sits at index 0.
        let post_pf = with_draw(&[6, 5, 4, 3]);
        let pf_events = [
            Event::Reshuffled { cards: 4 },
            Event::CardEnteredDraw {
                uid: 5,
                placement: DrawPlacement::Top,
            },
            Event::CardEnteredDraw {
                uid: 6,
                placement: DrawPlacement::Top,
            },
        ];
        assert_eq!(
            observe_step_events(&pre, &known, &post_pf, &pf_events),
            Ok(DrawKnowledge {
                top: vec![6, 5],
                bottom: vec![],
            })
        );
        // Immediately drawing the top Perfect Fit card leaves the second on top.
        let post_pf_drawn = with_draw(&[5, 4, 3]);
        let pf_draw_events = [
            Event::Reshuffled { cards: 4 },
            Event::CardEnteredDraw {
                uid: 5,
                placement: DrawPlacement::Top,
            },
            Event::CardEnteredDraw {
                uid: 6,
                placement: DrawPlacement::Top,
            },
            Event::CardDrawn { uid: 6 },
        ];
        assert_eq!(
            observe_step_events(&pre, &known, &post_pf_drawn, &pf_draw_events),
            Ok(DrawKnowledge {
                top: vec![5],
                bottom: vec![],
            })
        );
        // Single unknown Draw Perfect Fit listener in a full shuffle is exact.
        let pre_two = with_draw(&[1, 2]);
        let post_one_draw_pf = with_draw(&[1, 2, 4]);
        let one_draw_pf = [
            Event::Reshuffled { cards: 3 },
            Event::CardEnteredDraw {
                uid: 1,
                placement: DrawPlacement::PerfectFitFromDraw,
            },
        ];
        assert_eq!(
            observe_step_events(
                &pre_two,
                &DrawKnowledge::none(),
                &post_one_draw_pf,
                &one_draw_pf
            ),
            Ok(DrawKnowledge {
                top: vec![1],
                bottom: vec![],
            })
        );
        // Two unknown Draw Perfect Fit listeners in a full shuffle refuse
        // because their firing order depends on hidden pre-shuffle draw order.
        let post_two_draw_pf = with_draw(&[2, 1, 4]);
        let two_draw_pf = [
            Event::Reshuffled { cards: 3 },
            Event::CardEnteredDraw {
                uid: 1,
                placement: DrawPlacement::PerfectFitFromDraw,
            },
            Event::CardEnteredDraw {
                uid: 2,
                placement: DrawPlacement::PerfectFitFromDraw,
            },
        ];
        assert_eq!(
            observe_step_events(
                &pre_two,
                &DrawKnowledge::none(),
                &post_two_draw_pf,
                &two_draw_pf
            ),
            Err(HiddenRefusal::ReshufflePlacesKnownCards)
        );
        // When at least one of those two Draw Perfect Fit cards had a known
        // position before the shuffle, their relative order is observable.
        assert_eq!(
            observe_step_events(&pre_two, &known, &post_two_draw_pf, &two_draw_pf),
            Ok(DrawKnowledge {
                top: vec![2, 1],
                bottom: vec![],
            })
        );
        // Ki Chant restore with 1 unknown pre-shuffle draw card is exact; with
        // 2 unknown cards it refuses because their restored prefix order is
        // hidden.
        let post_ki_one = with_draw(&[1, 4, 5]);
        assert_eq!(
            observe_step_events(
                &pre,
                &DrawKnowledge::none(),
                &post_ki_one,
                &[
                    Event::Reshuffled { cards: 3 },
                    Event::CardEnteredDraw {
                        uid: 1,
                        placement: DrawPlacement::KiChantRestore,
                    },
                ],
            ),
            Ok(DrawKnowledge {
                top: vec![1],
                bottom: vec![],
            })
        );
        let post_ki_two = with_draw(&[1, 2, 4, 5]);
        assert_eq!(
            observe_step_events(
                &pre_two,
                &DrawKnowledge::none(),
                &post_ki_two,
                &[
                    Event::Reshuffled { cards: 4 },
                    Event::CardEnteredDraw {
                        uid: 2,
                        placement: DrawPlacement::KiChantRestore,
                    },
                    Event::CardEnteredDraw {
                        uid: 1,
                        placement: DrawPlacement::KiChantRestore,
                    },
                ],
            ),
            Err(HiddenRefusal::ReshufflePlacesKnownCards)
        );
    }

    #[test]
    fn observe_step_from_draw_matches_observe_step_across_fast_and_slow_paths() {
        let catalog = crate::catalog::CatalogBuilder::new().build();
        let pre = with_draw(&[1, 2, 3, 4]);
        let same_ptr = pre.clone();
        let drawn = with_draw(&[2, 3, 4]);
        let pushed_top = with_draw(&[9, 1, 2, 3, 4]);
        let top_ev = [Event::CardEnteredDraw {
            uid: 9,
            placement: DrawPlacement::Top,
        }];
        let rand_insert = with_draw(&[1, 9, 2, 3, 4]);
        let rand_ev = [Event::CardEnteredDraw {
            uid: 9,
            placement: DrawPlacement::Random,
        }];
        let reshuffle = [Event::Reshuffled { cards: 4 }];
        let known = DrawKnowledge {
            top: vec![1],
            bottom: vec![4],
        };
        for (know, post, events) in [
            (&DrawKnowledge::none(), &same_ptr, &[][..]),
            (&DrawKnowledge::none(), &drawn, &[][..]),
            (&DrawKnowledge::none(), &pushed_top, &[][..]),
            (&DrawKnowledge::none(), &pushed_top, &top_ev[..]),
            (&DrawKnowledge::none(), &rand_insert, &rand_ev[..]),
            (&known, &drawn, &[][..]),
            (&known, &pushed_top, &top_ev[..]),
            (&known, &rand_insert, &rand_ev[..]),
            (&known, &drawn, &reshuffle[..]),
        ] {
            let full = observe_step(&catalog, &pre, know, post, events);
            let fast = observe_step_from_draw(
                &catalog,
                pre.piles.get(PileId::Draw),
                pre.rng.get(RngStream::Rng).counter,
                know,
                post,
                events,
            );
            assert_eq!(fast, full);
        }
    }

    #[test]
    fn in_place_draw_transform_preserves_unknown_and_known_positions_without_refusal() {
        let pre = with_draw(&[1, 2, 3, 4, 5]);
        // Replacing two interior unknown cards (`2 -> 20`, `4 -> 21`, as in
        // `Charge!!`) keeps `DrawKnowledge::none()` without `UnexplainedDrawInsertion`.
        let post_mid = with_draw(&[1, 20, 3, 21, 5]);
        let ev_mid = [
            Event::DrawCardReplacedInPlace {
                old_uid: 2,
                new_uid: 20,
            },
            Event::DrawCardReplacedInPlace {
                old_uid: 4,
                new_uid: 21,
            },
        ];
        assert_eq!(
            observe_step_events(&pre, &DrawKnowledge::none(), &post_mid, &ev_mid),
            Ok(DrawKnowledge::none())
        );

        // Replacing an unknown card that happens to sit at index 0 must NOT
        // leak its position into `know.top`.
        let post_top_unknown = with_draw(&[20, 2, 3, 4, 5]);
        let ev_top = [Event::DrawCardReplacedInPlace {
            old_uid: 1,
            new_uid: 20,
        }];
        assert_eq!(
            observe_step_events(&pre, &DrawKnowledge::none(), &post_top_unknown, &ev_top),
            Ok(DrawKnowledge::none())
        );

        // Replacing known top/bottom cards substitutes `old_uid -> new_uid` in
        // place while leaving unknown interior replacements unknown.
        let known = DrawKnowledge {
            top: vec![1],
            bottom: vec![5],
        };
        let post_known = with_draw(&[20, 2, 21, 4, 22]);
        let ev_known = [
            Event::DrawCardReplacedInPlace {
                old_uid: 1,
                new_uid: 20,
            },
            Event::DrawCardReplacedInPlace {
                old_uid: 3,
                new_uid: 21,
            },
            Event::DrawCardReplacedInPlace {
                old_uid: 5,
                new_uid: 22,
            },
        ];
        assert_eq!(
            observe_step_events(&pre, &known, &post_known, &ev_known),
            Ok(DrawKnowledge {
                top: vec![20],
                bottom: vec![22],
            })
        );

        // A bogus replacement event naming an `old_uid` absent from `before`
        // fails closed with `UnexplainedDrawInsertion`.
        let bogus_ev = [Event::DrawCardReplacedInPlace {
            old_uid: 99,
            new_uid: 20,
        }];
        assert_eq!(
            observe_step_events(&pre, &DrawKnowledge::none(), &post_top_unknown, &bogus_ev),
            Err(HiddenRefusal::UnexplainedDrawInsertion)
        );
    }

    #[test]
    fn ki_chant_reveals_top_draw_cards_and_prevents_action_set_mismatch() {
        use crate::boundary::HotBoundary;
        use crate::canonical::{
            CanonicalCardV2, CanonicalRngV2, CanonicalStateV2, STATE_SCHEMA_V2,
        };
        use crate::engine::{self, Action, SelectionRef};
        use crate::ismcts::{Information, IsmctsParams, search_with_policy};
        use crate::ismcts_policy::HeuristicPolicy;
        use serde_json::{Value, json};
        use std::collections::BTreeMap;

        let mut player: BTreeMap<String, Value> = BTreeMap::new();
        player.insert("hp".into(), json!(60));
        player.insert("max_hp".into(), json!(70));
        player.insert(
            "player_phase".into(),
            json!(crate::engine::admission::PHASE_ORDINARY_ACTIONS),
        );
        player.insert("next_card_uid".into(), json!(20));
        player.insert("reward_card_pool".into(), json!("Fool"));
        let mut monster: BTreeMap<String, Value> = BTreeMap::new();
        monster.insert("kind".into(), json!("NIBBIT"));
        monster.insert("hp".into(), json!(40));
        monster.insert("max_hp".into(), json!(40));

        let mk = |id: &str, uid: u64| -> CanonicalCardV2 {
            serde_json::from_value(json!({ "id": id, "uid": uid, "upgrade": 0 })).unwrap()
        };
        let mut piles = BTreeMap::new();
        piles.insert("hand".into(), vec![mk("KI_CHANT", 1)]);
        // 5 draw cards with duplicate Strike + Defend + TheFool so different
        // top-3 slices produce different legal action counts/options.
        piles.insert(
            "draw".into(),
            vec![
                mk("STRIKE_FOOL", 10),
                mk("STRIKE_FOOL", 11),
                mk("DEFEND_FOOL", 12),
                mk("DEFEND_FOOL", 13),
                mk("THE_FOOL", 14),
            ],
        );
        piles.insert("discard".into(), Vec::new());

        let mut rng = BTreeMap::new();
        for stream in ["ai", "rng", "sel", "targets", "niche", "generation"] {
            rng.insert(
                stream.into(),
                CanonicalRngV2 {
                    words: [1, 2, 3, 4],
                    counter: 0,
                },
            );
        }
        let doc = CanonicalStateV2 {
            schema: STATE_SCHEMA_V2.into(),
            game_build: Some("v0.115.0".into()),
            player,
            monsters: vec![monster],
            piles,
            rng,
            continuations: Vec::new(),
            refusal: None,
        };
        let catalog = HotBoundary::catalog_from_canonical(&doc).unwrap();
        let state = HotBoundary::from_canonical(&doc, &catalog).unwrap();
        engine::admit(&doc, &state, &catalog).unwrap();

        let mut events = Vec::new();
        let parked = engine::apply_action_into(
            &state,
            &catalog,
            &Action::Play {
                uid: 1,
                target: None,
                selection: SelectionRef::NONE,
            },
            &mut events,
        )
        .unwrap();
        assert!(parked.pending.is_some());

        // Playing KiChant reveals the top 3 cards of Draw (`10, 11, 12`).
        let know_after_play =
            observe_step(&catalog, &state, &DrawKnowledge::none(), &parked, &events).unwrap();
        assert_eq!(know_after_play.top, vec![10, 11, 12]);
        assert!(know_after_play.bottom.is_empty());

        // `observe_pending_reveal` recovers the same revealed prefix even from
        // `DrawKnowledge::none()` on a pre-parked KiChant root.
        let know_root = observe_pending_reveal(&catalog, &parked, &DrawKnowledge::none()).unwrap();
        assert_eq!(know_root.top, vec![10, 11, 12]);

        // Answering KiChant removes all 3 revealed cards from Draw (1 to Hand,
        // 2 to Discard), cleanly clearing `know.top`.
        let answers = engine::legal_actions(&parked, &catalog);
        assert!(!answers.is_empty());
        events.clear();
        let resumed =
            engine::apply_action_into(&parked, &catalog, &answers[0], &mut events).unwrap();
        let know_after_select =
            observe_step(&catalog, &parked, &know_after_play, &resumed, &events).unwrap();
        assert!(know_after_select.is_empty());

        // Hidden-information ISMCTS starting before KiChant must never hit
        // `ActionSetDependsOnHiddenState` when KiChant parks with different
        // sampled top-3 slices.
        let policy = HeuristicPolicy::puct();
        let mut params = IsmctsParams::new(Information::Hidden, 64, 19);
        params.horizon = 8;
        let res = search_with_policy(
            &state,
            &DrawKnowledge::none(),
            &catalog,
            &params,
            &policy,
            None,
        )
        .unwrap();
        assert!(
            !res.refusals
                .keys()
                .any(|k| k.contains("ActionSetDependsOnHiddenState")),
            "KiChant must never trigger ActionSetDependsOnHiddenState: {:?}",
            res.refusals
        );
    }
}

//! A non-Fool's Shoot card gives it an arrow slot (v0.113.0, #4208).
//!
//! `CardPile::AddInternal` RVA `0x135df4` IL_009a-IL_00d8: a card tagged
//! `Shoot` entering a combat pile in combat, whose owner's character has no
//! base arrow slot and who holds none, calls `ArrowCmd.GainArrowSlot`. The
//! crate grants at the move into Play (`damage::shoot_card_entered_play`) and
//! refuses a slot read it cannot settle (`damage::refuse_unsettled_shoot_slot`).
use serde_json::json;
use sts_sim::{
    boundary::HotBoundary,
    canonical::CanonicalStateV2,
    engine::{self, Action, EngineRefusal, SelectionRef},
};

fn ironclad_with(hand: serde_json::Value, draw: serde_json::Value) -> CanonicalStateV2 {
    let mut doc: CanonicalStateV2 = serde_json::from_str(include_str!(
        "../fixtures/canonical_state_v2_ironclad_toadpoles.json"
    ))
    .unwrap();
    doc.player.insert("next_card_uid".to_owned(), json!(10));
    doc.monsters.truncate(1);
    doc.monsters[0].insert("hp".to_owned(), json!(100));
    doc.monsters[0].insert("max_hp".to_owned(), json!(100));
    doc.piles = serde_json::from_value(json!({
        "hand": hand, "draw": draw, "discard": []
    }))
    .unwrap();
    doc
}

fn play(
    doc: &CanonicalStateV2,
    uid: u32,
    target: Option<u8>,
) -> Result<CanonicalStateV2, EngineRefusal> {
    let catalog = HotBoundary::catalog_from_canonical(doc).unwrap();
    let state = HotBoundary::from_canonical(doc, &catalog).unwrap();
    engine::admit(doc, &state, &catalog).unwrap();
    let mut events = Vec::new();
    let next = engine::apply_action_into(
        &state,
        &catalog,
        &Action::Play {
            uid,
            target,
            selection: SelectionRef::NONE,
        },
        &mut events,
    )?;
    Ok(HotBoundary::try_to_canonical(&next, &catalog).unwrap())
}

/// An Ironclad holds no slot, so before v0.113.0's grant Quick Shot found
/// no arrow and dealt nothing. Entering Play gives it one; the shot then
/// impales the Toadpole with it.
#[test]
fn a_non_fool_quick_shot_gains_a_slot_on_entering_play_and_shoots() {
    let doc = ironclad_with(
        json!([{"id": "QUICK_SHOT", "upgrade": 0, "uid": 0}]),
        json!([]),
    );
    assert!(!doc.player.contains_key("fool_arrows"));
    let next = play(&doc, 0, Some(0)).unwrap();
    assert!(
        next.monsters[0]["hp"].as_i64().unwrap() < 100,
        "the arrow attack ran"
    );
    let arrows = next.player.get("fool_arrows").expect("a slot was granted");
    let slots = arrows[0].as_array().unwrap();
    assert_eq!(slots.len(), 1, "exactly one slot: {arrows}");
    assert_eq!(
        slots[0][0],
        json!(1),
        "the slot is Away, in the Toadpole: {arrows}"
    );
}

/// Cho Firm reads `PlayerHasAnyArrows`. With a Shoot card in Draw, native
/// may already have granted the slot (if that card moved this combat), so
/// the read refuses by name rather than guess.
#[test]
fn a_slot_read_refuses_while_a_shoot_card_may_have_granted_one() {
    let doc = ironclad_with(
        json!([{"id": "CHO_FIRM", "upgrade": 0, "uid": 0}]),
        json!([{"id": "QUICK_SHOT", "upgrade": 0, "uid": 1}]),
    );
    let refusal = play(&doc, 0, None);
    assert!(
        matches!(&refusal, Err(EngineRefusal::MalformedArgs(why)) if why.contains("Shoot card")),
        "{refusal:?}"
    );

    // With no Shoot card anywhere there is nothing to settle.
    let doc = ironclad_with(
        json!([{"id": "CHO_FIRM", "upgrade": 0, "uid": 0}]),
        json!([]),
    );
    play(&doc, 0, None).unwrap();
}

fn apply(doc: &CanonicalStateV2, action: Action) -> Result<CanonicalStateV2, EngineRefusal> {
    let catalog = HotBoundary::catalog_from_canonical(doc).unwrap();
    let state = HotBoundary::from_canonical(doc, &catalog).unwrap();
    engine::admit(doc, &state, &catalog).unwrap();
    let mut events = Vec::new();
    let next = engine::apply_action_into(&state, &catalog, &action, &mut events)?;
    Ok(HotBoundary::try_to_canonical(&next, &catalog).unwrap())
}

fn slot_count(doc: &CanonicalStateV2) -> usize {
    doc.player
        .get("fool_arrows")
        .map_or(0, |arrows| arrows[0].as_array().unwrap().len())
}

fn block(doc: &CanonicalStateV2) -> i64 {
    doc.player
        .get("block")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0)
}

/// #4293: `CardPile::AddInternal` (v0.113.1 RVA `0x135eac`) grants the slot
/// on every add to a combat pile, a draw into Hand among them. YCA3R5TSC8JD
/// n23 drew its Hobbling Shot at a turn start and native held the slot from
/// then on. The turn-start draw here puts Quick Shot in Hand, and the state
/// the End Turn hands back carries the slot (`damage::settle_shoot_slot`).
#[test]
fn a_non_fool_drawing_a_shoot_card_holds_a_slot() {
    let doc = ironclad_with(
        json!([]),
        json!([{"id": "QUICK_SHOT", "upgrade": 0, "uid": 0}]),
    );
    let next = apply(&doc, Action::EndTurn).unwrap();
    let hand = next.piles.get("hand").unwrap();
    assert!(
        hand.iter().any(|card| card.id == "QUICK_SHOT"),
        "the turn start drew it"
    );
    assert_eq!(slot_count(&next), 1, "{:?}", next.player.get("fool_arrows"));
}

/// #4293: a Shoot card in Hand proves the grant, so an action that never
/// touches it still ends holding the slot. A Shoot card that sits only in
/// Draw proves nothing, and no slot is invented for it.
#[test]
fn a_shoot_card_outside_draw_settles_the_slot_and_one_in_draw_does_not() {
    let in_hand = ironclad_with(
        json!([
            {"id": "DEFEND_IRONCLAD", "upgrade": 0, "uid": 0},
            {"id": "QUICK_SHOT", "upgrade": 0, "uid": 1}
        ]),
        json!([]),
    );
    assert_eq!(slot_count(&play(&in_hand, 0, None).unwrap()), 1);

    let in_draw = ironclad_with(
        json!([{"id": "DEFEND_IRONCLAD", "upgrade": 0, "uid": 0}]),
        json!([{"id": "QUICK_SHOT", "upgrade": 0, "uid": 1}]),
    );
    let next = play(&in_draw, 0, None).unwrap();
    assert!(
        !next.player.contains_key("fool_arrows"),
        "{:?}",
        next.player
    );
}

/// #4293: Cho Firm's `PlayerHasAnyArrows` read settles first. A Quick Shot in
/// Hand proves native granted the slot, so the read no longer refuses (the
/// Draw-only shape still does, above) and finds the ready arrow: two Block
/// gains instead of one.
#[test]
fn a_slot_read_settles_a_shoot_card_in_hand() {
    let doc = ironclad_with(
        json!([
            {"id": "CHO_FIRM", "upgrade": 0, "uid": 0},
            {"id": "QUICK_SHOT", "upgrade": 0, "uid": 1}
        ]),
        json!([]),
    );
    let next = play(&doc, 0, None).unwrap();
    let alone = ironclad_with(
        json!([{"id": "CHO_FIRM", "upgrade": 0, "uid": 0}]),
        json!([]),
    );
    let single = block(&play(&alone, 0, None).unwrap());
    assert!(single > 0);
    assert_eq!(block(&next), 2 * single);
    assert_eq!(slot_count(&next), 1);
}

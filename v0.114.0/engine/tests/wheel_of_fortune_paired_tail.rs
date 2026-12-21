//! #4314: Wheel of Fortune's DiscardAndDraw (and its empty-Hand Draw) is
//! the body's awaited tail, run under the card's own CardPlay frame as the
//! Calculated Gamble paired program (#2667). A Draw that parks on a
//! Stratagem reshuffle choice or a selecting Hellraiser Strike returns to
//! the play without replaying the discards, and the parked program is bound
//! to the printed Cards 7 / 9.

use serde_json::json;
use sts_sim::{
    boundary::HotBoundary,
    canonical::CanonicalStateV2,
    engine::{self, Action, SelectionRef},
    hot::HotState,
};

fn entry() -> CanonicalStateV2 {
    let mut doc: CanonicalStateV2 = serde_json::from_str(include_str!(
        "../fixtures/canonical_state_v2_ironclad_toadpoles.json"
    ))
    .unwrap();
    doc.player = serde_json::from_value(json!(
        {"hp":100,"max_hp":100,"player_phase":3,"next_card_uid":20}
    ))
    .unwrap();
    doc.monsters = serde_json::from_value(json!(
        [{"kind":"TOADPOLE","hp":100,"max_hp":100,"loop_pos":2}]
    ))
    .unwrap();
    doc
}

fn with_stratagem(doc: &mut CanonicalStateV2) {
    doc.player.insert("stratagem".into(), json!(1));
}

fn with_hellraiser(doc: &mut CanonicalStateV2) {
    doc.player.insert("hellraiser".into(), json!(1));
    doc.player.insert(
        "after_side_turn_end_power_order".into(),
        json!([["hellraiser", 0]]),
    );
    doc.player
        .insert("next_after_side_turn_end_power_uid".into(), json!(1));
}

fn play(doc: &CanonicalStateV2, uid: u32) -> engine::Transition {
    let catalog = HotBoundary::catalog_from_canonical(doc).unwrap();
    let state = HotBoundary::from_canonical(doc, &catalog).unwrap();
    engine::admit(doc, &state, &catalog).unwrap();
    engine::apply_action(
        &state,
        &catalog,
        &Action::Play {
            uid,
            target: None,
            selection: SelectionRef::NONE,
        },
    )
    .unwrap()
}

/// Cold roundtrip plus admission, as the Gamble tail witnesses do.
fn wire(doc: &CanonicalStateV2, state: &HotState) -> CanonicalStateV2 {
    let catalog = HotBoundary::catalog_from_canonical(doc).unwrap();
    let wire = HotBoundary::try_to_canonical(state, &catalog).unwrap();
    let rebuilt = HotBoundary::catalog_from_canonical(&wire).unwrap();
    let cold = HotBoundary::from_canonical(&wire, &catalog).unwrap();
    assert_eq!(cold, *state, "cold publication preserves exact state");
    if !state.history.over {
        let rebuilt_state = HotBoundary::from_canonical(&wire, &rebuilt).unwrap();
        engine::admit(&wire, &rebuilt_state, &rebuilt).unwrap();
        assert_eq!(
            HotBoundary::try_to_canonical(&rebuilt_state, &rebuilt).unwrap(),
            wire
        );
    }
    wire
}

fn cold_apply(parked: &CanonicalStateV2, action: Action) -> CanonicalStateV2 {
    let catalog = HotBoundary::catalog_from_canonical(parked).unwrap();
    let state = HotBoundary::from_canonical(parked, &catalog).unwrap();
    engine::admit(parked, &state, &catalog).unwrap();
    let mut events = Vec::new();
    let next = engine::apply_action_into(&state, &catalog, &action, &mut events).unwrap();
    wire(parked, &next)
}

/// Drive every legal answer from a parked state to a terminal wire.
fn terminals(parked: &CanonicalStateV2) -> Vec<CanonicalStateV2> {
    let mut frontier = vec![parked.clone()];
    let mut done = Vec::new();
    while let Some(current) = frontier.pop() {
        if !current.player.contains_key("pending") {
            done.push(current);
            continue;
        }
        let catalog = HotBoundary::catalog_from_canonical(&current).unwrap();
        let state = HotBoundary::from_canonical(&current, &catalog).unwrap();
        engine::admit(&current, &state, &catalog).unwrap();
        let choices = engine::legal_actions(&state, &catalog);
        assert!(!choices.is_empty(), "a parked state offers an answer");
        for choice in choices {
            frontier.push(cold_apply(&current, choice));
        }
    }
    done
}

fn uids(doc: &CanonicalStateV2, pile: &str) -> Vec<u32> {
    doc.piles
        .get(pile)
        .map(|cards| cards.iter().map(|card| card.uid.unwrap() as u32).collect())
        .unwrap_or_default()
}

fn parked_draw_index(parked: &CanonicalStateV2) -> usize {
    parked
        .continuations
        .iter()
        .position(|frame| {
            frame
                .fields
                .get("caller")
                .and_then(|caller| caller.as_str())
                == Some("none")
        })
        .unwrap_or_else(|| panic!("a parked CardPlay-owned Draw is on the stack"))
}

fn wheel_hand(upgrade: u8) -> serde_json::Value {
    json!({
        "hand": [
            {"id":"WHEEL_OF_FORTUNE","uid":0,"upgrade":upgrade},
            {"id":"DEFEND_SILENT","uid":1,"upgrade":0},
            {"id":"DEFEND_SILENT","uid":2,"upgrade":0}
        ],
        "draw": [],
        "discard": [
            {"id":"DEFEND_SILENT","uid":7,"upgrade":0},
            {"id":"DEFEND_SILENT","uid":8,"upgrade":0}
        ],
    })
}

#[test]
fn wheel_stratagem_reshuffle_parks_the_paired_draw_and_resumes_both_levels() {
    for upgrade in 0..=1_u8 {
        let mut doc = entry();
        with_stratagem(&mut doc);
        doc.piles = serde_json::from_value(wheel_hand(upgrade)).unwrap();
        let result = play(&doc, 0);
        let parked = wire(&doc, &result.state);
        assert!(
            parked.player.contains_key("pending"),
            "the Stratagem reshuffle parks Wheel of Fortune's Draw"
        );
        // The discards committed before the Draw: both Hand Defends were
        // reshuffled with the two already in Discard.
        assert!(uids(&parked, "discard").is_empty());
        let frame = &parked.continuations[parked_draw_index(&parked)];
        let cards = 7 + 2 * u64::from(upgrade);
        assert_eq!(
            frame.fields["caller_locals"],
            json!(["gamble_paired", cards, []]),
            "the program carries the printed Cards and no Sly sibling"
        );
        let done = terminals(&parked);
        assert!(!done.is_empty());
        for terminal in &done {
            assert!(!terminal.player.contains_key("pending"));
            assert!(terminal.continuations.is_empty());
            let mut hand = uids(terminal, "hand");
            hand.sort_unstable();
            assert_eq!(hand, [1, 2, 7, 8], "every card returns to Hand once");
            assert!(uids(terminal, "draw").is_empty());
            assert_eq!(uids(terminal, "exhaust"), [0], "Wheel exhausts once");
        }
    }
}

#[test]
fn wheel_empty_hand_draw_is_the_same_owned_tail() {
    let mut doc = entry();
    with_stratagem(&mut doc);
    doc.piles = serde_json::from_value(json!({
        "hand": [{"id":"WHEEL_OF_FORTUNE","uid":0,"upgrade":0}],
        "draw": [],
        "discard": [
            {"id":"DEFEND_SILENT","uid":7,"upgrade":0},
            {"id":"DEFEND_SILENT","uid":8,"upgrade":0}
        ],
    }))
    .unwrap();
    let result = play(&doc, 0);
    let parked = wire(&doc, &result.state);
    assert!(parked.player.contains_key("pending"));
    let frame = &parked.continuations[parked_draw_index(&parked)];
    assert_eq!(
        frame.fields["caller_locals"],
        json!(["gamble_paired", 7, []])
    );
    for terminal in terminals(&parked) {
        assert!(terminal.continuations.is_empty());
        let mut hand = uids(&terminal, "hand");
        hand.sort_unstable();
        assert_eq!(hand, [7, 8]);
        assert_eq!(uids(&terminal, "exhaust"), [0]);
    }
}

#[test]
fn wheel_hellraiser_selecting_strike_parks_and_resumes() {
    let mut doc = entry();
    with_hellraiser(&mut doc);
    doc.piles = serde_json::from_value(json!({
        "hand": [
            {"id":"WHEEL_OF_FORTUNE","uid":0,"upgrade":0},
            {"id":"DEFEND_SILENT","uid":1,"upgrade":0}
        ],
        // The Strike arrives third, so its nested Select has a choice.
        "draw": [
            {"id":"DEFEND_SILENT","uid":4,"upgrade":0},
            {"id":"DEFEND_SILENT","uid":5,"upgrade":0},
            {"id":"SCULPTING_STRIKE","uid":3,"upgrade":0},
            {"id":"DEFEND_SILENT","uid":6,"upgrade":0}
        ],
        "discard": [],
    }))
    .unwrap();
    let result = play(&doc, 0);
    let parked = wire(&doc, &result.state);
    assert!(
        parked.player.contains_key("pending"),
        "the Hellraiser selection parks Wheel of Fortune's Draw"
    );
    assert_eq!(uids(&parked, "discard"), [1], "the discard committed first");
    let frame = &parked.continuations[parked_draw_index(&parked)];
    assert_eq!(
        frame.fields["caller_locals"],
        json!(["gamble_paired", 7, []])
    );
    for terminal in terminals(&parked) {
        assert!(!terminal.player.contains_key("pending"));
        assert!(terminal.continuations.is_empty());
        assert_eq!(uids(&terminal, "exhaust"), [0]);
        assert!(uids(&terminal, "draw").is_empty() || !uids(&terminal, "hand").is_empty());
    }
}

/// A cold wire whose parked program names another count refuses. The cold
/// ActionReplay import re-derives the parked stack from its root, so this
/// does not isolate the printed-Cards binding in
/// `play::cardplay_draw_record_is_exact`; the lib test
/// `engine::play::wheel_of_fortune_paired_tail_tests` reaches that arm directly.
#[test]
fn wheel_paired_program_off_the_printed_cards_refuses() {
    let mut doc = entry();
    with_stratagem(&mut doc);
    doc.piles = serde_json::from_value(wheel_hand(0)).unwrap();
    let result = play(&doc, 0);
    let parked = wire(&doc, &result.state);
    let index = parked_draw_index(&parked);
    let cases: Vec<(&str, u64, serde_json::Value)> = vec![
        // A Gamble-shaped frozen count (the two discards) is not Wheel's.
        ("hand-size count", 2, json!(["gamble_paired", 2, []])),
        ("upgraded count", 9, json!(["gamble_paired", 9, []])),
    ];
    for (name, requested, locals) in cases {
        let mut forged = parked.clone();
        forged.continuations[index]
            .fields
            .insert("caller_locals".to_owned(), locals);
        forged.continuations[index]
            .fields
            .insert("requested".to_owned(), json!(requested));
        let catalog = HotBoundary::catalog_from_canonical(&forged).unwrap();
        let refused = match HotBoundary::from_canonical(&forged, &catalog) {
            Err(_) => true,
            Ok(state) => {
                engine::admit(&forged, &state, &catalog).is_err()
                    || engine::legal_actions(&state, &catalog)
                        .into_iter()
                        .all(|choice| {
                            let mut events = Vec::new();
                            engine::apply_action_into(&state, &catalog, &choice, &mut events)
                                .is_err()
                        })
            }
        };
        assert!(refused, "{name} refuses");
    }
}

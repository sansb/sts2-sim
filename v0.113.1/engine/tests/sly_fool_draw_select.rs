//! Rooted Sly Ki Chant and Recall children (v0.113.0, #4181).
//!
//! Shadow Step+ discards a Hand of [Sly Defend, Sly child, Sly Defend]; the
//! frozen batch then auto-plays the three in that order. Recall retrieves a
//! Discard card to the top of Draw after dislodging its target's arrows; Ki
//! Chant reshuffles the carrier's Discard into Draw, keeps one of the top
//! cards and discards the rest out of Draw. Every captured UID still plays
//! exactly once at its own cursor (`CardCmd/<DiscardAndDraw>d__4::MoveNext`
//! RVA `0x43aa8c` IL_0321, AutoPlay has no pile test), and Ki Chant's
//! Draw-pile discard captures no Sly (`0x43aa8c` IL_00f6-IL_010c, Hand only).
//! The IL walk is on `engine::admission::rooted_sly_fool_draw_select_child_is_exact`.
use serde_json::json;
use sts_sim::{
    boundary::HotBoundary,
    canonical::CanonicalStateV2,
    engine::{self, Action, Event, SelectionRef},
};

fn entry(id: &str, upgrade: u8, draw: serde_json::Value) -> CanonicalStateV2 {
    let mut doc: CanonicalStateV2 = serde_json::from_str(include_str!(
        "../fixtures/canonical_state_v2_ironclad_toadpoles.json"
    ))
    .unwrap();
    doc.player.insert("next_card_uid".to_owned(), json!(10));
    doc.player.insert("master_planner".to_owned(), json!(1));
    doc.player.insert(
        "after_card_played_power_order".to_owned(),
        json!([["master_planner", 0]]),
    );
    doc.player
        .insert("next_after_side_turn_end_power_uid".to_owned(), json!(1));
    doc.monsters.truncate(1);
    doc.monsters[0].insert("hp".to_owned(), json!(100));
    doc.monsters[0].insert("max_hp".to_owned(), json!(100));
    doc.piles = serde_json::from_value(json!({
        "hand": [
            {"id": "SHADOW_STEP", "upgrade": 1, "uid": 0},
            {"id": "DEFEND_IRONCLAD", "upgrade": 0, "uid": 2, "local_keywords": ["Sly"]},
            {"id": id, "upgrade": upgrade, "uid": 1, "local_keywords": ["Sly"]},
            {"id": "DEFEND_IRONCLAD", "upgrade": 0, "uid": 3, "local_keywords": ["Sly"]}
        ],
        "draw": draw, "discard": []
    }))
    .unwrap();
    doc
}

fn load(doc: &CanonicalStateV2) -> (sts_sim::catalog::Catalog, sts_sim::hot::HotState) {
    let catalog = HotBoundary::catalog_from_canonical(doc).unwrap();
    let state = HotBoundary::from_canonical(doc, &catalog).unwrap();
    (catalog, state)
}

fn reload_admitted(doc: &CanonicalStateV2) {
    let (catalog, state) = load(doc);
    engine::admit(doc, &state, &catalog).unwrap();
    assert_eq!(
        HotBoundary::try_to_canonical(&state, &catalog).unwrap(),
        *doc
    );
}

fn cold_apply(doc: &CanonicalStateV2, action: &Action) -> (CanonicalStateV2, Vec<Event>) {
    let (catalog, state) = load(doc);
    engine::admit(doc, &state, &catalog).unwrap();
    let mut events = Vec::new();
    let next = engine::apply_action_into(&state, &catalog, action, &mut events).unwrap();
    (
        HotBoundary::try_to_canonical(&next, &catalog).unwrap(),
        events,
    )
}

fn legal(doc: &CanonicalStateV2) -> Vec<Action> {
    let (catalog, state) = load(doc);
    engine::legal_actions(&state, &catalog)
}

fn played(events: &[Event]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::CardPlayed { uid, .. } => Some(*uid),
            _ => None,
        })
        .collect()
}

fn pile(doc: &CanonicalStateV2, name: &str) -> Vec<u64> {
    doc.piles
        .get(name)
        .map(|cards| cards.iter().map(|card| card.uid.unwrap()).collect())
        .unwrap_or_default()
}

fn play_shadow_step(doc: &CanonicalStateV2) -> (CanonicalStateV2, Vec<Event>) {
    cold_apply(
        doc,
        &Action::Play {
            uid: 0,
            target: None,
            selection: SelectionRef::NONE,
        },
    )
}

/// One of the player's arrows impales the only monster.
fn impale_the_target(doc: &mut CanonicalStateV2) {
    let (_, state) = load(doc);
    let target_uid = state.monsters[0].uid;
    doc.player.insert(
        "fool_arrows".to_owned(),
        json!([[[1, false]], [[target_uid, [0], 1, true]], 1]),
    );
}

/// Both levels of both rows admit at the root and at the child's public
/// choice, with the frozen batch order persisted. Recall opens its choice
/// only on an impaled target (#4295, below), so its parked case impales the
/// one monster first.
#[test]
fn rooted_sly_ki_chant_and_recall_children_admit_and_park() {
    for id in ["KI_CHANT", "RECALL"] {
        for upgrade in [0, 1] {
            let mut doc = entry(id, upgrade, json!([]));
            if id == "RECALL" {
                impale_the_target(&mut doc);
            }
            reload_admitted(&doc);
            let (parked, events) = play_shadow_step(&doc);
            assert!(parked.player.contains_key("pending"), "{id}+{upgrade}");
            assert_eq!(played(&events), [0, 2, 1], "{id}+{upgrade}");
            assert_eq!(pile(&parked, "play"), [0, 1], "{id}+{upgrade}");
            let batch = parked
                .continuations
                .iter()
                .find(|frame| frame.fields.get("source") == Some(&json!("Sly discard")))
                .expect("the Sly batch is persisted at the child's choice");
            assert_eq!(
                batch.fields["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|entry| entry["uid"].as_u64().unwrap())
                    .collect::<Vec<_>>(),
                [2, 1, 3]
            );
            reload_admitted(&parked);
        }
    }
}

/// #4295: an auto-played Recall on an unimpaled target opens no choice.
///
/// `CardCmd/<AutoPlay>d__0::MoveNext` (v0.113.1 RVA `0x43a59c`) gives an
/// AnyEnemy card (`TargetType` 2, IL_023c-IL_024d) with a null target
/// `Rng.CombatTargets.NextItem(HittableEnemies)` (IL_0252-IL_028a), moves it
/// to its result pile unplayed when that is null (IL_028f-IL_02a8), and
/// otherwise passes the target to `OnPlayWrapper` (IL_060b-IL_062a). So the
/// Sly Recall's `OnPlay` runs with the one monster as `cardPlay.Target`.
/// That target holds no arrow, so `Recall/<OnPlay>d__5::MoveNext` RVA
/// `0x405c50` IL_0057-IL_0059 leaves before its `FromCombatPile`: the batch
/// runs on to the last sibling with no pending choice.
#[test]
fn rooted_sly_recall_on_an_unimpaled_target_opens_no_choice() {
    for upgrade in [0, 1] {
        let doc = entry("RECALL", upgrade, json!([]));
        reload_admitted(&doc);
        let (done, events) = play_shadow_step(&doc);
        assert!(!done.player.contains_key("pending"), "RECALL+{upgrade}");
        assert_eq!(played(&events), [0, 2, 1, 3], "RECALL+{upgrade}");
        assert!(
            done.continuations
                .iter()
                .all(|frame| frame.fields.get("source") != Some(&json!("Sly discard"))),
            "the Sly batch finished"
        );
        assert!(pile(&done, "draw").is_empty(), "nothing was retrieved");
        assert!(pile(&done, "discard").contains(&1), "Recall's route");
        reload_admitted(&done);
    }
}

#[test]
fn rooted_sly_recall_dislodges_then_retrieves_to_draw_top() {
    for upgrade in [0, 1] {
        let mut doc = entry("RECALL", upgrade, json!([]));
        let (_, state) = load(&doc);
        let target_uid = state.monsters[0].uid;
        // Two of the player's arrows impale the only monster; Yah answers the
        // first AfterArrowDislodged (`YahPower/<AfterArrowDislodged>d__8`
        // RVA `0x38eb44`).
        doc.player.insert(
            "fool_arrows".to_owned(),
            json!([[[1, false], [1, false]], [[target_uid, [0, 1], 1, true]], 2]),
        );
        doc.player.insert("yah".to_owned(), json!(2));
        reload_admitted(&doc);
        let energy_before = load(&doc).1.energy;
        let (parked, _) = play_shadow_step(&doc);
        let arrows = &parked.player["fool_arrows"];
        assert_eq!(
            arrows[1],
            json!([]),
            "Recall dislodged every arrow in its auto-played target before its choice"
        );
        assert_eq!(load(&parked).1.energy, energy_before + 2, "Yah fired once");
        let choices = legal(&parked);
        assert_eq!(choices.len(), 2, "the played and the pending Defend");
        let mut retrieved = Vec::new();
        for choice in &choices {
            let (done, events) = cold_apply(&parked, choice);
            assert!(!done.player.contains_key("pending"));
            assert_eq!(played(&events), [3], "the later sibling plays once");
            assert_eq!(done.player["block"], json!(10));
            let moved = events
                .iter()
                .find_map(|event| match event {
                    Event::CardResolved {
                        uid,
                        pile: sts_sim::hot::PileId::Draw,
                    } => Some(u64::from(*uid)),
                    _ => None,
                })
                .expect("the answer moves its card to Draw");
            // The earlier sibling stays on top of Draw; the later one plays
            // from there at its cursor and leaves Draw empty.
            let expected_draw: Vec<u64> = if moved == 2 { vec![2] } else { vec![] };
            assert_eq!(pile(&done, "draw"), expected_draw);
            retrieved.push(moved);
            assert!(pile(&done, "discard").contains(&1), "Recall's route");
            reload_admitted(&done);
        }
        retrieved.sort_unstable();
        assert_eq!(retrieved, [2, 3], "both Discard siblings are retrievable");
        // A selection out of range is refused atomically.
        let (catalog, state) = load(&parked);
        assert!(
            engine::apply_action(
                &state,
                &catalog,
                &Action::Select {
                    answer: engine::SelectionAnswer::OptionIndex(u32::MAX)
                },
            )
            .is_err()
        );
    }
}

#[test]
fn rooted_sly_ki_chant_reshuffles_the_carrier_and_plays_each_sibling_once() {
    // Draw empty (ShuffleIfNecessary over the whole Discard), Draw short of
    // `Cards` (snapshot, Shuffle, the snapshot back on top), Draw at least
    // `Cards` (no shuffle).
    let one = json!([{"id": "STRIKE_IRONCLAD", "upgrade": 0, "uid": 5}]);
    let four = json!([
        {"id": "STRIKE_IRONCLAD", "upgrade": 0, "uid": 5},
        {"id": "STRIKE_IRONCLAD", "upgrade": 0, "uid": 6},
        {"id": "STRIKE_IRONCLAD", "upgrade": 0, "uid": 7},
        {"id": "STRIKE_IRONCLAD", "upgrade": 0, "uid": 8}
    ]);
    for upgrade in [0u8, 1] {
        let count = 3 + usize::from(upgrade);
        for (label, draw) in [
            ("empty", json!([])),
            ("short", one.clone()),
            ("full", four.clone()),
        ] {
            let doc = entry("KI_CHANT", upgrade, draw);
            reload_admitted(&doc);
            let (parked, events) = play_shadow_step(&doc);
            let reshuffled = events
                .iter()
                .any(|event| matches!(event, Event::Reshuffled { .. }));
            assert_eq!(reshuffled, label != "full", "{label}+{upgrade}");
            let draw = pile(&parked, "draw");
            if label == "short" {
                assert_eq!(draw[0], 5, "the surviving snapshot is back on top");
            }
            if label != "full" {
                assert!(
                    draw.contains(&2) && draw.contains(&3),
                    "{label}+{upgrade}: both siblings were reshuffled into Draw"
                );
            }
            let top = draw.len().min(count);
            let choices = legal(&parked);
            assert_eq!(choices.len(), top, "{label}+{upgrade}");
            for choice in &choices {
                let (done, events) = cold_apply(&parked, choice);
                assert!(!done.player.contains_key("pending"));
                let after = played(&events);
                assert_eq!(
                    after.iter().filter(|uid| **uid == 3).count(),
                    1,
                    "{label}+{upgrade}: the later Sly sibling plays once, at its cursor, \
                     even when Ki Chant discarded it out of Draw: {after:?}"
                );
                assert_eq!(
                    after.iter().filter(|uid| **uid == 2).count(),
                    0,
                    "{label}+{upgrade}: the earlier sibling never replays"
                );
                assert_eq!(
                    done.player["block"],
                    json!(10),
                    "{label}+{upgrade}: two Defends"
                );
                // The pick goes to Hand; a picked later sibling then plays
                // from Hand at its cursor.
                let hand = pile(&done, "hand");
                assert!(hand.len() <= 1 && !hand.contains(&3), "{label}+{upgrade}");
                assert_eq!(
                    pile(&done, "draw").len(),
                    draw.len() - top,
                    "{label}+{upgrade}: the rest of the top cards were discarded"
                );
                reload_admitted(&done);
            }
        }
    }
}

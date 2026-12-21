//! Hand Drill's Vulnerable on a pending-kill monster (#4495), read back from
//! native recordings and replayed through the engine.
//!
//! `tests/native/v0114_hand_drill_pending_kill/*.native.json` were recorded on
//! the archived v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless
//! harness and `tests/native/probe.py`; the README beside them says how. The
//! engine side is `damage::after_monster_block_broken`.
use serde_json::{Value, json};
use sts_sim::{
    boundary::HotBoundary,
    canonical::CanonicalStateV2,
    engine::{self, Action, SelectionRef},
};

const DIR: &str = "tests/native/v0114_hand_drill_pending_kill";

fn recording(name: &str) -> Value {
    let dir = format!("{}/{DIR}", env!("CARGO_MANIFEST_DIR"));
    let recorded: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{dir}/{name}.native.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(recorded["build"], "v0.114.0");
    assert_eq!(
        recorded["dll_sha256"],
        "ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310"
    );
    let spec: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{dir}/v0114_hand_drill_pending_kill.spec.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        recorded["spec"], spec[name],
        "{name} was recorded from this spec"
    );
    recorded
}

/// The snapshot before the plays and the one after them.
fn root_and_last(name: &str) -> (Value, Value) {
    let recorded = recording(name);
    let runs = recorded["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 1, "{name} asks no choice");
    let trace = runs[0]["trace"].as_array().unwrap();
    (
        trace.first().unwrap()["snap"].clone(),
        trace.last().unwrap()["snap"].clone(),
    )
}

fn hand(snap: &Value) -> Value {
    snap["piles"]["Hand"].clone()
}

fn power_received(snap: &Value) -> i64 {
    snap["history"]["PowerReceivedEntry"].as_i64().unwrap_or(0)
}

/// `(id, hp, block, powers)` of every monster still in the combat state.
fn monsters(snap: &Value) -> Vec<(i64, i64, i64, Value)> {
    snap["mons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|monster| {
            (
                monster["id"].as_i64().unwrap(),
                monster["hp"].as_i64().unwrap(),
                monster["block"].as_i64().unwrap(),
                monster["powers"].clone(),
            )
        })
        .collect()
}

/// What the recordings show natively.
///
/// * A Strike that breaks the first Toadpole's 3 Block and kills it, with the
///   second Toadpole alive: the corpse takes Hand Drill's Vulnerable (one more
///   `PowerReceivedEntry` than without Hand Drill) and Vicious draws a Defend.
/// * Without Vicious, the same `PowerReceivedEntry` and no draw.
/// * Without Hand Drill, neither.
/// * The same kill as the last enemy ends the fight, and nothing is drawn:
///   `PowerCmd.Apply` returns on `IsEnding`.
/// * With Bound Phylactery's Osty, Die For You vetoes hitting every dead
///   creature, so the corpse cannot receive powers: no entry, no draw.
/// * A Toadpole that survives the break takes the Vulnerable, and Vicious
///   draws (the live path, #4498).
/// * Sleight of Flesh 5: the corpse takes the Vulnerable but no Sleight hit;
///   a surviving Toadpole takes both.
#[test]
fn native_hand_drill_vulnerable_lands_on_a_pending_kill() {
    let defend = json!(["DEFEND_IRONCLAD"]);
    let (root, last) = root_and_last("v0114_hand_drill_vicious_lethal_break");
    assert_eq!(
        monsters(&root),
        [(1, 3, 3, json!([])), (2, 21, 0, json!([]))]
    );
    assert_eq!(hand(&root), json!(["STRIKE_IRONCLAD"]));
    assert_eq!(monsters(&last), [(2, 21, 0, json!([]))]);
    assert_eq!(hand(&last), defend, "Vicious draws on the corpse");
    assert_eq!(power_received(&last), power_received(&root) + 1);
    assert_eq!(last["over"], false);

    let (root, last) = root_and_last("v0114_hand_drill_lethal_break_no_vicious");
    assert_eq!(monsters(&last), [(2, 21, 0, json!([]))]);
    assert_eq!(hand(&last), json!([]));
    assert_eq!(power_received(&last), power_received(&root) + 1);

    let (root, last) = root_and_last("v0114_lethal_break_no_hand_drill");
    assert_eq!(monsters(&last), [(2, 21, 0, json!([]))]);
    assert_eq!(hand(&last), json!([]));
    assert_eq!(power_received(&last), power_received(&root));

    let (_, last) = root_and_last("v0114_hand_drill_vicious_lethal_break_last_enemy");
    assert_eq!(last["over"], true);
    assert_eq!(monsters(&last), []);
    assert_eq!(hand(&last), json!([]), "IsEnding: no Vulnerable, no draw");

    let (root, last) = root_and_last("v0114_hand_drill_vicious_lethal_break_die_for_you");
    assert_eq!(
        monsters(&last),
        [
            (3, 1, 0, json!([["DieForYouPower", 1]])),
            (2, 21, 0, json!([]))
        ]
    );
    assert_eq!(hand(&last), json!([]), "Die For You vetoes the corpse");
    assert_eq!(power_received(&last), power_received(&root));

    let (_, last) = root_and_last("v0114_hand_drill_vicious_break_survives");
    assert_eq!(
        monsters(&last),
        [
            (1, 7, 0, json!([["VulnerablePower", 2]])),
            (2, 21, 0, json!([]))
        ]
    );
    assert_eq!(hand(&last), defend);

    let damage_received = |snap: &Value| snap["history"]["DamageReceivedEntry"].as_i64();
    let (root, last) = root_and_last("v0114_hand_drill_sleight_lethal_break");
    assert_eq!(monsters(&last), [(2, 21, 0, json!([]))]);
    assert_eq!(power_received(&last), power_received(&root) + 1);
    assert_eq!(
        damage_received(&last),
        Some(1),
        "no Sleight hit on the corpse"
    );
    let (_, last) = root_and_last("v0114_hand_drill_sleight_break_survives");
    assert_eq!(
        monsters(&last),
        [
            (1, 2, 0, json!([["VulnerablePower", 2]])),
            (2, 21, 0, json!([]))
        ]
    );
    assert_eq!(
        damage_received(&last),
        Some(2),
        "Sleight hits the live target"
    );
}

/// The Ironclad fixture at a recording's root: player 80 / 80 with Hand Drill
/// and the `AfterPowerAmountChanged` listener `listener` (wire key, amount),
/// the first Toadpole at `hp` with 3 Block, the second at `second_hp`,
/// `strikes` Strikes in hand and two Defends to draw.
fn root_doc(
    listener: Option<(&str, i64)>,
    hp: i64,
    second_hp: i64,
    strikes: usize,
) -> CanonicalStateV2 {
    let hand = vec!["STRIKE_IRONCLAD"; strikes];
    root_doc_with(
        listener,
        [(hp, 3), (second_hp, 0)],
        &hand,
        &["DEFEND_IRONCLAD", "DEFEND_IRONCLAD"],
    )
}

/// [`root_doc`] with each Toadpole's `(hp, block)`, the Hand (uids from 0)
/// and the Draw pile (top first, uids from 5).
fn root_doc_with(
    listener: Option<(&str, i64)>,
    [(hp, block), (second_hp, second_block)]: [(i64, i64); 2],
    hand: &[&str],
    draw: &[&str],
) -> CanonicalStateV2 {
    let mut doc: CanonicalStateV2 = serde_json::from_str(include_str!(
        "../fixtures/canonical_state_v2_ironclad_toadpoles.json"
    ))
    .unwrap();
    // A zero Block is the canonical default, so it is left out.
    let toadpole = |mut fields: Value, block: i64| {
        if block != 0 {
            fields["block"] = json!(block);
        }
        serde_json::from_value(fields).unwrap()
    };
    doc.monsters[0] = toadpole(
        json!({"kind": "TOADPOLE", "hp": hp, "max_hp": 24, "loop_pos": 2}),
        block,
    );
    doc.monsters[1] = toadpole(
        json!({
            "kind": "TOADPOLE", "hp": second_hp, "max_hp": 21, "loop_pos": 1,
            "slot": 1, "uid": 1,
        }),
        second_block,
    );
    let card = |id: &str, uid: usize| json!({"id": id, "uid": uid, "upgrade": 0});
    let hand: Vec<Value> = hand
        .iter()
        .enumerate()
        .map(|(uid, id)| card(id, uid))
        .collect();
    let draw: Vec<Value> = draw
        .iter()
        .enumerate()
        .map(|(index, id)| card(id, 5 + index))
        .collect();
    let piles = json!({
        "hand": hand,
        "draw": draw,
        "discard": [],
    });
    doc.piles = serde_json::from_value(piles).unwrap();
    doc.player.insert("hp".into(), json!(80));
    doc.player.insert(
        "relics_entering".into(),
        json!(["RELIC.BURNING_BLOOD", "RELIC.HAND_DRILL"]),
    );
    doc.player.insert("hand_drill".into(), json!(true));
    if let Some((power, amount)) = listener {
        doc.player.insert(power.into(), json!(amount));
        doc.player.insert(
            "after_power_amount_changed_power_order".into(),
            json!([power]),
        );
    }
    doc
}

/// Play `uid` at roster index `target` from an admitted root. Since #4498
/// admission no longer refuses Hand Drill beside Vicious, so every replay,
/// the Vicious ones included, starts from an admitted state.
fn play(doc: &CanonicalStateV2, uid: u32, target: impl Into<Option<u8>>) -> CanonicalStateV2 {
    let catalog = HotBoundary::catalog_from_canonical(doc).unwrap();
    let state = HotBoundary::from_canonical(doc, &catalog).unwrap();
    engine::admit(doc, &state, &catalog).expect("the root is admitted");
    let next = engine::apply_action_into(
        &state,
        &catalog,
        &Action::Play {
            uid,
            target: target.into(),
            selection: SelectionRef::NONE,
        },
        &mut Vec::new(),
    )
    .expect("the pending-kill Hand Drill is modeled");
    HotBoundary::try_to_canonical(&next, &catalog).unwrap()
}

fn engine_hand(doc: &CanonicalStateV2) -> Vec<String> {
    doc.piles["hand"]
        .iter()
        .map(|card| card.id.clone())
        .collect()
}

/// The engine replays the recordings: the lethal break with Vicious draws
/// the Defend; without Vicious, or as the last enemy, nothing is drawn. Sleight
/// of Flesh fires for the live break (10 -> 7 -> 2) and does nothing for the
/// corpse, whose `CreatureCmd.Damage` skips a dead target (`<Damage>d__13`
/// `0x448958` IL_017c-IL_0186): one `DamageReceivedEntry` natively.
#[test]
fn the_engine_matches_the_pending_kill_recordings() {
    const VICIOUS: Option<(&str, i64)> = Some(("vicious", 1));
    const SLEIGHT: Option<(&str, i64)> = Some(("sleight_of_flesh", 5));
    let (_, last) = root_and_last("v0114_hand_drill_vicious_lethal_break");
    let after = play(&root_doc(VICIOUS, 3, 21, 1), 0, 0);
    assert_eq!(json!(engine_hand(&after)), hand(&last));
    assert_eq!(after.monsters[1]["hp"], 21);
    assert!(after.monsters[0]["hp"].as_i64().unwrap() <= 0);

    let (_, last) = root_and_last("v0114_hand_drill_lethal_break_no_vicious");
    let after = play(&root_doc(None, 3, 21, 1), 0, 0);
    assert_eq!(json!(engine_hand(&after)), hand(&last));
    assert!(after.monsters[0]["hp"].as_i64().unwrap() <= 0);

    let (_, last) = root_and_last("v0114_hand_drill_vicious_lethal_break_last_enemy");
    let after = play(&play(&root_doc(VICIOUS, 3, 3, 2), 0, 1), 1, 0);
    assert_eq!(json!(engine_hand(&after)), hand(&last));
    assert_eq!(last["over"], true);

    for (name, hp) in [
        ("v0114_hand_drill_sleight_lethal_break", 3),
        ("v0114_hand_drill_sleight_break_survives", 10),
    ] {
        let (_, last) = root_and_last(name);
        let after = play(&root_doc(SLEIGHT, hp, 21, 1), 0, 0);
        assert_living_match(name, &after, &last);
    }
}

/// The living monsters' `(hp, block, Vulnerable)`, the player's HP and the
/// Hand, engine against native.
fn assert_living_match(name: &str, after: &CanonicalStateV2, last: &Value) {
    let living: Vec<(i64, i64, i64)> = after
        .monsters
        .iter()
        .filter(|monster| monster["hp"].as_i64().unwrap() > 0)
        .map(|monster| {
            (
                monster["hp"].as_i64().unwrap(),
                monster.get("block").and_then(Value::as_i64).unwrap_or(0),
                monster.get("vuln").and_then(Value::as_i64).unwrap_or(0),
            )
        })
        .collect();
    let native: Vec<(i64, i64, i64)> = monsters(last)
        .into_iter()
        .map(|(_, hp, block, powers)| {
            let vuln = powers
                .as_array()
                .unwrap()
                .iter()
                .find(|power| power[0] == "VulnerablePower")
                .map_or(0, |power| power[1].as_i64().unwrap());
            (hp, block, vuln)
        })
        .collect();
    assert_eq!(living, native, "{name}");
    assert_eq!(after.player["hp"], last["hp"], "{name}");
    assert_eq!(json!(engine_hand(after)), hand(last), "{name}");
}

/// #4498: a Block break the target survives, with Hand Drill and Vicious,
/// from admitted roots. Native draws inside `Hook.AfterBlockBroken`
/// (`<Damage>d__13` `0x448958` IL_09be), and so does the engine.
///
/// * One Strike: 10 -> 7, Vulnerable 2, one Defend drawn.
/// * Breakthrough breaks both Toadpoles' Block in one batch: each takes
///   Vulnerable 2 and each break draws one card.
/// * The same batch with the first Toadpole killed: its corpse's Vulnerable
///   and the survivor's both draw.
/// * Expose: LoseBlock's break gives Hand Drill's Vulnerable 2 and a draw,
///   then Expose's own Vulnerable 2 and a second draw (Vulnerable 4).
/// * The Vicious card played first, then the live break: one draw.
#[test]
fn the_engine_matches_the_live_break_recordings() {
    const VICIOUS: Option<(&str, i64)> = Some(("vicious", 1));
    const DRAW: [&str; 3] = ["DEFEND_IRONCLAD", "DEFEND_IRONCLAD", "STRIKE_IRONCLAD"];

    let name = "v0114_hand_drill_vicious_break_survives";
    let (_, last) = root_and_last(name);
    let after = play(&root_doc(VICIOUS, 10, 21, 1), 0, 0);
    assert_living_match(name, &after, &last);
    assert_eq!(json!(engine_hand(&after)), json!(["DEFEND_IRONCLAD"]));

    for (name, hp) in [
        ("v0114_hand_drill_vicious_aoe_two_live_breaks", 24),
        ("v0114_hand_drill_vicious_aoe_lethal_and_live_break", 3),
    ] {
        let (root, last) = root_and_last(name);
        assert_eq!(monsters(&root)[0].1, hp);
        let doc = root_doc_with(VICIOUS, [(hp, 3), (21, 3)], &["BREAKTHROUGH"], &DRAW);
        let after = play(&doc, 0, None);
        assert_living_match(name, &after, &last);
        assert_eq!(engine_hand(&after).len(), 2, "{name}: two draws");
    }

    let name = "v0114_hand_drill_vicious_expose";
    let (_, last) = root_and_last(name);
    let doc = root_doc_with(VICIOUS, [(24, 3), (21, 0)], &["EXPOSE"], &DRAW);
    let after = play(&doc, 0, 0);
    assert_living_match(name, &after, &last);
    assert_eq!(after.monsters[0]["vuln"], 4);

    let name = "v0114_hand_drill_vicious_card_then_live_break";
    let (_, last) = root_and_last(name);
    let doc = root_doc_with(
        None,
        [(10, 3), (21, 0)],
        &["VICIOUS", "STRIKE_IRONCLAD"],
        &["DEFEND_IRONCLAD", "DEFEND_IRONCLAD"],
    );
    let after = play(&play(&doc, 0, None), 1, 0);
    assert_living_match(name, &after, &last);
}

/// #4498, where the draw lands: Hellraiser 1 beside Vicious 1, Breakthrough
/// on both Toadpoles at 3 Block, the first at 3 HP, a Strike on top of the
/// Draw pile. The first result's break (the pending kill) draws the Strike,
/// and Hellraiser autoplays it at the survivor before the survivor's own
/// result dispatches, so it hits for 6, not the Vulnerable 9: 21 -> 15 -> 9.
/// A draw after the whole Damage would leave 6. The survivor's own break
/// then draws a Defend. Native records the Strike as discarded before
/// Breakthrough.
#[test]
fn the_engine_matches_the_hellraiser_draw_inside_the_batch() {
    let name = "v0114_hand_drill_vicious_hellraiser_mid_batch";
    let (_, last) = root_and_last(name);
    assert_eq!(
        monsters(&last),
        [(2, 9, 0, json!([["VulnerablePower", 2]]))]
    );
    assert_eq!(
        last["piles"]["DiscardPile"],
        json!(["STRIKE_IRONCLAD", "BREAKTHROUGH"])
    );
    let mut doc = root_doc_with(
        Some(("vicious", 1)),
        [(3, 3), (21, 3)],
        &["BREAKTHROUGH"],
        &["STRIKE_IRONCLAD", "DEFEND_IRONCLAD", "DEFEND_IRONCLAD"],
    );
    doc.player.insert("hellraiser".into(), json!(1));
    doc.player.insert(
        "after_side_turn_end_power_order".into(),
        json!([["hellraiser", 0]]),
    );
    doc.player
        .insert("next_after_side_turn_end_power_uid".into(), json!(1));
    let after = play(&doc, 0, None);
    assert_living_match(name, &after, &last);
    let discard: Vec<&str> = after.piles["discard"]
        .iter()
        .map(|card| card.id.as_str())
        .collect();
    assert_eq!(json!(discard), last["piles"]["DiscardPile"]);
}

/// #4508: Hand Drill beside Vicious and Sleight of Flesh admits. #4498 kept
/// this root refused at admission, because the card debuff seam handed
/// Sleight's hit no catalog and a Leg Sweep whose Weak let Sleight break the
/// Toadpole's Block refused the play ("Vicious Vulnerable producer catalog").
/// The seam now carries the card's catalog, so the play runs: Weak 2, the
/// break (24 -> 22), Hand Drill's Vulnerable 2, one Defend drawn and a second
/// Sleight hit (22 -> 17). `tests/v0114_sleight_catalog_witnesses.rs` replays
/// it against its native recording.
#[test]
fn hand_drill_vicious_with_sleight_of_flesh_is_admitted() {
    let mut doc = root_doc_with(
        Some(("vicious", 1)),
        [(24, 3), (21, 0)],
        &["LEG_SWEEP"],
        &["DEFEND_IRONCLAD", "DEFEND_IRONCLAD"],
    );
    doc.player.insert("sleight_of_flesh".into(), json!(5));
    doc.player.insert(
        "after_power_amount_changed_power_order".into(),
        json!(["vicious", "sleight_of_flesh"]),
    );
    let after = play(&doc, 0, 0);
    assert_eq!(after.monsters[0]["hp"], 17);
    assert_eq!(after.monsters[0]["vuln"], 2);
    assert_eq!(json!(engine_hand(&after)), json!(["DEFEND_IRONCLAD"]));
}

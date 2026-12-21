//! Sleight of Flesh's hit under Hand Drill + Vicious (#4508), read back from
//! native recordings and replayed through the engine.
//!
//! `tests/native/v0114_sleight_catalog/*.native.json` were recorded on the
//! archived v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless
//! harness and `tests/native/probe.py`; the README beside them says how.
//!
//! In each, a card's debuff fires Sleight of Flesh 5, whose hit breaks a
//! Toadpole's Block. Hand Drill's Vulnerable then lands inside that hit's
//! `Hook.AfterBlockBroken`, Vicious 1 draws, and Sleight fires again on the
//! Vulnerable. Before #4508 each of these debuff seams handed Sleight's hit no
//! catalog, so the play refused ("Vicious Vulnerable producer catalog") and
//! admission refused the root ("Hand Drill block break with Vicious under
//! Sleight of Flesh").
use serde_json::{Value, json};
use sts_sim::{
    boundary::HotBoundary,
    canonical::CanonicalStateV2,
    engine::{self, Action, SelectionRef},
};

const DIR: &str = "tests/native/v0114_sleight_catalog";
const DRAW: [&str; 3] = ["DEFEND_IRONCLAD", "DEFEND_IRONCLAD", "STRIKE_IRONCLAD"];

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
        &std::fs::read_to_string(format!("{dir}/v0114_sleight_catalog.spec.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        recorded["spec"], spec[name],
        "{name} was recorded from this spec"
    );
    recorded
}

/// The snapshot after the play. Each scenario asks no choice.
fn last(name: &str) -> Value {
    let recorded = recording(name);
    let runs = recorded["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 1, "{name} asks no choice");
    runs[0]["trace"].as_array().unwrap().last().unwrap()["snap"].clone()
}

/// The native amount of `power` on a recorded monster, 0 when absent.
fn native_power(monster: &Value, power: &str) -> i64 {
    monster["powers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row[0] == power)
        .map_or(0, |row| row[1].as_i64().unwrap())
}

/// The Ironclad fixture at a recording's root: player 80 / 80 with Hand
/// Drill, Vicious 1 and Sleight of Flesh 5 in `order`, each Toadpole's
/// `(hp, block)`, `hand` (uids from 0) and the Draw pile (uids from 5).
fn root_doc(
    order: [&str; 2],
    [(hp, block), (second_hp, second_block)]: [(i64, i64); 2],
    hand: &[&str],
) -> CanonicalStateV2 {
    let mut doc: CanonicalStateV2 = serde_json::from_str(include_str!(
        "../fixtures/canonical_state_v2_ironclad_toadpoles.json"
    ))
    .unwrap();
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
    let piles = json!({
        "hand": hand.iter().enumerate().map(|(uid, id)| card(id, uid)).collect::<Vec<_>>(),
        "draw": DRAW.iter().enumerate().map(|(index, id)| card(id, 5 + index)).collect::<Vec<_>>(),
        "discard": [],
    });
    doc.piles = serde_json::from_value(piles).unwrap();
    doc.player.insert("hp".into(), json!(80));
    doc.player.insert(
        "relics_entering".into(),
        json!(["RELIC.BURNING_BLOOD", "RELIC.HAND_DRILL"]),
    );
    doc.player.insert("hand_drill".into(), json!(true));
    doc.player.insert("vicious".into(), json!(1));
    doc.player.insert("sleight_of_flesh".into(), json!(5));
    doc.player.insert(
        "after_power_amount_changed_power_order".into(),
        json!(order),
    );
    doc
}

/// Play the first card in hand at `target` from an admitted root.
fn play(doc: &CanonicalStateV2, target: Option<u8>) -> CanonicalStateV2 {
    let catalog = HotBoundary::catalog_from_canonical(doc).unwrap();
    let state = HotBoundary::from_canonical(doc, &catalog).unwrap();
    engine::admit(doc, &state, &catalog).expect("the root is admitted (#4508)");
    let next = engine::apply_action_into(
        &state,
        &catalog,
        &Action::Play {
            uid: 0,
            target,
            selection: SelectionRef::NONE,
        },
        &mut Vec::new(),
    )
    .expect("the Sleight hit runs with the command's catalog");
    HotBoundary::try_to_canonical(&next, &catalog).unwrap()
}

fn pile(doc: &CanonicalStateV2, name: &str) -> Value {
    json!(
        doc.piles
            .get(name)
            .map(|cards| cards.iter().map(|card| card.id.clone()).collect::<Vec<_>>())
            .unwrap_or_default()
    )
}

/// Every living monster's HP, Block, Vulnerable, Weak, Strength and
/// Knockdown, the player's HP, Block and Energy, and the Hand and Draw pile,
/// engine against native.
fn assert_matches(name: &str, after: &CanonicalStateV2) {
    let last = last(name);
    // Knockdown is a list of `[amount, applier]` instances on the wire;
    // native shows their total.
    let int = |monster: &std::collections::BTreeMap<String, Value>, key: &str| match monster
        .get(key)
    {
        Some(Value::Array(instances)) => instances.iter().map(|row| row[0].as_i64().unwrap()).sum(),
        other => other.and_then(Value::as_i64).unwrap_or(0),
    };
    let engine: Vec<[i64; 6]> = after
        .monsters
        .iter()
        .filter(|monster| int(monster, "hp") > 0)
        .map(|monster| {
            [
                int(monster, "hp"),
                int(monster, "block"),
                int(monster, "vuln"),
                int(monster, "weak"),
                int(monster, "strength"),
                int(monster, "knockdown"),
            ]
        })
        .collect();
    let native: Vec<[i64; 6]> = last["mons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|monster| {
            [
                monster["hp"].as_i64().unwrap(),
                monster["block"].as_i64().unwrap(),
                native_power(monster, "VulnerablePower"),
                native_power(monster, "WeakPower"),
                native_power(monster, "StrengthPower"),
                native_power(monster, "KnockdownPower"),
            ]
        })
        .collect();
    assert_eq!(engine, native, "{name}: monsters");
    assert_eq!(after.player["hp"], last["hp"], "{name}: player HP");
    assert_eq!(
        after.player.get("block").cloned().unwrap_or(json!(0)),
        last["block"],
        "{name}: player Block"
    );
    assert_eq!(pile(after, "hand"), last["piles"]["Hand"], "{name}: Hand");
    assert_eq!(
        pile(after, "draw"),
        last["piles"]["DrawPile"],
        "{name}: Draw"
    );
}

const VICIOUS_FIRST: [&str; 2] = ["vicious", "sleight_of_flesh"];

/// The card debuff seam (`apply_card_monster_debuff`): Leg Sweep's Weak 2
/// fires Sleight, whose 5 breaks the 3 Block (24 -> 22). Hand Drill's
/// Vulnerable 2 draws a Defend and fires Sleight again (22 -> 17: Sleight's
/// hit is unpowered, so Vulnerable does not scale it). The listener order
/// does not change the result; both orders are recorded.
#[test]
fn leg_sweep_weak_sleight_break_draws_with_the_cards_catalog() {
    for (name, order) in [
        ("v0114_sleight_break_leg_sweep", VICIOUS_FIRST),
        (
            "v0114_sleight_break_leg_sweep_sleight_first",
            ["sleight_of_flesh", "vicious"],
        ),
    ] {
        let after = play(
            &root_doc(order, [(24, 3), (21, 0)], &["LEG_SWEEP"]),
            Some(0),
        );
        assert_matches(name, &after);
    }
}

/// The resumable card Vulnerable step: Tremble's Vulnerable 3 runs the
/// `AfterPowerAmountChanged` frame. Vicious draws, Sleight's hit breaks the
/// Block, and Hand Drill's Vulnerable 2 runs its own walk synchronously
/// inside that hit (a second draw and a second Sleight hit): 24 -> 22 -> 17,
/// Vulnerable 5, two Defends. This path always had the catalog; #4498 kept it
/// refused at admission.
#[test]
fn tremble_vulnerable_frame_nests_hand_drills_walk_inside_the_sleight_hit() {
    let after = play(
        &root_doc(VICIOUS_FIRST, [(24, 3), (21, 0)], &["TREMBLE"]),
        Some(0),
    );
    assert_matches("v0114_sleight_break_tremble", &after);
}

/// The card Strength seam (`apply_card_monster_strength_delta`): Malaise X=2
/// gives Strength -2, whose Sleight hit breaks the Block (24 -> 22 -> 17 with
/// Hand Drill's draw), then Weak 2 through the card debuff seam fires Sleight
/// a third time (17 -> 12).
#[test]
fn malaise_strength_sleight_break_draws_with_the_cards_catalog() {
    let mut doc = root_doc(VICIOUS_FIRST, [(24, 3), (21, 0)], &["MALAISE"]);
    doc.player.insert("energy".into(), json!(2));
    let after = play(&doc, Some(0));
    assert_matches("v0114_sleight_break_malaise", &after);
}

/// The card temporary-Strength seam (`apply_temp_strength_enemy`): Piercing
/// Wail's nested Strength -6 on each Toadpole fires Sleight, which breaks
/// each one's 3 Block, so each break draws once (24 -> 17, 21 -> 14).
#[test]
fn piercing_wail_temp_strength_sleight_breaks_draw_with_the_cards_catalog() {
    let after = play(
        &root_doc(VICIOUS_FIRST, [(24, 3), (21, 3)], &["PIERCING_WAIL"]),
        None,
    );
    assert_matches("v0114_sleight_break_piercing_wail", &after);
}

/// Knockdown (`apply_card_knockdown`): its 10 leaves 2 of the 12 Block, then
/// Knockdown 2 fires Sleight, which breaks the rest (24 -> 21), and Hand
/// Drill's Vulnerable draws and fires Sleight again (21 -> 16).
#[test]
fn knockdown_sleight_break_draws_with_the_cards_catalog() {
    let after = play(
        &root_doc(VICIOUS_FIRST, [(24, 12), (21, 0)], &["KNOCKDOWN"]),
        Some(0),
    );
    assert_matches("v0114_sleight_break_knockdown", &after);
}

/// The potion temporary-Strength seam (`apply_potion_temporary_strength`):
/// Shackling Potion (AllEnemies, no target) gives each Toadpole Strength -7.
/// Each Strength change fires Sleight, whose 5 breaks that Toadpole's 3
/// Block, so Hand Drill's Vulnerable 2 draws a Defend and fires Sleight again:
/// 24 -> 22 -> 17 and 21 -> 19 -> 14, two Defends. Recorded once the probe's
/// `use` step stopped crashing the headless harness (#4510).
#[test]
fn shackling_potion_temp_strength_sleight_breaks_draw_with_the_commands_catalog() {
    let mut doc = root_doc(VICIOUS_FIRST, [(24, 3), (21, 3)], &[]);
    doc.player
        .insert("potions".into(), json!(["SHACKLING_POTION"]));
    doc.player
        .insert("potion_slots".into(), json!(["SHACKLING_POTION"]));
    // The belt's provenance, as `potion_draw_seeker.rs` gives it. Shackling
    // Potion generates nothing, so the pool is not read.
    doc.player
        .insert("fully_unlocked_potion_pool".into(), json!(true));
    let catalog = HotBoundary::catalog_from_canonical(&doc).unwrap();
    let state = HotBoundary::from_canonical(&doc, &catalog).unwrap();
    engine::admit(&doc, &state, &catalog).expect("the root is admitted (#4508)");
    let next = engine::apply_action_into(
        &state,
        &catalog,
        &Action::UsePotion {
            slot: 0,
            target: None,
        },
        &mut Vec::new(),
    )
    .expect("the Sleight hits run with the potion command's catalog");
    let after = HotBoundary::try_to_canonical(&next, &catalog).unwrap();
    assert_matches("v0114_sleight_break_shackling_potion", &after);
}

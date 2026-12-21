//! The v0.114.0 deferred death strip of a monster that dies inside its own
//! move (#4473), read back from native recordings and replayed through the
//! engine.
//!
//! `tests/native/v0114_deferred_strip/*.native.json` were recorded on the
//! v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless harness and
//! `tests/native/probe.py`; the README beside them says how. The engine side
//! of the window is `damage::deferred_crab_rage_corpse`.
use serde_json::{Value, json};
use sts_sim::{
    boundary::HotBoundary,
    canonical::CanonicalStateV2,
    engine::{self, Action, SelectionRef},
};

fn recording(name: &str) -> Value {
    let path = format!(
        "{}/tests/native/v0114_deferred_strip/{name}.native.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(recorded["build"], "v0.114.0");
    assert_eq!(
        recorded["dll_sha256"],
        "ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310"
    );
    recorded
}

/// The snapshot after the scenario's last step, and its root.
fn root_and_last(recorded: &Value) -> (Value, Value) {
    let trace = recorded["runs"][0]["trace"].as_array().unwrap();
    (
        trace.first().unwrap()["snap"].clone(),
        trace.last().unwrap()["snap"].clone(),
    )
}

/// One creature as `(name, hp, block, strength, crab_rage)`.
type Crab = (String, i64, i64, i64, bool);

fn power(creature: &Value, name: &str) -> i64 {
    creature["powers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry[0] == name)
        .map_or(0, |entry| entry[1].as_i64().unwrap())
}

/// The monsters still in `CombatState.Creatures`, in order.
fn native_crabs(snap: &Value) -> Vec<Crab> {
    snap["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|creature| creature["name"] != "PLAYER")
        .map(|creature| {
            (
                creature["name"].as_str().unwrap().to_owned(),
                creature["hp"].as_i64().unwrap(),
                creature["block"].as_i64().unwrap(),
                power(creature, "StrengthPower"),
                power(creature, "CrabRagePower") > 0,
            )
        })
        .collect()
}

/// The engine's living monsters, in roster order: a corpse is out of
/// `CombatState.Creatures` natively once its move has ended.
fn engine_crabs(doc: &CanonicalStateV2) -> Vec<Crab> {
    let int = |monster: &std::collections::BTreeMap<String, Value>, key: &str| {
        monster.get(key).and_then(Value::as_i64).unwrap_or(0)
    };
    doc.monsters
        .iter()
        .filter(|monster| int(monster, "hp") > 0)
        .map(|monster| {
            (
                monster["kind"].as_str().unwrap().to_owned(),
                int(monster, "hp"),
                int(monster, "block"),
                int(monster, "strength"),
                monster.get("crab_rage") == Some(&json!(true)),
            )
        })
        .collect()
}

/// The validated Crusher/Rocket pair (219 / 209 at A8) on the Ironclad fixture,
/// at the native root: player 80 / 80 with Thorns 9, facing 0, both arms on
/// their first move.
fn kaiser_root(crusher_hp: i64, rocket_hp: i64) -> CanonicalStateV2 {
    let mut doc: CanonicalStateV2 = serde_json::from_str(include_str!(
        "../fixtures/canonical_state_v2_ironclad_toadpoles.json"
    ))
    .unwrap();
    doc.monsters[0] = serde_json::from_value(json!({
        "kind": "CRUSHER", "hp": crusher_hp, "max_hp": 219, "crab_rage": true,
    }))
    .unwrap();
    doc.monsters[1] = serde_json::from_value(json!({
        "kind": "ROCKET", "hp": rocket_hp, "max_hp": 209, "crab_rage": true,
        "slot": 1, "uid": 1,
    }))
    .unwrap();
    doc.player.insert("kaiser_facing".into(), json!(0));
    doc.player.insert("thorns".into(), json!(9));
    doc.player.insert("hp".into(), json!(80));
    // The recordings' ascension; the wire default is 10.
    doc.player.insert("ascension".into(), json!(8));
    doc
}

fn end_turn(doc: &CanonicalStateV2) -> CanonicalStateV2 {
    let catalog = HotBoundary::catalog_from_canonical(doc).unwrap();
    let state = HotBoundary::from_canonical(doc, &catalog).unwrap();
    engine::admit(doc, &state, &catalog).unwrap();
    let next = engine::apply_action_into(&state, &catalog, &Action::EndTurn, &mut Vec::new())
        .expect("the enemy turn is modeled");
    HotBoundary::try_to_canonical(&next, &catalog).unwrap()
}

/// Each recording's root matches the engine root it is replayed from, and
/// the enemy turn ends with the same player HP and the same living arms
/// (HP, Block, Strength, Crab Rage).
fn replays(name: &str, crusher_hp: i64, rocket_hp: i64) -> Vec<Crab> {
    let (root, last) = root_and_last(&recording(name));
    let doc = kaiser_root(crusher_hp, rocket_hp);
    assert_eq!(root["hp"], 80, "{name}");
    assert_eq!(power(&root, "ThornsPower"), 9, "{name}");
    assert_eq!(
        native_crabs(&root),
        engine_crabs(&doc),
        "{name}: the native root"
    );
    assert_eq!(last["over"], false, "{name}");
    let next = end_turn(&doc);
    assert_eq!(
        next.player["hp"].as_i64(),
        last["hp"].as_i64(),
        "{name}: player HP"
    );
    assert_eq!(native_crabs(&last), engine_crabs(&next), "{name}");
    native_crabs(&last)
}

/// The Crusher at 4 HP dies to Thorns 9 inside its first attack. Its own Crab
/// Rage, still a listener for the rest of the move, ignores its own death
/// (`CrabRagePower/<AfterDeath>d__8` `0x37c8e8` IL_002c-IL_003a); the
/// Rocket's rages (Strength 6, Block 99) and then attacks into Thorns 9 for
/// Block 90. The dead dealer's hit lands nothing.
#[test]
fn a_crusher_killed_inside_its_own_move_rages_the_rocket() {
    let crabs = replays("v0114_kaiser_crusher_thorns_mid_move", 4, 209);
    assert_eq!(crabs, [("ROCKET".to_owned(), 209, 90, 6, false)]);
}

/// The Rocket at 4 HP dies to Thorns 9 inside its own move, after the
/// Crusher's. The Crusher rages: Strength 6, Block 99.
#[test]
fn a_rocket_killed_inside_its_own_move_rages_the_crusher() {
    let crabs = replays("v0114_kaiser_rocket_thorns_mid_move", 219, 4);
    assert_eq!(crabs, [("CRUSHER".to_owned(), 210, 99, 6, false)]);
}

/// #4485: Thunderclap kills both arms at 4 HP in one batch. The first death's
/// `Hook.AfterDeath` reaches the second arm's Crab Rage while that corpse is
/// still in the combat state, and `CanReceivePowers` (`0x134fb1`) has no
/// `IsDead` test. No primary enemy is alive, so `CombatManager.IsEnding`
/// holds and `PowerCmd/<Apply>d__1`1` (`0x44f0e0`) returns at
/// IL_0020-IL_0034: the rage only removes itself
/// (`monsters::crab_rage_after_death`). Natively the fight ends with the
/// player alone; the engine ends it too, with neither corpse raged.
#[test]
fn a_thunderclap_killing_both_arms_ends_the_fight_with_no_corpse_rage() {
    let (root, last) = root_and_last(&recording("v0114_kaiser_thunderclap_kills_both_arms"));
    let mut doc = kaiser_root(4, 4);
    doc.player.remove("thorns");
    doc.piles.get_mut("hand").unwrap()[0].id = "THUNDERCLAP".into();
    assert_eq!(power(&root, "ThornsPower"), 0);
    assert_eq!(native_crabs(&root), engine_crabs(&doc), "the native root");
    assert_eq!(last["over"], true);
    assert_eq!(native_crabs(&last), []);

    let catalog = HotBoundary::catalog_from_canonical(&doc).unwrap();
    let state = HotBoundary::from_canonical(&doc, &catalog).unwrap();
    engine::admit(&doc, &state, &catalog).unwrap();
    let uid = u32::try_from(doc.piles["hand"][0].uid.unwrap()).unwrap();
    let next = engine::apply_action_into(
        &state,
        &catalog,
        &Action::Play {
            uid,
            target: None,
            selection: SelectionRef::NONE,
        },
        &mut Vec::new(),
    )
    .expect("the same-batch corpse rage is modeled");
    assert!(next.history.over, "the fight ends");
    let wire = HotBoundary::try_to_canonical(&next, &catalog).unwrap();
    assert_eq!(wire.player["hp"].as_i64(), last["hp"].as_i64());
    for monster in &wire.monsters {
        let int = |key: &str| monster.get(key).and_then(Value::as_i64).unwrap_or(0);
        assert!(int("hp") <= 0);
        assert_eq!(int("block"), 0);
        assert_eq!(int("strength"), 0);
        assert_ne!(monster.get("crab_rage"), Some(&json!(true)));
    }
}

/// The control: both arms attack into Thorns 9 and live; nothing rages.
#[test]
fn the_control_turn_rages_nobody() {
    let crabs = replays("v0114_kaiser_thorns_control", 219, 209);
    assert_eq!(
        crabs,
        [
            ("CRUSHER".to_owned(), 210, 0, 0, true),
            ("ROCKET".to_owned(), 200, 0, 0, true),
        ]
    );
}

//! The native facts `engine::damage::player_timber` cites, read back from
//! their recordings.
//!
//! `tests/native/v0114_timber/*.native.json` were recorded on the installed
//! v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless harness;
//! the README beside them says how. The engine side of every fact here is
//! `damage::tests::timber_matches_the_live_engine`.
use serde_json::Value;

fn recording(name: &str) -> Value {
    let path = format!(
        "{}/tests/native/v0114_timber/{name}.native.json",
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

/// `(id, hp)` of every creature still in combat.
fn creatures(snap: &Value) -> Vec<(i64, i64)> {
    snap["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|creature| {
            (
                creature["id"].as_i64().unwrap(),
                creature["hp"].as_i64().unwrap(),
            )
        })
        .collect()
}

fn damage_entries(snap: &Value) -> i64 {
    snap["history"]["DamageReceivedEntry"].as_i64().unwrap_or(0)
}

/// Unkilled: one 20 on the target and nothing else.
#[test]
fn timber_without_a_kill_deals_one_hit() {
    let (root, last) = root_and_last(&recording("v0114_timber_no_kill"));
    assert_eq!(creatures(&root), [(0, 80), (1, 23), (2, 24)]);
    assert_eq!(creatures(&last), [(0, 80), (1, 3), (2, 24)]);
    assert_eq!(damage_entries(&last), 1);
}

/// A kill earns ONE OnKillDamage hit on the other Toadpole, folded like the
/// first: Weak 30 -> 22; Strength 1 23; Vigor 1 23, the Vigor consumed once
/// after both hits (one AttackContext, `0x41a0bc` IL_00f5-IL_0395).
#[test]
fn timber_kill_wave_is_one_folded_hit_in_the_same_context() {
    for (name, survivor, powers) in [
        (
            "v0114_timber_kill_weak",
            2,
            serde_json::json!([["WeakPower", 2]]),
        ),
        (
            "v0114_timber_kill_weak_strength",
            1,
            serde_json::json!([["StrengthPower", 1], ["WeakPower", 2]]),
        ),
        (
            "v0114_timber_kill_weak_vigor",
            1,
            serde_json::json!([["WeakPower", 2]]),
        ),
    ] {
        let (root, last) = root_and_last(&recording(name));
        assert_eq!(creatures(&root), [(0, 80), (1, 5), (2, 24)], "{name}");
        assert_eq!(creatures(&last), [(0, 80), (2, survivor)], "{name}");
        assert_eq!(last["powers"], powers, "{name}");
        assert_eq!(damage_entries(&last), 2, "{name}");
        assert_eq!(last["over"], false, "{name}");
    }
}

/// The wave is powered (props 8): the survivor's Thorns 2 retaliates as the
/// target's Thorns 3 did, 80 -> 75.
#[test]
fn timber_kill_wave_draws_thorns() {
    let (_, last) = root_and_last(&recording("v0114_timber_kill_weak_thorns"));
    assert_eq!(creatures(&last), [(0, 75), (2, 2)]);
    assert_eq!(damage_entries(&last), 4);
}

/// A wave that kills the last enemy ends the combat.
#[test]
fn timber_kill_wave_can_end_the_combat() {
    let (_, last) = root_and_last(&recording("v0114_timber_kill_both"));
    assert_eq!(creatures(&last), [(0, 80)]);
    assert_eq!(last["over"], true);
}

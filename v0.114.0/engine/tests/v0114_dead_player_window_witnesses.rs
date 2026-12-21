//! Powers on a dead player before `LoseCombat` (#4494), read back from their
//! recordings.
//!
//! `tests/native/v0114_dead_player_window/*.native.json` were recorded on the
//! archived v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless
//! harness and `tests/native/probe.py`. The README beside them says how. The
//! engine side is
//! `damage::red_skull_tests::red_skull_strength_lands_on_the_zero_hp_player_and_a_revive_keeps_it`,
//! and the IL record is on `damage::resolve_player_lethal_with_catalog`.
use serde_json::Value;

fn recording(name: &str) -> Value {
    let path = format!(
        "{}/tests/native/v0114_dead_player_window/{name}.native.json",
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

/// `(hp, powers, over, PowerReceivedEntry count)` at the root and after the
/// enemy turn.
fn root_and_last(name: &str) -> [(i64, Value, bool, i64); 2] {
    let recorded = recording(name);
    let trace = recorded["runs"][0]["trace"].as_array().unwrap();
    let read = |entry: &Value| {
        let snap = &entry["snap"];
        (
            snap["hp"].as_i64().unwrap(),
            snap["powers"].clone(),
            snap["over"].as_bool().unwrap(),
            snap["history"]["PowerReceivedEntry"].as_i64().unwrap(),
        )
    };
    [read(trace.first().unwrap()), read(trace.last().unwrap())]
}

/// Red Skull's 3 Strength lands on the player at 0 HP, before its `Kill`,
/// and a revive keeps it. Red Skull latches `StrengthApplied` whether or not
/// its Apply lands (`0x372a68` IL_0196-IL_0198), and both revives leave the
/// player at or below half HP. So the Strength can only be the 0 HP Apply.
#[test]
fn red_skull_strength_lands_at_zero_hp_and_a_revive_keeps_it() {
    for (name, hp) in [
        ("v0114_red_skull_lizard_tail_lethal", 40),
        ("v0114_red_skull_fairy_lethal", 24),
    ] {
        let [root, last] = root_and_last(name);
        assert_eq!(root, (45, serde_json::json!([]), false, 2), "{name}");
        assert_eq!(
            last,
            (hp, serde_json::json!([["StrengthPower", 3]]), false, 4),
            "{name}"
        );
    }
}

/// The control: the same lethal hit and Lizard Tail without Red Skull. No
/// power, and one `PowerReceivedEntry` fewer (Toadpole 1's own Thorns).
#[test]
fn without_red_skull_the_revived_player_has_no_power() {
    let [root, last] = root_and_last("v0114_lizard_tail_lethal_no_red_skull");
    assert_eq!(root, (45, serde_json::json!([]), false, 2));
    assert_eq!(last, (40, serde_json::json!([]), false, 3));
}

/// Without a reviver the Strength still lands at 0 HP (the same extra
/// `PowerReceivedEntry`), and the death strip removes it: the corpse of a
/// lost fight has no powers.
#[test]
fn without_a_reviver_the_strength_lands_and_the_strip_removes_it() {
    let [root, last] = root_and_last("v0114_red_skull_lethal_no_revive");
    assert_eq!(root, (45, serde_json::json!([]), false, 2));
    assert_eq!(last, (0, serde_json::json!([]), true, 4));
}

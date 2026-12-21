//! The native facts `engine::damage::PlayerAttackCommand`'s Osty section cites
//! (#4488), read back from their recordings.
//!
//! `tests/native/v0114_osty_window/*.native.json` were recorded on the
//! installed v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless
//! harness and `tests/native/probe.py`. The README beside them says how. The
//! engine side of the representable facts is
//! `steps::necrobinder_osty::tests::osty_dying_in_its_own_attack_command_matches_the_live_engine`.
use serde_json::{Value, json};

fn recording(name: &str) -> Value {
    let dir = format!(
        "{}/tests/native/v0114_osty_window",
        env!("CARGO_MANIFEST_DIR")
    );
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
        &std::fs::read_to_string(format!("{dir}/v0114_osty_window.spec.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        recorded["spec"], spec[name],
        "{name} was recorded from this spec"
    );
    recorded
}

/// The snapshot before the play and the one after it.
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

/// `(id, hp, dead, powers)` of every creature, in `CombatState.Creatures`
/// order: the player (0), Osty (3), then the Toadpoles (1, 2).
fn creatures(snap: &Value) -> Vec<(i64, i64, bool, Value)> {
    snap["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|creature| {
            (
                creature["id"].as_i64().unwrap(),
                creature["hp"].as_i64().unwrap(),
                creature["dead"].as_bool().unwrap(),
                creature["powers"].clone(),
            )
        })
        .collect()
}

fn die_for_you() -> Value {
    json!([["DieForYouPower", 1]])
}

/// High Five and Poke: Osty dies to the first Toadpole's Thorns inside its
/// own `AttackCommand`. The killing batch still lands in full, the corpse
/// keeps Die For You, and the player is untouched.
#[test]
fn osty_killed_in_its_own_attack_keeps_the_batch_and_its_die_for_you() {
    let thorned = json!([["ThornsPower", 2]]);
    for (name, thorns) in [
        ("v0114_osty_window_high_five", true),
        ("v0114_osty_window_high_five_no_thorns", false),
    ] {
        let (root, last) = root_and_last(name);
        assert_eq!(
            creatures(&root),
            [
                (0, 80, false, json!([])),
                (3, 1, false, die_for_you()),
                (
                    1,
                    20,
                    false,
                    if thorns { thorned.clone() } else { json!([]) }
                ),
                (2, 20, false, json!([])),
            ],
            "{name}"
        );
        let vulnerable_first = if thorns {
            json!([["ThornsPower", 2], ["VulnerablePower", 2]])
        } else {
            json!([["VulnerablePower", 2]])
        };
        assert_eq!(
            creatures(&last),
            [
                (0, 80, false, json!([])),
                (3, i64::from(!thorns), thorns, die_for_you()),
                (1, 9, false, vulnerable_first),
                (2, 9, false, json!([["VulnerablePower", 2]])),
            ],
            "{name}"
        );
        assert_eq!((&last["block"], &last["over"]), (&json!(0), &json!(false)));
    }
    let (_, last) = root_and_last("v0114_osty_window_poke");
    assert_eq!(
        creatures(&last),
        [
            (0, 80, false, json!([])),
            (3, 0, true, die_for_you()),
            (1, 14, false, thorned),
            (2, 20, false, json!([])),
        ]
    );
    assert_eq!((&last["block"], &last["over"]), (&json!(0), &json!(false)));
}

/// The deferral itself, with a Strength the harness puts on Osty (this crate
/// cannot hold it). The second Toadpole is reached after the first one's
/// Thorns killed Osty, and it still takes Osty's 11 + 3, exactly as when Osty
/// lives. The strip runs at the command's end: the corpse keeps Die For You
/// alone.
#[test]
fn osty_killed_in_its_own_attack_keeps_its_powers_to_the_commands_end() {
    for (name, thorns) in [
        ("v0114_osty_window_high_five_strength", true),
        ("v0114_osty_window_high_five_strength_no_thorns", false),
    ] {
        let (root, last) = root_and_last(name);
        assert_eq!(
            creatures(&root)[1],
            (
                3,
                1,
                false,
                json!([["DieForYouPower", 1], ["StrengthPower", 3]])
            ),
            "{name}"
        );
        let after = creatures(&last);
        assert_eq!(
            [after[2].1, after[3].1],
            [6, 6],
            "{name}: 20 - (11 + 3) for both"
        );
        let osty_powers = if thorns {
            die_for_you()
        } else {
            json!([["DieForYouPower", 1], ["StrengthPower", 3]])
        };
        assert_eq!(
            after[1],
            (3, i64::from(!thorns), thorns, osty_powers),
            "{name}"
        );
        assert_eq!(after[0], (0, 80, false, json!([])), "{name}");
    }
}

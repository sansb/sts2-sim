//! The native facts `engine::damage::damage_dealer_is_dead` cites (#4472),
//! read back from their recordings.
//!
//! `tests/native/v0114_dead_dealer/*.native.json` were recorded on the
//! installed v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless
//! harness through `tests/native/record114.py`; the README beside them says
//! how. The engine side of every fact here is
//! `damage::tests::dead_dealer_gate_matches_the_live_engine`.
use serde_json::Value;

fn recording(name: &str) -> Value {
    let path = format!(
        "{}/tests/native/v0114_dead_dealer/{name}.native.json",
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

/// `(id, hp, dead)` of every creature still in combat.
fn creatures(snap: &Value) -> Vec<(i64, i64, bool)> {
    snap["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|creature| {
            (
                creature["id"].as_i64().unwrap(),
                creature["hp"].as_i64().unwrap(),
                creature["dead"].as_bool().unwrap(),
            )
        })
        .collect()
}

/// Omnislice on the Thorns 2 Toadpole. A player the retaliation killed
/// spills nothing: the spill's `Damage` names a dead dealer
/// (`<Damage>d__13` `0x448958` IL_0070-IL_00a7). The primary hit, already
/// inside its own `Damage`, still lands.
#[test]
fn a_player_killed_by_the_retaliation_spills_nothing() {
    let (root, last) = root_and_last(&recording("v0114_dead_dealer_omnislice"));
    assert_eq!(
        creatures(&root),
        [(0, 2, false), (1, 20, false), (2, 20, false)]
    );
    assert_eq!(
        creatures(&last),
        [(0, 0, true), (1, 12, false), (2, 20, false)]
    );
    assert_eq!(last["over"], true);
}

/// The control: a player the retaliation leaves alive, or one Lizard Tail
/// revives inside the retaliation's `Kill`, is a live dealer when the spill
/// enters, and the spill lands.
#[test]
fn a_living_or_revived_player_spills() {
    for (name, hp_before, hp_after) in [
        ("v0114_dead_dealer_omnislice_live", 3, 1),
        ("v0114_dead_dealer_omnislice_lizard", 2, 40),
    ] {
        let (root, last) = root_and_last(&recording(name));
        assert_eq!(
            creatures(&root),
            [(0, hp_before, false), (1, 20, false), (2, 20, false)],
            "{name}"
        );
        assert_eq!(
            creatures(&last),
            [(0, hp_after, false), (1, 12, false), (2, 12, false)],
            "{name}"
        );
        assert_eq!(last["over"], false, "{name}");
        assert_eq!(last["history"]["DamageReceivedEntry"], 3, "{name}");
    }
}

/// Timber's kill wave is a second `Damage` with the owner as dealer
/// (`Timber/<OnPlay>d__4` `0x41a0bc` IL_0302). A player the target's Thorns
/// killed inside the first hit issues no wave; a living one's wave of 30
/// kills the 21 HP Toadpole and wins.
#[test]
fn timber_has_no_wave_from_a_dead_player() {
    let (root, last) = root_and_last(&recording("v0114_dead_dealer_timber"));
    assert_eq!(
        creatures(&root),
        [(0, 2, false), (1, 5, false), (2, 21, false)]
    );
    assert_eq!(creatures(&last), [(0, 0, true), (2, 21, false)]);
    assert_eq!(last["over"], true);

    let (root, last) = root_and_last(&recording("v0114_dead_dealer_timber_live"));
    assert_eq!(
        creatures(&root),
        [(0, 3, false), (1, 5, false), (2, 21, false)]
    );
    assert_eq!(creatures(&last), [(0, 1, false)]);
    assert_eq!(last["over"], true);
}

//! The native facts `engine::damage::PlayerAttackCommand` cites (#4480), read
//! back from their recordings.
//!
//! `tests/native/v0114_attacker_window/*.native.json` were recorded on the
//! installed v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless
//! harness and `tests/native/probe.py`. The README beside them says how. The
//! engine side of every fact here is
//! `damage::tests::the_attacking_players_window_matches_the_live_engine`.
use serde_json::Value;

fn recording(name: &str) -> Value {
    let dir = format!(
        "{}/tests/native/v0114_attacker_window",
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
        &std::fs::read_to_string(format!("{dir}/v0114_attacker_window.spec.json")).unwrap(),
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

fn hand(snap: &Value) -> Vec<(String, i64)> {
    snap["piles"]["Hand"]
        .as_array()
        .unwrap()
        .iter()
        .zip(snap["hand_costs"].as_array().unwrap())
        .map(|(card, cost)| (card.as_str().unwrap().to_owned(), cost.as_i64().unwrap()))
        .collect()
}

fn player_powers(snap: &Value) -> Vec<Value> {
    snap["powers"].as_array().unwrap().clone()
}

/// Strike's `AttackCommand` keeps the dead player's cards live, so the
/// Toadpole the hit kills after the retaliation discounts Melancholy too
/// (`Melancholy::AfterDeath` `0xf5b44`). Timber's `AttackContext` does not.
#[test]
fn melancholy_counts_a_death_inside_the_dead_players_attack() {
    for (name, hp_after, melancholy) in [
        ("v0114_attacker_window_strike_melancholy", 0, 1),
        ("v0114_attacker_window_strike_melancholy_live", 1, 2),
        ("v0114_attacker_window_timber_melancholy", 0, 2),
    ] {
        let (root, last) = root_and_last(name);
        assert_eq!(
            creatures(&root),
            [(0, hp_after + 2, false), (1, 5, false), (2, 20, false)],
            "{name}"
        );
        assert!(
            hand(&root).contains(&("MELANCHOLY".to_owned(), 3)),
            "{name}"
        );
        assert_eq!(
            creatures(&last),
            [(0, hp_after, hp_after == 0), (2, 20, false)],
            "{name}"
        );
        assert!(
            hand(&last).contains(&("MELANCHOLY".to_owned(), melancholy)),
            "{name}: {:?}",
            hand(&last)
        );
        assert_eq!(last["over"], hp_after == 0, "{name}");
    }
}

/// A later receiver of the batch whose first receiver's Thorns killed the
/// player still folds the player's relics and powers inside the player's own
/// `AttackCommand`, the same as when the player lives.
#[test]
fn a_later_receiver_folds_the_dead_attackers_relics_and_powers() {
    for (name, hp_after, hit) in [
        ("v0114_attacker_window_thunderclap_boot", 0, 15),
        ("v0114_attacker_window_thunderclap_boot_live", 1, 15),
        ("v0114_attacker_window_thunderclap_cannon", 0, 10),
        ("v0114_attacker_window_thunderclap_cannon_live", 1, 10),
        ("v0114_attacker_window_thunderclap_shrink", 0, 18),
        ("v0114_attacker_window_thunderclap_shrink_live", 1, 18),
    ] {
        let (root, last) = root_and_last(name);
        assert_eq!(
            creatures(&root),
            [(0, hp_after + 2, false), (1, 20, false), (2, 20, false)],
            "{name}"
        );
        assert_eq!(
            creatures(&last),
            [
                (0, hp_after, hp_after == 0),
                (1, hit, false),
                (2, hit, false)
            ],
            "{name}"
        );
        assert_eq!(last["over"], hp_after == 0, "{name}");
    }
    // The dead attacker's Shrink goes at the command's end; the living one's
    // stays.
    let (_, last) = root_and_last("v0114_attacker_window_thunderclap_shrink");
    assert!(player_powers(&last).is_empty());
    let (_, last) = root_and_last("v0114_attacker_window_thunderclap_shrink_live");
    assert_eq!(
        player_powers(&last),
        [serde_json::json!(["ShrinkPower", 1])]
    );
}

/// Echoing Slash opens an `AttackContext`, which never sets `IsAttacking`:
/// the retaliation's `Kill` strips the player's Shrink at once, and the second
/// receiver takes the full 10.
#[test]
fn an_attack_context_strips_the_dead_player_at_once() {
    let (root, last) = root_and_last("v0114_attacker_window_echoing_slash_shrink");
    assert_eq!(
        player_powers(&root),
        [serde_json::json!(["ShrinkPower", 1])]
    );
    assert_eq!(
        creatures(&last),
        [(0, 0, true), (1, 13, false), (2, 10, false)]
    );
    assert!(player_powers(&last).is_empty());
    assert_eq!(last["over"], true);
}

//! The native facts the v0.114.0 lane-1 ports cite (shared damage path and
//! deaths), read back from their recordings.
//!
//! `tests/native/v0114_lane1/*.native.json` were recorded on the installed
//! v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless harness;
//! the README beside them says how. Each test here pins the fact a `///`
//! comment or unit test in `src/engine/` states, so a re-record that changes
//! it fails here first. The engine side of each fact is the unit test named
//! in its comment.
//!
//! v0.115.0 (#4726): the Thorns dry-run recordings (`v0114_thorns_inferno_*`,
//! `v0114_thorns_zombie_*`) are retired; `<Damage>d__13` (`0x457504`)
//! recomputes the hit after the retaliation (IL_04b2). Their v0.115.0
//! re-recordings are `tests/v0115_damage_path_witnesses.rs`'.
use serde_json::Value;

fn recording(name: &str) -> Value {
    let path = format!(
        "{}/tests/native/v0114_lane1/{name}.native.json",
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

/// The snapshot after the scenario's last step.
fn last(recorded: &Value) -> &Value {
    let trace = recorded["runs"][0]["trace"].as_array().unwrap();
    &trace.last().unwrap()["snap"]
}

fn creature(snap: &Value, id: i64) -> Option<&Value> {
    snap["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|creature| creature["id"] == id)
}

/// `["dmg", receiver, dealer, blocked, unblocked, overkill, killed, props]`
/// rows of the last snapshot's history.
fn damage_rows(snap: &Value) -> Vec<Value> {
    snap["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row[0] == "dmg")
        .cloned()
        .collect()
}

fn row(
    receiver: i64,
    dealer: i64,
    blocked: i64,
    unblocked: i64,
    overkill: i64,
    killed: bool,
    props: &str,
) -> Value {
    serde_json::json!([
        "dmg", receiver, dealer, blocked, unblocked, overkill, killed, props
    ])
}

/// `damage::hard_to_kill_caps_hp_lost_after_block`.
#[test]
fn hard_to_kill_caps_the_hp_lost_after_block() {
    for (name, blocked, unblocked, block, hp) in [
        ("v0114_hard_to_kill_block_5", 5, 9, 0, 16),
        ("v0114_hard_to_kill_block_12", 10, 0, 2, 25),
    ] {
        let snap = last(&recording(name)).clone();
        let exo = creature(&snap, 1).unwrap();
        assert_eq!(
            (exo["block"].clone(), exo["hp"].clone()),
            (block.into(), hp.into()),
            "{name}"
        );
        assert_eq!(
            damage_rows(&snap)[0],
            row(1, 0, blocked, unblocked, 0, false, "Move"),
            "{name}"
        );
    }
}

/// `damage::monster_attack_player_positive_results_apply`: the player's
/// result before Osty's, and Paper Cuts on a Scroll killed during its own
/// attack (`damage::scroll_paper_cuts_respects_owner_and_player_lethal_boundaries`).
#[test]
fn the_players_result_walks_first_and_a_dead_scroll_still_cuts() {
    let necro = last(&recording("v0114_necro_scroll_paper_cuts")).clone();
    let rows = damage_rows(&necro);
    assert_eq!(rows[0], row(0, 2, 0, 12, 0, false, "Move"));
    assert_eq!(rows[1], row(4, 2, 0, 2, 12, true, "Move"));
    for name in [
        "v0114_necro_scroll_paper_cuts",
        "v0114_necro_scroll_control",
        "v0114_thorns_kills_scroll_mid_attack",
    ] {
        assert_eq!(
            last(&recording(name))["max_hp"],
            60,
            "{name}: three Paper Cuts"
        );
    }
    let thorns = last(&recording("v0114_thorns_kills_scroll_mid_attack")).clone();
    assert_eq!(
        damage_rows(&thorns)[0],
        row(2, 0, 0, 2, 3, true, "Unpowered, SkipHurtAnim")
    );
    let lone = last(&recording("v0114_thorns_kills_lone_scroll_mid_attack")).clone();
    assert_eq!(lone["over"], true);
    assert_eq!(lone["max_hp"], 64, "Paper Cuts as the combat ends");
}

/// `engine::tests::a_saved_dead_wuppy_summons_without_a_death`.
#[test]
fn a_saved_dead_wuppy_is_added_without_a_death() {
    let root = last(&recording("v0114_wuppy_saved_dead")).clone();
    let wuppy = creature(&root, 3).unwrap();
    assert_eq!(wuppy["name"], "WUPPY");
    assert_eq!(
        (wuppy["hp"].clone(), wuppy["dead"].clone()),
        (0.into(), true.into())
    );
    assert_eq!(
        wuppy["powers"],
        serde_json::json!([["WuppysLoyaltyPower", 1]])
    );
    assert_eq!(root["hand_costs"], serde_json::json!([3, 1, 1, 1, 1]));
}

/// `damage::unmovable_counts_a_two_gain_play_once`: Unmovable 2, Evil Eye's
/// two gains after an exhaust (16, 16), then Defend still doubles (10).
#[test]
fn unmovable_counts_distinct_card_plays() {
    let recorded = recording("v0114_unmovable_distinct_plays");
    let snap = last(&recorded);
    assert_eq!(snap["block"], 42);
    let gains: Vec<&Value> = snap["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row[0] == "BlockGainedEntry")
        .collect();
    let amounts: Vec<String> = gains
        .iter()
        .map(|row| row[1][2][1].as_str().unwrap().to_string())
        .collect();
    assert_eq!(amounts, ["16", "16", "10"]);
}

/// `osty_damage::pending_lethal_player_deals_no_necro_damage_and_counts_one_death`
/// and `damage::necro_mastery_after_pet_hp_lost_with_catalog`: WHIRL 7 kills
/// the player (2 HP) and Osty (1 HP); Necro Mastery's damage, dealt by the
/// dead player, does nothing, and Melancholy counts one death.
#[test]
fn a_pending_lethal_player_deals_no_necro_damage() {
    let recorded = recording("v0114_osty_pending_lethal");
    let root = &recorded["runs"][0]["trace"][0]["snap"];
    assert_eq!(root["pile_costs"]["Hand"][0], 3);
    let snap = last(&recorded);
    assert_eq!(snap["over"], true);
    let rows = damage_rows(snap);
    assert_eq!(
        rows,
        [
            row(0, 2, 0, 2, 4, true, "Move"),
            row(3, 2, 0, 1, 6, true, "Move")
        ]
    );
    for id in [1, 2] {
        assert_eq!(creature(snap, id).unwrap()["hp"], 1, "Toadpole {id}");
    }
    assert_eq!(snap["piles"]["DiscardPile"][0], "MELANCHOLY");
    assert_eq!(snap["pile_costs"]["DiscardPile"][0], 2);
}

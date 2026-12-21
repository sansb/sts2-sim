//! v0.115.0 lane C native witnesses: the card rows whose behaviour moved on
//! v0.115.0, replayed step by step through the engine.
//!
//! `tests/native/v0115_lane_c/*.native.json` were recorded headless on the
//! v0.115.0 `sts2.dll` (SHA-256 `370a9fc5…7f76d`) with
//! `tests/native/probe.py drive` from `v0115_lane_c.spec.json` beside them
//! (the probe copied into that directory for the run,
//! `STS2_HARNESS_DIR=sim/v0.111.0/python/harness`). Each test first asserts
//! what the recording itself shows, then that the engine reproduces every
//! step ([`compare`]).

#[allow(dead_code)]
#[path = "../examples/composition_sweep/sweep.rs"]
mod sweep;

#[allow(dead_code)]
#[path = "native/replay.rs"]
mod replay;

use replay::{Powers, View, compare};

macro_rules! native {
    ($name:literal) => {
        include_str!(concat!("native/v0115_lane_c/", $name, ".native.json"))
    };
}

const NONE: Powers = Powers {
    player: &[],
    monster: &[],
};

const SHA256: &str = "370a9fc5e3067839d4007b17d976cdb27a4f6ae9f9aa6714471c1ca5db77f76d";

fn recorded(text: &str) -> serde_json::Value {
    let recorded: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(recorded["build"], "v0.115.0");
    assert_eq!(recorded["dll_sha256"], SHA256);
    recorded
}

fn checked(text: &str, powers: Powers) -> Vec<View> {
    recorded(text);
    compare(text, powers)
}

fn hps(view: &View) -> Vec<i64> {
    view.monsters.iter().map(|monster| monster.0).collect()
}

fn powers(view: &View) -> Vec<Vec<i64>> {
    view.monsters
        .iter()
        .map(|monster| monster.2.clone())
        .collect()
}

/// Fear (`.ctor` `0xf1574` cost 1, `get_CanonicalKeywords` `0xf1581`
/// Ethereal, `OnPlay` `0x3fa6e0`) is a Skill on v0.115.0: 2 Vulnerable (3
/// upgraded), no damage, to Discard.
#[test]
fn native_fear_is_an_ethereal_vulnerable_skill() {
    let views = checked(
        native!("v0115_fear"),
        Powers {
            player: &[],
            monster: &[("VulnerablePower", "vuln")],
        },
    );
    assert_eq!(hps(&views[1]), [24, 21]);
    assert_eq!(powers(&views[1]), [vec![2], vec![3]]);
    assert_eq!(views[1].energy, 7);
    assert_eq!(views[1].discard, ["FEAR[Ethereal]", "FEAR+[Ethereal]"]);
}

/// Sow (`.ctor` `0x100527` cost 2, vars `0x100534` 12, `OnUpgrade`
/// `0x1005a3` +4): 12 to every enemy, then 16.
#[test]
fn native_sow_costs_two_and_hits_twelve_then_sixteen() {
    let views = checked(native!("v0115_sow"), NONE);
    assert_eq!((views[0].energy, hps(&views[0])), (7, vec![12, 9]));
    assert_eq!(views[1].energy, 5);
    assert!(views[1].monsters.is_empty(), "Sow+ kills both Toadpoles");
}

/// Blight Strike (vars `0xe98db`): 9 damage and 9 Doom, 11 and 11 upgraded.
#[test]
fn native_blight_strike_hits_and_dooms_nine_then_eleven() {
    let views = checked(
        native!("v0115_blight_strike"),
        Powers {
            player: &[],
            monster: &[("DoomPower", "doom")],
        },
    );
    assert_eq!(hps(&views[1]), [15, 10]);
    assert_eq!(powers(&views[1]), [vec![9], vec![11]]);
}

/// Sculpting Strike+ selects `Cards` (2) non-Ethereal Hand cards
/// (`OnPlay` `0x41a78c` IL_00e7-IL_00fc, min = max = 2): with none, one or
/// two candidates the selection takes them all without asking.
#[test]
fn native_sculpting_strike_plus_takes_up_to_two_without_asking() {
    for (text, ethereal) in [
        (native!("v0115_sculpting_plus_none"), 0),
        (native!("v0115_sculpting_plus_one"), 1),
        (native!("v0115_sculpting_plus_two"), 2),
    ] {
        let raw = recorded(text);
        assert_eq!(raw["runs"].as_array().unwrap().len(), 1, "no choice");
        let views = compare(text, NONE);
        let last = views.last().unwrap();
        let granted = last
            .hand
            .iter()
            .filter(|label| label.ends_with("[Ethereal]") && !label.starts_with("FEAR"))
            .count();
        assert_eq!(granted, ethereal);
    }
}

/// Sculpting Strike+ with three candidates parks on a choice (the probe
/// branches once per first pick). This one is the recording's own fact
/// only: `replay::compare` plays without a selection, so the engine side of
/// the park is not replayed here.
#[test]
fn native_sculpting_strike_plus_asks_with_three_candidates() {
    let raw = recorded(native!("v0115_sculpting_plus_three"));
    let runs = raw["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 3, "one branch per first pick");
    for run in runs {
        let trace = run["trace"].as_array().unwrap();
        assert_eq!(trace[1]["state"], "GatheringPlayerChoice");
    }
}

/// Optimism (`OnPlay` `0x410f28` IL_0121-IL_0156): Exhaust every Sadness in
/// Hand, then draw that count times `Cards` (1, 2 upgraded, `0xfa35c`,
/// `0xfa3d3`); Optimism itself goes to Discard.
#[test]
fn native_optimism_draws_sadness_count_times_cards() {
    let views = checked(native!("v0115_optimism"), NONE);
    assert_eq!(views[0].hand, ["OPTIMISM+", "DEFEND_FOOL", "DEFEND_FOOL"]);
    assert_eq!(views[0].exhaust, ["SADNESS", "SADNESS"]);
    assert_eq!(views[0].discard, ["OPTIMISM"]);
    assert_eq!(
        views[1].hand,
        ["DEFEND_FOOL", "DEFEND_FOOL"],
        "no Sadness, no draw"
    );

    let views = checked(native!("v0115_optimism_plus"), NONE);
    assert_eq!(views[0].hand, ["DEFEND_FOOL", "DEFEND_FOOL"]);
    assert_eq!(views[0].discard, ["OPTIMISM+"]);
}

/// Locked In (`.ctor` `0xf71af` cost 0, keywords `0xf71bc` Exhaust,
/// `OnUpgrade` `0xf720f` removes Exhaust; `OnPlay` `0x4093c4`): playable at
/// 0 Energy; the base card exhausts, the upgrade goes to Discard.
#[test]
fn native_locked_in_costs_nothing_and_exhausts_until_upgraded() {
    let views = checked(native!("v0115_locked_in"), NONE);
    assert_eq!(views[0].energy, 0);
    assert_eq!(views[0].exhaust, ["LOCKED_IN"]);
    assert_eq!(views[0].hand, ["LOCKED_IN+", "QUICK_SHOT"]);
    assert_eq!(views[1].discard, ["LOCKED_IN+"]);
    assert_eq!(views[1].exhaust, ["LOCKED_IN"]);
}

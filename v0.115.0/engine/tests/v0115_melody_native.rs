//! v0.115.0 melody-lane native witnesses (#4726), recorded on the v0.115.0
//! `sts2.dll` (sha256 `370a9fc5...`, the archived
//! `sim/dll-archive/v0.115.0` copy) by `tests/native/probe.py drive` from
//! `tests/native/v0115_melody.spec.json`.
//!
//! Each run is replayed through the engine and compared view by view
//! (`native/replay.rs`); the asserts on the recording itself name the
//! v0.115.0 behaviour each one witnesses.

#[allow(dead_code)]
#[path = "../examples/composition_sweep/sweep.rs"]
mod sweep;

#[allow(dead_code)]
#[path = "native/replay.rs"]
mod replay;

use replay::{Powers, View, compare};

fn targets(view: &View) -> Option<u64> {
    view.rng
        .iter()
        .find(|(stream, _)| stream == "targets")
        .map(|(_, counter)| *counter)
}

/// Tune applies Aim on a melody's first Ki (`TunePower/<AfterCardPlayed>d__6`
/// `0x39fbd0`), Harmonic Shield gains Block `1 + MelodyCount` separate times
/// (`<OnPlay>d__8` `0x401320`), and Steady Cadence draws `MelodyCount` and
/// then `MelodyCmd.LoseAll` (`<OnPlay>d__8` `0x4215fc`): after it the next
/// Ki is first again (Aim 8 -> 16) and Harmonic Shield gains once.
#[test]
fn native_steady_cadence_resets_tune_and_harmonic_shield() {
    const RUN: &str = include_str!("native/v0115_steady_cadence_tune.native.json");
    let powers = Powers {
        player: &[("AimPower", "aim"), ("TunePower", "tune")],
        monster: &[],
    };
    let views = compare(RUN, powers);
    let block: Vec<i64> = views.iter().map(|view| view.block).collect();
    let aim: Vec<i64> = views.iter().map(|view| view.player_powers[0]).collect();
    // TUNE, CHO_KI, HARMONIC_SHIELD (3 x 5), CHO_KI, STEADY_CADENCE,
    // HARMONIC_SHIELD (1 x 5), CHO_KI.
    assert_eq!(block, [0, 8, 23, 31, 31, 36, 44]);
    assert_eq!(aim, [0, 8, 8, 8, 8, 8, 16]);
    assert_eq!(views[4].hand.len(), views[3].hand.len() - 1 + 2, "drew two");
}

/// Violent Chord hits one CombatTargets-drawn enemy on a melody's first Wah
/// (`ViolentChordPower/<AfterCardPlayed>d__6` `0x3a0548`), and Lullaby pays
/// once per completion (`LullabyPower/<AfterCardPlayed>d__10` `0x39290c`):
/// after Steady Cadence's `LoseAll` both answer again in the same turn.
#[test]
fn native_violent_chord_and_lullaby_answer_each_melody() {
    const RUN: &str = include_str!("native/v0115_violent_chord_lullaby.native.json");
    let powers = Powers {
        player: &[
            ("LullabyPower", "lullaby"),
            ("ViolentChordPower", "violent_chord"),
        ],
        monster: &[],
    };
    let views = compare(RUN, powers);
    let drawn: Vec<Option<u64>> = views.iter().map(targets).collect();
    assert_eq!(
        drawn,
        [
            Some(0),
            Some(0),
            Some(0),
            Some(1),
            Some(1),
            Some(1),
            Some(2)
        ],
        "one CombatTargets draw per first Wah"
    );
    let block: Vec<i64> = views.iter().map(|view| view.block).collect();
    // Lullaby's 16 on each completing WAH_CHO.
    assert_eq!(block, [0, 0, 8, 27, 27, 35, 54]);
}

/// Conductor's Baton applies its power once per completion
/// (`ConductorsBaton/<AfterCardPlayed>d__6` `0x372eac`); a second CHO_KI in
/// the same melody adds nothing.
#[test]
fn native_conductors_baton_once_per_completion() {
    const RUN: &str = include_str!("native/v0115_conductors_baton_once.native.json");
    let powers = Powers {
        player: &[("ConductorsBatonPower", "conductors_baton")],
        monster: &[],
    };
    let views = compare(RUN, powers);
    let baton: Vec<i64> = views.iter().map(|view| view.player_powers[0]).collect();
    assert_eq!(baton, [1, 1]);
}

/// A second completion after `LoseAll` re-applies the power on the existing
/// instance (`PowerCmd/<Apply>d__2` `0x45e084` IL_00c6 `ModifyAmount`):
/// amount 2.
#[test]
fn native_conductors_baton_second_completion_stacks() {
    const RUN: &str = include_str!("native/v0115_conductors_baton_twice.native.json");
    let powers = Powers {
        player: &[("ConductorsBatonPower", "conductors_baton")],
        monster: &[],
    };
    let views = compare(RUN, powers);
    let baton: Vec<i64> = views.iter().map(|view| view.player_powers[0]).collect();
    assert_eq!(baton, [1, 1, 2]);
}

/// Yah gains its Energy on every dislodge (`YahPower/<AfterArrowDislodged>
/// d__6` `0x3a0f90`): two Uproots in one turn gain twice.
#[test]
fn native_yah_gains_on_every_dislodge() {
    const RUN: &str = include_str!("native/v0115_yah_every_dislodge.native.json");
    let powers = Powers {
        player: &[("YahPower", "yah"), ("AimPower", "aim")],
        monster: &[("VulnerablePower", "vuln")],
    };
    let views = compare(RUN, powers);
    let energy: Vec<i64> = views.iter().map(|view| view.energy).collect();
    assert_eq!(energy, [19, 19, 20, 20, 21]);
}

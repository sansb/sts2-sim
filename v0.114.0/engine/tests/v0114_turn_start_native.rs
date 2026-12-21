//! v0.114.0 lane-2 native witnesses: Tune's first-Ki upgrade and Happy
//! Flower's grant turn, recorded on the v0.114.0 `sts2.dll` (sha256
//! `ae309f85...`, the archived `sim/dll-archive/v0.114.0` copy).
//!
//! The runs are `tests/native/v0114_*.native.json`, from
//! `tests/native/v0114_lane2.spec.json`. They were first recorded through
//! a patched scratch copy of the harness; since #4475 the harness runs on
//! v0.114.0, and `probe.py drive` (which refuses any DLL but v0.114.0's and
//! stamps `build: v0.114.0` with its sha256) re-records all three
//! byte-identical.

#[allow(dead_code)]
#[path = "../examples/composition_sweep/sweep.rs"]
mod sweep;

#[allow(dead_code)]
#[path = "native/replay.rs"]
mod replay;

use replay::{Powers, compare};

const TUNE: &str = include_str!("native/v0114_tune_first_ki.native.json");
const FLOWER: &str = include_str!("native/v0114_happy_flower_turns.native.json");

const NONE: Powers = Powers {
    player: &[],
    monster: &[],
};

/// `TunePower::AfterCardPlayed` (`0xb552c`): the turn's first Ki play
/// (Ki Rest) upgrades one random upgradable Hand card on
/// CombatCardSelection (one shuffle draw); the second Ki play does nothing.
#[test]
fn native_tune_upgrades_one_hand_card_on_the_first_ki_play_only() {
    let views = compare(TUNE, NONE);
    let sel = |index: usize| {
        views[index]
            .rng
            .iter()
            .find(|(stream, _)| stream == "sel")
            .map(|(_, counter)| *counter)
    };
    // The recording itself: Tune draws nothing, the first Ki play one
    // Selection draw and one upgrade, the second nothing.
    assert_eq!((sel(0), sel(1), sel(2)), (Some(0), Some(1), Some(1)));
    let upgraded = |index: usize| {
        views[index]
            .hand
            .iter()
            .filter(|label| label.ends_with('+'))
            .count()
    };
    assert_eq!((upgraded(0), upgraded(1), upgraded(2)), (0, 1, 1));
}

/// `KiVersePower::ModifyCardPlayCount` (`0xae79f`) tests Wah or Cho only:
/// Ki Rest (Ki) is played once and Ki Verse stays; Wah Blast (Wah) is played
/// twice and spends it.
#[test]
fn native_ki_verse_doubles_wah_but_not_ki() {
    const KI_VERSE: &str = include_str!("native/v0114_ki_verse_wah_cho_only.native.json");
    let powers = Powers {
        player: &[
            ("KiVersePower", "ki_verse"),
            ("EnergyNextTurnPower", "energy_next_turn"),
        ],
        monster: &[],
    };
    let views = compare(KI_VERSE, powers);
    let player: Vec<Vec<i64>> = views
        .iter()
        .map(|view| view.player_powers.clone())
        .collect();
    assert_eq!(player, [vec![1, 0], vec![1, 4], vec![0, 4]]);
    assert!(views[2].over, "Wah Blast's two bodies kill both Toadpoles");
}

/// Happy Flower from a fresh `TurnsSeen` 0: turns one and two count, turn
/// three grants one Energy (v0.114.0: counted at `BeforeSideTurnStart`,
/// granted in the `AfterPlayerTurnStartEarly` pass).
#[test]
fn native_happy_flower_grants_on_its_third_turn() {
    let views = compare(FLOWER, NONE);
    let energy: Vec<i64> = views.iter().map(|view| view.energy).collect();
    assert_eq!(energy, [3, 4, 3]);
}

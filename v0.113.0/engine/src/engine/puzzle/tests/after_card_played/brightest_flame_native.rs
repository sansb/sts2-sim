//! #4102: native traces of a choice inside Brightest Flame's own Draw,
//! replayed against this engine. The helpers are `after_card_played`'s.
//!
//! `fixtures/issue4102_native/*.json` were recorded from the archived
//! v0.111.0 `sts2.dll` (SHA-256 `9cb4f1ad…`) with
//! `python/harness/probe_relic_hook_choice.py`, its scenarios given through
//! `STS2_PROBE_SPECS` (the README beside the traces has them). Each one plays
//! Brightest Flame through the game's own `PlayCardAction` with
//! `TestCardSelector` as the local selector. [`native_trace`] requires this
//! engine's state to equal the game's at the root, at the pause and after
//! every answer, and its legal answers to be the game's.
//!
//! What the traces pin (`BrightestFlame/<OnPlay>d__5::MoveNext` RVA
//! `0x38f4b8`): the Energy (IL_0047) lands before the pause, the Draw
//! (IL_00be) pauses on the pick and finishes after the answer, and the
//! max-HP loss (IL_013b) lands only after it, as the Draw's return program.

use super::*;

macro_rules! flame {
    ($name:literal) => {
        native_trace(include_str!(concat!(
            "../../../../../fixtures/issue4102_native/",
            $name,
            ".json"
        )))
    };
}

/// The parked Draw is the card's own: one Draw frame, issued by the
/// CardPlay of the Brightest Flame that is still in Play (with the
/// AutoPlayed Strike beside it when that Strike asked).
fn assert_parked_on_its_own_card_play(parked: &HotState, in_play: usize, name: &str) {
    assert_eq!(
        draw_callers(parked),
        [crate::hot::DrawCaller::CardPlay],
        "{name}"
    );
    assert!(
        matches!(
            parked.frames.as_slice().first(),
            Some(crate::frame::Frame::ActionReplay { .. })
        ),
        "{name}: the play is rooted"
    );
    assert_eq!(parked.piles.get(PileId::Play).len(), in_play, "{name}");
}

/// A Stratagem pick inside the Draw: the Draw pile runs out after one card
/// and the reshuffle of five against Amount 1 asks for a pick. Energy is
/// already gained at the pause; the max HP is still whole. Every one of the
/// game's five answers finishes the Draw and then loses 2 max HP.
#[test]
fn a_stratagem_pick_parks_brightest_flames_draw_and_the_max_hp_loss_follows_the_answer() {
    for (name, witness, energy) in [
        ("bf_stratagem", flame!("bf_stratagem"), 10),
        ("bf_stratagem_plus", flame!("bf_stratagem_plus"), 11),
    ] {
        assert_eq!(
            (witness.runs, &witness.options[..]),
            (5, &[5][..]),
            "{name}"
        );
        let parked = &witness.parks[0];
        assert_parked_on_its_own_card_play(parked, 1, name);
        assert_eq!((parked.max_hp, parked.energy), (80, energy), "{name}");
        for terminal in &witness.terminals {
            assert_eq!((terminal.hp, terminal.max_hp), (78, 78), "{name}");
            assert!(terminal.frames.is_empty(), "{name}");
        }
    }
}

/// Hellraiser AutoPlays the drawn Seeker Strike, whose pick pauses inside
/// the Draw. The answer finishes the Strike, then the rest of the Draw
/// (one card, two upgraded), then the max-HP loss.
#[test]
fn a_hellraiser_seeker_strike_parks_brightest_flames_draw_at_both_levels() {
    for (name, witness, hand) in [
        ("bf_seeker", flame!("bf_seeker"), 4),
        ("bf_seeker_plus", flame!("bf_seeker_plus"), 5),
    ] {
        assert_eq!(
            (witness.runs, &witness.options[..]),
            (3, &[3][..]),
            "{name}"
        );
        let parked = &witness.parks[0];
        assert_parked_on_its_own_card_play(parked, 2, name);
        assert_eq!(parked.max_hp, 80, "{name}");
        for terminal in &witness.terminals {
            assert_eq!(terminal.max_hp, 78, "{name}");
            assert_eq!(terminal.piles.get(PileId::Hand).len(), hand, "{name}");
        }
    }
}

/// The AutoPlayed Seeker Strike kills the last enemy inside the Draw. The
/// game opens no pick, and the max-HP loss still lands: nothing between the
/// Draw's return (IL_0113) and `LoseMaxHp` (IL_013b) tests `IsOverOrEnding`.
#[test]
fn a_lethal_autoplay_inside_brightest_flames_draw_still_loses_max_hp() {
    let witness = flame!("bf_seeker_kill");
    assert_eq!(witness.runs, 1);
    assert!(witness.parks.is_empty());
    let terminal = &witness.terminals[0];
    assert!(terminal.history.over);
    assert_eq!((terminal.hp, terminal.max_hp), (78, 78));
}

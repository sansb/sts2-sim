//! #4281: a choice the capture did not record is read from the paused
//! action's completed-action checkpoint
//! (`recorded::unrecorded_choice_answers`).
//!
//! The witness is a vanilla capture with its `PlayerChoice` events deleted,
//! which is the shape a fight played through a pushed card selector records
//! (run QYN1AG63MSA2 holds 67 resumes and no choice). The
//! capture still holds each action's checkpoint, so the resolver has to give
//! back the line it resolves from the recorded choices.

use serde_json::Value;
use std::path::{Path, PathBuf};
use sts_sim::canonical::CanonicalStateV2;
use sts_sim::exact_solve_v1::ExactSolveActionV1;
use sts_sim::{mcr, recorded};

/// The Insatiable, floor 33 of YLVVPKPH1MTW: two Splash plays and a Discovery,
/// each answered on a choose-a-card screen.
const CAPTURE: &str = "YLVVPKPH1MTW_f33_the_insatiable.mcr";
const FIXTURE: &str = "fc78829c88941121";

fn sim() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn fixture(name: &str) -> Value {
    let path = sim().join("eval/fights").join(FIXTURE).join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn entry() -> CanonicalStateV2 {
    serde_json::from_value(fixture("entry.canonical.json")).unwrap()
}

fn capture() -> Value {
    mcr::decode(&std::fs::read(sim().join("python/testdata").join(CAPTURE)).unwrap()).unwrap()
}

fn is_choice(event: &Value) -> bool {
    event["event_type"] == "PlayerChoice"
}

/// The capture as a pushed selector would have written it.
fn without_recorded_choices() -> Value {
    let mut replay = capture();
    let events = replay["events"].as_array_mut().unwrap();
    assert_eq!(events.iter().filter(|event| is_choice(event)).count(), 3);
    events.retain(|event| !is_choice(event));
    replay
}

#[test]
fn deleted_choices_are_read_back_from_the_checkpoints() {
    let recorded = recorded::recorded_line(&entry(), &capture()).unwrap();
    let inferred = recorded::recorded_line(&entry(), &without_recorded_choices()).unwrap();
    assert_eq!(inferred, recorded);
    // And that line is the fixture's, three answered choices included.
    let expected = fixture("human_line.json");
    assert_eq!(
        serde_json::to_value(&inferred.actions).unwrap(),
        expected["actions"]
    );
    assert_eq!(
        inferred
            .actions
            .iter()
            .filter(|action| matches!(action, ExactSolveActionV1::Select { .. }))
            .count(),
        3
    );
}

#[test]
fn a_choice_with_no_checkpoint_to_read_is_refused_by_name() {
    // The same capture with the checkpoints gone as well: nothing says which
    // card was taken, and the resolver does not pick one.
    let mut replay = without_recorded_choices();
    replay["checksums"] = Value::Array(Vec::new());
    let diverged = recorded::recorded_line(&entry(), &replay).unwrap_err();
    assert_eq!(diverged.check, "unrecorded_choice", "{diverged:?}");
}

#[test]
fn a_checkpoint_no_answer_reaches_is_refused_by_name() {
    // The first Splash's checkpoint, with a card in Hand that no offered
    // answer can put there.
    let mut replay = without_recorded_choices();
    let checkpoint = replay["checksums"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| {
            row["context"]
                .as_str()
                .is_some_and(|context| context.contains("PlayCardAction card: CARD.SPLASH"))
        })
        .unwrap();
    let piles = checkpoint["full_state"]["players"][0]["piles"]
        .as_array_mut()
        .unwrap();
    let hand = piles
        .iter_mut()
        .find(|pile| pile["pile_type"] == "Hand")
        .unwrap();
    hand["cards"][0]["card"]["id"] = Value::from("NOT_A_CARD");
    let diverged = recorded::recorded_line(&entry(), &replay).unwrap_err();
    assert_eq!(diverged.check, "unrecorded_choice", "{diverged:?}");
    assert!(
        diverged.detail.contains("no offered answer"),
        "{diverged:?}"
    );
}

#[test]
fn a_recorded_choice_is_still_the_answer() {
    // The rule reads a checkpoint only when the capture holds no choice
    // before the next input: with the choices in place and the checkpoints
    // gone, the line is the recorded one.
    let mut replay = capture();
    replay["checksums"] = Value::Array(Vec::new());
    let line = recorded::recorded_line(&entry(), &replay).unwrap();
    assert_eq!(
        serde_json::to_value(&line.actions).unwrap(),
        fixture("human_line.json")["actions"]
    );
}

/// An eval fixture's entry, its capture with the recorded choices deleted,
/// and its line. The tree keeps captures gzipped and the crate has no
/// decoder, so the test asks `gzip`.
fn fixture_without_choices(id: &str) -> (CanonicalStateV2, Value, Value) {
    let dir = sim().join("eval/fights").join(id);
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let unzipped = std::process::Command::new("gzip")
        .arg("-dc")
        .arg(dir.join("capture.mcr.gz"))
        .output()
        .unwrap();
    assert!(unzipped.status.success(), "gzip -dc {id}");
    let mut replay = mcr::decode(&unzipped.stdout).unwrap();
    let events = replay["events"].as_array_mut().unwrap();
    assert!(events.iter().any(is_choice), "{id} records no choice");
    events.retain(|event| !is_choice(event));
    (
        serde_json::from_slice(&read("entry.canonical.json")).unwrap(),
        replay,
        serde_json::from_slice(&read("human_line.json")).unwrap(),
    )
}

fn assert_reads_back_the_fixture_line(id: &str) {
    let (entry, replay, expected) = fixture_without_choices(id);
    let line = recorded::recorded_line(&entry, &replay).unwrap_or_else(|d| panic!("{id}: {d:?}"));
    assert_eq!(
        serde_json::to_value(&line.actions).unwrap(),
        expected["actions"],
        "{id}"
    );
    assert_eq!(line.terminal, expected["terminal"], "{id}");
}

#[test]
fn a_fight_with_a_pet_reads_its_choices_back() {
    // Osty (Necrobinder) and Byrdpip are native creatures with a
    // `monster_id` and no engine monster; every checkpoint lists them.
    for id in ["f062a3de752da212", "f5deb9d6964c2eb3", "f25de514675098c8"] {
        assert_reads_back_the_fixture_line(id);
    }
}

#[test]
fn a_plays_own_selection_is_read_back() {
    // Each line plays a card whose one-card choice rides in the play.
    for id in ["f46ff98014224714", "f9cd12da0e4954b7", "f1b2e68c28256c93"] {
        let (_, _, expected) = fixture_without_choices(id);
        assert!(
            expected["actions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|action| action["kind"] == "play" && !action["selection"].is_null()),
            "{id}"
        );
        assert_reads_back_the_fixture_line(id);
    }
}

#[test]
fn identical_cards_are_settled_by_the_rest_of_the_fight() {
    // Both fights offer identical copies to an unrecorded choice.
    for id in ["f4a6011e0a75b91d", "f5350e1315c43ecf"] {
        assert_reads_back_the_fixture_line(id);
    }
}

#[test]
fn answers_the_checkpoint_cannot_tell_apart_are_refused_by_name() {
    for id in ["f232d07ae4f96a5b", "f1e5a224f607f7d8"] {
        let (entry, replay, _) = fixture_without_choices(id);
        let diverged = recorded::recorded_line(&entry, &replay).unwrap_err();
        assert_eq!(diverged.check, "unrecorded_choice", "{id}: {diverged:?}");
        assert!(diverged.detail.contains("told apart"), "{id}: {diverged:?}");
    }
}

#[test]
fn identical_cards_no_attempt_settles_are_refused_by_name() {
    // Kaiser Crab: each of the two copies leads to an input the engine
    // refuses, so neither is given as the line.
    let (entry, replay, _) = fixture_without_choices("feb7a1406a9fd885");
    let diverged = recorded::recorded_line(&entry, &replay).unwrap_err();
    assert_eq!(diverged.check, "unrecorded_choice", "{diverged:?}");
    assert!(diverged.detail.contains("all 2 ways"), "{diverged:?}");
}

#[test]
fn an_unrecorded_choice_over_the_answer_budget_keeps_the_budgets_name() {
    let options = recorded::RecordedOptions {
        max_selection_answers: Some(0),
    };
    let diverged =
        recorded::recorded_line_with(&entry(), &without_recorded_choices(), &options).unwrap_err();
    assert_eq!(diverged.check, "selection_budget", "{diverged:?}");
}

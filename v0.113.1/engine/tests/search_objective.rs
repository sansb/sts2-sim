//! The search's opt-in run objective (#4077, CuckChair).
//!
//! With no objective the search ranks a win by end-of-fight HP alone, and the
//! site's `/solve` and the review tools rely on that staying exactly as it
//! was: [`no_objective_reports_are_byte_identical`] pins whole reports
//! measured before the objective existed. The witnesses run the search on
//! certified eval fixtures with each quest card in reach, at a fixed policy
//! seed and playout cap (both deterministic), and compare the line it keeps
//! with and without the objective.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use sts_sim::{
    boundary::HotBoundary,
    canonical::CanonicalStateV2,
    engine::{self, Action},
    exact_solve_v1::ExactSolveActionV1,
    search::{
        Objective, QuestWeights, SearchParams, search_document, search_document_holding,
        search_document_scored,
    },
};

fn fixture(id: &str) -> CanonicalStateV2 {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../v0.111.0/eval/fights")
        .join(id)
        .join("entry.canonical.json");
    let mut document: CanonicalStateV2 =
        serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("parses");
    // v0.113.0 (#4181): a v0.111.0 capture, restamped to this crate's build.
    // The search runs from it as a root; it certifies nothing here.
    document.game_build = Some("v0.113.1".to_owned());
    document
}

fn params(mode: &str, seed: u64, playouts: u64) -> SearchParams {
    let mut params = SearchParams::new(mode, seed, 600.0);
    params.max_playouts = playouts;
    params
}

/// A report with its wall-clock fields removed: everything else is a pure
/// function of the entry, the policy seed and the playout cap.
fn timeless_digest(mut report: Value) -> String {
    report["elapsed_seconds"] = Value::Null;
    for improvement in report["improvements"].as_array_mut().into_iter().flatten() {
        improvement["seconds"] = Value::Null;
    }
    format!("{:x}", Sha256::digest(report.to_string().as_bytes()))
}

/// The objective the mod sends by default.
fn objective() -> Objective {
    Objective {
        max_hp: 2.0,
        gold: 0.1,
        quest: QuestWeights {
            genetic_algorithm: 1.0,
            the_scythe: 0.5,
            goopy: 1.0,
        },
        stolen_card: 15.0,
        lizard_tail: 40.0,
        baseline: None,
    }
}

/// The objective {"max_hp":2,"gold":0.1,"quest":{"genetic_algorithm":1,"the_scythe":0.5,"goopy":1},"stolen_card":15,"lizard_tail":40,"baseline":{"max_hp":80,"gold":99,"quest":{"genetic_algorithm":0,"the_scythe":0,"goopy":0},"stolen_cards":0,"lizard_tail_used":0}} exactly as CuckChair writes it (`AutopilotDriver`'s
/// `Objective` and `Permanents.ToJson`, run with the default weights) parses.
/// Both structs deny unknown fields, so a misplaced key refuses every search:
/// a stray brace put `stolen_cards` beside `baseline` instead of in it.
#[test]
fn the_objective_cuckchair_writes_parses() {
    let parsed: Objective = serde_json::from_str(
        r#"{"max_hp":2,"gold":0.1,"quest":{"genetic_algorithm":1,"the_scythe":0.5,"goopy":1},"stolen_card":15,"lizard_tail":40,"baseline":{"max_hp":80,"gold":99,"quest":{"genetic_algorithm":0,"the_scythe":0,"goopy":0},"stolen_cards":0,"lizard_tail_used":0}}"#,
    )
    .unwrap();
    assert_eq!(parsed.stolen_card, 15.0);
    assert_eq!(parsed.lizard_tail, 40.0);
    assert_eq!(parsed.baseline.unwrap().stolen_cards, 0);
    assert_eq!(parsed.baseline.unwrap().lizard_tail_used, 0);
}

/// The best line with and without the objective, from one seed and cap.
fn both(id: &str, seed: u64) -> (CanonicalStateV2, Value, Value) {
    let entry = fixture(id);
    let plain = search_document(&entry, &params("uct", seed, 2000)).unwrap();
    let scored = search_document_scored(
        &entry,
        &params("uct", seed, 2000),
        None,
        &[],
        Some(&objective()),
    )
    .unwrap();
    assert_eq!(scored["objective"]["max_hp"], 2.0);
    (entry, plain["best"].clone(), scored["best"].clone())
}

fn entry_int(entry: &CanonicalStateV2, field: &str) -> i64 {
    entry.player[field].as_i64().expect(field)
}

/// The document a reported line ends in, replayed from the entry.
fn ended(entry: &CanonicalStateV2, best: &Value) -> CanonicalStateV2 {
    let catalog = HotBoundary::catalog_from_canonical(entry).unwrap();
    let mut state = HotBoundary::from_canonical(entry, &catalog).unwrap();
    let mut events = Vec::new();
    for action in best["actions"].as_array().expect("a line") {
        let wire: ExactSolveActionV1 = serde_json::from_value(action.clone()).unwrap();
        let action: Action = wire.try_into().unwrap();
        state = engine::apply_action_into(&state, &catalog, &action, &mut events).unwrap();
    }
    HotBoundary::try_to_canonical(&state, &catalog).unwrap()
}

/// The summed `genetic_algorithm_deck_growth` rows of a document.
fn genetic_algorithm_growth(document: &CanonicalStateV2) -> i64 {
    document.player["genetic_algorithm_deck_growth"]
        .as_array()
        .map_or(0, |rows| {
            rows.iter().map(|row| row[1].as_i64().unwrap()).sum()
        })
}

/// A request without an objective reports exactly what the search reported
/// before the objective existed (digests measured on 9e1fbe3f8, the parent
/// of this change, in both the debug and release profiles): UCT, random
/// playouts and a potion holdback, over a Brightest Flame, a Feed and a
/// Genetic Algorithm fixture.
#[test]
#[ignore = "v0.111.0 capture: awaits v0.113.0 eval fixtures (#4182)"]
fn no_objective_reports_are_byte_identical() {
    let pins = [
        (
            "f101f14e7306472a",
            [
                "b14753f2ca137392dc2287a573a2bcc2d9e687b39ba0aa90f00c8430381d54ac",
                "079849093040cbc2b0a807d85273d2be48a465ffeb75ac44a17bdf4c585d9c4c",
                "0ac345383f1c023791a084ce94faa82432078c4f299dcb6f229d03711fb56e6c",
            ],
        ),
        (
            "f8b9e283ddd0bc9c",
            [
                "2cdb96d166b77e404228e384bfbe34c74305d2c28f75ef5821b2b9ad4915b3bd",
                "dd2fc520b69e0f6a3a7f5e9444e49cb14d53961d2c082430d4ba38f6ea319612",
                "60feaed006defef99bb1654da9da3191ae5a27ef19910b724ce917d970918efc",
            ],
        ),
        (
            "f0c5fb3799e13b1a",
            [
                "39da66cad345f929ae5a76f53e428a26ee0d090e87bd4f3de6f36c88b61df4cd",
                "e443d3b81c9f1de1005dcfa7f46126eff041b1735d8780c8afd1a7683114911a",
                "f89de34606c0779ea5e1bb22fc2f4b83ba9182132af54ebef46b6f3556ed52f6",
            ],
        ),
    ];
    for (id, [uct, random, held]) in pins {
        let entry = fixture(id);
        let report = |mode| search_document(&entry, &params(mode, 7, 300)).unwrap();
        assert_eq!(timeless_digest(report("uct")), uct, "{id} uct");
        assert_eq!(timeless_digest(report("random")), random, "{id} random");
        let holding = search_document_holding(&entry, &params("uct", 7, 300), Some(0), &[]);
        assert_eq!(timeless_digest(holding.unwrap()), held, "{id} held");
        // The scored entry point with no objective is the same search.
        let none = search_document_scored(&entry, &params("uct", 7, 300), None, &[], None);
        assert_eq!(
            timeless_digest(none.unwrap()),
            uct,
            "{id} scored, no objective"
        );
    }
}

/// Brightest Flame (0 cost: 2 Energy, draw 2, lose 2 max HP). A Silent at
/// 47 of 54 HP against a Living Shield and a Turret Operator, with it in
/// hand. Without the objective the kept line plays it twice and ends at 47 of
/// 52; with it, the line ends at the same 47 HP and keeps all 54 max HP.
#[test]
#[ignore = "v0.111.0 capture: awaits v0.113.0 eval fixtures (#4182)"]
fn the_objective_avoids_brightest_flame_when_the_line_wins_without_it() {
    let (entry, plain, scored) = both("fabfce8e9cef1e2e", 1);
    let max = entry_int(&entry, "max_hp");
    assert_eq!(plain["won"], true);
    assert_eq!(scored["won"], true);
    assert!(
        plain["combat_hp"].as_i64() <= scored["combat_hp"].as_i64(),
        "{plain} {scored}"
    );
    assert_eq!(scored["objective"]["permanents"]["max_hp"], max);
    assert_eq!(
        scored["objective"]["value"],
        scored["combat_hp"].as_f64().unwrap()
    );
    // The default line pays max HP for it, which is why this is a witness.
    assert_eq!(ended(&entry, &plain).player["max_hp"], max - 2);
}

/// Feed (kill: gain 3 max HP, or 4 upgraded). An Ironclad at 94 of 105 HP
/// against three Exoskeletons, with Feed+ in hand. Without the objective the
/// kept line spends no turn setting up a Feed kill; with it, Feed+ takes a
/// kill for +4 max HP, worth the few HP it costs.
#[test]
fn the_objective_plays_feed_for_the_kill() {
    let (entry, plain, scored) = both("f551fe9054b6903d", 2);
    let max = entry_int(&entry, "max_hp");
    assert_eq!(scored["won"], true);
    assert_eq!(scored["objective"]["permanents"]["max_hp"], max + 4);
    let value = scored["objective"]["value"].as_f64().unwrap();
    assert_eq!(value, scored["combat_hp"].as_f64().unwrap() + 8.);
    assert!(value > plain["combat_hp"].as_f64().unwrap(), "{plain}");
    assert_eq!(ended(&entry, &plain).player["max_hp"], max);
}

/// Genetic Algorithm (exhausts; Block 1 + growth, then grows its run-deck
/// copy by 3). A Defect at 56 of 66 HP against a Living Shield and a Turret
/// Operator, with a Genetic Algorithm already grown to 42 in the draw pile.
/// Without the objective the kept line ends at 51 HP and grows it by nothing;
/// with it, the line ends at the same 51 HP and grows it by 6 permanent Block.
#[test]
#[ignore = "v0.111.0 capture: awaits v0.113.0 eval fixtures (#4182)"]
fn the_objective_values_genetic_algorithm_plays() {
    let (entry, plain, scored) = both("f17a727144e0c62c", 1);
    assert_eq!(scored["won"], true);
    assert_eq!(scored["combat_hp"], plain["combat_hp"]);
    let base = genetic_algorithm_growth(&entry);
    assert_eq!(genetic_algorithm_growth(&ended(&entry, &plain)), base);
    let grown = scored["objective"]["permanents"]["quest"]["genetic_algorithm"]
        .as_i64()
        .unwrap();
    assert_eq!(grown, base + 6);
    assert_eq!(
        scored["objective"]["value"],
        scored["combat_hp"].as_f64().unwrap() + 6.
    );
}

/// A caller-named baseline replaces the entry's, so a later turn's value is
/// measured from the fight's start.
#[test]
fn a_named_baseline_is_what_changes_are_measured_from() {
    let entry = fixture("fabfce8e9cef1e2e");
    let max = entry_int(&entry, "max_hp");
    let gold = entry_int(&entry, "gold");
    let mut named = objective();
    named.baseline = Some(
        serde_json::from_value(serde_json::json!({
            "max_hp": max + 1, "gold": gold, "quest": {"genetic_algorithm": 0, "the_scythe": 0}
        }))
        .unwrap(),
    );
    let report =
        search_document_scored(&entry, &params("uct", 1, 300), None, &[], Some(&named)).unwrap();
    assert_eq!(report["objective"]["baseline"]["max_hp"], max + 1);
    let best = &report["best"];
    let ended_max = best["objective"]["permanents"]["max_hp"].as_i64().unwrap();
    assert_eq!(
        best["objective"]["value"].as_f64().unwrap(),
        best["combat_hp"].as_f64().unwrap() + 2. * (ended_max - max - 1) as f64
    );
}

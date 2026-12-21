//! The browser engine API (#3470), exercised natively. `js/test_parity.mjs`
//! runs the same checks through the built wasm module.

use std::path::PathBuf;

use serde_json::{Value, json};
use sts_sim_wasm::{Engine, replay, search, solve};

/// The certified eval fixture tree.
///
/// v0.113.0 (#4181): this build has no eval tree until #4182, so this is the
/// v0.111.0 build's. Its fixtures cannot certify v0.113.0: the tests that
/// assert their recorded digests are ignored, and the rest use their entries
/// restamped (`restamp`) only as roots that drive the API.
fn eval_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../v0.111.0/eval")
}

/// A v0.111.0 entry document restamped to this crate's build, so `load`
/// admits it as a root. It certifies nothing.
fn restamp(entry: &str) -> String {
    const OLD: &str = r#""game_build": "v0.111.0""#;
    assert_eq!(entry.matches(OLD).count(), 1, "one v0.111.0 build stamp");
    entry.replacen(OLD, r#""game_build": "v0.115.0""#, 1)
}

/// The entry of one eval fixture, restamped (`restamp`).
fn fixture_entry(id: &str) -> String {
    restamp(
        &std::fs::read_to_string(
            eval_dir()
                .join("fights")
                .join(id)
                .join("entry.canonical.json"),
        )
        .unwrap(),
    )
}

/// A restamped fixture's root, or None when this build does not admit it.
/// v0.113.0 (#4181): of the 596 v0.111.0 roots, 474 admit at this build
/// (`tests/owned_step.rs`, which filters the same way): 90 Regent roots carry
/// v0.111.0's Colorless `spectrum_shift_generation_pool` (v0.113.0 adds
/// Colorless cards) and are `unrepresentable_state`; 3 carry a v0.111.0
/// Axebot HP and 29 refuse `ContinuationFrame`, both `not_admitted`. Any
/// other refusal still fails the test.
fn admitted_root(engine: &mut Engine, entry: &str) -> Option<u32> {
    let response = engine.load(entry);
    let value: Value = serde_json::from_str(&response).expect("response is JSON");
    if ["unrepresentable_state", "not_admitted"]
        .contains(&value["refusal"]["code"].as_str().unwrap_or(""))
    {
        return None;
    }
    Some(state(&response))
}

/// Rooted fixtures with a recorded human line: (id, entry text, line).
///
/// v0.113.0 (#4181): entries restamped (`restamp`).
fn fixtures() -> Vec<(String, String, Value)> {
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(eval_dir().join("manifest.json")).expect("eval manifest"),
    )
    .expect("manifest parses");
    manifest["fights"]
        .as_array()
        .expect("fights")
        .iter()
        .filter_map(|fight| {
            let id = fight["id"].as_str()?.to_owned();
            let dir = eval_dir().join("fights").join(&id);
            let entry = restamp(&std::fs::read_to_string(dir.join("entry.canonical.json")).ok()?);
            let line = std::fs::read_to_string(dir.join("human_line.json")).ok()?;
            Some((
                id,
                entry,
                serde_json::from_str(&line).expect("human line parses"),
            ))
        })
        .collect()
}

fn ok(response: &str) -> Value {
    let value: Value = serde_json::from_str(response).expect("response is JSON");
    assert!(value.get("ok").is_some(), "expected ok, got {response}");
    value["ok"].clone()
}

fn refusal_code(response: &str) -> String {
    let value: Value = serde_json::from_str(response).expect("response is JSON");
    value["refusal"]["code"]
        .as_str()
        .unwrap_or_else(|| panic!("expected a refusal, got {response}"))
        .to_owned()
}

fn state(response: &str) -> u32 {
    ok(response)["state"].as_u64().expect("state id") as u32
}

/// Prints the fixture, step and action being applied if the thread unwinds
/// while it is alive.
struct PanicContext<'a>(&'a str, usize, &'a Value);

impl Drop for PanicContext<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!(
                "while replaying fixture {} step {} action {}",
                self.0, self.1, self.2
            );
        }
    }
}

/// v0.113.0 (#4181): replay parity against the v0.111.0 fixtures' recorded
/// digests, which a v0.113.0 engine does not reproduce.
#[test]
#[ignore = "v0.111.0 capture: awaits v0.113.0 eval fixtures (#4182)"]
fn every_certified_human_line_replays_with_its_step_digests() {
    let fixtures = fixtures();
    assert!(fixtures.len() > 500, "found {} fixtures", fixtures.len());
    let mut engine = Engine::default();
    let mut steps = 0;
    for (fid, entry, line) in &fixtures {
        let loaded = ok(&engine.load(entry));
        assert_eq!(loaded["digest"], line["entry_digest"], "{fid} root digest");
        let mut current = loaded["state"].as_u64().unwrap() as u32;
        let mut over = loaded["over"].clone();
        let digests = line["step_digests"].as_array().expect("step digests");
        for (index, action) in line["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .enumerate()
        {
            // A debug assertion inside the engine panics without knowing
            // which fixture it is replaying (#3583); this names it.
            let _context = PanicContext(fid, index, action);
            let next = ok(&engine.apply(current, &action.to_string()));
            assert_eq!(next["digest"], digests[index], "{fid} step {index}");
            engine.drop_state(current);
            current = next["state"].as_u64().unwrap() as u32;
            over = next["over"].clone();
            steps += 1;
        }
        assert_eq!(over, line["terminal"]["over"], "{fid} terminal");
        engine.drop_state(current);
    }
    assert_eq!(engine.live_states(), 0, "every state was dropped");
    assert!(steps > 10_000, "{steps} steps");
}

#[test]
fn undo_and_branch_are_digest_equal_to_a_fresh_replay() {
    // For a fixture with at least two legal actions at the root: apply A,
    // go back to the root id (undo), apply B. B's state must equal B applied
    // to a freshly loaded root, and A's state must be untouched by B.
    let mut engine = Engine::default();
    let mut checked = 0;
    for (fid, entry, _) in fixtures().iter().take(40) {
        // v0.113.0 (#4181): a restamped root this build cannot represent is
        // not a root (`admitted_root`).
        let Some(root) = admitted_root(&mut engine, entry) else {
            continue;
        };
        let actions = ok(&engine.legal(root))["actions"]
            .as_array()
            .unwrap()
            .clone();
        if actions.len() < 2 {
            continue;
        }
        let a = ok(&engine.apply(root, &actions[0].to_string()));
        let b = ok(&engine.apply(root, &actions[1].to_string()));
        let fresh_root = state(&engine.load(entry));
        let fresh_b = ok(&engine.apply(fresh_root, &actions[1].to_string()));
        assert_eq!(b["digest"], fresh_b["digest"], "{fid}: branch after undo");
        let a_again = ok(&engine.project(a["state"].as_u64().unwrap() as u32));
        assert_eq!(a_again["digest"], a["digest"], "{fid}: A unchanged by B");
        assert_eq!(
            ok(&engine.project(root))["digest"],
            ok(&engine.project(fresh_root))["digest"]
        );
        checked += 1;
    }
    assert!(
        checked >= 20,
        "only {checked} fixtures had two root actions"
    );
}

#[test]
fn project_text_loads_back_to_the_same_state() {
    let (_, entry, line) = fixtures().into_iter().next().unwrap();
    let mut engine = Engine::default();
    let root = state(&engine.load(&entry));
    let first = line["actions"][0].to_string();
    let next = ok(&engine.apply(root, &first));
    let text = engine.project_text(next["state"].as_u64().unwrap() as u32);
    let reloaded = ok(&engine.load(&text));
    assert_eq!(reloaded["digest"], next["digest"]);
}

#[test]
fn refusals_are_named_and_leave_state_untouched() {
    let (_, entry, _) = fixtures().into_iter().next().unwrap();
    let mut engine = Engine::default();
    assert_eq!(refusal_code(&engine.load("{not json")), "malformed_entry");
    assert_eq!(refusal_code(&engine.load("{}")), "malformed_entry");
    let root = state(&engine.load(&entry));
    assert_eq!(refusal_code(&engine.legal(root + 99)), "unknown_state");
    assert_eq!(
        refusal_code(&engine.apply(root, r#"{"kind":"fly"}"#)),
        "malformed_action"
    );
    // A uid no card has: well-formed, but the engine refuses it.
    assert_eq!(
        refusal_code(&engine.apply(root, r#"{"kind":"play","uid":999999}"#)),
        "action_refused"
    );
    assert_eq!(engine.live_states(), 1, "refused applies create no state");
    ok(&engine.drop_state(root));
    assert_eq!(refusal_code(&engine.drop_state(root)), "unknown_state");
    assert_eq!(refusal_code(&engine.project(root)), "unknown_state");
}

#[test]
fn post_fight_save_refuses_by_name() {
    let (_, entry, _) = fixtures().into_iter().next().unwrap();
    let mut engine = Engine::default();
    let root = state(&engine.load(&entry));
    let request = |room: &str| json!({"save": "{}", "room": room}).to_string();
    assert_eq!(
        refusal_code(&engine.post_fight_save(root, &request("shop"))),
        "malformed_request"
    );
    assert_eq!(
        refusal_code(&engine.post_fight_save(root + 99, &request("boss"))),
        "unknown_state"
    );
    // A fight's root is not a won fight. The per-relic witnesses are the
    // crate's `entry::post_fight` tests.
    assert_eq!(
        refusal_code(&engine.post_fight_save(root, &request("boss"))),
        "not_won"
    );
}

#[test]
fn intents_answer_for_a_loaded_state() {
    let (_, entry, _) = fixtures().into_iter().next().unwrap();
    let mut engine = Engine::default();
    let root = state(&engine.load(&entry));
    let intents = ok(&engine.intents(root));
    assert!(!intents["intents"].as_array().unwrap().is_empty());
}

/// The exact-solve corpus's authority row and its solution, via `solve`.
fn corpus_solution() -> (Value, Value) {
    let corpus: Value =
        serde_json::from_str(include_str!("../../fixtures/exact_solve_corpus_v1.json"))
            .expect("corpus parses");
    let entry = corpus["rows"][0]["entry"].clone();
    let request = json!({
        "protocol": "sts-sim-exact-solve-v1",
        "entry": entry,
        "max_turns": 4,
        "memo": true,
    });
    let response: Value = serde_json::from_str(&solve(&request.to_string())).unwrap();
    assert_eq!(response["status"], "exact", "{response}");
    (entry, response["solution"].clone())
}

#[test]
fn solve_is_the_exact_solve_v1_wire_and_replay_checks_a_claimed_line() {
    let (entry, solution) = corpus_solution();
    // A genuine line replays to its claimed digest.
    let genuine = json!({ "entry": entry, "actions": solution["actions"] });
    assert_eq!(
        ok(&replay(&genuine.to_string()))["final_digest"],
        solution["final_digest"]
    );

    // Tampering is caught by digest or refused outright, never accepted.
    let actions = solution["actions"].as_array().unwrap().clone();
    let digest_of = |actions: &[Value]| -> Option<Value> {
        let response: Value = serde_json::from_str(&replay(
            &json!({ "entry": entry, "actions": actions }).to_string(),
        ))
        .unwrap();
        response.get("ok").map(|ok| ok["final_digest"].clone())
    };
    let claimed = Some(solution["final_digest"].clone());
    assert_ne!(
        digest_of(&actions[..actions.len() - 1]),
        claimed,
        "one action short"
    );
    let mut extra = actions.clone();
    extra.push(json!({ "kind": "end" }));
    assert_ne!(digest_of(&extra), claimed, "one action too many");
    let mut wrong = actions.clone();
    wrong[0] = json!({ "kind": "end" });
    assert_ne!(digest_of(&wrong), claimed, "a different first action");

    assert_eq!(refusal_code(&replay("{}")), "malformed_request");
    // The solve wire refuses malformed input as a response, never a panic.
    let malformed: Value = serde_json::from_str(&solve("{not json")).unwrap();
    assert_eq!(malformed["status"], "refused");
}

/// #3419: `search` answers with the `sts-sim search` report, its best line
/// replays to the digest it reports, and a capped search is deterministic.
#[test]
fn search_is_the_cli_report_and_its_line_replays() {
    let (entry, exact) = corpus_solution();
    for mode in ["uct", "random"] {
        let request = json!({
            "entry": entry, "mode": mode, "seed": 2, "seconds": 600.0,
            "max_turns": 4, "max_playouts": 300,
        });
        let report = ok(&search(&request.to_string()));
        assert_eq!(report["mode"], mode);
        assert_eq!(report["playouts"], json!(300));
        assert_eq!(report["max_turns"], json!(4));
        let best = &report["best"];
        assert_eq!(best["won"], json!(true), "{mode}: {best}");
        // An achieved line is never above the proven optimum.
        assert!(best["combat_hp"].as_i64() <= exact["objective"][1].as_i64());
        let replayed = json!({ "entry": entry, "actions": best["actions"] });
        assert_eq!(
            ok(&replay(&replayed.to_string()))["final_digest"],
            best["final_digest"]
        );
        assert_eq!(ok(&search(&request.to_string()))["best"], *best);

        let mut none = request.clone();
        none["max_playouts"] = json!(0);
        assert_eq!(ok(&search(&none.to_string()))["best"], Value::Null);
    }
    let bad = json!({
        "entry": entry, "mode": "minimax", "seed": 2, "seconds": 1.0, "max_turns": 4,
    });
    assert_eq!(refusal_code(&search(&bad.to_string())), "search_refused");
    assert_eq!(refusal_code(&search("{}")), "malformed_request");
}

#[test]
fn solve_honours_the_memo_budget() {
    let corpus: Value =
        serde_json::from_str(include_str!("../../fixtures/exact_solve_corpus_v1.json")).unwrap();
    let request = json!({
        "protocol": "sts-sim-exact-solve-v1",
        "entry": corpus["rows"][0]["entry"],
        "max_turns": 1,
        "memo": true,
        "memo_budget_bytes": 0,
    });
    let response: Value = serde_json::from_str(&solve(&request.to_string())).unwrap();
    assert_eq!(response["status"], "exact");
    assert_eq!(response["telemetry"]["memo_budget_reached"], json!(true));
    assert_eq!(response["telemetry"]["memo_bytes"], json!(0));
}

/// #3471: `entry` answers byte for byte what `sts-sim entry` prints, for the
/// committed save/capture pair, in every mode the census uses.
#[test]
fn entry_is_byte_identical_to_the_cli() {
    let fixtures =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fixtures/capture_run_pair_v1");
    let meta: Value =
        serde_json::from_str(&std::fs::read_to_string(fixtures.join("pair.json")).unwrap())
            .unwrap();
    let encounter = meta["encounter_id"].as_str().unwrap();
    let node_type = meta["node_type"].as_str().unwrap();
    let mut rooted = 0;
    for (flag, field, file) in [
        ("--save", "save", "save.json"),
        ("--capture-run", "capture_run", "capture_run.json"),
    ] {
        let path = fixtures.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        for (opening, checkpoints) in [(false, false), (true, false), (true, true)] {
            let mut argv: Vec<String> = [
                "--build",
                "v0.115.0",
                flag,
                path.to_str().unwrap(),
                "--encounter",
                encounter,
                "--node-type",
                node_type,
            ]
            .iter()
            .map(|item| (*item).to_owned())
            .collect();
            if opening {
                argv.push("--opening".to_owned());
            }
            if checkpoints {
                argv.push("--native-checkpoints".to_owned());
            }
            let cli = sts_sim::entry::cli::main(&argv).expect("the CLI accepts these flags");
            let mut request = json!({
                "build": "v0.115.0",
                field: text,
                "encounter": encounter,
                "node_type": node_type,
            });
            if opening {
                request["opening"] = json!(true);
            }
            if checkpoints {
                request["native_checkpoints"] = json!(true);
            }
            let wasm_api = sts_sim_wasm::entry(&request.to_string());
            assert_eq!(
                wasm_api, cli,
                "{flag} opening={opening} checkpoints={checkpoints}"
            );
            if opening && !checkpoints {
                // The rooted document is load's input, verbatim.
                let mut engine = Engine::default();
                ok(&engine.load(&wasm_api));
                rooted += 1;
            }
        }
    }
    assert_eq!(rooted, 2, "both inputs root and load");
}

#[test]
fn entry_refuses_argv_shaped_mistakes_by_name() {
    let save = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fixtures/capture_run_pair_v1/save.json"),
    )
    .unwrap();
    for (request, code) in [
        (json!({ "save": save }), "malformed_request"),
        (
            json!({ "build": "v0.110.1", "save": save }),
            "unadmitted_build",
        ),
        (json!({ "build": "v0.115.0" }), "missing_input"),
        (
            json!({ "build": "v0.115.0", "save": save, "capture_run": save }),
            "conflicting_inputs",
        ),
        (
            json!({ "build": "v0.115.0", "save": save, "native_checkpoints": true }),
            "native_checkpoints_need_an_opening",
        ),
        (
            json!({ "build": "v0.115.0", "save": save, "mcr": "x" }),
            "malformed_request",
        ),
    ] {
        assert_eq!(
            refusal_code(&sts_sim_wasm::entry(&request.to_string())),
            code,
            "{request}"
        );
    }
    // A save that is not a save is an entry refusal document, not a panic.
    let answer: Value = serde_json::from_str(&sts_sim_wasm::entry(
        r#"{"build":"v0.115.0","save":"{}","opening":true}"#,
    ))
    .unwrap();
    assert!(
        answer.get("refusal").is_some() || answer.get("opening").is_some(),
        "{answer}"
    );
}

/// #1139: a leave-one-out root is byte for byte the root of the same save
/// with that item edited out of it, for every relic the committed save holds
/// and for a card, so `without` rebuilds the opening rather than patching it.
#[test]
fn without_is_the_root_of_the_save_without_the_item() {
    let fixtures =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fixtures/capture_run_pair_v1");
    let meta: Value =
        serde_json::from_str(&std::fs::read_to_string(fixtures.join("pair.json")).unwrap())
            .unwrap();
    let text = std::fs::read_to_string(fixtures.join("save.json")).unwrap();
    let save: Value = serde_json::from_str(&text).unwrap();
    let request = |save: &str, without: Option<Value>| {
        let mut request = json!({
            "build": "v0.115.0",
            "save": save,
            "encounter": meta["encounter_id"],
            "node_type": meta["node_type"],
            "opening": true,
        });
        if let Some(without) = without {
            request["without"] = without;
        }
        sts_sim_wasm::entry(&request.to_string())
    };
    let full = request(&text, None);
    let schema = |answer: &str| serde_json::from_str::<Value>(answer).unwrap()["schema"].clone();
    assert_eq!(schema(&full), json!("sts-sim-canonical-v2"));

    let relics = save["players"][0]["relics"].as_array().unwrap().clone();
    assert!(relics.len() > 10);
    let mut rooted = 0;
    for (index, relic) in relics.iter().enumerate() {
        let id = relic["id"].as_str().unwrap();
        let mut edited = save.clone();
        edited["players"][0]["relics"]
            .as_array_mut()
            .unwrap()
            .remove(index);
        let expected = request(&edited.to_string(), None);
        let answer = request(&text, Some(json!({ "relic": id })));
        assert_eq!(answer, expected, "without {id}");
        assert_ne!(answer, full, "{id} is not left out");
        if schema(&answer) == json!("sts-sim-canonical-v2") {
            ok(&Engine::default().load(&answer));
            rooted += 1;
        }
    }
    assert!(rooted > 10, "most single-relic omissions root ({rooted})");

    // Three unupgraded Strikes and two Strikes' worth of Defy: the last
    // matching row is the one left out.
    let deck = save["players"][0]["deck"].as_array().unwrap();
    for (id, upgrade_level) in [
        ("CARD.STRIKE_NECROBINDER", 0),
        ("CARD.DEFY", 0),
        ("CARD.SOW", 1),
    ] {
        let index = deck
            .iter()
            .rposition(|card| {
                card["id"] == json!(id)
                    && card["current_upgrade_level"].as_i64().unwrap_or(0) == upgrade_level
            })
            .unwrap();
        let mut edited = save.clone();
        edited["players"][0]["deck"]
            .as_array_mut()
            .unwrap()
            .remove(index);
        let without = json!({ "card": { "id": id, "upgrade_level": upgrade_level } });
        let answer = request(&text, Some(without));
        assert_eq!(answer, request(&edited.to_string(), None), "without {id}");
        assert_eq!(schema(&answer), json!("sts-sim-canonical-v2"), "{answer}");
    }
}

#[test]
fn without_refuses_by_name() {
    let save = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fixtures/capture_run_pair_v1/save.json"),
    )
    .unwrap();
    let base = json!({ "build": "v0.115.0", "save": save, "opening": true });
    let with = |without: Value| {
        let mut request = base.clone();
        request["without"] = without;
        request
    };
    for (request, code) in [
        (
            json!({ "build": "v0.115.0", "save": save, "without": { "relic": "RELIC.PENDULUM" } }),
            "without_needs_a_plain_opening",
        ),
        (with(json!({ "potion": "POTION.X" })), "malformed_request"),
    ] {
        assert_eq!(
            refusal_code(&sts_sim_wasm::entry(&request.to_string())),
            code,
            "{request}"
        );
    }
    for (without, class) in [
        (json!({ "relic": "RELIC.VAJRA" }), "omitted_relic_not_held"),
        (
            json!({ "card": { "id": "CARD.BASH", "upgrade_level": 0 } }),
            "omitted_card_not_in_deck",
        ),
        (
            json!({ "card": { "id": "CARD.SOW", "upgrade_level": 0 } }),
            "omitted_card_not_in_deck",
        ),
    ] {
        let answer: Value =
            serde_json::from_str(&sts_sim_wasm::entry(&with(without.clone()).to_string())).unwrap();
        assert_eq!(answer["refusal_class"], json!(class), "{without}");
    }
}

/// The two committed captures that pair with an eval fixture (#3578):
/// (capture under python/testdata, fixture id).
///
/// v0.113.0 (#4181): both are v0.111.0 captures, under that build's
/// python/testdata (`older_capture`).
const RECORDED_PAIRS: [(&str, &str); 2] = [
    ("6P96T755CNZ3_mawler_win.mcr", "f04442cd475cdc72"),
    ("YLVVPKPH1MTW_f33_the_insatiable.mcr", "fc78829c88941121"),
];

/// A capture of an older build (v0.108.0 through v0.111.0), which this
/// build's decoder refuses.
fn older_capture(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../v0.111.0/python/testdata")
            .join(name),
    )
    .unwrap()
}

/// This build's committed capture (`tests/mcr_decode.rs`): Sean's first Fool
/// run, act 2.
const FOOL_CAPTURE: &str = "FVU6WX3WT7KS_a2_fool_first.mcr";

fn capture(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/testdata")
            .join(name),
    )
    .unwrap()
}

/// v0.113.0 (#4181): replay parity of a v0.111.0 capture against its
/// fixture's recorded line, which a v0.113.0 engine does not reproduce.
#[test]
#[ignore = "v0.111.0 capture: awaits v0.113.0 eval fixtures (#4182)"]
fn recorded_line_resolves_a_capture_to_its_fixtures_line() {
    for (name, id) in RECORDED_PAIRS {
        let dir = eval_dir().join("fights").join(id);
        let entry = fixture_entry(id);
        let expected: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("human_line.json")).unwrap())
                .unwrap();
        let mcr = older_capture(name);
        let line = ok(&sts_sim_wasm::recorded_line(&entry, &mcr, 2048));
        for key in ["actions", "step_digests", "terminal"] {
            assert_eq!(line[key], expected[key], "{name}: {key}");
        }
        // No budget (0) answers the same; a budget of one selection answer
        // changes nothing for a line with no large selection.
        assert_eq!(ok(&sts_sim_wasm::recorded_line(&entry, &mcr, 0)), line);
    }
}

/// v0.113.0 (#4181): the entry is the Mawler fixture's, restamped; the
/// capture is this build's (`FOOL_CAPTURE`), which records another fight, and
/// the v0.111.0 captures are the other-build witnesses.
#[test]
fn recorded_line_refuses_by_name() {
    let (name, id) = RECORDED_PAIRS[0];
    let entry = fixture_entry(id);
    let mcr = capture(FOOL_CAPTURE);
    assert_eq!(
        refusal_code(&sts_sim_wasm::recorded_line("{not json", &mcr, 0)),
        "malformed_entry"
    );
    assert_eq!(
        refusal_code(&sts_sim_wasm::recorded_line(&entry, &[], 0)),
        "truncated_replay"
    );
    // Another build's capture (the fixture's own, and the newest v0.111.0
    // one), and another fight's.
    for other_build in [name, "latest.mcr"] {
        assert_eq!(
            refusal_code(&sts_sim_wasm::recorded_line(
                &entry,
                &older_capture(other_build),
                0
            )),
            "unsupported_replay_build",
            "{other_build}"
        );
    }
    // v0.115.0: `FOOL_CAPTURE` (v0.113.0) is another build's capture too.
    // The "another fight's capture" refusal (`entry_deal`) needs a v0.115.0
    // capture of a different fight; it returns when one is committed.
    assert_eq!(
        refusal_code(&sts_sim_wasm::recorded_line(&entry, &mcr, 0)),
        "unsupported_replay_build",
        "the v0.113.0 capture"
    );
}

/// v0.113.0 (#4181) read this build's committed capture (`FOOL_CAPTURE`).
/// On v0.115.0 that capture is another build's (its modelIdHash 0x6834a6a5
/// is not this build's 0x20b31905), so the same-build summary waits for a
/// v0.115.0 capture; `capture_summary_refuses_other_builds_and_malformed`
/// keeps the refusals running.
#[test]
#[ignore = "no v0.115.0 capture yet: needs a pinned fixture of this build"]
fn capture_summary_names_the_fight_a_capture_records() {
    let summary = ok(&sts_sim_wasm::capture_summary(&capture(FOOL_CAPTURE)));
    // The capture's own header: it was recorded on v0.113.0.
    assert_eq!(summary["version"], "v0.113.0");
    assert_eq!(summary["seed"], "FVU6WX3WT7KS");
    assert_eq!(summary["players"], 1);
    assert!(summary["history_depth"].is_u64(), "{summary}");
    assert!(summary["history_depth_issue"].is_null());
    assert!(summary["start_time"].is_i64());
    // v0.113.0 (#4181): this capture records an act-2 elite, the Entomancer.
    assert_eq!(summary["monsters"], json!(["ENTOMANCER"]));
    // The act's pools name the next elite fight: the one being fought.
    assert_eq!(
        summary["selected_encounter"]["elite"],
        "ENCOUNTER.ENTOMANCER_ELITE"
    );
    assert!(summary["events"].as_u64().unwrap() > 0);
}

/// v0.115.0: every committed capture is another build's, `FOOL_CAPTURE`
/// (v0.113.0) included, and they all refuse by name; junk and empty input
/// refuse as malformed.
#[test]
fn capture_summary_refuses_other_builds_and_malformed() {
    for other_build in [RECORDED_PAIRS[0].0, "latest.mcr"] {
        assert_eq!(
            refusal_code(&sts_sim_wasm::capture_summary(&older_capture(other_build))),
            "unsupported_replay_build",
            "{other_build}"
        );
    }
    assert_eq!(
        refusal_code(&sts_sim_wasm::capture_summary(&capture(FOOL_CAPTURE))),
        "unsupported_replay_build",
        "the v0.113.0 capture"
    );
    // Four bytes cannot hold the header's first string.
    assert_eq!(
        refusal_code(&sts_sim_wasm::capture_summary(b"junk")),
        "malformed_replay"
    );
    assert_eq!(
        refusal_code(&sts_sim_wasm::capture_summary(&[])),
        "truncated_replay"
    );
}

/// `selected_uids` (the review's wording for a choice): every recorded
/// `select` in the fixture tree decodes, a `card_uid` answer names exactly
/// its card, and any other action names none.
#[test]
fn selected_uids_decodes_every_fixture_selection() {
    let mut engine = Engine::default();
    let (mut selects, mut physical, mut others) = (0, 0, 0);
    for (fid, entry, line) in &fixtures() {
        let Some(mut current) = admitted_root(&mut engine, entry) else {
            continue;
        };
        for action in line["actions"].as_array().expect("actions") {
            let text = action.to_string();
            // v0.113.0 (#4181): the lines were recorded at v0.111.0, and the
            // child-Rng `UnstableShuffle` moves every draw after the first
            // reshuffle, so a line may stop being legal here. Each is walked
            // up to its first refused action (as `tests/owned_step.rs`); the
            // full-line claim waits for v0.113.0 eval fixtures (#4182).
            let applied = engine.apply(current, &text);
            if serde_json::from_str::<Value>(&applied).unwrap()["refusal"]["code"]
                == "action_refused"
            {
                break;
            }
            let next = ok(&applied);
            let named = ok(&engine.selected_uids(current, &text));
            if action["kind"] == "select" {
                selects += 1;
                if let Some(uids) = named["uids"].as_array() {
                    physical += 1;
                    assert!(
                        !uids.is_empty() || action["answer"]["kind"] == "option_index",
                        "{fid}"
                    );
                    if action["answer"]["kind"] == "card_uid" {
                        assert_eq!(named["uids"], json!([action["answer"]["uid"]]), "{fid}");
                    }
                }
            } else {
                others += 1;
                assert!(named["uids"].is_null(), "{fid}: {text} names no selection");
            }
            engine.drop_state(current);
            current = next["state"].as_u64().unwrap() as u32;
        }
        engine.drop_state(current);
    }
    assert!(selects > 100, "{selects} recorded selections");
    assert!(physical > 50, "{physical} of them name physical cards");
    // v0.113.0 (#4181): 6_000, not 10_000. The lines are walked only to
    // their first refused action (above), which leaves 6,627 non-select
    // actions of the admitted roots' lines (352 selects, 278 physical).
    assert!(others > 6_000, "{others} other actions");
    assert_eq!(
        refusal_code(&engine.selected_uids(999_999, r#"{"kind":"end"}"#)),
        "unknown_state"
    );
    let root = state(&engine.load(&fixtures()[0].1));
    assert_eq!(
        refusal_code(&engine.selected_uids(root, "{")),
        "malformed_action"
    );
}

/// A potion holdback reaches the browser search as it reaches the command
/// line: the reported line obeys it, the report names it, and a held slot the
/// entry belt cannot honour is refused.
#[test]
fn search_honours_a_potion_holdback() {
    // The Mawler fixture enters with one potion, in belt slot 0.
    // v0.113.0 (#4181): restamped, as a root only.
    let entry: Value = serde_json::from_str(&fixture_entry("f04442cd475cdc72")).unwrap();
    assert!(entry["player"]["potion_slots"][0].is_string());
    assert!(entry["player"]["potion_slots"][1].is_null());
    let request = |extra: Value| {
        let mut request = json!({
            "entry": entry, "mode": "uct", "seed": 2, "seconds": 600.0,
            "max_turns": 20, "max_playouts": 200,
        });
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        request.to_string()
    };
    let drinks = |report: &Value| -> Vec<Value> {
        report["best"]["actions"]
            .as_array()
            .map(|actions| {
                actions
                    .iter()
                    .filter(|action| action["kind"] == "potion")
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    };
    let plain = ok(&search(&request(json!({}))));
    assert!(plain.get("potion_limit").is_none());

    let none = ok(&search(&request(json!({ "max_potions": 0 }))));
    assert_eq!(
        none["potion_limit"],
        json!({ "max_drinks": 0, "held_slots": [] })
    );
    assert!(drinks(&none).is_empty());

    let held = ok(&search(&request(json!({ "hold_slots": [0] }))));
    assert_eq!(
        held["potion_limit"],
        json!({ "max_drinks": null, "held_slots": [0] })
    );
    assert!(drinks(&held).iter().all(|drink| drink["slot"] != json!(0)));

    for bad in [
        json!({ "hold_slots": [1] }),
        json!({ "hold_slots": [0, 0] }),
        json!({ "hold_slots": [64] }),
    ] {
        let answer: Value = serde_json::from_str(&search(&request(bad.clone()))).unwrap();
        assert_eq!(answer["refusal"]["code"], "search_refused", "{bad}");
    }
}

/// The run objective (#4077) reaches the browser search: the report names it
/// with its resolved baseline and the best line's value, a request without
/// one reports neither, and a malformed one is refused.
#[test]
fn search_takes_a_run_objective() {
    // A Silent with Brightest Flame in hand, at 47 of 54 HP.
    // v0.113.0 (#4181): restamped, as a root only.
    let entry: Value = serde_json::from_str(&fixture_entry("fabfce8e9cef1e2e")).unwrap();
    let request = |extra: Value| {
        let mut request = json!({
            "entry": entry, "mode": "uct", "seed": 1, "seconds": 600.0,
            "max_turns": 20, "max_playouts": 300,
        });
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        request.to_string()
    };
    let plain = ok(&search(&request(json!({}))));
    assert!(plain.get("objective").is_none());
    assert!(plain["best"].get("objective").is_none());

    let objective = json!({ "max_hp": 2.0, "gold": 0.1, "quest": { "genetic_algorithm": 1.0 } });
    let scored = ok(&search(&request(json!({ "objective": objective }))));
    assert_eq!(scored["objective"]["max_hp"], json!(2.0));
    assert_eq!(scored["objective"]["quest"]["the_scythe"], json!(0.0));
    assert_eq!(
        scored["objective"]["baseline"]["max_hp"],
        entry["player"]["max_hp"]
    );
    assert_eq!(
        scored["objective"]["baseline"]["gold"],
        entry["player"]["gold"]
    );
    let best = &scored["best"];
    let max_hp_change = best["objective"]["permanents"]["max_hp"].as_i64().unwrap()
        - entry["player"]["max_hp"].as_i64().unwrap();
    assert_eq!(
        best["objective"]["value"].as_f64().unwrap(),
        best["combat_hp"].as_f64().unwrap() + 2.0 * max_hp_change as f64
    );

    assert_eq!(
        refusal_code(&search(&request(json!({ "objective": { "hp": 1.0 } })))),
        "malformed_request"
    );
    assert_eq!(
        refusal_code(&search(&request(json!({ "objective": {
            "max_hp": 2.0,
            "baseline": { "max_hp": 0, "gold": 0 },
        } })))),
        "search_refused"
    );
}

/// `ismcts` ranks a live state's legal moves (#3436): every root action it
/// reports is legal there, the visits add up to the iterations, a seed
/// repeats, and the state is left as it was.
#[test]
fn ismcts_ranks_a_live_states_legal_moves() {
    let (_, entry, _) = fixtures().into_iter().next().expect("a fixture");
    let mut engine = Engine::default();
    let root = state(&engine.load(&entry));
    let legal: Vec<Value> = ok(&engine.legal(root))["actions"]
        .as_array()
        .expect("actions")
        .clone();
    let request = r#"{"iterations": 400, "seed": 7, "max_turns": 20}"#;
    let report = ok(&engine.ismcts(root, request));
    assert_eq!(report["iterations"], 400);
    let rows = report["root"].as_array().expect("root rows");
    assert!(!rows.is_empty());
    let visits: u64 = rows.iter().map(|row| row["visits"].as_u64().unwrap()).sum();
    assert_eq!(visits, 400);
    for row in rows {
        assert!(
            legal.contains(&row["action"]),
            "{} is not legal",
            row["action"]
        );
        let rate = row["win_rate"].as_f64().unwrap();
        assert!((0.0..=1.0).contains(&rate));
    }
    assert!(legal.contains(&report["recommended"]));
    assert_eq!(
        engine.ismcts(root, request),
        engine.ismcts(root, request),
        "a seed repeats"
    );
    assert_eq!(
        ok(&engine.legal(root))["actions"].as_array().unwrap(),
        &legal
    );

    assert_eq!(
        refusal_code(&engine.ismcts(root, r#"{"iterations": 0, "seed": 1}"#)),
        "malformed_request"
    );
    assert_eq!(
        refusal_code(&engine.ismcts(root, r#"{"iterations": 10}"#)),
        "malformed_request"
    );
    assert_eq!(
        refusal_code(&engine.ismcts(root, r#"{"iterations": 10, "seed": 1, "x": 1}"#)),
        "malformed_request"
    );
    assert_eq!(
        refusal_code(&engine.ismcts(9_999, r#"{"iterations": 10, "seed": 1}"#)),
        "unknown_state"
    );
}

/// `load_policy`, policy selection, `max_millis`, potion holdback, and
/// closed-loop `play_hidden` (#4354 / #4355): world 0's actions replay
/// cleanly on the live state, holdback forbids drinking, and errors refuse
/// by name.
#[test]
fn ismcts_policy_and_play_hidden_work_end_to_end() {
    let (_, entry, _) = fixtures().into_iter().next().expect("a fixture");
    let mut engine = Engine::default();
    let root = state(&engine.load(&entry));

    // Requesting neural before loading weights refuses cleanly.
    assert_eq!(
        refusal_code(&engine.ismcts(root, r#"{"iterations": 50, "seed": 1, "policy": "neural"}"#)),
        "policy_not_loaded"
    );
    assert_eq!(
        refusal_code(&engine.load_policy("{bad json")),
        "malformed_policy"
    );

    // Load dummy neural weights via `NeuralWeights::dummy_for_test()`.
    let dummy_json =
        serde_json::to_string(&sts_sim::ismcts_policy::NeuralWeights::dummy_for_test()).unwrap();
    assert_eq!(ok(&engine.load_policy(&dummy_json))["loaded"], true);

    // Also verify v4 (108-dim holdback + character-mechanics) weights load and
    // run through `ismcts` and `play_hidden`.
    let dummy_v4_json =
        serde_json::to_string(&sts_sim::ismcts_policy::NeuralWeights::dummy_v4_for_test()).unwrap();
    assert_eq!(ok(&engine.load_policy(&dummy_v4_json))["loaded"], true);

    for policy in ["uniform", "heuristic", "neural"] {
        let req = format!(
            r#"{{"iterations": 120, "seed": 7, "max_turns": 20, "max_potions": 0, "policy": "{policy}"}}"#
        );
        let rep = ok(&engine.ismcts(root, &req));
        assert_eq!(rep["policy"], policy);
        assert!(
            rep["root"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["action"]["kind"] != "potion"),
            "{policy}: max_potions=0 must forbid UsePotion"
        );
    }

    // Closed-loop hidden-info play across 2 worlds (world 0 = true fight).
    let played = ok(&engine.play_hidden(
        root,
        r#"{"iterations": 80, "seed": 7, "max_turns": 20, "max_potions": 0, "policy": "neural", "worlds": 2}"#,
    ));
    assert_eq!(played["policy"], "neural");
    assert_eq!(played["worlds"].as_array().unwrap().len(), 2);
    assert_eq!(played["summary"]["played"], 2);
    assert_eq!(played["summary"]["mean_potions"], 0.0);

    // Every action in true_world.actions replays cleanly through `engine.apply`.
    let tw = &played["true_world"];
    assert_eq!(tw["status"], "played");
    assert_eq!(tw["potions_used"], 0);
    let mut cur = root;
    for action in tw["actions"].as_array().unwrap() {
        assert_ne!(action["kind"], "potion", "max_potions=0 honored in line");
        let step = ok(&engine.apply(cur, &action.to_string()));
        cur = step["state"].as_u64().unwrap() as u32;
    }

    // Invalid worlds / unknown policy refuse cleanly.
    assert_eq!(
        refusal_code(&engine.play_hidden(root, r#"{"iterations": 50, "seed": 1, "worlds": 0}"#)),
        "malformed_request"
    );
    assert_eq!(
        refusal_code(&engine.play_hidden(root, r#"{"iterations": 50, "seed": 1, "worlds": 33}"#)),
        "malformed_request"
    );
    assert_eq!(
        refusal_code(
            &engine.play_hidden(root, r#"{"iterations": 50, "seed": 1, "policy": "bogus"}"#)
        ),
        "malformed_request"
    );

    // Two-phase turning-point review over true_world's own replayed actions.
    let review_req = json!({
        "actions": tw["actions"],
        "seed": 7,
        "max_turns": 20,
        "phase1_iterations": 60,
        "phase2_iterations": 60,
        "phase2_worlds": 2,
        "max_candidates": 2,
        "policy": "heuristic",
    });
    let review = ok(&engine.review_hidden(root, &review_req.to_string()));
    assert_eq!(review["policy"], "heuristic");
    assert_eq!(
        review["total_steps"].as_u64().unwrap() as usize,
        tw["actions"].as_array().unwrap().len()
    );
    assert!(review["turning_points"].is_array());
    assert_eq!(
        refusal_code(&engine.review_hidden(root, r#"{"actions": []}"#)),
        "empty_replay"
    );

    // #4411 / #4412: play_hidden reports revive telemetry, and potion_hp_costs
    // validates slots across ismcts, play_hidden, and search.
    assert_eq!(tw["revives_used"], 0);
    assert_eq!(tw["lizard_tail_used"], false);
    assert_eq!(tw["fairies_used"], 0);
    assert_eq!(played["summary"]["revives_used"], 0);
    assert_eq!(
        refusal_code(&engine.ismcts(
            root,
            r#"{"iterations": 50, "seed": 1, "potion_hp_costs": [-5.0]}"#
        )),
        "ismcts_refused"
    );
    assert_eq!(
        refusal_code(&engine.play_hidden(
            root,
            r#"{"iterations": 50, "seed": 1, "potion_hp_costs": [-5.0]}"#
        )),
        "ismcts_refused"
    );
    let mut doc: Value = serde_json::from_str(&entry).unwrap();
    doc["player"]["potion_slots"] = json!(["BLOCK_POTION", null, null]);
    doc["player"]["potions"] = json!(["BLOCK_POTION"]);
    let potion_root = state(&engine.load(&doc.to_string()));
    let priced_play = ok(&engine.play_hidden(
        potion_root,
        r#"{"iterations": 60, "seed": 7, "max_turns": 20, "potion_hp_costs": [7.0, 0.0, 0.0], "policy": "heuristic", "worlds": 1}"#,
    ));
    assert_eq!(priced_play["true_world"]["status"], "played");
    assert!(priced_play["true_world"]["potion_hp_cost"].is_f64());
    assert!(priced_play["true_world"]["net_hp"].is_f64());
    let priced_search = ok(&search(
        &json!({
            "entry": doc,
            "mode": "uct",
            "seed": 7,
            "seconds": 0.05,
            "max_turns": 20,
            "max_playouts": 60,
            "potion_hp_costs": [7.0, 0.0, 0.0],
        })
        .to_string(),
    ));
    assert_eq!(priced_search["potion_hp_costs"], json!([7.0, 0.0, 0.0]));
    assert_eq!(
        refusal_code(
            &engine.review_hidden(root, r#"{"actions": [{"kind": "play", "uid": 999999}]}"#)
        ),
        "illegal_human_action"
    );
}

/// Binary `ETW1` Entity Transformer loading, `i8->f32` dequantization, and
/// Root-Only / Top-K Hybrid execution across `ismcts`, `play_hidden`, and
/// `review_hidden` (#4435).
#[test]
fn load_entity_policy_and_root_hybrid_work_end_to_end() {
    let (_, entry, _) = fixtures().into_iter().next().expect("a fixture");
    let mut engine = Engine::default();
    let root = state(&engine.load(&entry));

    // Malformed / non-ETW1 bytes refuse cleanly without poisoning engine state.
    assert_eq!(
        refusal_code(&engine.load_entity_policy(b"not-etw1")),
        "malformed_policy"
    );
    assert_eq!(
        refusal_code(&engine.ismcts(root, r#"{"iterations": 30, "seed": 1, "policy": "neural"}"#)),
        "policy_not_loaded"
    );

    // Load a small quantized i8 ETW1 model on its own -> standalone Entity works.
    let et_bytes =
        sts_sim::entity_policy::EntityTransformerWeights::deterministic_test_weights(32, 1, 2, 64)
            .quantize_i8()
            .to_bytes();
    let loaded_et = ok(&engine.load_entity_policy(&et_bytes));
    assert_eq!(loaded_et["loaded"], true);
    assert_eq!(loaded_et["d_model"], 32);
    assert_eq!(loaded_et["n_layers"], 1);
    assert!(loaded_et["params"].as_u64().unwrap() > 0);

    let solo_ismcts = ok(&engine.ismcts(
        root,
        r#"{"iterations": 20, "seed": 7, "max_turns": 20, "policy": "neural"}"#,
    ));
    assert_eq!(solo_ismcts["policy"], "neural");
    assert!(!solo_ismcts["root"].as_array().unwrap().is_empty());

    // Pair with v7 NeuralWeights -> RootHybridPolicy activates automatically.
    let v7_json =
        serde_json::to_string(&sts_sim::ismcts_policy::NeuralWeights::dummy_v4_for_test()).unwrap();
    assert_eq!(ok(&engine.load_policy(&v7_json))["loaded"], true);

    for k_clause in [
        "",
        r#", "hybrid_et_evals": 1"#,
        r#", "hybrid_et_evals": 4"#,
        r#", "hybrid_et_evals": 0"#,
    ] {
        let req = format!(
            r#"{{"iterations": 40, "seed": 7, "max_turns": 20, "max_potions": 0, "policy": "neural"{k_clause}}}"#
        );
        let rep = ok(&engine.ismcts(root, &req));
        assert_eq!(rep["policy"], "neural");
        assert!(!rep["root"].as_array().unwrap().is_empty());
    }

    // Closed-loop play_hidden + two-phase review_hidden run cleanly in hybrid mode
    // and preserve exact replayable true_world actions.
    let played = ok(&engine.play_hidden(
        root,
        r#"{"iterations": 40, "seed": 7, "max_turns": 20, "max_potions": 0, "policy": "neural", "worlds": 2, "hybrid_et_evals": 1}"#,
    ));
    assert_eq!(played["policy"], "neural");
    assert_eq!(played["summary"]["played"], 2);
    let tw = &played["true_world"];
    assert_eq!(tw["status"], "played");
    let mut cur = root;
    for action in tw["actions"].as_array().unwrap() {
        let step = ok(&engine.apply(cur, &action.to_string()));
        cur = step["state"].as_u64().unwrap() as u32;
    }

    let review_req = json!({
        "actions": tw["actions"],
        "seed": 7,
        "max_turns": 20,
        "phase1_iterations": 30,
        "phase2_iterations": 30,
        "phase2_worlds": 2,
        "max_candidates": 2,
        "policy": "neural",
        "hybrid_et_evals": 1,
    });
    let review = ok(&engine.review_hidden(root, &review_req.to_string()));
    assert_eq!(review["policy"], "neural");
}

#[test]
fn play_hidden_defaults_prune_dominated_order_true_and_honors_override() {
    let (_, entry, _) = fixtures().into_iter().next().expect("a fixture");
    let mut doc: Value = serde_json::from_str(&entry).expect("fixture JSON");
    doc["monsters"] = json!([{
        "hp": 19,
        "kind": "BYGONE_EFFIGY",
        "max_hp": 127,
    }]);
    doc["piles"] = json!({
        "discard": [],
        "draw": [],
        "hand": [
            { "id": "STRIKE_NECROBINDER", "uid": 10, "upgrade": 0 },
            { "id": "SOW", "uid": 11, "upgrade": 0 },
        ],
    });
    let player = doc["player"].as_object_mut().expect("player object");
    player.insert("hp".into(), json!(60));
    player.insert("max_hp".into(), json!(70));
    player.remove("energy");
    player.remove("block");
    player.remove("powers");
    player.remove("relics");
    player.remove("potions");
    let doc_json = doc.to_string();

    let mut engine = Engine::default();
    let root = state(&engine.load(&doc_json));

    // With `prune_dominated_order` defaulted to `true` in `play_hidden` (and
    // `detect_lethal: false`), `Sow -> Strike` is pruned so play_hidden finds
    // the 19-damage Turn-1 kill `Strike -> Sow` (6 + 13 = 19) even at tiny budget.
    let played = ok(&engine.play_hidden(
        root,
        r#"{"iterations": 60, "seed": 7, "max_turns": 5, "worlds": 1, "detect_lethal": false}"#,
    ));
    let tw = &played["true_world"];
    assert_eq!(tw["status"], "played");
    assert_eq!(tw["won"], true);
    let actions = tw["actions"].as_array().unwrap();
    assert_eq!(actions.len(), 2, "expected 2-card Turn-1 kill: {actions:?}");
    assert_eq!(actions[0]["uid"], 10, "Strike must be played first");
    assert_eq!(actions[1]["uid"], 11, "Sow must be played second");

    // Explicit `prune_dominated_order: false` override is accepted cleanly.
    let override_off = ok(&engine.play_hidden(
        root,
        r#"{"iterations": 60, "seed": 7, "max_turns": 5, "worlds": 1, "detect_lethal": false, "prune_dominated_order": false}"#,
    ));
    assert_eq!(override_off["true_world"]["status"], "played");
}

#[test]
fn forecast_turn0_evaluates_loaded_etw2_with_quantiles_and_refuses_without_weights() {
    let (_, entry, _) = fixtures()
        .into_iter()
        .find(|(_, e, _)| admitted_root(&mut Engine::default(), e).is_some())
        .expect("an admitted fixture");

    let mut engine = Engine::default();
    let root = state(&engine.load(&entry));

    assert_eq!(
        refusal_code(&engine.forecast_turn0(root, "{}")),
        "no_entity_policy"
    );
    assert_eq!(
        refusal_code(&engine.forecast_turn0(999, "{}")),
        "unknown_state"
    );

    let etw2 =
        sts_sim::entity_policy::EntityTransformerWeights::deterministic_test_weights(32, 1, 2, 64);
    let bytes = etw2.to_bytes();
    let loaded = ok(&engine.load_entity_policy(&bytes));
    assert_eq!(loaded["loaded"], true);
    assert_eq!(loaded["schema_version"], 2);
    assert_eq!(
        loaded["hist_bins"],
        sts_sim::entity_policy::DEFAULT_HIST_BINS as u64
    );

    let fc1 = ok(&engine.forecast_turn0(root, r#"{"max_potions": 0}"#));
    let fc2 = ok(&engine.forecast_turn0(root, r#"{"max_potions": 0}"#));
    assert_eq!(fc1, fc2, "Turn-0 pre-draw forecast must be deterministic");
    assert_eq!(fc1["has_hist"], true);
    assert_eq!(fc1["schema_version"], 2);
    let wp = fc1["win_prob"].as_f64().unwrap();
    assert!((0.0..=1.0).contains(&wp), "win_prob in [0,1]: {wp}");
    let p10 = fc1["p10_hp_loss"].as_f64().unwrap();
    let p50 = fc1["p50_hp_loss"].as_f64().unwrap();
    let p90 = fc1["p90_hp_loss"].as_f64().unwrap();
    assert!(
        p10 <= p50 + 1e-9 && p50 <= p90 + 1e-9,
        "quantiles monotone: p10={p10}, p50={p50}, p90={p90}"
    );
}

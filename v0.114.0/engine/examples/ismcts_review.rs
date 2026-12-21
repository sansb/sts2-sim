//! Two-phase hidden-information ISMCTS turning-point review CLI (#4354).
//!
//! ```text
//! cargo run --release --example ismcts_review -- \
//!   ENTRY.json REPLAY.json \
//!   [--policy MODEL.json|heuristic|uniform] \
//!   [--phase1-millis MS] [--phase2-millis MS] \
//!   [--phase1-iters N] [--phase2-iters N] \
//!   [--worlds W] [--max-candidates K] [--horizon T] [--seed S] [--json]
//! ```
//!
//! `REPLAY.json` may be any of:
//! - a JSON array of `ExactSolveActionV1` wire actions (`[{"kind":"play",...}, ...]`),
//! - an object with `"actions": [...]` (e.g. `human_line.json`), or
//! - a RelayTheSpire fight-replay object with `"line": [{"actions": [{"wire": ...}]}]`.

use std::path::Path;

use serde_json::Value;
use sts_sim::boundary::HotBoundary;
use sts_sim::canonical::CanonicalStateV2;
use sts_sim::engine::Action;
use sts_sim::exact_solve_v1::ExactSolveActionV1;
use sts_sim::ismcts_policy::{
    HeuristicPolicy, IsmctsPolicy, NeuralConfig, NeuralPolicy, NeuralRolloutKind, NeuralWeights,
    UniformPolicy,
};
use sts_sim::ismcts_review::{HoldbackMode, ReviewConfig, review_hidden};

fn load_actions(path: &str) -> Vec<Action> {
    let raw = std::fs::read_to_string(path).expect("replay file readable");
    let value: Value = serde_json::from_str(&raw).expect("replay is valid JSON");

    let wire_list: Vec<ExactSolveActionV1> = if value.is_array() {
        serde_json::from_value(value).expect("action array")
    } else if let Some(actions) = value.get("actions").filter(|v| v.is_array()) {
        serde_json::from_value(actions.clone()).expect("actions array")
    } else if let Some(line) = value.get("line").and_then(|v| v.as_array()) {
        let mut out = Vec::new();
        for turn in line {
            if let Some(actions) = turn.get("actions").and_then(|v| v.as_array()) {
                for entry in actions {
                    let wire = entry.get("wire").unwrap_or(entry);
                    let parsed: ExactSolveActionV1 =
                        serde_json::from_value(wire.clone()).expect("wire action in line");
                    out.push(parsed);
                }
            }
        }
        out
    } else {
        panic!("unrecognized replay JSON shape in {path}");
    };

    wire_list
        .into_iter()
        .enumerate()
        .map(|(i, w)| Action::try_from(w).unwrap_or_else(|e| panic!("bad action at step {i}: {e}")))
        .collect()
}

fn load_policy(spec: &str) -> (Box<dyn IsmctsPolicy>, String) {
    match spec {
        "uniform" => (Box::new(UniformPolicy), "uniform".to_string()),
        "heuristic" => (Box::new(HeuristicPolicy::puct()), "heuristic".to_string()),
        path => {
            let text = std::fs::read_to_string(Path::new(path))
                .unwrap_or_else(|e| panic!("failed to read policy weights {path}: {e}"));
            let weights: NeuralWeights =
                serde_json::from_str(&text).expect("valid neural weights JSON");
            let cfg = NeuralConfig {
                puct_c: 1.6,
                fpu_reduction: 0.15,
                leaf_value_weight: 0.35,
                rollout_kind: NeuralRolloutKind::Heuristic,
                ..NeuralConfig::default()
            };
            (
                Box::new(NeuralPolicy::new(weights, cfg).expect("valid neural policy")),
                "neural".to_string(),
            )
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut positional = Vec::new();
    let mut policy_spec = "heuristic".to_string();
    let mut cfg = ReviewConfig::default();
    let mut json_out = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--policy" => {
                policy_spec = args.get(i + 1).expect("--policy needs a value").clone();
                i += 2;
            }
            "--phase1-millis" => {
                let ms: u64 = args
                    .get(i + 1)
                    .expect("--phase1-millis needs ms")
                    .parse()
                    .expect("u64");
                cfg.phase1_max_millis = if ms == 0 { None } else { Some(ms) };
                i += 2;
            }
            "--phase2-millis" => {
                let ms: u64 = args
                    .get(i + 1)
                    .expect("--phase2-millis needs ms")
                    .parse()
                    .expect("u64");
                cfg.phase2_max_millis = if ms == 0 { None } else { Some(ms) };
                i += 2;
            }
            "--phase1-iters" => {
                cfg.phase1_iterations = args
                    .get(i + 1)
                    .expect("--phase1-iters needs count")
                    .parse()
                    .expect("u64");
                i += 2;
            }
            "--phase2-iters" => {
                cfg.phase2_iterations = args
                    .get(i + 1)
                    .expect("--phase2-iters needs count")
                    .parse()
                    .expect("u64");
                i += 2;
            }
            "--worlds" => {
                cfg.phase2_worlds = args
                    .get(i + 1)
                    .expect("--worlds needs count")
                    .parse()
                    .expect("u32");
                i += 2;
            }
            "--max-candidates" => {
                cfg.max_candidates = args
                    .get(i + 1)
                    .expect("--max-candidates needs count")
                    .parse()
                    .expect("usize");
                i += 2;
            }
            "--horizon" => {
                cfg.horizon = args
                    .get(i + 1)
                    .expect("--horizon needs turns")
                    .parse()
                    .expect("i16");
                i += 2;
            }
            "--seed" => {
                cfg.seed = args
                    .get(i + 1)
                    .expect("--seed needs seed")
                    .parse()
                    .expect("u64");
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            other => {
                positional.push(other.to_string());
                i += 1;
            }
        }
    }
    if positional.len() != 2 {
        eprintln!(
            "usage: ismcts_review ENTRY.json REPLAY.json [--policy MODEL.json|heuristic|uniform] [--phase1-millis MS] [--phase2-millis MS] [--worlds W] [--max-candidates K] [--json]"
        );
        std::process::exit(2);
    }

    let document: CanonicalStateV2 =
        serde_json::from_slice(&std::fs::read(&positional[0]).expect("entry readable"))
            .expect("canonical v2 entry");
    let catalog = HotBoundary::catalog_from_canonical(&document).expect("catalog");
    let root = HotBoundary::from_canonical(&document, &catalog).expect("hot root");
    sts_sim::engine::admit(&document, &root, &catalog).expect("admitted");

    let human_actions = load_actions(&positional[1]);
    let (policy, policy_name) = load_policy(&policy_spec);
    cfg.holdback = HoldbackMode::MatchPlayerRemaining;

    let report = review_hidden(
        &root,
        &catalog,
        &human_actions,
        &cfg,
        &*policy,
        &policy_name,
    )
    .expect("review_hidden succeeded");

    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).expect("serialize review report")
        );
        return;
    }

    println!(
        "Hidden-Info Turning-Point Review (policy={}, {:.2}s total: P1 {:.2}s, P2 {:.2}s)",
        report.policy,
        report.total_elapsed_ms as f64 / 1000.0,
        report.phase1_elapsed_ms as f64 / 1000.0,
        report.phase2_elapsed_ms as f64 / 1000.0,
    );
    println!(
        "Human outcome: {} (start {} HP -> final {} HP, {}T, {} potions) | {} steps ({} non-forced, {} divergent)",
        if report.human_won { "WIN" } else { "LOSS" },
        report.start_hp,
        report.human_final_hp,
        report.human_turns,
        report.human_potions_used,
        report.total_steps,
        report.scanned_decisions,
        report.divergent_decisions,
    );
    for (idx, tp) in report.turning_points.iter().enumerate() {
        println!();
        println!(
            "#{}: [{}] T{} step {} (turn action #{}) — Player: {} vs Alt: {}",
            idx + 1,
            tp.verdict.as_str().to_uppercase(),
            tp.turn,
            tp.step,
            tp.turn_action_index,
            tp.human_label,
            tp.bot_label,
        );
        println!(
            "    Board: {}/{} HP, {} blk, {}E, pot_rem={:?} | Hand: [{}]",
            tp.state.player_hp,
            tp.state.player_max_hp,
            tp.state.player_block,
            tp.state.energy,
            tp.state.remaining_potions_allowed,
            tp.state.hand.join(", "),
        );
        println!(
            "    Phase 2 ({} paired worlds): Human {:.0}% / {:.1} HP (med {:.0}) vs Alt {:.0}% / {:.1} HP (med {:.0}) | dWin {:+.0}% (±{:.0}%), dHP {:+.1} (±{:.1}) | W/T/L {}/{}/{}",
            tp.paired_worlds,
            tp.human_win_rate * 100.0,
            tp.human_mean_hp,
            tp.human_median_hp,
            tp.bot_win_rate * 100.0,
            tp.bot_mean_hp,
            tp.bot_median_hp,
            tp.paired_delta_win * 100.0,
            tp.paired_delta_win_se * 100.0,
            tp.paired_delta_hp,
            tp.paired_delta_hp_se,
            tp.bot_better_worlds,
            tp.tied_worlds,
            tp.human_better_worlds,
        );
        println!("    Verdict: {}", tp.verdict_reason);
        if !tp.world0_bot_continuation.is_empty() {
            println!(
                "    W0 Alt follow-up: {}",
                tp.world0_bot_continuation.join(" -> ")
            );
        }
    }
}

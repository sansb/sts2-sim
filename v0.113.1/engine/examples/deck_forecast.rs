//! Upcoming-fight HP-loss forecast, counterfactual gauntlet, and `run-forecast-v1`
//! run-review CLI backed by `sts_sim::forecast`.
//!
//! Two modes:
//! 1. **Single-save mode (`--save SAVE.save`)**: evaluates a deck and counterfactual
//!    variants (`card:`, `upgrade:`, `downgrade:`, `remove:`, `potion:`, `belt-potions`,
//!    `belt-slot:`, `hp:`, `rest-instead-of:`, `upgrade-instead-of-rest:`) across a
//!    gauntlet of real encounters and pilot tiers.
//! 2. **Run-review plan mode (`--plan PLAN.json --run-forecast-out OUT.json`)**:
//!    evaluates a full multi-floor run forecast plan, grades each decision into a
//!    Wordle tile (`🟩`/`⬜`/`🟨`/`🟥`), runs optional Act Dominion luck checks,
//!    and emits a `run-forecast-v1` JSON document.

use std::collections::BTreeSet;
use std::fs;

use serde_json::{Value, json};
use sts_sim::forecast::{
    DominionMode, EncounterSpec, GauntletConfig, GauntletOutput, HpOverride, PilotMode,
    PolicyBundle, RunForecastPlan, VariantEdit, VariantSpec, aggregate_pair_delta,
    aggregate_significance, base_holdback_from_str, canonical_id, evaluate_gauntlet,
    execute_run_forecast_plan, extract_gauntlet_from_save, infer_node_type, paired_delta, pearson,
    short_encounter_id, spearman, summarize_cell,
};

struct CliArgs {
    save_path: String,
    plan_path: Option<String>,
    run_forecast_out: Option<String>,
    weights_path: String,
    encounters: Vec<EncounterSpec>,
    act_gauntlet: bool,
    next_act_elites: bool,
    variants: Vec<VariantSpec>,
    modes: Vec<PilotMode>,
    samples: u32,
    target_se: Option<f64>,
    min_samples: u32,
    batch_size: u32,
    coupled: bool,
    dominion_mode: DominionMode,
    base_holdback: String,
    hp_override: HpOverride,
    workers: usize,
    seed: u64,
    json_out: Option<String>,
}

fn print_usage() {
    eprintln!(
        "usage:\n  Single-save forecast:\n    deck_forecast --save SAVE.save --weights MODEL.json \\\n      [--act-gauntlet | --next-act-elites | --encounters E1,E2,...] \\\n      [--variants card:UPPERCUT+1,rest-instead-of:CALL_OF_THE_VOID@56,...] \\\n      [--modes turn0-value,fast-learned,neural-greedy,ismcts:40,ismcts:80] \\\n      [--samples 80] [--target-se 1.0 --min-samples 80 --batch-size 40] \\\n      [--coupled | --no-coupled] [--dominion act|none|all|<NAME>] \\\n      [--holdback no-potions|none|max-1] [--hp save|full|N] \\\n      [--workers 10] [--seed 42] [--json-out OUT.json]\n\n  Run-review plan (run-forecast-v1):\n    deck_forecast --plan PLAN.json --weights MODEL.json \\\n      [--workers 10] [--run-forecast-out OUT.json]"
    );
}

fn parse_args() -> Result<CliArgs, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        std::process::exit(0);
    }

    let mut save_path = String::new();
    let mut plan_path = None;
    let mut run_forecast_out = None;
    let mut weights_path = String::new();
    let mut encounters = Vec::new();
    let mut act_gauntlet = false;
    let mut next_act_elites = false;
    let mut variants = vec![VariantSpec::baseline()];
    let mut modes = Vec::new();
    let mut samples = 80u32;
    let mut samples_explicit = false;
    let mut target_se: Option<f64> = None;
    let mut min_samples = 80u32;
    let mut batch_size = 40u32;
    let mut coupled = true;
    let mut dominion_mode = DominionMode::Act;
    let mut base_holdback = "no-potions".to_string();
    let mut hp_override = HpOverride::Save;
    let mut workers = std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(2).max(1))
        .unwrap_or(4);
    let mut seed = 42u64;
    let mut json_out = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--save" => {
                i += 1;
                save_path = args.get(i).ok_or("--save requires a path")?.clone();
            }
            "--plan" => {
                i += 1;
                plan_path = Some(args.get(i).ok_or("--plan requires a path")?.clone());
            }
            "--run-forecast-out" => {
                i += 1;
                run_forecast_out = Some(
                    args.get(i)
                        .ok_or("--run-forecast-out requires a path")?
                        .clone(),
                );
            }
            "--weights" => {
                i += 1;
                weights_path = args.get(i).ok_or("--weights requires a path")?.clone();
            }
            "--act-gauntlet" => {
                act_gauntlet = true;
            }
            "--next-act-elites" => {
                next_act_elites = true;
            }
            "--encounters" => {
                i += 1;
                let raw = args.get(i).ok_or("--encounters requires a list")?;
                for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let id = canonical_id(part, "ENCOUNTER");
                    let node_type = infer_node_type(&id).to_string();
                    encounters.push(EncounterSpec {
                        id,
                        node_type,
                        act_dominion: None,
                    });
                }
            }
            "--variants" => {
                i += 1;
                let raw = args.get(i).ok_or("--variants requires a list")?;
                for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let v = VariantSpec::parse(part)?;
                    if !matches!(v.edit, VariantEdit::Baseline) {
                        variants.push(v);
                    }
                }
            }
            "--modes" => {
                i += 1;
                let raw = args.get(i).ok_or("--modes requires a list")?;
                for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    modes.push(PilotMode::parse(part)?);
                }
            }
            "--samples" | "--max-samples" => {
                i += 1;
                samples = args
                    .get(i)
                    .ok_or("--samples requires a number")?
                    .parse()
                    .map_err(|_| "invalid --samples")?;
                samples_explicit = true;
            }
            "--target-se" => {
                i += 1;
                let v: f64 = args
                    .get(i)
                    .ok_or("--target-se requires a number")?
                    .parse()
                    .map_err(|_| "invalid --target-se")?;
                if v <= 0.0 {
                    return Err("--target-se must be > 0".to_string());
                }
                target_se = Some(v);
            }
            "--min-samples" => {
                i += 1;
                min_samples = args
                    .get(i)
                    .ok_or("--min-samples requires a number")?
                    .parse()
                    .map_err(|_| "invalid --min-samples")?;
            }
            "--batch-size" => {
                i += 1;
                batch_size = args
                    .get(i)
                    .ok_or("--batch-size requires a number")?
                    .parse()
                    .map_err(|_| "invalid --batch-size")?;
            }
            "--coupled" => {
                coupled = true;
            }
            "--no-coupled" => {
                coupled = false;
            }
            "--dominion" => {
                i += 1;
                let raw = args.get(i).ok_or("--dominion requires a value")?;
                dominion_mode = DominionMode::parse(raw)?;
            }
            "--holdback" => {
                i += 1;
                base_holdback = args.get(i).ok_or("--holdback requires a value")?.clone();
            }
            "--hp" => {
                i += 1;
                let raw = args.get(i).ok_or("--hp requires save|full|<N>")?;
                hp_override = HpOverride::parse(raw)?;
            }
            "--workers" => {
                i += 1;
                workers = args
                    .get(i)
                    .ok_or("--workers requires a number")?
                    .parse()
                    .map_err(|_| "invalid --workers")?;
            }
            "--seed" => {
                i += 1;
                seed = args
                    .get(i)
                    .ok_or("--seed requires a number")?
                    .parse()
                    .map_err(|_| "invalid --seed")?;
            }
            "--json-out" => {
                i += 1;
                json_out = Some(args.get(i).ok_or("--json-out requires a path")?.clone());
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }

    if plan_path.is_none() && save_path.is_empty() {
        return Err("either --save or --plan is required".to_string());
    }
    if weights_path.is_empty() {
        return Err("--weights is required".to_string());
    }
    if modes.is_empty() {
        modes = vec![
            PilotMode::Turn0Value,
            PilotMode::FastLearned,
            PilotMode::NeuralGreedy,
            PilotMode::Ismcts(40),
            PilotMode::Ismcts(80),
        ];
    }
    if !act_gauntlet && !next_act_elites && encounters.is_empty() {
        act_gauntlet = true;
    }
    if target_se.is_some() && !samples_explicit {
        samples = 400;
    }
    let samples = samples.max(1);
    let min_samples = min_samples.clamp(1, samples);
    let batch_size = batch_size.max(1);

    Ok(CliArgs {
        save_path,
        plan_path,
        run_forecast_out,
        weights_path,
        encounters,
        act_gauntlet,
        next_act_elites,
        variants,
        modes,
        samples,
        target_se,
        min_samples,
        batch_size,
        coupled,
        dominion_mode,
        base_holdback,
        hp_override,
        workers: workers.max(1),
        seed,
        json_out,
    })
}

fn run_plan_mode(cli: &CliArgs, policies: &PolicyBundle) {
    let plan_path = cli.plan_path.as_deref().unwrap();
    let raw = fs::read_to_string(plan_path).unwrap_or_else(|e| {
        eprintln!("failed to read plan {plan_path}: {e}");
        std::process::exit(2);
    });
    let plan: RunForecastPlan = serde_json::from_str(&raw).unwrap_or_else(|e| {
        eprintln!("failed to parse plan {plan_path}: {e}");
        std::process::exit(2);
    });
    let report = execute_run_forecast_plan(&plan, policies, cli.workers).unwrap_or_else(|e| {
        eprintln!("run forecast failed: {e}");
        std::process::exit(2);
    });

    println!("{}", report.summary.discord_summary);
    println!(
        "Run: {} ({}, A{}{}) | {} decisions | {:.1}s total",
        report.run.seed,
        report.run.character,
        report.run.ascension,
        if report.run.dread { "D" } else { "" },
        report.decisions.len(),
        report.total_elapsed_secs
    );
    for dl in &report.dominion_luck {
        println!(
            "  Dominion Act {}: {} ({}) — {:.1}% win / -{:.1} HP vs avg {}",
            dl.act_index + 1,
            dl.actual_dominion,
            dl.verdict,
            dl.actual_avg_win_pct,
            dl.actual_avg_hp_loss,
            dl.delta_hp_vs_avg
                .map_or_else(|| "n/a".to_string(), |d| format!("{d:+.1} HP"))
        );
    }
    for d in &report.decisions {
        println!(
            "  {} F{:02} {:<24} | {} (n={}, {})",
            d.grade.emoji(),
            d.floor,
            d.title,
            d.headline,
            d.samples,
            d.pilot_mode
        );
    }

    let out_path = cli.run_forecast_out.as_deref().or(cli.json_out.as_deref());
    if let Some(path) = out_path {
        fs::write(path, serde_json::to_string_pretty(&report).unwrap()).unwrap_or_else(|e| {
            eprintln!("failed to write run forecast {path}: {e}");
            std::process::exit(2);
        });
        println!("Wrote run-forecast-v1 JSON to {path}");
    }
}

fn main() {
    let cli = match parse_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };

    let weights_json = fs::read_to_string(&cli.weights_path).unwrap_or_else(|e| {
        eprintln!("failed to read weights {}: {e}", cli.weights_path);
        std::process::exit(2);
    });
    let policies = PolicyBundle::load(&weights_json).unwrap_or_else(|e| {
        eprintln!("failed to load neural policy: {e}");
        std::process::exit(2);
    });

    if cli.plan_path.is_some() {
        run_plan_mode(&cli, &policies);
        return;
    }

    let save_json = fs::read_to_string(&cli.save_path).unwrap_or_else(|e| {
        eprintln!("failed to read save {}: {e}", cli.save_path);
        std::process::exit(2);
    });
    let base_holdback = base_holdback_from_str(&cli.base_holdback).unwrap_or_else(|e| {
        eprintln!("error: {e}");
        std::process::exit(2);
    });
    let encounters = if cli.encounters.is_empty() {
        extract_gauntlet_from_save(&save_json, cli.act_gauntlet, cli.next_act_elites)
            .unwrap_or_else(|e| {
                eprintln!("failed to extract gauntlet from save: {e}");
                std::process::exit(2);
            })
    } else {
        cli.encounters.clone()
    };

    let n_enc = encounters.len();
    let n_var = cli.variants.len();
    let mut mode_runs: Vec<GauntletOutput> = Vec::with_capacity(cli.modes.len());
    let mut header_printed = false;

    for mode in &cli.modes {
        let out = evaluate_gauntlet(
            &save_json,
            &GauntletConfig {
                encounters: encounters.clone(),
                variants: cli.variants.clone(),
                chosen_idx: None,
                mode: mode.clone(),
                max_samples: cli.samples,
                target_se: cli.target_se,
                min_samples: cli.min_samples,
                batch_size: cli.batch_size,
                coupled: cli.coupled,
                dominion_mode: cli.dominion_mode.clone(),
                base_holdback,
                hp_override: cli.hp_override,
                workers: cli.workers,
                seed: cli.seed,
            },
            &policies,
        )
        .unwrap_or_else(|e| {
            eprintln!("forecast failed: {e}");
            std::process::exit(2);
        });

        if !header_printed {
            let first = &out.base_entries[0];
            let dom_summary: String = if !first.dread {
                "None".to_string()
            } else if cli.dominion_mode == DominionMode::All {
                "All(12 stratified)".to_string()
            } else if let DominionMode::Pool(ref list) = cli.dominion_mode {
                format!(
                    "Pool({})",
                    list.iter()
                        .map(|d| d.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                )
            } else {
                let mut uniq = BTreeSet::new();
                for b in &out.base_entries {
                    uniq.insert(
                        b.dominion
                            .map_or_else(|| "None".to_string(), |d| d.as_str().to_string()),
                    );
                }
                uniq.into_iter().collect::<Vec<_>>().join(",")
            };
            println!(
                "Save: {} | char={} | HP={}/{} | deck={} | relics={} | dread={} | dominion={}",
                cli.save_path,
                first.character.as_deref().unwrap_or("?"),
                first.hp_entering,
                first.max_hp_entering,
                first.deck_entering.len(),
                first.relic_entry.relics_entering.len(),
                first.dread,
                dom_summary
            );
            let sampling_desc = if let Some(tse) = cli.target_se {
                format!(
                    "adaptive({}..={} step {}, target SE<=±{:.2})",
                    cli.min_samples, cli.samples, cli.batch_size, tse
                )
            } else {
                format!("{} samples", cli.samples)
            };
            println!(
                "Gauntlet: {} encounters x {} variants x {} | coupled={} | holdback={} | workers={}",
                n_enc, n_var, sampling_desc, cli.coupled, cli.base_holdback, cli.workers
            );
            header_printed = true;
        }

        if let Some(se) = out.converged_se
            && let Some(tse) = cli.target_se
        {
            println!(
                "  [adaptive {}] converged at n={} (max variant SE=±{:.2} <= ±{:.2} HP)",
                out.mode_label, out.samples_completed, se, tse
            );
        }

        println!();
        println!(
            "=== Mode: {} (n={} | {:.2}s total | {:.1} fights/s | {:.2} ms/fight) ===",
            out.mode_label,
            out.samples_completed,
            out.elapsed_secs,
            out.total_fights as f64 / out.elapsed_secs.max(1e-6),
            out.elapsed_secs * 1000.0 / out.total_fights.max(1) as f64
        );
        println!(
            "{:<28} {:>6} {:>6} {:>10} {:>6} {:>6} {:>6} {:>6} {:>5}",
            "Encounter (baseline)", "Win%", "Die%", "MeanLoss", "p50", "p75", "p90", "Turns", "Ref"
        );
        for (ei, enc) in encounters.iter().enumerate() {
            let s = summarize_cell(&out.outcomes[ei][0]);
            println!(
                "{:<28} {:>5.1}% {:>5.1}% {:>5.1}±{:<4.1} {:>6.1} {:>6.1} {:>6.1} {:>6.1} {:>5}",
                short_encounter_id(&enc.id),
                s.win_rate * 100.0,
                (1.0 - s.win_rate) * 100.0,
                s.mean_hp_loss,
                s.se_hp_loss,
                s.p50_hp_loss,
                s.p75_hp_loss,
                s.p90_hp_loss,
                s.mean_turns,
                s.n_refused
            );
            if s.n_refused > 0
                && let Some(first_err) = out.outcomes[ei][0]
                    .iter()
                    .find(|o| !o.ok)
                    .and_then(|o| o.detail.as_deref())
            {
                println!("   refusal sample: {first_err}");
            }
        }

        if n_var > 1 {
            println!();
            println!(
                "{:<24} {:>8} {:>13} {:>6} {:>6} {:>7}   Per-encounter ΔHP (neg = saves HP)",
                "Variant (vs base)", "ΔWin%", "Avg ΔHP Loss", "z", "Call", "Δp90"
            );
            let mut max_se = 0.0f64;
            for (vi, var) in cli.variants.iter().enumerate().skip(1) {
                let hp_changed = var.edit.changes_start_hp();
                let mut per_enc_parts = Vec::new();
                for (ei, enc) in encounters.iter().enumerate() {
                    let pd = paired_delta(&out.outcomes[ei][0], &out.outcomes[ei][vi]);
                    let tag = short_encounter_id(&enc.id)
                        .trim_end_matches("_ELITE")
                        .trim_end_matches("_BOSS")
                        .trim_end_matches("_NORMAL");
                    let short_tag: String = tag.chars().take(10).collect();
                    if hp_changed {
                        per_enc_parts.push(format!(
                            "{short_tag}:{:+.1}%({:+.1}fhp)",
                            pd.delta_win_pct, pd.delta_final_hp
                        ));
                    } else {
                        per_enc_parts.push(format!("{short_tag}:{:+.1}", pd.delta_hp_loss));
                    }
                }
                let agg = aggregate_pair_delta(&out.outcomes, 0, vi);
                let se_shown = if hp_changed {
                    agg.se_delta_final_hp
                } else {
                    agg.se_delta_hp
                };
                max_se = max_se.max(se_shown);
                let (z, call) = aggregate_significance(&agg, hp_changed);
                let hp_shown = if hp_changed {
                    -agg.delta_final_hp
                } else {
                    agg.delta_hp_loss
                };
                println!(
                    "{:<24} {:>+7.1}% {:>+6.2}±{:<5.2} {:>+6.2} {:>6} {:>+7.1}   {}",
                    var.name,
                    agg.delta_win_pct,
                    hp_shown,
                    se_shown,
                    z.clamp(-99.9, 99.9),
                    call,
                    agg.delta_p90_hp,
                    per_enc_parts.join(" ")
                );
            }
            if max_se > 1.5 {
                println!(
                    "  NOTE: max variant SE is ±{max_se:.2} HP (>1.5); treat 'noise' rows cautiously or run with --target-se 1.0."
                );
            }
        }

        mode_runs.push(out);
    }

    if mode_runs.len() >= 2 {
        let reference = mode_runs.last().unwrap();
        let ref_enc_loss: Vec<f64> = (0..n_enc)
            .map(|ei| summarize_cell(&reference.outcomes[ei][0]).mean_hp_loss)
            .collect();
        let ref_enc_win: Vec<f64> = (0..n_enc)
            .map(|ei| summarize_cell(&reference.outcomes[ei][0]).win_rate)
            .collect();
        let ref_var_dhp: Vec<f64> = (1..n_var)
            .map(|vi| aggregate_pair_delta(&reference.outcomes, 0, vi).delta_hp_loss)
            .collect();
        let ref_cell_dhp: Vec<f64> = (1..n_var)
            .flat_map(|vi| {
                (0..n_enc).map(move |ei| {
                    paired_delta(&reference.outcomes[ei][0], &reference.outcomes[ei][vi])
                        .delta_hp_loss
                })
            })
            .collect();

        println!();
        println!(
            "=== Cross-Tier Fidelity vs Reference ({}) ===",
            reference.mode_label
        );
        println!(
            "{:<15} {:>8} {:>8} {:>9} {:>10} {:>10} {:>10} {:>10}",
            "Mode",
            "Time(s)",
            "Speedup",
            "BiasHP",
            "EncHP(r/ρ)",
            "EncWR(r/ρ)",
            "VarΔHP(r/ρ)",
            "CellΔHP(r/ρ)"
        );
        for run in &mode_runs {
            let enc_loss: Vec<f64> = (0..n_enc)
                .map(|ei| summarize_cell(&run.outcomes[ei][0]).mean_hp_loss)
                .collect();
            let enc_win: Vec<f64> = (0..n_enc)
                .map(|ei| summarize_cell(&run.outcomes[ei][0]).win_rate)
                .collect();
            let var_dhp: Vec<f64> = (1..n_var)
                .map(|vi| aggregate_pair_delta(&run.outcomes, 0, vi).delta_hp_loss)
                .collect();
            let cell_dhp: Vec<f64> = (1..n_var)
                .flat_map(|vi| {
                    (0..n_enc).map(move |ei| {
                        paired_delta(&run.outcomes[ei][0], &run.outcomes[ei][vi]).delta_hp_loss
                    })
                })
                .collect();
            let bias_hp = enc_loss
                .iter()
                .zip(ref_enc_loss.iter())
                .map(|(a, b)| a - b)
                .sum::<f64>()
                / n_enc.max(1) as f64;
            let speedup = reference.elapsed_secs / run.elapsed_secs.max(1e-6);
            println!(
                "{:<15} {:>8.2} {:>7.1}x {:>+9.2} {:>4.2}/{:<5.2} {:>4.2}/{:<5.2} {:>4.2}/{:<5.2} {:>4.2}/{:<5.2}",
                run.mode_label,
                run.elapsed_secs,
                speedup,
                bias_hp,
                pearson(&enc_loss, &ref_enc_loss),
                spearman(&enc_loss, &ref_enc_loss),
                pearson(&enc_win, &ref_enc_win),
                spearman(&enc_win, &ref_enc_win),
                pearson(&var_dhp, &ref_var_dhp),
                spearman(&var_dhp, &ref_var_dhp),
                pearson(&cell_dhp, &ref_cell_dhp),
                spearman(&cell_dhp, &ref_cell_dhp),
            );
        }
    }

    if let Some(path) = &cli.json_out {
        let payload = json!({
            "save": cli.save_path,
            "samples": cli.samples,
            "coupled": cli.coupled,
            "dominion_mode": cli.dominion_mode.label(),
            "target_se": cli.target_se,
            "holdback": cli.base_holdback,
            "encounters": encounters.iter().map(|e| &e.id).collect::<Vec<_>>(),
            "variants": cli.variants.iter().map(|v| &v.name).collect::<Vec<_>>(),
            "modes": mode_runs.iter().map(|m| {
                json!({
                    "mode": m.mode_label,
                    "samples_completed": m.samples_completed,
                    "elapsed_secs": m.elapsed_secs,
                    "total_fights": m.total_fights,
                    "baseline": encounters.iter().enumerate().map(|(ei, enc)| {
                        let s = summarize_cell(&m.outcomes[ei][0]);
                        json!({
                            "encounter": enc.id,
                            "n_ok": s.n_ok,
                            "n_refused": s.n_refused,
                            "win_rate": s.win_rate,
                            "mean_hp_loss": s.mean_hp_loss,
                            "se_hp_loss": s.se_hp_loss,
                            "mean_final_hp": s.mean_final_hp,
                            "p50_hp_loss": s.p50_hp_loss,
                            "p75_hp_loss": s.p75_hp_loss,
                            "p90_hp_loss": s.p90_hp_loss,
                            "mean_turns": s.mean_turns,
                        })
                    }).collect::<Vec<_>>(),
                    "deltas": cli.variants.iter().enumerate().skip(1).map(|(vi, var)| {
                        let hp_changed = var.edit.changes_start_hp();
                        let agg = aggregate_pair_delta(&m.outcomes, 0, vi);
                        let (z, call) = aggregate_significance(&agg, hp_changed);
                        let by_enc = encounters.iter().enumerate().map(|(ei, enc)| {
                            let pd = paired_delta(&m.outcomes[ei][0], &m.outcomes[ei][vi]);
                            json!({
                                "encounter": enc.id,
                                "n_pairs": pd.n_pairs,
                                "delta_win_pct": pd.delta_win_pct,
                                "se_delta_win_pct": pd.se_delta_win_pct,
                                "delta_hp_loss": pd.delta_hp_loss,
                                "se_delta_hp": pd.se_delta_hp,
                                "delta_final_hp": pd.delta_final_hp,
                                "se_delta_final_hp": pd.se_delta_final_hp,
                                "delta_p90_hp": pd.delta_p90_hp,
                            })
                        }).collect::<Vec<_>>();
                        json!({
                            "variant": var.name,
                            "changes_start_hp": hp_changed,
                            "avg_delta_win_pct": agg.delta_win_pct,
                            "avg_se_delta_win_pct": agg.se_delta_win_pct,
                            "avg_delta_hp_loss": agg.delta_hp_loss,
                            "avg_se_delta_hp": agg.se_delta_hp,
                            "avg_delta_final_hp": agg.delta_final_hp,
                            "avg_se_delta_final_hp": agg.se_delta_final_hp,
                            "avg_delta_p90_hp": agg.delta_p90_hp,
                            "z": if z.is_finite() { json!(z) } else { Value::Null },
                            "call": call,
                            "encounters": by_enc,
                        })
                    }).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
        });
        fs::write(path, serde_json::to_string_pretty(&payload).unwrap()).unwrap_or_else(|e| {
            eprintln!("failed to write json-out {path}: {e}");
        });
    }
}

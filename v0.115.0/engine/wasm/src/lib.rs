//! The browser engine (#3470): `sts-sim` behind a handle-based C ABI.
//!
//! A page loads a canonical fight document once, then steps, undoes and
//! branches by **state id**. `apply` never mutates: it returns a new id and
//! leaves the old one valid, so undo is "go back to the old id" and a branch
//! is "apply something else to it". Both are cheap because `HotState` is
//! copy-on-write (#3412 measured a clone at about 15 ns). `search` runs the
//! review worker's bounded search (#3419), and
//! `ismcts` ranks a live state's moves from what the player can see (#3436).
//! `solve` and `replay` speak the existing `sts-sim-exact-solve-v1` wire, so a browser
//! solve and a server check (#3507) use the same request/response shape as
//! the review worker.
//!
//! **Text in, text out.** Every request and response is UTF-8 JSON text, and
//! all parsing happens here. A host must pass canonical documents through as
//! text and never `JSON.parse`/`stringify` them: `serde_json`'s
//! `arbitrary_precision` keeps numbers' exact text, which a JS round trip does
//! not, and the #3412 spike's first host broke every step digest that way.
//!
//! **ABI.** The host copies a request into memory from `sts_alloc(len)`; the
//! call takes ownership of that buffer and frees it. Every call that answers
//! returns the response's byte length, and the response is read from
//! `sts_out_ptr()` before the next call overwrites it. One import is
//! required, `env.sts_now_ms` (monotonic milliseconds, e.g.
//! `performance.now()`), for the search budget and the exact DFS deadline
//! (`sts_sim::wasm_clock`).
//! `js/sts_engine.mjs` is the reference host.
//!
//! Responses are `{"ok": {...}}` or `{"refusal": {"code": ..., "detail": ...}}`,
//! except `solve`, whose response is an `ExactSolveResponseV1` verbatim, and
//! `entry`, whose response is exactly what `sts-sim entry` prints.
//!
//! **From a save to a fight (#3471).** `entry` builds a fight root from the
//! game's own `current_run.save` (or a capture's embedded run) with the same
//! library call as `sts-sim entry --opening`: the post-`start_combat`
//! `sts-sim-canonical-v2` document, or the entry refusal by name. That
//! document is `load`'s input, so a page can go from a dropped save to a
//! solvable fight without a server (#3411).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};
use sts_sim::boundary::HotBoundary;
use sts_sim::canonical::CanonicalStateV2;
use sts_sim::catalog::Catalog;
use sts_sim::engine::{self, Action, LegalActionBuffer};
use sts_sim::entity_policy::{
    EntityPolicyConfig, EntityTransformerPolicy, EntityTransformerWeights, RootHybridPolicy,
    ValuationContext,
};
use sts_sim::entry::post_fight::{self, RoomType};
use sts_sim::exact_solve_v1::{self, ExactSolveActionV1};
use sts_sim::hidden::{self, DrawKnowledge, PolicyRng};
use sts_sim::hot::HotState;
use sts_sim::ismcts::{
    self, Information, IsmctsParams, LeafValueAnneal, PotionHoldback, RootSearchMode, SearchBudget,
};
use sts_sim::ismcts_policy::{
    CatalogSummary, HeuristicPolicy, IsmctsPolicy, NeuralConfig, NeuralPolicy, NeuralRolloutKind,
    NeuralWeights, UniformPolicy,
};
use sts_sim::ismcts_review::{
    self, HoldbackMode, MAX_REVIEW_CANDIDATES, MAX_REVIEW_WORLDS, ReviewConfig, ReviewRefusal,
};
use sts_sim::search::{
    Objective, SearchParams, search_document, search_document_holding, search_document_scored,
    search_document_scored_with_potion_costs,
};
#[cfg(target_arch = "wasm32")]
use sts_sim::wasm_clock::Instant;

/// Bumped on any incompatible change to an export or a response shape.
pub const API_VERSION: u32 = 1;

/// A live state and the fight catalog it was loaded under.
struct Held {
    catalog: Rc<Catalog>,
    state: HotState,
}

/// Default Entity Transformer evaluations per search decision when both
/// `v7` `NeuralPolicy` and `ETW1` `EntityTransformerPolicy` are loaded (#4435).
/// `1` = Root-Only (`+1.09 ms` V8 WASM), `4..=16` = Top-K depth-1 hybrid.
pub const DEFAULT_HYBRID_ET_EVALS: usize = 1;

/// Every live state, by id. Ids are never reused within one instance.
#[derive(Default)]
pub struct Engine {
    states: HashMap<u32, Held>,
    next_id: u32,
    events: Vec<engine::Event>,
    policy: Option<Arc<NeuralPolicy>>,
    entity_policy: Option<Arc<EntityTransformerPolicy>>,
}

enum ResolvedPolicy<'a> {
    Uniform,
    Heuristic(HeuristicPolicy),
    Neural(&'a NeuralPolicy),
    Entity(&'a EntityTransformerPolicy),
    Hybrid(RootHybridPolicy),
}

impl ResolvedPolicy<'_> {
    fn as_dyn(&self) -> &dyn IsmctsPolicy {
        match self {
            Self::Uniform => &UniformPolicy,
            Self::Heuristic(h) => h,
            Self::Neural(n) => *n,
            Self::Entity(e) => *e,
            Self::Hybrid(h) => h,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Uniform => "uniform",
            Self::Heuristic(_) => "heuristic",
            Self::Neural(_) | Self::Entity(_) | Self::Hybrid(_) => "neural",
        }
    }

    fn is_neural(&self) -> bool {
        matches!(self, Self::Neural(_) | Self::Entity(_) | Self::Hybrid(_))
    }
}

fn parse_holdback(max_potions: Option<u32>, hold_slots: &[u8]) -> Result<PotionHoldback, String> {
    let mut holdback = PotionHoldback {
        max_drinks: max_potions,
        held_slots: 0,
    };
    for &slot in hold_slots {
        holdback
            .hold_slot(slot)
            .map_err(|err| refusal("malformed_request", err))?;
    }
    Ok(holdback)
}

fn refusal(code: &str, detail: impl ToString) -> String {
    json!({ "refusal": { "code": code, "detail": detail.to_string() } }).to_string()
}

fn ok(payload: Value) -> String {
    json!({ "ok": payload }).to_string()
}

fn unknown_state(id: u32) -> String {
    refusal("unknown_state", format!("no live state {id}"))
}

impl Engine {
    fn insert(&mut self, held: Held) -> u32 {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .expect("fewer than 2^32 states per instance");
        self.states.insert(id, held);
        id
    }

    fn digest(held: &Held) -> Result<String, String> {
        HotBoundary::try_to_canonical(&held.state, &held.catalog)
            .map(|document| document.differential_digest())
            .map_err(|error| refusal("projection_refused", error))
    }

    /// Load a canonical v2 document through the same gates as `diff-serve`'s
    /// `load`: schema, catalog, boundary, and the engine admission walk.
    pub fn load(&mut self, document: &str) -> String {
        let document: CanonicalStateV2 = match serde_json::from_str(document) {
            Ok(document) => document,
            Err(error) => return refusal("malformed_entry", error),
        };
        if let Err(error) = document.validate_schema() {
            return refusal("malformed_entry", format!("{error:?}"));
        }
        let catalog = match HotBoundary::catalog_from_canonical(&document) {
            Ok(catalog) => catalog,
            Err(error) => return refusal("unrepresentable_state", error),
        };
        let state = match HotBoundary::from_canonical(&document, &catalog) {
            Ok(state) => state,
            Err(error) => return refusal("unrepresentable_state", error),
        };
        if let Err(error) = engine::admit(&document, &state, &catalog) {
            let missing: Vec<String> = error.missing().map(|item| item.to_string()).collect();
            return json!({ "refusal": {
                "code": "not_admitted",
                "detail": error.to_string(),
                "missing": missing,
            } })
            .to_string();
        }
        let held = Held {
            catalog: Rc::new(catalog),
            state,
        };
        let digest = match Self::digest(&held) {
            Ok(digest) => digest,
            Err(response) => return response,
        };
        let over = held.state.history.over;
        let id = self.insert(held);
        ok(json!({ "state": id, "digest": digest, "over": over }))
    }

    /// The legal actions from a state, on the `ExactSolveActionV1` wire.
    pub fn legal(&self, id: u32) -> String {
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        let actions: Vec<ExactSolveActionV1> = engine::legal_actions(&held.state, &held.catalog)
            .iter()
            .copied()
            .map(ExactSolveActionV1::from)
            .collect();
        ok(json!({ "actions": actions }))
    }

    /// Which physical cards a `select` action names in a state, in pick order
    /// (`engine::selected_card_uids`): the transition's own option enumerator
    /// read back, never inferred from which cards moved. `uids` is null for a
    /// choice that names no physical card (a generated card, a monster's
    /// modal) and for any action that is not a `select`. Read-only: the state
    /// is not advanced.
    pub fn selected_uids(&self, id: u32, action: &str) -> String {
        let action: Action = match serde_json::from_str::<ExactSolveActionV1>(action)
            .map_err(|error| error.to_string())
            .and_then(Action::try_from)
        {
            Ok(action) => action,
            Err(detail) => return refusal("malformed_action", detail),
        };
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        let Action::Select { answer } = action else {
            return ok(json!({ "uids": Value::Null }));
        };
        match engine::selected_card_uids(&held.state, &held.catalog, answer) {
            Ok(uids) => ok(json!({ "uids": uids })),
            Err(error) => refusal("action_refused", error),
        }
    }

    /// Apply one action to a state, returning a **new** state id. The input
    /// state stays live: that is undo and branching.
    pub fn apply(&mut self, id: u32, action: &str) -> String {
        let action: Action = match serde_json::from_str::<ExactSolveActionV1>(action)
            .map_err(|error| error.to_string())
            .and_then(Action::try_from)
        {
            Ok(action) => action,
            Err(detail) => return refusal("malformed_action", detail),
        };
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        self.events.clear();
        let next = match engine::apply_action_into(
            &held.state,
            &held.catalog,
            &action,
            &mut self.events,
        ) {
            Ok(next) => next,
            Err(error) => return refusal("action_refused", error),
        };
        let held = Held {
            catalog: Rc::clone(&held.catalog),
            state: next,
        };
        let digest = match Self::digest(&held) {
            Ok(digest) => digest,
            Err(response) => return response,
        };
        let over = held.state.history.over;
        let events = self.events.len();
        let id = self.insert(held);
        ok(json!({ "state": id, "digest": digest, "over": over, "events": events }))
    }

    fn resolve_policy(
        &self,
        policy: Option<&str>,
        hybrid_et_evals: Option<usize>,
    ) -> Result<ResolvedPolicy<'_>, String> {
        match policy.unwrap_or("uniform") {
            "uniform" => Ok(ResolvedPolicy::Uniform),
            "heuristic" => Ok(ResolvedPolicy::Heuristic(HeuristicPolicy::puct())),
            "neural" => {
                let k = hybrid_et_evals.unwrap_or(DEFAULT_HYBRID_ET_EVALS);
                match (&self.policy, &self.entity_policy) {
                    (Some(v7), Some(et)) if k > 0 => Ok(ResolvedPolicy::Hybrid(
                        RootHybridPolicy::new(Arc::clone(et), Arc::clone(v7), k),
                    )),
                    (Some(v7), _) => Ok(ResolvedPolicy::Neural(v7.as_ref())),
                    (None, Some(et)) => Ok(ResolvedPolicy::Entity(et.as_ref())),
                    (None, None) => Err(refusal(
                        "policy_not_loaded",
                        "call load_policy before requesting neural ISMCTS",
                    )),
                }
            }
            other => Err(refusal(
                "malformed_request",
                format!("unknown policy {other:?}; expected uniform, heuristic or neural"),
            )),
        }
    }

    /// Load compact neural combat policy + value weights (`NeuralWeights` JSON,
    /// #4355) into this engine instance so subsequent `ismcts` / `play_hidden`
    /// calls can run `policy: "neural"` without reparsing weights per move.
    pub fn load_policy(&mut self, weights_json: &str) -> String {
        let weights: NeuralWeights = match serde_json::from_str(weights_json) {
            Ok(weights) => weights,
            Err(error) => return refusal("malformed_policy", format!("weights json: {error}")),
        };
        // v4 adds explicit holdback + character-mechanics features and a Stage-2
        // refit value trunk that improves browser-budget (250-650 iters/dec) play
        // significantly at leaf_value_weight = 0.50 (+5.8% WR on no-potions, +2.6%
        // on 30ms unlimited). Keep 0.35 for legacy v2/v3 weights.
        let leaf_value_weight = if weights.version >= 4 { 0.50 } else { 0.35 };
        let (rollout_kind, rollout_temp) = if weights.rollout_head.is_some() {
            (NeuralRolloutKind::FastLearned, 0.50)
        } else {
            (NeuralRolloutKind::Heuristic, 1.0)
        };
        let config = NeuralConfig {
            puct_c: 1.6,
            fpu_reduction: 0.15,
            prior_temp: 1.0,
            leaf_value_weight,
            rollout_kind,
            rollout_temp,
        };
        match NeuralPolicy::new(weights, config) {
            Ok(policy) => {
                self.policy = Some(Arc::new(policy));
                ok(json!({ "loaded": true }))
            }
            Err(error) => refusal("malformed_policy", error),
        }
    }

    /// Load binary `ETW1` Entity Transformer weights (#4435) into this engine
    /// instance, dequantizing `i8` matrices once on load into `f32` for the
    /// V8 WASM `+simd128` fast path (`~1.09 ms/eval`). When paired with
    /// [`Engine::load_policy`], subsequent `policy: "neural"` calls run
    /// [`RootHybridPolicy`] automatically.
    pub fn load_entity_policy(&mut self, weights_bytes: &[u8]) -> String {
        let weights = match EntityTransformerWeights::from_bytes_f32(weights_bytes) {
            Ok(weights) => weights,
            Err(error) => return refusal("malformed_policy", format!("entity weights: {error}")),
        };
        let params = weights.param_count();
        let d_model = weights.d_model;
        let n_layers = weights.n_layers;
        let schema_version = weights.schema_version;
        let hist_bins = weights.hist_bins;
        let config = EntityPolicyConfig {
            puct_c: 1.6,
            prior_temp: 1.0,
            fpu_reduction: 0.15,
            leaf_value_weight: 0.50,
            rollout_temp: 0.50,
            value_scale: 1.0,
        };
        self.entity_policy = Some(Arc::new(EntityTransformerPolicy::new(
            Arc::new(weights),
            config,
            None,
        )));
        ok(json!({
            "loaded": true,
            "params": params,
            "d_model": d_model,
            "n_layers": n_layers,
            "schema_version": schema_version,
            "hist_bins": hist_bins,
        }))
    }

    /// Evaluate a combat root in Turn-0 pre-draw mode using the loaded
    /// `ETW1`/`ETW2` Entity Transformer (`EntityTransformerWeights::predict_turn0_value`).
    ///
    /// Bit-exact invariant across opening hand draws and deck shuffle order;
    /// returns predicted win probability, expected ending HP / HP loss, and
    /// (for `ETW2` weights with a 41-bin HP histogram) `p10`/`p50`/`p90` HP-loss
    /// quantiles in ~1–2 ms per call.
    pub fn forecast_turn0(&self, id: u32, request: &str) -> String {
        let trimmed = request.trim();
        let request: ForecastTurn0Request = if trimmed.is_empty() {
            ForecastTurn0Request::default()
        } else {
            match serde_json::from_str(trimmed) {
                Ok(request) => request,
                Err(error) => return refusal("malformed_request", error),
            }
        };
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        let Some(entity) = self.entity_policy.as_ref() else {
            return refusal(
                "no_entity_policy",
                "load_entity_policy must be called before forecast_turn0",
            );
        };
        let holdback = match parse_holdback(request.max_potions, &request.hold_slots) {
            Ok(holdback) => holdback,
            Err(response) => return response,
        };
        let val = ValuationContext::infer_from_state(
            &held.state,
            &held.catalog,
            &request.potion_hp_costs,
            request.act_index,
            request.room_tier,
            request.is_final_combat,
        );
        let init_enemy_hp = sts_sim::search::lifecycle_enemy_hp(&held.state).max(1);
        let weights = entity.weights();
        let summaries = CatalogSummary::build(&held.catalog);
        let fc = weights.predict_turn0_value(
            &held.state,
            &held.catalog,
            &summaries,
            init_enemy_hp,
            holdback,
            &val,
        );
        let start_hp = held.state.hp;
        let max_hp = held.state.max_hp.max(1);
        let win_prob = fc.win_prob.clamp(0.0, 1.0);
        let hp_frac = fc
            .expected_hp_frac_hist
            .unwrap_or(fc.hp_frac)
            .clamp(0.0, 1.0);
        let pred_final_hp = hp_frac * f64::from(max_hp);
        let pred_hp_loss = f64::from(start_hp) - pred_final_hp;
        let hist_stats = if fc.hp_hist_probs.is_empty() {
            None
        } else {
            Some(hp_loss_quantiles_from_hist(
                &fc.hp_hist_probs,
                start_hp,
                max_hp,
            ))
        };
        ok(json!({
            "win_prob": win_prob,
            "v_ismcts": fc.v_ismcts,
            "hp_frac": hp_frac,
            "expected_hp_frac_hist": fc.expected_hp_frac_hist,
            "start_hp": start_hp,
            "max_hp": max_hp,
            "pred_final_hp": pred_final_hp,
            "pred_hp_loss": pred_hp_loss,
            "p10_hp_loss": hist_stats.map(|q| q.1),
            "p50_hp_loss": hist_stats.map(|q| q.2),
            "p90_hp_loss": hist_stats.map(|q| q.3),
            "has_hist": hist_stats.is_some(),
            "schema_version": weights.schema_version,
        }))
    }

    /// Information-set MCTS from a live state (`sts_sim::ismcts`, #3436): the
    /// player's moves ranked from what they can observe, the draw order and
    /// every stream's words sampled, never read. The player is taken to know
    /// nothing of the draw pile beyond the document (`DrawKnowledge::none`):
    /// knowledge gained earlier in the fight, such as a card they put on top,
    /// is not carried between calls, which can only make the search more
    /// cautious, never let it see a hidden card.
    ///
    /// Each root action's `rollout_mean` is a visit average under UCB
    /// exploration and `rollout_mean_ci95` its sample interval, not a value
    /// or a confidence interval for one (#3993); `win_rate` and
    /// `mean_final_hp` are over the same iterations. Rank by `visits`.
    pub fn ismcts(&self, id: u32, request: &str) -> String {
        let request: IsmctsRequest = match serde_json::from_str(request) {
            Ok(request) => request,
            Err(error) => return refusal("malformed_request", error),
        };
        if !(1..=MAX_ISMCTS_ITERATIONS).contains(&request.iterations) {
            return refusal(
                "malformed_request",
                format!("iterations must be 1..={MAX_ISMCTS_ITERATIONS}"),
            );
        }
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        let holdback = match parse_holdback(request.max_potions, &request.hold_slots) {
            Ok(holdback) => holdback,
            Err(response) => return response,
        };
        let resolved = match self.resolve_policy(request.policy.as_deref(), request.hybrid_et_evals)
        {
            Ok(policy) => policy,
            Err(response) => return response,
        };
        let mut params = IsmctsParams::new(Information::Hidden, request.iterations, request.seed);
        params.dedup_actions = true;
        if let Some(max_turns) = request.max_turns {
            params.horizon = max_turns;
        }
        params.holdback = holdback;
        params.potion_hp_costs = request.potion_hp_costs;
        if let Some(w) = request.hp_reward_weight {
            params.hp_reward_weight = w;
        }
        if let Some(dl) = request.detect_lethal {
            params.detect_lethal = dl;
        }
        if let Some(pd) = request.prune_dominated_order {
            params.prune_dominated_order = pd;
        }
        if resolved.as_dyn().leaf_value_weight() > 0.35 {
            params.leaf_value_anneal = Some(LeafValueAnneal {
                end_weight: 0.25,
                start_iter: 500,
                end_iter: 1200,
            });
        }
        let budget = match request.min_iterations {
            Some(min_iters) if min_iters > 0 => SearchBudget::adaptive(
                min_iters,
                request.max_millis,
                request
                    .hard_max_millis
                    .or_else(|| request.max_millis.map(|ms| ms.saturating_mul(4).max(300))),
            ),
            _ => SearchBudget::flat_millis(request.max_millis),
        };
        let result = match ismcts::search_with_policy_budget(
            &held.state,
            &DrawKnowledge::none(),
            &held.catalog,
            &params,
            resolved.as_dyn(),
            budget,
        ) {
            Ok(result) => result,
            Err(error) => return refusal("ismcts_refused", format!("{error:?}")),
        };
        let wire = |action: Action| ExactSolveActionV1::from(action);
        ok(json!({
            "policy": resolved.name(),
            "recommended": result.recommended.map(wire),
            "iterations": result.iterations,
            "transitions": result.transitions,
            "nodes": result.nodes,
            "refusals": result.refusals,
            "root": result.root.iter().map(|stat| json!({
                "action": wire(stat.action),
                "visits": stat.visits,
                "rollout_mean": stat.mean,
                "rollout_mean_ci95": stat.ci95,
                "win_rate": stat.win_rate,
                "mean_final_hp": stat.mean_final_hp,
            })).collect::<Vec<_>>(),
        }))
    }

    /// Closed-loop hidden-information play from a live state (#4354 / #4355):
    /// plays `worlds` (1..=32) complete fights re-planning at every decision
    /// using only player-visible state and tracked [`DrawKnowledge`]. World 0
    /// is the true fight (returning its full replayable `actions` wire list);
    /// worlds `1..worlds` are sampled from the root information set.
    pub fn play_hidden(&self, id: u32, request: &str) -> String {
        let request: PlayHiddenRequest = match serde_json::from_str(request) {
            Ok(request) => request,
            Err(error) => return refusal("malformed_request", error),
        };
        if !(1..=MAX_ISMCTS_ITERATIONS).contains(&request.iterations) {
            return refusal(
                "malformed_request",
                format!("iterations must be 1..={MAX_ISMCTS_ITERATIONS}"),
            );
        }
        let worlds = request.worlds.unwrap_or(1);
        if !(1..=MAX_PLAY_HIDDEN_WORLDS).contains(&worlds) {
            return refusal(
                "malformed_request",
                format!("worlds must be 1..={MAX_PLAY_HIDDEN_WORLDS}"),
            );
        }
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        let holdback = match parse_holdback(request.max_potions, &request.hold_slots) {
            Ok(holdback) => holdback,
            Err(response) => return response,
        };
        if let Err(err) = ismcts::validate_potion_costs(&held.state, &request.potion_hp_costs) {
            return refusal("ismcts_refused", format!("{err:?}"));
        }
        let has_potion_costs = request.potion_hp_costs.iter().any(|&c| c > 0.0);
        let root_occupied_slots = if has_potion_costs {
            ismcts::occupied_belt_slots(&held.state)
        } else {
            0
        };
        let resolved = match self.resolve_policy(request.policy.as_deref(), request.hybrid_et_evals)
        {
            Ok(policy) => policy,
            Err(response) => return response,
        };
        let started = Instant::now();
        let start_hp = held.state.hp;
        let max_turns = request.max_turns.unwrap_or(30);
        let mut events = Vec::new();
        let mut legal_buf = LegalActionBuffer::new();
        let mut true_world_json = Value::Null;
        let mut worlds_json = Vec::with_capacity(worlds as usize);
        let mut played_hps: Vec<i32> = Vec::new();
        let mut wins = 0u32;
        let mut refused_count = 0u32;
        let mut potions_sum = 0u64;
        let mut revives_sum = 0u64;
        let mut true_world_revives = 0u32;

        for w in 0..worlds {
            let mut state = if w == 0 {
                held.state.clone()
            } else {
                hidden::sample_world(
                    &held.state,
                    &DrawKnowledge::none(),
                    &mut PolicyRng(0x504c_4159_0000_0000 ^ request.seed ^ u64::from(w)),
                )
            };
            let mut know = DrawKnowledge::none();
            let mut decisions = 0u64;
            let mut potions_used = 0u32;
            let mut drunk_root_slots = 0u64;
            let mut remaining_costs = request.potion_hp_costs.clone();
            let mut line: Vec<ExactSolveActionV1> = Vec::new();
            let mut world_refusal: Option<String> = None;

            while !state.history.over && state.hp > 0 && state.turn <= max_turns && decisions < 400
            {
                let mut step_holdback = holdback;
                if let Some(max) = step_holdback.max_drinks {
                    step_holdback.max_drinks = Some(max.saturating_sub(potions_used));
                }
                if has_potion_costs {
                    ismcts::clear_empty_potion_costs(&state, &mut remaining_costs);
                }
                let allowed: Vec<Action> =
                    engine::legal_actions_into(&state, &held.catalog, &mut legal_buf)
                        .iter()
                        .copied()
                        .filter(|a| step_holdback.allows(a, 0))
                        .collect();
                if allowed.is_empty() {
                    world_refusal = Some("no allowed legal actions".to_string());
                    break;
                }
                let action = if allowed.len() == 1 {
                    allowed[0]
                } else {
                    let mut params = IsmctsParams::new(
                        Information::Hidden,
                        request.iterations,
                        request.seed ^ (u64::from(w) << 16) ^ decisions,
                    );
                    params.dedup_actions = true;
                    params.horizon = max_turns;
                    params.holdback = step_holdback;
                    params.detect_lethal = request.detect_lethal.unwrap_or(true);
                    // Closed-loop play benefits from depth-1 move-order dominance
                    // pruning at tight budgets (e.g. `Strike -> Sow` over `Sow -> Strike`
                    // against Bygone Effigy's Slow); `ismcts` / `review_hidden` keep
                    // `false` by default so sibling root Q values stay unshifted for
                    // `scan-signal`.
                    params.prune_dominated_order = request.prune_dominated_order.unwrap_or(true);
                    if let Some(w) = request.hp_reward_weight {
                        params.hp_reward_weight = w;
                    }
                    if resolved.is_neural() {
                        params.root_mode = RootSearchMode::CompletedQ {
                            c_visit: 50.0,
                            c_scale: 0.25,
                            q_shrink: 8.0,
                        };
                        if resolved.as_dyn().leaf_value_weight() > 0.35 {
                            params.leaf_value_anneal = Some(LeafValueAnneal {
                                end_weight: 0.25,
                                start_iter: 500,
                                end_iter: 1200,
                            });
                        }
                    }
                    if has_potion_costs {
                        params.potion_hp_costs = remaining_costs.clone();
                    }
                    let play_budget = play_hidden_search_budget(
                        request.iterations,
                        request.min_iterations,
                        request.max_millis,
                        request.hard_max_millis,
                        allowed.len(),
                    );
                    match ismcts::search_with_policy_budget(
                        &state,
                        &know,
                        &held.catalog,
                        &params,
                        resolved.as_dyn(),
                        play_budget,
                    ) {
                        Ok(res) => match res.recommended {
                            Some(a) => a,
                            None => {
                                world_refusal = Some("no recommended action".to_string());
                                break;
                            }
                        },
                        Err(err) => {
                            if w == 0 && decisions == 0 {
                                return refusal("ismcts_refused", format!("{err:?}"));
                            }
                            world_refusal = Some(format!("{err:?}"));
                            break;
                        }
                    }
                };
                if let Action::UsePotion { slot, .. } = action {
                    potions_used += 1;
                    if has_potion_costs && slot < 64 {
                        let bit = 1u64 << slot;
                        if root_occupied_slots & bit != 0 {
                            drunk_root_slots |= bit;
                        }
                        if let Some(cost) = remaining_costs.get_mut(usize::from(slot)) {
                            *cost = 0.0;
                        }
                    }
                }
                if w == 0 {
                    line.push(ExactSolveActionV1::from(action));
                }
                let next =
                    match engine::apply_action_into(&state, &held.catalog, &action, &mut events) {
                        Ok(next) => next,
                        Err(err) => {
                            world_refusal = Some(format!("{err:?}"));
                            break;
                        }
                    };
                know = match hidden::observe_step(&held.catalog, &state, &know, &next, &events) {
                    Ok(next_know) => next_know,
                    Err(err) => {
                        world_refusal = Some(format!("{err:?}"));
                        break;
                    }
                };
                state = next;
                decisions += 1;
            }

            if let Some(detail) = world_refusal {
                refused_count += 1;
                let entry = json!({
                    "world": w,
                    "status": "refused",
                    "detail": detail,
                });
                if w == 0 {
                    true_world_json = json!({
                        "status": "refused",
                        "detail": detail,
                        "start_hp": start_hp,
                        "actions": line,
                    });
                }
                worlds_json.push(entry);
            } else {
                let won =
                    state.history.over && state.hp > 0 && state.monsters.iter().all(|m| m.hp <= 0);
                let final_hp = if won { state.hp } else { 0 };
                let (revives_used, lizard_tail_used, fairies_used) =
                    ismcts::revives_consumed_since(&held.state, &state);
                let potion_hp_cost =
                    ismcts::potion_hp_cost_spent(&request.potion_hp_costs, drunk_root_slots);
                if won {
                    wins += 1;
                }
                played_hps.push(final_hp);
                potions_sum += u64::from(potions_used);
                revives_sum += u64::from(revives_used);
                let mut entry = json!({
                    "world": w,
                    "status": "played",
                    "won": won,
                    "final_hp": final_hp,
                    "turns": state.turn,
                    "potions_used": potions_used,
                    "revives_used": revives_used,
                    "decisions": decisions,
                });
                if has_potion_costs {
                    entry["potion_hp_cost"] = json!(potion_hp_cost);
                    entry["net_hp"] = json!(if won {
                        f64::from(final_hp) - potion_hp_cost
                    } else {
                        0.0
                    });
                }
                if w == 0 {
                    true_world_revives = revives_used;
                    let mut tw = json!({
                        "status": "played",
                        "won": won,
                        "start_hp": start_hp,
                        "final_hp": final_hp,
                        "turns": state.turn,
                        "potions_used": potions_used,
                        "revives_used": revives_used,
                        "lizard_tail_used": lizard_tail_used,
                        "fairies_used": fairies_used,
                        "decisions": decisions,
                        "actions": line,
                    });
                    if has_potion_costs {
                        tw["potion_hp_cost"] = json!(potion_hp_cost);
                        tw["net_hp"] = json!(if won {
                            f64::from(final_hp) - potion_hp_cost
                        } else {
                            0.0
                        });
                    }
                    true_world_json = tw;
                }
                worlds_json.push(entry);
            }
        }

        let played = played_hps.len() as u32;
        played_hps.sort_unstable();
        let median_final_hp = if played_hps.is_empty() {
            0.0
        } else if played_hps.len() % 2 == 1 {
            f64::from(played_hps[played_hps.len() / 2])
        } else {
            let mid = played_hps.len() / 2;
            f64::from(played_hps[mid - 1] + played_hps[mid]) / 2.0
        };
        let mean_final_hp = if played == 0 {
            0.0
        } else {
            played_hps.iter().map(|&h| f64::from(h)).sum::<f64>() / f64::from(played)
        };
        let win_rate = if played == 0 {
            0.0
        } else {
            f64::from(wins) / f64::from(played)
        };
        let mean_potions = if played == 0 {
            0.0
        } else {
            potions_sum as f64 / f64::from(played)
        };
        let mean_revives = if played == 0 {
            0.0
        } else {
            revives_sum as f64 / f64::from(played)
        };

        ok(json!({
            "policy": resolved.name(),
            "true_world": true_world_json,
            "worlds": worlds_json,
            "summary": {
                "played": played,
                "refused": refused_count,
                "win_rate": win_rate,
                "mean_final_hp": mean_final_hp,
                "median_final_hp": median_final_hp,
                "min_final_hp": played_hps.first().copied().unwrap_or(0),
                "max_final_hp": played_hps.last().copied().unwrap_or(0),
                "mean_potions": mean_potions,
                "mean_revives": mean_revives,
                "revives_used": true_world_revives,
            },
            "elapsed_ms": started.elapsed().as_millis() as u64,
        }))
    }

    /// Two-phase hidden-information turning-point analysis (#4354) over a
    /// player's recorded action list (`ExactSolveActionV1` wire format) from a
    /// live root state. Matches the player's remaining potion restraint at
    /// every step unless `max_potions` / `hold_slots` are supplied explicitly.
    pub fn review_hidden(&self, id: u32, request: &str) -> String {
        let request: ReviewHiddenRequest = match serde_json::from_str(request) {
            Ok(request) => request,
            Err(error) => return refusal("malformed_request", error),
        };
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        let mut actions = Vec::with_capacity(request.actions.len());
        for (i, wire) in request.actions.into_iter().enumerate() {
            match Action::try_from(wire) {
                Ok(act) => actions.push(act),
                Err(detail) => {
                    return refusal("malformed_action", format!("step {i}: {detail}"));
                }
            }
        }
        let holdback = if request.max_potions.is_some() || !request.hold_slots.is_empty() {
            match parse_holdback(request.max_potions, &request.hold_slots) {
                Ok(hb) => HoldbackMode::Fixed(hb),
                Err(response) => return response,
            }
        } else {
            HoldbackMode::MatchPlayerRemaining
        };
        let resolved = match self.resolve_policy(request.policy.as_deref(), request.hybrid_et_evals)
        {
            Ok(policy) => policy,
            Err(response) => return response,
        };
        let defaults = ReviewConfig::default();
        let phase1_iterations = request
            .phase1_iterations
            .unwrap_or(defaults.phase1_iterations);
        let phase2_iterations = request
            .phase2_iterations
            .unwrap_or(defaults.phase2_iterations);
        if !(1..=MAX_ISMCTS_ITERATIONS).contains(&phase1_iterations)
            || !(1..=MAX_ISMCTS_ITERATIONS).contains(&phase2_iterations)
        {
            return refusal(
                "malformed_request",
                format!("iterations must be 1..={MAX_ISMCTS_ITERATIONS}"),
            );
        }
        let max_candidates = request.max_candidates.unwrap_or(defaults.max_candidates);
        if !(1..=MAX_REVIEW_CANDIDATES).contains(&max_candidates) {
            return refusal(
                "malformed_request",
                format!("max_candidates must be 1..={MAX_REVIEW_CANDIDATES}"),
            );
        }
        let phase2_worlds = request.phase2_worlds.unwrap_or(defaults.phase2_worlds);
        if !(1..=MAX_REVIEW_WORLDS).contains(&phase2_worlds) {
            return refusal(
                "malformed_request",
                format!("phase2_worlds must be 1..={MAX_REVIEW_WORLDS}"),
            );
        }
        let config = ReviewConfig {
            phase1_iterations,
            phase1_min_iterations: request
                .phase1_min_iterations
                .unwrap_or(defaults.phase1_min_iterations),
            phase1_max_millis: request.phase1_max_millis.or(defaults.phase1_max_millis),
            max_candidates,
            phase2_worlds,
            phase2_iterations,
            phase2_min_iterations: request
                .phase2_min_iterations
                .unwrap_or(defaults.phase2_min_iterations),
            phase2_max_millis: request.phase2_max_millis.or(defaults.phase2_max_millis),
            horizon: request.max_turns.unwrap_or(defaults.horizon),
            seed: request.seed.unwrap_or(defaults.seed),
            holdback,
            min_phase1_visit_gap: request
                .min_phase1_visit_gap
                .unwrap_or(defaults.min_phase1_visit_gap),
        };
        match ismcts_review::review_hidden(
            &held.state,
            &held.catalog,
            &actions,
            &config,
            resolved.as_dyn(),
            resolved.name(),
        ) {
            Ok(report) => ok(serde_json::to_value(report).expect("review report serializes")),
            Err(ReviewRefusal::InvalidConfig(detail)) => refusal("malformed_request", detail),
            Err(ReviewRefusal::EmptyReplay) => refusal("empty_replay", "actions list is empty"),
            Err(ReviewRefusal::IllegalHumanAction { step, detail }) => {
                refusal("illegal_human_action", format!("step {step}: {detail}"))
            }
            Err(ReviewRefusal::HiddenStep { step, detail }) => {
                refusal("hidden_refused", format!("step {step}: {detail}"))
            }
            Err(ReviewRefusal::Ismcts { step, detail }) => {
                refusal("ismcts_refused", format!("step {step}: {detail}"))
            }
        }
    }

    /// The state's canonical v2 document and digest. `document` is embedded
    /// as JSON; a host that needs it as text (to pass back into `load` or a
    /// solve request) should use [`Engine::project_text`].
    pub fn project(&self, id: u32) -> String {
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        match HotBoundary::try_to_canonical(&held.state, &held.catalog) {
            Ok(document) => ok(json!({
                "document": serde_json::to_value(&document).expect("canonical state serializes"),
                "digest": document.differential_digest(),
            })),
            Err(error) => refusal("projection_refused", error),
        }
    }

    /// A won state written back into the node-entry save it was rooted from,
    /// as the game's post-fight save (`sts_sim::entry::post_fight`, #4091).
    /// The request is `{"save": <the save's text>, "room": "monster" |
    /// "elite" | "boss"}`; the answer is `{"ok": {"save": <text>}}`, the same
    /// JSON shape and key order as the save it was given.
    pub fn post_fight_save(&self, id: u32, request: &str) -> String {
        let request: PostFightRequest = match serde_json::from_str(request) {
            Ok(request) => request,
            Err(error) => return refusal("malformed_request", error),
        };
        let Some(room) = RoomType::parse(&request.room) else {
            return refusal(
                "malformed_request",
                format!("room {:?} is not monster, elite or boss", request.room),
            );
        };
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        let document = match HotBoundary::try_to_canonical(&held.state, &held.catalog) {
            Ok(document) => document,
            Err(error) => return refusal("projection_refused", error),
        };
        match post_fight::post_fight_save(&document, &request.save, room) {
            Ok(save) => ok(json!({ "save": save })),
            Err(error) => refusal(error.class(), error),
        }
    }

    /// The state's canonical v2 document as bare text, the form `load` and
    /// the `entry` of a solve request take. On failure, a refusal object.
    pub fn project_text(&self, id: u32) -> String {
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        match HotBoundary::try_to_canonical(&held.state, &held.catalog) {
            Ok(document) => serde_json::to_string(&document).expect("canonical state serializes"),
            Err(error) => refusal("projection_refused", error),
        }
    }

    /// Each monster's displayed intent (presentation only), as `diff-serve`'s
    /// `intents`: damage fields only where the engine proves them exact.
    pub fn intents(&self, id: u32) -> String {
        let Some(held) = self.states.get(&id) else {
            return unknown_state(id);
        };
        let intents: Vec<Value> = engine::turn::monster_intents(&held.state, &held.catalog)
            .into_iter()
            .map(|intent| {
                let mut entry = json!({ "uid": intent.uid, "intent": intent.intent });
                if let (Some(damage), Some(hits)) = (intent.damage, intent.hits) {
                    entry["intent_damage"] = json!(damage);
                    entry["intent_hits"] = json!(hits);
                }
                entry
            })
            .collect();
        ok(json!({ "intents": intents }))
    }

    /// Release a state. Other states, including ones derived from it, stay.
    pub fn drop_state(&mut self, id: u32) -> String {
        match self.states.remove(&id) {
            Some(_) => ok(json!({ "dropped": id })),
            None => unknown_state(id),
        }
    }

    /// How many states are live (for a host's leak checks).
    #[must_use]
    pub fn live_states(&self) -> usize {
        self.states.len()
    }
}

/// One `sts-sim-exact-solve-v1` request, answered exactly as `sts-sim
/// exact-solve` answers it (including `memo_budget_bytes`, #3470).
#[must_use]
pub fn solve(request: &str) -> String {
    let mut out = Vec::new();
    exact_solve_v1::serve(request.as_bytes(), &mut out).expect("writing to a Vec cannot fail");
    let mut text = String::from_utf8(out).expect("serde_json writes UTF-8");
    if text.ends_with('\n') {
        text.pop();
    }
    text
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplayRequest {
    entry: CanonicalStateV2,
    actions: Vec<ExactSolveActionV1>,
}

/// Replay a claimed line from a root and report its terminal digest: the
/// primitive a server uses to check a client's solve (#3507). It goes through
/// the same solo/boundary/admission gates as `solve`
/// (`exact_solve_v1::replay_actions`). Comparing the digest and objective
/// with the claim is the caller's job.
#[must_use]
pub fn replay(request: &str) -> String {
    let request: ReplayRequest = match serde_json::from_str(request) {
        Ok(request) => request,
        Err(error) => return refusal("malformed_request", error),
    };
    match exact_solve_v1::replay_actions(&request.entry, &request.actions) {
        Ok(final_digest) => ok(json!({ "final_digest": final_digest })),
        Err(error) => json!({ "refusal": error }).to_string(),
    }
}

/// One bounded search (#3419): `sts-sim search`'s arguments, with the entry's
/// document in place of its path. `max_turns` is the search horizon.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchRequest {
    entry: CanonicalStateV2,
    mode: String,
    seed: u64,
    seconds: f64,
    max_turns: i16,
    #[serde(default)]
    max_playouts: Option<u64>,
    /// The potion holdback (`--max-potions`, `--hold-slot`): at most this
    /// many drinks, and never the entry belt's potion in a held slot.
    #[serde(default)]
    max_potions: Option<u32>,
    #[serde(default)]
    hold_slots: Vec<u8>,
    /// Optional per-slot potion HP penalties (#4412): deducted from terminal
    /// fight value when the entry belt's potion in that slot is consumed.
    #[serde(default)]
    potion_hp_costs: Vec<f32>,
    /// The run objective (#4077): HP-equivalent weights for what the fight
    /// changes beyond itself. Absent, a win is ranked by end HP alone, as
    /// it always was.
    #[serde(default)]
    objective: Option<Objective>,
    /// Stop early at the next [`sts_cancel_searches`] after this epoch
    /// ([`sts_search_epoch`]); absent, the search runs its whole budget.
    #[serde(default)]
    cancel_epoch: Option<u64>,
}

/// Run the review worker's bounded search (`sts_sim::search`, UCT or random
/// playouts) and answer with exactly the report `sts-sim search` prints. Its
/// `best` is an achieved line replayed from the entry, never an optimum.
#[must_use]
pub fn search(request: &str) -> String {
    let request: SearchRequest = match serde_json::from_str(request) {
        Ok(request) => request,
        Err(error) => return refusal("malformed_request", error),
    };
    let mut params = SearchParams::new(&request.mode, request.seed, request.seconds);
    params.horizon = request.max_turns;
    params.cancel_epoch = request.cancel_epoch;
    if let Some(max_playouts) = request.max_playouts {
        params.max_playouts = max_playouts;
    }
    let report = if !request.potion_hp_costs.is_empty() {
        search_document_scored_with_potion_costs(
            &request.entry,
            &params,
            request.max_potions,
            &request.hold_slots,
            &request.potion_hp_costs,
            request.objective.as_ref(),
        )
    } else if let Some(objective) = &request.objective {
        search_document_scored(
            &request.entry,
            &params,
            request.max_potions,
            &request.hold_slots,
            Some(objective),
        )
    } else if request.max_potions.is_none() && request.hold_slots.is_empty() {
        search_document(&request.entry, &params)
    } else {
        search_document_holding(
            &request.entry,
            &params,
            request.max_potions,
            &request.hold_slots,
        )
    };
    match report {
        Ok(report) => ok(report),
        Err(error) => refusal("search_refused", error),
    }
}

/// One `forecast_turn0` request: Turn-0 pre-draw `ETW2` combat valuation on a
/// live state without running rollouts.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ForecastTurn0Request {
    #[serde(default)]
    max_potions: Option<u32>,
    #[serde(default)]
    hold_slots: Vec<u8>,
    #[serde(default)]
    potion_hp_costs: Vec<f32>,
    #[serde(default)]
    act_index: Option<i8>,
    #[serde(default)]
    room_tier: Option<u8>,
    #[serde(default)]
    is_final_combat: Option<bool>,
}

/// Compute `(mean_loss, p10_loss, p50_loss, p90_loss)` from an `ETW2`
/// remaining-HP histogram (matches `solver/tools/elf_test_solve.py`).
///
/// Each bin `k` in `0..B` represents remaining final HP fraction centered at
/// `(k + 0.5) / B` (`0` = death / full loss, `1` = full `max_hp`). We walk
/// from high remaining HP (lowest loss, `p10`) to low remaining HP (worst-case
/// loss, `p90`).
fn hp_loss_quantiles_from_hist(probs: &[f32], start_hp: i32, max_hp: i32) -> (f64, f64, f64, f64) {
    let n = probs.len();
    if n == 0 || max_hp <= 0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let nf = n as f64;
    let start_f = f64::from(start_hp);
    let max_f = f64::from(max_hp);
    let total: f64 = probs.iter().map(|&p| f64::from(p).max(0.0)).sum();
    let inv_total = if total > 1e-12 { 1.0 / total } else { 1.0 / nf };
    let use_uniform = total <= 1e-12;

    let mut pairs: Vec<(f64, f64)> = Vec::with_capacity(n);
    let mut mean_loss = 0.0;
    for k in (0..n).rev() {
        let center_frac = (k as f64 + 0.5) / nf;
        let rem_hp = center_frac * max_f;
        let loss = (start_f - rem_hp).max(0.0);
        let p = if use_uniform {
            inv_total
        } else {
            f64::from(probs[k]).max(0.0) * inv_total
        };
        pairs.push((loss, p));
        mean_loss += loss * p;
    }

    let quantile = |q: f64| -> f64 {
        let mut cdf = 0.0;
        for &(loss, p) in &pairs {
            cdf += p;
            if cdf >= q {
                return loss;
            }
        }
        pairs.last().map_or(0.0, |&(loss, _)| loss)
    };

    (mean_loss, quantile(0.10), quantile(0.50), quantile(0.90))
}

/// One `ismcts` request: the iteration budget, the policy seed, and optional
/// turn horizon (`IsmctsParams::horizon`, 30 when absent), wall-clock cap,
/// potion holdback, and policy name (`"uniform"`, `"heuristic"`, `"neural"`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IsmctsRequest {
    iterations: u64,
    seed: u64,
    #[serde(default)]
    max_turns: Option<i16>,
    #[serde(default)]
    max_millis: Option<u64>,
    #[serde(default)]
    min_iterations: Option<u64>,
    #[serde(default)]
    hard_max_millis: Option<u64>,
    #[serde(default)]
    max_potions: Option<u32>,
    #[serde(default)]
    hold_slots: Vec<u8>,
    #[serde(default)]
    potion_hp_costs: Vec<f32>,
    #[serde(default)]
    policy: Option<String>,
    #[serde(default)]
    hp_reward_weight: Option<f64>,
    #[serde(default)]
    detect_lethal: Option<bool>,
    #[serde(default)]
    prune_dominated_order: Option<bool>,
    #[serde(default)]
    hybrid_et_evals: Option<usize>,
}

/// One `play_hidden` request: closed-loop hidden-information play across
/// `worlds` (1..=32, World 0 = true fight).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlayHiddenRequest {
    iterations: u64,
    seed: u64,
    #[serde(default)]
    max_turns: Option<i16>,
    #[serde(default)]
    max_millis: Option<u64>,
    #[serde(default)]
    min_iterations: Option<u64>,
    #[serde(default)]
    hard_max_millis: Option<u64>,
    #[serde(default)]
    max_potions: Option<u32>,
    #[serde(default)]
    hold_slots: Vec<u8>,
    #[serde(default)]
    potion_hp_costs: Vec<f32>,
    #[serde(default)]
    policy: Option<String>,
    #[serde(default)]
    worlds: Option<u32>,
    #[serde(default)]
    hp_reward_weight: Option<f64>,
    #[serde(default)]
    detect_lethal: Option<bool>,
    #[serde(default)]
    prune_dominated_order: Option<bool>,
    #[serde(default)]
    hybrid_et_evals: Option<usize>,
}

/// One `review_hidden` request (#4354): two-phase turning-point analysis over
/// the player's recorded action sequence from a live root state.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewHiddenRequest {
    actions: Vec<ExactSolveActionV1>,
    #[serde(default)]
    seed: Option<u64>,
    #[serde(default)]
    max_turns: Option<i16>,
    #[serde(default)]
    phase1_iterations: Option<u64>,
    #[serde(default)]
    phase1_min_iterations: Option<u64>,
    #[serde(default)]
    phase1_max_millis: Option<u64>,
    #[serde(default)]
    max_candidates: Option<usize>,
    #[serde(default)]
    phase2_worlds: Option<u32>,
    #[serde(default)]
    phase2_iterations: Option<u64>,
    #[serde(default)]
    phase2_min_iterations: Option<u64>,
    #[serde(default)]
    phase2_max_millis: Option<u64>,
    #[serde(default)]
    min_phase1_visit_gap: Option<f64>,
    #[serde(default)]
    max_potions: Option<u32>,
    #[serde(default)]
    hold_slots: Vec<u8>,
    #[serde(default)]
    policy: Option<String>,
    #[serde(default)]
    hybrid_et_evals: Option<usize>,
}

/// One call's iteration ceiling: a page runs a budget as several calls, so
/// each stays short enough to report between.
const MAX_ISMCTS_ITERATIONS: u64 = 10_000_000;

/// Maximum worlds per `play_hidden` call.
const MAX_PLAY_HIDDEN_WORLDS: u32 = 32;

/// One `entry` request: the `sts-sim entry` flags the census uses, with the
/// file's **text** in place of its path. Absent `opening` builds only the
/// `sts-sim-entry-v1` facts, as the CLI does without `--opening`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryRequest {
    build: String,
    #[serde(default)]
    save: Option<String>,
    #[serde(default)]
    capture_run: Option<String>,
    #[serde(default)]
    encounter: Option<String>,
    #[serde(default)]
    node_type: Option<String>,
    #[serde(default)]
    opening: bool,
    #[serde(default)]
    native_checkpoints: bool,
    /// Leave one relic or deck card out of the entry facts before the
    /// opening (#1139, `sts_sim::entry::without`). Needs `opening`.
    #[serde(default)]
    without: Option<WithoutRequest>,
}

/// The item a leave-one-out root leaves out: `{"relic": "RELIC.VAJRA"}`, or
/// `{"card": {"id": "CARD.BASH", "upgrade_level": 1, "enchantment": null}}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum WithoutRequest {
    Relic(String),
    Card(WithoutCard),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WithoutCard {
    id: String,
    #[serde(default)]
    upgrade_level: i64,
    #[serde(default)]
    enchantment: Option<String>,
}

/// [`Engine::post_fight_save`]'s request.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PostFightRequest {
    save: String,
    room: String,
}

/// Build one fight's entry from a save's text: byte for byte what
/// `sts-sim entry --build B (--save|--capture-run) PATH [--encounter E]
/// [--node-type K] [--opening [--native-checkpoints]]` prints
/// (`entry::cli::main`, minus the file read). An argv-shaped mistake (no or
/// unadmitted build, both or neither input, checkpoints without an opening)
/// is a `{"refusal": ...}`, as the CLI's exit-2 cases are. An *entry* refusal
/// is the CLI's normal refusal document.
///
/// `without` (#1139) leaves one relic or deck card out before the opening and
/// has no CLI flag: the root is the one `--opening` would print for a save
/// without that item, under `sts_sim::entry::without`'s rules.
#[must_use]
pub fn entry(request: &str) -> String {
    use sts_sim::catalog::GameBuild;
    use sts_sim::entry::opening::OpeningOptions;
    use sts_sim::entry::{EntryInput, EntryRequest as Request};

    let request: EntryRequest = match serde_json::from_str(request) {
        Ok(request) => request,
        Err(error) => return refusal("malformed_request", error),
    };
    let Some(build) = GameBuild::from_str(&request.build) else {
        return refusal(
            "unadmitted_build",
            format!(
                "unadmitted game build {:?}; the admitted set is \
                 sim/builds.json and grows forward only",
                request.build
            ),
        );
    };
    let input = match (&request.save, &request.capture_run) {
        (Some(text), None) => EntryInput::Save(text),
        (None, Some(text)) => EntryInput::CaptureRun(text),
        (None, None) => return refusal("missing_input", "one of save or capture_run is required"),
        (Some(_), Some(_)) => {
            return refusal(
                "conflicting_inputs",
                "save and capture_run are different input schemas; give exactly one",
            );
        }
    };
    if request.without.is_some() && (!request.opening || request.native_checkpoints) {
        return refusal(
            "without_needs_a_plain_opening",
            "without needs opening, and records no native checkpoints",
        );
    }
    if request.native_checkpoints && !request.opening {
        return refusal(
            "native_checkpoints_need_an_opening",
            "native_checkpoints needs opening",
        );
    }
    let entry_request = Request {
        input,
        encounter_id: request.encounter.as_deref(),
        node_type: request.node_type.as_deref(),
        game_build: build,
        mcr_splice: false,
    };
    let value = if request.opening {
        let options = OpeningOptions {
            mcr_first_checksum: None,
            record_native_checkpoints: request.native_checkpoints,
            vacuum_dummy_hp: None,
        };
        match request.without {
            None => sts_sim::entry::build_root_with(&entry_request, &options).to_json(),
            Some(without) => {
                use sts_sim::entry::without::Omission;
                let omission = match without {
                    WithoutRequest::Relic(id) => Omission::Relic(id),
                    WithoutRequest::Card(card) => Omission::Card {
                        id: card.id,
                        upgrade_level: card.upgrade_level,
                        enchantment: card.enchantment,
                    },
                };
                sts_sim::entry::build_root_without(&entry_request, &options, &omission).to_json()
            }
        }
    } else {
        sts_sim::entry::build(&entry_request).to_json()
    };
    serde_json::to_string(&value).expect("an entry document serializes")
}

/// What one capture (`.mcr` bytes) says about which fight it records
/// (`sts_sim::recorded::capture_summary`, #3578): the inputs a caller needs to
/// pair a run's captures with its fights, without the decoded document
/// crossing the boundary.
#[must_use]
pub fn capture_summary(mcr: &[u8]) -> String {
    match sts_sim::mcr::decode(mcr) {
        Ok(replay) => ok(sts_sim::recorded::capture_summary(&replay)),
        Err(error) => refusal(error.code, error.detail),
    }
}

/// The player's own line (#3578): decode the capture, resolve every recorded
/// input to an engine action from `entry` (a canonical root, as text) and
/// apply it. `max_selection_answers` bounds one selection's offered answers
/// (0 is no limit; see `RecordedOptions`). Answers `{actions, step_digests,
/// terminal, nonrepresentative_uids}`, or a refusal whose `code` is the
/// divergence class and which also carries `step` and `turn`.
#[must_use]
pub fn recorded_line(entry: &str, mcr: &[u8], max_selection_answers: u32) -> String {
    let entry: CanonicalStateV2 = match serde_json::from_str(entry) {
        Ok(entry) => entry,
        Err(error) => return refusal("malformed_entry", error),
    };
    let replay = match sts_sim::mcr::decode(mcr) {
        Ok(replay) => replay,
        Err(error) => return refusal(error.code, error.detail),
    };
    let options = sts_sim::recorded::RecordedOptions {
        max_selection_answers: (max_selection_answers > 0)
            .then_some(max_selection_answers as usize),
    };
    match sts_sim::recorded::recorded_line_with(&entry, &replay, &options) {
        Ok(line) => ok(json!({
            "actions": line.actions,
            "step_digests": line.step_digests,
            "terminal": line.terminal,
            "nonrepresentative_uids": line.nonrepresentative_uids,
        })),
        Err(diverged) => json!({ "refusal": {
            "code": diverged.check, "detail": diverged.detail,
            "step": diverged.step, "turn": diverged.turn,
        } })
        .to_string(),
    }
}

// ---------------------------------------------------------------------------
// C ABI
// ---------------------------------------------------------------------------

thread_local! {
    static ENGINE: RefCell<Engine> = RefCell::new(Engine::default());
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Run one export's body, answering a panic with an `engine_panic` refusal
/// instead of letting it cross the C ABI.
///
/// The wasm build keeps `panic = "abort"`, where this is a plain call. A
/// native host that loads the engine in-process (the CuckChair mod, #4077)
/// builds with `panic = "unwind"`, so an engine bug hands the host a refusal
/// rather than aborting the host's process. A host should treat the request
/// as failed and stop using the fight it belonged to.
fn guarded(body: impl FnOnce() -> String) -> String {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(text) => text,
        Err(payload) => {
            let detail = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic with no message".to_owned());
            refusal("engine_panic", detail)
        }
    }
}

fn answer(text: String) -> u32 {
    OUT.with(|out| {
        let mut out = out.borrow_mut();
        *out = text.into_bytes();
        u32::try_from(out.len()).expect("responses are under 4 GiB")
    })
}

/// Take ownership of a request buffer from [`sts_alloc`].
fn take(ptr: *mut u8, len: u32) -> String {
    // SAFETY: `ptr` came from `sts_alloc(len)`, the host filled `len` bytes,
    // and this call is the buffer's single owner from here on.
    let bytes = unsafe { Vec::from_raw_parts(ptr, len as usize, len as usize) };
    String::from_utf8(bytes).unwrap_or_default()
}

/// Take ownership of a binary request buffer from [`sts_alloc`].
fn take_bytes(ptr: *mut u8, len: u32) -> Vec<u8> {
    // SAFETY: as `take`.
    unsafe { Vec::from_raw_parts(ptr, len as usize, len as usize) }
}

/// Allocate `len` bytes for one request. The next call that takes a request
/// takes ownership of it.
#[unsafe(no_mangle)]
pub extern "C" fn sts_alloc(len: u32) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len as usize);
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

/// Where the last response starts; its length was the call's return value.
#[unsafe(no_mangle)]
pub extern "C" fn sts_out_ptr() -> *const u8 {
    OUT.with(|out| out.borrow().as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_api_version() -> u32 {
    API_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_load(ptr: *mut u8, len: u32) -> u32 {
    let document = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow_mut().load(&document))
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_legal(id: u32) -> u32 {
    answer(guarded(|| ENGINE.with(|engine| engine.borrow().legal(id))))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_apply(id: u32, ptr: *mut u8, len: u32) -> u32 {
    let action = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow_mut().apply(id, &action))
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_selected_uids(id: u32, ptr: *mut u8, len: u32) -> u32 {
    let action = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().selected_uids(id, &action))
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_project(id: u32) -> u32 {
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().project(id))
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_project_text(id: u32) -> u32 {
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().project_text(id))
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_intents(id: u32) -> u32 {
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().intents(id))
    }))
}

/// [`Engine::post_fight_save`] on state `id`, its request in an
/// [`sts_alloc`] buffer.
#[unsafe(no_mangle)]
pub extern "C" fn sts_post_fight_save(id: u32, ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().post_fight_save(id, &request))
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_drop(id: u32) -> u32 {
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow_mut().drop_state(id))
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_live_states() -> u32 {
    ENGINE.with(|engine| u32::try_from(engine.borrow().live_states()).unwrap_or(u32::MAX))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_solve(ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| solve(&request)))
}

/// [`Engine::load_policy`] from an [`sts_alloc`] UTF-8 JSON weights buffer.
#[unsafe(no_mangle)]
pub extern "C" fn sts_load_policy(ptr: *mut u8, len: u32) -> u32 {
    let weights = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow_mut().load_policy(&weights))
    }))
}

/// [`Engine::load_entity_policy`] from an [`sts_alloc`] binary `ETW1`/`ETW2` weights buffer (#4435).
#[unsafe(no_mangle)]
pub extern "C" fn sts_load_entity_policy(ptr: *mut u8, len: u32) -> u32 {
    let weights = take_bytes(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow_mut().load_entity_policy(&weights))
    }))
}

/// [`Engine::forecast_turn0`] on state `id`, its request in an [`sts_alloc`] buffer.
#[unsafe(no_mangle)]
pub extern "C" fn sts_forecast_turn0(id: u32, ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().forecast_turn0(id, &request))
    }))
}

/// [`Engine::ismcts`] on state `id`, its request in an [`sts_alloc`] buffer.
#[unsafe(no_mangle)]
pub extern "C" fn sts_ismcts(id: u32, ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().ismcts(id, &request))
    }))
}

/// [`Engine::play_hidden`] on state `id`, its request in an [`sts_alloc`] buffer.
#[unsafe(no_mangle)]
pub extern "C" fn sts_play_hidden(id: u32, ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().play_hidden(id, &request))
    }))
}

/// [`Engine::review_hidden`] on state `id`, its request in an [`sts_alloc`] buffer.
#[unsafe(no_mangle)]
pub extern "C" fn sts_review_hidden(id: u32, ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().review_hidden(id, &request))
    }))
}

/// The search cancel epoch a cancellable search request names.
#[unsafe(no_mangle)]
pub extern "C" fn sts_search_epoch() -> u64 {
    sts_sim::search::search_epoch()
}

/// Stop every running search that named the current epoch (they answer with
/// their best so far and `"cancelled": true`); returns the new epoch.
#[unsafe(no_mangle)]
pub extern "C" fn sts_cancel_searches() -> u64 {
    sts_sim::search::cancel_searches()
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_search(ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| search(&request)))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_entry(ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| entry(&request)))
}

/// Deck output per turn (#4066): `sts_sim::deck_output::serve` over one JSON
/// request, `{"ok": report}` or `{"refusal": ...}`.
#[unsafe(no_mangle)]
pub extern "C" fn sts_deck_output(ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| sts_sim::deck_output::serve(&request)))
}

#[unsafe(no_mangle)]
pub extern "C" fn sts_replay(ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| replay(&request)))
}

/// `capture_summary` over a capture's raw bytes.
#[unsafe(no_mangle)]
pub extern "C" fn sts_capture_summary(ptr: *mut u8, len: u32) -> u32 {
    let mcr = take_bytes(ptr, len);
    answer(guarded(|| capture_summary(&mcr)))
}

/// `recorded_line` over an entry's text and a capture's raw bytes, each in
/// its own [`sts_alloc`] buffer.
#[unsafe(no_mangle)]
pub extern "C" fn sts_recorded_line(
    entry_ptr: *mut u8,
    entry_len: u32,
    mcr_ptr: *mut u8,
    mcr_len: u32,
    max_selection_answers: u32,
) -> u32 {
    let entry = take(entry_ptr, entry_len);
    let mcr = take_bytes(mcr_ptr, mcr_len);
    answer(guarded(|| {
        recorded_line(&entry, &mcr, max_selection_answers)
    }))
}

/// Resolve the per-decision [`SearchBudget`] for [`Engine::play_hidden`].
///
/// Wide decisions (e.g. `Wish` / `Seek` / `Prepared` selecting from 20–40
/// cards) starve under a flat per-room `min_iterations`. When an adaptive floor
/// is active, boost `min_iterations` to at least `16 * legal_count` (capped at
/// `800`) and grant proportional `hard_max_millis` headroom (capped at
/// `1_500 ms`), leaving narrow turns and fixed-iteration calls untouched.
fn play_hidden_search_budget(
    iterations: u64,
    min_iterations: Option<u64>,
    max_millis: Option<u64>,
    hard_max_millis: Option<u64>,
    legal_count: usize,
) -> SearchBudget {
    let branch_min = (legal_count as u64).saturating_mul(16).min(800);
    let adaptive_budget = |base_min: u64| {
        let eff_min = base_min.max(branch_min).min(iterations);
        let base_hard =
            hard_max_millis.or_else(|| max_millis.map(|ms| ms.saturating_mul(3).max(300)));
        let eff_hard = if eff_min > base_min && base_min > 0 {
            base_hard.map(|h| {
                let scaled = h.saturating_mul(eff_min).div_ceil(base_min);
                scaled.min(1_500).max(h)
            })
        } else {
            base_hard
        };
        SearchBudget::adaptive(eff_min, max_millis, eff_hard)
    };
    match min_iterations {
        Some(0) => SearchBudget::flat_millis(max_millis),
        Some(min_iters) => adaptive_budget(min_iters),
        None if max_millis.is_some() && iterations >= 250 => adaptive_budget(250),
        None => SearchBudget::flat_millis(max_millis),
    }
}

#[cfg(test)]
mod guard_tests {
    use super::{SearchBudget, guarded, play_hidden_search_budget};

    #[test]
    fn a_panic_becomes_an_engine_panic_refusal() {
        let text = guarded(|| panic!("boom at {}", 7));
        let value: serde_json::Value = serde_json::from_str(&text).expect("refusal is JSON");
        assert_eq!(value["refusal"]["code"], "engine_panic");
        assert_eq!(value["refusal"]["detail"], "boom at 7");
        assert_eq!(
            guarded(|| panic!("static")),
            super::refusal("engine_panic", "static")
        );
    }

    #[test]
    fn an_answer_passes_through() {
        assert_eq!(guarded(|| "{\"ok\":1}".to_owned()), "{\"ok\":1}");
    }

    #[test]
    fn play_hidden_budget_boosts_wide_branching_without_touching_narrow_or_fixed() {
        // Fixed-iteration call (no max_millis, no min_iterations) stays untouched.
        assert_eq!(
            play_hidden_search_budget(500, None, None, None, 35),
            SearchBudget::flat_millis(None)
        );
        // Explicit min_iterations=0 disables the adaptive floor.
        assert_eq!(
            play_hidden_search_budget(100_000, Some(0), Some(80), Some(240), 35),
            SearchBudget::flat_millis(Some(80))
        );
        // Narrow turn (10 actions -> branch_min 160 <= 350) keeps room budget unchanged.
        assert_eq!(
            play_hidden_search_budget(100_000, Some(350), Some(110), Some(330), 10),
            SearchBudget::adaptive(350, Some(110), Some(330))
        );
        // Wide Wish-style turn (35 actions -> branch_min 560 > 350) boosts min & hard ceiling.
        let wide = play_hidden_search_budget(100_000, Some(350), Some(110), Some(330), 35);
        assert_eq!(wide.min_iterations, 560);
        assert_eq!(wide.max_millis, Some(110));
        assert_eq!(wide.hard_max_millis, Some(528));
        // Huge combinatorial selection caps at 800 iters and 1500 ms hard ceiling.
        let huge = play_hidden_search_budget(100_000, Some(150), Some(80), Some(400), 200);
        assert_eq!(huge.min_iterations, 800);
        assert_eq!(huge.hard_max_millis, Some(1_500));
    }
}

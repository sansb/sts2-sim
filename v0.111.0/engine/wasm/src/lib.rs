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

use serde::Deserialize;
use serde_json::{Value, json};
use sts_sim::boundary::HotBoundary;
use sts_sim::canonical::CanonicalStateV2;
use sts_sim::catalog::Catalog;
use sts_sim::engine::{self, Action};
use sts_sim::entry::post_fight::{self, RoomType};
use sts_sim::exact_solve_v1::{self, ExactSolveActionV1};
use sts_sim::hidden::DrawKnowledge;
use sts_sim::hot::HotState;
use sts_sim::ismcts::{self, Information, IsmctsParams};
use sts_sim::search::{
    Objective, SearchParams, search_document, search_document_holding, search_document_scored,
};

/// Bumped on any incompatible change to an export or a response shape.
pub const API_VERSION: u32 = 1;

/// A live state and the fight catalog it was loaded under.
struct Held {
    catalog: Rc<Catalog>,
    state: HotState,
}

/// Every live state, by id. Ids are never reused within one instance.
#[derive(Default)]
pub struct Engine {
    states: HashMap<u32, Held>,
    next_id: u32,
    events: Vec<engine::Event>,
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
        let mut params = IsmctsParams::new(Information::Hidden, request.iterations, request.seed);
        if let Some(max_turns) = request.max_turns {
            params.horizon = max_turns;
        }
        let result =
            match ismcts::search(&held.state, &DrawKnowledge::none(), &held.catalog, &params) {
                Ok(result) => result,
                Err(error) => return refusal("ismcts_refused", format!("{error:?}")),
            };
        let wire = |action: Action| ExactSolveActionV1::from(action);
        ok(json!({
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
    let report = if let Some(objective) = &request.objective {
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

/// One `ismcts` request: the iteration budget, the policy seed, and the turn
/// past which a line counts as a non-win (`IsmctsParams::horizon`, 30 when
/// absent).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IsmctsRequest {
    iterations: u64,
    seed: u64,
    #[serde(default)]
    max_turns: Option<i16>,
}

/// One call's iteration ceiling: a page runs a budget as several calls, so
/// each stays short enough to report between.
const MAX_ISMCTS_ITERATIONS: u64 = 10_000_000;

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

/// [`Engine::ismcts`] on state `id`, its request in an [`sts_alloc`] buffer.
#[unsafe(no_mangle)]
pub extern "C" fn sts_ismcts(id: u32, ptr: *mut u8, len: u32) -> u32 {
    let request = take(ptr, len);
    answer(guarded(|| {
        ENGINE.with(|engine| engine.borrow().ismcts(id, &request))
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

#[cfg(test)]
mod guard_tests {
    use super::guarded;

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
}

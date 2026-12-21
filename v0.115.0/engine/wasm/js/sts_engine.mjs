// The reference host for the sts-sim browser engine (#3470; ABI in
// ../src/lib.rs). Works in a browser, a Web Worker and node.
//
// TEXT RULE: pass canonical documents and requests as strings and keep them
// strings. Never JSON.parse and re-stringify a document: the engine keeps
// numbers' exact text (serde_json arbitrary_precision) and a JS round trip
// changes it. This module parses only small responses, for convenience, and
// returns documents (`projectText`) and solve responses (`solveText`) as text.

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** Instantiate from bytes (ArrayBuffer/typed array), a Response, or a URL. */
export async function loadEngine(source) {
  const imports = { env: { sts_now_ms: () => performance.now() } };
  let instance;
  if (typeof source === 'string' || source instanceof URL) {
    source = await fetch(source);
  }
  if (typeof Response !== 'undefined' && source instanceof Response) {
    ({ instance } = await WebAssembly.instantiateStreaming(source, imports));
  } else {
    ({ instance } = await WebAssembly.instantiate(source, imports));
  }
  return new Engine(instance.exports);
}

export class EngineRefusal extends Error {
  constructor(refusal) {
    super(`${refusal.code}: ${refusal.detail}`);
    this.code = refusal.code;
    this.refusal = refusal;
  }
}

export class Engine {
  constructor(exports) {
    this.x = exports;
    if (exports.sts_api_version() !== 1) {
      throw new Error(`unsupported engine API ${exports.sts_api_version()}`);
    }
  }

  #read(len) {
    return decoder.decode(new Uint8Array(this.x.memory.buffer, this.x.sts_out_ptr(), len));
  }

  #send(fn, text, ...leading) {
    const bytes = encoder.encode(text);
    const ptr = this.x.sts_alloc(bytes.length);
    new Uint8Array(this.x.memory.buffer, ptr, bytes.length).set(bytes);
    return this.#read(fn(...leading, ptr, bytes.length));
  }

  /** Copy bytes into a request buffer the next call takes ownership of. */
  #alloc(bytes) {
    const ptr = this.x.sts_alloc(bytes.length);
    new Uint8Array(this.x.memory.buffer, ptr, bytes.length).set(bytes);
    return ptr;
  }

  static #ok(text) {
    const value = JSON.parse(text);
    if (value.refusal) throw new EngineRefusal(value.refusal);
    return value.ok;
  }

  /** Load a canonical document (text). Returns {state, digest, over}. */
  load(documentText) {
    return Engine.#ok(this.#send(this.x.sts_load, documentText));
  }

  /** Legal actions from a state id: ExactSolveActionV1 objects. */
  legal(state) {
    return Engine.#ok(this.#read(this.x.sts_legal(state))).actions;
  }

  /** Apply an action (object or text) to a state. Returns a NEW state id:
   *  {state, digest, over, events}. The old id stays valid: undo/branch. */
  apply(state, action) {
    const text = typeof action === 'string' ? action : JSON.stringify(action);
    return Engine.#ok(this.#send(this.x.sts_apply, text, state));
  }

  /** The physical cards a `select` action names in a state, in pick order,
   *  or null when the choice names none (a generated card, a monster's modal)
   *  or the action is not a select. Read-only. */
  selectedUids(state, action) {
    const text = typeof action === 'string' ? action : JSON.stringify(action);
    return Engine.#ok(this.#send(this.x.sts_selected_uids, text, state)).uids;
  }

  /** The canonical document as text, to pass to load() or a solve entry. */
  projectText(state) {
    const text = this.#read(this.x.sts_project_text(state));
    if (text.startsWith('{"refusal"')) throw new EngineRefusal(JSON.parse(text).refusal);
    return text;
  }

  /** {document, digest} parsed, for display only (see TEXT RULE). */
  project(state) {
    return Engine.#ok(this.#read(this.x.sts_project(state)));
  }

  /** A won state written back into the node-entry save text it was rooted
   *  from: the game's post-fight save, as text. `room` is "monster",
   *  "elite" or "boss". */
  postFightSave(state, save, room) {
    const text = JSON.stringify({ save, room });
    return Engine.#ok(this.#send(this.x.sts_post_fight_save, text, state)).save;
  }

  intents(state) {
    return Engine.#ok(this.#read(this.x.sts_intents(state))).intents;
  }

  drop(state) {
    return Engine.#ok(this.#read(this.x.sts_drop(state)));
  }

  liveStates() {
    return this.x.sts_live_states();
  }

  /** An sts-sim-exact-solve-v1 request (text) -> response text. */
  solveText(requestText) {
    return this.#send(this.x.sts_solve, requestText);
  }

  /** Solve from a live state without re-serializing its document in JS. */
  solveState(state, { maxTurns, deadlineMs, memoBudgetBytes } = {}) {
    const options = { protocol: 'sts-sim-exact-solve-v1', max_turns: maxTurns, memo: true };
    if (deadlineMs !== undefined) options.deadline_ms = deadlineMs;
    if (memoBudgetBytes !== undefined) options.memo_budget_bytes = memoBudgetBytes;
    // Splice the document text in verbatim: never parse it (TEXT RULE).
    const head = JSON.stringify(options).slice(0, -1);
    return this.solveText(`${head},"entry":${this.projectText(state)}}`);
  }

  /** A bounded search from a live state (#3419): the review worker's UCT
   *  (`mode` "uct") or random playouts ("random") for `seconds`, out to
   *  `maxTurns`. Returns the report `sts-sim search` prints, parsed. Its
   *  `best` is an achieved line (null when no playout ended), never an
   *  optimum. */
  searchState(state, { mode, seed, seconds, maxTurns, maxPlayouts, maxPotions, holdSlots, potionHpCosts } = {}) {
    const options = { mode, seed, seconds, max_turns: maxTurns };
    if (maxPlayouts !== undefined) options.max_playouts = maxPlayouts;
    // The potion holdback: at most `maxPotions` drinks, and never the entry
    // belt's potion in a slot of `holdSlots`.
    if (Number.isInteger(maxPotions)) options.max_potions = maxPotions;
    if (Array.isArray(holdSlots) && holdSlots.length) options.hold_slots = holdSlots;
    if (Array.isArray(potionHpCosts) && potionHpCosts.some((c) => Number.isFinite(c) && c > 0)) {
      options.potion_hp_costs = potionHpCosts;
    }
    const head = JSON.stringify(options).slice(0, -1);
    return Engine.#ok(this.#send(this.x.sts_search, `${head},"entry":${this.projectText(state)}}`));
  }

  /** Load compact neural combat policy+value weights JSON (#4355) once per
   *  Engine instance so `ismctsState` / `playHiddenState` can run
   *  `policy: "neural"` without reparsing weights on every decision. */
  loadPolicy(weightsText) {
    return Engine.#ok(this.#send(this.x.sts_load_policy, weightsText));
  }

  /** Load binary `ETW1`/`ETW2` Entity Transformer weights (#4435) once per Engine
   *  instance (dequantized `i8 -> f32` on load inside WASM). When paired with
   *  `loadPolicy`, subsequent `policy: "neural"` calls run `RootHybridPolicy`
   *  automatically. */
  loadEntityPolicy(etwBytes) {
    const bytes = etwBytes instanceof Uint8Array ? etwBytes : new Uint8Array(etwBytes);
    const ptr = this.#alloc(bytes);
    return Engine.#ok(this.#read(this.x.sts_load_entity_policy(ptr, bytes.length)));
  }

  /** Turn-0 pre-draw `ETW2` combat forecast on a live state: bit-exact
   *  invariant across opening hand draw & deck shuffle order. Returns
   *  `{ win_prob, v_ismcts, hp_frac, expected_hp_frac_hist, start_hp, max_hp,
   *  pred_final_hp, pred_hp_loss, p10_hp_loss, p50_hp_loss, p90_hp_loss,
   *  has_hist, schema_version }`. */
  forecastTurn0(state, { maxPotions, holdSlots, potionHpCosts, actIndex, roomTier, isFinalCombat } = {}) {
    const request = {};
    if (Number.isInteger(maxPotions)) request.max_potions = maxPotions;
    if (Array.isArray(holdSlots) && holdSlots.length) request.hold_slots = holdSlots;
    if (Array.isArray(potionHpCosts) && potionHpCosts.some((c) => Number.isFinite(c) && c > 0)) {
      request.potion_hp_costs = potionHpCosts;
    }
    if (Number.isInteger(actIndex)) request.act_index = actIndex;
    if (Number.isInteger(roomTier)) request.room_tier = roomTier;
    if (typeof isFinalCombat === 'boolean') request.is_final_combat = isFinalCombat;
    return Engine.#ok(this.#send(this.x.sts_forecast_turn0, JSON.stringify(request), state));
  }

  /** Information-set MCTS from a live state (#3436): its moves ranked from
   *  what the player can see, the draw order and stream words sampled.
   *  Returns { policy, recommended, iterations, transitions, nodes, refusals,
   *  root }, `root` most visited first: { action, visits, rollout_mean,
   *  rollout_mean_ci95, win_rate, mean_final_hp }. The means are visit
   *  averages under exploration, not values (#3993): rank by visits. */
  ismctsState(state, { iterations, seed, maxTurns, maxMillis, minIterations, hardMaxMillis, maxPotions, holdSlots, potionHpCosts, policy, hybridEtEvals } = {}) {
    const request = { iterations, seed };
    if (maxTurns !== undefined) request.max_turns = maxTurns;
    if (maxMillis !== undefined) request.max_millis = maxMillis;
    if (Number.isInteger(minIterations)) request.min_iterations = minIterations;
    if (Number.isInteger(hardMaxMillis)) request.hard_max_millis = hardMaxMillis;
    if (Number.isInteger(maxPotions)) request.max_potions = maxPotions;
    if (Array.isArray(holdSlots) && holdSlots.length) request.hold_slots = holdSlots;
    if (Array.isArray(potionHpCosts) && potionHpCosts.some((c) => Number.isFinite(c) && c > 0)) {
      request.potion_hp_costs = potionHpCosts;
    }
    if (typeof policy === 'string' && policy) request.policy = policy;
    if (Number.isInteger(hybridEtEvals) && hybridEtEvals >= 0) request.hybrid_et_evals = hybridEtEvals;
    return Engine.#ok(this.#send(this.x.sts_ismcts, JSON.stringify(request), state));
  }

  /** Closed-loop hidden-information play from a live state (#4354 / #4355):
   *  plays `worlds` (1..=32) complete fights tracking `DrawKnowledge` across
   *  decisions without reading hidden draw order or RNG words. World 0 is the
   *  true fight and returns its replayable `actions` wire list. */
  playHiddenState(state, { iterations, seed, maxTurns, maxMillis, minIterations, hardMaxMillis, maxPotions, holdSlots, potionHpCosts, policy, worlds, hybridEtEvals } = {}) {
    const request = { iterations, seed };
    if (maxTurns !== undefined) request.max_turns = maxTurns;
    if (maxMillis !== undefined) request.max_millis = maxMillis;
    if (Number.isInteger(minIterations)) request.min_iterations = minIterations;
    if (Number.isInteger(hardMaxMillis)) request.hard_max_millis = hardMaxMillis;
    if (Number.isInteger(maxPotions)) request.max_potions = maxPotions;
    if (Array.isArray(holdSlots) && holdSlots.length) request.hold_slots = holdSlots;
    if (Array.isArray(potionHpCosts) && potionHpCosts.some((c) => Number.isFinite(c) && c > 0)) {
      request.potion_hp_costs = potionHpCosts;
    }
    if (typeof policy === 'string' && policy) request.policy = policy;
    if (Number.isInteger(worlds)) request.worlds = worlds;
    if (Number.isInteger(hybridEtEvals) && hybridEtEvals >= 0) request.hybrid_et_evals = hybridEtEvals;
    return Engine.#ok(this.#send(this.x.sts_play_hidden, JSON.stringify(request), state));
  }

  /** Two-phase hidden-information turning-point review (#4354): replays
   *  `actions` (wire list) from `state`, scans divergent non-forced decisions
   *  in Phase 1, and evaluates top candidates with paired common-random-numbers
   *  counterfactual rollouts in Phase 2. */
  reviewHiddenState(state, {
    actions,
    seed,
    maxTurns,
    phase1Iterations,
    phase1MaxMillis,
    maxCandidates,
    phase2Worlds,
    phase2Iterations,
    phase2MaxMillis,
    minPhase1VisitGap,
    maxPotions,
    holdSlots,
    policy,
    hybridEtEvals,
  } = {}) {
    const request = { actions };
    if (seed !== undefined) request.seed = seed;
    if (maxTurns !== undefined) request.max_turns = maxTurns;
    if (Number.isInteger(phase1Iterations)) request.phase1_iterations = phase1Iterations;
    if (Number.isInteger(phase1MaxMillis)) request.phase1_max_millis = phase1MaxMillis;
    if (Number.isInteger(maxCandidates)) request.max_candidates = maxCandidates;
    if (Number.isInteger(phase2Worlds)) request.phase2_worlds = phase2Worlds;
    if (Number.isInteger(phase2Iterations)) request.phase2_iterations = phase2Iterations;
    if (Number.isInteger(phase2MaxMillis)) request.phase2_max_millis = phase2MaxMillis;
    if (typeof minPhase1VisitGap === 'number') request.min_phase1_visit_gap = minPhase1VisitGap;
    if (Number.isInteger(maxPotions)) request.max_potions = maxPotions;
    if (Array.isArray(holdSlots) && holdSlots.length) request.hold_slots = holdSlots;
    if (typeof policy === 'string' && policy) request.policy = policy;
    if (Number.isInteger(hybridEtEvals) && hybridEtEvals >= 0) request.hybrid_et_evals = hybridEtEvals;
    return Engine.#ok(this.#send(this.x.sts_review_hidden, JSON.stringify(request), state));
  }

  /** What one capture (`.mcr` bytes) says about which fight it records
   *  (#3578): { version, seed, start_time, players, history_depth,
   *  history_depth_issue, selected_encounter: { monster, elite, boss },
   *  monsters, events }. Throws EngineRefusal for a capture that does not
   *  decode (another build's, or damaged). */
  captureSummary(mcrBytes) {
    const ptr = this.#alloc(mcrBytes);
    return Engine.#ok(this.#read(this.x.sts_capture_summary(ptr, mcrBytes.length)));
  }

  /** The player's own line (#3578): resolve every input the capture records
   *  to an engine action from the root (`entryText`, passed as text) and
   *  apply it. Returns { actions, step_digests, terminal,
   *  nonrepresentative_uids }. Throws EngineRefusal whose `code` is the
   *  divergence class; `refusal.step` and `refusal.turn` say where.
   *  `maxSelectionAnswers` bounds one selection's offered answers (0: none). */
  recordedLine(entryText, mcrBytes, { maxSelectionAnswers = 0 } = {}) {
    const entry = encoder.encode(entryText);
    // Both buffers are allocated before either is filled: growing memory for
    // the second would detach a view taken for the first.
    const entryPtr = this.x.sts_alloc(entry.length);
    const mcrPtr = this.x.sts_alloc(mcrBytes.length);
    new Uint8Array(this.x.memory.buffer, entryPtr, entry.length).set(entry);
    new Uint8Array(this.x.memory.buffer, mcrPtr, mcrBytes.length).set(mcrBytes);
    return Engine.#ok(this.#read(this.x.sts_recorded_line(
      entryPtr, entry.length, mcrPtr, mcrBytes.length, maxSelectionAnswers)));
  }

  /** Build a fight from a save (#3471). `request` fields: build (e.g.
   *  "v0.115.0"), save or capture_run (the file's TEXT), optional encounter
   *  and node_type, opening, native_checkpoints. Returns the response text,
   *  byte-identical to `sts-sim entry`'s stdout: an `sts-sim-canonical-v2`
   *  document when an opening was built, else an entry or refusal document. */
  entryText(request) {
    return this.#send(this.x.sts_entry, JSON.stringify(request));
  }

  /** From a dropped save to a live state: builds the opening and loads it.
   *  Returns {state, digest, over, document} on success, where document is the
   *  root as TEXT; throws EngineRefusal naming why the save cannot be rooted.
   *  `without` leaves one item out before the opening (#1139):
   *  `{relic: "RELIC.VAJRA"}` or `{card: {id, upgrade_level, enchantment}}`. */
  loadSave(saveText, { build = 'v0.115.0', encounter, nodeType, without } = {}) {
    const request = { build, save: saveText, opening: true };
    if (encounter !== undefined) request.encounter = encounter;
    if (nodeType !== undefined) request.node_type = nodeType;
    if (without !== undefined) request.without = without;
    const text = this.entryText(request);
    // Peek at the schema without re-serializing the document (TEXT RULE).
    const head = JSON.parse(text);
    if (head.schema === 'sts-sim-canonical-v2') {
      return { ...this.load(text), document: text };
    }
    // The three ways a save does not root, each with a stable code:
    if (head.refusal_class) {
      // the save could not be read as an entry (`refusal_class`, e.g.
      // `unsupported_save_schema`);
      throw new EngineRefusal({ code: head.refusal_class, detail: head.refusal?.detail ?? '' });
    }
    if (head.opening && head.opening.built === false) {
      // the entry was built but its opening refused (an unmodeled mechanic);
      throw new EngineRefusal({ code: head.opening.refusal_class, detail: head.opening.detail ?? '' });
    }
    // or the request itself was refused (unadmitted build, ...).
    throw new EngineRefusal(head.refusal ?? { code: 'entry_refused', detail: text.slice(0, 200) });
  }

  /** Deck output per turn against a do-nothing dummy (#4066):
   *  `sts_sim::deck_output`. `request` fields: build, save (the file's TEXT),
   *  optional node_type (default "monster"), objective ("damage" | "block"),
   *  policy ("setup_first" | "all_in"), samples, turns, seed, optional
   *  max_nodes_per_turn. Returns the report, or throws EngineRefusal. */
  deckOutput(request) {
    return Engine.#ok(this.#send(this.x.sts_deck_output, JSON.stringify(request)));
  }

  /** {entry, actions} (text) -> {final_digest}, or throws EngineRefusal. */
  replayText(requestText) {
    return Engine.#ok(this.#send(this.x.sts_replay, requestText));
  }

  /** Bytes of linear memory; it only grows (terminate the Worker to free). */
  memoryBytes() {
    return this.x.memory.buffer.byteLength;
  }
}

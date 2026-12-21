//! Vectorized Rust RL environment server & ISMCTS hybrid evaluator for the
//! Track 2 Compact Entity Transformer (#4540, #4435).
//!
//! Subcommands:
//! - `serve-vec`: Runs `N` parallel combat environments across `W` worker threads
//!   over a shared-memory file (`--shm-path`) + 8-byte stdin/stdout step sync.
//!   Streams fixed-size `#[repr(C)]` `StepPacket`s (`EntityObs` + training-only
//!   `PrivilegedObs`) directly to Python/MLX on the M6 GPU at zero parse cost.
//! - `eval-fast`: Fast pure-Rust 0-search evaluator for `ETW1` weights (`f32` or
//!   `--i8`), reporting WR, HP, ND/DR, per-tier, `human_0pot`, and value calibration.
//! - `eval-ismcts`: Controlled `v0.114.0` ISMCTS evaluator (`lw=1.0`, blended
//!   with `RolloutHead`, or `--root-only-v7`) emitting `eval_combat_rl.py`-compatible JSON.
//! - `bench-infer`: Single-state `f32` vs `i8` latency microbenchmark on real fights.
//! - `dump-parity`: Dumps raw `StepPacket` bytes + Rust `f32`/`i8` forward outputs
//!   for exact Python/MLX numerical parity verification.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Deserialize;
use serde_json::json;
use sts_sim::boundary::HotBoundary;
use sts_sim::canonical::CanonicalStateV2;
use sts_sim::catalog::Catalog;
use sts_sim::engine::{self, Action, BattlewornObjective, Event, LegalActionBuffer};
use sts_sim::entity_policy::{
    CARD_PLAY_HP_COST, EntityObs, EntityPolicyConfig, EntityTransformerPolicy,
    EntityTransformerWeights, MAX_ACTIONS, MAX_MONSTER_TOKS, MAX_TOKENS, RootHybridPolicy,
    ValuationContext, canonical_softmax_actions, compute_persistent_hp_delta,
    compute_revive_hp_cost, compute_root_potion_slot_costs, encode_entity_leaf_with_costs,
    encode_entity_observation_with_valuation, encode_turn0_predraw_observation,
    rollout_action_with_optional_head, win_prob_gated_boss_hp_weight,
};
use sts_sim::exact_solve_v1::ExactSolveActionV1;
use sts_sim::hidden::{self, DrawKnowledge, PolicyRng};
use sts_sim::hot::{HotState, PileId};
use sts_sim::ids::RelicId;
use sts_sim::ismcts::{
    self, BatchSearchConfig, BatchedLeafPolicy, Information, IsmctsParams, LeafEval,
    LeafValueAnneal, PotionHoldback, RootSearchMode, SearchBudget,
};
use sts_sim::ismcts_policy::{
    CatalogSummary, HeuristicPolicy, IsmctsPolicy, NeuralConfig, NeuralPolicy, NeuralRolloutKind,
    NeuralWeights, NodeEvaluation,
};
use sts_sim::mcr;
use sts_sim::recorded;

const ET02_MAGIC: u32 = 0x4554_3032; // "ET02" LE
const GPU_IPC_MAGIC: u32 = 0x4750_5531; // "GPU1" LE

/// Fixed-layout response slot written by `gpu_eval_server.py` (`GPU1` protocol).
#[repr(C)]
#[derive(Clone, Copy)]
struct EvalOutSlot {
    v_ismcts: f32,
    win_prob: f32,
    hp_frac: f32,
    logits: [f32; MAX_ACTIONS],
}

impl Default for EvalOutSlot {
    fn default() -> Self {
        Self {
            v_ismcts: 0.0,
            win_prob: 0.5,
            hp_frac: 0.5,
            logits: [0.0; MAX_ACTIONS],
        }
    }
}

const _: () = assert!(std::mem::size_of::<EvalOutSlot>() == 268);

/// Per-worker zero-copy shared-memory + Unix-socket client for `gpu_eval_server.py`.
struct GpuIpcClient {
    stream: UnixStream,
    shm_file: File,
    max_leaves_per_slot: usize,
    obs_offset: u64,
    out_offset: u64,
    seq: u32,
    out_buf: Vec<EvalOutSlot>,
}

impl GpuIpcClient {
    fn connect(ipc_path: &str) -> Self {
        let mut stream = UnixStream::connect(ipc_path)
            .unwrap_or_else(|e| panic!("failed to connect to --gpu-eval-ipc {ipc_path}: {e}"));
        let mut hdr = [0u8; 32];
        stream
            .read_exact(&mut hdr)
            .expect("read GPU1 handshake header");
        let magic = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        assert_eq!(
            magic, GPU_IPC_MAGIC,
            "unexpected GPU IPC magic: {magic:#x} (expected {GPU_IPC_MAGIC:#x})"
        );
        let _slot_id = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let max_leaves_per_slot = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as usize;
        let obs_offset = u64::from_le_bytes(hdr[12..20].try_into().unwrap());
        let out_offset = u64::from_le_bytes(hdr[20..28].try_into().unwrap());
        let shm_len = u32::from_le_bytes(hdr[28..32].try_into().unwrap()) as usize;
        let mut shm_bytes = vec![0u8; shm_len];
        stream
            .read_exact(&mut shm_bytes)
            .expect("read GPU1 shm path");
        let shm_path = String::from_utf8(shm_bytes).expect("valid utf8 shm path");
        let shm_file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&shm_path)
            .unwrap_or_else(|e| panic!("open GPU1 shm {shm_path}: {e}"));
        Self {
            stream,
            shm_file,
            max_leaves_per_slot: max_leaves_per_slot.max(1),
            obs_offset,
            out_offset,
            seq: 0,
            out_buf: vec![EvalOutSlot::default(); max_leaves_per_slot.max(1)],
        }
    }

    fn evaluate_batch(&mut self, leaves: &[EntityObs]) -> Vec<LeafEval> {
        let mut out = Vec::with_capacity(leaves.len());
        for chunk in leaves.chunks(self.max_leaves_per_slot) {
            let count = chunk.len();
            let raw_obs = unsafe {
                std::slice::from_raw_parts(
                    chunk.as_ptr().cast::<u8>(),
                    std::mem::size_of_val(chunk),
                )
            };
            self.shm_file
                .write_all_at(raw_obs, self.obs_offset)
                .expect("write EntityObs batch to GPU1 shm");

            self.seq = self.seq.wrapping_add(1);
            let mut req = [0u8; 8];
            req[0..4].copy_from_slice(&self.seq.to_le_bytes());
            req[4..8].copy_from_slice(&(count as u32).to_le_bytes());
            self.stream.write_all(&req).expect("send GPU1 request");

            let mut rep = [0u8; 8];
            self.stream.read_exact(&mut rep).expect("read GPU1 reply");
            let rep_seq = u32::from_le_bytes(rep[0..4].try_into().unwrap());
            let rep_cnt = u32::from_le_bytes(rep[4..8].try_into().unwrap()) as usize;
            assert_eq!(rep_seq, self.seq, "GPU1 reply seq mismatch");
            assert_eq!(rep_cnt, count, "GPU1 reply count mismatch");

            let out_slice = &mut self.out_buf[..count];
            let raw_out = unsafe {
                std::slice::from_raw_parts_mut(
                    out_slice.as_mut_ptr().cast::<u8>(),
                    std::mem::size_of_val(out_slice),
                )
            };
            self.shm_file
                .read_exact_at(raw_out, self.out_offset)
                .expect("read EvalOutSlot batch from GPU1 shm");

            for (obs, slot) in chunk.iter().zip(out_slice.iter()) {
                let n_act = usize::from(obs.n_act).min(MAX_ACTIONS);
                let mut logits = Vec::with_capacity(n_act);
                for &l in &slot.logits[..n_act] {
                    logits.push(f64::from(l));
                }
                out.push(LeafEval {
                    value: f64::from(slot.v_ismcts),
                    win_prob: f64::from(slot.win_prob),
                    final_hp_frac: f64::from(slot.hp_frac),
                    logits,
                });
            }
        }
        out
    }
}

/// Full-Tree `ETW2` policy backed by a dedicated per-worker [`GpuIpcClient`].
///
/// Implements both [`IsmctsPolicy`] and [`BatchedLeafPolicy`] with zero `v8`
/// inner-tree fallback: every tree node expansion is evaluated on GPU via
/// `gpu_eval_server.py`.
struct GpuIpcEntityPolicy {
    client: Mutex<GpuIpcClient>,
    config: EntityPolicyConfig,
    rollout_weights: Option<Arc<NeuralWeights>>,
    fallback_heuristic: HeuristicPolicy,
    potion_hp_costs: Mutex<Vec<f32>>,
    eval_batches: AtomicUsize,
    eval_leaves: AtomicUsize,
}

impl GpuIpcEntityPolicy {
    fn new(
        ipc_path: &str,
        config: EntityPolicyConfig,
        rollout_weights: Option<Arc<NeuralWeights>>,
    ) -> Self {
        Self {
            client: Mutex::new(GpuIpcClient::connect(ipc_path)),
            config,
            rollout_weights,
            fallback_heuristic: HeuristicPolicy::puct(),
            potion_hp_costs: Mutex::new(Vec::new()),
            eval_batches: AtomicUsize::new(0),
            eval_leaves: AtomicUsize::new(0),
        }
    }

    fn eval_stats(&self) -> (usize, usize) {
        (
            self.eval_batches.load(Ordering::Relaxed),
            self.eval_leaves.load(Ordering::Relaxed),
        )
    }

    fn forward_single(&self, obs: &EntityObs) -> LeafEval {
        let mut res = self.evaluate_batch(std::slice::from_ref(obs));
        res.pop().expect("GPU1 returned 1 LeafEval")
    }
}

impl IsmctsPolicy for GpuIpcEntityPolicy {
    fn uses_puct(&self) -> bool {
        true
    }
    fn puct_c(&self) -> f64 {
        self.config.puct_c
    }
    fn fpu_reduction(&self) -> f64 {
        self.config.fpu_reduction
    }
    fn leaf_value_weight(&self) -> f64 {
        self.config.leaf_value_weight
    }
    fn on_search_start_with_costs(&self, potion_hp_costs: &[f32]) {
        if let Ok(mut g) = self.potion_hp_costs.lock() {
            g.clear();
            g.extend_from_slice(potion_hp_costs);
        }
    }
    fn evaluate_with_holdback(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        drinks_used: u32,
    ) -> Option<NodeEvaluation> {
        if actions.is_empty() {
            return None;
        }
        let obs = self.encode_leaf(
            state,
            know,
            catalog,
            actions,
            initial_enemy_hp,
            holdback,
            drinks_used,
        );
        let leaf = self.forward_single(&obs);
        Some(self.leaf_to_node_eval(actions, &leaf))
    }
    fn rollout_action(
        &self,
        state: &HotState,
        catalog: &Catalog,
        actions: &[Action],
        end_weight: f64,
        rng: &mut PolicyRng,
    ) -> Action {
        rollout_action_with_optional_head(
            self.rollout_weights.as_deref(),
            &self.fallback_heuristic,
            self.config.rollout_temp,
            state,
            catalog,
            actions,
            end_weight,
            rng,
        )
    }
}

impl BatchedLeafPolicy for GpuIpcEntityPolicy {
    fn encode_leaf(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
        holdback: PotionHoldback,
        drinks_used: u32,
    ) -> EntityObs {
        let costs_override = self
            .potion_hp_costs
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        encode_entity_leaf_with_costs(
            state,
            know,
            catalog,
            actions,
            initial_enemy_hp,
            holdback,
            drinks_used,
            &costs_override,
        )
    }

    fn evaluate_batch(&self, leaves: &[EntityObs]) -> Vec<LeafEval> {
        if leaves.is_empty() {
            return Vec::new();
        }
        self.eval_batches.fetch_add(1, Ordering::Relaxed);
        self.eval_leaves.fetch_add(leaves.len(), Ordering::Relaxed);
        self.client.lock().unwrap().evaluate_batch(leaves)
    }

    fn leaf_to_node_eval(&self, actions: &[Action], leaf: &LeafEval) -> NodeEvaluation {
        let priors = canonical_softmax_actions(actions, &leaf.logits, self.config.prior_temp);
        let value = (leaf.value * self.config.value_scale).clamp(-1.0, 1.0);
        NodeEvaluation {
            priors,
            value: Some(value),
            win_prob: Some(leaf.win_prob),
            final_hp_frac: Some(leaf.final_hp_frac),
        }
    }
}
const PKT_FLAG_TURN0_AUX: u32 = 1 << 0; // Turn-0 pre-draw auxiliary value/histogram packet
const AZ_SOURCE_TURN0: u8 = 2; // Turn-0 pre-draw auxiliary AZ03 record (n_act=0, value+hist only)
const AZ01_MAGIC: u32 = 0x3130_5A41; // "AZ01" LE
#[allow(dead_code)]
const AZ02_MAGIC: u32 = 0x3230_5A41; // "AZ02" LE (Gumbel AZ + v_mix + PrivilegedObs)
const AZ03_MAGIC: u32 = 0x3330_5A41; // "AZ03" LE (AZ02 + per-action CompletedQ(a) for KL+Regret)
const PRIV_DENSE_DIM: usize = 32;
const PRIV_TOP_K: usize = 10;
const PRIV_CARD_FEATS: usize = 8;
const PRIV_MON_FEATS: usize = 4;

/// Training-only privileged hidden-state features (NEVER fed to deployed actor/obs-value).
#[derive(Clone)]
struct PrivilegedFeatures {
    priv_dense: [f32; PRIV_DENSE_DIM],
    priv_top10_cards: [i16; PRIV_TOP_K],
    priv_top10_feats: [[f32; PRIV_CARD_FEATS]; PRIV_TOP_K],
    priv_mon_ai: [[f32; PRIV_MON_FEATS]; MAX_MONSTER_TOKS],
}

/// Binary record emitted by `gen-az` for AlphaZero MCTS / Human `.mcr` training.
#[repr(C)]
#[derive(Clone)]
struct AzRecord {
    magic: u32,
    n_act: u16,
    room_tier: u8,
    dread: u8,
    search_q: f32,
    ismcts_reward: f32,
    won: f32,
    hp_frac: f32,
    source_kind: u8, // 0=mcts, 1=human_mcr
    _pad: [u8; 3],
    target_probs: [f32; MAX_ACTIONS],
    obs: EntityObs,
}

const _: () = assert!(std::mem::size_of::<AzRecord>() == 22_160);

/// Legacy `AZ02` record layout (kept for exact byte-size verification).
#[allow(dead_code)]
#[repr(C)]
#[derive(Clone)]
struct AzRecordV2 {
    magic: u32,
    n_act: u16,
    room_tier: u8,
    dread: u8,
    source_kind: u8, // 0=gumbel_mcts, 1=human_mcr
    has_priv: u8,    // 1=privileged features populated
    _pad0: [u8; 2],
    v_mix: f32,
    search_q: f32,
    ismcts_reward: f32,
    won: f32,
    hp_frac: f32,
    root_v_theta: f32,
    target_probs: [f32; MAX_ACTIONS],
    obs: EntityObs,
    // Training-only PrivilegedObs (568 bytes) — NEVER fed to deployed actor/obs-value!
    priv_dense: [f32; PRIV_DENSE_DIM],
    priv_top10_cards: [i16; PRIV_TOP_K],
    _pad_priv: [i16; 2],
    priv_top10_feats: [[f32; PRIV_CARD_FEATS]; PRIV_TOP_K],
    priv_mon_ai: [[f32; PRIV_MON_FEATS]; MAX_MONSTER_TOKS],
}

const _: () = assert!(std::mem::size_of::<AzRecordV2>() == 22_736);

/// Binary record emitted by `collect-gumbel-az` (`AZ03`):
/// exact Danihelka et al. (ICLR 2022) improved policy `pi_imp`, root `v_mix`,
/// terminal combat reward `z`, strictly observable `EntityObs`, training-only
/// `PrivilegedObs` for the zero-bias control variate `z_clean`, AND per-action
/// `CompletedQ(a)` (`action_q: [f32; 64]`, +256 B) for Apotheosis KL + Regret Loss.
#[repr(C)]
#[derive(Clone)]
struct AzRecordV3 {
    magic: u32,
    n_act: u16,
    room_tier: u8,
    dread: u8,
    source_kind: u8,  // 0=gumbel_mcts, 1=human_mcr
    has_priv: u8,     // 1=privileged features populated
    has_action_q: u8, // 1=per-action CompletedQ(a) populated (gumbel_mcts)
    _pad0: u8,
    v_mix: f32,
    search_q: f32,
    ismcts_reward: f32,
    won: f32,
    hp_frac: f32,
    root_v_theta: f32,
    target_probs: [f32; MAX_ACTIONS],
    obs: EntityObs,
    // Training-only PrivilegedObs (568 bytes) — NEVER fed to deployed actor/obs-value!
    priv_dense: [f32; PRIV_DENSE_DIM],
    priv_top10_cards: [i16; PRIV_TOP_K],
    _pad_priv: [i16; 2],
    priv_top10_feats: [[f32; PRIV_CARD_FEATS]; PRIV_TOP_K],
    priv_mon_ai: [[f32; PRIV_MON_FEATS]; MAX_MONSTER_TOKS],
    // Per-action CompletedQ(a) in [-1, 1] for legal actions 0..n_act (+256 bytes).
    action_q: [f32; MAX_ACTIONS],
}

const _: () = assert!(std::mem::size_of::<AzRecordV3>() == 22_992);

/// Fixed-layout `#[repr(C)]` packet shared verbatim between Rust and Python `mmap`.
#[repr(C)]
#[derive(Clone)]
struct StepPacket {
    // 48-byte header
    episode_id: u32,
    step_idx: u16,
    n_act: u16,
    room_tier: u8,
    dread: u8,
    done: u8,
    prev_won: u8,
    prev_rl_utility: f32,
    prev_ismcts_reward: f32,
    prev_hp_frac: f32,
    prev_potions_used: f32,
    prev_ep_len: u32,
    prev_room_tier: u32,
    prev_dread: u32,
    flags: u32,
    _pad_hdr: u32,
    // Strictly observable EntityObs (`ET02`, 21,876 bytes)
    obs: EntityObs,
    // Training-only PrivilegedObs (568 bytes) — NEVER fed to deployed actor/obs-value!
    priv_dense: [f32; PRIV_DENSE_DIM],
    priv_top10_cards: [i16; PRIV_TOP_K],
    _pad_priv: [i16; 2],
    priv_top10_feats: [[f32; PRIV_CARD_FEATS]; PRIV_TOP_K],
    priv_mon_ai: [[f32; PRIV_MON_FEATS]; MAX_MONSTER_TOKS],
}

const _: () = assert!(std::mem::size_of::<EntityObs>() == 21_876);
const _: () = assert!(std::mem::size_of::<StepPacket>() == 22_492);

impl Default for StepPacket {
    fn default() -> Self {
        Self {
            episode_id: 0,
            step_idx: 0,
            n_act: 0,
            room_tier: 0,
            dread: 0,
            done: 0,
            prev_won: 0,
            prev_rl_utility: 0.0,
            prev_ismcts_reward: 0.0,
            prev_hp_frac: 0.0,
            prev_potions_used: 0.0,
            prev_ep_len: 0,
            prev_room_tier: 0,
            prev_dread: 0,
            flags: 0,
            _pad_hdr: 0,
            obs: EntityObs::default(),
            priv_dense: [0.0; PRIV_DENSE_DIM],
            priv_top10_cards: [-1; PRIV_TOP_K],
            _pad_priv: [0; 2],
            priv_top10_feats: [[0.0; PRIV_CARD_FEATS]; PRIV_TOP_K],
            priv_mon_ai: [[0.0; PRIV_MON_FEATS]; MAX_MONSTER_TOKS],
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize)]
struct FightSpec {
    id: String,
    root: String,
    #[serde(default)]
    mcr: Option<String>,
    #[serde(default)]
    node_type: Option<String>,
    #[serde(default)]
    encounter: Option<String>,
    #[serde(default)]
    character: Option<String>,
    #[serde(default)]
    dread: Option<bool>,
    #[serde(default)]
    source_tag: Option<String>,
    #[serde(default)]
    human_won: Option<bool>,
    #[serde(default)]
    human_hp: Option<i32>,
    #[serde(default)]
    human_potions_used: Option<u32>,
    #[serde(default)]
    max_potions: Option<u32>,
    #[serde(default)]
    held_slots: Vec<u8>,
}

struct LoadedFight {
    spec: FightSpec,
    doc: CanonicalStateV2,
    root: HotState,
    catalog: Catalog,
    summaries: CatalogSummary,
    dread: bool,
    room_tier: u8,
    root_fairies: u32,
    root_occ_mask: u64,
    root_lt_avail: bool,
    root_potions: usize,
    init_enemy_hp: i32,
    bw: BattlewornObjective,
    valuation: ValuationContext,
    root_potion_costs: Vec<f32>,
}

fn parse_floor_from_spec_id(id: &str) -> Option<i32> {
    let suffix = id.rsplit('-').next()?;
    if suffix.len() <= 3 && suffix.bytes().all(|b| b.is_ascii_digit()) {
        suffix.parse::<i32>().ok()
    } else {
        None
    }
}

fn room_tier_of(node_type: Option<&str>) -> u8 {
    match node_type.unwrap_or("monster").to_ascii_lowercase().as_str() {
        "boss" => 2,
        "elite" => 1,
        _ => 0,
    }
}

fn migrate_v113_to_v114(doc: &mut CanonicalStateV2) {
    if doc.game_build.as_deref() == Some("v0.113.1") {
        doc.game_build = Some("v0.114.0".to_string());
        for pile in doc.piles.values_mut() {
            for card in pile.iter_mut() {
                if card.id == "RAPID_SHOT" {
                    card.id = "TWIN_SHOT".to_string();
                }
            }
        }
    }
}

fn doc_fairy_count(doc: &CanonicalStateV2) -> u32 {
    let Some(serde_json::Value::Array(slots)) = doc.player.get("potion_slots") else {
        return 0;
    };
    slots
        .iter()
        .filter(|v| {
            v.as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("FAIRY_IN_A_BOTTLE"))
        })
        .count() as u32
}

fn doc_occupied_potion_mask(doc: &CanonicalStateV2) -> u64 {
    let Some(serde_json::Value::Array(slots)) = doc.player.get("potion_slots") else {
        return 0;
    };
    let mut mask = 0u64;
    for (i, slot) in slots.iter().enumerate().take(64) {
        if !slot.is_null() {
            mask |= 1u64 << i;
        }
    }
    mask
}

fn doc_lizard_tail_used(doc: &CanonicalStateV2) -> bool {
    doc.player
        .get("lizard_tail_used")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn load_fight(spec: &FightSpec) -> Result<LoadedFight, String> {
    let bytes = fs::read(&spec.root).map_err(|e| format!("{}: {e}", spec.root))?;
    let mut doc: CanonicalStateV2 =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: parse: {e}", spec.root))?;
    migrate_v113_to_v114(&mut doc);
    let exact_catalog = HotBoundary::catalog_from_canonical(&doc)
        .map_err(|e| format!("{}: catalog: {e:?}", spec.id))?;
    let exact_root = HotBoundary::from_canonical(&doc, &exact_catalog)
        .map_err(|e| format!("{}: root: {e:?}", spec.id))?;
    engine::admit(&doc, &exact_root, &exact_catalog)
        .map_err(|e| format!("{}: admit: {e:?}", spec.id))?;
    let (catalog, root) = if exact_catalog.has_seeded_generation_preview() {
        let wide_catalog = HotBoundary::catalog_from_canonical_for_hidden(&doc)
            .map_err(|e| format!("{}: hidden catalog: {e:?}", spec.id))?;
        let wide_root = HotBoundary::from_canonical(&doc, &wide_catalog)
            .map_err(|e| format!("{}: hidden root: {e:?}", spec.id))?;
        (wide_catalog, wide_root)
    } else {
        (exact_catalog, exact_root)
    };
    let dread = catalog.dread_run() || spec.dread.unwrap_or(false);
    let room_tier = room_tier_of(spec.node_type.as_deref());
    let summaries = CatalogSummary::build(&catalog);
    let root_fairies = doc_fairy_count(&doc);
    let root_occ_mask = doc_occupied_potion_mask(&doc);
    let root_lt_avail =
        catalog.hooks().relics().contains(&RelicId::RelicLizardTail) && !doc_lizard_tail_used(&doc);
    let root_potions = root_occ_mask.count_ones() as usize;
    let init_enemy_hp = sts_sim::search::lifecycle_enemy_hp(&root).max(1);
    let bw = BattlewornObjective::of_root(&root);
    let floor_opt = root
        .fanouts
        .total_floor()
        .or_else(|| parse_floor_from_spec_id(&spec.id));
    let act_hint = floor_opt.map(|f| {
        if f <= 16 {
            0i8
        } else if f <= 32 {
            1i8
        } else {
            2i8
        }
    });
    let is_final_hint = if room_tier == 2 {
        match floor_opt {
            Some(f) if f >= 48 => Some(true),
            Some(f) if f >= 33 && catalog.ascension() < 10 => Some(true),
            Some(_) => Some(false),
            None => None,
        }
    } else {
        Some(false)
    };
    let valuation = ValuationContext::infer_from_state(
        &root,
        &catalog,
        &[],
        act_hint,
        Some(room_tier),
        is_final_hint,
    );
    let root_potion_costs = compute_root_potion_slot_costs(&root, &valuation);
    Ok(LoadedFight {
        spec: spec.clone(),
        doc,
        root,
        catalog,
        summaries,
        dread,
        room_tier,
        root_fairies,
        root_occ_mask,
        root_lt_avail,
        root_potions,
        init_enemy_hp,
        bw,
        valuation,
        root_potion_costs,
    })
}

struct CliArgs {
    subcmd: String,
    manifest: String,
    shm_path: Option<String>,
    weights: Option<String>,
    rollout_weights: Option<String>,
    root_only_v7: Option<String>,
    out: Option<String>,
    num_envs: usize,
    workers: usize,
    worlds: u64,
    seed: u64,
    holdback: String,
    augment_roots: bool,
    i8_quant: bool,
    hp_w_hallway: f64,
    hp_w_elite: f64,
    hp_w_boss: f64,
    potion_hp_cost: f64,
    v114_weight: f64,
    dread_weight: f64,
    boss_weight: f64,
    elite_weight: f64,
    hallway_weight: f64,
    // ISMCTS args
    iters: u64,
    leaf_weight: f64,
    leaf_weight_final: Option<f64>,
    leaf_anneal_start: u64,
    leaf_anneal_end: u64,
    puct_c: f64,
    prior_temp: f64,
    fpu: f64,
    rollout_temp: f64,
    detect_lethal: bool,
    prune_dominated_order: bool,
    root_crn: bool,
    root_mode: String,
    gumbel_m: usize,
    gumbel_c_visit: f64,
    gumbel_c_scale: f64,
    gumbel_scale: f64,
    gumbel_exec_turns: u32,
    hybrid_et_evals: usize,
    max_millis: Option<u64>,
    fight_budget_secs: Option<f64>,
    hallway_hp_weight: Option<f64>,
    elite_hp_weight: Option<f64>,
    boss_hp_weight: Option<f64>,
    max_fights: Option<usize>,
    temp: f64,
    n_samples: usize,
    az_mode: String,
    sample_roots: Option<usize>,
    target_q_beta: f64,
    explore_temp: f64,
    hp_value_rewards: bool,
    boss_hp_gate: bool,
    emit_turn0_aux: bool,
    gpu_eval_ipc: Option<String>,
    leaf_batch_size: Option<usize>,
    virtual_loss: f64,
}

fn parse_args() -> CliArgs {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!(
            "usage: rl_entity_env <serve-vec|eval-fast|eval-ismcts|solve-fight|bench-infer|dump-parity|gen-az|collect-gumbel-az> ..."
        );
        std::process::exit(2);
    }
    let is_gumbel_collect = args[0] == "collect-gumbel-az";
    let mut out = CliArgs {
        subcmd: args[0].clone(),
        manifest: String::new(),
        shm_path: None,
        weights: None,
        rollout_weights: None,
        root_only_v7: None,
        out: None,
        num_envs: 256,
        workers: 4,
        worlds: 4,
        seed: 4540,
        holdback: "site-mix".to_string(),
        augment_roots: false,
        i8_quant: false,
        hp_w_hallway: 0.70,
        hp_w_elite: 0.50,
        hp_w_boss: 0.40,
        potion_hp_cost: 4.0,
        v114_weight: 3.0,
        dread_weight: 2.5,
        boss_weight: 2.0,
        elite_weight: 1.4,
        hallway_weight: 1.0,
        iters: if is_gumbel_collect { 64 } else { 500 },
        leaf_weight: 1.0,
        leaf_weight_final: None,
        leaf_anneal_start: 500,
        leaf_anneal_end: 1200,
        puct_c: 1.5,
        prior_temp: 1.0,
        fpu: 0.25,
        rollout_temp: 0.50,
        detect_lethal: false,
        prune_dominated_order: false,
        root_crn: is_gumbel_collect,
        root_mode: if is_gumbel_collect {
            "seq-halving".to_string()
        } else {
            "completed-q".to_string()
        },
        gumbel_m: 8,
        gumbel_c_visit: 50.0,
        gumbel_c_scale: 0.25,
        gumbel_scale: if is_gumbel_collect { 1.0 } else { 0.0 },
        gumbel_exec_turns: 2,
        hybrid_et_evals: 1,
        max_millis: None,
        fight_budget_secs: None,
        hallway_hp_weight: None,
        elite_hp_weight: None,
        boss_hp_weight: None,
        max_fights: None,
        temp: 0.0,
        n_samples: 16,
        az_mode: "mcts".to_string(),
        sample_roots: None,
        target_q_beta: 4.0,
        explore_temp: 0.35,
        hp_value_rewards: true,
        boss_hp_gate: true,
        emit_turn0_aux: true,
        gpu_eval_ipc: None,
        leaf_batch_size: None,
        virtual_loss: 1.0,
    };
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--manifest" => {
                i += 1;
                out.manifest = args[i].clone();
            }
            "--shm-path" => {
                i += 1;
                out.shm_path = Some(args[i].clone());
            }
            "--weights" => {
                i += 1;
                out.weights = Some(args[i].clone());
            }
            "--rollout-weights" => {
                i += 1;
                out.rollout_weights = Some(args[i].clone());
            }
            "--root-only-v7" => {
                i += 1;
                out.root_only_v7 = Some(args[i].clone());
            }
            "--out" => {
                i += 1;
                out.out = Some(args[i].clone());
            }
            "--num-envs" => {
                i += 1;
                out.num_envs = args[i].parse().expect("num-envs");
            }
            "--workers" => {
                i += 1;
                out.workers = args[i].parse().expect("workers");
            }
            "--worlds" => {
                i += 1;
                out.worlds = args[i].parse().expect("worlds");
            }
            "--seed" => {
                i += 1;
                out.seed = args[i].parse().expect("seed");
            }
            "--holdback" => {
                i += 1;
                out.holdback = args[i].clone();
            }
            "--augment-roots" => out.augment_roots = true,
            "--i8" => out.i8_quant = true,
            "--hp-w-hallway" => {
                i += 1;
                out.hp_w_hallway = args[i].parse().expect("hp-w-hallway");
            }
            "--hp-w-elite" => {
                i += 1;
                out.hp_w_elite = args[i].parse().expect("hp-w-elite");
            }
            "--hp-w-boss" => {
                i += 1;
                out.hp_w_boss = args[i].parse().expect("hp-w-boss");
            }
            "--potion-hp-cost" => {
                i += 1;
                out.potion_hp_cost = args[i].parse().expect("potion-hp-cost");
            }
            "--legacy-rewards" => {
                out.hp_value_rewards = false;
            }
            "--hp-value-rewards" => {
                out.hp_value_rewards = true;
            }
            "--no-boss-hp-gate" => {
                out.boss_hp_gate = false;
            }
            "--boss-hp-gate" => {
                out.boss_hp_gate = true;
            }
            "--emit-turn0-aux" => {
                out.emit_turn0_aux = true;
            }
            "--no-turn0-aux" => {
                out.emit_turn0_aux = false;
            }
            "--v114-weight" => {
                i += 1;
                out.v114_weight = args[i].parse().expect("v114-weight");
            }
            "--dread-weight" => {
                i += 1;
                out.dread_weight = args[i].parse().expect("dread-weight");
            }
            "--boss-weight" => {
                i += 1;
                out.boss_weight = args[i].parse().expect("boss-weight");
            }
            "--elite-weight" => {
                i += 1;
                out.elite_weight = args[i].parse().expect("elite-weight");
            }
            "--hallway-weight" => {
                i += 1;
                out.hallway_weight = args[i].parse().expect("hallway-weight");
            }
            "--iters" | "--max-iters" => {
                i += 1;
                out.iters = args[i].parse().expect("iters");
            }
            "--leaf-weight" => {
                i += 1;
                out.leaf_weight = args[i].parse().expect("leaf-weight");
            }
            "--leaf-weight-final" => {
                i += 1;
                out.leaf_weight_final = Some(args[i].parse().expect("leaf-weight-final"));
            }
            "--leaf-anneal-start" => {
                i += 1;
                out.leaf_anneal_start = args[i].parse().expect("leaf-anneal-start");
            }
            "--leaf-anneal-end" => {
                i += 1;
                out.leaf_anneal_end = args[i].parse().expect("leaf-anneal-end");
            }
            "--puct-c" => {
                i += 1;
                out.puct_c = args[i].parse().expect("puct-c");
            }
            "--prior-temp" => {
                i += 1;
                out.prior_temp = args[i].parse().expect("prior-temp");
            }
            "--fpu" => {
                i += 1;
                out.fpu = args[i].parse().expect("fpu");
            }
            "--rollout-temp" => {
                i += 1;
                out.rollout_temp = args[i].parse().expect("rollout-temp");
            }
            "--detect-lethal" => out.detect_lethal = true,
            "--prune-dominated-order" => out.prune_dominated_order = true,
            "--root-crn" => out.root_crn = true,
            "--no-root-crn" => out.root_crn = false,
            "--root-mode" => {
                i += 1;
                out.root_mode = args[i].clone();
            }
            "--gumbel-m" => {
                i += 1;
                out.gumbel_m = args[i].parse().expect("gumbel-m");
            }
            "--gumbel-c-visit" => {
                i += 1;
                out.gumbel_c_visit = args[i].parse().expect("gumbel-c-visit");
            }
            "--gumbel-c-scale" => {
                i += 1;
                out.gumbel_c_scale = args[i].parse().expect("gumbel-c-scale");
            }
            "--gumbel-scale" => {
                i += 1;
                out.gumbel_scale = args[i].parse().expect("gumbel-scale");
            }
            "--gumbel-exec-turns" => {
                i += 1;
                out.gumbel_exec_turns = args[i].parse().expect("gumbel-exec-turns");
            }
            "--hybrid-et-evals" => {
                i += 1;
                out.hybrid_et_evals = args[i].parse().expect("hybrid-et-evals");
            }
            "--max-millis" => {
                i += 1;
                out.max_millis = Some(args[i].parse().expect("max-millis"));
            }
            "--fight-budget-secs" => {
                i += 1;
                out.fight_budget_secs = Some(args[i].parse().expect("fight-budget-secs"));
            }
            "--hallway-hp-weight" => {
                i += 1;
                out.hallway_hp_weight = Some(args[i].parse().expect("hallway-hp-weight"));
            }
            "--elite-hp-weight" => {
                i += 1;
                out.elite_hp_weight = Some(args[i].parse().expect("elite-hp-weight"));
            }
            "--boss-hp-weight" => {
                i += 1;
                out.boss_hp_weight = Some(args[i].parse().expect("boss-hp-weight"));
            }
            "--max-fights" => {
                i += 1;
                out.max_fights = Some(args[i].parse().expect("max-fights"));
            }
            "--temp" => {
                i += 1;
                out.temp = args[i].parse().expect("temp");
            }
            "--n-samples" => {
                i += 1;
                out.n_samples = args[i].parse().expect("n-samples");
            }
            "--az-mode" => {
                i += 1;
                out.az_mode = args[i].clone();
            }
            "--sample-roots" => {
                i += 1;
                out.sample_roots = Some(args[i].parse().expect("sample-roots"));
            }
            "--target-q-beta" => {
                i += 1;
                out.target_q_beta = args[i].parse().expect("target-q-beta");
            }
            "--explore-temp" => {
                i += 1;
                out.explore_temp = args[i].parse().expect("explore-temp");
            }
            "--gpu-eval-ipc" => {
                i += 1;
                out.gpu_eval_ipc = Some(args[i].clone());
            }
            "--leaf-batch-size" => {
                i += 1;
                out.leaf_batch_size = Some(args[i].parse().expect("leaf-batch-size"));
            }
            "--virtual-loss" => {
                i += 1;
                out.virtual_loss = args[i].parse().expect("virtual-loss");
            }
            other => {
                eprintln!("unknown arg: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    out
}

fn room_hp_weight(room_tier: u8, cli: &CliArgs, default_hallway: f64) -> f64 {
    match room_tier {
        0 => cli.hallway_hp_weight.unwrap_or(default_hallway),
        1 => cli.elite_hp_weight.unwrap_or(0.5),
        _ => cli.boss_hp_weight.unwrap_or(0.5),
    }
}

fn episode_max_drinks(mode: &str, key: u64) -> Option<u32> {
    match mode {
        "none" | "unlimited" => None,
        "no-potions" | "zero" => Some(0),
        "max-1" => Some(1),
        "site-mix" => match key % 10 {
            0..=4 => Some(0),
            5 | 6 => Some(1),
            _ => None,
        },
        other => panic!("unknown holdback: {other}"),
    }
}

fn remaining_holdback(max_drinks: Option<u32>, drinks_used: u32) -> PotionHoldback {
    match max_drinks {
        None => PotionHoldback::unlimited(),
        Some(cap) => PotionHoldback {
            max_drinks: Some(cap.saturating_sub(drinks_used)),
            held_slots: 0,
        },
    }
}

fn count_revives_in_step(events: &[Event], next: &HotState, max_possible: u32) -> u32 {
    if max_possible == 0 || next.hp <= 0 {
        return 0;
    }
    let fatal_hits = events
        .iter()
        .filter(|e| matches!(e, Event::PlayerDamaged { hp, .. } if *hp <= 0))
        .count() as u32;
    fatal_hits.min(max_possible)
}

fn ismcts_win_reward(effective_hp: f64, max_hp: i32, revives: u32) -> f64 {
    let denom = f64::from(max_hp.max(1));
    let frac = effective_hp / denom;
    if revives == 0 {
        let linear = 0.5 + 0.5 * frac;
        if linear >= 0.05 {
            linear.min(1.0)
        } else {
            let excess = 0.05 - linear;
            0.05 / (1.0 + excess * 2.0)
        }
    } else {
        let shift = revives.min(20);
        let width = 0.40 / f64::from(1u32 << shift);
        let bottom = -0.45 + width;
        let sub = if frac >= 0.0 {
            0.1 + 0.9 * frac.min(1.0)
        } else {
            0.1 / (1.0 - frac)
        };
        bottom + width * sub
    }
}

fn room_hp_weight_for_fight(
    fight: &LoadedFight,
    cli: &CliArgs,
    default_hallway: f64,
    est_win_prob: Option<f64>,
) -> f64 {
    match fight.room_tier {
        0 => cli.hallway_hp_weight.unwrap_or(default_hallway),
        1 => cli.elite_hp_weight.unwrap_or(0.5),
        _ => {
            if let Some(w) = cli.boss_hp_weight {
                return w;
            }
            if fight.valuation.is_final_combat {
                return 0.0;
            }
            if cli.boss_hp_gate
                && let Some(wp) = est_win_prob
            {
                return win_prob_gated_boss_hp_weight(0.5, wp);
            }
            0.5
        }
    }
}

fn drunk_root_potion_hp_cost(fight: &LoadedFight, drunk_root_mask: u64, cli: &CliArgs) -> f64 {
    if !cli.hp_value_rewards {
        return f64::from(drunk_root_mask.count_ones()) * cli.potion_hp_cost;
    }
    if fight.valuation.is_final_combat {
        return 0.0;
    }
    let mut total = 0.0f64;
    let mut mask = drunk_root_mask;
    while mask != 0 {
        let slot = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        if let Some(&c) = fight.root_potion_costs.get(slot) {
            total += f64::from(c);
        } else {
            total += cli.potion_hp_cost;
        }
    }
    total
}

fn compute_rewards(
    state: &HotState,
    fight: &LoadedFight,
    revives: u32,
    drunk_root_mask: u64,
    cards_played: u32,
    cli: &CliArgs,
) -> (f32, f32, f32, f32) {
    let won = state.history.over && state.hp > 0 && state.monsters.iter().all(|m| m.hp <= 0);
    let hp_frac = if won {
        (f64::from(state.hp) / f64::from(state.max_hp.max(1))).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rem_enemy_frac = (f64::from(sts_sim::search::lifecycle_enemy_hp(state))
        / f64::from(fight.init_enemy_hp.max(1)))
    .clamp(0.0, 1.0);
    let pot_cost = drunk_root_potion_hp_cost(fight, drunk_root_mask, cli);
    let persistent_delta = if cli.hp_value_rewards {
        compute_persistent_hp_delta(&fight.root, state, &fight.catalog, &fight.valuation)
    } else {
        0.0
    };
    let revive_cost = if cli.hp_value_rewards {
        compute_revive_hp_cost(&fight.root, revives, &fight.valuation)
    } else {
        0.0
    };
    let play_cost = if cli.hp_value_rewards {
        f64::from(cards_played) * CARD_PLAY_HP_COST
    } else {
        0.0
    };

    let ismcts_r = if fight.bw.timed_out(state) {
        if revives == 0 {
            0.25 * hp_frac
        } else {
            -0.475 + 0.025 * hp_frac
        }
    } else if won {
        let ism_eff_hp = if cli.hp_value_rewards {
            f64::from(state.hp) - pot_cost
        } else {
            f64::from(state.hp)
        };
        ismcts_win_reward(ism_eff_hp, state.max_hp, revives)
    } else {
        -0.5 - 0.5 * rem_enemy_frac
    };

    let rl_u = if cli.hp_value_rewards {
        // `hp_value.rs` linear HP-equivalent valuation mapped cleanly into [-1, 1]:
        //   win:  raw = D + (hp - pot_cost - revive_cost + persistent_delta - play_cost)
        //   loss: raw = -20.0 * rem_enemy_frac - play_cost
        // Preserves exact act-calibrated marginal tradeoff (V_win(0) - V_loss(0)) / (dV/dh) == D!
        let d_pen = f64::from(fight.valuation.death_penalty_hp);
        let eff_hp = f64::from(state.hp) - pot_cost - revive_cost + persistent_delta - play_cost;
        let raw = if fight.bw.timed_out(state) {
            if revives == 0 {
                0.5 * d_pen + eff_hp
            } else {
                eff_hp
            }
        } else if won {
            d_pen + eff_hp
        } else {
            -20.0 * rem_enemy_frac - play_cost
        };
        let scale = (d_pen + f64::from(fight.root.max_hp.max(1)) + 20.0).max(1.0);
        (2.0 * (raw + 20.0) / scale - 1.0).clamp(-1.0, 1.0)
    } else {
        let hp_w = match fight.room_tier {
            0 => cli.hp_w_hallway,
            1 => cli.hp_w_elite,
            _ => cli.hp_w_boss,
        }
        .clamp(0.1, 0.85);
        if fight.bw.timed_out(state) {
            if revives == 0 {
                0.25 * ((f64::from(state.hp) - pot_cost) / f64::from(state.max_hp.max(1)))
                    .clamp(0.0, 1.0)
            } else {
                -0.475
            }
        } else if won {
            if revives == 0 {
                let eff_frac = (f64::from(state.hp) - pot_cost) / f64::from(state.max_hp.max(1));
                let lin = (1.0 - hp_w) + hp_w * eff_frac;
                if lin >= 0.05 {
                    lin.min(1.0)
                } else {
                    0.05 / (1.0 + (0.05 - lin) * 2.0)
                }
            } else {
                ismcts_win_reward(f64::from(state.hp) - pot_cost, state.max_hp, revives)
            }
        } else {
            -(1.0 - hp_w) - hp_w * rem_enemy_frac
        }
    };

    (
        rl_u as f32,
        ismcts_r as f32,
        if won { 1.0 } else { 0.0 },
        hp_frac as f32,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StallVerdict {
    Ok,
    ForceEndTurn,
    AbortLoss,
}

struct StallGuard {
    turn: i16,
    steps_in_turn: u16,
    last_enemy_hp: i32,
    last_player_hp: i32,
    flat_turns: u16,
}

impl StallGuard {
    fn new(state: &HotState) -> Self {
        Self {
            turn: state.turn,
            steps_in_turn: 0,
            last_enemy_hp: sts_sim::search::lifecycle_enemy_hp(state),
            last_player_hp: state.hp,
            flat_turns: 0,
        }
    }
    fn check(&mut self, state: &HotState) -> StallVerdict {
        if state.turn != self.turn {
            let e_hp: i32 = sts_sim::search::lifecycle_enemy_hp(state);
            if e_hp >= self.last_enemy_hp && state.hp >= self.last_player_hp {
                self.flat_turns += 1;
            } else {
                self.flat_turns = 0;
                self.last_enemy_hp = e_hp;
                self.last_player_hp = state.hp;
            }
            self.turn = state.turn;
            self.steps_in_turn = 0;
        }
        self.steps_in_turn += 1;
        if self.flat_turns >= 6 {
            StallVerdict::AbortLoss
        } else if self.steps_in_turn >= 28 {
            StallVerdict::ForceEndTurn
        } else {
            StallVerdict::Ok
        }
    }
}

/// Extract training-only privileged hidden-state features for the Asymmetric Critic.
#[allow(clippy::too_many_arguments)]
fn extract_privileged_features(
    state: &HotState,
    fight: &LoadedFight,
    step_idx: u16,
    potions_used: u32,
    revives_so_far: u32,
) -> PrivilegedFeatures {
    let mut p = [0.0f32; PRIV_DENSE_DIM];
    let mut top_ids = [-1i16; PRIV_TOP_K];
    let mut top_feats = [[0.0f32; PRIV_CARD_FEATS]; PRIV_TOP_K];
    let draw = state.piles.get(PileId::Draw).as_slice();

    // Exact ordered top-10 upcoming draw-pile cards (next 2 turns!)
    let (mut n1, mut atk1, mut skl1, mut pwr1, mut sts1) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut cost1, mut dmg1, mut blk1, mut drw1, mut eng1, mut scl1) =
        (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut n2, mut atk2, mut blk2, mut dmg2, mut pwr2, mut sts2) =
        (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);

    for (k, card) in draw.iter().take(PRIV_TOP_K).enumerate() {
        if let Some(spec) = fight.catalog.spec(card.atom) {
            let sum = fight.summaries.get(card.atom);
            top_ids[k] = spec.identity.id as u16 as i16;
            let c_cost = spec.cost.clamp(0, 5) as f32;
            let c_dmg = (sum.base_damage * sum.hits.max(1)) as f32;
            let c_blk = sum.base_block as f32;
            top_feats[k] = [
                c_cost / 4.0,
                if spec.identity.upgrade > 0 { 1.0 } else { 0.0 },
                if spec.is_attack { 1.0 } else { 0.0 },
                if spec.is_power || sum.scaling {
                    1.0
                } else {
                    0.0
                },
                if spec.is_status_curse { 1.0 } else { 0.0 },
                (c_dmg / 30.0).clamp(0.0, 4.0),
                (c_blk / 25.0).clamp(0.0, 4.0),
                ((sum.draw + sum.energy) as f32 / 4.0).clamp(0.0, 3.0),
            ];
            if k < 5 {
                n1 += 1.0;
                if spec.is_attack {
                    atk1 += 1.0;
                }
                if spec.is_skill {
                    skl1 += 1.0;
                }
                if spec.is_power {
                    pwr1 += 1.0;
                }
                if spec.is_status_curse {
                    sts1 += 1.0;
                }
                cost1 += c_cost;
                dmg1 += c_dmg;
                blk1 += c_blk;
                drw1 += sum.draw as f32;
                eng1 += sum.energy as f32;
                if sum.scaling {
                    scl1 += 1.0;
                }
            } else {
                n2 += 1.0;
                if spec.is_attack {
                    atk2 += 1.0;
                }
                if spec.is_power {
                    pwr2 += 1.0;
                }
                if spec.is_status_curse {
                    sts2 += 1.0;
                }
                blk2 += c_blk;
                dmg2 += c_dmg;
            }
        }
    }
    let d1 = n1.max(1.0);
    p[0] = atk1 / d1;
    p[1] = skl1 / d1;
    p[2] = pwr1 / d1;
    p[3] = sts1 / d1;
    p[4] = (cost1 / d1 / 3.0).clamp(0.0, 2.0);
    p[5] = (dmg1 / 40.0).clamp(0.0, 4.0);
    p[6] = (blk1 / 30.0).clamp(0.0, 4.0);
    p[7] = (drw1 / 4.0).clamp(0.0, 3.0);
    p[8] = (eng1 / 3.0).clamp(0.0, 3.0);
    p[9] = (scl1 / 3.0).clamp(0.0, 2.0);
    let d2 = n2.max(1.0);
    p[10] = atk2 / d2;
    p[11] = (blk2 / 30.0).clamp(0.0, 4.0);
    p[12] = (dmg2 / 40.0).clamp(0.0, 4.0);
    p[13] = (pwr2 / 3.0).clamp(0.0, 2.0);
    p[14] = (sts2 / 3.0).clamp(0.0, 2.0);

    let mut next_pwr_pos: Option<usize> = None;
    let mut best_blk = 0i32;
    let mut best_blk_pos: Option<usize> = None;
    let mut best_dmg = 0i32;
    let mut best_dmg_pos: Option<usize> = None;
    for (idx, card) in draw.iter().enumerate() {
        if let Some(spec) = fight.catalog.spec(card.atom) {
            let sum = fight.summaries.get(card.atom);
            if next_pwr_pos.is_none() && (spec.is_power || sum.scaling) {
                next_pwr_pos = Some(idx);
            }
            if sum.base_block > best_blk {
                best_blk = sum.base_block;
                best_blk_pos = Some(idx);
            }
            let d = sum.base_damage * sum.hits.max(1);
            if d > best_dmg {
                best_dmg = d;
                best_dmg_pos = Some(idx);
            }
        }
    }
    p[15] = next_pwr_pos.map_or(0.0, |i| 1.0 / (1.0 + i as f32));
    p[16] = best_blk_pos.map_or(0.0, |i| 1.0 / (1.0 + i as f32));
    p[17] = best_dmg_pos.map_or(0.0, |i| 1.0 / (1.0 + i as f32));
    if fight.room_tier == 0 {
        p[18] = 1.0;
    } else if fight.room_tier == 1 {
        p[19] = 1.0;
    } else {
        p[20] = 1.0;
    }
    p[21] = if fight.dread { 1.0 } else { 0.0 };
    let max_hp = state.max_hp.max(1) as f32;
    p[22] = (fight.root.hp as f32 / max_hp).clamp(0.0, 1.5);
    p[23] = (fight.root_potions as f32 / 5.0).clamp(0.0, 2.0);
    p[24] = (fight.root_fairies as f32 / 2.0).clamp(0.0, 2.0);
    p[25] = if fight.root_lt_avail { 1.0 } else { 0.0 };
    let cur_enemy_hp: i32 = sts_sim::search::lifecycle_enemy_hp(state);
    p[26] = (f32::from(step_idx) / 40.0).clamp(0.0, 3.0);
    p[27] = (potions_used as f32 / 3.0).clamp(0.0, 2.0);
    p[28] = (revives_so_far as f32 / 2.0).clamp(0.0, 2.0);
    p[29] = ((fight.init_enemy_hp - cur_enemy_hp) as f32 / fight.init_enemy_hp.max(1) as f32)
        .clamp(0.0, 1.5);
    p[30] = ((state.hp - fight.root.hp) as f32 / max_hp).clamp(-1.5, 1.0);
    p[31] = (draw.len() as f32 / 30.0).clamp(0.0, 3.0);

    // Hidden monster AI state per alive monster
    let mut mon_ai = [[0.0f32; PRIV_MON_FEATS]; MAX_MONSTER_TOKS];
    let mut ms = 0usize;
    for m in state.monsters.iter() {
        if m.hp <= 0 || ms >= MAX_MONSTER_TOKS {
            continue;
        }
        mon_ai[ms] = [
            (m.loop_pos as f32 / 8.0).clamp(-1.0, 4.0),
            (m.pressure_gun_damage as f32 / 30.0).clamp(0.0, 4.0),
            if m.spawn_noop { 1.0 } else { 0.0 },
            (m.slot as f32 / 5.0).clamp(0.0, 2.0),
        ];
        ms += 1;
    }

    PrivilegedFeatures {
        priv_dense: p,
        priv_top10_cards: top_ids,
        priv_top10_feats: top_feats,
        priv_mon_ai: mon_ai,
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_privileged(
    pkt: &mut StepPacket,
    state: &HotState,
    fight: &LoadedFight,
    step_idx: u16,
    potions_used: u32,
    revives_so_far: u32,
) {
    let pf = extract_privileged_features(state, fight, step_idx, potions_used, revives_so_far);
    pkt.priv_dense = pf.priv_dense;
    pkt.priv_top10_cards = pf.priv_top10_cards;
    pkt.priv_top10_feats = pf.priv_top10_feats;
    pkt.priv_mon_ai = pf.priv_mon_ai;
}

struct VecEnvSlot {
    fight_idx: usize,
    episode_id: u32,
    state: HotState,
    know: DrawKnowledge,
    actions: Vec<Action>,
    max_drinks: Option<u32>,
    potions_used: u32,
    drunk_root_mask: u64,
    revives_used: u32,
    max_revives: u32,
    cards_played: u32,
    step_idx: u16,
    pending_turn0: bool,
    turn0_entry: HotState,
    stall: StallGuard,
    rng: PolicyRng,
    legal_buf: LegalActionBuffer,
    events: Vec<Event>,
}

fn sample_weighted_fight(cdf: &[f64], rng: &mut PolicyRng) -> usize {
    let r = rng.unit() * cdf.last().copied().unwrap_or(1.0);
    cdf.partition_point(|&v| v < r).min(cdf.len() - 1)
}

fn reset_env_slot(
    slot: &mut VecEnvSlot,
    fights: &[Arc<LoadedFight>],
    cdf: &[f64],
    next_ep_id: &AtomicUsize,
    cli: &CliArgs,
) {
    for _ in 0..32 {
        let fi = sample_weighted_fight(cdf, &mut slot.rng);
        let fight = &fights[fi];
        let ep_id = next_ep_id.fetch_add(1, Ordering::Relaxed) as u32;
        let mut st = hidden::sample_world(&fight.root, &DrawKnowledge::none(), &mut slot.rng);
        if cli.augment_roots && st.max_hp > 10 && slot.rng.unit() < 0.30 {
            let delta = ((slot.rng.unit() * 0.24 - 0.12) * f64::from(st.max_hp)).round() as i32;
            st.hp = (st.hp + delta).clamp((st.max_hp / 5).max(5), st.max_hp);
        }
        let turn0_entry = st.clone();
        let mut know = DrawKnowledge::none();
        let max_drinks = episode_max_drinks(&cli.holdback, u64::from(ep_id));
        let mut potions_used = 0u32;
        let mut drunk_root_mask = 0u64;
        let mut revives_used = 0u32;
        let mut cards_played = 0u32;
        let max_revives = fight.root_fairies + u32::from(fight.root_lt_avail);
        let mut stall = StallGuard::new(&st);
        let mut ok = true;
        let mut forced_steps = 0u32;
        let mut actions_vec = Vec::new();

        // Advance past any trivial 1-action forced states at episode start
        loop {
            if st.history.over || st.hp <= 0 || st.turn > 30 || forced_steps > 200 {
                ok = false;
                break;
            }
            let hb = remaining_holdback(max_drinks, potions_used);
            match engine::legal_actions_checked(&st, &fight.catalog, &mut slot.legal_buf) {
                Ok(acts) => {
                    actions_vec = acts
                        .iter()
                        .copied()
                        .filter(|a| hb.allows(a, 0))
                        .take(MAX_ACTIONS)
                        .collect();
                }
                Err(_) => {
                    ok = false;
                    break;
                }
            }
            if actions_vec.is_empty() {
                ok = false;
                break;
            }
            if actions_vec.len() == 1 {
                let a = actions_vec[0];
                if matches!(a, Action::Play { .. }) {
                    cards_played += 1;
                }
                if let Action::UsePotion { slot: ps, .. } = a {
                    potions_used += 1;
                    if ps < 64 && (fight.root_occ_mask & (1u64 << ps)) != 0 {
                        drunk_root_mask |= 1u64 << ps;
                    }
                }
                let Ok(next) = engine::apply_action_into(&st, &fight.catalog, &a, &mut slot.events)
                else {
                    ok = false;
                    break;
                };
                revives_used = revives_used.saturating_add(count_revives_in_step(
                    &slot.events,
                    &next,
                    max_revives.saturating_sub(revives_used),
                ));
                let Ok(nk) = hidden::observe_step(&fight.catalog, &st, &know, &next, &slot.events)
                else {
                    ok = false;
                    break;
                };
                st = next;
                know = nk;
                forced_steps += 1;
                if stall.check(&st) == StallVerdict::AbortLoss {
                    ok = false;
                    break;
                }
            } else {
                break;
            }
        }

        if ok && actions_vec.len() >= 2 {
            slot.fight_idx = fi;
            slot.episode_id = ep_id;
            slot.state = st;
            slot.know = know;
            slot.actions = actions_vec;
            slot.max_drinks = max_drinks;
            slot.potions_used = potions_used;
            slot.drunk_root_mask = drunk_root_mask;
            slot.revives_used = revives_used;
            slot.max_revives = max_revives;
            slot.cards_played = cards_played;
            slot.step_idx = 0;
            slot.pending_turn0 = cli.emit_turn0_aux;
            slot.turn0_entry = turn0_entry;
            slot.stall = stall;
            return;
        }
    }
    panic!("failed to reset VecEnvSlot after 32 attempts");
}

fn fill_packet_from_slot(pkt: &mut StepPacket, slot: &VecEnvSlot, fights: &[Arc<LoadedFight>]) {
    let fight = &fights[slot.fight_idx];
    let hb = remaining_holdback(slot.max_drinks, slot.potions_used);
    pkt.episode_id = slot.episode_id;
    pkt.room_tier = fight.room_tier;
    pkt.dread = u8::from(fight.dread);
    if slot.pending_turn0 {
        pkt.step_idx = 0;
        pkt.n_act = 0;
        pkt.flags = PKT_FLAG_TURN0_AUX;
        pkt.obs = encode_turn0_predraw_observation(
            &slot.turn0_entry,
            &fight.catalog,
            &fight.summaries,
            fight.init_enemy_hp,
            remaining_holdback(slot.max_drinks, 0),
            &fight.valuation,
        );
        fill_privileged(pkt, &slot.turn0_entry, fight, 0, 0, 0);
        return;
    }
    pkt.step_idx = slot.step_idx;
    pkt.n_act = slot.actions.len().min(MAX_ACTIONS) as u16;
    pkt.flags = 0;
    pkt.obs = encode_entity_observation_with_valuation(
        &slot.state,
        &slot.know,
        &fight.catalog,
        &fight.summaries,
        &slot.actions,
        fight.init_enemy_hp,
        hb,
        0,
        &fight.valuation,
    );
    fill_privileged(
        pkt,
        &slot.state,
        fight,
        slot.step_idx,
        slot.potions_used,
        slot.revives_used,
    );
}

fn step_env_slot(
    slot: &mut VecEnvSlot,
    chosen_idx: u16,
    pkt: &mut StepPacket,
    fights: &[Arc<LoadedFight>],
    cdf: &[f64],
    next_ep_id: &AtomicUsize,
    cli: &CliArgs,
) {
    pkt.done = 0;
    pkt.prev_won = 0;
    pkt.prev_rl_utility = 0.0;
    pkt.prev_ismcts_reward = 0.0;
    pkt.prev_hp_frac = 0.0;
    pkt.prev_potions_used = 0.0;
    pkt.prev_ep_len = 0;

    if slot.pending_turn0 {
        slot.pending_turn0 = false;
        fill_packet_from_slot(pkt, slot, fights);
        return;
    }

    let fight = &fights[slot.fight_idx];
    let idx = usize::from(chosen_idx).min(slot.actions.len().saturating_sub(1));
    let mut act = slot.actions[idx];
    let mut ep_done = false;
    let mut ep_refused = false;
    let mut inner_steps = 0u32;

    loop {
        if matches!(act, Action::Play { .. }) {
            slot.cards_played += 1;
        }
        if let Action::UsePotion { slot: ps, .. } = act {
            slot.potions_used += 1;
            if ps < 64 && (fight.root_occ_mask & (1u64 << ps)) != 0 {
                slot.drunk_root_mask |= 1u64 << ps;
            }
        }
        let Ok(next) =
            engine::apply_action_into(&slot.state, &fight.catalog, &act, &mut slot.events)
        else {
            ep_done = true;
            ep_refused = true;
            break;
        };
        slot.revives_used = slot.revives_used.saturating_add(count_revives_in_step(
            &slot.events,
            &next,
            slot.max_revives.saturating_sub(slot.revives_used),
        ));
        let Ok(nk) =
            hidden::observe_step(&fight.catalog, &slot.state, &slot.know, &next, &slot.events)
        else {
            ep_done = true;
            ep_refused = true;
            break;
        };
        slot.state = next;
        slot.know = nk;
        inner_steps += 1;

        if slot.state.history.over
            || slot.state.hp <= 0
            || slot.state.turn > 30
            || slot.step_idx >= 350
            || inner_steps >= 200
        {
            ep_done = true;
            break;
        }
        let sv = slot.stall.check(&slot.state);
        if sv == StallVerdict::AbortLoss {
            ep_done = true;
            break;
        }
        let hb = remaining_holdback(slot.max_drinks, slot.potions_used);
        let Ok(acts) =
            engine::legal_actions_checked(&slot.state, &fight.catalog, &mut slot.legal_buf)
        else {
            ep_done = true;
            ep_refused = true;
            break;
        };
        let next_actions: Vec<Action> = acts
            .iter()
            .copied()
            .filter(|a| hb.allows(a, 0))
            .take(MAX_ACTIONS)
            .collect();
        if next_actions.is_empty() {
            ep_done = true;
            break;
        }
        if sv == StallVerdict::ForceEndTurn && next_actions.contains(&Action::EndTurn) {
            act = Action::EndTurn;
            continue;
        }
        if next_actions.len() == 1 {
            act = next_actions[0];
            continue;
        }
        slot.actions = next_actions;
        slot.step_idx = slot.step_idx.saturating_add(1);
        break;
    }

    if ep_done {
        let root_pots_drunk = slot.drunk_root_mask.count_ones();
        let (rl_u, ism_r, won_f, hp_f) = if ep_refused {
            (-1.0f32, -1.0f32, 0.0f32, 0.0f32)
        } else {
            compute_rewards(
                &slot.state,
                fight,
                slot.revives_used,
                slot.drunk_root_mask,
                slot.cards_played,
                cli,
            )
        };
        pkt.done = 1;
        pkt.prev_won = u8::from(won_f > 0.5);
        pkt.prev_rl_utility = rl_u;
        pkt.prev_ismcts_reward = ism_r;
        pkt.prev_hp_frac = hp_f;
        pkt.prev_potions_used = root_pots_drunk as f32;
        pkt.prev_ep_len = u32::from(slot.step_idx) + 1;
        pkt.prev_room_tier = u32::from(fight.room_tier);
        pkt.prev_dread = u32::from(fight.dread);
        reset_env_slot(slot, fights, cdf, next_ep_id, cli);
    }

    fill_packet_from_slot(pkt, slot, fights);
}

fn load_manifest_fights(path: &str, max_fights: Option<usize>) -> Vec<Arc<LoadedFight>> {
    let mut specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(path).expect("read manifest")).expect("json");
    if let Some(m) = max_fights {
        specs.truncate(m);
    }
    specs
        .iter()
        .filter_map(|s| load_fight(s).ok().map(Arc::new))
        .collect()
}

fn build_sampling_cdf(fights: &[Arc<LoadedFight>], cli: &CliArgs) -> Vec<f64> {
    let mut cdf = Vec::with_capacity(fights.len());
    let mut acc = 0.0f64;
    for f in fights {
        let mut w = match f.room_tier {
            2 => cli.boss_weight,
            1 => cli.elite_weight,
            _ => cli.hallway_weight,
        };
        if f.dread {
            w *= cli.dread_weight;
        }
        if f.spec.source_tag.as_deref() == Some("v114") {
            w *= cli.v114_weight;
        }
        acc += w.max(0.01);
        cdf.push(acc);
    }
    cdf
}

/// Persistent vectorized RL environment server over shared memory + stdin/stdout sync.
fn cmd_serve_vec(cli: &CliArgs) {
    let shm_path = cli.shm_path.as_deref().expect("--shm-path required");
    let t0 = Instant::now();
    let fights = load_manifest_fights(&cli.manifest, cli.max_fights);
    assert!(!fights.is_empty(), "no admitted fights loaded");
    let cdf = build_sampling_cdf(&fights, cli);
    eprintln!(
        "[rl_entity_env] loaded {} fights in {:.2}s, num_envs={}, workers={}, packet={}B",
        fights.len(),
        t0.elapsed().as_secs_f64(),
        cli.num_envs,
        cli.workers,
        std::mem::size_of::<StepPacket>()
    );

    let n_envs = cli.num_envs;
    let pkt_bytes = std::mem::size_of::<StepPacket>();
    let obs_region_bytes = n_envs * pkt_bytes;
    let act_region_offset = obs_region_bytes;
    let total_bytes = obs_region_bytes + n_envs * 2;

    let shm_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(shm_path)
        .expect("open shm file");
    shm_file.set_len(total_bytes as u64).expect("set shm len");

    let next_ep_id = AtomicUsize::new(1);
    let mut slots: Vec<VecEnvSlot> = (0..n_envs)
        .map(|i| {
            let mut s = VecEnvSlot {
                fight_idx: 0,
                episode_id: 0,
                state: HotState::at_defaults(),
                know: DrawKnowledge::none(),
                actions: Vec::new(),
                max_drinks: None,
                potions_used: 0,
                drunk_root_mask: 0,
                revives_used: 0,
                max_revives: 0,
                cards_played: 0,
                step_idx: 0,
                pending_turn0: false,
                turn0_entry: HotState::at_defaults(),
                stall: StallGuard::new(&HotState::at_defaults()),
                rng: PolicyRng(cli.seed ^ ((i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15))),
                legal_buf: LegalActionBuffer::new(),
                events: Vec::new(),
            };
            reset_env_slot(&mut s, &fights, &cdf, &next_ep_id, cli);
            s
        })
        .collect();

    let mut packets = vec![StepPacket::default(); n_envs];
    for (i, slot) in slots.iter().enumerate() {
        fill_packet_from_slot(&mut packets[i], slot, &fights);
    }
    write_packets_to_shm(&shm_file, &packets);

    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    // Send initial READY handshake: (magic: u32, n_envs: u32, pkt_bytes: u32, step_seq: u32)
    let hdr: [u32; 4] = [ET02_MAGIC, n_envs as u32, pkt_bytes as u32, 0];
    let mut hdr_bytes = [0u8; 16];
    for (k, &v) in hdr.iter().enumerate() {
        hdr_bytes[k * 4..(k + 1) * 4].copy_from_slice(&v.to_le_bytes());
    }
    stdout.write_all(&hdr_bytes).expect("write handshake");
    stdout.flush().expect("flush handshake");

    let workers = cli.workers.clamp(1, 6).min(n_envs);
    let chunk = n_envs.div_ceil(workers);
    let mut act_raw = vec![0u8; n_envs * 2];
    let mut act_u16 = vec![0u16; n_envs];
    let mut cmd_buf = [0u8; 8];

    loop {
        if stdin.read_exact(&mut cmd_buf).is_err() {
            break;
        }
        let seq = u64::from_le_bytes(cmd_buf);
        if seq == u64::MAX {
            break;
        }
        shm_file
            .read_exact_at(&mut act_raw, act_region_offset as u64)
            .expect("read actions from shm");
        for (i, c) in act_raw.chunks_exact(2).enumerate() {
            act_u16[i] = u16::from_le_bytes([c[0], c[1]]);
        }

        std::thread::scope(|scope| {
            let fights_ref = &fights;
            let cdf_ref = &cdf;
            let ep_ref = &next_ep_id;
            for ((slot_chunk, pkt_chunk), act_chunk) in slots
                .chunks_mut(chunk)
                .zip(packets.chunks_mut(chunk))
                .zip(act_u16.chunks(chunk))
            {
                scope.spawn(move || {
                    for ((slot, pkt), &a_idx) in slot_chunk
                        .iter_mut()
                        .zip(pkt_chunk.iter_mut())
                        .zip(act_chunk.iter())
                    {
                        step_env_slot(slot, a_idx, pkt, fights_ref, cdf_ref, ep_ref, cli);
                    }
                });
            }
        });

        write_packets_to_shm(&shm_file, &packets);
        stdout.write_all(&seq.to_le_bytes()).expect("write ack");
        stdout.flush().expect("flush ack");
    }
}

fn write_packets_to_shm(file: &File, packets: &[StepPacket]) {
    let bytes_len = std::mem::size_of_val(packets);
    let raw = unsafe { std::slice::from_raw_parts(packets.as_ptr().cast::<u8>(), bytes_len) };
    file.write_all_at(raw, 0).expect("write packets to shm");
}

fn sample_world_for_index(root: &HotState, index: u64) -> HotState {
    if index == 0 {
        root.clone()
    } else {
        hidden::sample_world(
            root,
            &DrawKnowledge::none(),
            &mut PolicyRng(0x574f_524c_4400_0000 ^ index),
        )
    }
}

fn load_et_weights(cli: &CliArgs) -> Arc<EntityTransformerWeights> {
    let path = cli.weights.as_deref().expect("--weights required");
    let bytes = fs::read(path).expect("read ETW1 weights");
    let mut w = EntityTransformerWeights::from_bytes(&bytes).expect("parse ETW1 weights");
    if cli.i8_quant {
        w = w.quantize_i8();
    }
    Arc::new(w)
}

/// Fast pure-Rust 0-search evaluator with full value calibration + human_0pot breakdown.
fn cmd_eval_fast(cli: &CliArgs) {
    let fights = load_manifest_fights(&cli.manifest, cli.max_fights);
    let weights = load_et_weights(cli);
    let pol = Arc::new(EntityTransformerPolicy::new(
        Arc::clone(&weights),
        EntityPolicyConfig::default(),
        None,
    ));

    let mut jobs: Vec<(usize, u64)> = Vec::new();
    for fi in 0..fights.len() {
        for wi in 0..cli.worlds {
            jobs.push((fi, wi));
        }
    }
    let next_job = Mutex::new(0usize);
    struct EvalRow {
        fi: usize,
        ok: bool,
        won: bool,
        final_hp: i32,
        potions: u32,
        ismcts_r: f64,
        hp_frac: f64,
        root_v: f64,
        root_wp: f64,
        root_hp: f64,
        step_v_se: f64,
        step_v_ae: f64,
        step_wp_brier: f64,
        step_wp_acc: usize,
        step_hp_ae: f64,
        step_cnt: usize,
    }
    let outcomes: Mutex<Vec<EvalRow>> = Mutex::new(Vec::with_capacity(jobs.len()));
    let workers = cli.workers.clamp(1, 6).min(jobs.len().max(1));
    let started = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let fights_ref = &fights;
            let jobs_ref = &jobs;
            let next_ref = &next_job;
            let out_ref = &outcomes;
            let pol_ref = Arc::clone(&pol);
            scope.spawn(move || {
                let mut legal_buf = LegalActionBuffer::new();
                let mut events = Vec::new();
                loop {
                    let ji = {
                        let mut g = next_ref.lock().unwrap();
                        if *g >= jobs_ref.len() {
                            break;
                        }
                        let c = *g;
                        *g += 1;
                        c
                    };
                    let (fi, wi) = jobs_ref[ji];
                    let fight = &fights_ref[fi];
                    let mut state = sample_world_for_index(&fight.root, wi);
                    let mut know = DrawKnowledge::none();
                    let max_drinks = episode_max_drinks(&cli.holdback, wi);
                    let mut potions_used = 0u32;
                    let mut drunk_root_mask = 0u64;
                    let mut revives_used = 0u32;
                    let max_revives = fight.root_fairies + u32::from(fight.root_lt_avail);
                    let mut steps = 0u64;
                    let mut ok = true;
                    let mut stall = StallGuard::new(&state);
                    let mut preds: Vec<(f64, f64, f64)> = Vec::with_capacity(32);

                    while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 400 {
                        let sv = stall.check(&state);
                        if sv == StallVerdict::AbortLoss {
                            break;
                        }
                        let hb = remaining_holdback(max_drinks, potions_used);
                        let actions_vec: Vec<Action> = match engine::legal_actions_checked(
                            &state,
                            &fight.catalog,
                            &mut legal_buf,
                        ) {
                            Ok(acts) => acts
                                .iter()
                                .copied()
                                .filter(|a| hb.allows(a, 0))
                                .take(MAX_ACTIONS)
                                .collect(),
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        };
                        if actions_vec.is_empty() {
                            break;
                        }
                        let chosen = if sv == StallVerdict::ForceEndTurn
                            && actions_vec.contains(&Action::EndTurn)
                        {
                            Action::EndTurn
                        } else if actions_vec.len() == 1 {
                            actions_vec[0]
                        } else {
                            let (act, v, wp, hp) = pol_ref.greedy_action_with_valuation(
                                &state,
                                &know,
                                &fight.catalog,
                                &fight.summaries,
                                &actions_vec,
                                fight.init_enemy_hp,
                                hb,
                                0,
                                &fight.valuation,
                            );
                            preds.push((v, wp, hp));
                            act
                        };
                        if let Action::UsePotion { slot: ps, .. } = chosen {
                            potions_used += 1;
                            if ps < 64 && (fight.root_occ_mask & (1u64 << ps)) != 0 {
                                drunk_root_mask |= 1u64 << ps;
                            }
                        }
                        let Ok(next) =
                            engine::apply_action_into(&state, &fight.catalog, &chosen, &mut events)
                        else {
                            ok = false;
                            break;
                        };
                        revives_used = revives_used.saturating_add(count_revives_in_step(
                            &events,
                            &next,
                            max_revives.saturating_sub(revives_used),
                        ));
                        let Ok(nk) =
                            hidden::observe_step(&fight.catalog, &state, &know, &next, &events)
                        else {
                            ok = false;
                            break;
                        };
                        state = next;
                        know = nk;
                        steps += 1;
                    }
                    let (_, ism_r, won_f, hp_f) =
                        compute_rewards(&state, fight, revives_used, drunk_root_mask, 0, cli);
                    let won = ok && won_f > 0.5;
                    let (rv, rwp, rhp) = preds.first().copied().unwrap_or((0.0, 0.5, 0.5));
                    let mut v_se = 0.0;
                    let mut v_ae = 0.0;
                    let mut wp_b = 0.0;
                    let mut wp_acc = 0usize;
                    let mut hp_ae = 0.0;
                    for &(v, wp, hp) in &preds {
                        v_se += (v - f64::from(ism_r)).powi(2);
                        v_ae += (v - f64::from(ism_r)).abs();
                        wp_b += (wp - f64::from(won_f)).powi(2);
                        if (wp >= 0.5) == won {
                            wp_acc += 1;
                        }
                        hp_ae += (hp - f64::from(hp_f)).abs();
                    }
                    out_ref.lock().unwrap().push(EvalRow {
                        fi,
                        ok,
                        won,
                        final_hp: if won { state.hp } else { 0 },
                        potions: potions_used,
                        ismcts_r: f64::from(ism_r),
                        hp_frac: f64::from(hp_f),
                        root_v: rv,
                        root_wp: rwp,
                        root_hp: rhp,
                        step_v_se: v_se,
                        step_v_ae: v_ae,
                        step_wp_brier: wp_b,
                        step_wp_acc: wp_acc,
                        step_hp_ae: hp_ae,
                        step_cnt: preds.len(),
                    });
                }
            });
        }
    });

    let rows = outcomes.into_inner().unwrap();
    let played: Vec<&EvalRow> = rows.iter().filter(|r| r.ok).collect();
    let n = played.len().max(1) as f64;
    let wins = played.iter().filter(|r| r.won).count();
    let mean_hp = played.iter().map(|r| f64::from(r.final_hp)).sum::<f64>() / n;
    let won_hp = if wins > 0 {
        played
            .iter()
            .filter(|r| r.won)
            .map(|r| f64::from(r.final_hp))
            .sum::<f64>()
            / wins as f64
    } else {
        0.0
    };
    let mean_pots = played.iter().map(|r| f64::from(r.potions)).sum::<f64>() / n;

    let agg_filter = |pred: &dyn Fn(&EvalRow) -> bool| {
        let sub: Vec<&&EvalRow> = played.iter().filter(|r| pred(r)).collect();
        let sn = sub.len().max(1) as f64;
        let sw = sub.iter().filter(|r| r.won).count();
        let shp = sub.iter().map(|r| f64::from(r.final_hp)).sum::<f64>() / sn;
        json!({ "played": sub.len(), "wins": sw, "win_rate": sw as f64 / sn, "mean_hp": shp })
    };

    // Per-fight aggregation (ismcts_policy_bench format!)
    let mut per_fight = Vec::with_capacity(fights.len());
    for (fi, fight) in fights.iter().enumerate() {
        let sub: Vec<&&EvalRow> = played.iter().filter(|r| r.fi == fi).collect();
        let sn = sub.len().max(1) as f64;
        let sw = sub.iter().filter(|r| r.won).count();
        let shp = sub.iter().map(|r| f64::from(r.final_hp)).sum::<f64>() / sn;
        per_fight.push(json!({
            "id": fight.spec.id,
            "played": sub.len(),
            "win_rate": sw as f64 / sn,
            "mean_final_hp": shp,
        }));
    }

    // Calibration metrics (root + all steps)
    let root_brier = played
        .iter()
        .map(|r| (r.root_wp - if r.won { 1.0 } else { 0.0 }).powi(2))
        .sum::<f64>()
        / n;
    let root_wp_acc = played
        .iter()
        .filter(|r| (r.root_wp >= 0.5) == r.won)
        .count() as f64
        / n;
    let root_v_mae = played
        .iter()
        .map(|r| (r.root_v - r.ismcts_r).abs())
        .sum::<f64>()
        / n;
    let root_v_mse = played
        .iter()
        .map(|r| (r.root_v - r.ismcts_r).powi(2))
        .sum::<f64>()
        / n;
    let root_hp_mae = played
        .iter()
        .map(|r| (r.root_hp - r.hp_frac).abs())
        .sum::<f64>()
        / n;
    let tot_steps = played.iter().map(|r| r.step_cnt).sum::<usize>().max(1) as f64;
    let all_brier = played.iter().map(|r| r.step_wp_brier).sum::<f64>() / tot_steps;
    let all_wp_acc = played.iter().map(|r| r.step_wp_acc).sum::<usize>() as f64 / tot_steps;
    let all_v_mae = played.iter().map(|r| r.step_v_ae).sum::<f64>() / tot_steps;
    let all_v_mse = played.iter().map(|r| r.step_v_se).sum::<f64>() / tot_steps;
    let all_hp_mae = played.iter().map(|r| r.step_hp_ae).sum::<f64>() / tot_steps;

    let report = json!({
        "mode": "entity-0search",
        "i8": cli.i8_quant,
        "params": weights.param_count(),
        "holdback": cli.holdback,
        "played": played.len(),
        "total_worlds": rows.len(),
        "wins": wins,
        "win_rate": wins as f64 / n,
        "mean_final_hp": mean_hp,
        "mean_hp_if_won": won_hp,
        "mean_potions_used": mean_pots,
        "mean_iters_per_decision": 0.0,
        "wall_seconds": started.elapsed().as_secs_f64(),
        "non_dread": agg_filter(&|r| !fights[r.fi].dread),
        "dread": agg_filter(&|r| fights[r.fi].dread),
        "hallway": agg_filter(&|r| fights[r.fi].room_tier == 0),
        "elite": agg_filter(&|r| fights[r.fi].room_tier == 1),
        "boss": agg_filter(&|r| fights[r.fi].room_tier == 2),
        "calibration": {
            "root_brier": root_brier,
            "root_win_acc": root_wp_acc,
            "root_v_mae": root_v_mae,
            "root_v_mse": root_v_mse,
            "root_hp_mae": root_hp_mae,
            "all_brier": all_brier,
            "all_win_acc": all_wp_acc,
            "all_v_mae": all_v_mae,
            "all_v_mse": all_v_mse,
            "all_hp_mae": all_hp_mae,
            "total_steps": tot_steps as usize,
        },
        "per_fight": per_fight,
    });
    if let Some(ref out_p) = cli.out {
        fs::write(out_p, serde_json::to_string_pretty(&report).unwrap()).expect("write out");
    }
    println!(
        "{}",
        json!({
            "played": report["played"],
            "wins": report["wins"],
            "win_rate": report["win_rate"],
            "mean_final_hp": report["mean_final_hp"],
            "non_dread": report["non_dread"],
            "dread": report["dread"],
            "hallway": report["hallway"],
            "elite": report["elite"],
            "boss": report["boss"],
            "calibration": report["calibration"],
            "wall_seconds": report["wall_seconds"],
        })
    );
}

/// Optional root-only / top-K Entity Transformer + `v7` inner-tree wrapper (#4435 browser mode).
/// Full controlled `v0.114.0` ISMCTS evaluator for the AlphaZero Hybrid test.
fn cmd_eval_ismcts(cli: &CliArgs) {
    let fights = load_manifest_fights(&cli.manifest, cli.max_fights);
    if cli.gpu_eval_ipc.is_some() {
        assert!(
            cli.root_only_v7.is_none(),
            "--gpu-eval-ipc runs Full-Tree ETW2 mode and cannot be combined with --root-only-v7"
        );
    }
    let rollout_w = cli.rollout_weights.as_deref().map(|p| {
        let txt = fs::read_to_string(p).expect("read rollout weights");
        Arc::new(serde_json::from_str::<NeuralWeights>(&txt).expect("parse NeuralWeights"))
    });
    let cfg = EntityPolicyConfig {
        puct_c: cli.puct_c,
        prior_temp: cli.prior_temp,
        fpu_reduction: cli.fpu,
        leaf_value_weight: cli.leaf_weight,
        rollout_temp: cli.rollout_temp,
        value_scale: 1.0,
    };
    let et_pol = if cli.gpu_eval_ipc.is_none() {
        let weights = load_et_weights(cli);
        Some(Arc::new(EntityTransformerPolicy::new(
            weights,
            cfg.clone(),
            rollout_w.clone(),
        )))
    } else {
        None
    };
    let v7_inner = cli.root_only_v7.as_deref().map(|p| {
        let txt = fs::read_to_string(p).expect("read v7 inner weights");
        let nw: NeuralWeights = serde_json::from_str(&txt).expect("parse v7 NeuralWeights");
        let ncfg = NeuralConfig {
            puct_c: cli.puct_c,
            prior_temp: 1.0,
            fpu_reduction: cli.fpu,
            leaf_value_weight: cli.leaf_weight,
            rollout_kind: if nw.rollout_head.is_some() {
                NeuralRolloutKind::FastLearned
            } else {
                NeuralRolloutKind::Heuristic
            },
            rollout_temp: cli.rollout_temp,
        };
        Arc::new(NeuralPolicy::new(nw, ncfg).expect("v7 neural policy"))
    });

    let batch_cfg = BatchSearchConfig {
        leaf_batch_size: cli
            .leaf_batch_size
            .unwrap_or(if cli.gpu_eval_ipc.is_some() { 16 } else { 1 })
            .max(1),
        virtual_loss: cli.virtual_loss.max(0.0),
    };

    let mut jobs: Vec<(usize, u64)> = Vec::new();
    for fi in 0..fights.len() {
        for wi in 0..cli.worlds {
            jobs.push((fi, wi));
        }
    }
    let next_job = Mutex::new(0usize);
    struct MctsRow {
        fi: usize,
        ok: bool,
        won: bool,
        start_hp: i32,
        final_hp: i32,
        potions: u32,
        revives: u32,
        turns: i16,
        iters_sum: u64,
        decisions: u64,
    }
    let outcomes: Mutex<Vec<MctsRow>> = Mutex::new(Vec::with_capacity(jobs.len()));
    let max_workers = if cli.gpu_eval_ipc.is_some() { 64 } else { 6 };
    let workers = cli.workers.clamp(1, max_workers).min(jobs.len().max(1));
    let gpu_batches_total = AtomicUsize::new(0);
    let gpu_leaves_total = AtomicUsize::new(0);
    let started = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let fights_ref = &fights;
            let jobs_ref = &jobs;
            let next_ref = &next_job;
            let out_ref = &outcomes;
            let et_ref = et_pol.clone();
            let v7_ref = v7_inner.clone();
            let cfg_w = cfg.clone();
            let rollout_w_ref = rollout_w.clone();
            let gpu_ipc_ref = cli.gpu_eval_ipc.as_deref();
            let gb_ref = &gpu_batches_total;
            let gl_ref = &gpu_leaves_total;
            scope.spawn(move || {
                let mut legal_buf = LegalActionBuffer::new();
                let mut events = Vec::new();
                let gpu_pol = gpu_ipc_ref.map(|p| GpuIpcEntityPolicy::new(p, cfg_w, rollout_w_ref));
                let hybrid = v7_ref.map(|v7| {
                    RootHybridPolicy::new(
                        Arc::clone(et_ref.as_ref().expect("CPU et_pol for hybrid")),
                        v7,
                        cli.hybrid_et_evals.max(1),
                    )
                });
                loop {
                    let ji = {
                        let mut g = next_ref.lock().unwrap();
                        if *g >= jobs_ref.len() {
                            break;
                        }
                        let c = *g;
                        *g += 1;
                        c
                    };
                    let (fi, wi) = jobs_ref[ji];
                    let fight = &fights_ref[fi];
                    let mut state = sample_world_for_index(&fight.root, wi);
                    let start_hp = state.hp;
                    let mut know = DrawKnowledge::none();
                    let per_fight_hb = cli.holdback == "per-fight";
                    let max_drinks = if per_fight_hb {
                        fight.spec.max_potions
                    } else {
                        episode_max_drinks(&cli.holdback, wi)
                    };
                    let mut held_slots_mask = 0u64;
                    if per_fight_hb {
                        for &s in &fight.spec.held_slots {
                            if s < 64 {
                                held_slots_mask |= 1u64 << s;
                            }
                        }
                    }
                    let mut potions_used = 0u32;
                    let mut revives_used = 0u32;
                    let max_revives = fight.root_fairies + u32::from(fight.root_lt_avail);
                    let mut steps = 0u64;
                    let mut ok = true;
                    let mut iters_sum = 0u64;
                    let mut decisions = 0u64;
                    let mut stall = StallGuard::new(&state);

                    let hp_w = room_hp_weight_for_fight(fight, cli, 0.5, None);

                    while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 400 {
                        let sv = stall.check(&state);
                        if sv == StallVerdict::AbortLoss {
                            break;
                        }
                        let mut hb = remaining_holdback(max_drinks, potions_used);
                        if held_slots_mask != 0 {
                            let occ = sts_sim::ismcts::occupied_belt_slots(&state);
                            hb.held_slots = held_slots_mask & occ;
                        }
                        let actions_vec: Vec<Action> = match engine::legal_actions_checked(
                            &state,
                            &fight.catalog,
                            &mut legal_buf,
                        ) {
                            Ok(acts) => acts.iter().copied().filter(|a| hb.allows(a, 0)).collect(),
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        };
                        if actions_vec.is_empty() {
                            break;
                        }
                        let chosen = if sv == StallVerdict::ForceEndTurn
                            && actions_vec.contains(&Action::EndTurn)
                        {
                            Action::EndTurn
                        } else if actions_vec.len() == 1 {
                            actions_vec[0]
                        } else {
                            let mut params = IsmctsParams::new(
                                Information::Hidden,
                                cli.iters,
                                cli.seed
                                    ^ (fi as u64).wrapping_mul(10007)
                                    ^ wi.wrapping_mul(0x9e37_79b9)
                                    ^ steps.wrapping_mul(31),
                            );
                            params.holdback = hb;
                            if cli.hp_value_rewards {
                                params.potion_hp_costs =
                                    compute_root_potion_slot_costs(&state, &fight.valuation);
                            }
                            params.root_mode = build_root_mode(cli);
                            params.root_crn = cli.root_crn;
                            params.hp_reward_weight = hp_w;
                            params.detect_lethal = cli.detect_lethal;
                            params.prune_dominated_order = cli.prune_dominated_order;
                            if let Some(lw_fin) = cli.leaf_weight_final {
                                params.leaf_value_anneal = Some(LeafValueAnneal {
                                    start_iter: cli.leaf_anneal_start,
                                    end_iter: cli.leaf_anneal_end,
                                    end_weight: lw_fin,
                                });
                            }
                            let budget = SearchBudget::flat_millis(cli.max_millis);
                            let res = if let Some(ref gpol) = gpu_pol {
                                ismcts::search_with_batched_policy(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &params,
                                    gpol,
                                    budget,
                                    batch_cfg,
                                )
                            } else if let Some(ref hpol) = hybrid {
                                hpol.reset_decision();
                                ismcts::search_with_policy_budget(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &params,
                                    hpol,
                                    budget,
                                )
                            } else if batch_cfg.leaf_batch_size > 1 {
                                ismcts::search_with_batched_policy(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &params,
                                    et_ref.as_ref().expect("CPU et_pol").as_ref(),
                                    budget,
                                    batch_cfg,
                                )
                            } else {
                                ismcts::search_with_policy_budget(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &params,
                                    et_ref.as_ref().expect("CPU et_pol").as_ref(),
                                    budget,
                                )
                            };
                            let Ok(sr) = res else {
                                ok = false;
                                break;
                            };
                            iters_sum += sr.iterations;
                            decisions += 1;
                            sr.recommended.unwrap_or(actions_vec[0])
                        };
                        if matches!(chosen, Action::UsePotion { .. }) {
                            potions_used += 1;
                        }
                        let Ok(next) =
                            engine::apply_action_into(&state, &fight.catalog, &chosen, &mut events)
                        else {
                            ok = false;
                            break;
                        };
                        revives_used = revives_used.saturating_add(count_revives_in_step(
                            &events,
                            &next,
                            max_revives.saturating_sub(revives_used),
                        ));
                        let Ok(nk) =
                            hidden::observe_step(&fight.catalog, &state, &know, &next, &events)
                        else {
                            ok = false;
                            break;
                        };
                        state = next;
                        know = nk;
                        steps += 1;
                    }
                    let won = ok
                        && state.history.over
                        && state.hp > 0
                        && state.monsters.iter().all(|m| m.hp <= 0);
                    out_ref.lock().unwrap().push(MctsRow {
                        fi,
                        ok,
                        won,
                        start_hp,
                        final_hp: if won { state.hp } else { 0 },
                        potions: potions_used,
                        revives: revives_used,
                        turns: state.turn,
                        iters_sum,
                        decisions,
                    });
                }
                if let Some(ref gpol) = gpu_pol {
                    let (b, l) = gpol.eval_stats();
                    gb_ref.fetch_add(b, Ordering::Relaxed);
                    gl_ref.fetch_add(l, Ordering::Relaxed);
                }
            });
        }
    });

    let rows = outcomes.into_inner().unwrap();
    let played: Vec<&MctsRow> = rows.iter().filter(|r| r.ok).collect();
    let n = played.len().max(1) as f64;
    let wins = played.iter().filter(|r| r.won).count();
    let mean_hp = played.iter().map(|r| f64::from(r.final_hp)).sum::<f64>() / n;
    let won_hp = if wins > 0 {
        played
            .iter()
            .filter(|r| r.won)
            .map(|r| f64::from(r.final_hp))
            .sum::<f64>()
            / wins as f64
    } else {
        0.0
    };
    let mean_pots = played.iter().map(|r| f64::from(r.potions)).sum::<f64>() / n;
    let tot_iters: u64 = played.iter().map(|r| r.iters_sum).sum();
    let tot_decs: u64 = played.iter().map(|r| r.decisions).sum();

    let mut per_fight = Vec::with_capacity(fights.len());
    for (fi, fight) in fights.iter().enumerate() {
        let sub: Vec<&&MctsRow> = played.iter().filter(|r| r.fi == fi).collect();
        let sn = sub.len().max(1) as f64;
        let sw = sub.iter().filter(|r| r.won).count();
        let shp = sub.iter().map(|r| f64::from(r.final_hp)).sum::<f64>() / sn;
        let spot = sub.iter().map(|r| f64::from(r.potions)).sum::<f64>() / sn;
        let srev = sub.iter().map(|r| f64::from(r.revives)).sum::<f64>() / sn;
        let sturn = sub.iter().map(|r| f64::from(r.turns)).sum::<f64>() / sn;
        let sstart = sub.first().map_or(fight.root.hp, |r| r.start_hp);
        per_fight.push(json!({
            "id": fight.spec.id,
            "played": sub.len(),
            "win_rate": sw as f64 / sn,
            "start_hp": sstart,
            "mean_final_hp": shp,
            "mean_potions_used": spot,
            "mean_revives_used": srev,
            "mean_turns": sturn,
        }));
    }

    let wall_secs = started.elapsed().as_secs_f64();
    let gpu_batches = gpu_batches_total.load(Ordering::Relaxed);
    let gpu_leaves = gpu_leaves_total.load(Ordering::Relaxed);
    let report = json!({
        "mode": if cli.gpu_eval_ipc.is_some() {
            "entity-gpu-batched-full-tree-ismcts"
        } else if cli.root_only_v7.is_some() {
            "entity-root-hybrid-ismcts"
        } else {
            "entity-ismcts"
        },
        "gpu_eval_ipc": cli.gpu_eval_ipc.is_some(),
        "leaf_batch_size": batch_cfg.leaf_batch_size,
        "virtual_loss": batch_cfg.virtual_loss,
        "i8": cli.i8_quant,
        "iters": cli.iters,
        "leaf_weight": cli.leaf_weight,
        "leaf_weight_final": cli.leaf_weight_final,
        "holdback": cli.holdback,
        "played": played.len(),
        "total_worlds": rows.len(),
        "wins": wins,
        "win_rate": wins as f64 / n,
        "mean_final_hp": mean_hp,
        "mean_hp_if_won": won_hp,
        "mean_potions_used": mean_pots,
        "total_iters": tot_iters,
        "total_decisions": tot_decs,
        "mean_iters_per_decision": tot_iters as f64 / tot_decs.max(1) as f64,
        "iters_per_sec": tot_iters as f64 / wall_secs.max(1e-6),
        "ms_per_decision": wall_secs * 1000.0 / tot_decs.max(1) as f64,
        "gpu_batches": gpu_batches,
        "gpu_leaves": gpu_leaves,
        "wall_seconds": wall_secs,
        "per_fight": per_fight,
    });
    if let Some(ref out_p) = cli.out {
        fs::write(out_p, serde_json::to_string_pretty(&report).unwrap()).expect("write out");
    }
    println!(
        "{}",
        json!({
            "mode": report["mode"],
            "leaf_batch_size": report["leaf_batch_size"],
            "played": report["played"],
            "wins": report["wins"],
            "win_rate": report["win_rate"],
            "mean_final_hp": report["mean_final_hp"],
            "mean_hp_if_won": report["mean_hp_if_won"],
            "mean_potions_used": report["mean_potions_used"],
            "mean_iters_per_decision": report["mean_iters_per_decision"],
            "iters_per_sec": report["iters_per_sec"],
            "ms_per_decision": report["ms_per_decision"],
            "gpu_batches": report["gpu_batches"],
            "gpu_leaves": report["gpu_leaves"],
            "wall_seconds": report["wall_seconds"],
        })
    );
}

/// Benchmark single-state native inference latency (`f32` vs `i8`) on real combat roots.
fn cmd_bench_infer(cli: &CliArgs) {
    let fights = load_manifest_fights(&cli.manifest, cli.max_fights.or(Some(32)));
    let w_f32 = if let Some(ref p) = cli.weights {
        EntityTransformerWeights::from_bytes(&fs::read(p).expect("read weights"))
            .expect("parse ETW1")
    } else {
        EntityTransformerWeights::deterministic_test_weights(128, 3, 4, 256)
    };
    let w_i8 = w_f32.quantize_i8();
    let mut legal_buf = LegalActionBuffer::new();
    let mut samples = Vec::new();
    for f in &fights {
        if let Ok(acts) = engine::legal_actions_checked(&f.root, &f.catalog, &mut legal_buf) {
            let av: Vec<Action> = acts.iter().copied().take(MAX_ACTIONS).collect();
            if !av.is_empty() {
                samples.push(encode_entity_observation_with_valuation(
                    &f.root,
                    &DrawKnowledge::none(),
                    &f.catalog,
                    &f.summaries,
                    &av,
                    f.init_enemy_hp,
                    PotionHoldback::unlimited(),
                    0,
                    &f.valuation,
                ));
            }
        }
    }
    let mean_active_toks = samples
        .iter()
        .map(|o| o.tok_mask.iter().filter(|&&m| m != 0).count() as f64)
        .sum::<f64>()
        / samples.len().max(1) as f64;
    let mean_acts =
        samples.iter().map(|o| f64::from(o.n_act)).sum::<f64>() / samples.len().max(1) as f64;

    let reps = 20usize;
    let total = samples.len() * reps;
    // Warmup
    for o in samples.iter().take(4) {
        std::hint::black_box(w_f32.forward(o));
        std::hint::black_box(w_i8.forward(o));
    }
    let t0 = Instant::now();
    for _ in 0..reps {
        for o in &samples {
            std::hint::black_box(w_f32.forward(o));
        }
    }
    let ms_f32 = t0.elapsed().as_secs_f64() * 1000.0 / total.max(1) as f64;

    let t1 = Instant::now();
    let mut max_v_diff = 0.0f64;
    let mut max_l_diff = 0.0f64;
    for _ in 0..reps {
        for o in &samples {
            std::hint::black_box(w_i8.forward(o));
        }
    }
    let ms_i8 = t1.elapsed().as_secs_f64() * 1000.0 / total.max(1) as f64;
    for o in &samples {
        let (vf, _, _, lf) = w_f32.forward(o);
        let (vi, _, _, li) = w_i8.forward(o);
        max_v_diff = max_v_diff.max((vf - vi).abs());
        for (&a, &b) in lf.iter().zip(li.iter()) {
            max_l_diff = max_l_diff.max((a - b).abs());
        }
    }
    println!(
        "{}",
        json!({
            "params": w_f32.param_count(),
            "d_model": w_f32.d_model,
            "n_layers": w_f32.n_layers,
            "n_heads": w_f32.n_heads,
            "ff_dim": w_f32.ff_dim,
            "samples": samples.len(),
            "mean_active_tokens": mean_active_toks,
            "max_tokens": MAX_TOKENS,
            "mean_actions": mean_acts,
            "native_f32_ms_per_eval": ms_f32,
            "native_i8_ms_per_eval": ms_i8,
            "f32_vs_i8_max_v_diff": max_v_diff,
            "f32_vs_i8_max_logit_diff": max_l_diff,
        })
    );
}

/// Dump real encoded `StepPacket`s + Rust `f32`/`i8` outputs for exact Python/MLX parity tests.
fn cmd_dump_parity(cli: &CliArgs) {
    let out_prefix = cli.out.as_deref().expect("--out prefix required");
    let fights = load_manifest_fights(&cli.manifest, Some(cli.n_samples));
    let w_f32 = load_et_weights(cli);
    let w_i8 = w_f32.quantize_i8();
    let mut legal_buf = LegalActionBuffer::new();
    let mut packets = Vec::new();
    let mut rows = Vec::new();

    for f in &fights {
        let Ok(acts) = engine::legal_actions_checked(&f.root, &f.catalog, &mut legal_buf) else {
            continue;
        };
        let av: Vec<Action> = acts.iter().copied().take(MAX_ACTIONS).collect();
        if av.is_empty() {
            continue;
        }
        let mut pkt = StepPacket {
            n_act: av.len() as u16,
            room_tier: f.room_tier,
            dread: u8::from(f.dread),
            obs: encode_entity_observation_with_valuation(
                &f.root,
                &DrawKnowledge::none(),
                &f.catalog,
                &f.summaries,
                &av,
                f.init_enemy_hp,
                PotionHoldback::unlimited(),
                0,
                &f.valuation,
            ),
            ..StepPacket::default()
        };
        fill_privileged(&mut pkt, &f.root, f, 0, 0, 0);
        let (vf, wpf, hpf, lf) = w_f32.forward(&pkt.obs);
        let (vi, wpi, hpi, li) = w_i8.forward(&pkt.obs);
        rows.push(json!({
            "id": f.spec.id,
            "n_act": av.len(),
            "f32": { "v": vf, "wp": wpf, "hp": hpf, "logits": lf },
            "i8":  { "v": vi, "wp": wpi, "hp": hpi, "logits": li },
        }));
        packets.push(pkt);
    }

    let bin_path = format!("{out_prefix}.packets.bin");
    let json_path = format!("{out_prefix}.rust_out.json");
    let raw_len = std::mem::size_of_val(packets.as_slice());
    let raw = unsafe { std::slice::from_raw_parts(packets.as_ptr().cast::<u8>(), raw_len) };
    fs::write(&bin_path, raw).expect("write packets bin");
    fs::write(&json_path, serde_json::to_string_pretty(&rows).unwrap()).expect("write parity json");
    println!(
        "{}",
        json!({ "packets": packets.len(), "bin": bin_path, "json": json_path })
    );
}

/// Generate `AZ01` AlphaZero MCTS self-play or human `.mcr` training shards.
fn cmd_gen_az(cli: &CliArgs) {
    let out_path = cli.out.as_deref().expect("--out required");
    let t0 = Instant::now();
    let fights = load_manifest_fights(&cli.manifest, cli.max_fights);
    assert!(!fights.is_empty(), "no admitted fights loaded");
    let writer = Arc::new(Mutex::new(BufWriter::new(
        File::create(out_path).expect("create AZ01 out"),
    )));
    let stats = Arc::new(Mutex::new((0usize, 0usize, 0usize))); // (records, wins, eps)

    if cli.az_mode == "human-mcr" {
        let next_i = Mutex::new(0usize);
        let workers = cli.workers.clamp(1, 6).min(fights.len().max(1));
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let fights_ref = &fights;
                let next_ref = &next_i;
                let w_ref = Arc::clone(&writer);
                let st_ref = Arc::clone(&stats);
                scope.spawn(move || {
                    let mut legal_buf = LegalActionBuffer::new();
                    let mut events = Vec::new();
                    loop {
                        let fi = {
                            let mut g = next_ref.lock().unwrap();
                            if *g >= fights_ref.len() {
                                break;
                            }
                            let c = *g;
                            *g += 1;
                            c
                        };
                        let fight = &fights_ref[fi];
                        let Some(ref mcr_p) = fight.spec.mcr else {
                            continue;
                        };
                        let Ok(bytes) = fs::read(mcr_p) else {
                            continue;
                        };
                        let Ok(replay) = mcr::decode(&bytes) else {
                            continue;
                        };
                        let Ok(rec) = recorded::recorded_line(&fight.doc, &replay) else {
                            continue;
                        };
                        let mut parsed = Vec::with_capacity(rec.actions.len());
                        let mut used_pot = false;
                        let mut ok = true;
                        for av1 in &rec.actions {
                            let Ok(a) = Action::try_from(av1.clone()) else {
                                ok = false;
                                break;
                            };
                            if matches!(a, Action::UsePotion { .. }) {
                                used_pot = true;
                            }
                            parsed.push(a);
                        }
                        if !ok {
                            continue;
                        }
                        let hb = if !used_pot && fi % 2 == 1 {
                            PotionHoldback::no_potions()
                        } else {
                            PotionHoldback::unlimited()
                        };
                        let mut state = fight.root.clone();
                        let mut know = DrawKnowledge::none();
                        let mut revives = 0u32;
                        let max_revives = fight.root_fairies + u32::from(fight.root_lt_avail);
                        let mut traj: Vec<(EntityObs, [f32; MAX_ACTIONS], u16)> = Vec::new();
                        for act in &parsed {
                            let Ok(acts) = engine::legal_actions_checked(
                                &state,
                                &fight.catalog,
                                &mut legal_buf,
                            ) else {
                                ok = false;
                                break;
                            };
                            let av: Vec<Action> = acts
                                .iter()
                                .copied()
                                .filter(|a| hb.allows(a, 0))
                                .take(MAX_ACTIONS)
                                .collect();
                            if av.len() > 1
                                && let Some(pos) = av.iter().position(|a| a == act)
                            {
                                let obs = encode_entity_observation_with_valuation(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &fight.summaries,
                                    &av,
                                    fight.init_enemy_hp,
                                    hb,
                                    0,
                                    &fight.valuation,
                                );
                                let mut tp = [0.0f32; MAX_ACTIONS];
                                tp[pos] = 1.0;
                                traj.push((obs, tp, av.len() as u16));
                            }
                            let Ok(next) =
                                engine::apply_action_into(&state, &fight.catalog, act, &mut events)
                            else {
                                ok = false;
                                break;
                            };
                            revives = revives.saturating_add(count_revives_in_step(
                                &events,
                                &next,
                                max_revives.saturating_sub(revives),
                            ));
                            let Ok(nk) =
                                hidden::observe_step(&fight.catalog, &state, &know, &next, &events)
                            else {
                                ok = false;
                                break;
                            };
                            state = next;
                            know = nk;
                        }
                        if ok && !traj.is_empty() {
                            let (_, ism_r, won_f, hp_f) = compute_rewards(
                                &state,
                                fight,
                                revives,
                                if used_pot { fight.root_occ_mask } else { 0 },
                                0,
                                cli,
                            );
                            let mut w = w_ref.lock().unwrap();
                            for (obs, tp, n_act) in traj.iter() {
                                let az = AzRecord {
                                    magic: AZ01_MAGIC,
                                    n_act: *n_act,
                                    room_tier: fight.room_tier,
                                    dread: u8::from(fight.dread),
                                    search_q: ism_r,
                                    ismcts_reward: ism_r,
                                    won: won_f,
                                    hp_frac: hp_f,
                                    source_kind: 1,
                                    _pad: [0; 3],
                                    target_probs: *tp,
                                    obs: obs.clone(),
                                };
                                let raw = unsafe {
                                    std::slice::from_raw_parts(
                                        (&az as *const AzRecord).cast::<u8>(),
                                        std::mem::size_of::<AzRecord>(),
                                    )
                                };
                                w.write_all(raw).expect("write az");
                            }
                            let mut st = st_ref.lock().unwrap();
                            st.0 += traj.len();
                            st.1 += usize::from(won_f > 0.5);
                            st.2 += 1;
                        }
                    }
                });
            }
        });
    } else {
        // MCTS self-play teacher: either EntityTransformer (--weights) or v7 NeuralWeights (--rollout-weights)
        let et_pol = cli.weights.as_deref().map(|_| {
            let w = load_et_weights(cli);
            let rw = cli.rollout_weights.as_deref().map(|p| {
                let txt = fs::read_to_string(p).expect("read rollout weights");
                Arc::new(serde_json::from_str::<NeuralWeights>(&txt).expect("parse NeuralWeights"))
            });
            let cfg = EntityPolicyConfig {
                puct_c: cli.puct_c,
                prior_temp: cli.prior_temp,
                fpu_reduction: cli.fpu,
                leaf_value_weight: cli.leaf_weight,
                rollout_temp: cli.rollout_temp,
                value_scale: 1.0,
            };
            Arc::new(EntityTransformerPolicy::new(w, cfg, rw))
        });
        let v7_pol = if et_pol.is_none() {
            let p = cli
                .rollout_weights
                .as_deref()
                .expect("--weights or --rollout-weights required for gen-az mcts");
            let txt = fs::read_to_string(p).expect("read v7 weights");
            let nw: NeuralWeights = serde_json::from_str(&txt).expect("parse v7 NeuralWeights");
            let ncfg = NeuralConfig {
                puct_c: cli.puct_c,
                prior_temp: cli.prior_temp,
                fpu_reduction: cli.fpu,
                leaf_value_weight: cli.leaf_weight,
                rollout_kind: if nw.rollout_head.is_some() {
                    NeuralRolloutKind::FastLearned
                } else {
                    NeuralRolloutKind::Heuristic
                },
                rollout_temp: cli.rollout_temp,
            };
            Some(Arc::new(
                NeuralPolicy::new(nw, ncfg).expect("v7 neural policy"),
            ))
        } else {
            None
        };

        let cdf = build_sampling_cdf(&fights, cli);
        let n_jobs = cli.sample_roots.unwrap_or(fights.len());
        let mut job_rng = PolicyRng(cli.seed);
        let jobs: Vec<(usize, u64)> = (0..n_jobs)
            .map(|ji| (sample_weighted_fight(&cdf, &mut job_rng), ji as u64))
            .collect();
        let next_job = Mutex::new(0usize);
        let workers = cli.workers.clamp(1, 6).min(jobs.len().max(1));

        std::thread::scope(|scope| {
            for _ in 0..workers {
                let fights_ref = &fights;
                let jobs_ref = &jobs;
                let next_ref = &next_job;
                let w_ref = Arc::clone(&writer);
                let st_ref = Arc::clone(&stats);
                let et_ref = et_pol.clone();
                let v7_ref = v7_pol.clone();
                scope.spawn(move || {
                    let mut legal_buf = LegalActionBuffer::new();
                    let mut events = Vec::new();
                    loop {
                        let ji = {
                            let mut g = next_ref.lock().unwrap();
                            if *g >= jobs_ref.len() {
                                break;
                            }
                            let c = *g;
                            *g += 1;
                            c
                        };
                        let (fi, ep_key) = jobs_ref[ji];
                        let fight = &fights_ref[fi];
                        let mut rng = PolicyRng(
                            cli.seed ^ ep_key.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x517c_c1b7,
                        );
                        let mut state =
                            hidden::sample_world(&fight.root, &DrawKnowledge::none(), &mut rng);
                        if cli.augment_roots && state.max_hp > 10 && rng.unit() < 0.25 {
                            let d = ((rng.unit() * 0.24 - 0.12) * f64::from(state.max_hp)).round()
                                as i32;
                            state.hp =
                                (state.hp + d).clamp((state.max_hp / 5).max(5), state.max_hp);
                        }
                        let mut know = DrawKnowledge::none();
                        let max_drinks = episode_max_drinks(&cli.holdback, ep_key);
                        let mut potions_used = 0u32;
                        let mut drunk_root_mask = 0u64;
                        let mut revives_used = 0u32;
                        let max_revives = fight.root_fairies + u32::from(fight.root_lt_avail);
                        let mut steps = 0u64;
                        let mut ok = true;
                        let mut stall = StallGuard::new(&state);
                        let hp_w = room_hp_weight(fight.room_tier, cli, 0.75);
                        let mut traj: Vec<(EntityObs, [f32; MAX_ACTIONS], u16, f32)> = Vec::new();

                        while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 250
                        {
                            let sv = stall.check(&state);
                            if sv == StallVerdict::AbortLoss {
                                break;
                            }
                            let hb = remaining_holdback(max_drinks, potions_used);
                            let av: Vec<Action> = match engine::legal_actions_checked(
                                &state,
                                &fight.catalog,
                                &mut legal_buf,
                            ) {
                                Ok(acts) => acts
                                    .iter()
                                    .copied()
                                    .filter(|a| hb.allows(a, 0))
                                    .take(MAX_ACTIONS)
                                    .collect(),
                                Err(_) => {
                                    ok = false;
                                    break;
                                }
                            };
                            if av.is_empty() {
                                break;
                            }
                            let chosen = if sv == StallVerdict::ForceEndTurn
                                && av.contains(&Action::EndTurn)
                            {
                                Action::EndTurn
                            } else if av.len() == 1 {
                                av[0]
                            } else {
                                let mut params = IsmctsParams::new(
                                    Information::Hidden,
                                    cli.iters,
                                    cli.seed ^ ep_key.wrapping_mul(10007) ^ steps.wrapping_mul(31),
                                );
                                params.holdback = hb;
                                if cli.hp_value_rewards {
                                    params.potion_hp_costs =
                                        compute_root_potion_slot_costs(&state, &fight.valuation);
                                }
                                params.root_mode = RootSearchMode::CompletedQ {
                                    c_visit: 50.0,
                                    c_scale: 0.25,
                                    q_shrink: 8.0,
                                };
                                params.hp_reward_weight = hp_w;
                                params.detect_lethal = cli.detect_lethal;
                                if let Some(lw_fin) = cli.leaf_weight_final {
                                    params.leaf_value_anneal = Some(LeafValueAnneal {
                                        start_iter: cli.leaf_anneal_start,
                                        end_iter: cli.leaf_anneal_end,
                                        end_weight: lw_fin,
                                    });
                                }
                                let budget = SearchBudget::flat_millis(Some(250));
                                let res = if let Some(ref ep) = et_ref {
                                    ismcts::search_with_policy_budget(
                                        &state,
                                        &know,
                                        &fight.catalog,
                                        &params,
                                        ep.as_ref(),
                                        budget,
                                    )
                                } else {
                                    ismcts::search_with_policy_budget(
                                        &state,
                                        &know,
                                        &fight.catalog,
                                        &params,
                                        v7_ref.as_ref().unwrap().as_ref(),
                                        budget,
                                    )
                                };
                                let Ok(sr) = res else {
                                    ok = false;
                                    break;
                                };
                                let total_v: u64 = sr.root.iter().map(|s| s.visits).sum();
                                if total_v == 0 || sr.recommended.is_none() {
                                    ok = false;
                                    break;
                                }
                                let q_root: f64 = sr
                                    .root
                                    .iter()
                                    .map(|s| s.mean * (s.visits as f64))
                                    .sum::<f64>()
                                    / (total_v as f64);
                                let mut raw_w = vec![0.0f64; av.len()];
                                let mut w_sum = 0.0f64;
                                for st in &sr.root {
                                    if let Some(pos) = av.iter().position(|a| *a == st.action) {
                                        let vf = st.visits as f64;
                                        let qh = (vf * st.mean + 8.0 * q_root) / (vf + 8.0);
                                        let w = (vf / total_v as f64)
                                            * (cli.target_q_beta * (qh - q_root))
                                                .clamp(-20.0, 20.0)
                                                .exp();
                                        raw_w[pos] = w;
                                        w_sum += w;
                                    }
                                }
                                let mut tp = [0.0f32; MAX_ACTIONS];
                                if w_sum > 0.0 {
                                    for (pos, &w) in raw_w.iter().enumerate() {
                                        tp[pos] = (w / w_sum) as f32;
                                    }
                                }
                                let rec = sr.recommended.unwrap();
                                let root_q = sr
                                    .root
                                    .iter()
                                    .find(|s| s.action == rec)
                                    .map_or(q_root, |s| s.mean)
                                    as f32;
                                let obs = encode_entity_observation_with_valuation(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &fight.summaries,
                                    &av,
                                    fight.init_enemy_hp,
                                    hb,
                                    0,
                                    &fight.valuation,
                                );
                                traj.push((obs, tp, av.len() as u16, root_q));
                                if cli.explore_temp > 0.0 && state.turn <= 3 && sr.root.len() > 1 {
                                    let inv_t = 1.0 / cli.explore_temp;
                                    let ws: Vec<f64> = sr
                                        .root
                                        .iter()
                                        .map(|s| (s.visits as f64).powf(inv_t))
                                        .collect();
                                    let ws_sum: f64 = ws.iter().sum();
                                    let mut r = rng.unit() * ws_sum;
                                    let mut pick_a = rec;
                                    for (s, &w) in sr.root.iter().zip(ws.iter()) {
                                        r -= w;
                                        if r < 0.0 {
                                            pick_a = s.action;
                                            break;
                                        }
                                    }
                                    pick_a
                                } else {
                                    rec
                                }
                            };
                            if let Action::UsePotion { slot: ps, .. } = chosen {
                                potions_used += 1;
                                if ps < 64 && (fight.root_occ_mask & (1u64 << ps)) != 0 {
                                    drunk_root_mask |= 1u64 << ps;
                                }
                            }
                            let Ok(next) = engine::apply_action_into(
                                &state,
                                &fight.catalog,
                                &chosen,
                                &mut events,
                            ) else {
                                ok = false;
                                break;
                            };
                            revives_used = revives_used.saturating_add(count_revives_in_step(
                                &events,
                                &next,
                                max_revives.saturating_sub(revives_used),
                            ));
                            let Ok(nk) =
                                hidden::observe_step(&fight.catalog, &state, &know, &next, &events)
                            else {
                                ok = false;
                                break;
                            };
                            state = next;
                            know = nk;
                            steps += 1;
                        }
                        if ok && !traj.is_empty() {
                            let (_, ism_r, won_f, hp_f) = compute_rewards(
                                &state,
                                fight,
                                revives_used,
                                drunk_root_mask,
                                0,
                                cli,
                            );
                            let mut w = w_ref.lock().unwrap();
                            for (obs, tp, n_act, sq) in traj.iter() {
                                let az = AzRecord {
                                    magic: AZ01_MAGIC,
                                    n_act: *n_act,
                                    room_tier: fight.room_tier,
                                    dread: u8::from(fight.dread),
                                    search_q: *sq,
                                    ismcts_reward: ism_r,
                                    won: won_f,
                                    hp_frac: hp_f,
                                    source_kind: 0,
                                    _pad: [0; 3],
                                    target_probs: *tp,
                                    obs: obs.clone(),
                                };
                                let raw = unsafe {
                                    std::slice::from_raw_parts(
                                        (&az as *const AzRecord).cast::<u8>(),
                                        std::mem::size_of::<AzRecord>(),
                                    )
                                };
                                w.write_all(raw).expect("write az");
                            }
                            let mut st = st_ref.lock().unwrap();
                            st.0 += traj.len();
                            st.1 += usize::from(won_f > 0.5);
                            st.2 += 1;
                        }
                    }
                });
            }
        });
    }

    writer.lock().unwrap().flush().unwrap();
    let st = *stats.lock().unwrap();
    let secs = t0.elapsed().as_secs_f64();
    println!(
        "{}",
        json!({
            "out": out_path,
            "az_mode": cli.az_mode,
            "records": st.0,
            "episodes": st.2,
            "wins": st.1,
            "win_rate": st.1 as f64 / st.2.max(1) as f64,
            "records_per_sec": st.0 as f64 / secs.max(1e-6),
            "seconds": secs,
        })
    );
}

fn build_root_mode(cli: &CliArgs) -> RootSearchMode {
    match cli.root_mode.as_str() {
        "seq-halving" | "sequential-halving" | "gumbel" => RootSearchMode::SequentialHalving {
            max_considered: cli.gumbel_m.max(2),
            c_visit: cli.gumbel_c_visit,
            c_scale: cli.gumbel_c_scale,
            gumbel_scale: cli.gumbel_scale,
        },
        "standard" | "puct" => RootSearchMode::Standard,
        _ => RootSearchMode::CompletedQ {
            c_visit: cli.gumbel_c_visit,
            c_scale: cli.gumbel_c_scale,
            q_shrink: 8.0,
        },
    }
}

#[inline]
fn gumbel_sigma_q(q: f64, max_visits: u64, c_visit: f64, c_scale: f64) -> f64 {
    let q_01 = 0.5 * (q + 1.0);
    (c_visit + max_visits as f64) * c_scale * q_01
}

/// Exact Danihelka et al. (ICLR 2022) Gumbel AlphaZero policy improvement target:
///   v_mix = (v_theta + (N_tot / Pi_vis) * sum_{b: N(b)>0} pi(b) * Q(b)) / (1 + N_tot)
///   CompletedQ(a) = Q(a) if N(a) > 0 else v_mix
///   pi_imp(a) = softmax(logit_theta(a) + sigma(CompletedQ(a)))
///
/// Returns `(pi_imp, action_q, v_mix, best_q)` where `action_q[a] = CompletedQ(a)`
/// for legal actions `0..n` and `0.0` for padded indices `n..MAX_ACTIONS`.
///
/// Notice: NO Gumbel noise `g(a)` is included in `pi_imp` (noise is used only for
/// Sequential Halving exploration and selecting the executed action in the env).
fn compute_gumbel_improved_policy(
    actions: &[Action],
    logits_theta: &[f64],
    v_theta: f64,
    root_stats: &[sts_sim::ismcts::RootStat],
    c_visit: f64,
    c_scale: f64,
    is_lethal_shortcircuit: bool,
) -> ([f32; MAX_ACTIONS], [f32; MAX_ACTIONS], f32, f32) {
    let n = actions.len().min(MAX_ACTIONS);
    let mut pi_imp = [0.0f32; MAX_ACTIONS];
    let mut action_q = [0.0f32; MAX_ACTIONS];
    if n == 0 {
        return (pi_imp, action_q, v_theta as f32, v_theta as f32);
    }

    // Numerically stable prior probabilities pi_theta = softmax(logits_theta[0..n])
    let mut max_l = f64::NEG_INFINITY;
    for &lf in logits_theta.iter().take(n) {
        if lf > max_l {
            max_l = lf;
        }
    }
    let mut pi_theta = vec![0.0f64; n];
    let mut z_sum = 0.0f64;
    for i in 0..n {
        let e = (logits_theta[i] - max_l).clamp(-50.0, 0.0).exp();
        pi_theta[i] = e;
        z_sum += e;
    }
    if z_sum > 0.0 {
        for p in &mut pi_theta {
            *p /= z_sum;
        }
    } else {
        let u = 1.0 / n as f64;
        pi_theta.fill(u);
    }

    if is_lethal_shortcircuit && !root_stats.is_empty() {
        let v_lethal = root_stats[0].mean.clamp(-1.0, 1.0);
        let v_non_lethal = v_theta.clamp(-1.0, 1.0).min(v_lethal);
        let mut mask = vec![false; n];
        let mut w_sum = 0.0f64;
        for st in root_stats {
            if let Some(pos) = actions.iter().take(n).position(|a| *a == st.action) {
                mask[pos] = true;
                w_sum += pi_theta[pos];
            }
        }
        let n_lethal = mask.iter().filter(|&&m| m).count();
        if n_lethal > 0 {
            if w_sum > 1e-12 {
                for i in 0..n {
                    if mask[i] {
                        pi_imp[i] = (pi_theta[i] / w_sum) as f32;
                    }
                }
            } else {
                let u = (1.0 / n_lethal as f64) as f32;
                for i in 0..n {
                    if mask[i] {
                        pi_imp[i] = u;
                    }
                }
            }
            for i in 0..n {
                action_q[i] = if mask[i] {
                    v_lethal as f32
                } else {
                    v_non_lethal as f32
                };
            }
            return (pi_imp, action_q, v_lethal as f32, v_lethal as f32);
        }
    }

    let mut visits = vec![0u64; n];
    let mut q_mean = vec![0.0f64; n];
    let mut total_v = 0u64;
    let mut max_v = 0u64;
    for st in root_stats {
        if st.visits == 0 {
            continue;
        }
        if let Some(pos) = actions.iter().take(n).position(|a| *a == st.action) {
            visits[pos] = st.visits;
            q_mean[pos] = st.mean.clamp(-1.0, 1.0);
            total_v = total_v.saturating_add(st.visits);
            if st.visits > max_v {
                max_v = st.visits;
            }
        }
    }

    if total_v == 0 {
        let vf = v_theta.clamp(-1.0, 1.0) as f32;
        for i in 0..n {
            pi_imp[i] = pi_theta[i] as f32;
            action_q[i] = vf;
        }
        return (pi_imp, action_q, vf, vf);
    }

    let mut pi_vis = 0.0f64;
    let mut pi_q_sum = 0.0f64;
    let mut visit_q_sum = 0.0f64;
    for i in 0..n {
        if visits[i] > 0 {
            pi_vis += pi_theta[i];
            pi_q_sum += pi_theta[i] * q_mean[i];
            visit_q_sum += (visits[i] as f64) * q_mean[i];
        }
    }
    let n_tot = total_v as f64;
    let mean_vis_q = if pi_vis > 1e-8 {
        pi_q_sum / pi_vis
    } else {
        visit_q_sum / n_tot
    };
    let v_mix = ((v_theta.clamp(-1.0, 1.0) + n_tot * mean_vis_q) / (1.0 + n_tot)).clamp(-1.0, 1.0);

    let mut imp_logits = vec![0.0f64; n];
    let mut max_il = f64::NEG_INFINITY;
    for i in 0..n {
        let cq = if visits[i] > 0 { q_mean[i] } else { v_mix };
        action_q[i] = cq as f32;
        let il = logits_theta[i] + gumbel_sigma_q(cq, max_v, c_visit, c_scale);
        imp_logits[i] = il;
        if il > max_il {
            max_il = il;
        }
    }
    let mut imp_sum = 0.0f64;
    for il in imp_logits.iter_mut().take(n) {
        let e = (*il - max_il).clamp(-60.0, 0.0).exp();
        *il = e;
        imp_sum += e;
    }
    if imp_sum > 0.0 {
        for i in 0..n {
            pi_imp[i] = (imp_logits[i] / imp_sum) as f32;
        }
    } else {
        for i in 0..n {
            pi_imp[i] = pi_theta[i] as f32;
        }
    }
    let best_q = root_stats
        .first()
        .map_or(v_mix, |s| s.mean.clamp(-1.0, 1.0)) as f32;
    (pi_imp, action_q, v_mix as f32, best_q)
}

/// Construct hidden-info `IsmctsParams` for `collect-gumbel-az`, enforcing both:
/// 1. Anti-strategy-fusion guardrail (`Information::Hidden`), and
/// 2. Action-dedup parity guardrail (`dedup_actions == false` while `av` is raw `legal_actions_checked`).
fn build_gumbel_az_ismcts_params(
    cli: &CliArgs,
    ep_key: u64,
    steps: u64,
    hb: PotionHoldback,
    hp_w: f64,
) -> IsmctsParams {
    let mut params = IsmctsParams::new(
        Information::Hidden,
        cli.iters,
        cli.seed ^ ep_key.wrapping_mul(10007) ^ steps.wrapping_mul(31),
    );
    params.dedup_actions = false;
    params.holdback = hb;
    params.root_mode = build_root_mode(cli);
    params.root_crn = cli.root_crn;
    params.hp_reward_weight = hp_w;
    params.detect_lethal = cli.detect_lethal;
    params.prune_dominated_order = cli.prune_dominated_order;
    if let Some(lw_fin) = cli.leaf_weight_final {
        params.leaf_value_anneal = Some(LeafValueAnneal {
            start_iter: cli.leaf_anneal_start,
            end_iter: cli.leaf_anneal_end,
            end_weight: lw_fin,
        });
    }
    assert_eq!(
        params.information,
        Information::Hidden,
        "anti-strategy-fusion guardrail: collect-gumbel-az must run Information::Hidden"
    );
    assert!(
        !params.dedup_actions,
        "action-dedup parity guardrail: dedup_actions must remain false while av is raw legal_actions_checked"
    );
    params
}

/// Generate `AZ03` Gumbel AlphaZero self-play or Human `.mcr` shards (#4547):
/// strictly hidden-info ISMCTS (`Information::Hidden`, anti-strategy-fusion guardrail),
/// `RootSearchMode::SequentialHalving(gumbel_scale=1.0)` + Root CRN, exact Danihelka
/// `pi_imp`, per-action `CompletedQ(a)` (`action_q`), `v_mix`, terminal combat reward `z`,
/// AND training-only `PrivilegedFeatures`.
fn cmd_collect_gumbel_az(cli: &CliArgs) {
    let out_path = cli.out.as_deref().expect("--out required");
    let t0 = Instant::now();
    let fights = load_manifest_fights(&cli.manifest, cli.max_fights);
    assert!(!fights.is_empty(), "no admitted fights loaded");
    let writer = Arc::new(Mutex::new(BufWriter::new(
        File::create(out_path).expect("create AZ03 out"),
    )));
    // (records, wins, eps, tier_recs[3], dread_recs, v_mix_sum, reward_sum)
    let stats = Arc::new(Mutex::new((
        0usize,
        0usize,
        0usize,
        [0usize; 3],
        0usize,
        0.0f64,
        0.0f64,
    )));

    if cli.az_mode == "human-mcr" {
        let next_i = Mutex::new(0usize);
        let workers = cli.workers.clamp(1, 6).min(fights.len().max(1));
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let fights_ref = &fights;
                let next_ref = &next_i;
                let w_ref = Arc::clone(&writer);
                let st_ref = Arc::clone(&stats);
                scope.spawn(move || {
                    let mut legal_buf = LegalActionBuffer::new();
                    let mut events = Vec::new();
                    loop {
                        let fi = {
                            let mut g = next_ref.lock().unwrap();
                            if *g >= fights_ref.len() {
                                break;
                            }
                            let c = *g;
                            *g += 1;
                            c
                        };
                        let fight = &fights_ref[fi];
                        let Some(ref mcr_p) = fight.spec.mcr else {
                            continue;
                        };
                        let Ok(bytes) = fs::read(mcr_p) else {
                            continue;
                        };
                        let Ok(replay) = mcr::decode(&bytes) else {
                            continue;
                        };
                        let Ok(rec) = recorded::recorded_line(&fight.doc, &replay) else {
                            continue;
                        };
                        let mut parsed = Vec::with_capacity(rec.actions.len());
                        let mut used_pot = false;
                        let mut ok = true;
                        for av1 in &rec.actions {
                            let Ok(a) = Action::try_from(av1.clone()) else {
                                ok = false;
                                break;
                            };
                            if matches!(a, Action::UsePotion { .. }) {
                                used_pot = true;
                            }
                            parsed.push(a);
                        }
                        if !ok {
                            continue;
                        }
                        let hb = if !used_pot && fi % 2 == 1 {
                            PotionHoldback::no_potions()
                        } else {
                            PotionHoldback::unlimited()
                        };
                        let mut state = fight.root.clone();
                        let mut know = DrawKnowledge::none();
                        let mut revives = 0u32;
                        let mut potions_used = 0u32;
                        let max_revives = fight.root_fairies + u32::from(fight.root_lt_avail);
                        let mut traj: Vec<(
                            EntityObs,
                            PrivilegedFeatures,
                            [f32; MAX_ACTIONS],
                            u16,
                        )> = Vec::new();
                        for (step_i, act) in parsed.iter().enumerate() {
                            let Ok(acts) = engine::legal_actions_checked(
                                &state,
                                &fight.catalog,
                                &mut legal_buf,
                            ) else {
                                ok = false;
                                break;
                            };
                            let av: Vec<Action> = acts
                                .iter()
                                .copied()
                                .filter(|a| hb.allows(a, 0))
                                .take(MAX_ACTIONS)
                                .collect();
                            if av.len() > 1
                                && let Some(pos) = av.iter().position(|a| a == act)
                            {
                                let obs = encode_entity_observation_with_valuation(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &fight.summaries,
                                    &av,
                                    fight.init_enemy_hp,
                                    hb,
                                    0,
                                    &fight.valuation,
                                );
                                let pf = extract_privileged_features(
                                    &state,
                                    fight,
                                    step_i.min(u16::MAX as usize) as u16,
                                    potions_used,
                                    revives,
                                );
                                let mut tp = [0.0f32; MAX_ACTIONS];
                                tp[pos] = 1.0;
                                traj.push((obs, pf, tp, av.len() as u16));
                            }
                            if matches!(act, Action::UsePotion { .. }) {
                                potions_used += 1;
                            }
                            let Ok(next) =
                                engine::apply_action_into(&state, &fight.catalog, act, &mut events)
                            else {
                                ok = false;
                                break;
                            };
                            revives = revives.saturating_add(count_revives_in_step(
                                &events,
                                &next,
                                max_revives.saturating_sub(revives),
                            ));
                            let Ok(nk) =
                                hidden::observe_step(&fight.catalog, &state, &know, &next, &events)
                            else {
                                ok = false;
                                break;
                            };
                            state = next;
                            know = nk;
                        }
                        if ok && !traj.is_empty() {
                            let (_, ism_r, won_f, hp_f) = compute_rewards(
                                &state,
                                fight,
                                revives,
                                if used_pot { fight.root_occ_mask } else { 0 },
                                0,
                                cli,
                            );
                            let mut w = w_ref.lock().unwrap();
                            for (obs, pf, tp, n_act) in traj.iter() {
                                let az = AzRecordV3 {
                                    magic: AZ03_MAGIC,
                                    n_act: *n_act,
                                    room_tier: fight.room_tier,
                                    dread: u8::from(fight.dread),
                                    source_kind: 1,
                                    has_priv: 1,
                                    has_action_q: 0,
                                    _pad0: 0,
                                    v_mix: ism_r,
                                    search_q: ism_r,
                                    ismcts_reward: ism_r,
                                    won: won_f,
                                    hp_frac: hp_f,
                                    root_v_theta: ism_r,
                                    target_probs: *tp,
                                    obs: obs.clone(),
                                    priv_dense: pf.priv_dense,
                                    priv_top10_cards: pf.priv_top10_cards,
                                    _pad_priv: [0; 2],
                                    priv_top10_feats: pf.priv_top10_feats,
                                    priv_mon_ai: pf.priv_mon_ai,
                                    action_q: [0.0f32; MAX_ACTIONS],
                                };
                                let raw = unsafe {
                                    std::slice::from_raw_parts(
                                        (&az as *const AzRecordV3).cast::<u8>(),
                                        std::mem::size_of::<AzRecordV3>(),
                                    )
                                };
                                w.write_all(raw).expect("write az03");
                            }
                            if cli.emit_turn0_aux {
                                let t0_obs = encode_turn0_predraw_observation(
                                    &fight.root,
                                    &fight.catalog,
                                    &fight.summaries,
                                    fight.init_enemy_hp,
                                    hb,
                                    &fight.valuation,
                                );
                                let t0_pf =
                                    extract_privileged_features(&fight.root, fight, 0, 0, 0);
                                let az_t0 = AzRecordV3 {
                                    magic: AZ03_MAGIC,
                                    n_act: 0,
                                    room_tier: fight.room_tier,
                                    dread: u8::from(fight.dread),
                                    source_kind: AZ_SOURCE_TURN0,
                                    has_priv: 1,
                                    has_action_q: 0,
                                    _pad0: 0,
                                    v_mix: ism_r,
                                    search_q: ism_r,
                                    ismcts_reward: ism_r,
                                    won: won_f,
                                    hp_frac: hp_f,
                                    root_v_theta: ism_r,
                                    target_probs: [0.0f32; MAX_ACTIONS],
                                    obs: t0_obs,
                                    priv_dense: t0_pf.priv_dense,
                                    priv_top10_cards: t0_pf.priv_top10_cards,
                                    _pad_priv: [0; 2],
                                    priv_top10_feats: t0_pf.priv_top10_feats,
                                    priv_mon_ai: t0_pf.priv_mon_ai,
                                    action_q: [0.0f32; MAX_ACTIONS],
                                };
                                let raw_t0 = unsafe {
                                    std::slice::from_raw_parts(
                                        (&az_t0 as *const AzRecordV3).cast::<u8>(),
                                        std::mem::size_of::<AzRecordV3>(),
                                    )
                                };
                                w.write_all(raw_t0).expect("write az03 turn0");
                            }
                            let mut st = st_ref.lock().unwrap();
                            st.0 += traj.len();
                            st.1 += usize::from(won_f > 0.5);
                            st.2 += 1;
                            st.3[usize::from(fight.room_tier.min(2))] += traj.len();
                            if fight.dread {
                                st.4 += traj.len();
                            }
                            st.5 += f64::from(ism_r) * traj.len() as f64;
                            st.6 += f64::from(ism_r) * traj.len() as f64;
                        }
                    }
                });
            }
        });
    } else {
        if cli.gpu_eval_ipc.is_some() {
            assert!(
                cli.root_only_v7.is_none(),
                "--gpu-eval-ipc runs Full-Tree ETW2 mode and cannot be combined with --root-only-v7"
            );
        }
        let rollout_w = cli.rollout_weights.as_deref().map(|p| {
            let txt = fs::read_to_string(p).expect("read rollout weights");
            Arc::new(serde_json::from_str::<NeuralWeights>(&txt).expect("parse NeuralWeights"))
        });
        let cfg = EntityPolicyConfig {
            puct_c: cli.puct_c,
            prior_temp: cli.prior_temp,
            fpu_reduction: cli.fpu,
            leaf_value_weight: cli.leaf_weight,
            rollout_temp: cli.rollout_temp,
            value_scale: 1.0,
        };
        let (et_weights, et_pol) = if cli.gpu_eval_ipc.is_none() {
            let w = load_et_weights(cli);
            let p = Arc::new(EntityTransformerPolicy::new(
                Arc::clone(&w),
                cfg.clone(),
                rollout_w.clone(),
            ));
            (Some(w), Some(p))
        } else {
            (None, None)
        };
        let v7_inner = cli.root_only_v7.as_deref().map(|p| {
            let txt = fs::read_to_string(p).expect("read v7 inner weights");
            let nw: NeuralWeights = serde_json::from_str(&txt).expect("parse v7 NeuralWeights");
            let ncfg = NeuralConfig {
                puct_c: cli.puct_c,
                prior_temp: 1.0,
                fpu_reduction: cli.fpu,
                leaf_value_weight: cli.leaf_weight,
                rollout_kind: if nw.rollout_head.is_some() {
                    NeuralRolloutKind::FastLearned
                } else {
                    NeuralRolloutKind::Heuristic
                },
                rollout_temp: cli.rollout_temp,
            };
            Arc::new(NeuralPolicy::new(nw, ncfg).expect("v7 neural policy"))
        });

        let batch_cfg = BatchSearchConfig {
            leaf_batch_size: cli
                .leaf_batch_size
                .unwrap_or(if cli.gpu_eval_ipc.is_some() { 16 } else { 1 })
                .max(1),
            virtual_loss: cli.virtual_loss.max(0.0),
        };

        let cdf = build_sampling_cdf(&fights, cli);
        let n_jobs = cli.sample_roots.unwrap_or(fights.len());
        let mut job_rng = PolicyRng(cli.seed);
        let jobs: Vec<(usize, u64)> = (0..n_jobs)
            .map(|ji| (sample_weighted_fight(&cdf, &mut job_rng), ji as u64))
            .collect();
        let next_job = Mutex::new(0usize);
        let max_workers = if cli.gpu_eval_ipc.is_some() { 64 } else { 6 };
        let workers = cli.workers.clamp(1, max_workers).min(jobs.len().max(1));

        std::thread::scope(|scope| {
            for _ in 0..workers {
                let fights_ref = &fights;
                let jobs_ref = &jobs;
                let next_ref = &next_job;
                let w_ref = Arc::clone(&writer);
                let st_ref = Arc::clone(&stats);
                let et_w_ref = et_weights.clone();
                let et_ref = et_pol.clone();
                let v7_ref = v7_inner.clone();
                let cfg_w = cfg.clone();
                let rollout_w_ref = rollout_w.clone();
                let gpu_ipc_ref = cli.gpu_eval_ipc.as_deref();
                scope.spawn(move || {
                    let mut legal_buf = LegalActionBuffer::new();
                    let mut events = Vec::new();
                    let gpu_pol =
                        gpu_ipc_ref.map(|p| GpuIpcEntityPolicy::new(p, cfg_w, rollout_w_ref));
                    let hybrid = v7_ref.map(|v7| {
                        RootHybridPolicy::new(
                            Arc::clone(et_ref.as_ref().expect("CPU et_pol for hybrid")),
                            v7,
                            cli.hybrid_et_evals.max(1),
                        )
                    });
                    loop {
                        let ji = {
                            let mut g = next_ref.lock().unwrap();
                            if *g >= jobs_ref.len() {
                                break;
                            }
                            let c = *g;
                            *g += 1;
                            c
                        };
                        let (fi, ep_key) = jobs_ref[ji];
                        let fight = &fights_ref[fi];
                        let mut rng = PolicyRng(
                            cli.seed ^ ep_key.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x517c_c1b7,
                        );
                        let mut state =
                            hidden::sample_world(&fight.root, &DrawKnowledge::none(), &mut rng);
                        if cli.augment_roots && state.max_hp > 10 && rng.unit() < 0.25 {
                            let d = ((rng.unit() * 0.24 - 0.12) * f64::from(state.max_hp)).round()
                                as i32;
                            state.hp =
                                (state.hp + d).clamp((state.max_hp / 5).max(5), state.max_hp);
                        }
                        let mut know = DrawKnowledge::none();
                        let turn0_entry = state.clone();
                        let max_drinks = episode_max_drinks(&cli.holdback, ep_key);
                        let mut potions_used = 0u32;
                        let mut drunk_root_mask = 0u64;
                        let mut revives_used = 0u32;
                        let max_revives = fight.root_fairies + u32::from(fight.root_lt_avail);
                        let mut steps = 0u64;
                        let mut ok = true;
                        let mut stall = StallGuard::new(&state);
                        struct GumbelTrajStep {
                            obs: EntityObs,
                            pf: PrivilegedFeatures,
                            pi_imp: [f32; MAX_ACTIONS],
                            action_q: [f32; MAX_ACTIONS],
                            n_act: u16,
                            v_mix: f32,
                            best_q: f32,
                            v_theta: f32,
                        }
                        let mut traj: Vec<GumbelTrajStep> = Vec::new();

                        while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 250
                        {
                            let sv = stall.check(&state);
                            if sv == StallVerdict::AbortLoss {
                                break;
                            }
                            let hb = remaining_holdback(max_drinks, potions_used);
                            let av: Vec<Action> = match engine::legal_actions_checked(
                                &state,
                                &fight.catalog,
                                &mut legal_buf,
                            ) {
                                Ok(acts) => acts
                                    .iter()
                                    .copied()
                                    .filter(|a| hb.allows(a, 0))
                                    .take(MAX_ACTIONS)
                                    .collect(),
                                Err(_) => {
                                    ok = false;
                                    break;
                                }
                            };
                            if av.is_empty() {
                                break;
                            }
                            let chosen = if sv == StallVerdict::ForceEndTurn
                                && av.contains(&Action::EndTurn)
                            {
                                Action::EndTurn
                            } else if av.len() == 1 {
                                av[0]
                            } else {
                                let obs = encode_entity_observation_with_valuation(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &fight.summaries,
                                    &av,
                                    fight.init_enemy_hp,
                                    hb,
                                    0,
                                    &fight.valuation,
                                );
                                let (v_theta, wp_theta, logits_theta) = if let Some(ref gpol) =
                                    gpu_pol
                                {
                                    let leaf = gpol.forward_single(&obs);
                                    (leaf.value, leaf.win_prob, leaf.logits)
                                } else {
                                    let (v, wp, _, l) =
                                        et_w_ref.as_ref().expect("CPU et_weights").forward(&obs);
                                    (v, wp, l)
                                };
                                let step_hp_w =
                                    room_hp_weight_for_fight(fight, cli, 0.5, Some(wp_theta));
                                let mut params = build_gumbel_az_ismcts_params(
                                    cli, ep_key, steps, hb, step_hp_w,
                                );
                                if cli.hp_value_rewards {
                                    params.potion_hp_costs =
                                        compute_root_potion_slot_costs(&state, &fight.valuation);
                                }
                                let budget = SearchBudget::flat_millis(cli.max_millis);
                                let res = if let Some(ref gpol) = gpu_pol {
                                    ismcts::search_with_batched_policy(
                                        &state,
                                        &know,
                                        &fight.catalog,
                                        &params,
                                        gpol,
                                        budget,
                                        batch_cfg,
                                    )
                                } else if let Some(ref hpol) = hybrid {
                                    hpol.reset_decision();
                                    ismcts::search_with_policy_budget(
                                        &state,
                                        &know,
                                        &fight.catalog,
                                        &params,
                                        hpol,
                                        budget,
                                    )
                                } else if batch_cfg.leaf_batch_size > 1 {
                                    ismcts::search_with_batched_policy(
                                        &state,
                                        &know,
                                        &fight.catalog,
                                        &params,
                                        et_ref.as_ref().expect("CPU et_pol").as_ref(),
                                        budget,
                                        batch_cfg,
                                    )
                                } else {
                                    ismcts::search_with_policy_budget(
                                        &state,
                                        &know,
                                        &fight.catalog,
                                        &params,
                                        et_ref.as_ref().expect("CPU et_pol").as_ref(),
                                        budget,
                                    )
                                };
                                let Ok(sr) = res else {
                                    ok = false;
                                    break;
                                };
                                let total_v: u64 = sr.root.iter().map(|s| s.visits).sum();
                                if total_v == 0 || sr.recommended.is_none() {
                                    ok = false;
                                    break;
                                }
                                let is_lethal = cli.detect_lethal
                                    && cli.iters > 1
                                    && sr.iterations == 1
                                    && sr.nodes == 1;
                                let inv_pt = 1.0 / cli.prior_temp.max(1e-4);
                                let scaled_logits: Vec<f64> =
                                    logits_theta.iter().map(|&l| l * inv_pt).collect();
                                let (pi_imp, action_q, v_mix, best_q) =
                                    compute_gumbel_improved_policy(
                                        &av,
                                        &scaled_logits,
                                        v_theta,
                                        &sr.root,
                                        cli.gumbel_c_visit,
                                        cli.gumbel_c_scale,
                                        is_lethal,
                                    );
                                let pf = extract_privileged_features(
                                    &state,
                                    fight,
                                    steps.min(u16::MAX as u64) as u16,
                                    potions_used,
                                    revives_used,
                                );
                                traj.push(GumbelTrajStep {
                                    obs,
                                    pf,
                                    pi_imp,
                                    action_q,
                                    n_act: av.len() as u16,
                                    v_mix,
                                    best_q,
                                    v_theta: v_theta as f32,
                                });
                                // Execute Gumbel-noised SequentialHalving action on opening turns
                                // (<= gumbel_exec_turns) for trajectory diversity, and the un-noised
                                // Danihelka improved argmax(pi_imp) on later turns so terminal z stays
                                // clean and free of late-fight Gumbel tail blunders.
                                if state.turn <= cli.gumbel_exec_turns as i16 {
                                    sr.recommended.unwrap()
                                } else {
                                    let best_idx = pi_imp[..av.len()]
                                        .iter()
                                        .enumerate()
                                        .max_by(|(_, a), (_, b)| a.total_cmp(b))
                                        .map_or(0, |(idx, _)| idx);
                                    av[best_idx]
                                }
                            };
                            if let Action::UsePotion { slot: ps, .. } = chosen {
                                potions_used += 1;
                                if ps < 64 && (fight.root_occ_mask & (1u64 << ps)) != 0 {
                                    drunk_root_mask |= 1u64 << ps;
                                }
                            }
                            let Ok(next) = engine::apply_action_into(
                                &state,
                                &fight.catalog,
                                &chosen,
                                &mut events,
                            ) else {
                                ok = false;
                                break;
                            };
                            revives_used = revives_used.saturating_add(count_revives_in_step(
                                &events,
                                &next,
                                max_revives.saturating_sub(revives_used),
                            ));
                            let Ok(nk) =
                                hidden::observe_step(&fight.catalog, &state, &know, &next, &events)
                            else {
                                ok = false;
                                break;
                            };
                            state = next;
                            know = nk;
                            steps += 1;
                        }
                        if ok && !traj.is_empty() {
                            let (_, ism_r, won_f, hp_f) = compute_rewards(
                                &state,
                                fight,
                                revives_used,
                                drunk_root_mask,
                                0,
                                cli,
                            );
                            let mut w = w_ref.lock().unwrap();
                            let mut vmix_ep = 0.0f64;
                            for step in &traj {
                                vmix_ep += f64::from(step.v_mix);
                                let az = AzRecordV3 {
                                    magic: AZ03_MAGIC,
                                    n_act: step.n_act,
                                    room_tier: fight.room_tier,
                                    dread: u8::from(fight.dread),
                                    source_kind: 0,
                                    has_priv: 1,
                                    has_action_q: 1,
                                    _pad0: 0,
                                    v_mix: step.v_mix,
                                    search_q: step.best_q,
                                    ismcts_reward: ism_r,
                                    won: won_f,
                                    hp_frac: hp_f,
                                    root_v_theta: step.v_theta,
                                    target_probs: step.pi_imp,
                                    obs: step.obs.clone(),
                                    priv_dense: step.pf.priv_dense,
                                    priv_top10_cards: step.pf.priv_top10_cards,
                                    _pad_priv: [0; 2],
                                    priv_top10_feats: step.pf.priv_top10_feats,
                                    priv_mon_ai: step.pf.priv_mon_ai,
                                    action_q: step.action_q,
                                };
                                let raw = unsafe {
                                    std::slice::from_raw_parts(
                                        (&az as *const AzRecordV3).cast::<u8>(),
                                        std::mem::size_of::<AzRecordV3>(),
                                    )
                                };
                                w.write_all(raw).expect("write az03");
                            }
                            if cli.emit_turn0_aux {
                                let t0_obs = encode_turn0_predraw_observation(
                                    &turn0_entry,
                                    &fight.catalog,
                                    &fight.summaries,
                                    fight.init_enemy_hp,
                                    remaining_holdback(max_drinks, 0),
                                    &fight.valuation,
                                );
                                let t0_pf =
                                    extract_privileged_features(&turn0_entry, fight, 0, 0, 0);
                                let t0_v = if let Some(ref gpol) = gpu_pol {
                                    gpol.forward_single(&t0_obs).value
                                } else {
                                    et_w_ref
                                        .as_ref()
                                        .expect("CPU et_weights")
                                        .forward(&t0_obs)
                                        .0
                                };
                                let az_t0 = AzRecordV3 {
                                    magic: AZ03_MAGIC,
                                    n_act: 0,
                                    room_tier: fight.room_tier,
                                    dread: u8::from(fight.dread),
                                    source_kind: AZ_SOURCE_TURN0,
                                    has_priv: 1,
                                    has_action_q: 0,
                                    _pad0: 0,
                                    v_mix: ism_r,
                                    search_q: ism_r,
                                    ismcts_reward: ism_r,
                                    won: won_f,
                                    hp_frac: hp_f,
                                    root_v_theta: t0_v as f32,
                                    target_probs: [0.0f32; MAX_ACTIONS],
                                    obs: t0_obs,
                                    priv_dense: t0_pf.priv_dense,
                                    priv_top10_cards: t0_pf.priv_top10_cards,
                                    _pad_priv: [0; 2],
                                    priv_top10_feats: t0_pf.priv_top10_feats,
                                    priv_mon_ai: t0_pf.priv_mon_ai,
                                    action_q: [0.0f32; MAX_ACTIONS],
                                };
                                let raw_t0 = unsafe {
                                    std::slice::from_raw_parts(
                                        (&az_t0 as *const AzRecordV3).cast::<u8>(),
                                        std::mem::size_of::<AzRecordV3>(),
                                    )
                                };
                                w.write_all(raw_t0).expect("write az03 turn0");
                            }
                            let mut st = st_ref.lock().unwrap();
                            st.0 += traj.len();
                            st.1 += usize::from(won_f > 0.5);
                            st.2 += 1;
                            st.3[usize::from(fight.room_tier.min(2))] += traj.len();
                            if fight.dread {
                                st.4 += traj.len();
                            }
                            st.5 += vmix_ep;
                            st.6 += f64::from(ism_r) * traj.len() as f64;
                        }
                    }
                });
            }
        });
    }

    writer.lock().unwrap().flush().unwrap();
    let st = *stats.lock().unwrap();
    let secs = t0.elapsed().as_secs_f64();
    let n_rec = st.0.max(1) as f64;
    println!(
        "{}",
        json!({
            "out": out_path,
            "format": "AZ03",
            "az_mode": cli.az_mode,
            "root_mode": cli.root_mode,
            "root_crn": cli.root_crn,
            "iters": cli.iters,
            "leaf_weight": cli.leaf_weight,
            "root_only_hybrid": cli.root_only_v7.is_some(),
            "gpu_eval_ipc": cli.gpu_eval_ipc.is_some(),
            "leaf_batch_size": cli.leaf_batch_size.unwrap_or(if cli.gpu_eval_ipc.is_some() { 16 } else { 1 }),
            "virtual_loss": cli.virtual_loss,
            "gumbel_scale": cli.gumbel_scale,
            "records": st.0,
            "episodes": st.2,
            "wins": st.1,
            "win_rate": st.1 as f64 / st.2.max(1) as f64,
            "tier_records": { "hallway": st.3[0], "elite": st.3[1], "boss": st.3[2] },
            "dread_records": st.4,
            "mean_v_mix": st.5 / n_rec,
            "mean_z": st.6 / n_rec,
            "records_per_sec": st.0 as f64 / secs.max(1e-6),
            "seconds": secs,
        })
    );
}

fn effective_decision_max_millis(
    base_max_millis: Option<u64>,
    fight_budget_secs: Option<f64>,
    elapsed_secs: f64,
) -> Option<u64> {
    let Some(budget_secs) = fight_budget_secs.filter(|b| b.is_finite() && *b > 0.0) else {
        return base_max_millis;
    };
    if elapsed_secs < budget_secs * 0.55 {
        return base_max_millis;
    }
    let remaining_ms = ((budget_secs - elapsed_secs).max(0.0) * 1000.0).floor() as u64;
    let tapered_ms = (remaining_ms / 24).max(100);
    Some(match base_max_millis {
        Some(base) => base.min(tapered_ms),
        None => tapered_ms,
    })
}

fn cmd_solve_fight(cli: &CliArgs) {
    let t0 = Instant::now();
    if cli.gpu_eval_ipc.is_some() {
        assert!(
            cli.root_only_v7.is_none(),
            "--gpu-eval-ipc runs Full-Tree ETW2 mode and cannot be combined with --root-only-v7"
        );
    }
    let mut specs: Vec<FightSpec> =
        serde_json::from_str(&fs::read_to_string(&cli.manifest).expect("read manifest"))
            .expect("json");
    if let Some(m) = cli.max_fights {
        specs.truncate(m);
    }
    let mut fights: Vec<Arc<LoadedFight>> = Vec::new();
    let mut refusals: Vec<serde_json::Value> = Vec::new();
    for s in &specs {
        match load_fight(s) {
            Ok(loaded) => fights.push(Arc::new(loaded)),
            Err(detail) => refusals.push(serde_json::json!({
                "id": s.id,
                "detail": detail,
            })),
        }
    }
    let batch_cfg = BatchSearchConfig {
        leaf_batch_size: cli
            .leaf_batch_size
            .unwrap_or(if cli.gpu_eval_ipc.is_some() { 16 } else { 1 })
            .max(1),
        virtual_loss: cli.virtual_loss.max(0.0),
    };
    if fights.is_empty() {
        let payload = serde_json::json!({
            "mode": if cli.gpu_eval_ipc.is_some() { "entity-gpu-batched-full-tree-ismcts" } else { "entity-cpu-full-tree-ismcts" },
            "iters": cli.iters,
            "leaf_batch_size": batch_cfg.leaf_batch_size,
            "holdback": cli.holdback,
            "wall_seconds": t0.elapsed().as_secs_f64(),
            "fights": [],
            "refusals": refusals,
        });
        let text = serde_json::to_string_pretty(&payload).expect("serialize solve-fight");
        if let Some(ref out_path) = cli.out {
            fs::write(out_path, &text).expect("write solve-fight json");
        } else {
            println!("{text}");
        }
        return;
    }
    let rollout_w = cli.rollout_weights.as_deref().map(|p| {
        let txt = fs::read_to_string(p).expect("read rollout weights");
        Arc::new(serde_json::from_str::<NeuralWeights>(&txt).expect("parse NeuralWeights"))
    });
    let cfg = EntityPolicyConfig {
        puct_c: cli.puct_c,
        prior_temp: cli.prior_temp,
        fpu_reduction: cli.fpu,
        leaf_value_weight: cli.leaf_weight,
        rollout_temp: cli.rollout_temp,
        value_scale: 1.0,
    };
    let hist_weights = cli.weights.as_deref().map(|_| load_et_weights(cli));
    let et_pol = if cli.gpu_eval_ipc.is_none() {
        let w = hist_weights
            .as_ref()
            .expect("--weights or --gpu-eval-ipc required for solve-fight");
        Some(Arc::new(EntityTransformerPolicy::new(
            Arc::clone(w),
            cfg.clone(),
            rollout_w.clone(),
        )))
    } else {
        None
    };
    let workers = cli.workers.max(1).min(fights.len().max(1));
    let next_idx = Mutex::new(0usize);
    let results: Mutex<Vec<(usize, serde_json::Value)>> = Mutex::new(Vec::new());

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let fights_ref = &fights;
            let next_ref = &next_idx;
            let res_ref = &results;
            let cfg_w = cfg.clone();
            let rollout_w_ref = rollout_w.clone();
            let hist_w_ref = hist_weights.clone();
            let et_ref = et_pol.clone();
            let gpu_ipc_ref = cli.gpu_eval_ipc.as_deref();
            scope.spawn(move || {
                let mut legal_buf = LegalActionBuffer::new();
                let mut events = Vec::new();
                let gpu_pol = gpu_ipc_ref.map(|p| GpuIpcEntityPolicy::new(p, cfg_w, rollout_w_ref));
                loop {
                    let fi = {
                        let mut g = next_ref.lock().unwrap();
                        if *g >= fights_ref.len() {
                            break;
                        }
                        let c = *g;
                        *g += 1;
                        c
                    };
                    let fight = &fights_ref[fi];
                    let fight_t0 = Instant::now();
                    // World 0 uses the exact fight root opening (`sample_world_for_index(..., 0)`).
                    let mut state = sample_world_for_index(&fight.root, 0);
                    let root_digest = HotBoundary::try_to_canonical(&state, &fight.catalog)
                        .ok()
                        .map(|c| c.differential_digest());
                    let start_hp = state.hp;
                    let max_hp = state.max_hp;
                    let mut know = DrawKnowledge::none();
                    let per_fight_hb = cli.holdback == "per-fight";
                    let max_drinks = if per_fight_hb {
                        fight.spec.max_potions
                    } else {
                        episode_max_drinks(&cli.holdback, 0)
                    };
                    let mut held_slots_mask = 0u64;
                    if per_fight_hb {
                        for &s in &fight.spec.held_slots {
                            if s < 64 {
                                held_slots_mask |= 1u64 << s;
                            }
                        }
                    }

                    let mut turn_evals: Vec<serde_json::Value> = Vec::new();
                    if let Some(ref hw) = hist_w_ref {
                        let t0_hb = remaining_holdback(max_drinks, 0);
                        let t0_obs = encode_turn0_predraw_observation(
                            &state,
                            &fight.catalog,
                            &fight.summaries,
                            fight.init_enemy_hp,
                            t0_hb,
                            &fight.valuation,
                        );
                        let (v_ismcts, win_prob, hp_frac, _, hp_hist) = hw.forward_with_hist(&t0_obs);
                        turn_evals.push(serde_json::json!({
                            "turn": 0,
                            "player_hp": state.hp,
                            "max_hp": state.max_hp,
                            "enemy_hp": sts_sim::search::lifecycle_enemy_hp(&state),
                            "win_prob": win_prob,
                            "v_ismcts": v_ismcts,
                            "hp_frac": hp_frac,
                            "hp_hist_probs": hp_hist,
                        }));
                    }

                    let mut potions_used = 0u32;
                    let mut revives_used = 0u32;
                    let max_revives = fight.root_fairies + u32::from(fight.root_lt_avail);
                    let mut steps = 0u64;
                    let mut ok = true;
                    let mut iters_sum = 0u64;
                    let mut decisions = 0u64;
                    let mut last_eval_turn: i16 = 0;
                    let mut stall = StallGuard::new(&state);
                    let hp_w = room_hp_weight_for_fight(fight, cli, 0.5, None);
                    let mut line: Vec<serde_json::Value> = Vec::new();
                    let mut wire_actions: Vec<ExactSolveActionV1> = Vec::new();

                    while !state.history.over && state.hp > 0 && state.turn <= 30 && steps < 400 {
                        let sv = stall.check(&state);
                        if sv == StallVerdict::AbortLoss {
                            break;
                        }
                        let mut hb = remaining_holdback(max_drinks, potions_used);
                        if held_slots_mask != 0 {
                            let occ = sts_sim::ismcts::occupied_belt_slots(&state);
                            hb.held_slots = held_slots_mask & occ;
                        }
                        let actions_vec: Vec<Action> = match engine::legal_actions_checked(
                            &state,
                            &fight.catalog,
                            &mut legal_buf,
                        ) {
                            Ok(acts) => acts.iter().copied().filter(|a| hb.allows(a, 0)).collect(),
                            Err(_) => {
                                ok = false;
                                break;
                            }
                        };
                        if actions_vec.is_empty() {
                            break;
                        }

                        if state.turn > last_eval_turn {
                            last_eval_turn = state.turn;
                            if let Some(ref hw) = hist_w_ref {
                                let obs = encode_entity_observation_with_valuation(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &fight.summaries,
                                    &actions_vec,
                                    fight.init_enemy_hp,
                                    hb,
                                    0,
                                    &fight.valuation,
                                );
                                let (v_ismcts, win_prob, hp_frac, _, hp_hist) =
                                    hw.forward_with_hist(&obs);
                                turn_evals.push(serde_json::json!({
                                    "turn": state.turn,
                                    "player_hp": state.hp,
                                    "max_hp": state.max_hp,
                                    "enemy_hp": sts_sim::search::lifecycle_enemy_hp(&state),
                                    "win_prob": win_prob,
                                    "v_ismcts": v_ismcts,
                                    "hp_frac": hp_frac,
                                    "hp_hist_probs": hp_hist,
                                }));
                            }
                        }

                        let mut step_iters = 0u64;
                        let mut top_actions: Vec<serde_json::Value> = Vec::new();
                        let chosen = if sv == StallVerdict::ForceEndTurn
                            && actions_vec.contains(&Action::EndTurn)
                        {
                            Action::EndTurn
                        } else if actions_vec.len() == 1 {
                            actions_vec[0]
                        } else {
                            let mut params = IsmctsParams::new(
                                Information::Hidden,
                                cli.iters,
                                cli.seed ^ (fi as u64).wrapping_mul(10007) ^ steps.wrapping_mul(31),
                            );
                            params.holdback = hb;
                            if cli.hp_value_rewards {
                                params.potion_hp_costs =
                                    compute_root_potion_slot_costs(&state, &fight.valuation);
                            }
                            params.root_mode = build_root_mode(cli);
                            params.root_crn = cli.root_crn;
                            params.hp_reward_weight = hp_w;
                            params.detect_lethal = cli.detect_lethal;
                            params.prune_dominated_order = cli.prune_dominated_order;
                            if let Some(lw_fin) = cli.leaf_weight_final {
                                params.leaf_value_anneal = Some(LeafValueAnneal {
                                    start_iter: cli.leaf_anneal_start,
                                    end_iter: cli.leaf_anneal_end,
                                    end_weight: lw_fin,
                                });
                            }
                            let budget = SearchBudget::flat_millis(effective_decision_max_millis(
                                cli.max_millis,
                                cli.fight_budget_secs,
                                fight_t0.elapsed().as_secs_f64(),
                            ));
                            let res = if let Some(ref gpol) = gpu_pol {
                                ismcts::search_with_batched_policy(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &params,
                                    gpol,
                                    budget,
                                    batch_cfg,
                                )
                            } else if batch_cfg.leaf_batch_size > 1 {
                                ismcts::search_with_batched_policy(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &params,
                                    et_ref.as_ref().expect("CPU et_pol").as_ref(),
                                    budget,
                                    batch_cfg,
                                )
                            } else {
                                ismcts::search_with_policy_budget(
                                    &state,
                                    &know,
                                    &fight.catalog,
                                    &params,
                                    et_ref.as_ref().expect("CPU et_pol").as_ref(),
                                    budget,
                                )
                            };
                            let Ok(sr) = res else {
                                ok = false;
                                break;
                            };
                            step_iters = sr.iterations;
                            iters_sum += sr.iterations;
                            decisions += 1;
                            for st in sr.root.iter().take(3) {
                                top_actions.push(serde_json::json!({
                                    "action": sts_sim::ismcts_review::describe_action(
                                        &state,
                                        &fight.catalog,
                                        st.action,
                                    ),
                                    "visits": st.visits,
                                    "win_rate": st.win_rate,
                                    "mean": st.mean,
                                    "mean_final_hp": st.mean_final_hp,
                                }));
                            }
                            sr.recommended.unwrap_or(actions_vec[0])
                        };

                        let desc =
                            sts_sim::ismcts_review::describe_action(&state, &fight.catalog, chosen);
                        let wire_action = ExactSolveActionV1::from(chosen);
                        wire_actions.push(wire_action.clone());
                        let is_potion = matches!(chosen, Action::UsePotion { .. });
                        line.push(serde_json::json!({
                            "turn": state.turn,
                            "step": steps,
                            "player_hp": state.hp,
                            "action": desc,
                            "wire": wire_action,
                            "is_potion": is_potion,
                            "iters": step_iters,
                            "top_actions": top_actions,
                        }));

                        if is_potion {
                            potions_used += 1;
                        }
                        let Ok(next) =
                            engine::apply_action_into(&state, &fight.catalog, &chosen, &mut events)
                        else {
                            ok = false;
                            break;
                        };
                        revives_used = revives_used.saturating_add(count_revives_in_step(
                            &events,
                            &next,
                            max_revives.saturating_sub(revives_used),
                        ));
                        let Ok(nk) =
                            hidden::observe_step(&fight.catalog, &state, &know, &next, &events)
                        else {
                            ok = false;
                            break;
                        };
                        state = next;
                        know = nk;
                        steps += 1;
                    }

                    let won = ok
                        && state.history.over
                        && state.hp > 0
                        && state.monsters.iter().all(|m| m.hp <= 0);
                    let final_hp = if won { state.hp.max(0) } else { 0 };
                    let final_digest = HotBoundary::try_to_canonical(&state, &fight.catalog)
                        .ok()
                        .map(|c| c.differential_digest());
                    let fight_secs = fight_t0.elapsed().as_secs_f64();
                    let entry = serde_json::json!({
                        "id": fight.spec.id,
                        "ok": ok,
                        "won": won,
                        "root_digest": root_digest,
                        "final_digest": final_digest,
                        "start_hp": start_hp,
                        "max_hp": max_hp,
                        "final_hp": final_hp,
                        "hp_loss": (start_hp - final_hp).max(0),
                        "turns": state.turn,
                        "potions_used": potions_used,
                        "revives_used": revives_used,
                        "decisions": decisions,
                        "iters_total": iters_sum,
                        "iters_per_sec": iters_sum as f64 / fight_secs.max(1e-6),
                        "ms_per_decision": if decisions > 0 { fight_secs * 1000.0 / decisions as f64 } else { 0.0 },
                        "wall_seconds": fight_secs,
                        "holdback": cli.holdback,
                        "actions": wire_actions,
                        "turn_evals": turn_evals,
                        "line": line,
                    });
                    res_ref.lock().unwrap().push((fi, entry));
                }
            });
        }
    });

    let mut ordered = results.into_inner().unwrap();
    ordered.sort_by_key(|(fi, _)| *fi);
    let fights_json: Vec<serde_json::Value> = ordered.into_iter().map(|(_, v)| v).collect();
    let payload = serde_json::json!({
        "mode": if cli.gpu_eval_ipc.is_some() { "entity-gpu-batched-full-tree-ismcts" } else { "entity-cpu-full-tree-ismcts" },
        "iters": cli.iters,
        "leaf_batch_size": batch_cfg.leaf_batch_size,
        "holdback": cli.holdback,
        "wall_seconds": t0.elapsed().as_secs_f64(),
        "fights": fights_json,
        "refusals": refusals,
    });
    let text = serde_json::to_string_pretty(&payload).expect("serialize solve-fight");
    if let Some(ref out_path) = cli.out {
        fs::write(out_path, &text).expect("write solve-fight json");
    } else {
        println!("{text}");
    }
}

fn main() {
    let cli = parse_args();
    match cli.subcmd.as_str() {
        "serve-vec" => cmd_serve_vec(&cli),
        "eval-fast" => cmd_eval_fast(&cli),
        "eval-ismcts" => cmd_eval_ismcts(&cli),
        "solve-fight" => cmd_solve_fight(&cli),
        "bench-infer" => cmd_bench_infer(&cli),
        "dump-parity" => cmd_dump_parity(&cli),
        "gen-az" => cmd_gen_az(&cli),
        "collect-gumbel-az" => cmd_collect_gumbel_az(&cli),
        other => {
            eprintln!("unknown subcommand: {other}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sts_sim::ismcts::RootStat;

    #[test]
    fn gumbel_improved_policy_matches_danihelka_formula() {
        let actions = [
            Action::EndTurn,
            Action::Play {
                uid: 1,
                target: None,
                selection: sts_sim::engine::SelectionRef::NONE,
            },
            Action::Play {
                uid: 2,
                target: None,
                selection: sts_sim::engine::SelectionRef::NONE,
            },
        ];
        // Prior logits: action 1 favored, action 0 neutral, action 2 unvisited
        let logits = [0.0f64, 1.0, -0.5];
        let v_theta = 0.20f64;
        // Suppose action 0 got high Q=0.8 (10 visits), action 1 got low Q=-0.4 (10 visits), action 2 unvisited
        let stats = [
            RootStat {
                action: actions[0],
                visits: 10,
                mean: 0.8,
                ci95: 0.0,
                win_rate: 1.0,
                mean_final_hp: 40.0,
            },
            RootStat {
                action: actions[1],
                visits: 10,
                mean: -0.4,
                ci95: 0.0,
                win_rate: 0.2,
                mean_final_hp: 5.0,
            },
        ];
        let (pi_imp, action_q, v_mix, best_q) =
            compute_gumbel_improved_policy(&actions, &logits, v_theta, &stats, 50.0, 0.25, false);
        // Sum to 1.0
        let sum: f32 = pi_imp[..3].iter().sum();
        assert!((sum - 1.0).abs() < 1e-5, "sum={sum}");
        // Action 0 (Q=0.8) must overtake Action 1 (Q=-0.4) despite lower prior!
        assert!(pi_imp[0] > pi_imp[1], "pi_imp={:?}", &pi_imp[..3]);
        // Unvisited Action 2 uses CompletedQ = v_mix (NOT pushed to 0!), so stays strictly positive
        assert!(pi_imp[2] > 0.0, "unvisited action collapsed: {}", pi_imp[2]);
        assert!(v_mix > -0.4 && v_mix < 0.8, "v_mix={v_mix}");
        assert!((best_q - 0.8).abs() < 1e-5);
        // AZ03 action_q records exact CompletedQ(a) for legal actions and 0.0 for padded slots
        assert!((action_q[0] - 0.8).abs() < 1e-5);
        assert!((action_q[1] - (-0.4)).abs() < 1e-5);
        assert!((action_q[2] - v_mix).abs() < 1e-5);
        assert!(action_q[3..].iter().all(|&q| q == 0.0));
    }

    #[test]
    fn gumbel_improved_policy_handles_lethal_shortcircuit() {
        let actions = [
            Action::EndTurn,
            Action::Play {
                uid: 1,
                target: None,
                selection: sts_sim::engine::SelectionRef::NONE,
            },
            Action::Play {
                uid: 2,
                target: None,
                selection: sts_sim::engine::SelectionRef::NONE,
            },
        ];
        let logits = [2.0f64, 0.0, 0.0];
        let stats = [RootStat {
            action: actions[1],
            visits: 2,
            mean: 0.95,
            ci95: 0.0,
            win_rate: 1.0,
            mean_final_hp: 72.0,
        }];
        let (pi_imp, action_q, v_mix, _) =
            compute_gumbel_improved_policy(&actions, &logits, 0.1, &stats, 50.0, 0.25, true);
        // Lethal short-circuit puts 100% probability on the proven lethal action!
        assert!((pi_imp[1] - 1.0).abs() < 1e-5, "pi_imp={:?}", &pi_imp[..3]);
        assert_eq!(pi_imp[0], 0.0);
        assert!((v_mix - 0.95).abs() < 1e-5);
        assert!((action_q[1] - 0.95).abs() < 1e-5);
        assert!((action_q[0] - 0.1).abs() < 1e-5);
        assert!((action_q[2] - 0.1).abs() < 1e-5);
        assert!(action_q[3..].iter().all(|&q| q == 0.0));
    }

    #[test]
    fn gumbel_az_params_enforces_hidden_info_and_no_action_dedup() {
        let cli = CliArgs {
            subcmd: "collect-gumbel-az".into(),
            manifest: String::new(),
            shm_path: None,
            weights: None,
            rollout_weights: None,
            root_only_v7: None,
            out: None,
            num_envs: 1,
            workers: 1,
            worlds: 1,
            seed: 42,
            holdback: "no-potions".into(),
            augment_roots: false,
            i8_quant: false,
            hp_w_hallway: 0.70,
            hp_w_elite: 0.50,
            hp_w_boss: 0.40,
            potion_hp_cost: 4.0,
            v114_weight: 1.0,
            dread_weight: 1.0,
            boss_weight: 1.0,
            elite_weight: 1.0,
            hallway_weight: 1.0,
            iters: 64,
            leaf_weight: 0.5,
            leaf_weight_final: None,
            leaf_anneal_start: 16,
            leaf_anneal_end: 128,
            puct_c: 1.5,
            prior_temp: 1.0,
            fpu: 0.25,
            rollout_temp: 0.5,
            detect_lethal: true,
            prune_dominated_order: true,
            root_crn: true,
            root_mode: "sequential-halving".into(),
            gumbel_m: 8,
            gumbel_c_visit: 50.0,
            gumbel_c_scale: 0.25,
            gumbel_scale: 1.0,
            gumbel_exec_turns: 2,
            hybrid_et_evals: 1,
            max_millis: None,
            fight_budget_secs: None,
            hallway_hp_weight: None,
            elite_hp_weight: None,
            boss_hp_weight: None,
            max_fights: None,
            temp: 1.0,
            n_samples: 1,
            az_mode: "gumbel".into(),
            sample_roots: None,
            target_q_beta: 1.0,
            explore_temp: 1.0,
            hp_value_rewards: true,
            boss_hp_gate: true,
            emit_turn0_aux: true,
            gpu_eval_ipc: None,
            leaf_batch_size: None,
            virtual_loss: 1.0,
        };
        let params = build_gumbel_az_ismcts_params(&cli, 7, 3, PotionHoldback::no_potions(), 0.5);
        assert_eq!(params.information, Information::Hidden);
        assert!(
            !params.dedup_actions,
            "dedup_actions must remain false for AZ03 parity"
        );
        assert_eq!(std::mem::size_of::<AzRecordV3>(), 22_992);
        assert_eq!(std::mem::size_of::<StepPacket>(), 22_492);
        assert_eq!(AZ03_MAGIC, u32::from_le_bytes(*b"AZ03"));
        assert_eq!(ET02_MAGIC, u32::from_be_bytes(*b"ET02"));
    }

    #[test]
    fn current_state_potion_costs_and_scaled_gumbel_logits() {
        let mut s = HotState::at_defaults();
        s.max_hp = 80;
        let val = ValuationContext::default();
        let costs = compute_root_potion_slot_costs(&s, &val);
        assert!(costs.iter().all(|&c| c == 0.0));
        // Scaling logits by 1 / prior_temp prevents peaked PPO priors from drowning out CompletedQ.
        let actions = [
            Action::EndTurn,
            Action::Play {
                uid: 1,
                target: None,
                selection: sts_sim::engine::SelectionRef::NONE,
            },
        ];
        let stats = [
            RootStat {
                action: actions[0],
                visits: 10,
                mean: 0.1,
                ci95: 0.0,
                win_rate: 0.5,
                mean_final_hp: 10.0,
            },
            RootStat {
                action: actions[1],
                visits: 10,
                mean: 0.9,
                ci95: 0.0,
                win_rate: 0.9,
                mean_final_hp: 30.0,
            },
        ];
        let raw_logits = [8.0, 0.0];
        let scaled_logits = [8.0 / 4.0, 0.0];
        let (pi_raw, _, _, _) =
            compute_gumbel_improved_policy(&actions, &raw_logits, 0.5, &stats, 50.0, 1.0, false);
        let (pi_scaled, _, _, _) =
            compute_gumbel_improved_policy(&actions, &scaled_logits, 0.5, &stats, 50.0, 1.0, false);
        assert!(
            pi_scaled[1] > pi_raw[1],
            "prior_temp scaling must let higher-Q action gain probability"
        );
    }

    #[test]
    fn effective_decision_max_millis_tapers_only_after_soft_threshold() {
        assert_eq!(
            effective_decision_max_millis(Some(6000), None, 200.0),
            Some(6000)
        );
        assert_eq!(
            effective_decision_max_millis(Some(6000), Some(255.0), 0.0),
            Some(6000)
        );
        assert_eq!(
            effective_decision_max_millis(Some(6000), Some(255.0), 140.0),
            Some(6000)
        );
        // Past 55% of 255s (140.25s), cap smoothly tapers toward remaining_ms / 24.
        assert_eq!(
            effective_decision_max_millis(Some(6000), Some(255.0), 180.0),
            Some(75_000 / 24)
        );
        assert_eq!(
            effective_decision_max_millis(Some(6000), Some(255.0), 231.0),
            Some(24_000 / 24)
        );
        // Never drops below 100ms floor even past the soft fight budget.
        assert_eq!(
            effective_decision_max_millis(Some(6000), Some(255.0), 260.0),
            Some(100)
        );
        // Respects smaller explicit base_max_millis (including below the 100ms floor).
        assert_eq!(
            effective_decision_max_millis(Some(500), Some(255.0), 180.0),
            Some(500)
        );
        assert_eq!(
            effective_decision_max_millis(Some(50), Some(255.0), 260.0),
            Some(50)
        );
        // Handles None base_max_millis before and after threshold.
        assert_eq!(
            effective_decision_max_millis(None, Some(255.0), 100.0),
            None
        );
        assert_eq!(
            effective_decision_max_millis(None, Some(255.0), 180.0),
            Some(75_000 / 24)
        );
        // Ignores non-positive or non-finite fight_budget_secs.
        for bad in [0.0, -10.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                effective_decision_max_millis(Some(6000), Some(bad), 200.0),
                Some(6000)
            );
        }
    }
}

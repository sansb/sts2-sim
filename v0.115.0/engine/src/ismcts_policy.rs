//! Observation-only combat policies, feature encoding, and compact neural
//! policy+value inference for hidden-information ISMCTS (#4355).
//!
//! # Hidden-information contract
//!
//! Every policy and feature encoder in this module MUST be strictly
//! observation-only: its output depends ONLY on what the player can observe
//! (`hand`, `discard`, `exhaust`, `play`, draw-pile **multiset** plus
//! [`DrawKnowledge`] top/bottom positions, player HP/block/energy/stars/orbs/
//! powers/potions/relics, monster HP/block/powers/intents, and turn/history).
//! It never reads hidden draw-pile order or any RNG stream word.
//!
//! To guarantee bit-exact invariance across permutations of the unknown draw
//! pile (even with IEEE-754 floating-point summation), draw-pile card IDs are
//! sorted before pooling, and softmax denominators are summed in canonical
//! action order.

use std::cell::RefCell;

use serde::{Deserialize, Serialize};

use crate::catalog::{CardSpec, CardTargetType, Catalog, CompiledArg, RewardPool};
use crate::engine::{self, Action, SelectionAnswer};
use crate::hidden::{DrawKnowledge, PolicyRng};
use crate::hot::{HotCard, HotMonster, HotState, OrbKind, PileId};
use crate::ids::{CardId, MonsterKind, PotionId, PowerId, RelicId, StepKind};
use crate::ismcts::PotionHoldback;

/// Legacy dense state feature count for v1/v2/v3 weights (excluding pooled embeddings).
pub const LEGACY_STATE_DENSE_DIM: usize = 88;
/// Dense state feature count for v4 weights (v1-v3 prefix in `[0..88]`,
/// holdback / character mechanics / Dread / upgrade features in `[88..108]`).
pub const V4_STATE_DENSE_DIM: usize = 108;
/// Fixed dense state feature count for v5+ weights (v4 prefix in `[0..108]`,
/// engine-computed deterministic end-of-turn consequences in `[108..120]`, #4442).
pub const STATE_DENSE_DIM: usize = 120;
/// Legacy dense per-action feature count for v1-v4 weights.
pub const V4_ACTION_DENSE_DIM: usize = 40;
/// Fixed dense per-action feature count for v5+ weights (v4 prefix in `[0..40]`,
/// exact per-instance dmg/block & post-action EOT survival consequences in `[40..48]`, #4442).
pub const ACTION_DENSE_DIM: usize = 48;

/// Output of evaluating a newly expanded information-set node.
#[derive(Clone, Debug)]
pub struct NodeEvaluation {
    /// Policy prior over the node's legal `actions` (same length, sums to 1).
    pub priors: Vec<f32>,
    /// Optional expected `search::reward` estimate in `[-1, 1]`.
    pub value: Option<f64>,
    /// Optional win probability estimate in `[0, 1]`.
    pub win_prob: Option<f64>,
    /// Optional expected final HP fraction (relative to `max_hp`) in `[0, 1]`.
    pub final_hp_frac: Option<f64>,
}

/// Pluggable observation-only rollout and PUCT prior/value policy for ISMCTS.
///
/// Implementations must be thread-safe (`Send + Sync`) so root-parallel trees
/// share one policy instance without cloning weights.
pub trait IsmctsPolicy: Send + Sync {
    /// Whether this policy supplies PUCT priors / leaf evaluation (`evaluate`).
    /// When `false`, ISMCTS uses standard UCB + untried-edge sampling.
    fn uses_puct(&self) -> bool {
        false
    }

    /// Exploration constant `c_puct` for PUCT selection when `uses_puct()` is true.
    fn puct_c(&self) -> f64 {
        1.5
    }

    /// First-Play-Urgency reduction below the parent's mean value for unvisited
    /// edges when `uses_puct()` is true (applied at non-root nodes).
    fn fpu_reduction(&self) -> f64 {
        0.25
    }

    /// Blend weight of `NodeEvaluation::value` vs rollout outcome in `[0.0, 1.0]`.
    /// - `0.0`: pure rollout (ignore `eval.value`).
    /// - `1.0`: pure leaf value evaluation (skip rollout when `eval.value` is `Some`).
    /// - `(0.0, 1.0)`: linear blend `w * eval_value + (1 - w) * rollout_value`.
    fn leaf_value_weight(&self) -> f64 {
        0.0
    }

    /// Hook invoked once at the start of each [`crate::ismcts::search_with_policy_budget`]
    /// decision so stateful hybrid policies (e.g. [`crate::entity_policy::RootHybridPolicy`])
    /// can reset per-decision evaluation counters cleanly across `ismcts`,
    /// `play_hidden`, and `review_hidden`.
    fn on_search_start(&self) {}

    /// Hook invoked once at the start of each search decision with the active
    /// per-slot `potion_hp_costs` from [`crate::ismcts::IsmctsParams`].
    /// `ETW2` valuation-conditioned policies use this to encode exact caller
    /// potion costs into `EntityObs`; older policies delegate to `on_search_start`.
    fn on_search_start_with_costs(&self, _potion_hp_costs: &[f32]) {
        self.on_search_start();
    }

    /// Evaluate a newly expanded node to produce PUCT priors and optional value.
    fn evaluate(
        &self,
        _state: &HotState,
        _know: &DrawKnowledge,
        _catalog: &Catalog,
        _actions: &[Action],
        _initial_enemy_hp: i32,
    ) -> Option<NodeEvaluation> {
        None
    }

    /// Evaluate a newly expanded node with active [`PotionHoldback`] context
    /// (`v4+` holdback-aware policies read remaining potion allowance directly;
    /// older policies ignore holdback via the default delegation).
    #[allow(clippy::too_many_arguments)]
    fn evaluate_with_holdback(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
        _holdback: PotionHoldback,
        _drinks_used: u32,
    ) -> Option<NodeEvaluation> {
        self.evaluate(state, know, catalog, actions, initial_enemy_hp)
    }

    /// Choose one action during a rollout. Must not inspect hidden draw order or
    /// game RNG words.
    fn rollout_action(
        &self,
        state: &HotState,
        catalog: &Catalog,
        actions: &[Action],
        end_weight: f64,
        rng: &mut PolicyRng,
    ) -> Action;
}

/// Exact backward-compatible uniform-random rollout policy (`EndTurn` weighted
/// by `end_weight`, all other actions weighted `1.0`).
#[derive(Clone, Copy, Debug, Default)]
pub struct UniformPolicy;

impl IsmctsPolicy for UniformPolicy {
    fn rollout_action(
        &self,
        _state: &HotState,
        _catalog: &Catalog,
        actions: &[Action],
        end_weight: f64,
        rng: &mut PolicyRng,
    ) -> Action {
        let weight = |action: &Action| {
            if matches!(action, Action::EndTurn) {
                end_weight
            } else {
                1.0
            }
        };
        let total: f64 = actions.iter().map(weight).sum();
        let mut choice = rng.unit() * total;
        for action in actions {
            choice -= weight(action);
            if choice < 0.0 {
                return *action;
            }
        }
        *actions
            .last()
            .expect("a nonterminal state offers an action")
    }
}

/// Precomputed semantic summary of one interned card atom from its compiled
/// steps. Depends only on immutable `Catalog` data, never on hidden state.
#[derive(Clone, Copy, Debug, Default)]
pub struct CardSummary {
    pub base_damage: i32,
    pub hits: i32,
    pub is_aoe: bool,
    pub is_random_attack: bool,
    /// True for Fool arrow-shoot attacks (`ArrowCmd.ShootArrowAtTarget`),
    /// which receive `PowerId::Aim * aim_multiplier` additive per-hit damage.
    pub is_shoot: bool,
    /// `HeavyShot::ModifyAimAmount` multiplier (`3` at L0, `4` at L1; `1` for
    /// all other Shoot cards).
    pub aim_multiplier: i32,
    pub base_block: i32,
    pub draw: i32,
    pub energy: i32,
    pub scaling: bool,
    pub weak: i32,
    pub vulnerable: i32,
    pub poison_doom: i32,
    pub channels_orb: bool,
    pub evokes_orb: bool,
    pub heals: bool,
    pub gains_stars: i32,
    pub self_exhaust_or_discard: bool,
}

impl CardSummary {
    /// Summarize one `CardSpec` from its compiled step program.
    #[must_use]
    pub fn from_spec(catalog: &Catalog, spec: &CardSpec) -> Self {
        let mut out = Self {
            is_aoe: spec.target_type == CardTargetType::AllEnemies,
            is_random_attack: spec.target_type == CardTargetType::RandomEnemy,
            scaling: spec.is_power,
            ..Self::default()
        };
        let int_arg = |args: &[CompiledArg], idx: usize| -> i32 {
            match args.get(idx) {
                Some(CompiledArg::I(v)) => (*v).clamp(-999, 999) as i32,
                _ => 0,
            }
        };
        let mut has_non_block_effect = false;
        for step in catalog.steps(spec) {
            let args = catalog.args(step.args);
            match step.kind {
                StepKind::Attack
                | StepKind::AttackAll
                | StepKind::AttackAllTempStrengthSnapshot
                | StepKind::AttackRandom
                | StepKind::AttackPerStrike
                | StepKind::AttackPerVuln
                | StepKind::AttackContextResultExact
                | StepKind::AttackResult => {
                    let dmg = int_arg(args, 0).max(0);
                    let h = int_arg(args, 1).max(1);
                    if dmg > 0 {
                        out.base_damage += dmg;
                        out.hits = out.hits.max(h);
                    }
                    if matches!(
                        step.kind,
                        StepKind::AttackAll | StepKind::AttackAllTempStrengthSnapshot
                    ) {
                        out.is_aoe = true;
                    }
                    if step.kind == StepKind::AttackRandom {
                        out.is_random_attack = true;
                    }
                }
                StepKind::AttackX | StepKind::AttackAllX | StepKind::AttackRandomX => {
                    let dmg = int_arg(args, 0).max(4);
                    out.base_damage += dmg;
                    out.hits = out.hits.max(2);
                    if step.kind == StepKind::AttackAllX {
                        out.is_aoe = true;
                    }
                }
                StepKind::CalculatedAttack | StepKind::ClawExact => {
                    out.base_damage += 6;
                    out.hits = out.hits.max(1);
                }
                StepKind::Block | StepKind::BlockNextBody | StepKind::Blur => {
                    let amt = int_arg(args, 0).max(0);
                    out.base_block += if amt > 0 { amt } else { 5 };
                }
                StepKind::CalculatedBlock
                | StepKind::DemonicShieldBlockExact
                | StepKind::ExhaustNonattacksBlock
                | StepKind::GainCurrentBlockCardUnpoweredExact
                | StepKind::GeneticAlgorithmBlockExact
                | StepKind::MirageTotalPoisonBlockExact => {
                    out.base_block += 8;
                }
                StepKind::Draw
                | StepKind::AutoplayDrawX
                | StepKind::DiscardHandDraw
                | StepKind::DrawIfNoHandAttacks
                | StepKind::ExhaustDraw => {
                    let d = int_arg(args, 0);
                    out.draw += if d > 0 { d } else { 2 };
                }
                StepKind::Energy
                | StepKind::GainCurrentEnergyExact
                | StepKind::EnergySurgeExact
                | StepKind::ForgottenRitualEnergyExact => {
                    let e = int_arg(args, 0);
                    out.energy += if e > 0 { e } else { 1 };
                }
                StepKind::Strength
                | StepKind::FoolStrength
                | StepKind::Dexterity
                | StepKind::Focus
                | StepKind::Barricade
                | StepKind::Buffer
                | StepKind::Afterimage
                | StepKind::Accuracy
                | StepKind::BiasedCognition
                | StepKind::EchoForm
                | StepKind::Envenom
                | StepKind::Calcify
                | StepKind::ForgeFamilyExact => {
                    out.scaling = true;
                }
                StepKind::Weak => {
                    out.weak += int_arg(args, 0).max(1);
                }
                StepKind::Vulnerable | StepKind::MoltenVuln => {
                    out.vulnerable += int_arg(args, 0).max(1);
                }
                StepKind::VulnerableThenStrengthCurrent => {
                    out.vulnerable += int_arg(args, 0).max(1);
                    out.scaling = true;
                }
                StepKind::Poison
                | StepKind::PoisonIfPoisoned
                | StepKind::PoisonRandomSerial
                | StepKind::Doom
                | StepKind::CalculatedDoomExact => {
                    let amt = int_arg(args, 0);
                    out.poison_doom += if amt > 0 { amt } else { 5 };
                }
                StepKind::Channel
                | StepKind::ChannelHittableSnapshot
                | StepKind::ChannelVoltaic
                | StepKind::ChannelX => {
                    out.channels_orb = true;
                }
                StepKind::EvokeFrontExact | StepKind::EvokeFrontX => {
                    out.evokes_orb = true;
                }
                StepKind::Heal | StepKind::OstySummonHeal => {
                    out.heals = true;
                }
                StepKind::Stars | StepKind::StarNextTurn | StepKind::ChildOfTheStars => {
                    out.gains_stars += int_arg(args, 0).max(1);
                }
                StepKind::ExhaustRandom | StepKind::ShadowStepDiscardExact => {
                    out.self_exhaust_or_discard = true;
                }
                // ---- Fool arrow-shoot attacks (`is_shoot = true`, receive `Aim`) ----
                StepKind::FoolQuickShot
                | StepKind::FoolBlossomShot
                | StepKind::FoolRepeatShot
                | StepKind::FoolSkyShot
                | StepKind::FoolDivineShot
                | StepKind::FoolFoolishShot
                | StepKind::FoolTheShot => {
                    out.base_damage += int_arg(args, 0).max(0);
                    out.hits = out.hits.max(1);
                    out.is_shoot = true;
                    out.aim_multiplier = out.aim_multiplier.max(1);
                }
                StepKind::FoolRainShot => {
                    out.base_damage += int_arg(args, 0).max(0);
                    out.hits = out.hits.max(1);
                    out.is_aoe = true;
                    out.is_shoot = true;
                    out.aim_multiplier = out.aim_multiplier.max(1);
                }
                StepKind::FoolTwinShot => {
                    out.base_damage += int_arg(args, 0).max(0);
                    out.hits = out.hits.max(int_arg(args, 1).max(1));
                    out.is_shoot = true;
                    out.aim_multiplier = out.aim_multiplier.max(1);
                }
                StepKind::FoolHeavyShot => {
                    // v0.114.0 `HeavyShot`: args = [aim_multiplier (3/4), damage (16/20)].
                    out.aim_multiplier = out.aim_multiplier.max(int_arg(args, 0).max(1));
                    out.base_damage += int_arg(args, 1).max(0);
                    out.hits = out.hits.max(1);
                    out.is_shoot = true;
                }
                StepKind::FoolHobblingShot => {
                    out.base_damage += int_arg(args, 0).max(0);
                    out.hits = out.hits.max(1);
                    let pwr = int_arg(args, 1).max(1);
                    out.weak += pwr;
                    out.vulnerable += pwr;
                    out.is_shoot = true;
                    out.aim_multiplier = out.aim_multiplier.max(1);
                }
                StepKind::FoolTrickShot => {
                    out.draw += int_arg(args, 0).max(1);
                    out.base_damage += int_arg(args, 1).max(0);
                    out.hits = out.hits.max(1);
                    out.is_shoot = true;
                    out.aim_multiplier = out.aim_multiplier.max(1);
                }
                StepKind::FoolMelodicShot => {
                    // args = [_calculated, base_hits, extra_hits, damage].
                    out.base_damage += int_arg(args, 3).max(0);
                    out.hits = out.hits.max(int_arg(args, 1).max(1));
                    out.is_shoot = true;
                    out.aim_multiplier = out.aim_multiplier.max(1);
                }
                // ---- Fool non-shoot attacks ----
                StepKind::FoolMourningBlow
                | StepKind::FoolWahHammer
                | StepKind::FoolCoda
                | StepKind::FoolTimber
                | StepKind::FoolDislikeYou
                | StepKind::FoolEpicRetrieval => {
                    out.base_damage += int_arg(args, 0).max(0);
                    out.hits = out.hits.max(1);
                }
                StepKind::FoolWahBlast => {
                    out.base_damage += int_arg(args, 0).max(0);
                    out.hits = out.hits.max(1);
                    out.is_aoe = true;
                }
                StepKind::FoolBowSmack => {
                    out.base_damage += int_arg(args, 0).max(0);
                    out.hits = out.hits.max(1);
                    out.energy += int_arg(args, 1).max(1);
                }
                StepKind::FoolNail => {
                    out.base_damage += int_arg(args, 0).max(0);
                    out.hits = out.hits.max(1);
                    let pwr = int_arg(args, 1).max(1);
                    out.weak += pwr;
                    out.vulnerable += pwr;
                }
                StepKind::FoolArrowStab => {
                    out.scaling = true;
                    out.base_damage += int_arg(args, 1).max(0);
                    out.hits = out.hits.max(1);
                }
                StepKind::FoolKiHop => {
                    out.draw += int_arg(args, 0).max(1);
                    out.base_damage += int_arg(args, 1).max(0);
                    out.hits = out.hits.max(1);
                }
                StepKind::FoolSorrowfulStrike | StepKind::FoolPunchOfJoy => {
                    out.base_damage += int_arg(args, 1).max(0);
                    out.hits = out.hits.max(1);
                }
                StepKind::FoolMightyWeapon => {
                    out.base_damage += int_arg(args, 1).max(0);
                    out.hits = out.hits.max(1);
                    out.is_aoe = true;
                }
                StepKind::FoolAnguish => {
                    out.base_damage += int_arg(args, 1).max(6);
                    out.hits = out.hits.max(1);
                }
                StepKind::FoolWahSymphony => {
                    out.base_damage += int_arg(args, 1).max(6);
                    out.hits = out.hits.max(1);
                    out.is_aoe = true;
                }
                // v0.115.0: a Self Skill, [CalculatedCards, Base, Extra].
                StepKind::FoolSteadyCadence => {
                    out.draw += int_arg(args, 2).max(1);
                    has_non_block_effect = true;
                }
                StepKind::FoolRhythmStrike => {
                    out.base_damage += int_arg(args, 3).max(4);
                    out.hits = out.hits.max(1);
                }
                StepKind::FoolMyShinies => {
                    // args = [_calculated, base, extra, damage, gold_per_hit].
                    out.base_damage += int_arg(args, 3).max(2);
                    out.hits = out.hits.max(3);
                }
                StepKind::FoolTheTower => {
                    out.base_damage += 15;
                    out.hits = out.hits.max(1);
                }
                // ---- Fool block skills ----
                StepKind::FoolChoBarbs => {
                    out.base_block += int_arg(args, 0).max(0);
                    out.scaling = true;
                }
                StepKind::FoolChoFirm
                | StepKind::FoolChoChorus
                | StepKind::FoolChoKi
                | StepKind::FoolChoLimbs
                | StepKind::FoolGrowth
                | StepKind::FoolWhistlingArrows
                | StepKind::FoolJest
                | StepKind::FoolMightyShield => {
                    out.base_block += int_arg(args, 0).max(0);
                }
                StepKind::FoolChoReady => {
                    out.scaling = true;
                    out.base_block += int_arg(args, 1).max(0);
                }
                // v0.115.0: [Block, CalculatedBlockGains, Base, Extra].
                StepKind::FoolHarmonicShield => {
                    out.base_block += int_arg(args, 0).max(4);
                }
                // ---- Fool non-block skills, utility, draw, energy, debuffs, powers ----
                StepKind::FoolKiRest => {
                    out.energy += int_arg(args, 0).max(1);
                    has_non_block_effect = true;
                }
                StepKind::FoolTheSun => {
                    out.draw += int_arg(args, 0).max(1);
                    out.energy += int_arg(args, 1).max(1);
                    has_non_block_effect = true;
                }
                StepKind::FoolEncore => {
                    out.draw += int_arg(args, 0).max(1);
                    out.energy += int_arg(args, 2).max(1);
                    has_non_block_effect = true;
                }
                StepKind::FoolRummage | StepKind::FoolWrest | StepKind::FoolWheelOfFortune => {
                    out.draw += int_arg(args, 0).max(1);
                    has_non_block_effect = true;
                }
                StepKind::FoolOptimism => {
                    out.draw += 2;
                    out.self_exhaust_or_discard = true;
                    has_non_block_effect = true;
                }
                StepKind::FoolUproot => {
                    out.vulnerable += int_arg(args, 0).max(1);
                    has_non_block_effect = true;
                }
                StepKind::FoolVitriol => {
                    out.weak += int_arg(args, 1).max(1);
                    has_non_block_effect = true;
                }
                StepKind::FoolNock
                | StepKind::FoolBrace
                | StepKind::FoolShowOff
                | StepKind::FoolEnrapture
                | StepKind::FoolEnsemble
                | StepKind::FoolQuietus
                | StepKind::FoolKiVerse
                | StepKind::FoolGodByrd
                | StepKind::FoolAllIsWell
                | StepKind::FoolArchery
                | StepKind::FoolCompost
                | StepKind::FoolCoveringFire
                | StepKind::FoolEcstasy
                | StepKind::FoolEnnui
                | StepKind::FoolExplosiveArrows
                | StepKind::FoolHiddenRoots
                | StepKind::FoolHoning
                | StepKind::FoolLostLute
                | StepKind::FoolLullaby
                | StepKind::FoolMotif
                | StepKind::FoolMythicForm
                | StepKind::FoolQuiver
                | StepKind::FoolSerratedArrows
                | StepKind::FoolSimpleton
                | StepKind::FoolSongPath
                | StepKind::FoolTune
                | StepKind::FoolViolentChord
                | StepKind::FoolYah => {
                    out.scaling = true;
                    has_non_block_effect = true;
                }
                StepKind::FoolRecall
                | StepKind::FoolKiChant
                | StepKind::FoolBlotOutTheSky
                | StepKind::FoolDeepStretch
                | StepKind::FoolBounce
                | StepKind::FoolBrightenUp
                | StepKind::FoolSelfDeprecate
                | StepKind::FoolYoga
                | StepKind::FoolDrawCardsNextTurn
                | StepKind::FoolDeath
                | StepKind::FoolJudgement
                | StepKind::FoolTheDevil
                | StepKind::FoolTheFool
                | StepKind::FoolTheHangedMan
                | StepKind::FoolTheHierophant
                | StepKind::FoolTheLovers
                | StepKind::FoolTheMagician
                | StepKind::FoolTheMoon
                | StepKind::FoolTheWorld => {
                    has_non_block_effect = true;
                }
                _ => {}
            }
        }
        // Fallback for custom exact attack/block cards whose damage/block is in
        // a dedicated StepKind rather than shared Attack/Block.
        if spec.is_attack && out.base_damage == 0 {
            out.base_damage = 6 + (spec.cost.clamp(0, 3) as i32) * 4;
            out.hits = 1;
        }
        if spec.is_skill
            && !has_non_block_effect
            && out.base_block == 0
            && out.draw == 0
            && out.energy == 0
            && out.weak == 0
            && out.vulnerable == 0
            && out.poison_doom == 0
            && !out.channels_orb
            && !out.evokes_orb
            && !out.scaling
        {
            // Likely a specialized utility or custom block skill.
            out.base_block = 5;
        }
        out
    }
}

/// Fast per-atom summary table for a `Catalog`, cached by catalog pointer/size.
#[derive(Clone, Debug)]
pub struct CatalogSummary {
    summaries: Vec<CardSummary>,
}

impl CatalogSummary {
    #[must_use]
    pub fn build(catalog: &Catalog) -> Self {
        let summaries = catalog
            .specs()
            .map(|spec| CardSummary::from_spec(catalog, spec))
            .collect();
        Self { summaries }
    }

    #[inline]
    #[must_use]
    pub fn get(&self, atom: u16) -> CardSummary {
        self.summaries
            .get(usize::from(atom))
            .copied()
            .unwrap_or_default()
    }
}

/// Run `f` with a borrowed `&CatalogSummary` cached directly on `catalog`
/// (`OnceLock`-backed `Derived`), avoiding TLS/HashMap lookups, `Arc` atomic
/// refcount traffic, and pointer-reuse ABA across dropped catalogs (#4539).
#[inline(always)]
fn with_catalog_summary<R>(catalog: &Catalog, f: impl FnOnce(&CatalogSummary) -> R) -> R {
    f(catalog.policy_summary())
}

const MAX_MONSTER_SLOTS: usize = 16;

/// Observable combat context derived once per state for both heuristic scoring
/// and neural feature encoding, including deterministic public-info end-of-turn
/// consequences (#4442).
#[derive(Clone, Debug)]
struct StateContext {
    incoming_dmg: i32,
    unblocked_dmg: i32,
    attacking_enemies: i32,
    max_single_hit: i32,
    incoming_hits: i32,
    monster_incoming: [i32; MAX_MONSTER_SLOTS],
    monster_hits: [i32; MAX_MONSTER_SLOTS],
    monster_poison_dead: [bool; MAX_MONSTER_SLOTS],
    monster_dot_dead: [bool; MAX_MONSTER_SLOTS],
    alive_monsters: i32,
    total_enemy_hp: i32,
    lifecycle_enemy_hp: i32,
    has_death_continuation: bool,
    total_enemy_block: i32,
    max_enemy_hp: i32,
    min_enemy_hp: i32,
    player_str: i32,
    player_dex: i32,
    player_vigor: i32,
    player_aim: i32,
    player_weak: bool,
    player_frail: bool,
    keep_block: bool,
    // v5 deterministic public-info EOT preview (#4442):
    eot_block_gain: i32,
    eot_orb_dmg: i32,
    eot_self_dmg: i32,
    eot_live_incoming: i32,
    eot_live_hits: i32,
    eot_max_live_hit: i32,
    eot_dot_kills: i32,
    eot_all_die_to_dot: bool,
    eot_net_hp_loss: i32,
    eot_hp_after: i32,
    osty_hp: i32,
    buffer_stacks: i32,
    no_block: bool,
    double_damage: bool,
    has_orichalcum: bool,
    has_tungsten_rod: bool,
    has_paper_phrog: bool,
    has_paper_krane: bool,
    player_intangible: bool,
}

impl StateContext {
    #[allow(clippy::too_many_arguments)]
    fn compute_eot_hp_loss(
        player_block: i32,
        eot_block_gain: i32,
        live_incoming: i32,
        live_hits: i32,
        max_live_hit: i32,
        eot_self_dmg: i32,
        osty_hp: i32,
        buffer_stacks: i32,
        has_tungsten_rod: bool,
        player_intangible: bool,
    ) -> i32 {
        let total_block = player_block.max(0).saturating_add(eot_block_gain.max(0));
        let eff_incoming = if player_intangible {
            live_hits.max(0)
        } else {
            live_incoming.max(0)
        };
        let mut unblocked_enemy = (eff_incoming - total_block).max(0);
        // Necrobinder Osty pet absorbs enemy attack damage before player HP.
        if osty_hp > 0 && unblocked_enemy > 0 {
            unblocked_enemy = (unblocked_enemy - osty_hp).max(0);
        }
        // Buffer absorbs the first `buffer_stacks` unblocked HP-loss hits.
        if buffer_stacks > 0 && unblocked_enemy > 0 && live_hits > 0 {
            let eff_hit = if player_intangible {
                1
            } else {
                max_live_hit.max(1)
            };
            let absorbed = buffer_stacks.min(live_hits).saturating_mul(eff_hit);
            unblocked_enemy = (unblocked_enemy - absorbed).max(0);
        }
        // Tungsten Rod reduces each unblocked HP loss event by 1.
        if has_tungsten_rod && unblocked_enemy > 0 {
            let rod_save = live_hits.max(1).min(unblocked_enemy);
            unblocked_enemy = (unblocked_enemy - rod_save).max(0);
        }
        let leftover_block = (total_block - eff_incoming).max(0);
        let mut unblocked_self = (eot_self_dmg.max(0) - leftover_block).max(0);
        if has_tungsten_rod && unblocked_self > 0 {
            unblocked_self -= 1;
        }
        unblocked_enemy.saturating_add(unblocked_self)
    }

    fn build(state: &HotState, catalog: &Catalog) -> Self {
        let mut incoming_dmg = 0i32;
        let mut attacking_enemies = 0i32;
        let mut max_single_hit = 0i32;
        let mut incoming_hits = 0i32;
        let mut monster_incoming = [0i32; MAX_MONSTER_SLOTS];
        let mut monster_hits = [0i32; MAX_MONSTER_SLOTS];
        let mut monster_poison_dead = [false; MAX_MONSTER_SLOTS];
        let mut monster_dot_dead = [false; MAX_MONSTER_SLOTS];
        let mut alive_monsters = 0i32;
        let mut total_enemy_hp = 0i32;
        let mut total_enemy_block = 0i32;
        let mut max_enemy_hp = 0i32;
        let mut min_enemy_hp = i32::MAX;
        let mut eot_live_incoming = 0i32;
        let mut eot_live_hits = 0i32;
        let mut eot_max_live_hit = 0i32;
        let mut eot_dot_kills = 0i32;

        for (idx, monster) in state.monsters.iter().enumerate() {
            let mut m_inc = 0i32;
            let mut m_hits = 0i32;
            let mut m_per_hit = 0i32;
            if monster.hp > 0 {
                let intent = engine::turn::monster_intent(state, catalog, monster);
                alive_monsters += 1;
                total_enemy_hp += monster.hp;
                total_enemy_block += monster.block.max(0);
                max_enemy_hp = max_enemy_hp.max(monster.hp);
                min_enemy_hp = min_enemy_hp.min(monster.hp);
                let poison = monster.powers.value(PowerId::Poison).max(0);
                let doom = monster.powers.value(PowerId::Doom).max(0);
                // Poison ticks at start of enemy turn BEFORE the enemy attacks;
                // Doom triggers at end of enemy turn (kills monster at EOT).
                let poison_dead = poison >= monster.hp;
                let dot_dead = poison_dead || (poison + doom >= monster.hp);
                if dot_dead {
                    eot_dot_kills += 1;
                }
                if idx < MAX_MONSTER_SLOTS {
                    monster_poison_dead[idx] = poison_dead;
                    monster_dot_dead[idx] = dot_dead;
                }
                if let (Some(dmg), Some(hits)) = (intent.damage, intent.hits)
                    && dmg > 0
                    && hits > 0
                {
                    let d = dmg.min(999) as i32;
                    let h = hits.min(99) as i32;
                    m_inc = d.saturating_mul(h);
                    m_hits = h;
                    m_per_hit = d;
                    incoming_dmg = incoming_dmg.saturating_add(m_inc);
                    attacking_enemies += 1;
                    max_single_hit = max_single_hit.max(d);
                    incoming_hits += h;
                } else if engine::turn::monster_intends_to_attack(state, catalog, idx)
                    .unwrap_or(false)
                {
                    // Custom attacking move whose damage isn't in INTENT_DAMAGE_KINDS
                    // (e.g. Test Subject Multi-Claw / Skull Bash, Waterfall Giant,
                    // Headbutt, AttackWounds, etc.). Estimate from monster tier + Strength
                    // + player Vulnerable so we NEVER treat an attacking boss as 0 damage!
                    let base = 10
                        + (monster.max_hp / 22).clamp(0, 22)
                        + monster.powers.value(PowerId::Strength).max(0);
                    let scaled = if state.powers.value(PowerId::Vulnerable) > 0 {
                        (base * 3) / 2
                    } else {
                        base
                    };
                    let scaled = if monster.powers.value(PowerId::Weak) > 0 {
                        (scaled * 3) / 4
                    } else {
                        scaled
                    };
                    m_inc = scaled.max(4);
                    m_hits = 1;
                    m_per_hit = m_inc;
                    incoming_dmg = incoming_dmg.saturating_add(m_inc);
                    attacking_enemies += 1;
                    max_single_hit = max_single_hit.max(m_inc);
                    incoming_hits += 1;
                }
                if !poison_dead && m_inc > 0 {
                    eot_live_incoming = eot_live_incoming.saturating_add(m_inc);
                    eot_live_hits += m_hits;
                    eot_max_live_hit = eot_max_live_hit.max(m_per_hit);
                }
            }
            if idx < MAX_MONSTER_SLOTS {
                monster_incoming[idx] = m_inc;
                monster_hits[idx] = m_hits;
            }
        }
        if min_enemy_hp == i32::MAX {
            min_enemy_hp = 0;
        }
        let player_intangible = state.powers.value(PowerId::Intangible) > 0;
        // Intangible caps each incoming hit to 1.
        if player_intangible {
            incoming_dmg = incoming_hits;
            max_single_hit = i32::from(incoming_hits > 0);
        }
        let unblocked_dmg = (incoming_dmg - state.block.max(0)).max(0);
        let player_str = state.powers.value(PowerId::Strength) + state.temp_strength;
        let player_dex =
            state.powers.value(PowerId::Dexterity) + state.powers.value(PowerId::TempDexterity);
        let player_vigor = state.powers.value(PowerId::Vigor);
        let player_aim = state.powers.value(PowerId::Aim).max(0);
        let player_weak = state.powers.value(PowerId::PlayerWeak) > 0
            || state.powers.value(PowerId::PlayerWeakFresh) > 0
            || state.powers.value(PowerId::Weak) > 0;
        let player_frail = state.powers.value(PowerId::PlayerFrail) > 0
            || state.powers.value(PowerId::PlayerFrailFresh) > 0;
        let keep_block =
            state.powers.value(PowerId::Barricade) > 0 || state.powers.value(PowerId::Blur) > 0;

        // Deterministic public-info end-of-turn preview (#4442):
        let relics = catalog.hooks().relics();
        let has_orichalcum = relics.contains(&RelicId::RelicOrichalcum)
            || relics.contains(&RelicId::RelicFakeOrichalcum);
        let has_cables = relics.contains(&RelicId::RelicGoldPlatedCables);
        let has_tungsten_rod = relics.contains(&RelicId::RelicTungstenRod);
        let has_paper_phrog = relics.contains(&RelicId::RelicPaperPhrog);
        let has_paper_krane = relics.contains(&RelicId::RelicPaperKrane);
        let focus = state.powers.value(PowerId::Focus) + state.orbs.temp_focus();
        let orbs = state.orbs.as_slice();
        let mut eot_block_gain = state.powers.value(PowerId::Plating).max(0)
            + state.powers.value(PowerId::Mplating).max(0);
        if has_orichalcum && state.block <= 0 {
            eot_block_gain += 6;
        }
        let mut eot_orb_dmg = 0i32;
        let loop_extra = state.powers.value(PowerId::Loop).max(0) + i32::from(has_cables);
        for (orb_idx, orb) in orbs.iter().enumerate() {
            let triggers = if orb_idx == 0 { 1 + loop_extra } else { 1 };
            match orb.kind() {
                OrbKind::Frost => {
                    eot_block_gain += (2 + focus).max(0) * triggers;
                }
                OrbKind::Lightning => {
                    eot_orb_dmg += (3 + focus).max(0) * triggers;
                }
                OrbKind::Glass => {
                    eot_orb_dmg += (4 + focus).max(0) * triggers;
                }
                OrbKind::Dark | OrbKind::Plasma => {}
            }
        }
        let hand = state.piles.get(PileId::Hand).as_slice();
        let mut eot_self_dmg = 0i32;
        for card in hand {
            if let Some(spec) = catalog.spec(card.atom) {
                match spec.identity.id {
                    CardId::Burn => {
                        eot_self_dmg += if spec.identity.upgrade > 0 { 4 } else { 2 };
                    }
                    CardId::Decay => {
                        eot_self_dmg += 2;
                    }
                    CardId::Regret => {
                        eot_self_dmg += hand.len() as i32;
                    }
                    _ => {}
                }
            }
        }
        let osty_hp = state.fanouts.pet().osty().map_or(0, |o| o.hp().max(0));
        let buffer_stacks = state.powers.value(PowerId::Buffer).max(0);
        let no_block = state.powers.value(PowerId::NoBlock) > 0;
        let double_damage = state.powers.value(PowerId::DoubleDamage) > 0;
        let pending_lifecycle_hp = crate::search::pending_lifecycle_enemy_hp(state);
        let lifecycle_enemy_hp = total_enemy_hp.saturating_add(pending_lifecycle_hp);
        let has_death_continuation = crate::search::has_pending_death_continuation(state);
        let eot_all_die_to_dot =
            alive_monsters > 0 && eot_dot_kills == alive_monsters && !has_death_continuation;
        let eot_net_hp_loss = Self::compute_eot_hp_loss(
            state.block,
            eot_block_gain,
            eot_live_incoming,
            eot_live_hits,
            eot_max_live_hit,
            eot_self_dmg,
            osty_hp,
            buffer_stacks,
            has_tungsten_rod,
            player_intangible,
        );
        let eot_hp_after = (state.hp - eot_net_hp_loss).max(0);

        Self {
            incoming_dmg,
            unblocked_dmg,
            attacking_enemies,
            max_single_hit,
            incoming_hits,
            monster_incoming,
            monster_hits,
            monster_poison_dead,
            monster_dot_dead,
            alive_monsters,
            total_enemy_hp,
            lifecycle_enemy_hp,
            has_death_continuation,
            total_enemy_block,
            max_enemy_hp,
            min_enemy_hp,
            player_str,
            player_dex,
            player_vigor,
            player_aim,
            player_weak,
            player_frail,
            keep_block,
            eot_block_gain,
            eot_orb_dmg,
            eot_self_dmg,
            eot_live_incoming,
            eot_live_hits,
            eot_max_live_hit,
            eot_dot_kills,
            eot_all_die_to_dot,
            eot_net_hp_loss,
            eot_hp_after,
            osty_hp,
            buffer_stacks,
            no_block,
            double_damage,
            has_orichalcum,
            has_tungsten_rod,
            has_paper_phrog,
            has_paper_krane,
            player_intangible,
        }
    }

    /// Live `Slow` stack count on a monster.
    ///
    /// Bygone Effigy stores its intrinsic `SlowPower` cards-played counter in
    /// `HotMonster::bygone_effigy_slow()` rather than in `m.powers` (`PowerId::Slow`
    /// is absent from `IMPLEMENTED_POWERS`), matching `engine::damage::player_attack_inner`.
    #[inline]
    fn monster_slow_stacks(m: &HotMonster) -> i32 {
        if m.kind == MonsterKind::BygoneEffigy {
            m.bygone_effigy_slow().max(0)
        } else {
            m.powers.value(PowerId::Slow).max(0)
        }
    }

    /// Exact per-target card damage preview for v5 (#4442), adding runtime
    /// `damage_growth` (Sovereign Blade / Rampage / Claw), `X-cost` energy
    /// scaling, `DoubleDamage`, `PaperPhrog`, and target `Slow`/`Intangible`.
    fn exact_card_damage_per_target(
        &self,
        state: &HotState,
        card: HotCard,
        spec: &CardSpec,
        sum: CardSummary,
        target: Option<&HotMonster>,
        v7: bool,
    ) -> i32 {
        let growth = state
            .card_states
            .get_ref(card.uid)
            .map_or(0, |cs| cs.damage_growth.max(0));
        let base = if spec.identity.id == CardId::SovereignBlade && growth > 0 {
            growth
        } else {
            sum.base_damage.saturating_add(growth)
        };
        if base <= 0 {
            return 0;
        }
        let aim_bonus = if sum.is_shoot {
            self.player_aim.saturating_mul(sum.aim_multiplier.max(1))
        } else {
            0
        };
        let mut per_hit = (base + self.player_str + self.player_vigor + aim_bonus).max(0) as f64;
        if self.player_weak {
            per_hit *= 0.75;
        }
        if self.double_damage {
            per_hit *= 2.0;
        }
        let mut slippery_stacks = 0i32;
        if let Some(m) = target {
            if m.powers.value(PowerId::Vulnerable) > 0 || m.powers.value(PowerId::Vuln) > 0 {
                per_hit *= if self.has_paper_phrog { 1.75 } else { 1.5 };
            }
            let slow = Self::monster_slow_stacks(m);
            if slow > 0 {
                per_hit = (per_hit * f64::from(10 + slow)) / 10.0;
            }
            if v7 {
                if m.powers.value(PowerId::Soar) > 0 {
                    per_hit *= 0.5;
                }
                if m.powers.value(PowerId::Flutter) > 0 {
                    per_hit *= 0.5;
                }
            }
            if m.powers.value(PowerId::Intangible) > 0 {
                per_hit = per_hit.min(1.0);
            }
            if v7 {
                let htk = m.powers.value(PowerId::HardToKill);
                if htk > 0 && per_hit >= 1.0 {
                    per_hit = per_hit.min(f64::from(htk));
                }
                slippery_stacks = m.powers.value(PowerId::Slippery).max(0);
            }
        }
        let hits = if spec.x_cost {
            i32::from(state.energy.max(0))
        } else if sum.hits > 0 {
            sum.hits
        } else {
            1
        };
        let per_hit_i = (per_hit.floor() as i32).max(0);
        if v7 && slippery_stacks > 0 && per_hit_i >= 1 {
            let capped_hits = hits.min(slippery_stacks);
            let full_hits = (hits - capped_hits).max(0);
            capped_hits.saturating_add(per_hit_i.saturating_mul(full_hits))
        } else {
            per_hit_i.saturating_mul(hits)
        }
    }

    /// Exact total per-instance card damage preview for v5 (#4442). For AoE
    /// cards without a specific `target`, sums per-target damage across all
    /// living monsters so target modifiers (`Slow`, `Vulnerable`, `Intangible`,
    /// `Soar`/`Flutter`, `HardToKill`, `Slippery`) apply to AoE attacks like `Sow`.
    fn exact_card_damage(
        &self,
        state: &HotState,
        card: HotCard,
        spec: &CardSpec,
        sum: CardSummary,
        target: Option<&HotMonster>,
        v7: bool,
    ) -> i32 {
        if sum.is_aoe && target.is_none() {
            let mut total = 0i32;
            for m in state.monsters.iter() {
                if m.hp > 0 {
                    total = total.saturating_add(self.exact_card_damage_per_target(
                        state,
                        card,
                        spec,
                        sum,
                        Some(m),
                        v7,
                    ));
                }
            }
            return total;
        }
        let per_target = self.exact_card_damage_per_target(state, card, spec, sum, target, v7);
        let mult = if sum.is_aoe {
            self.alive_monsters.max(1)
        } else {
            1
        };
        per_target.saturating_mul(mult)
    }

    /// Exact per-instance card block preview for v5 (#4442), adding runtime
    /// `GeneticAlgorithmState::growth` and honoring `NoBlock`.
    fn exact_card_block(&self, state: &HotState, card: HotCard, sum: CardSummary) -> i32 {
        if self.no_block {
            return 0;
        }
        let ga = state
            .card_states
            .get_ref(card.uid)
            .map_or(0, |cs| cs.genetic_algorithm.growth().max(0));
        let base = if ga > 0 { ga } else { sum.base_block };
        if base <= 0 {
            return 0;
        }
        let mut blk = (base + self.player_dex).max(0) as f64;
        if self.player_frail {
            blk *= 0.75;
        }
        (blk.floor() as i32).max(0)
    }

    fn est_card_damage(&self, sum: CardSummary, target: Option<&HotMonster>, energy: i16) -> i32 {
        if sum.base_damage <= 0 {
            return 0;
        }
        let aim_bonus = if sum.is_shoot {
            self.player_aim.saturating_mul(sum.aim_multiplier.max(1))
        } else {
            0
        };
        let mut per_hit = sum.base_damage + self.player_str + self.player_vigor + aim_bonus;
        if per_hit < 0 {
            per_hit = 0;
        }
        let mut dmg = per_hit as f64;
        if self.player_weak {
            dmg *= 0.75;
        }
        if let Some(m) = target {
            if m.powers.value(PowerId::Vulnerable) > 0 {
                dmg *= 1.5;
            }
            let slow = Self::monster_slow_stacks(m);
            if slow > 0 {
                dmg = (dmg * f64::from(10 + slow)) / 10.0;
            }
            if m.powers.value(PowerId::Intangible) > 0 {
                dmg = dmg.min(1.0);
            }
        }
        let hits = if sum.hits > 0 { sum.hits } else { 1 };
        let mult = if sum.is_aoe {
            self.alive_monsters.max(1)
        } else {
            1
        };
        let total = (dmg.floor() as i32).max(0) * hits * mult;
        // X-cost rough scaling
        let _ = energy;
        total
    }

    fn est_card_block(&self, sum: CardSummary) -> i32 {
        if sum.base_block <= 0 {
            return 0;
        }
        let mut blk = (sum.base_block + self.player_dex).max(0) as f64;
        if self.player_frail {
            blk *= 0.75;
        }
        blk.floor() as i32
    }
}

/// Canonical total order over `Action` for bit-exact permutation-invariant
/// normalization and tie-breaking.
pub(crate) fn action_sort_key(a: &Action) -> (u8, u32, i32, u32) {
    match *a {
        Action::EndTurn => (0, 0, -1, 0),
        Action::UsePotion { slot, target } => (1, u32::from(slot), target.map_or(-1, i32::from), 0),
        Action::Play {
            uid,
            target,
            selection,
        } => (
            2,
            uid,
            target.map_or(-1, i32::from),
            selection.get().unwrap_or(0),
        ),
        Action::Select { answer } => match answer {
            SelectionAnswer::CardUid(uid) => (3, uid, -1, 0),
            SelectionAnswer::OptionIndex(idx) => (4, idx, -1, 0),
        },
    }
}

/// Permutation-invariant softmax over `logits` aligned with `actions`.
fn canonical_softmax(actions: &[Action], logits: &[f64], temperature: f64) -> Vec<f32> {
    let n = actions.len();
    if n == 0 {
        return Vec::new();
    }
    let inv_t = 1.0 / temperature.max(1e-4);
    if n <= 64 {
        let mut order = [0usize; 64];
        for (i, slot) in order.iter_mut().enumerate().take(n) {
            *slot = i;
        }
        order[..n].sort_unstable_by_key(|&i| action_sort_key(&actions[i]));
        let mut max_l = f64::NEG_INFINITY;
        for &i in &order[..n] {
            if logits[i] > max_l {
                max_l = logits[i];
            }
        }
        let mut exps = [0.0f64; 64];
        let mut sum = 0.0f64;
        for &i in &order[..n] {
            let e = ((logits[i] - max_l) * inv_t).clamp(-40.0, 0.0).exp();
            exps[i] = e;
            sum += e;
        }
        let inv_sum = if sum > 0.0 { 1.0 / sum } else { 1.0 / n as f64 };
        let mut out = Vec::with_capacity(n);
        for &e in &exps[..n] {
            out.push((e * inv_sum) as f32);
        }
        return out;
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_unstable_by_key(|&i| action_sort_key(&actions[i]));
    let max_l = order
        .iter()
        .map(|&i| logits[i])
        .fold(f64::NEG_INFINITY, f64::max);
    let mut exps = vec![0.0f64; n];
    let mut sum = 0.0f64;
    for &i in &order {
        let e = ((logits[i] - max_l) * inv_t).clamp(-40.0, 0.0).exp();
        exps[i] = e;
        sum += e;
    }
    let inv_sum = if sum > 0.0 { 1.0 / sum } else { 1.0 / n as f64 };
    exps.into_iter().map(|e| (e * inv_sum) as f32).collect()
}

/// Find a card by uid in visible non-draw piles (hand, discard, exhaust, play)
/// or in the draw pile (only by uid lookup — never inspects draw order!).
fn find_card_by_uid(state: &HotState, uid: u32) -> Option<(PileId, HotCard)> {
    for pile in [
        PileId::Hand,
        PileId::Discard,
        PileId::Exhaust,
        PileId::Play,
        PileId::Draw,
    ] {
        if let Some(c) = state
            .piles
            .get(pile)
            .as_slice()
            .iter()
            .find(|c| c.uid == uid)
        {
            return Some((pile, *c));
        }
    }
    None
}

// ============================================================================
// Phase 1: Fast observation-only tactical heuristic policy
// ============================================================================

/// Configuration for the Phase-1 observation-only tactical heuristic policy.
#[derive(Clone, Debug)]
pub struct HeuristicConfig {
    /// If true, supply PUCT priors to the tree (Phase 1b); if false, rollout-only UCB (Phase 1a).
    pub use_puct: bool,
    /// Softmax temperature for rollout action sampling (lower = greedier).
    pub rollout_temp: f64,
    /// Softmax temperature for PUCT priors.
    pub prior_temp: f64,
    /// PUCT exploration constant.
    pub puct_c: f64,
    /// FPU reduction below parent mean.
    pub fpu_reduction: f64,
    /// If `> 0.0`, blend a cheap tactical value estimate at leaves.
    pub leaf_value_weight: f64,
}

impl Default for HeuristicConfig {
    fn default() -> Self {
        Self {
            use_puct: false,
            rollout_temp: 1.0,
            prior_temp: 2.5,
            puct_c: 1.5,
            fpu_reduction: 0.15,
            leaf_value_weight: 0.0,
        }
    }
}

/// Phase-1 observation-only tactical combat heuristic.
pub struct HeuristicPolicy {
    config: HeuristicConfig,
}

impl HeuristicPolicy {
    #[must_use]
    pub fn new(config: HeuristicConfig) -> Self {
        Self { config }
    }

    /// Rollout-only preset (UCB tree + tactical rollout).
    #[must_use]
    pub fn rollout_only() -> Self {
        Self::new(HeuristicConfig::default())
    }

    /// PUCT prior + tactical rollout preset.
    #[must_use]
    pub fn puct() -> Self {
        Self::new(HeuristicConfig {
            use_puct: true,
            ..HeuristicConfig::default()
        })
    }

    /// Pure greedy action choice (for zero-search baseline benchmarking).
    #[must_use]
    pub fn greedy_action(&self, state: &HotState, catalog: &Catalog, actions: &[Action]) -> Action {
        if actions.len() == 1 {
            return actions[0];
        }
        let summaries = catalog.policy_summary();
        let ctx = StateContext::build(state, catalog);
        let logits = score_actions_heuristic(state, catalog, summaries, &ctx, actions);
        let mut order: Vec<usize> = (0..actions.len()).collect();
        order.sort_unstable_by_key(|&i| action_sort_key(&actions[i]));
        let best_idx = order
            .into_iter()
            .max_by(|&a, &b| logits[a].total_cmp(&logits[b]))
            .expect("non-empty legal actions");
        actions[best_idx]
    }
}

/// Score each legal action heuristically (higher = better) using strictly
/// observable state. Output is independent of `actions` slice ordering.
fn score_actions_heuristic(
    state: &HotState,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    ctx: &StateContext,
    actions: &[Action],
) -> Vec<f64> {
    let mut out = vec![0.0f64; actions.len()];
    score_actions_heuristic_into(state, catalog, summaries, ctx, actions, &mut out);
    out
}

/// Zero-allocation inner scorer writing into `out` (`out.len() == actions.len()`).
fn score_actions_heuristic_into(
    state: &HotState,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    ctx: &StateContext,
    actions: &[Action],
    out: &mut [f64],
) {
    let hand = state.piles.get(PileId::Hand).as_slice();
    let long_fight = ctx.lifecycle_enemy_hp >= 120;
    let lethal_incoming = ctx.unblocked_dmg >= state.hp;
    let has_playable_non_end = actions.iter().any(|a| matches!(a, Action::Play { .. }));
    let any_hand_attack = hand.iter().any(|c| {
        catalog
            .spec(c.atom)
            .is_some_and(|s| s.is_attack && s.playable)
    });
    let mut sel_cache = engine::SelectionPolicyCache::default();

    for (dst, action) in out.iter_mut().zip(actions.iter()) {
        *dst = (|| -> f64 {
            match *action {
                Action::EndTurn => {
                    if !has_playable_non_end {
                        2.0
                    } else if state.energy <= 0 {
                        // Still have 0-cost playable cards — strongly prefer playing them
                        -2.5
                    } else if lethal_incoming {
                        -8.0
                    } else {
                        -4.0 - 0.4 * f64::from(state.energy.min(5))
                    }
                }
                Action::UsePotion { slot: _, target } => {
                    // Be restrained with potions unless threatened or facing a big boss
                    let base = if lethal_incoming {
                        4.5
                    } else if ctx.unblocked_dmg >= state.hp / 2 {
                        1.5
                    } else if long_fight && state.turn <= 2 {
                        -0.2
                    } else {
                        -2.5
                    };
                    let target_bonus = target
                        .and_then(|t| state.monsters.get(t as usize).map(|m| (t, m)))
                        .map_or(0.0, |(t, m)| {
                            if m.hp > 0 {
                                0.3 * (f64::from(
                                    ctx.monster_incoming.get(t as usize).copied().unwrap_or(0),
                                ) / 20.0)
                            } else {
                                -4.0
                            }
                        });
                    base + target_bonus
                }
                Action::Select { answer } => {
                    let card_val = |spec: &crate::catalog::CardSpec| -> f64 {
                        if spec.is_status_curse {
                            -3.0
                        } else if spec.is_power {
                            3.0
                        } else if matches!(
                            spec.identity.id,
                            CardId::StrikeIronclad
                                | CardId::StrikeSilent
                                | CardId::StrikeDefect
                                | CardId::StrikeNecrobinder
                                | CardId::StrikeRegent
                                | CardId::StrikeFool
                        ) && spec.identity.upgrade == 0
                        {
                            0.5
                        } else if matches!(
                            spec.identity.id,
                            CardId::DefendIronclad
                                | CardId::DefendSilent
                                | CardId::DefendDefect
                                | CardId::DefendNecrobinder
                                | CardId::DefendRegent
                                | CardId::DefendFool
                        ) && spec.identity.upgrade == 0
                        {
                            0.6
                        } else {
                            1.2 + 0.5 * (spec.cost.clamp(0, 3) as f64)
                                + 0.6 * f64::from(spec.identity.upgrade.min(1))
                        }
                    };
                    if let Some(opt) = engine::selection_policy_cards_cached(
                        state,
                        catalog,
                        answer,
                        &mut sel_cache,
                    ) {
                        if opt.len == 0 {
                            0.0
                        } else {
                            let mut total = 0.0;
                            for card in opt.as_slice() {
                                if let Some(spec) = catalog.spec(card.atom) {
                                    let v = card_val(spec);
                                    total += match opt.polarity {
                                        engine::SelectionPolarity::Negative => 1.0 - v,
                                        engine::SelectionPolarity::Positive => v,
                                        engine::SelectionPolarity::Neutral => 0.5 * v,
                                    };
                                }
                            }
                            total
                        }
                    } else if let SelectionAnswer::CardUid(uid) = answer {
                        let Some((pile, card)) = find_card_by_uid(state, uid) else {
                            return 0.0;
                        };
                        let Some(spec) = catalog.spec(card.atom) else {
                            return 0.0;
                        };
                        let v = card_val(spec);
                        if pile == PileId::Hand { -v } else { v }
                    } else {
                        0.0
                    }
                }
                Action::Play {
                    uid,
                    target,
                    selection,
                } => {
                    let Some(card) = hand.iter().find(|c| c.uid == uid) else {
                        return -1.0;
                    };
                    let Some(spec) = catalog.spec(card.atom) else {
                        return -1.0;
                    };
                    if spec.is_status_curse {
                        return -3.0;
                    }
                    let sum = summaries.get(card.atom);
                    let live_cost =
                        engine::play::resolved_energy_cost(state, *card, spec).clamp(0, 5) as f64;
                    let tgt_monster = target.and_then(|t| state.monsters.get(t as usize));
                    let dmg = ctx.est_card_damage(sum, tgt_monster, state.energy);
                    let blk = ctx.est_card_block(sum);

                    let mut score = 0.0;

                    // 1. Lethal check! Killing all enemies wins immediately unless
                    // a death-spawn/revive/eruption continuation keeps combat alive (#4623).
                    let kills_target =
                        tgt_monster.is_some_and(|m| m.hp > 0 && dmg >= m.hp + m.block.max(0));
                    let kills_all = !ctx.has_death_continuation
                        && if sum.is_aoe {
                            state
                                .monsters
                                .iter()
                                .all(|m| m.hp <= 0 || dmg >= m.hp + m.block.max(0))
                        } else {
                            kills_target && ctx.alive_monsters == 1
                        };
                    if kills_all {
                        return 12.0;
                    }

                    // 2. Energy generation & Draw early in the turn (before spending energy!)
                    if sum.energy > 0 {
                        score += 3.2 + 1.2 * f64::from(sum.energy);
                    }
                    if sum.draw > 0 && state.energy > 0 {
                        score += 1.5 + 0.5 * f64::from(sum.draw.min(4));
                    }

                    // 3. Scaling Powers (high value early in long fights, unless facing lethal!)
                    if spec.is_power || sum.scaling {
                        let scaling_base = if long_fight {
                            if state.turn <= 4 { 4.8 } else { 3.0 }
                        } else if state.turn <= 2 {
                            3.0
                        } else {
                            1.5
                        };
                        score += if lethal_incoming {
                            scaling_base * 0.25
                        } else {
                            scaling_base
                        };
                    }

                    // 4. Block value — in A10 STS2, preventing 1 HP of incoming damage
                    // is worth ~2.5x dealing 1 damage because bosses have 5x player HP.
                    if blk > 0 {
                        let useful_blk = if ctx.keep_block {
                            blk
                        } else {
                            blk.min(ctx.unblocked_dmg)
                        };
                        if useful_blk > 0 {
                            let urgency = if lethal_incoming {
                                0.65
                            } else if ctx.unblocked_dmg >= 12 {
                                0.42
                            } else {
                                0.32
                            };
                            score += f64::from(useful_blk.min(45)) * urgency;
                            if lethal_incoming && blk > ctx.unblocked_dmg - state.hp {
                                score += 6.0;
                            }
                        } else {
                            // Excess block when no unblocked incoming damage remains:
                            // play Attacks/Powers/Utility first, but still prefer over EndTurn only lightly.
                            score -= 0.4;
                        }
                    }

                    // 5. Damage value & smart targeting
                    if dmg > 0 {
                        let dmg_weight = if lethal_incoming {
                            0.06
                        } else if ctx.unblocked_dmg >= 15 {
                            0.12
                        } else {
                            0.18
                        };
                        score += f64::from(dmg.min(80)) * dmg_weight;
                        if kills_target {
                            let tgt_inc = target
                                .and_then(|t| ctx.monster_incoming.get(t as usize).copied())
                                .unwrap_or(0);
                            score += 3.5 + 0.22 * f64::from(tgt_inc.min(40));
                        } else if let Some(m) = tgt_monster {
                            if m.hp <= 0 {
                                score -= 6.0;
                            } else {
                                let tgt_inc = target
                                    .and_then(|t| ctx.monster_incoming.get(t as usize).copied())
                                    .unwrap_or(0);
                                // Focus fire: small tiebreaker toward attacking/lower-HP/vulnerable targets
                                score += 0.015 * f64::from(tgt_inc.min(40));
                                score += 0.35 / (1.0 + f64::from(m.hp) / 40.0);
                                if m.powers.value(PowerId::Vulnerable) > 0 {
                                    score += 0.5;
                                }
                                if m.powers.value(PowerId::Intangible) > 0 {
                                    score -= 2.5;
                                }
                            }
                        }
                    }

                    // 6. Debuffs, Poison/Doom, Orbs, Stars, Heal
                    if sum.weak > 0 && ctx.unblocked_dmg >= 8 {
                        score += 2.2 + 0.09 * f64::from(ctx.unblocked_dmg.min(40));
                    }
                    if sum.vulnerable > 0 && any_hand_attack {
                        score += 2.2;
                    }
                    if sum.poison_doom > 0 {
                        score += 0.24
                            * f64::from(sum.poison_doom.min(30))
                            * if long_fight { 1.4 } else { 1.0 };
                    }
                    if sum.channels_orb || sum.evokes_orb {
                        score += 2.4;
                    }
                    if sum.gains_stars > 0 {
                        score += 1.0 * f64::from(sum.gains_stars.min(4));
                    }
                    if sum.heals && state.hp < state.max_hp {
                        score += 2.2;
                    }
                    if spec.identity.id == CardId::Charge && !lethal_incoming {
                        let draw = state.piles.get(PileId::Draw).as_slice();
                        if draw.len() >= 2 {
                            let low_value = draw
                                .iter()
                                .filter(|c| {
                                    catalog.spec(c.atom).is_some_and(|s| {
                                        s.is_status_curse
                                            || (s.identity.upgrade == 0
                                                && matches!(
                                                    s.identity.id,
                                                    CardId::StrikeIronclad
                                                        | CardId::StrikeSilent
                                                        | CardId::StrikeDefect
                                                        | CardId::StrikeNecrobinder
                                                        | CardId::StrikeRegent
                                                        | CardId::StrikeFool
                                                        | CardId::DefendIronclad
                                                        | CardId::DefendSilent
                                                        | CardId::DefendDefect
                                                        | CardId::DefendNecrobinder
                                                        | CardId::DefendRegent
                                                        | CardId::DefendFool
                                                ))
                                    })
                                })
                                .count();
                            score += if low_value >= 2 { 2.2 } else { 0.8 };
                        }
                    }

                    // 7. Zero-cost bonus & cost efficiency
                    if live_cost == 0.0 && !spec.x_cost {
                        score += 1.8;
                    } else {
                        score -= 0.15 * live_cost;
                    }

                    // 8. Inline discard/exhaust selection: prefer dropping statuses/curses/low-value cards
                    if let Some(sel_uid) = selection.get()
                        && let Some((_, sel_card)) = find_card_by_uid(state, sel_uid)
                        && let Some(sel_spec) = catalog.spec(sel_card.atom)
                    {
                        if sel_spec.is_status_curse {
                            score += 1.5;
                        } else if sel_spec.is_power {
                            score -= 1.5;
                        } else if sel_spec.strike_tag {
                            score += 0.3;
                        } else {
                            score -= 0.25 * (sel_spec.cost.clamp(0, 3) as f64);
                        }
                    }

                    score
                }
            }
        })();
    }
}

/// Fast tactical heuristic state value estimate in `[-1, 1]` matching
/// `search::reward` scale. Strictly observation-only.
fn heuristic_value(state: &HotState, ctx: &StateContext, initial_enemy_hp: i32) -> (f64, f64, f64) {
    let hp_frac = (f64::from(state.hp) / f64::from(state.max_hp.max(1))).clamp(0.0, 1.0);
    let enemy_frac =
        (f64::from(ctx.lifecycle_enemy_hp) / f64::from(initial_enemy_hp.max(1))).clamp(0.0, 1.0);
    let expected_hp_after =
        (f64::from(state.hp - ctx.unblocked_dmg) / f64::from(state.max_hp.max(1))).clamp(0.0, 1.0);
    let scaling_adv = 0.06 * f64::from(ctx.player_str.clamp(-10, 15))
        + 0.05 * f64::from(ctx.player_dex.clamp(-10, 15))
        + 0.08 * f64::from(state.powers.value(PowerId::Focus).clamp(-5, 10));
    let raw = 2.0 * (expected_hp_after - enemy_frac) + scaling_adv;
    let win_prob = 1.0 / (1.0 + (-raw * 1.8).exp());
    let est_hp = (0.5 * hp_frac + 0.5 * expected_hp_after).clamp(0.0, 1.0);
    let reward_est = win_prob * (0.5 + 0.5 * est_hp) + (1.0 - win_prob) * (-0.5 - 0.5 * enemy_frac);
    (reward_est.clamp(-1.0, 1.0), win_prob, est_hp)
}

impl IsmctsPolicy for HeuristicPolicy {
    fn uses_puct(&self) -> bool {
        self.config.use_puct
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

    fn evaluate(
        &self,
        state: &HotState,
        _know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
    ) -> Option<NodeEvaluation> {
        if !self.config.use_puct {
            return None;
        }
        // Fast path for huge combinatorial selections (e.g. 10k discard subsets)
        if actions.len() > 256 {
            let u = 1.0 / actions.len() as f32;
            return Some(NodeEvaluation {
                priors: vec![u; actions.len()],
                value: None,
                win_prob: None,
                final_hp_frac: None,
            });
        }
        let summaries = catalog.policy_summary();
        let ctx = StateContext::build(state, catalog);
        let logits = score_actions_heuristic(state, catalog, summaries, &ctx, actions);
        let mut priors = canonical_softmax(actions, &logits, self.config.prior_temp);
        // Mix in a small uniform exploration floor so PUCT never starves a combo move
        let eps = 0.08f32;
        let u = eps / actions.len().max(1) as f32;
        for p in &mut priors {
            *p = *p * (1.0 - eps) + u;
        }
        let (value, win_prob, final_hp_frac) = if self.config.leaf_value_weight > 0.0 {
            let (v, w, h) = heuristic_value(state, &ctx, initial_enemy_hp);
            (Some(v), Some(w), Some(h))
        } else {
            (None, None, None)
        };
        Some(NodeEvaluation {
            priors,
            value,
            win_prob,
            final_hp_frac,
        })
    }

    fn rollout_action(
        &self,
        state: &HotState,
        catalog: &Catalog,
        actions: &[Action],
        end_weight: f64,
        rng: &mut PolicyRng,
    ) -> Action {
        let n = actions.len();
        if n == 1 {
            return actions[0];
        }
        if n > 64 {
            return UniformPolicy.rollout_action(state, catalog, actions, end_weight, rng);
        }
        let summaries = catalog.policy_summary();
        let ctx = StateContext::build(state, catalog);
        let mut logits = [0.0f64; 64];
        score_actions_heuristic_into(state, catalog, summaries, &ctx, actions, &mut logits[..n]);
        let mut order = [0usize; 64];
        for (i, slot) in order.iter_mut().enumerate().take(n) {
            *slot = i;
        }
        order[..n].sort_unstable_by_key(|&i| action_sort_key(&actions[i]));
        let mut max_l = f64::NEG_INFINITY;
        for &i in &order[..n] {
            if logits[i] > max_l {
                max_l = logits[i];
            }
        }
        let inv_t = 1.0 / self.config.rollout_temp.max(1e-4);
        let mut exps = [0.0f64; 64];
        let mut sum = 0.0f64;
        for &i in &order[..n] {
            let e = ((logits[i] - max_l) * inv_t).clamp(-40.0, 0.0).exp();
            exps[i] = e;
            sum += e;
        }
        if sum <= 0.0 {
            return actions[order[rng.below(n)]];
        }
        let mut r = rng.unit() * sum;
        for &i in &order[..n] {
            r -= exps[i];
            if r < 0.0 {
                return actions[i];
            }
        }
        actions[order[n - 1]]
    }
}

// ============================================================================
// Phase 2: Strictly observation-only feature encoding & compact neural network
// ============================================================================

/// Strictly player-visible encoded combat state.
#[derive(Clone, Debug, PartialEq)]
pub struct EncodedState {
    pub dense: [f32; STATE_DENSE_DIM],
    pub hand_cards: Vec<u16>,
    /// Sorted multiset of draw-pile `CardId`s (zero hidden order!).
    pub draw_cards: Vec<u16>,
    /// Sorted multiset of discard-pile `CardId`s.
    pub discard_cards: Vec<u16>,
    /// Ascending `(PowerId, signed_log_amount)` pairs.
    pub player_powers: Vec<(u16, f32)>,
    /// Alive monster kinds.
    pub monster_kinds: Vec<u16>,
    /// Ascending `(PowerId, signed_log_amount)` pairs summed across alive monsters.
    pub monster_powers: Vec<(u16, f32)>,
    /// Owned relic IDs from `Catalog`.
    pub relics: Vec<u16>,
}

impl Default for EncodedState {
    fn default() -> Self {
        Self {
            dense: [0.0; STATE_DENSE_DIM],
            hand_cards: Vec::new(),
            draw_cards: Vec::new(),
            discard_cards: Vec::new(),
            player_powers: Vec::new(),
            monster_kinds: Vec::new(),
            monster_powers: Vec::new(),
            relics: Vec::new(),
        }
    }
}

/// Strictly player-visible encoded action.
#[derive(Clone, Debug, PartialEq)]
pub struct EncodedAction {
    pub dense: [f32; ACTION_DENSE_DIM],
    /// `CardId as i32` for `Play` / `Select(CardUid)`, else `-1`.
    pub card_id: i32,
    /// `CardId as i32` for inline `Play::selection`, else `-1`.
    pub select_card_id: i32,
    /// `PotionId as i32` for `UsePotion`, else `-1`.
    pub potion_id: i32,
    /// `MonsterKind as i32` for targeted actions, else `-1`.
    pub target_monster_kind: i32,
    /// Sorted `CardId as u16` list for multi-card `Action::Select` options
    /// (`multi_card_len >= 2`), mean-pooled in `v8` and `RolloutHead`.
    pub multi_card_ids: [u16; engine::MAX_POLICY_SELECT_CARDS],
    /// Number of valid entries in `multi_card_ids` (`0` for non-multi-card actions).
    pub multi_card_len: u8,
    /// `true` when `multi_card_ids` belongs to `select_card_id` (`Negative` polarity),
    /// `false` when it belongs to `card_id` (`Positive`/`Neutral` polarity).
    pub multi_is_negative: bool,
}

#[inline]
fn signed_log(v: i32) -> f32 {
    if v == 0 {
        0.0
    } else {
        (v.signum() as f32) * (1.0 + (v.abs() as f32)).ln()
    }
}

/// Encode a combat state and its legal actions into strictly player-visible
/// features (assuming unlimited potion holdback). Two worlds in the same
/// information set under `know` are guaranteed to produce bit-exact identical
/// `EncodedState` and per-action `EncodedAction`.
#[must_use]
pub fn encode_observation(
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    actions: &[Action],
    initial_enemy_hp: i32,
) -> (EncodedState, Vec<EncodedAction>) {
    encode_observation_with_holdback(
        state,
        know,
        catalog,
        summaries,
        actions,
        initial_enemy_hp,
        PotionHoldback::unlimited(),
        0,
    )
}

/// Encode a combat state and its legal actions with explicit [`PotionHoldback`]
/// and `drinks_used` context (`d[88..93]`) using the `v5`/`v6` encoder.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn encode_observation_with_holdback(
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    actions: &[Action],
    initial_enemy_hp: i32,
    holdback: PotionHoldback,
    drinks_used: u32,
) -> (EncodedState, Vec<EncodedAction>) {
    let mut enc_state = EncodedState::default();
    let mut enc_actions = Vec::with_capacity(actions.len());
    let mut mpower_acc = Vec::with_capacity(8);
    encode_observation_into(
        state,
        know,
        catalog,
        summaries,
        actions,
        initial_enemy_hp,
        holdback,
        drinks_used,
        false,
        &mut enc_state,
        &mut enc_actions,
        &mut mpower_acc,
    );
    (enc_state, enc_actions)
}

/// Encode a combat state and its legal actions with explicit [`PotionHoldback`]
/// using the `v7` encoder (polarity-aware `OptionIndex` card features +
/// `Soar`/`Flutter`/`HardToKill`/`Slippery` damage-cap previews).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn encode_observation_v7_with_holdback(
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    actions: &[Action],
    initial_enemy_hp: i32,
    holdback: PotionHoldback,
    drinks_used: u32,
) -> (EncodedState, Vec<EncodedAction>) {
    let mut enc_state = EncodedState::default();
    let mut enc_actions = Vec::with_capacity(actions.len());
    let mut mpower_acc = Vec::with_capacity(8);
    encode_observation_into(
        state,
        know,
        catalog,
        summaries,
        actions,
        initial_enemy_hp,
        holdback,
        drinks_used,
        true,
        &mut enc_state,
        &mut enc_actions,
        &mut mpower_acc,
    );
    (enc_state, enc_actions)
}

#[allow(clippy::too_many_arguments)]
fn encode_observation_into(
    state: &HotState,
    know: &DrawKnowledge,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    actions: &[Action],
    initial_enemy_hp: i32,
    holdback: PotionHoldback,
    drinks_used: u32,
    v7: bool,
    enc_state: &mut EncodedState,
    enc_actions: &mut Vec<EncodedAction>,
    mpower_acc: &mut Vec<(u16, i32)>,
) {
    let ctx = StateContext::build(state, catalog);
    let play_ctx = engine::play::EnergyCostContext::build(state);
    let mut d = [0.0f32; STATE_DENSE_DIM];

    // [0..8] Player vitals
    let max_hp = state.max_hp.max(1) as f32;
    d[0] = (state.hp as f32 / max_hp).clamp(0.0, 1.5);
    d[1] = (state.hp as f32 / 100.0).clamp(0.0, 3.0);
    d[2] = (max_hp / 100.0).clamp(0.0, 3.0);
    d[3] = (state.block.max(0) as f32 / 40.0).clamp(0.0, 5.0);
    d[4] = (f32::from(state.energy) / 6.0).clamp(0.0, 4.0);
    d[5] = (f32::from(state.stars) / 6.0).clamp(0.0, 4.0);
    d[6] = (f32::from(state.turn) / 15.0).clamp(0.0, 3.0);
    d[7] = if state.turn == 1 { 1.0 } else { 0.0 };

    // [8..16] Incoming threat
    d[8] = (ctx.incoming_dmg as f32 / 40.0).clamp(0.0, 5.0);
    d[9] = (ctx.unblocked_dmg as f32 / 40.0).clamp(0.0, 5.0);
    d[10] = if ctx.unblocked_dmg >= state.hp {
        1.0
    } else {
        0.0
    };
    d[11] = (ctx.unblocked_dmg as f32 / state.hp.max(1) as f32).clamp(0.0, 3.0);
    d[12] = (ctx.attacking_enemies as f32 / 4.0).clamp(0.0, 2.0);
    d[13] = (ctx.max_single_hit as f32 / 30.0).clamp(0.0, 4.0);
    d[14] = (ctx.incoming_hits as f32 / 8.0).clamp(0.0, 3.0);
    d[15] = if ctx.incoming_dmg == 0 { 1.0 } else { 0.0 };

    // [16..24] Pile sizes & DrawKnowledge
    let hand = state.piles.get(PileId::Hand).as_slice();
    let draw = state.piles.get(PileId::Draw).as_slice();
    let discard = state.piles.get(PileId::Discard).as_slice();
    let exhaust = state.piles.get(PileId::Exhaust).as_slice();
    d[16] = (hand.len() as f32 / 10.0).clamp(0.0, 2.0);
    d[17] = (draw.len() as f32 / 30.0).clamp(0.0, 3.0);
    d[18] = (discard.len() as f32 / 30.0).clamp(0.0, 3.0);
    d[19] = (exhaust.len() as f32 / 20.0).clamp(0.0, 3.0);
    d[20] = (know.top.len() as f32 / 5.0).clamp(0.0, 2.0);
    d[21] = (know.bottom.len() as f32 / 5.0).clamp(0.0, 2.0);
    if let Some(&top_uid) = know.top.first()
        && let Some(card) = draw.iter().find(|c| c.uid == top_uid)
        && let Some(spec) = catalog.spec(card.atom)
    {
        d[22] = if spec.is_attack { 1.0 } else { 0.0 };
        d[23] = if spec.is_skill || spec.is_power {
            1.0
        } else {
            0.0
        };
    }

    // [24..36] Hand composition (visible!)
    let mut playable_count = 0i32;
    let mut playable_attacks = 0i32;
    let mut playable_skills = 0i32;
    let mut playable_powers = 0i32;
    let mut zero_cost = 0i32;
    let mut hand_cost = 0i32;
    let mut hand_dmg_pot = 0i32;
    let mut hand_blk_pot = 0i32;
    let mut hand_draw_pot = 0i32;
    let mut hand_energy_pot = 0i32;
    let mut hand_status = 0i32;
    let mut hand_ethereal = 0i32;
    enc_state.hand_cards.clear();
    let hand_cards = &mut enc_state.hand_cards;

    for card in hand {
        if let Some(spec) = catalog.spec(card.atom) {
            hand_cards.push(spec.identity.id as u16);
            let sum = summaries.get(card.atom);
            let cost = engine::play::resolved_energy_cost_with_ctx(state, *card, spec, &play_ctx)
                .clamp(0, 6) as i32;
            if spec.is_status_curse {
                hand_status += 1;
            }
            if spec.ethereal {
                hand_ethereal += 1;
            }
            if spec.playable && (spec.x_cost || cost <= i32::from(state.energy)) {
                playable_count += 1;
                if spec.is_attack {
                    playable_attacks += 1;
                } else if spec.is_skill {
                    playable_skills += 1;
                } else if spec.is_power {
                    playable_powers += 1;
                }
                if cost == 0 && !spec.x_cost {
                    zero_cost += 1;
                }
                hand_cost += cost;
                hand_dmg_pot += ctx.est_card_damage(sum, None, state.energy);
                hand_blk_pot += ctx.est_card_block(sum);
                hand_draw_pot += sum.draw;
                hand_energy_pot += sum.energy;
            }
        }
    }
    d[24] = (playable_count as f32 / 8.0).clamp(0.0, 2.0);
    d[25] = (playable_attacks as f32 / 6.0).clamp(0.0, 2.0);
    d[26] = (playable_skills as f32 / 6.0).clamp(0.0, 2.0);
    d[27] = (playable_powers as f32 / 4.0).clamp(0.0, 2.0);
    d[28] = (zero_cost as f32 / 5.0).clamp(0.0, 2.0);
    d[29] = (hand_cost as f32 / 12.0).clamp(0.0, 3.0);
    d[30] = (hand_dmg_pot as f32 / 50.0).clamp(0.0, 4.0);
    d[31] = (hand_blk_pot as f32 / 40.0).clamp(0.0, 4.0);
    d[32] = (hand_draw_pot as f32 / 6.0).clamp(0.0, 3.0);
    d[33] = (hand_energy_pot as f32 / 4.0).clamp(0.0, 3.0);
    d[34] = (hand_status as f32 / 5.0).clamp(0.0, 2.0);
    d[35] = (hand_ethereal as f32 / 5.0).clamp(0.0, 2.0);

    // [36..44] Deck-wide & draw-pile multiset profile (strictly order-invariant!)
    enc_state.draw_cards.clear();
    enc_state.discard_cards.clear();
    let draw_cards = &mut enc_state.draw_cards;
    let discard_cards = &mut enc_state.discard_cards;
    let mut deck_attacks = 0i32;
    let mut deck_skills = 0i32;
    let mut deck_powers = 0i32;
    let mut deck_statuses = 0i32;
    let mut deck_cost_sum = 0i32;
    let mut draw_attacks = 0i32;
    let mut draw_blocks = 0i32;
    let deck_total = (hand.len() + draw.len() + discard.len()).max(1) as f32;

    for (pile_id, slice) in [
        (PileId::Hand, hand),
        (PileId::Draw, draw),
        (PileId::Discard, discard),
    ] {
        for card in slice {
            if let Some(spec) = catalog.spec(card.atom) {
                let cid = spec.identity.id as u16;
                if pile_id == PileId::Draw {
                    draw_cards.push(cid);
                    if spec.is_attack {
                        draw_attacks += 1;
                    }
                    if summaries.get(card.atom).base_block > 0 {
                        draw_blocks += 1;
                    }
                } else if pile_id == PileId::Discard {
                    discard_cards.push(cid);
                }
                if spec.is_attack {
                    deck_attacks += 1;
                } else if spec.is_skill {
                    deck_skills += 1;
                } else if spec.is_power {
                    deck_powers += 1;
                }
                if spec.is_status_curse {
                    deck_statuses += 1;
                }
                deck_cost_sum += spec.cost.clamp(0, 5) as i32;
            }
        }
    }
    // Sort draw & discard multisets so floating-point pooling is BIT-EXACT invariant!
    draw_cards.sort_unstable();
    discard_cards.sort_unstable();
    d[36] = (deck_total / 40.0).clamp(0.0, 3.0);
    d[37] = deck_attacks as f32 / deck_total;
    d[38] = deck_skills as f32 / deck_total;
    d[39] = deck_powers as f32 / deck_total;
    d[40] = deck_statuses as f32 / deck_total;
    d[41] = (deck_cost_sum as f32 / deck_total / 3.0).clamp(0.0, 2.0);
    let draw_denom = draw.len().max(1) as f32;
    d[42] = draw_attacks as f32 / draw_denom;
    d[43] = draw_blocks as f32 / draw_denom;

    // [44..52] Orbs & Potions
    let orbs = state.orbs.as_slice();
    let (mut n_light, mut n_frost, mut n_dark, mut n_plasma, mut n_glass) = (0, 0, 0, 0, 0);
    for orb in orbs {
        match orb.kind() {
            OrbKind::Lightning => n_light += 1,
            OrbKind::Frost => n_frost += 1,
            OrbKind::Dark => n_dark += 1,
            OrbKind::Plasma => n_plasma += 1,
            OrbKind::Glass => n_glass += 1,
        }
    }
    d[44] = f32::from(state.orbs.slots()) / 10.0;
    d[45] = orbs.len() as f32 / 10.0;
    d[46] = n_light as f32 / 5.0;
    d[47] = n_frost as f32 / 5.0;
    d[48] = n_dark as f32 / 5.0;
    d[49] = n_plasma as f32 / 3.0;
    d[50] = n_glass as f32 / 5.0;
    let potions_filled = state
        .fanouts
        .potion_slots()
        .iter()
        .filter(|p| p.is_some())
        .count();
    d[51] = (potions_filled as f32 / 5.0).clamp(0.0, 2.0);

    // [52..66] Enemy aggregates & enemy powers
    let mut enemy_str = 0i32;
    let mut enemy_poison_doom = 0i32;
    let mut enemy_vuln = 0i32;
    let mut enemy_weak = 0i32;
    let mut enemy_intang = 0i32;
    let mut enemy_art = 0i32;
    let mut enemy_thorns = 0i32;
    let mut enemy_ritual = 0i32;
    enc_state.monster_kinds.clear();
    let monster_kinds = &mut enc_state.monster_kinds;
    mpower_acc.clear();

    for m in state.monsters.iter() {
        if m.hp <= 0 {
            continue;
        }
        monster_kinds.push(m.kind as u16);
        enemy_str += m.powers.value(PowerId::Strength);
        enemy_poison_doom += m.powers.value(PowerId::Poison) + m.powers.value(PowerId::Doom);
        if m.powers.value(PowerId::Vulnerable) > 0 {
            enemy_vuln += 1;
        }
        if m.powers.value(PowerId::Weak) > 0 {
            enemy_weak += 1;
        }
        if m.powers.value(PowerId::Intangible) > 0 {
            enemy_intang += 1;
        }
        enemy_art += m.powers.value(PowerId::Artifact);
        if m.powers.value(PowerId::Thorns) > 0 {
            enemy_thorns += 1;
        }
        enemy_ritual += m.powers.value(PowerId::Ritual);
        for slot in m.powers.as_slice() {
            if slot.value != 0 {
                let k = slot.key as u16;
                if let Some(entry) = mpower_acc.iter_mut().find(|(ek, _)| *ek == k) {
                    entry.1 += slot.value;
                } else {
                    mpower_acc.push((k, slot.value));
                }
            }
        }
        if m.kind == MonsterKind::BygoneEffigy {
            let slow = m.bygone_effigy_slow();
            if slow > 0 {
                let k = PowerId::Slow as u16;
                if let Some(entry) = mpower_acc.iter_mut().find(|(ek, _)| *ek == k) {
                    entry.1 += slow;
                } else {
                    mpower_acc.push((k, slow));
                }
            }
        }
    }
    let alive_f = ctx.alive_monsters.max(1) as f32;
    d[52] = (ctx.alive_monsters as f32 / 5.0).clamp(0.0, 2.0);
    d[53] = (ctx.lifecycle_enemy_hp as f32 / 300.0).clamp(0.0, 4.0);
    d[54] = (ctx.lifecycle_enemy_hp as f32 / initial_enemy_hp.max(1) as f32).clamp(0.0, 2.0);
    d[55] = (ctx.total_enemy_block as f32 / 40.0).clamp(0.0, 4.0);
    d[56] = (ctx.max_enemy_hp as f32 / 300.0).clamp(0.0, 4.0);
    d[57] = (ctx.min_enemy_hp as f32 / 150.0).clamp(0.0, 4.0);
    d[58] = (enemy_str as f32 / 15.0).clamp(-2.0, 3.0);
    d[59] = (enemy_poison_doom as f32 / 40.0).clamp(0.0, 4.0);
    d[60] = enemy_vuln as f32 / alive_f;
    d[61] = enemy_weak as f32 / alive_f;
    d[62] = if enemy_intang > 0 { 1.0 } else { 0.0 };
    d[63] = (enemy_art as f32 / 5.0).clamp(0.0, 3.0);
    d[64] = if enemy_thorns > 0 { 1.0 } else { 0.0 };
    d[65] = (enemy_ritual as f32 / 5.0).clamp(0.0, 3.0);

    // [66..82] Key player powers
    let pw = |p: PowerId| state.powers.value(p);
    d[66] = signed_log(ctx.player_str) / 3.0;
    d[67] = signed_log(ctx.player_dex) / 3.0;
    d[68] = signed_log(pw(PowerId::Focus) + state.orbs.temp_focus()) / 3.0;
    d[69] = signed_log(pw(PowerId::Vulnerable)) / 3.0;
    d[70] = if ctx.player_weak { 1.0 } else { 0.0 };
    d[71] = if ctx.player_frail { 1.0 } else { 0.0 };
    d[72] = signed_log(pw(PowerId::Intangible)) / 2.0;
    d[73] = signed_log(pw(PowerId::Artifact)) / 2.0;
    d[74] = if pw(PowerId::Barricade) > 0 { 1.0 } else { 0.0 };
    d[75] = if pw(PowerId::Blur) > 0 { 1.0 } else { 0.0 };
    d[76] = signed_log(pw(PowerId::FeelNoPain)) / 3.0;
    d[77] = signed_log(pw(PowerId::DarkEmbrace)) / 2.0;
    d[78] = signed_log(pw(PowerId::DemonForm)) / 2.0;
    d[79] = if pw(PowerId::Corruption) > 0 {
        1.0
    } else {
        0.0
    };
    d[80] = signed_log(pw(PowerId::Afterimage)) / 2.0;
    d[81] = signed_log(ctx.player_vigor) / 3.0;

    // [82..88] Character one-hot
    if let Some(pool) = state.reward_card_pool {
        let idx = match pool {
            RewardPool::Ironclad => 82,
            RewardPool::Silent => 83,
            RewardPool::Defect => 84,
            RewardPool::Necrobinder => 85,
            RewardPool::Regent => 86,
            RewardPool::Fool => 87,
        };
        d[idx] = 1.0;
    }

    // [88..93] v4: Explicit potion holdback / allowance context (critical for MatchPlayerRemaining)
    let belt_slots = state.fanouts.potion_slots();
    let mut allowed_potions_now = 0usize;
    let drinks_allowed_more = holdback
        .max_drinks
        .map_or(u32::MAX, |max| max.saturating_sub(drinks_used));
    if drinks_allowed_more > 0 {
        for (slot_idx, slot) in belt_slots.iter().enumerate() {
            if slot.is_some() && (holdback.held_slots & (1u64 << slot_idx.min(63))) == 0 {
                allowed_potions_now += 1;
            }
        }
    }
    let effective_allowed = allowed_potions_now.min(drinks_allowed_more as usize);
    d[88] = (effective_allowed as f32 / 5.0).clamp(0.0, 2.0);
    d[89] = match holdback.max_drinks {
        None => 1.0,
        Some(_) => (drinks_allowed_more as f32 / 3.0).clamp(0.0, 1.0),
    };
    d[90] = if effective_allowed == 0 { 1.0 } else { 0.0 };
    d[91] = (potions_filled.saturating_sub(effective_allowed) as f32 / 5.0).clamp(0.0, 2.0);
    d[92] = if holdback.is_unlimited() { 0.0 } else { 1.0 };

    // [93..96] v4: Necrobinder Osty companion state
    if let Some(osty) = state.fanouts.pet().osty() {
        let ohp = osty.hp().max(0);
        let omax = osty.max_hp().max(1);
        d[93] = if ohp > 0 { 1.0 } else { 0.0 };
        d[94] = (ohp as f32 / 50.0).clamp(0.0, 4.0);
        d[95] = (ohp as f32 / omax as f32).clamp(0.0, 1.5);
    }

    // [96..101] v4: Fool arrows & melodies
    if let Some(arrows) = state.fanouts.fool_arrows() {
        let avail = arrows.slots.iter().filter(|s| s.is_available()).count();
        let impaled_total: usize = arrows
            .impaled
            .iter()
            .filter(|imp| imp.applied)
            .map(|imp| imp.arrows.len())
            .sum();
        d[96] = (avail as f32 / 4.0).clamp(0.0, 3.0);
        d[97] = (arrows.slots.len() as f32 / 4.0).clamp(0.0, 3.0);
        d[98] = (impaled_total as f32 / 6.0).clamp(0.0, 3.0);
    }
    let melody = state.fanouts.fool_melody();
    d[99] = (f32::from(melody.melody_cards_finished) / 5.0).clamp(0.0, 3.0);
    d[100] = (melody.finished.count_ones() as f32 / 3.0).clamp(0.0, 1.0);

    // [101..103] v4: Regent Sovereign Blade forge scaling + [105..107] hand/deck upgrades
    let mut max_blade_dmg = 0i32;
    let mut blade_in_hand = false;
    let mut hand_upgraded = 0i32;
    let mut deck_upgraded = 0i32;
    for (pile_id, slice) in [
        (PileId::Hand, hand),
        (PileId::Draw, draw),
        (PileId::Discard, discard),
    ] {
        for card in slice {
            if let Some(spec) = catalog.spec(card.atom) {
                if spec.identity.upgrade > 0 {
                    deck_upgraded += 1;
                    if pile_id == PileId::Hand {
                        hand_upgraded += 1;
                    }
                }
                if spec.identity.id == CardId::SovereignBlade {
                    let dmg = state
                        .card_states
                        .get_ref(card.uid)
                        .map_or(0, |cs| cs.damage_growth.max(0));
                    max_blade_dmg = max_blade_dmg.max(dmg);
                    if pile_id == PileId::Hand {
                        blade_in_hand = true;
                    }
                }
            }
        }
    }
    d[101] = (max_blade_dmg as f32 / 60.0).clamp(0.0, 4.0);
    d[102] = if blade_in_hand { 1.0 } else { 0.0 };

    // [103..105] v4: Dread Mode & active Dominion
    d[103] = if catalog.dread_run() { 1.0 } else { 0.0 };
    d[104] = state
        .fanouts
        .dominion()
        .map_or(0.0, |dom| (dom as u8) as f32 / 12.0);

    // [105..108] v4: Upgrade ratios & full-block reachability
    d[105] = hand_upgraded as f32 / (hand.len().max(1) as f32);
    d[106] = deck_upgraded as f32 / deck_total;
    d[107] = if ctx.unblocked_dmg > 0 && hand_blk_pot >= ctx.unblocked_dmg {
        1.0
    } else {
        0.0
    };

    // [108..120] v5: Engine-computed deterministic public-info EOT consequences (#4442)
    d[108] = (ctx.eot_block_gain as f32 / 30.0).clamp(0.0, 4.0);
    d[109] = (ctx.eot_live_incoming as f32 / 40.0).clamp(0.0, 5.0);
    d[110] = (ctx.eot_net_hp_loss as f32 / 40.0).clamp(0.0, 5.0);
    d[111] = (ctx.eot_net_hp_loss as f32 / state.hp.max(1) as f32).clamp(0.0, 3.0);
    d[112] = if ctx.eot_net_hp_loss >= state.hp {
        1.0
    } else {
        0.0
    };
    d[113] = (ctx.eot_hp_after as f32 / max_hp).clamp(0.0, 1.5);
    d[114] = (ctx.eot_self_dmg as f32 / 20.0).clamp(0.0, 3.0);
    d[115] = (ctx.eot_dot_kills as f32 / 4.0).clamp(0.0, 2.0);
    d[116] = if ctx.eot_all_die_to_dot { 1.0 } else { 0.0 };
    d[117] = (ctx.buffer_stacks as f32 / 3.0).clamp(0.0, 2.0);
    d[118] = if ctx.no_block { 1.0 } else { 0.0 };
    d[119] = (ctx.eot_orb_dmg as f32 / 30.0).clamp(0.0, 4.0);

    enc_state.dense = d;
    enc_state.player_powers.clear();
    enc_state.player_powers.extend(
        state
            .powers
            .as_slice()
            .iter()
            .filter(|s| s.value != 0)
            .map(|s| (s.key as u16, signed_log(s.value) / 3.0)),
    );
    enc_state.monster_powers.clear();
    enc_state
        .monster_powers
        .extend(mpower_acc.iter().map(|&(k, v)| (k, signed_log(v) / 3.0)));
    enc_state.monster_powers.sort_unstable_by_key(|&(k, _)| k);
    enc_state.relics.clear();
    enc_state
        .relics
        .extend(catalog.hooks().relics().iter().map(|r| *r as u16));

    // Per-action encoding
    let potion_slots = state.fanouts.potion_slots();
    let total_enemy_hp_f = ctx.total_enemy_hp.max(1) as f32;
    let has_playable_cards = actions.iter().any(|a| matches!(a, Action::Play { .. }));
    let mut sel_cache = engine::SelectionPolicyCache::default();
    enc_actions.clear();
    enc_actions.extend(actions.iter().map(|&action| {
        encode_single_action(
            state,
            catalog,
            summaries,
            &ctx,
            &play_ctx,
            hand,
            potion_slots,
            total_enemy_hp_f,
            has_playable_cards,
            action,
            v7,
            &mut sel_cache,
        )
    }));
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn encode_single_action(
    state: &HotState,
    catalog: &Catalog,
    summaries: &CatalogSummary,
    ctx: &StateContext,
    play_ctx: &engine::play::EnergyCostContext,
    hand: &[HotCard],
    potion_slots: &[Option<PotionId>],
    total_enemy_hp_f: f32,
    has_playable_cards: bool,
    action: Action,
    v7: bool,
    sel_cache: &mut engine::SelectionPolicyCache,
) -> EncodedAction {
    let mut a = [0.0f32; ACTION_DENSE_DIM];
    let mut card_id = -1i32;
    let mut select_card_id = -1i32;
    let mut potion_id = -1i32;
    let mut target_monster_kind = -1i32;
    let mut multi_card_ids = [0u16; engine::MAX_POLICY_SELECT_CARDS];
    let mut multi_card_len = 0u8;
    let mut multi_is_negative = false;

    match action {
        Action::EndTurn => {
            a[0] = 1.0;
            a[36] = (f32::from(state.energy) / 5.0).clamp(0.0, 2.0);
            a[37] = if has_playable_cards {
                (f32::from(state.energy.max(0)) + 0.5) / 5.0
            } else {
                0.0
            };
            // v5 [40..48]: deterministic EOT preview for EndTurn
            a[42] = (ctx.eot_net_hp_loss as f32 / 40.0).clamp(0.0, 5.0);
            a[44] = if ctx.eot_net_hp_loss < state.hp {
                1.0
            } else {
                0.0
            };
            a[46] = if ctx.eot_all_die_to_dot { 1.0 } else { 0.0 };
        }
        Action::Play {
            uid,
            target,
            selection,
        } => {
            a[1] = 1.0;
            if let Some(card) = hand.iter().find(|c| c.uid == uid)
                && let Some(spec) = catalog.spec(card.atom)
            {
                card_id = i32::from(spec.identity.id as u16);
                let sum = summaries.get(card.atom);
                let live_cost =
                    engine::play::resolved_energy_cost_with_ctx(state, *card, spec, play_ctx)
                        .clamp(0, 6);
                a[5] = live_cost as f32 / 4.0;
                a[6] = if live_cost == 0 && !spec.x_cost {
                    1.0
                } else {
                    0.0
                };
                a[7] = if spec.x_cost { 1.0 } else { 0.0 };
                a[8] = if spec.is_attack { 1.0 } else { 0.0 };
                a[9] = if spec.is_skill { 1.0 } else { 0.0 };
                a[10] = if spec.is_power { 1.0 } else { 0.0 };
                a[11] = if spec.is_status_curse { 1.0 } else { 0.0 };
                a[12] = if spec.exhausts { 1.0 } else { 0.0 };
                a[13] = if spec.ethereal { 1.0 } else { 0.0 };
                a[14] = if spec.retain { 1.0 } else { 0.0 };
                a[15] = if spec.identity.upgrade > 0 { 1.0 } else { 0.0 };
                a[16] = if sum.is_aoe { 1.0 } else { 0.0 };

                let tgt_m = target.and_then(|t| state.monsters.get(t as usize));
                let dmg = ctx.est_card_damage(sum, tgt_m, state.energy);
                let blk = ctx.est_card_block(sum);
                let useful_blk = if ctx.keep_block {
                    blk
                } else {
                    blk.min(ctx.unblocked_dmg)
                };
                let kills_target = tgt_m.is_some_and(|m| m.hp > 0 && dmg >= m.hp + m.block.max(0));
                let kills_all = !ctx.has_death_continuation
                    && if sum.is_aoe {
                        state
                            .monsters
                            .iter()
                            .all(|m| m.hp <= 0 || dmg >= m.hp + m.block.max(0))
                    } else {
                        kills_target && ctx.alive_monsters == 1
                    };

                a[17] = (dmg as f32 / 30.0).clamp(0.0, 5.0);
                a[18] = (sum.hits as f32 / 5.0).clamp(0.0, 3.0);
                a[19] = (blk as f32 / 25.0).clamp(0.0, 4.0);
                a[20] = (useful_blk as f32 / 25.0).clamp(0.0, 4.0);
                a[21] = if ctx.unblocked_dmg >= state.hp && blk > ctx.unblocked_dmg - state.hp {
                    1.0
                } else {
                    0.0
                };
                a[22] = if kills_target { 1.0 } else { 0.0 };
                a[23] = if kills_all { 1.0 } else { 0.0 };
                a[24] = (sum.draw as f32 / 4.0).clamp(0.0, 3.0);
                a[25] = (sum.energy as f32 / 3.0).clamp(0.0, 3.0);
                a[26] = if sum.scaling { 1.0 } else { 0.0 };
                a[27] = (sum.weak as f32 / 3.0).clamp(0.0, 2.0);
                a[28] = (sum.vulnerable as f32 / 3.0).clamp(0.0, 2.0);

                if let Some(t) = target
                    && let Some(m) = state.monsters.get(t as usize)
                {
                    target_monster_kind = i32::from(m.kind as u16);
                    a[29] = (m.hp.max(0) as f32 / 200.0).clamp(0.0, 4.0);
                    a[30] = (m.hp.max(0) as f32 / total_enemy_hp_f).clamp(0.0, 1.0);
                    a[31] = (m.block.max(0) as f32 / 30.0).clamp(0.0, 3.0);
                    a[32] = (ctx.monster_incoming.get(t as usize).copied().unwrap_or(0) as f32
                        / 30.0)
                        .clamp(0.0, 4.0);
                    a[33] = if m.powers.value(PowerId::Vulnerable) > 0 {
                        1.0
                    } else {
                        0.0
                    };
                    a[34] = if m.powers.value(PowerId::Intangible) > 0 {
                        1.0
                    } else {
                        0.0
                    };
                    a[35] = ((m.powers.value(PowerId::Poison) + m.powers.value(PowerId::Doom))
                        as f32
                        / 30.0)
                        .clamp(0.0, 3.0);
                }
                a[36] = ((i32::from(state.energy) - live_cost as i32).max(0) as f32 / 5.0)
                    .clamp(0.0, 2.0);
                a[38] = (sum.poison_doom as f32 / 15.0).clamp(0.0, 3.0);
                a[39] = if sum.channels_orb || sum.evokes_orb {
                    1.0
                } else {
                    0.0
                };

                if let Some(sel_uid) = selection.get()
                    && let Some((_, sel_card)) = find_card_by_uid(state, sel_uid)
                    && let Some(sel_spec) = catalog.spec(sel_card.atom)
                {
                    select_card_id = i32::from(sel_spec.identity.id as u16);
                }

                // v5 [40..48]: engine-computed deterministic consequences (#4442)
                let exact_dmg = ctx.exact_card_damage(state, *card, spec, sum, tgt_m, v7);
                let exact_blk = ctx.exact_card_block(state, *card, sum);
                a[40] = (exact_dmg as f32 / 30.0).clamp(0.0, 5.0);
                a[41] = (exact_blk as f32 / 25.0).clamp(0.0, 4.0);

                // Compute exact post-action EOT HP loss preview:
                // 1) Block delta (including Orichalcum trap if state.block == 0 and exact_blk > 0)
                let post_block = state.block.max(0).saturating_add(exact_blk);
                let post_eot_blk = if ctx.has_orichalcum && state.block <= 0 && exact_blk > 0 {
                    (ctx.eot_block_gain - 6).max(0)
                } else {
                    ctx.eot_block_gain
                };

                // 2) Enemy kills & Weak reduction on live (non-poison-dead) incoming attacks
                let mut post_live_inc = ctx.eot_live_incoming;
                let mut post_live_hits = ctx.eot_live_hits;
                let mut killed_attacker_dmg = 0i32;
                let mut alive_after_dot = 0i32;
                let extra_dot = sum.poison_doom.max(0);
                if sum.is_aoe {
                    for (mi, m) in state.monsters.iter().enumerate() {
                        if m.hp <= 0 {
                            continue;
                        }
                        let eff_d =
                            ctx.exact_card_damage_per_target(state, *card, spec, sum, Some(m), v7);
                        let hp_loss = (eff_d - m.block.max(0)).max(0);
                        let rem_hp = (m.hp - hp_loss).max(0);
                        let p_dead = mi < MAX_MONSTER_SLOTS && ctx.monster_poison_dead[mi];
                        let d_dead = mi < MAX_MONSTER_SLOTS && ctx.monster_dot_dead[mi];
                        let m_inc = if mi < MAX_MONSTER_SLOTS {
                            ctx.monster_incoming[mi]
                        } else {
                            0
                        };
                        let m_hits = if mi < MAX_MONSTER_SLOTS {
                            ctx.monster_hits[mi]
                        } else {
                            0
                        };
                        if rem_hp <= 0 {
                            if !p_dead && m_inc > 0 {
                                post_live_inc = (post_live_inc - m_inc).max(0);
                                post_live_hits = (post_live_hits - m_hits).max(0);
                                killed_attacker_dmg = killed_attacker_dmg.saturating_add(m_inc);
                            }
                        } else {
                            let m_dot = m.powers.value(PowerId::Poison).max(0)
                                + m.powers.value(PowerId::Doom).max(0)
                                + extra_dot;
                            if !(d_dead || m_dot >= rem_hp) {
                                alive_after_dot += 1;
                            }
                            if sum.weak > 0
                                && !p_dead
                                && m_inc > 0
                                && m.powers.value(PowerId::Weak) <= 0
                                && m.powers.value(PowerId::Artifact) <= 0
                            {
                                let red = if ctx.has_paper_krane {
                                    (m_inc * 2) / 5
                                } else {
                                    m_inc / 4
                                };
                                post_live_inc = (post_live_inc - red).max(0);
                            }
                        }
                    }
                } else {
                    for (mi, m) in state.monsters.iter().enumerate() {
                        if m.hp <= 0 {
                            continue;
                        }
                        let is_tgt = target.is_some_and(|t| usize::from(t) == mi);
                        let p_dead = mi < MAX_MONSTER_SLOTS && ctx.monster_poison_dead[mi];
                        let d_dead = mi < MAX_MONSTER_SLOTS && ctx.monster_dot_dead[mi];
                        if is_tgt {
                            let hp_loss = (exact_dmg - m.block.max(0)).max(0);
                            let rem_hp = (m.hp - hp_loss).max(0);
                            let m_inc = if mi < MAX_MONSTER_SLOTS {
                                ctx.monster_incoming[mi]
                            } else {
                                0
                            };
                            let m_hits = if mi < MAX_MONSTER_SLOTS {
                                ctx.monster_hits[mi]
                            } else {
                                0
                            };
                            if rem_hp <= 0 {
                                if !p_dead && m_inc > 0 {
                                    post_live_inc = (post_live_inc - m_inc).max(0);
                                    post_live_hits = (post_live_hits - m_hits).max(0);
                                    killed_attacker_dmg = killed_attacker_dmg.saturating_add(m_inc);
                                }
                            } else {
                                let m_dot = m.powers.value(PowerId::Poison).max(0)
                                    + m.powers.value(PowerId::Doom).max(0)
                                    + extra_dot;
                                if !(d_dead || m_dot >= rem_hp) {
                                    alive_after_dot += 1;
                                }
                                if sum.weak > 0
                                    && !p_dead
                                    && m_inc > 0
                                    && m.powers.value(PowerId::Weak) <= 0
                                    && m.powers.value(PowerId::Artifact) <= 0
                                {
                                    let red = if ctx.has_paper_krane {
                                        (m_inc * 2) / 5
                                    } else {
                                        m_inc / 4
                                    };
                                    post_live_inc = (post_live_inc - red).max(0);
                                }
                            }
                        } else if !d_dead {
                            alive_after_dot += 1;
                        }
                    }
                }
                let wins_fight_incl_dot =
                    ctx.alive_monsters > 0 && alive_after_dot == 0 && !ctx.has_death_continuation;
                let post_max_hit = if post_live_hits > 0 {
                    ctx.eot_max_live_hit.min(post_live_inc)
                } else {
                    0
                };
                let post_eot_loss = if wins_fight_incl_dot && post_live_inc == 0 {
                    0
                } else {
                    StateContext::compute_eot_hp_loss(
                        post_block,
                        post_eot_blk,
                        post_live_inc,
                        post_live_hits,
                        post_max_hit,
                        ctx.eot_self_dmg,
                        ctx.osty_hp,
                        ctx.buffer_stacks,
                        ctx.has_tungsten_rod,
                        ctx.player_intangible,
                    )
                };
                let hp_saved = ctx.eot_net_hp_loss - post_eot_loss;
                let overblock_waste = if !ctx.keep_block && exact_blk > 0 {
                    let eff_threat = if ctx.player_intangible {
                        post_live_hits
                    } else {
                        post_live_inc
                    }
                    .saturating_add(ctx.eot_self_dmg);
                    let blk_before = state.block.max(0).saturating_add(post_eot_blk);
                    let needed = (eff_threat - blk_before).max(0);
                    (exact_blk - needed).max(0)
                } else {
                    0
                };

                a[42] = (post_eot_loss as f32 / 40.0).clamp(0.0, 5.0);
                a[43] = (hp_saved as f32 / 30.0).clamp(-2.0, 4.0);
                a[44] = if post_eot_loss < state.hp { 1.0 } else { 0.0 };
                a[45] = (killed_attacker_dmg as f32 / 30.0).clamp(0.0, 4.0);
                a[46] = if wins_fight_incl_dot { 1.0 } else { 0.0 };
                a[47] = (overblock_waste as f32 / 25.0).clamp(0.0, 4.0);
            }
        }
        Action::UsePotion { slot, target } => {
            a[2] = 1.0;
            if let Some(Some(pid)) = potion_slots.get(usize::from(slot)) {
                potion_id = i32::from(*pid as u16);
            }
            if let Some(t) = target
                && let Some(m) = state.monsters.get(t as usize)
            {
                target_monster_kind = i32::from(m.kind as u16);
                a[29] = (m.hp.max(0) as f32 / 200.0).clamp(0.0, 4.0);
                a[30] = (m.hp.max(0) as f32 / total_enemy_hp_f).clamp(0.0, 1.0);
                a[32] = (ctx.monster_incoming.get(t as usize).copied().unwrap_or(0) as f32 / 30.0)
                    .clamp(0.0, 4.0);
            }
            a[42] = (ctx.eot_net_hp_loss as f32 / 40.0).clamp(0.0, 5.0);
            a[44] = if ctx.eot_net_hp_loss < state.hp {
                1.0
            } else {
                0.0
            };
            a[46] = if ctx.eot_all_die_to_dot { 1.0 } else { 0.0 };
        }
        Action::Select { answer } => {
            if v7 {
                if let Some(opt) =
                    engine::selection_policy_cards_cached(state, catalog, answer, sel_cache)
                    && opt.len > 0
                {
                    let cards = opt.as_slice();
                    let mut n_valid = 0u32;
                    let mut cost_sum = 0.0f32;
                    let mut atk_sum = 0.0f32;
                    let mut skl_sum = 0.0f32;
                    let mut pwr_sum = 0.0f32;
                    let mut st_sum = 0.0f32;
                    let mut exh_sum = 0.0f32;
                    let mut eth_sum = 0.0f32;
                    let mut ret_sum = 0.0f32;
                    let mut upg_sum = 0.0f32;
                    let mut dmg_sum = 0.0f32;
                    let mut blk_sum = 0.0f32;
                    let mut draw_sum = 0.0f32;
                    let mut energy_sum = 0.0f32;
                    let mut scaling_sum = 0.0f32;
                    let mut weak_sum = 0.0f32;
                    let mut vuln_sum = 0.0f32;
                    let mut salient_key = (false, false, false, i64::MIN, -1i32);
                    let mut salient_cid = -1i32;
                    let mut ids_len = 0usize;
                    for card in cards {
                        if let Some(spec) = catalog.spec(card.atom) {
                            let sum = summaries.get(card.atom);
                            let cid = spec.identity.id as u16;
                            let cid_i32 = i32::from(cid);
                            if ids_len < multi_card_ids.len() {
                                multi_card_ids[ids_len] = cid;
                                ids_len += 1;
                            }
                            let key = (
                                !spec.is_status_curse,
                                spec.is_power,
                                spec.identity.upgrade > 0,
                                spec.cost,
                                cid_i32,
                            );
                            if n_valid == 0 || key > salient_key {
                                salient_key = key;
                                salient_cid = cid_i32;
                            }
                            cost_sum += spec.cost.clamp(0, 6) as f32 / 4.0;
                            if spec.is_attack {
                                atk_sum += 1.0;
                            }
                            if spec.is_skill {
                                skl_sum += 1.0;
                            }
                            if spec.is_power {
                                pwr_sum += 1.0;
                            }
                            if spec.is_status_curse {
                                st_sum += 1.0;
                            }
                            if spec.exhausts {
                                exh_sum += 0.5;
                            }
                            if spec.ethereal {
                                eth_sum += 0.5;
                            }
                            if spec.retain {
                                ret_sum += 1.0;
                            }
                            if spec.identity.upgrade > 0 {
                                upg_sum += 1.0;
                            }
                            dmg_sum += (sum.base_damage.max(0) * sum.hits.max(1)) as f32;
                            blk_sum += sum.base_block.max(0) as f32;
                            draw_sum += sum.draw.max(0) as f32;
                            energy_sum += sum.energy.max(0) as f32;
                            if sum.scaling {
                                scaling_sum += 1.0;
                            }
                            weak_sum += sum.weak.max(0) as f32;
                            vuln_sum += sum.vulnerable.max(0) as f32;
                            n_valid += 1;
                        }
                    }
                    if n_valid > 0 {
                        let inv = 1.0 / (n_valid as f32);
                        a[3] = 1.0;
                        // Encode selected-card cardinality in `a[36]` so
                        // distinct copy counts (e.g. `{Defend}` vs `{Defend,
                        // Defend}`) are always distinguishable in `EntityObs`.
                        a[36] = (f32::from(opt.total_len) / 5.0).clamp(0.0, 2.0);
                        a[37] = if opt.pile == PileId::Hand { 1.0 } else { 0.0 };
                        if ids_len > 1 {
                            multi_card_ids[..ids_len].sort_unstable();
                            multi_card_len = ids_len as u8;
                        }
                        let (sign, is_neg) = match opt.polarity {
                            engine::SelectionPolarity::Negative => (-1.0f32, true),
                            engine::SelectionPolarity::Positive
                            | engine::SelectionPolarity::Neutral => (1.0f32, false),
                        };
                        if is_neg {
                            // Exhaust/discard/transform: route card(s) through
                            // `select_card_id` (`RolloutHead::sel_b`) and sign-align
                            // card quality features so curses/statuses/weak cards
                            // score positive.
                            select_card_id = salient_cid;
                            multi_is_negative = true;
                            a[38] = 1.0;
                            a[12] = exh_sum * inv;
                            a[13] = eth_sum * inv;
                        } else {
                            // Upgrade/fetch/copy/generated modal: route card(s) through
                            // `card_id` (`RolloutHead::card_b`) with positive features.
                            card_id = salient_cid;
                            multi_is_negative = false;
                            if opt.polarity == engine::SelectionPolarity::Positive {
                                a[39] = 1.0;
                            }
                        }
                        a[5] = sign * (cost_sum * inv);
                        a[8] = sign * (atk_sum * inv);
                        a[9] = sign * (skl_sum * inv);
                        a[10] = sign * (pwr_sum * inv);
                        a[11] = -sign * (st_sum * inv);
                        a[14] = sign * (ret_sum * inv);
                        a[15] = sign * (upg_sum * inv);
                        a[17] = sign * ((dmg_sum * inv) / 30.0).clamp(0.0, 5.0);
                        a[19] = sign * ((blk_sum * inv) / 25.0).clamp(0.0, 4.0);
                        a[24] = sign * ((draw_sum * inv) / 4.0).clamp(0.0, 3.0);
                        a[25] = sign * ((energy_sum * inv) / 3.0).clamp(0.0, 3.0);
                        a[26] = sign * (scaling_sum * inv);
                        a[27] = sign * ((weak_sum * inv) / 3.0).clamp(0.0, 2.0);
                        a[28] = sign * ((vuln_sum * inv) / 3.0).clamp(0.0, 2.0);
                    } else if let SelectionAnswer::OptionIndex(idx) = answer {
                        a[4] = 1.0;
                        a[36] = (idx as f32 / 5.0).clamp(0.0, 2.0);
                    } else {
                        a[3] = 1.0;
                    }
                } else if let SelectionAnswer::OptionIndex(idx) = answer {
                    a[4] = 1.0;
                    a[36] = (idx as f32 / 5.0).clamp(0.0, 2.0);
                } else {
                    a[3] = 1.0;
                }
            } else {
                match answer {
                    SelectionAnswer::CardUid(uid) => {
                        a[3] = 1.0;
                        if let Some((pile, card)) = find_card_by_uid(state, uid)
                            && let Some(spec) = catalog.spec(card.atom)
                        {
                            card_id = i32::from(spec.identity.id as u16);
                            a[5] = spec.cost.clamp(0, 6) as f32 / 4.0;
                            a[8] = if spec.is_attack { 1.0 } else { 0.0 };
                            a[9] = if spec.is_skill { 1.0 } else { 0.0 };
                            a[10] = if spec.is_power { 1.0 } else { 0.0 };
                            a[11] = if spec.is_status_curse { 1.0 } else { 0.0 };
                            a[15] = if spec.identity.upgrade > 0 { 1.0 } else { 0.0 };
                            a[37] = if pile == PileId::Hand { 1.0 } else { 0.0 };
                        }
                    }
                    SelectionAnswer::OptionIndex(idx) => {
                        a[4] = 1.0;
                        a[36] = (idx as f32 / 5.0).clamp(0.0, 2.0);
                    }
                }
            }
            a[42] = (ctx.eot_net_hp_loss as f32 / 40.0).clamp(0.0, 5.0);
            a[44] = if ctx.eot_net_hp_loss < state.hp {
                1.0
            } else {
                0.0
            };
            a[46] = if ctx.eot_all_die_to_dot { 1.0 } else { 0.0 };
        }
    }

    EncodedAction {
        dense: a,
        card_id,
        select_card_id,
        potion_id,
        target_monster_kind,
        multi_card_ids,
        multi_card_len,
        multi_is_negative,
    }
}

// ============================================================================
// Compact Pure-Rust Neural Policy + Value Network
// ============================================================================

/// Context feature dimension for the zero-alloc learned rollout head:
/// 12 combat scalars + 6 character one-hot flags (strictly player-visible).
pub const ROLLOUT_CTX_DIM: usize = 18;

/// Optional ultra-fast zero-alloc learned rollout scorer (`spire-mentor` style):
/// context-modulated linear action weights (`w_base + ctx * w_ctx`) plus
/// per-card, selection-card, potion, and target-monster biases (~4.3k floats).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RolloutHead {
    pub ctx_dim: usize,
    pub w_base: Vec<f32>, // [ACTION_DENSE_DIM]
    pub w_ctx: Vec<f32>,  // [ctx_dim * ACTION_DENSE_DIM]
    pub card_b: Vec<f32>, // [card_vocab * 3] (base, urgent_dmg, early_turn)
    pub sel_b: Vec<f32>,  // [card_vocab]
    pub pot_b: Vec<f32>,  // [potion_vocab * 3] (base, urgent_dmg, lethal)
    pub tgt_b: Vec<f32>,  // [monster_vocab]
}

/// Serializable compact weights for the DeepSets + Residual MLP + Per-Action
/// Policy & Value Network.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NeuralWeights {
    pub version: u32,
    /// Optional character tag for per-character specialist weights (e.g. `"IRONCLAD"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character: Option<String>,
    pub state_dense_dim: usize,
    pub action_dense_dim: usize,
    pub card_emb_dim: usize,
    pub aux_emb_dim: usize,
    pub state_hidden: usize,
    pub action_hidden: usize,
    /// Optional dedicated dense-only value trunk width (version 2+).
    /// When `0`, the value head reads `state_hidden` directly (version 1).
    #[serde(default)]
    pub val_hidden: usize,
    pub card_vocab: usize,
    pub power_vocab: usize,
    pub monster_vocab: usize,
    pub relic_vocab: usize,
    pub potion_vocab: usize,

    // Flattened row-major weight arrays:
    pub card_emb: Vec<f32>,    // [card_vocab * card_emb_dim]
    pub power_emb: Vec<f32>,   // [power_vocab * aux_emb_dim]
    pub monster_emb: Vec<f32>, // [monster_vocab * aux_emb_dim]
    pub relic_emb: Vec<f32>,   // [relic_vocab * aux_emb_dim]
    pub potion_emb: Vec<f32>,  // [potion_vocab * aux_emb_dim]

    pub state_fc1_w: Vec<f32>, // [state_hidden * state_in_dim]
    pub state_fc1_b: Vec<f32>, // [state_hidden]
    pub state_fc2_w: Vec<f32>, // [state_hidden * state_hidden]
    pub state_fc2_b: Vec<f32>, // [state_hidden]

    /// Dedicated seed-fingerprint-free dense value trunk (reads ONLY `state_dense_dim`).
    #[serde(default)]
    pub val_fc1_w: Vec<f32>, // [val_hidden * state_dense_dim]
    #[serde(default)]
    pub val_fc1_b: Vec<f32>, // [val_hidden]
    #[serde(default)]
    pub val_fc2_w: Vec<f32>, // [val_hidden * val_hidden]
    #[serde(default)]
    pub val_fc2_b: Vec<f32>, // [val_hidden]

    pub value_w: Vec<f32>, // [3 * (val_hidden if > 0 else state_hidden)]
    pub value_b: Vec<f32>, // [3]

    pub act_state_w: Vec<f32>, // [action_hidden * state_hidden]
    pub act_feat_w: Vec<f32>,  // [action_hidden * act_in_dim]
    pub act_b: Vec<f32>,       // [action_hidden]
    pub act_out_w: Vec<f32>,   // [action_hidden]
    pub act_out_b: f32,
    /// Cross-action DeepSets refinement weights (`version >= 6`, #4435):
    /// `act_pool = [mean(act_h), max(act_h)]` (len `2 * action_hidden`),
    /// `ctx_proj = act_ctx_w @ act_pool + act_pool_b` (len `action_hidden`),
    /// `mid[a] = ReLU(act_self_w @ act_h[a] + ctx_proj)` (len `action_hidden`),
    /// `logit[a] = act_out_w · act_h[a] + act_pool_out_w · mid[a] + act_out_b`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub act_self_w: Vec<f32>, // [action_hidden * action_hidden]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub act_ctx_w: Vec<f32>, // [action_hidden * (2 * action_hidden)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub act_pool_b: Vec<f32>, // [action_hidden]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub act_pool_out_w: Vec<f32>, // [action_hidden]
    /// Optional zero-alloc learned rollout head for `NeuralRolloutKind::FastLearned`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout_head: Option<RolloutHead>,
}

impl NeuralWeights {
    #[must_use]
    pub fn state_in_dim(&self) -> usize {
        self.state_dense_dim + 3 * self.card_emb_dim + 4 * self.aux_emb_dim
    }

    #[must_use]
    pub fn act_in_dim(&self) -> usize {
        self.action_dense_dim + 2 * self.card_emb_dim + 2 * self.aux_emb_dim
    }

    /// Input width for the dedicated value trunk (`val_hidden > 0`):
    /// - v2: dense combat scalars only (`state_dense_dim`).
    /// - v3-v5: dense scalars + hand/draw/discard cards + player/monster powers +
    ///   monster kinds (`state_in_dim() - aux_emb_dim`, excluding `relic_emb`
    ///   to avoid run-fingerprint memorization).
    /// - v6+: v5 inputs plus pooled legal-action summary `[mean(act_h), max(act_h)]`
    ///   (`2 * action_hidden`), so value evaluation sees available lethal/block lines.
    #[must_use]
    pub fn val_in_dim(&self) -> usize {
        if self.version >= 6 {
            (self.state_in_dim() - self.aux_emb_dim) + 2 * self.action_hidden
        } else if self.version >= 3 {
            self.state_in_dim() - self.aux_emb_dim
        } else {
            self.state_dense_dim
        }
    }

    /// Validate all tensor shapes match the declared dimensions.
    pub fn validate(&self) -> Result<(), String> {
        let expected_dense = if self.version >= 5 {
            STATE_DENSE_DIM
        } else if self.version == 4 {
            V4_STATE_DENSE_DIM
        } else {
            LEGACY_STATE_DENSE_DIM
        };
        if self.state_dense_dim != expected_dense {
            return Err(format!(
                "state_dense_dim {} != expected {expected_dense} for version {}",
                self.state_dense_dim, self.version
            ));
        }
        let expected_act = if self.version >= 5 {
            ACTION_DENSE_DIM
        } else {
            V4_ACTION_DENSE_DIM
        };
        if self.action_dense_dim != expected_act {
            return Err(format!(
                "action_dense_dim {} != expected {expected_act} for version {}",
                self.action_dense_dim, self.version
            ));
        }
        let check = |name: &str, got: usize, want: usize| -> Result<(), String> {
            if got != want {
                Err(format!("{name}: len {got} != expected {want}"))
            } else {
                Ok(())
            }
        };
        check(
            "card_emb",
            self.card_emb.len(),
            self.card_vocab * self.card_emb_dim,
        )?;
        check(
            "power_emb",
            self.power_emb.len(),
            self.power_vocab * self.aux_emb_dim,
        )?;
        check(
            "monster_emb",
            self.monster_emb.len(),
            self.monster_vocab * self.aux_emb_dim,
        )?;
        check(
            "relic_emb",
            self.relic_emb.len(),
            self.relic_vocab * self.aux_emb_dim,
        )?;
        check(
            "potion_emb",
            self.potion_emb.len(),
            self.potion_vocab * self.aux_emb_dim,
        )?;
        let sin = self.state_in_dim();
        let ain = self.act_in_dim();
        let sh = self.state_hidden;
        let ah = self.action_hidden;
        check("state_fc1_w", self.state_fc1_w.len(), sh * sin)?;
        check("state_fc1_b", self.state_fc1_b.len(), sh)?;
        check("state_fc2_w", self.state_fc2_w.len(), sh * sh)?;
        check("state_fc2_b", self.state_fc2_b.len(), sh)?;
        let vh = self.val_hidden;
        if vh > 0 {
            let vin = self.val_in_dim();
            check("val_fc1_w", self.val_fc1_w.len(), vh * vin)?;
            check("val_fc1_b", self.val_fc1_b.len(), vh)?;
            check("val_fc2_w", self.val_fc2_w.len(), vh * vh)?;
            check("val_fc2_b", self.val_fc2_b.len(), vh)?;
            check("value_w", self.value_w.len(), 3 * vh)?;
        } else {
            check("value_w", self.value_w.len(), 3 * sh)?;
        }
        check("value_b", self.value_b.len(), 3)?;
        check("act_state_w", self.act_state_w.len(), ah * sh)?;
        check("act_feat_w", self.act_feat_w.len(), ah * ain)?;
        check("act_b", self.act_b.len(), ah)?;
        check("act_out_w", self.act_out_w.len(), ah)?;
        if self.version >= 6 {
            check("act_self_w", self.act_self_w.len(), ah * ah)?;
            check("act_ctx_w", self.act_ctx_w.len(), ah * (2 * ah))?;
            check("act_pool_b", self.act_pool_b.len(), ah)?;
            check("act_pool_out_w", self.act_pool_out_w.len(), ah)?;
        }
        if let Some(rh) = &self.rollout_head {
            if rh.ctx_dim != ROLLOUT_CTX_DIM {
                return Err(format!(
                    "rollout_head.ctx_dim {} != expected {ROLLOUT_CTX_DIM}",
                    rh.ctx_dim
                ));
            }
            check(
                "rollout_head.w_base",
                rh.w_base.len(),
                self.action_dense_dim,
            )?;
            check(
                "rollout_head.w_ctx",
                rh.w_ctx.len(),
                ROLLOUT_CTX_DIM * self.action_dense_dim,
            )?;
            check("rollout_head.card_b", rh.card_b.len(), self.card_vocab * 3)?;
            check("rollout_head.sel_b", rh.sel_b.len(), self.card_vocab)?;
            check("rollout_head.pot_b", rh.pot_b.len(), self.potion_vocab * 3)?;
            check("rollout_head.tgt_b", rh.tgt_b.len(), self.monster_vocab)?;
        }
        Ok(())
    }

    /// Deterministic small non-zero weights for unit / invariance testing.
    #[must_use]
    pub fn dummy_for_test() -> Self {
        let card_emb_dim = 16;
        let aux_emb_dim = 8;
        let state_hidden = 64;
        let action_hidden = 32;
        let val_hidden = 32;
        let card_vocab = CardId::COUNT;
        let power_vocab = PowerId::COUNT;
        let monster_vocab = MonsterKind::COUNT;
        let relic_vocab = RelicId::COUNT;
        let potion_vocab = PotionId::COUNT;
        let sin = LEGACY_STATE_DENSE_DIM + 3 * card_emb_dim + 4 * aux_emb_dim;
        let ain = V4_ACTION_DENSE_DIM + 2 * card_emb_dim + 2 * aux_emb_dim;
        let fill = |n: usize, salt: u64| -> Vec<f32> {
            (0..n)
                .map(|i| {
                    let mut z = (i as u64)
                        .wrapping_add(salt)
                        .wrapping_mul(0x9e37_79b9_7f4a_7c15);
                    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                    let u = ((z >> 40) as f32) / ((1u32 << 24) as f32);
                    (u - 0.5) * 0.1
                })
                .collect()
        };
        Self {
            version: 2,
            character: None,
            state_dense_dim: LEGACY_STATE_DENSE_DIM,
            action_dense_dim: V4_ACTION_DENSE_DIM,
            card_emb_dim,
            aux_emb_dim,
            state_hidden,
            action_hidden,
            val_hidden,
            card_vocab,
            power_vocab,
            monster_vocab,
            relic_vocab,
            potion_vocab,
            card_emb: fill(card_vocab * card_emb_dim, 1),
            power_emb: fill(power_vocab * aux_emb_dim, 2),
            monster_emb: fill(monster_vocab * aux_emb_dim, 3),
            relic_emb: fill(relic_vocab * aux_emb_dim, 4),
            potion_emb: fill(potion_vocab * aux_emb_dim, 5),
            state_fc1_w: fill(state_hidden * sin, 6),
            state_fc1_b: fill(state_hidden, 7),
            state_fc2_w: fill(state_hidden * state_hidden, 8),
            state_fc2_b: fill(state_hidden, 9),
            val_fc1_w: fill(val_hidden * LEGACY_STATE_DENSE_DIM, 15),
            val_fc1_b: fill(val_hidden, 16),
            val_fc2_w: fill(val_hidden * val_hidden, 17),
            val_fc2_b: fill(val_hidden, 18),
            value_w: fill(3 * val_hidden, 10),
            value_b: vec![0.0, 0.0, 0.0],
            act_state_w: fill(action_hidden * state_hidden, 11),
            act_feat_w: fill(action_hidden * ain, 12),
            act_b: fill(action_hidden, 13),
            act_out_w: fill(action_hidden, 14),
            act_out_b: 0.0,
            act_self_w: Vec::new(),
            act_ctx_w: Vec::new(),
            act_pool_b: Vec::new(),
            act_pool_out_w: Vec::new(),
            rollout_head: None,
        }
    }

    /// Small deterministic `version: 4` (108-dim state, 40-dim action, dedicated value trunk)
    /// weights for tests.
    #[must_use]
    pub fn dummy_v4_for_test() -> Self {
        let mut w = Self::dummy_for_test();
        let sin = V4_STATE_DENSE_DIM + 3 * w.card_emb_dim + 4 * w.aux_emb_dim;
        let vin = V4_STATE_DENSE_DIM + 3 * w.card_emb_dim + 3 * w.aux_emb_dim;
        w.version = 4;
        w.state_dense_dim = V4_STATE_DENSE_DIM;
        w.action_dense_dim = V4_ACTION_DENSE_DIM;
        w.state_fc1_w.resize(w.state_hidden * sin, 0.01);
        w.val_fc1_w.resize(w.val_hidden * vin, -0.01);
        w
    }

    /// Small deterministic `version: 5` (120-dim state, 48-dim action, dedicated value trunk)
    /// weights for tests (#4442).
    #[must_use]
    pub fn dummy_v5_for_test() -> Self {
        let mut w = Self::dummy_v4_for_test();
        let sin = STATE_DENSE_DIM + 3 * w.card_emb_dim + 4 * w.aux_emb_dim;
        let vin = STATE_DENSE_DIM + 3 * w.card_emb_dim + 3 * w.aux_emb_dim;
        let ain = ACTION_DENSE_DIM + 2 * w.card_emb_dim + 2 * w.aux_emb_dim;
        w.version = 5;
        w.state_dense_dim = STATE_DENSE_DIM;
        w.action_dense_dim = ACTION_DENSE_DIM;
        w.state_fc1_w.resize(w.state_hidden * sin, 0.01);
        w.val_fc1_w.resize(w.val_hidden * vin, -0.01);
        w.act_feat_w.resize(w.action_hidden * ain, 0.005);
        w
    }

    /// Small deterministic `version: 6` (120-dim state, 48-dim action, ActionSetPool cross-action
    /// refinement + action-aware value trunk) weights for tests (#4435).
    #[must_use]
    pub fn dummy_v6_for_test() -> Self {
        let mut w = Self::dummy_v5_for_test();
        let ah = w.action_hidden;
        let vin = (w.state_in_dim() - w.aux_emb_dim) + 2 * ah;
        w.version = 6;
        w.val_fc1_w.resize(w.val_hidden * vin, 0.007);
        w.act_self_w = (0..ah * ah)
            .map(|i| ((i as f32) * 0.13).sin() * 0.05)
            .collect();
        w.act_ctx_w = (0..ah * 2 * ah)
            .map(|i| ((i as f32) * 0.07).cos() * 0.05)
            .collect();
        w.act_pool_b = vec![0.01; ah];
        w.act_pool_out_w = (0..ah).map(|i| ((i as f32) * 0.19).sin() * 0.08).collect();
        w
    }
}

/// Which rollout policy `NeuralPolicy` uses when `leaf_value_weight < 1.0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeuralRolloutKind {
    /// Fast uniform-random rollout (`EndTurn` weighted by `end_weight`).
    Uniform,
    /// Fast Phase-1 observation-only tactical heuristic rollout.
    Heuristic,
    /// Zero-alloc learned linear + per-card rollout head (`NeuralWeights.rollout_head`),
    /// falling back to `Heuristic` when the loaded weights omit `rollout_head`.
    FastLearned,
    /// Rollout sampled directly from the neural policy head.
    Neural,
}

/// Inference hyperparameters for `NeuralPolicy`.
#[derive(Clone, Debug)]
pub struct NeuralConfig {
    pub puct_c: f64,
    pub fpu_reduction: f64,
    pub prior_temp: f64,
    pub leaf_value_weight: f64,
    pub rollout_kind: NeuralRolloutKind,
    pub rollout_temp: f64,
}

impl Default for NeuralConfig {
    fn default() -> Self {
        Self {
            puct_c: 1.5,
            fpu_reduction: 0.25,
            prior_temp: 1.0,
            leaf_value_weight: 0.75,
            rollout_kind: NeuralRolloutKind::Heuristic,
            rollout_temp: 1.0,
        }
    }
}

#[derive(Default)]
struct ForwardScratch {
    x_state: Vec<f32>,
    h1: Vec<f32>,
    h2: Vec<f32>,
    vh1: Vec<f32>,
    vh2: Vec<f32>,
    state_proj: Vec<f32>,
    x_act: Vec<f32>,
    // v6 ActionSetPool scratch (reused across calls, zero per-eval allocations)
    act_hs: Vec<f32>,
    act_pool: Vec<f32>,
    ctx_proj: Vec<f32>,
    mid: Vec<f32>,
    x_val_v6: Vec<f32>,
}

#[derive(Default)]
struct EvalScratch {
    enc_state: EncodedState,
    enc_actions: Vec<EncodedAction>,
    mpower_acc: Vec<(u16, i32)>,
    logits: Vec<f64>,
}

thread_local! {
    static TLS_FWD_SCRATCH: RefCell<ForwardScratch> = RefCell::new(ForwardScratch::default());
    static TLS_EVAL_SCRATCH: RefCell<EvalScratch> = RefCell::new(EvalScratch::default());
}

/// Compact pure-Rust learned combat policy + value prior for PUCT-ISMCTS.
pub struct NeuralPolicy {
    weights: NeuralWeights,
    config: NeuralConfig,
    heuristic: HeuristicPolicy,
}

impl NeuralPolicy {
    pub fn new(weights: NeuralWeights, config: NeuralConfig) -> Result<Self, String> {
        weights.validate()?;
        Ok(Self {
            weights,
            heuristic: HeuristicPolicy::new(HeuristicConfig {
                rollout_temp: config.rollout_temp,
                ..HeuristicConfig::default()
            }),
            config,
        })
    }

    pub fn from_json_str(json_str: &str, config: NeuralConfig) -> Result<Self, String> {
        let weights: NeuralWeights =
            serde_json::from_str(json_str).map_err(|e| format!("weights json: {e}"))?;
        Self::new(weights, config)
    }

    /// Forward pass returning `(value_reward, win_prob, final_hp_frac, action_logits)`.
    #[must_use]
    pub fn forward(
        &self,
        enc_state: &EncodedState,
        enc_actions: &[EncodedAction],
    ) -> (f64, f64, f64, Vec<f64>) {
        let mut logits = Vec::with_capacity(enc_actions.len());
        let (val_reward, win_prob, hp_frac) =
            self.forward_into(enc_state, enc_actions, &mut logits);
        (val_reward, win_prob, hp_frac, logits)
    }

    fn forward_into(
        &self,
        enc_state: &EncodedState,
        enc_actions: &[EncodedAction],
        logits: &mut Vec<f64>,
    ) -> (f64, f64, f64) {
        let w = &self.weights;
        let cd = w.card_emb_dim;
        let ad = w.aux_emb_dim;
        let sin = w.state_in_dim();
        let sh = w.state_hidden;
        let ah = w.action_hidden;
        let ain = w.act_in_dim();

        TLS_FWD_SCRATCH.with(|cell| {
            let mut sc = cell.borrow_mut();
            sc.x_state.clear();
            sc.x_state.resize(sin, 0.0);
            sc.h1.resize(sh, 0.0);
            sc.h2.resize(sh, 0.0);
            sc.vh1.resize(w.val_hidden, 0.0);
            sc.vh2.resize(w.val_hidden, 0.0);
            sc.state_proj.resize(ah, 0.0);
            sc.x_act.resize(ain, 0.0);

            let ForwardScratch {
                x_state,
                h1,
                h2,
                vh1,
                vh2,
                state_proj,
                x_act,
                act_hs,
                act_pool,
                ctx_proj,
                mid,
                x_val_v6,
            } = &mut *sc;

            // 1. Assemble state input vector (supports both legacy 88-dim v1-v3 and 108/120-dim v4+)
            let sd = w.state_dense_dim;
            x_state[..sd].copy_from_slice(&enc_state.dense[..sd]);
            let mut off = sd;

            pool_mean(
                &w.card_emb,
                cd,
                w.card_vocab,
                &enc_state.hand_cards,
                &mut x_state[off..off + cd],
            );
            off += cd;
            pool_mean(
                &w.card_emb,
                cd,
                w.card_vocab,
                &enc_state.draw_cards,
                &mut x_state[off..off + cd],
            );
            off += cd;
            pool_mean(
                &w.card_emb,
                cd,
                w.card_vocab,
                &enc_state.discard_cards,
                &mut x_state[off..off + cd],
            );
            off += cd;
            pool_weighted(
                &w.power_emb,
                ad,
                w.power_vocab,
                &enc_state.player_powers,
                &mut x_state[off..off + ad],
            );
            off += ad;
            pool_mean(
                &w.monster_emb,
                ad,
                w.monster_vocab,
                &enc_state.monster_kinds,
                &mut x_state[off..off + ad],
            );
            off += ad;
            pool_weighted(
                &w.power_emb,
                ad,
                w.power_vocab,
                &enc_state.monster_powers,
                &mut x_state[off..off + ad],
            );
            off += ad;
            pool_mean(
                &w.relic_emb,
                ad,
                w.relic_vocab,
                &enc_state.relics,
                &mut x_state[off..off + ad],
            );

            // 2. State trunk: fc1 + ReLU, fc2 + ReLU + residual
            matvec_add_relu(&w.state_fc1_w, &w.state_fc1_b, x_state, &mut h1[..sh], sin);
            matvec_add_relu_residual(&w.state_fc2_w, &w.state_fc2_b, &h1[..sh], &mut h2[..sh], sh);

            if w.version >= 6 {
                // v6 ActionSetPool (#4435): compute per-action hidden reps + [mean, max] pool
                // first so both cross-action policy refinement and the dedicated value trunk
                // observe the full set of legal actions available this turn.
                let n_act = enc_actions.len();
                act_pool.clear();
                act_pool.resize(2 * ah, 0.0);
                act_hs.clear();
                act_hs.resize(n_act * ah, 0.0);

                if n_act > 0 {
                    matvec_add(
                        &w.act_state_w,
                        &w.act_b,
                        &h2[..sh],
                        &mut state_proj[..ah],
                        sh,
                    );
                    let act_d = w.action_dense_dim;
                    let aligned_segs =
                        act_d.is_multiple_of(8) && cd.is_multiple_of(8) && ad.is_multiple_of(8);
                    for (k, ea) in enc_actions.iter().enumerate() {
                        let has_card = ea.card_id >= 0 && (ea.card_id as usize) < w.card_vocab;
                        let has_sel =
                            ea.select_card_id >= 0 && (ea.select_card_id as usize) < w.card_vocab;
                        let has_pot = ea.potion_id >= 0 && (ea.potion_id as usize) < w.potion_vocab;
                        let has_mon = ea.target_monster_kind >= 0
                            && (ea.target_monster_kind as usize) < w.monster_vocab;
                        x_act[..act_d].copy_from_slice(&ea.dense[..act_d]);
                        let card_off = act_d;
                        let sel_off = card_off + cd;
                        let pot_off = sel_off + cd;
                        let mon_off = pot_off + ad;
                        if has_card {
                            if ea.multi_card_len > 1 && !ea.multi_is_negative {
                                x_act[card_off..sel_off].fill(0.0);
                                pool_mean(
                                    &w.card_emb,
                                    cd,
                                    w.card_vocab,
                                    &ea.multi_card_ids[..ea.multi_card_len as usize],
                                    &mut x_act[card_off..sel_off],
                                );
                            } else {
                                copy_emb(
                                    &w.card_emb,
                                    cd,
                                    w.card_vocab,
                                    ea.card_id,
                                    &mut x_act[card_off..sel_off],
                                );
                            }
                        } else if !aligned_segs {
                            x_act[card_off..sel_off].fill(0.0);
                        }
                        if has_sel {
                            if ea.multi_card_len > 1 && ea.multi_is_negative {
                                x_act[sel_off..pot_off].fill(0.0);
                                pool_mean(
                                    &w.card_emb,
                                    cd,
                                    w.card_vocab,
                                    &ea.multi_card_ids[..ea.multi_card_len as usize],
                                    &mut x_act[sel_off..pot_off],
                                );
                            } else {
                                copy_emb(
                                    &w.card_emb,
                                    cd,
                                    w.card_vocab,
                                    ea.select_card_id,
                                    &mut x_act[sel_off..pot_off],
                                );
                            }
                        } else if !aligned_segs {
                            x_act[sel_off..pot_off].fill(0.0);
                        }
                        if has_pot {
                            copy_emb(
                                &w.potion_emb,
                                ad,
                                w.potion_vocab,
                                ea.potion_id,
                                &mut x_act[pot_off..mon_off],
                            );
                        } else if !aligned_segs {
                            x_act[pot_off..mon_off].fill(0.0);
                        }
                        if has_mon {
                            copy_emb(
                                &w.monster_emb,
                                ad,
                                w.monster_vocab,
                                ea.target_monster_kind,
                                &mut x_act[mon_off..mon_off + ad],
                            );
                        } else if !aligned_segs {
                            x_act[mon_off..mon_off + ad].fill(0.0);
                        }

                        let dst_h = &mut act_hs[k * ah..(k + 1) * ah];
                        if aligned_segs {
                            let mut segs = [(0usize, 0usize); 5];
                            let mut n_segs = 1usize;
                            segs[0] = (0, act_d);
                            if has_card {
                                segs[n_segs] = (card_off, sel_off);
                                n_segs += 1;
                            }
                            if has_sel {
                                segs[n_segs] = (sel_off, pot_off);
                                n_segs += 1;
                            }
                            if has_pot {
                                segs[n_segs] = (pot_off, mon_off);
                                n_segs += 1;
                            }
                            if has_mon {
                                segs[n_segs] = (mon_off, mon_off + ad);
                                n_segs += 1;
                            }
                            matvec_segs_add_relu(
                                &w.act_feat_w,
                                &state_proj[..ah],
                                x_act,
                                &segs[..n_segs],
                                dst_h,
                                ain,
                            );
                        } else {
                            matvec_add_relu(&w.act_feat_w, &state_proj[..ah], x_act, dst_h, ain);
                        }
                        for (i, &v) in dst_h.iter().enumerate() {
                            act_pool[i] += v;
                            if v > act_pool[ah + i] {
                                act_pool[ah + i] = v;
                            }
                        }
                    }
                    let inv_n = 1.0 / (n_act as f32);
                    for v in &mut act_pool[..ah] {
                        *v *= inv_n;
                    }
                }

                // Value head conditioned on [x_state[..base_vin], act_pool[..2*ah]]
                let (val_reward, win_prob, hp_frac) = if w.val_hidden > 0 {
                    let vh = w.val_hidden;
                    let vin = w.val_in_dim();
                    let base_vin = sin - ad;
                    x_val_v6.clear();
                    x_val_v6.extend_from_slice(&x_state[..base_vin]);
                    x_val_v6.extend_from_slice(act_pool);
                    matvec_add_relu(&w.val_fc1_w, &w.val_fc1_b, x_val_v6, &mut vh1[..vh], vin);
                    matvec_add_relu_residual(
                        &w.val_fc2_w,
                        &w.val_fc2_b,
                        &vh1[..vh],
                        &mut vh2[..vh],
                        vh,
                    );
                    let v0 = f64::from(dot(&w.value_w[0..vh], vh2) + w.value_b[0]);
                    let v1 = f64::from(dot(&w.value_w[vh..2 * vh], vh2) + w.value_b[1]);
                    let v2 = f64::from(dot(&w.value_w[2 * vh..3 * vh], vh2) + w.value_b[2]);
                    (
                        v0.tanh(),
                        1.0 / (1.0 + (-v1).exp()),
                        1.0 / (1.0 + (-v2).exp()),
                    )
                } else {
                    let v0 = f64::from(dot(&w.value_w[0..sh], h2) + w.value_b[0]);
                    let v1 = f64::from(dot(&w.value_w[sh..2 * sh], h2) + w.value_b[1]);
                    let v2 = f64::from(dot(&w.value_w[2 * sh..3 * sh], h2) + w.value_b[2]);
                    (
                        v0.tanh(),
                        1.0 / (1.0 + (-v1).exp()),
                        1.0 / (1.0 + (-v2).exp()),
                    )
                };

                // Cross-action residual logits (ctx_proj computed ONCE per state)
                logits.clear();
                if n_act > 0 {
                    ctx_proj.resize(ah, 0.0);
                    mid.resize(ah, 0.0);
                    let pool_dim = 2 * ah;
                    matvec_add(
                        &w.act_ctx_w,
                        &w.act_pool_b,
                        act_pool,
                        &mut ctx_proj[..ah],
                        pool_dim,
                    );
                    for k in 0..n_act {
                        let ah_slice = &act_hs[k * ah..(k + 1) * ah];
                        matvec_add_relu(
                            &w.act_self_w,
                            &ctx_proj[..ah],
                            ah_slice,
                            &mut mid[..ah],
                            ah,
                        );
                        let logit =
                            w.act_out_b + dot(&w.act_out_w, ah_slice) + dot(&w.act_pool_out_w, mid);
                        logits.push(f64::from(logit));
                    }
                }
                return (val_reward, win_prob, hp_frac);
            }

            // 3. Value head (dedicated dense trunk in v2, deck+boss+power trunk in v3-v5, shared in v1)
            let (val_reward, win_prob, hp_frac) = if w.val_hidden > 0 {
                let vh = w.val_hidden;
                let vin = w.val_in_dim();
                let x_val = &x_state[..vin];
                for (i, out) in vh1.iter_mut().enumerate().take(vh) {
                    let row = &w.val_fc1_w[i * vin..(i + 1) * vin];
                    *out = (dot(row, x_val) + w.val_fc1_b[i]).max(0.0);
                }
                for (i, out) in vh2.iter_mut().enumerate().take(vh) {
                    let row = &w.val_fc2_w[i * vh..(i + 1) * vh];
                    *out = (dot(row, vh1) + w.val_fc2_b[i]).max(0.0) + vh1[i];
                }
                let v0 = f64::from(dot(&w.value_w[0..vh], vh2) + w.value_b[0]);
                let v1 = f64::from(dot(&w.value_w[vh..2 * vh], vh2) + w.value_b[1]);
                let v2 = f64::from(dot(&w.value_w[2 * vh..3 * vh], vh2) + w.value_b[2]);
                (
                    v0.tanh(),
                    1.0 / (1.0 + (-v1).exp()),
                    1.0 / (1.0 + (-v2).exp()),
                )
            } else {
                let v0 = f64::from(dot(&w.value_w[0..sh], h2) + w.value_b[0]);
                let v1 = f64::from(dot(&w.value_w[sh..2 * sh], h2) + w.value_b[1]);
                let v2 = f64::from(dot(&w.value_w[2 * sh..3 * sh], h2) + w.value_b[2]);
                (
                    v0.tanh(),
                    1.0 / (1.0 + (-v1).exp()),
                    1.0 / (1.0 + (-v2).exp()),
                )
            };

            // 4. Policy action scorer (state projection computed ONCE!)
            logits.clear();
            if !enc_actions.is_empty() {
                for (i, out) in state_proj.iter_mut().enumerate().take(ah) {
                    let row = &w.act_state_w[i * sh..(i + 1) * sh];
                    *out = dot(row, h2) + w.act_b[i];
                }
                let act_d = w.action_dense_dim;
                for ea in enc_actions {
                    x_act.fill(0.0);
                    x_act[..act_d].copy_from_slice(&ea.dense[..act_d]);
                    let mut aoff = act_d;
                    copy_emb(
                        &w.card_emb,
                        cd,
                        w.card_vocab,
                        ea.card_id,
                        &mut x_act[aoff..aoff + cd],
                    );
                    aoff += cd;
                    copy_emb(
                        &w.card_emb,
                        cd,
                        w.card_vocab,
                        ea.select_card_id,
                        &mut x_act[aoff..aoff + cd],
                    );
                    aoff += cd;
                    copy_emb(
                        &w.potion_emb,
                        ad,
                        w.potion_vocab,
                        ea.potion_id,
                        &mut x_act[aoff..aoff + ad],
                    );
                    aoff += ad;
                    copy_emb(
                        &w.monster_emb,
                        ad,
                        w.monster_vocab,
                        ea.target_monster_kind,
                        &mut x_act[aoff..aoff + ad],
                    );

                    let mut logit = w.act_out_b;
                    for (i, &sp) in state_proj.iter().enumerate().take(ah) {
                        let row = &w.act_feat_w[i * ain..(i + 1) * ain];
                        let act_h = (dot(row, x_act) + sp).max(0.0);
                        logit += w.act_out_w[i] * act_h;
                    }
                    logits.push(f64::from(logit));
                }
            }

            (val_reward, win_prob, hp_frac)
        })
    }

    /// Greedy zero-search action directly from the neural policy head.
    #[must_use]
    pub fn greedy_action(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
    ) -> Action {
        if actions.len() == 1 || actions.len() > 64 {
            return actions[0];
        }
        let summaries = catalog.policy_summary();
        let (es, eas) =
            encode_observation(state, know, catalog, summaries, actions, initial_enemy_hp);
        let (_, _, _, logits) = self.forward(&es, &eas);
        let mut order: Vec<usize> = (0..actions.len()).collect();
        order.sort_unstable_by_key(|&i| action_sort_key(&actions[i]));
        let best_idx = order
            .into_iter()
            .max_by(|&a, &b| logits[a].total_cmp(&logits[b]))
            .expect("non-empty legal actions");
        actions[best_idx]
    }
}

/// Bit-exact 8-lane dot product using explicit WASM SIMD128 `f32x4` intrinsics
/// (#4444). Accumulates lanes `[0..4]` and `[4..8]` in the exact same IEEE-754
/// summation tree as the scalar and aarch64 NEON implementations so WASM and
/// native agree bit-for-bit.
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    use core::arch::wasm32::{
        f32x4_add, f32x4_extract_lane, f32x4_mul, f32x4_splat, v128, v128_load,
    };
    let n = a.len().min(b.len());
    let mut acc0 = f32x4_splat(0.0);
    let mut acc1 = f32x4_splat(0.0);
    let mut i = 0usize;
    while i + 8 <= n {
        // SAFETY: `i + 8 <= n <= a.len().min(b.len())` guarantees 8 contiguous `f32`
        // values (32 bytes) are readable from both `a.as_ptr().add(i)` and
        // `b.as_ptr().add(i)`; wasm32 `v128.load` supports unaligned byte addresses.
        unsafe {
            let a0 = v128_load(a.as_ptr().add(i).cast::<v128>());
            let b0 = v128_load(b.as_ptr().add(i).cast::<v128>());
            let a1 = v128_load(a.as_ptr().add(i + 4).cast::<v128>());
            let b1 = v128_load(b.as_ptr().add(i + 4).cast::<v128>());
            acc0 = f32x4_add(acc0, f32x4_mul(a0, b0));
            acc1 = f32x4_add(acc1, f32x4_mul(a1, b1));
        }
        i += 8;
    }
    let mut sum = ((f32x4_extract_lane::<0>(acc0) + f32x4_extract_lane::<1>(acc0))
        + (f32x4_extract_lane::<2>(acc0) + f32x4_extract_lane::<3>(acc0)))
        + ((f32x4_extract_lane::<0>(acc1) + f32x4_extract_lane::<1>(acc1))
            + (f32x4_extract_lane::<2>(acc1) + f32x4_extract_lane::<3>(acc1)));
    while i < n {
        sum += a[i] * b[i];
        i += 1;
    }
    sum
}

/// Bit-exact 8-lane dot product using explicit AArch64 NEON `float32x4_t`
/// intrinsics (#4539). Uses separate `vmulq_f32` + `vaddq_f32` (never fused
/// FMA) and the exact same 8-lane reduction tree as WASM `f32x4` and scalar.
#[cfg(target_arch = "aarch64")]
#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    use core::arch::aarch64::{vaddq_f32, vdupq_n_f32, vgetq_lane_f32, vld1q_f32, vmulq_f32};
    let n = a.len().min(b.len());
    // SAFETY: `neon` is mandatory on `aarch64`, and `i + 8 <= n` bounds all loads.
    unsafe {
        let mut acc0 = vdupq_n_f32(0.0);
        let mut acc1 = vdupq_n_f32(0.0);
        let mut i = 0usize;
        let ap = a.as_ptr();
        let bp = b.as_ptr();
        while i + 8 <= n {
            let a0 = vld1q_f32(ap.add(i));
            let b0 = vld1q_f32(bp.add(i));
            let a1 = vld1q_f32(ap.add(i + 4));
            let b1 = vld1q_f32(bp.add(i + 4));
            acc0 = vaddq_f32(acc0, vmulq_f32(a0, b0));
            acc1 = vaddq_f32(acc1, vmulq_f32(a1, b1));
            i += 8;
        }
        let mut sum = ((vgetq_lane_f32::<0>(acc0) + vgetq_lane_f32::<1>(acc0))
            + (vgetq_lane_f32::<2>(acc0) + vgetq_lane_f32::<3>(acc0)))
            + ((vgetq_lane_f32::<0>(acc1) + vgetq_lane_f32::<1>(acc1))
                + (vgetq_lane_f32::<2>(acc1) + vgetq_lane_f32::<3>(acc1)));
        while i < n {
            sum += *ap.add(i) * *bp.add(i);
            i += 1;
        }
        sum
    }
}

#[cfg(not(any(
    all(target_arch = "wasm32", target_feature = "simd128"),
    target_arch = "aarch64"
)))]
#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let a = &a[..n];
    let b = &b[..n];
    let mut acc = [0.0f32; 8];
    let mut i = 0usize;
    while i + 8 <= n {
        acc[0] += a[i] * b[i];
        acc[1] += a[i + 1] * b[i + 1];
        acc[2] += a[i + 2] * b[i + 2];
        acc[3] += a[i + 3] * b[i + 3];
        acc[4] += a[i + 4] * b[i + 4];
        acc[5] += a[i + 5] * b[i + 5];
        acc[6] += a[i + 6] * b[i + 6];
        acc[7] += a[i + 7] * b[i + 7];
        i += 8;
    }
    let mut sum = ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7]));
    while i < n {
        sum += a[i] * b[i];
        i += 1;
    }
    sum
}

/// Bit-exact 4-row tiled dot product: loads `x` once per 4 matrix rows while
/// preserving the exact per-row 8-lane IEEE-754 summation tree of [`dot`] (#4539).
#[cfg(target_arch = "aarch64")]
#[inline]
fn dot4(w: &[f32], stride: usize, x: &[f32]) -> [f32; 4] {
    use core::arch::aarch64::{vaddq_f32, vdupq_n_f32, vgetq_lane_f32, vld1q_f32, vmulq_f32};
    let n = stride.min(x.len());
    debug_assert!(w.len() >= 4 * stride);
    // SAFETY: `n <= stride` and `w.len() >= 4 * stride` bound all row loads.
    unsafe {
        let xp = x.as_ptr();
        let w0 = w.as_ptr();
        let w1 = w0.add(stride);
        let w2 = w1.add(stride);
        let w3 = w2.add(stride);
        let mut a00 = vdupq_n_f32(0.0);
        let mut a01 = vdupq_n_f32(0.0);
        let mut a10 = vdupq_n_f32(0.0);
        let mut a11 = vdupq_n_f32(0.0);
        let mut a20 = vdupq_n_f32(0.0);
        let mut a21 = vdupq_n_f32(0.0);
        let mut a30 = vdupq_n_f32(0.0);
        let mut a31 = vdupq_n_f32(0.0);
        let mut i = 0usize;
        while i + 8 <= n {
            let xv0 = vld1q_f32(xp.add(i));
            let xv1 = vld1q_f32(xp.add(i + 4));
            a00 = vaddq_f32(a00, vmulq_f32(vld1q_f32(w0.add(i)), xv0));
            a01 = vaddq_f32(a01, vmulq_f32(vld1q_f32(w0.add(i + 4)), xv1));
            a10 = vaddq_f32(a10, vmulq_f32(vld1q_f32(w1.add(i)), xv0));
            a11 = vaddq_f32(a11, vmulq_f32(vld1q_f32(w1.add(i + 4)), xv1));
            a20 = vaddq_f32(a20, vmulq_f32(vld1q_f32(w2.add(i)), xv0));
            a21 = vaddq_f32(a21, vmulq_f32(vld1q_f32(w2.add(i + 4)), xv1));
            a30 = vaddq_f32(a30, vmulq_f32(vld1q_f32(w3.add(i)), xv0));
            a31 = vaddq_f32(a31, vmulq_f32(vld1q_f32(w3.add(i + 4)), xv1));
            i += 8;
        }
        let reduce = |acc0, acc1| {
            ((vgetq_lane_f32::<0>(acc0) + vgetq_lane_f32::<1>(acc0))
                + (vgetq_lane_f32::<2>(acc0) + vgetq_lane_f32::<3>(acc0)))
                + ((vgetq_lane_f32::<0>(acc1) + vgetq_lane_f32::<1>(acc1))
                    + (vgetq_lane_f32::<2>(acc1) + vgetq_lane_f32::<3>(acc1)))
        };
        let mut out = [
            reduce(a00, a01),
            reduce(a10, a11),
            reduce(a20, a21),
            reduce(a30, a31),
        ];
        while i < n {
            let xv = *xp.add(i);
            out[0] += *w0.add(i) * xv;
            out[1] += *w1.add(i) * xv;
            out[2] += *w2.add(i) * xv;
            out[3] += *w3.add(i) * xv;
            i += 1;
        }
        out
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn dot4(w: &[f32], stride: usize, x: &[f32]) -> [f32; 4] {
    use core::arch::wasm32::{
        f32x4_add, f32x4_extract_lane, f32x4_mul, f32x4_splat, v128, v128_load,
    };
    let n = stride.min(x.len());
    debug_assert!(w.len() >= 4 * stride);
    // SAFETY: `n <= stride` and `w.len() >= 4 * stride` bound all row loads.
    unsafe {
        let xp = x.as_ptr();
        let w0 = w.as_ptr();
        let w1 = w0.add(stride);
        let w2 = w1.add(stride);
        let w3 = w2.add(stride);
        let mut a00 = f32x4_splat(0.0);
        let mut a01 = f32x4_splat(0.0);
        let mut a10 = f32x4_splat(0.0);
        let mut a11 = f32x4_splat(0.0);
        let mut a20 = f32x4_splat(0.0);
        let mut a21 = f32x4_splat(0.0);
        let mut a30 = f32x4_splat(0.0);
        let mut a31 = f32x4_splat(0.0);
        let mut i = 0usize;
        while i + 8 <= n {
            let xv0 = v128_load(xp.add(i).cast::<v128>());
            let xv1 = v128_load(xp.add(i + 4).cast::<v128>());
            a00 = f32x4_add(a00, f32x4_mul(v128_load(w0.add(i).cast::<v128>()), xv0));
            a01 = f32x4_add(a01, f32x4_mul(v128_load(w0.add(i + 4).cast::<v128>()), xv1));
            a10 = f32x4_add(a10, f32x4_mul(v128_load(w1.add(i).cast::<v128>()), xv0));
            a11 = f32x4_add(a11, f32x4_mul(v128_load(w1.add(i + 4).cast::<v128>()), xv1));
            a20 = f32x4_add(a20, f32x4_mul(v128_load(w2.add(i).cast::<v128>()), xv0));
            a21 = f32x4_add(a21, f32x4_mul(v128_load(w2.add(i + 4).cast::<v128>()), xv1));
            a30 = f32x4_add(a30, f32x4_mul(v128_load(w3.add(i).cast::<v128>()), xv0));
            a31 = f32x4_add(a31, f32x4_mul(v128_load(w3.add(i + 4).cast::<v128>()), xv1));
            i += 8;
        }
        let reduce = |acc0, acc1| {
            ((f32x4_extract_lane::<0>(acc0) + f32x4_extract_lane::<1>(acc0))
                + (f32x4_extract_lane::<2>(acc0) + f32x4_extract_lane::<3>(acc0)))
                + ((f32x4_extract_lane::<0>(acc1) + f32x4_extract_lane::<1>(acc1))
                    + (f32x4_extract_lane::<2>(acc1) + f32x4_extract_lane::<3>(acc1)))
        };
        let mut out = [
            reduce(a00, a01),
            reduce(a10, a11),
            reduce(a20, a21),
            reduce(a30, a31),
        ];
        while i < n {
            let xv = *xp.add(i);
            out[0] += *w0.add(i) * xv;
            out[1] += *w1.add(i) * xv;
            out[2] += *w2.add(i) * xv;
            out[3] += *w3.add(i) * xv;
            i += 1;
        }
        out
    }
}

#[cfg(not(any(
    all(target_arch = "wasm32", target_feature = "simd128"),
    target_arch = "aarch64"
)))]
#[inline]
fn dot4(w: &[f32], stride: usize, x: &[f32]) -> [f32; 4] {
    [
        dot(&w[0..stride], x),
        dot(&w[stride..2 * stride], x),
        dot(&w[2 * stride..3 * stride], x),
        dot(&w[3 * stride..4 * stride], x),
    ]
}

/// Bit-exact 4-row tiled dot product over 8-aligned non-zero segments of `x`
/// (#4539), skipping contiguous all-zero embedding slices.
#[cfg(target_arch = "aarch64")]
#[inline]
fn dot4_segs(w: &[f32], stride: usize, x: &[f32], segs: &[(usize, usize)]) -> [f32; 4] {
    use core::arch::aarch64::{vaddq_f32, vdupq_n_f32, vgetq_lane_f32, vld1q_f32, vmulq_f32};
    debug_assert!(w.len() >= 4 * stride);
    unsafe {
        let xp = x.as_ptr();
        let w0 = w.as_ptr();
        let w1 = w0.add(stride);
        let w2 = w1.add(stride);
        let w3 = w2.add(stride);
        let mut a00 = vdupq_n_f32(0.0);
        let mut a01 = vdupq_n_f32(0.0);
        let mut a10 = vdupq_n_f32(0.0);
        let mut a11 = vdupq_n_f32(0.0);
        let mut a20 = vdupq_n_f32(0.0);
        let mut a21 = vdupq_n_f32(0.0);
        let mut a30 = vdupq_n_f32(0.0);
        let mut a31 = vdupq_n_f32(0.0);
        for &(start, end) in segs {
            debug_assert!(start.is_multiple_of(8) && end.is_multiple_of(8) && end <= stride);
            let mut i = start;
            while i < end {
                let xv0 = vld1q_f32(xp.add(i));
                let xv1 = vld1q_f32(xp.add(i + 4));
                a00 = vaddq_f32(a00, vmulq_f32(vld1q_f32(w0.add(i)), xv0));
                a01 = vaddq_f32(a01, vmulq_f32(vld1q_f32(w0.add(i + 4)), xv1));
                a10 = vaddq_f32(a10, vmulq_f32(vld1q_f32(w1.add(i)), xv0));
                a11 = vaddq_f32(a11, vmulq_f32(vld1q_f32(w1.add(i + 4)), xv1));
                a20 = vaddq_f32(a20, vmulq_f32(vld1q_f32(w2.add(i)), xv0));
                a21 = vaddq_f32(a21, vmulq_f32(vld1q_f32(w2.add(i + 4)), xv1));
                a30 = vaddq_f32(a30, vmulq_f32(vld1q_f32(w3.add(i)), xv0));
                a31 = vaddq_f32(a31, vmulq_f32(vld1q_f32(w3.add(i + 4)), xv1));
                i += 8;
            }
        }
        let reduce = |acc0, acc1| {
            ((vgetq_lane_f32::<0>(acc0) + vgetq_lane_f32::<1>(acc0))
                + (vgetq_lane_f32::<2>(acc0) + vgetq_lane_f32::<3>(acc0)))
                + ((vgetq_lane_f32::<0>(acc1) + vgetq_lane_f32::<1>(acc1))
                    + (vgetq_lane_f32::<2>(acc1) + vgetq_lane_f32::<3>(acc1)))
        };
        [
            reduce(a00, a01),
            reduce(a10, a11),
            reduce(a20, a21),
            reduce(a30, a31),
        ]
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn dot4_segs(w: &[f32], stride: usize, x: &[f32], segs: &[(usize, usize)]) -> [f32; 4] {
    use core::arch::wasm32::{
        f32x4_add, f32x4_extract_lane, f32x4_mul, f32x4_splat, v128, v128_load,
    };
    debug_assert!(w.len() >= 4 * stride);
    unsafe {
        let xp = x.as_ptr();
        let w0 = w.as_ptr();
        let w1 = w0.add(stride);
        let w2 = w1.add(stride);
        let w3 = w2.add(stride);
        let mut a00 = f32x4_splat(0.0);
        let mut a01 = f32x4_splat(0.0);
        let mut a10 = f32x4_splat(0.0);
        let mut a11 = f32x4_splat(0.0);
        let mut a20 = f32x4_splat(0.0);
        let mut a21 = f32x4_splat(0.0);
        let mut a30 = f32x4_splat(0.0);
        let mut a31 = f32x4_splat(0.0);
        for &(start, end) in segs {
            debug_assert!(start.is_multiple_of(8) && end.is_multiple_of(8) && end <= stride);
            let mut i = start;
            while i < end {
                let xv0 = v128_load(xp.add(i).cast::<v128>());
                let xv1 = v128_load(xp.add(i + 4).cast::<v128>());
                a00 = f32x4_add(a00, f32x4_mul(v128_load(w0.add(i).cast::<v128>()), xv0));
                a01 = f32x4_add(a01, f32x4_mul(v128_load(w0.add(i + 4).cast::<v128>()), xv1));
                a10 = f32x4_add(a10, f32x4_mul(v128_load(w1.add(i).cast::<v128>()), xv0));
                a11 = f32x4_add(a11, f32x4_mul(v128_load(w1.add(i + 4).cast::<v128>()), xv1));
                a20 = f32x4_add(a20, f32x4_mul(v128_load(w2.add(i).cast::<v128>()), xv0));
                a21 = f32x4_add(a21, f32x4_mul(v128_load(w2.add(i + 4).cast::<v128>()), xv1));
                a30 = f32x4_add(a30, f32x4_mul(v128_load(w3.add(i).cast::<v128>()), xv0));
                a31 = f32x4_add(a31, f32x4_mul(v128_load(w3.add(i + 4).cast::<v128>()), xv1));
                i += 8;
            }
        }
        let reduce = |acc0, acc1| {
            ((f32x4_extract_lane::<0>(acc0) + f32x4_extract_lane::<1>(acc0))
                + (f32x4_extract_lane::<2>(acc0) + f32x4_extract_lane::<3>(acc0)))
                + ((f32x4_extract_lane::<0>(acc1) + f32x4_extract_lane::<1>(acc1))
                    + (f32x4_extract_lane::<2>(acc1) + f32x4_extract_lane::<3>(acc1)))
        };
        [
            reduce(a00, a01),
            reduce(a10, a11),
            reduce(a20, a21),
            reduce(a30, a31),
        ]
    }
}

#[cfg(not(any(
    all(target_arch = "wasm32", target_feature = "simd128"),
    target_arch = "aarch64"
)))]
#[inline]
fn dot4_segs(w: &[f32], stride: usize, x: &[f32], segs: &[(usize, usize)]) -> [f32; 4] {
    let mut out = [0.0f32; 4];
    for r in 0..4 {
        let row = &w[r * stride..(r + 1) * stride];
        let mut acc = [0.0f32; 8];
        for &(start, end) in segs {
            let mut i = start;
            while i < end {
                acc[0] += row[i] * x[i];
                acc[1] += row[i + 1] * x[i + 1];
                acc[2] += row[i + 2] * x[i + 2];
                acc[3] += row[i + 3] * x[i + 3];
                acc[4] += row[i + 4] * x[i + 4];
                acc[5] += row[i + 5] * x[i + 5];
                acc[6] += row[i + 6] * x[i + 6];
                acc[7] += row[i + 7] * x[i + 7];
                i += 8;
            }
        }
        out[r] = ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7]));
    }
    out
}

#[inline]
fn matvec_add(w: &[f32], bias: &[f32], x: &[f32], out: &mut [f32], stride: usize) {
    let rows = out.len();
    let mut i = 0usize;
    while i + 4 <= rows {
        let d = dot4(&w[i * stride..(i + 4) * stride], stride, x);
        out[i] = d[0] + bias[i];
        out[i + 1] = d[1] + bias[i + 1];
        out[i + 2] = d[2] + bias[i + 2];
        out[i + 3] = d[3] + bias[i + 3];
        i += 4;
    }
    while i < rows {
        out[i] = dot(&w[i * stride..(i + 1) * stride], x) + bias[i];
        i += 1;
    }
}

#[inline]
fn matvec_add_relu(w: &[f32], bias: &[f32], x: &[f32], out: &mut [f32], stride: usize) {
    let rows = out.len();
    let mut i = 0usize;
    while i + 4 <= rows {
        let d = dot4(&w[i * stride..(i + 4) * stride], stride, x);
        out[i] = (d[0] + bias[i]).max(0.0);
        out[i + 1] = (d[1] + bias[i + 1]).max(0.0);
        out[i + 2] = (d[2] + bias[i + 2]).max(0.0);
        out[i + 3] = (d[3] + bias[i + 3]).max(0.0);
        i += 4;
    }
    while i < rows {
        out[i] = (dot(&w[i * stride..(i + 1) * stride], x) + bias[i]).max(0.0);
        i += 1;
    }
}

#[inline]
fn matvec_add_relu_residual(w: &[f32], bias: &[f32], x: &[f32], out: &mut [f32], stride: usize) {
    let rows = out.len();
    let mut i = 0usize;
    while i + 4 <= rows {
        let d = dot4(&w[i * stride..(i + 4) * stride], stride, x);
        out[i] = (d[0] + bias[i]).max(0.0) + x[i];
        out[i + 1] = (d[1] + bias[i + 1]).max(0.0) + x[i + 1];
        out[i + 2] = (d[2] + bias[i + 2]).max(0.0) + x[i + 2];
        out[i + 3] = (d[3] + bias[i + 3]).max(0.0) + x[i + 3];
        i += 4;
    }
    while i < rows {
        out[i] = (dot(&w[i * stride..(i + 1) * stride], x) + bias[i]).max(0.0) + x[i];
        i += 1;
    }
}

#[inline]
fn matvec_segs_add_relu(
    w: &[f32],
    bias: &[f32],
    x: &[f32],
    segs: &[(usize, usize)],
    out: &mut [f32],
    stride: usize,
) {
    let rows = out.len();
    let mut i = 0usize;
    while i + 4 <= rows {
        let d = dot4_segs(&w[i * stride..(i + 4) * stride], stride, x, segs);
        out[i] = (d[0] + bias[i]).max(0.0);
        out[i + 1] = (d[1] + bias[i + 1]).max(0.0);
        out[i + 2] = (d[2] + bias[i + 2]).max(0.0);
        out[i + 3] = (d[3] + bias[i + 3]).max(0.0);
        i += 4;
    }
    while i < rows {
        let row = &w[i * stride..(i + 1) * stride];
        let mut s = 0.0f32;
        for &(start, end) in segs {
            s += dot(&row[start..end], &x[start..end]);
        }
        out[i] = (s + bias[i]).max(0.0);
        i += 1;
    }
}

#[inline]
fn copy_emb(table: &[f32], dim: usize, vocab: usize, id: i32, dst: &mut [f32]) {
    if id >= 0 && (id as usize) < vocab {
        let start = (id as usize) * dim;
        dst.copy_from_slice(&table[start..start + dim]);
    }
}

fn pool_mean(table: &[f32], dim: usize, vocab: usize, ids: &[u16], dst: &mut [f32]) {
    if ids.is_empty() {
        return;
    }
    let mut count = 0u32;
    for &id in ids {
        let idx = usize::from(id);
        if idx < vocab {
            let start = idx * dim;
            for (d, &v) in dst.iter_mut().zip(&table[start..start + dim]) {
                *d += v;
            }
            count += 1;
        }
    }
    if count > 0 {
        let inv = 1.0 / (count as f32);
        for d in dst.iter_mut() {
            *d *= inv;
        }
    }
}

fn pool_weighted(table: &[f32], dim: usize, vocab: usize, pairs: &[(u16, f32)], dst: &mut [f32]) {
    for &(id, weight) in pairs {
        let idx = usize::from(id);
        if idx < vocab {
            let start = idx * dim;
            for (d, &v) in dst.iter_mut().zip(&table[start..start + dim]) {
                *d += weight * v;
            }
        }
    }
}

impl IsmctsPolicy for NeuralPolicy {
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

    fn evaluate(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
    ) -> Option<NodeEvaluation> {
        self.evaluate_with_holdback(
            state,
            know,
            catalog,
            actions,
            initial_enemy_hp,
            PotionHoldback::unlimited(),
            0,
        )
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
        let v7 = self.weights.version >= 7;
        with_catalog_summary(catalog, |summaries| {
            TLS_EVAL_SCRATCH.with(|cell| {
                let mut sc = cell.borrow_mut();
                let EvalScratch {
                    enc_state,
                    enc_actions,
                    mpower_acc,
                    logits,
                } = &mut *sc;
                if actions.len() > 64 {
                    // Evaluate state value only; uniform priors over large combinatorial selections.
                    encode_observation_into(
                        state,
                        know,
                        catalog,
                        summaries,
                        &[],
                        initial_enemy_hp,
                        holdback,
                        drinks_used,
                        v7,
                        enc_state,
                        enc_actions,
                        mpower_acc,
                    );
                    let (val_reward, win_prob, hp_frac) = self.forward_into(enc_state, &[], logits);
                    let u = 1.0 / actions.len() as f32;
                    return Some(NodeEvaluation {
                        priors: vec![u; actions.len()],
                        value: Some(val_reward),
                        win_prob: Some(win_prob),
                        final_hp_frac: Some(hp_frac),
                    });
                }
                encode_observation_into(
                    state,
                    know,
                    catalog,
                    summaries,
                    actions,
                    initial_enemy_hp,
                    holdback,
                    drinks_used,
                    v7,
                    enc_state,
                    enc_actions,
                    mpower_acc,
                );
                let (val_reward, win_prob, hp_frac) =
                    self.forward_into(enc_state, enc_actions, logits);
                let mut priors = canonical_softmax(actions, logits, self.config.prior_temp);
                let eps = 0.03f32;
                let u = eps / actions.len().max(1) as f32;
                for p in &mut priors {
                    *p = *p * (1.0 - eps) + u;
                }
                Some(NodeEvaluation {
                    priors,
                    value: Some(val_reward),
                    win_prob: Some(win_prob),
                    final_hp_frac: Some(hp_frac),
                })
            })
        })
    }

    fn rollout_action(
        &self,
        state: &HotState,
        catalog: &Catalog,
        actions: &[Action],
        end_weight: f64,
        rng: &mut PolicyRng,
    ) -> Action {
        match self.config.rollout_kind {
            NeuralRolloutKind::Uniform => {
                return UniformPolicy.rollout_action(state, catalog, actions, end_weight, rng);
            }
            NeuralRolloutKind::Heuristic => {
                return self
                    .heuristic
                    .rollout_action(state, catalog, actions, end_weight, rng);
            }
            NeuralRolloutKind::FastLearned => {
                if let Some(rh) = &self.weights.rollout_head {
                    return fast_learned_rollout_action(
                        rh,
                        &self.weights,
                        state,
                        catalog,
                        actions,
                        self.config.rollout_temp,
                        end_weight,
                        rng,
                    );
                }
                return self
                    .heuristic
                    .rollout_action(state, catalog, actions, end_weight, rng);
            }
            NeuralRolloutKind::Neural => {}
        }
        if actions.len() == 1 {
            return actions[0];
        }
        if actions.len() > 64 {
            return UniformPolicy.rollout_action(state, catalog, actions, end_weight, rng);
        }
        let summaries = catalog.policy_summary();
        let know = DrawKnowledge::none();
        let init_hp = crate::search::lifecycle_enemy_hp(state).max(1);
        let (es, eas) = if self.weights.version >= 7 {
            encode_observation_v7_with_holdback(
                state,
                &know,
                catalog,
                summaries,
                actions,
                init_hp,
                PotionHoldback::unlimited(),
                0,
            )
        } else {
            encode_observation(state, &know, catalog, summaries, actions, init_hp)
        };
        let (_, _, _, logits) = self.forward(&es, &eas);
        let probs = canonical_softmax(actions, &logits, self.config.rollout_temp);
        let mut order: Vec<usize> = (0..actions.len()).collect();
        order.sort_unstable_by_key(|&i| action_sort_key(&actions[i]));
        let mut r = rng.unit();
        for &i in &order {
            r -= f64::from(probs[i]);
            if r < 0.0 {
                return actions[i];
            }
        }
        actions[*order.last().expect("non-empty")]
    }
}

/// Zero-allocation learned rollout policy using [`RolloutHead`].
/// Strictly player-visible and canonical-order permutation-invariant.
#[allow(clippy::too_many_arguments)]
fn fast_learned_rollout_action(
    rh: &RolloutHead,
    weights: &NeuralWeights,
    state: &HotState,
    catalog: &Catalog,
    actions: &[Action],
    rollout_temp: f64,
    end_weight: f64,
    rng: &mut PolicyRng,
) -> Action {
    let n = actions.len();
    if n == 1 {
        return actions[0];
    }
    if n > 64 {
        return UniformPolicy.rollout_action(state, catalog, actions, end_weight, rng);
    }
    let ctx = StateContext::build(state, catalog);
    let hand = state.piles.get(PileId::Hand).as_slice();
    let max_hp = state.max_hp.max(1) as f32;

    // 18 strictly player-visible rollout context scalars (exact parity with trainer).
    let mut r_ctx = [0.0f32; ROLLOUT_CTX_DIM];
    r_ctx[0] = (ctx.unblocked_dmg as f32 / 40.0).clamp(0.0, 5.0);
    r_ctx[1] = if ctx.unblocked_dmg >= state.hp {
        1.0
    } else {
        0.0
    };
    r_ctx[2] = (f32::from(state.turn) / 15.0).clamp(0.0, 3.0);
    r_ctx[3] = (ctx.lifecycle_enemy_hp as f32 / 300.0).clamp(0.0, 4.0);
    r_ctx[4] = (f32::from(state.energy) / 6.0).clamp(0.0, 4.0);
    r_ctx[5] = (state.hp as f32 / max_hp).clamp(0.0, 1.5);
    r_ctx[6] = if ctx.incoming_dmg == 0 { 1.0 } else { 0.0 };
    r_ctx[7] = if state.energy <= 0 { 1.0 } else { 0.0 };
    r_ctx[8] = if state.turn <= 3 { 1.0 } else { 0.0 };
    r_ctx[9] = (ctx.alive_monsters as f32 / 5.0).clamp(0.0, 2.0);
    r_ctx[10] = (hand.len() as f32 / 10.0).clamp(0.0, 2.0);
    r_ctx[11] = signed_log(ctx.player_str) / 3.0;
    if let Some(pool) = state.reward_card_pool {
        let idx = match pool {
            RewardPool::Ironclad => 12,
            RewardPool::Silent => 13,
            RewardPool::Defect => 14,
            RewardPool::Necrobinder => 15,
            RewardPool::Regent => 16,
            RewardPool::Fool => 17,
        };
        r_ctx[idx] = 1.0;
    }

    // Precompute effective action weight vector ONCE for this decision (40-dim v4 or 48-dim v5).
    let act_d = weights.action_dense_dim;
    let mut w_eff = [0.0f32; ACTION_DENSE_DIM];
    w_eff[..act_d].copy_from_slice(&rh.w_base[..act_d]);
    for (k, &ck) in r_ctx.iter().enumerate() {
        if ck != 0.0 {
            let row = &rh.w_ctx[k * act_d..(k + 1) * act_d];
            for (dst, &w) in w_eff[..act_d].iter_mut().zip(row.iter()) {
                *dst += ck * w;
            }
        }
    }

    let potion_slots = state.fanouts.potion_slots();
    let total_enemy_hp_f = ctx.total_enemy_hp.max(1) as f32;
    let has_playable_cards = actions.iter().any(|a| matches!(a, Action::Play { .. }));
    let urgent = r_ctx[0];
    let lethal = r_ctx[1];
    let early = r_ctx[8];

    let v7 = weights.version >= 7;
    let play_ctx = engine::play::EnergyCostContext::build(state);
    let mut scores = [0.0f64; 64];
    let mut sel_cache = engine::SelectionPolicyCache::default();
    with_catalog_summary(catalog, |summaries| {
        for (dst, &action) in scores[..n].iter_mut().zip(actions.iter()) {
            let enc = encode_single_action(
                state,
                catalog,
                summaries,
                &ctx,
                &play_ctx,
                hand,
                potion_slots,
                total_enemy_hp_f,
                has_playable_cards,
                action,
                v7,
                &mut sel_cache,
            );
            let mut s = dot(&w_eff[..act_d], &enc.dense[..act_d]);
            if enc.multi_card_len > 1 && !enc.multi_is_negative {
                let mut sum_b = 0.0f32;
                let mut cnt = 0u32;
                for &cid in &enc.multi_card_ids[..enc.multi_card_len as usize] {
                    let idx = usize::from(cid);
                    if idx < weights.card_vocab {
                        let base = idx * 3;
                        sum_b += rh.card_b[base]
                            + rh.card_b[base + 1] * urgent
                            + rh.card_b[base + 2] * early;
                        cnt += 1;
                    }
                }
                if cnt > 0 {
                    s += sum_b / (cnt as f32);
                }
            } else if enc.card_id >= 0 && (enc.card_id as usize) < weights.card_vocab {
                let base = (enc.card_id as usize) * 3;
                s += rh.card_b[base] + rh.card_b[base + 1] * urgent + rh.card_b[base + 2] * early;
            }
            if enc.multi_card_len > 1 && enc.multi_is_negative {
                let mut sum_b = 0.0f32;
                let mut cnt = 0u32;
                for &cid in &enc.multi_card_ids[..enc.multi_card_len as usize] {
                    let idx = usize::from(cid);
                    if idx < weights.card_vocab {
                        sum_b += rh.sel_b[idx];
                        cnt += 1;
                    }
                }
                if cnt > 0 {
                    s += sum_b / (cnt as f32);
                }
            } else if enc.select_card_id >= 0 && (enc.select_card_id as usize) < weights.card_vocab
            {
                s += rh.sel_b[enc.select_card_id as usize];
            }
            if enc.potion_id >= 0 && (enc.potion_id as usize) < weights.potion_vocab {
                let base = (enc.potion_id as usize) * 3;
                s += rh.pot_b[base] + rh.pot_b[base + 1] * urgent + rh.pot_b[base + 2] * lethal;
            }
            if enc.target_monster_kind >= 0
                && (enc.target_monster_kind as usize) < weights.monster_vocab
            {
                s += rh.tgt_b[enc.target_monster_kind as usize];
            }
            *dst = f64::from(s);
        }
    });

    let mut order = [0usize; 64];
    for (i, slot) in order[..n].iter_mut().enumerate() {
        *slot = i;
    }
    order[..n].sort_unstable_by_key(|&i| action_sort_key(&actions[i]));

    if rollout_temp <= 1e-4 {
        let mut best_i = order[0];
        let mut best_s = scores[best_i];
        for &i in &order[1..n] {
            if scores[i] > best_s {
                best_s = scores[i];
                best_i = i;
            }
        }
        return actions[best_i];
    }

    let inv_t = 1.0 / rollout_temp.max(1e-4);
    let mut max_l = f64::NEG_INFINITY;
    for &i in &order[..n] {
        if scores[i] > max_l {
            max_l = scores[i];
        }
    }
    let mut exps = [0.0f64; 64];
    let mut sum = 0.0f64;
    for &i in &order[..n] {
        let e = ((scores[i] - max_l) * inv_t).clamp(-40.0, 0.0).exp();
        exps[i] = e;
        sum += e;
    }
    if sum <= 0.0 {
        return actions[order[0]];
    }
    let mut r = rng.unit() * sum;
    for &i in &order[..n] {
        r -= exps[i];
        if r < 0.0 {
            return actions[i];
        }
    }
    actions[order[n - 1]]
}

/// Dispatches combat evaluation to a per-character specialist [`NeuralPolicy`]
/// based on `HotState::reward_card_pool`, falling back to `default` when no
/// character-specific model is registered.
pub struct PerCharacterNeuralPolicy {
    default: NeuralPolicy,
    /// Indexed by `[Ironclad, Silent, Defect, Necrobinder, Regent, Fool]`.
    by_character: [Option<NeuralPolicy>; 6],
}

impl PerCharacterNeuralPolicy {
    #[must_use]
    pub fn new(default: NeuralPolicy) -> Self {
        Self {
            default,
            by_character: [None, None, None, None, None, None],
        }
    }

    /// Map a `RewardPool` to its slot index in `by_character`.
    #[inline]
    fn pool_index(pool: RewardPool) -> usize {
        match pool {
            RewardPool::Ironclad => 0,
            RewardPool::Silent => 1,
            RewardPool::Defect => 2,
            RewardPool::Necrobinder => 3,
            RewardPool::Regent => 4,
            RewardPool::Fool => 5,
        }
    }

    /// Parse a character name (case-insensitive) to a [`RewardPool`].
    #[must_use]
    pub fn parse_character(name: &str) -> Option<RewardPool> {
        match name.trim().to_ascii_uppercase().as_str() {
            "IRONCLAD" => Some(RewardPool::Ironclad),
            "SILENT" => Some(RewardPool::Silent),
            "DEFECT" => Some(RewardPool::Defect),
            "NECROBINDER" => Some(RewardPool::Necrobinder),
            "REGENT" => Some(RewardPool::Regent),
            "FOOL" => Some(RewardPool::Fool),
            _ => None,
        }
    }

    pub fn set_character(&mut self, pool: RewardPool, policy: NeuralPolicy) {
        self.by_character[Self::pool_index(pool)] = Some(policy);
    }

    #[inline]
    fn select(&self, state: &HotState) -> &NeuralPolicy {
        if let Some(pool) = state.reward_card_pool
            && let Some(ref specialist) = self.by_character[Self::pool_index(pool)]
        {
            return specialist;
        }
        &self.default
    }

    #[must_use]
    pub fn greedy_action(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
    ) -> Action {
        self.select(state)
            .greedy_action(state, know, catalog, actions, initial_enemy_hp)
    }
}

impl IsmctsPolicy for PerCharacterNeuralPolicy {
    fn uses_puct(&self) -> bool {
        self.default.uses_puct()
    }

    fn puct_c(&self) -> f64 {
        self.default.puct_c()
    }

    fn fpu_reduction(&self) -> f64 {
        self.default.fpu_reduction()
    }

    fn leaf_value_weight(&self) -> f64 {
        self.default.leaf_value_weight()
    }

    fn evaluate(
        &self,
        state: &HotState,
        know: &DrawKnowledge,
        catalog: &Catalog,
        actions: &[Action],
        initial_enemy_hp: i32,
    ) -> Option<NodeEvaluation> {
        self.select(state)
            .evaluate(state, know, catalog, actions, initial_enemy_hp)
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
        self.select(state).evaluate_with_holdback(
            state,
            know,
            catalog,
            actions,
            initial_enemy_hp,
            holdback,
            drinks_used,
        )
    }

    fn rollout_action(
        &self,
        state: &HotState,
        catalog: &Catalog,
        actions: &[Action],
        end_weight: f64,
        rng: &mut PolicyRng,
    ) -> Action {
        self.select(state)
            .rollout_action(state, catalog, actions, end_weight, rng)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boundary::HotBoundary;
    use crate::canonical::CanonicalStateV2;
    use crate::engine::LegalActionBuffer;
    use crate::hidden::STREAMS;
    use std::sync::Arc;

    fn sample_fixture_root() -> (HotState, Catalog) {
        let corpus: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/exact_solve_corpus_v1.json")).unwrap();
        let doc: CanonicalStateV2 =
            serde_json::from_value(corpus["rows"][0]["entry"].clone()).unwrap();
        let catalog = HotBoundary::catalog_from_canonical(&doc).unwrap();
        let state = HotBoundary::from_canonical(&doc, &catalog).unwrap();
        engine::admit(&doc, &state, &catalog).unwrap();
        (state, catalog)
    }

    fn scramble_hidden(state: &HotState, know: &DrawKnowledge, seed: u64) -> HotState {
        let mut s = state.clone();
        let draw = s.piles.get_mut(PileId::Draw).make_mut();
        let start = know.top.len();
        let end = draw.len().saturating_sub(know.bottom.len());
        if end > start {
            draw[start..end].reverse();
            if end - start >= 3 {
                draw.swap(start, start + 1);
            }
        }
        for (i, &stream) in STREAMS.iter().enumerate() {
            let mut st = s.rng.get(stream);
            st.words[0] ^= seed
                .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                .wrapping_add(i as u64);
            st.words[1] ^= seed.rotate_left(17).wrapping_add(0x1234_5678);
            s.rng.set(stream, st);
        }
        s
    }

    #[test]
    fn observation_encoder_is_bit_exact_hidden_info_invariant() {
        let (root, catalog) = sample_fixture_root();
        let draw_uids: Vec<u32> = root
            .piles
            .get(PileId::Draw)
            .as_slice()
            .iter()
            .map(|c| c.uid)
            .collect();
        let know = if draw_uids.len() >= 3 {
            DrawKnowledge {
                top: vec![draw_uids[0]],
                bottom: vec![*draw_uids.last().unwrap()],
            }
        } else {
            DrawKnowledge::none()
        };
        let scrambled = scramble_hidden(&root, &know, 42);
        let mut buf = LegalActionBuffer::new();
        let actions = engine::legal_actions_checked(&root, &catalog, &mut buf)
            .unwrap()
            .to_vec();
        let mut rev_actions = actions.clone();
        rev_actions.reverse();

        let summaries = CatalogSummary::build(&catalog);
        let init_hp = crate::search::enemy_hp(&root);
        let (s1, a1) = encode_observation(&root, &know, &catalog, &summaries, &actions, init_hp);
        let (s2, a2) =
            encode_observation(&scrambled, &know, &catalog, &summaries, &actions, init_hp);
        assert_eq!(
            s1, s2,
            "encoded state must be bit-exact invariant to hidden state"
        );
        assert_eq!(
            a1, a2,
            "encoded actions must be bit-exact invariant to hidden state"
        );

        // Also check neural policy bit-exact invariance, including under action permutation!
        let nn =
            NeuralPolicy::new(NeuralWeights::dummy_for_test(), NeuralConfig::default()).unwrap();
        let e1 = nn
            .evaluate(&root, &know, &catalog, &actions, init_hp)
            .unwrap();
        let e2 = nn
            .evaluate(&scrambled, &know, &catalog, &actions, init_hp)
            .unwrap();
        let e3 = nn
            .evaluate(&scrambled, &know, &catalog, &rev_actions, init_hp)
            .unwrap();
        assert_eq!(e1.value, e2.value);
        assert_eq!(e1.win_prob, e2.win_prob);
        assert_eq!(e1.final_hp_frac, e2.final_hp_frac);
        assert_eq!(e1.priors, e2.priors);
        // Reversed actions must yield reversed priors bit-for-bit!
        let mut e3_rev = e3.priors.clone();
        e3_rev.reverse();
        assert_eq!(
            e1.priors, e3_rev,
            "priors must be permutation-equivariant bit-for-bit"
        );
        assert_eq!(e1.value, e3.value);

        // Check heuristic policy bit-exact invariance on rollouts & priors!
        let heur = HeuristicPolicy::puct();
        let h1 = heur
            .evaluate(&root, &know, &catalog, &actions, init_hp)
            .unwrap();
        let h2 = heur
            .evaluate(&scrambled, &know, &catalog, &actions, init_hp)
            .unwrap();
        assert_eq!(h1.priors, h2.priors);
        for seed in 1..20 {
            let mut r1 = PolicyRng(seed);
            let mut r2 = PolicyRng(seed);
            let act1 = heur.rollout_action(&root, &catalog, &actions, 0.05, &mut r1);
            let act2 = heur.rollout_action(&scrambled, &catalog, &rev_actions, 0.05, &mut r2);
            assert_eq!(
                act1, act2,
                "heuristic rollout must be hidden-info & order invariant"
            );
        }
    }

    #[test]
    fn search_with_policy_uniform_is_bit_identical_to_search() {
        let (root, catalog) = sample_fixture_root();
        let params = crate::ismcts::IsmctsParams::new(crate::ismcts::Information::Hidden, 128, 7);
        let a = crate::ismcts::search(&root, &DrawKnowledge::none(), &catalog, &params).unwrap();
        let b = crate::ismcts::search_with_policy(
            &root,
            &DrawKnowledge::none(),
            &catalog,
            &params,
            &UniformPolicy,
            None,
        )
        .unwrap();
        assert_eq!(a.recommended, b.recommended);
        assert_eq!(a.iterations, b.iterations);
        assert_eq!(a.transitions, b.transitions);
        assert_eq!(a.nodes, b.nodes);
        assert_eq!(a.root.len(), b.root.len());
        for (sa, sb) in a.root.iter().zip(b.root.iter()) {
            assert_eq!(sa.action, sb.action);
            assert_eq!(sa.visits, sb.visits);
            assert_eq!(sa.mean.to_bits(), sb.mean.to_bits());
            assert_eq!(sa.win_rate.to_bits(), sb.win_rate.to_bits());
            assert_eq!(sa.mean_final_hp.to_bits(), sb.mean_final_hp.to_bits());
        }
    }

    #[test]
    fn search_with_heuristic_and_neural_policies_is_hidden_info_invariant() {
        let (root, catalog) = sample_fixture_root();
        let know = DrawKnowledge::none();
        let scrambled = scramble_hidden(&root, &know, 999);
        let params = crate::ismcts::IsmctsParams::new(crate::ismcts::Information::Hidden, 96, 11);

        let heur_roll = HeuristicPolicy::rollout_only();
        let heur_puct = HeuristicPolicy::puct();
        let nn_hybrid = NeuralPolicy::new(
            NeuralWeights::dummy_for_test(),
            NeuralConfig {
                leaf_value_weight: 0.35,
                ..NeuralConfig::default()
            },
        )
        .unwrap();
        let nn_pure_val = NeuralPolicy::new(
            NeuralWeights::dummy_for_test(),
            NeuralConfig {
                leaf_value_weight: 1.0,
                ..NeuralConfig::default()
            },
        )
        .unwrap();

        for (label, policy) in [
            ("heuristic_rollout", &heur_roll as &dyn IsmctsPolicy),
            ("heuristic_puct", &heur_puct as &dyn IsmctsPolicy),
            ("neural_hybrid", &nn_hybrid as &dyn IsmctsPolicy),
            ("neural_pure_value", &nn_pure_val as &dyn IsmctsPolicy),
        ] {
            let r1 =
                crate::ismcts::search_with_policy(&root, &know, &catalog, &params, policy, None)
                    .unwrap();
            let r2 = crate::ismcts::search_with_policy(
                &scrambled, &know, &catalog, &params, policy, None,
            )
            .unwrap();
            assert!(
                r1.recommended.is_some(),
                "{label}: must recommend an action"
            );
            assert_eq!(r1.iterations, 96, "{label}: exact iteration budget");
            assert_eq!(
                r1.recommended, r2.recommended,
                "{label}: hidden-info search must not depend on hidden draw order / RNG words"
            );
            assert_eq!(
                r1.nodes, r2.nodes,
                "{label}: identical tree size across worlds"
            );
        }
    }

    #[test]
    fn neural_weights_validate_rejects_bad_shapes() {
        let mut w = NeuralWeights::dummy_for_test();
        assert!(w.validate().is_ok());
        w.value_w.pop();
        assert!(w.validate().is_err());
    }

    #[test]
    fn neural_v3_weights_validate_and_are_hidden_info_invariant() {
        let mut w = NeuralWeights::dummy_for_test();
        w.version = 3;
        let vin = w.val_in_dim();
        assert_eq!(vin, w.state_in_dim() - w.aux_emb_dim);
        // v2-sized val_fc1_w must be rejected for version 3
        assert!(w.validate().is_err());
        w.val_fc1_w = (0..w.val_hidden * vin)
            .map(|i| (((i * 37) % 101) as f32 - 50.0) * 0.002)
            .collect();
        assert!(w.validate().is_ok());

        let (root, catalog) = sample_fixture_root();
        let know = DrawKnowledge::none();
        let scrambled = scramble_hidden(&root, &know, 1337);
        let params = crate::ismcts::IsmctsParams::new(crate::ismcts::Information::Hidden, 64, 19);
        let policy = NeuralPolicy::new(w, NeuralConfig::default()).unwrap();
        let r1 = crate::ismcts::search_with_policy(&root, &know, &catalog, &params, &policy, None)
            .unwrap();
        let r2 =
            crate::ismcts::search_with_policy(&scrambled, &know, &catalog, &params, &policy, None)
                .unwrap();
        assert!(r1.recommended.is_some());
        assert_eq!(r1.recommended, r2.recommended);
        assert_eq!(r1.nodes, r2.nodes);
    }

    #[test]
    fn neural_evaluate_tls_matches_public_encode_and_forward() {
        let (root, catalog) = sample_fixture_root();
        let know = DrawKnowledge::none();
        let mut buf = LegalActionBuffer::new();
        let actions = engine::legal_actions_checked(&root, &catalog, &mut buf)
            .unwrap()
            .to_vec();
        let summaries = CatalogSummary::build(&catalog);
        let init_hp = crate::search::enemy_hp(&root);
        let nn =
            NeuralPolicy::new(NeuralWeights::dummy_for_test(), NeuralConfig::default()).unwrap();

        let (es, eas) = encode_observation(&root, &know, &catalog, &summaries, &actions, init_hp);
        let (val, wp, hp, logits) = nn.forward(&es, &eas);
        let mut expected_priors = canonical_softmax(&actions, &logits, nn.config.prior_temp);
        let eps = 0.03f32;
        let u = eps / actions.len().max(1) as f32;
        for p in &mut expected_priors {
            *p = *p * (1.0 - eps) + u;
        }

        // Evaluate twice back-to-back to also catch stale TLS scratch state.
        let e1 = nn
            .evaluate(&root, &know, &catalog, &actions, init_hp)
            .unwrap();
        let e2 = nn
            .evaluate(&root, &know, &catalog, &actions, init_hp)
            .unwrap();
        assert_eq!(e1.value, Some(val));
        assert_eq!(e1.win_prob, Some(wp));
        assert_eq!(e1.final_hp_frac, Some(hp));
        assert_eq!(e1.priors, expected_priors);
        assert_eq!(e1.value, e2.value);
        assert_eq!(e1.priors, e2.priors);
    }

    #[test]
    fn search_budget_adaptive_honors_min_iterations_and_hard_cap() {
        let (root, catalog) = sample_fixture_root();
        let know = DrawKnowledge::none();
        let params = crate::ismcts::IsmctsParams::new(crate::ismcts::Information::Hidden, 500, 29);
        let policy =
            NeuralPolicy::new(NeuralWeights::dummy_for_test(), NeuralConfig::default()).unwrap();

        // Soft limit 0 ms with min_iterations=40 and generous hard limit must run >= 40 iters.
        let r = crate::ismcts::search_with_policy_budget(
            &root,
            &know,
            &catalog,
            &params,
            &policy,
            crate::ismcts::SearchBudget::adaptive(40, Some(0), Some(10_000)),
        )
        .unwrap();
        assert_eq!(
            r.iterations, 40,
            "must complete min_iterations before soft 0ms stops it"
        );
        assert!(r.recommended.is_some());

        // Hard limit 0 ms must stop after 1 iteration even when min_iterations is large.
        let r_hard = crate::ismcts::search_with_policy_budget(
            &root,
            &know,
            &catalog,
            &params,
            &policy,
            crate::ismcts::SearchBudget::adaptive(400, Some(0), Some(0)),
        )
        .unwrap();
        assert_eq!(
            r_hard.iterations, 1,
            "hard_max_millis=0 must preempt min_iterations"
        );
    }

    #[test]
    fn neural_v4_holdback_and_per_character_dispatch() {
        let mut w = NeuralWeights::dummy_for_test();
        w.version = 4;
        w.state_dense_dim = V4_STATE_DENSE_DIM;
        let sin = w.state_in_dim();
        let vin = w.val_in_dim();
        assert_eq!(
            sin,
            V4_STATE_DENSE_DIM + 3 * w.card_emb_dim + 4 * w.aux_emb_dim
        );
        assert_eq!(vin, sin - w.aux_emb_dim);
        w.state_fc1_w = (0..w.state_hidden * sin)
            .map(|i| (((i * 29) % 97) as f32 - 48.0) * 0.002)
            .collect();
        w.val_fc1_w = (0..w.val_hidden * vin)
            .map(|i| (((i * 37) % 101) as f32 - 50.0) * 0.002)
            .collect();
        assert!(w.validate().is_ok());

        let (root, catalog) = sample_fixture_root();
        let know = DrawKnowledge::none();
        let scrambled = scramble_hidden(&root, &know, 4242);
        let mut buf = LegalActionBuffer::new();
        let actions = engine::legal_actions_checked(&root, &catalog, &mut buf)
            .unwrap()
            .to_vec();
        let summaries = CatalogSummary::build(&catalog);
        let init_hp = crate::search::enemy_hp(&root);

        // Holdback features d[88..93] must distinguish unlimited vs no-potions.
        let (es_unlim, _) = encode_observation_with_holdback(
            &root,
            &know,
            &catalog,
            &summaries,
            &actions,
            init_hp,
            PotionHoldback::unlimited(),
            0,
        );
        let (es_nopot, _) = encode_observation_with_holdback(
            &root,
            &know,
            &catalog,
            &summaries,
            &actions,
            init_hp,
            PotionHoldback::no_potions(),
            0,
        );
        assert_eq!(es_unlim.dense[89], 1.0);
        assert_eq!(es_unlim.dense[92], 0.0);
        assert_eq!(es_nopot.dense[88], 0.0);
        assert_eq!(es_nopot.dense[89], 0.0);
        assert_eq!(es_nopot.dense[90], 1.0);
        assert_eq!(es_nopot.dense[92], 1.0);

        // Bit-exact hidden-info invariance with v4 weights & active holdback.
        let mut params =
            crate::ismcts::IsmctsParams::new(crate::ismcts::Information::Hidden, 64, 23);
        params.holdback = PotionHoldback::no_potions();
        let policy = NeuralPolicy::new(w.clone(), NeuralConfig::default()).unwrap();
        let r1 = crate::ismcts::search_with_policy(&root, &know, &catalog, &params, &policy, None)
            .unwrap();
        let r2 =
            crate::ismcts::search_with_policy(&scrambled, &know, &catalog, &params, &policy, None)
                .unwrap();
        assert_eq!(r1.recommended, r2.recommended);
        assert_eq!(r1.nodes, r2.nodes);

        // PerCharacterNeuralPolicy dispatches to specialist when registered.
        let fallback =
            NeuralPolicy::new(NeuralWeights::dummy_for_test(), NeuralConfig::default()).unwrap();
        let mut bundle = PerCharacterNeuralPolicy::new(fallback);
        if let Some(pool) = root.reward_card_pool {
            bundle.set_character(pool, NeuralPolicy::new(w, NeuralConfig::default()).unwrap());
            let e_spec = policy
                .evaluate_with_holdback(
                    &root,
                    &know,
                    &catalog,
                    &actions,
                    init_hp,
                    PotionHoldback::no_potions(),
                    0,
                )
                .unwrap();
            let e_bundle = bundle
                .evaluate_with_holdback(
                    &root,
                    &know,
                    &catalog,
                    &actions,
                    init_hp,
                    PotionHoldback::no_potions(),
                    0,
                )
                .unwrap();
            assert_eq!(e_spec.value, e_bundle.value);
            assert_eq!(e_spec.priors, e_bundle.priors);
        }
    }

    #[test]
    fn fast_learned_rollout_head_is_hidden_info_invariant() {
        let (root, catalog) = sample_fixture_root();
        let know = DrawKnowledge::none();
        let scrambled = scramble_hidden(&root, &know, 4242);

        let mut w = NeuralWeights::dummy_v4_for_test();
        w.rollout_head = Some(RolloutHead {
            ctx_dim: ROLLOUT_CTX_DIM,
            w_base: (0..V4_ACTION_DENSE_DIM)
                .map(|i| ((i as f32) * 0.13).sin())
                .collect(),
            w_ctx: (0..ROLLOUT_CTX_DIM * V4_ACTION_DENSE_DIM)
                .map(|i| ((i as f32) * 0.07).cos() * 0.2)
                .collect(),
            card_b: vec![0.05; w.card_vocab * 3],
            sel_b: vec![-0.02; w.card_vocab],
            pot_b: vec![0.03; w.potion_vocab * 3],
            tgt_b: vec![0.04; w.monster_vocab],
        });
        w.validate().unwrap();

        for temp in [0.0, 0.75, 1.0] {
            let policy = NeuralPolicy::new(
                w.clone(),
                NeuralConfig {
                    rollout_kind: NeuralRolloutKind::FastLearned,
                    rollout_temp: temp,
                    ..NeuralConfig::default()
                },
            )
            .unwrap();
            let params =
                crate::ismcts::IsmctsParams::new(crate::ismcts::Information::Hidden, 40, 9911);
            let r1 =
                crate::ismcts::search_with_policy(&root, &know, &catalog, &params, &policy, None)
                    .unwrap();
            let r2 = crate::ismcts::search_with_policy(
                &scrambled, &know, &catalog, &params, &policy, None,
            )
            .unwrap();
            assert_eq!(r1.recommended, r2.recommended);
            assert_eq!(r1.nodes, r2.nodes);
            assert_eq!(r1.transitions, r2.transitions);
        }
    }

    #[test]
    fn neural_v5_consequences_and_zero_init_parity() {
        let (root, catalog) = sample_fixture_root();
        let know = DrawKnowledge::none();
        let scrambled = scramble_hidden(&root, &know, 7777);
        let mut buf = LegalActionBuffer::new();
        let actions = engine::legal_actions_checked(&root, &catalog, &mut buf)
            .unwrap()
            .to_vec();
        let summaries = CatalogSummary::build(&catalog);
        let init_hp = crate::search::enemy_hp(&root);

        // Zero-init surgery from v4 -> v5 must produce bit-identical value & policy logits!
        let w4 = NeuralWeights::dummy_v4_for_test();
        let mut w5_zero = w4.clone();
        w5_zero.version = 5;
        w5_zero.state_dense_dim = STATE_DENSE_DIM;
        w5_zero.action_dense_dim = ACTION_DENSE_DIM;
        let pad_s = STATE_DENSE_DIM - V4_STATE_DENSE_DIM;
        let pad_a = ACTION_DENSE_DIM - V4_ACTION_DENSE_DIM;
        let sin4 = w4.state_in_dim();
        let vin4 = w4.val_in_dim();
        let ain4 = w4.act_in_dim();
        let mut s_fc1 = Vec::with_capacity(w4.state_hidden * (sin4 + pad_s));
        for r in 0..w4.state_hidden {
            let row = &w4.state_fc1_w[r * sin4..(r + 1) * sin4];
            s_fc1.extend_from_slice(&row[..V4_STATE_DENSE_DIM]);
            s_fc1.extend(std::iter::repeat_n(0.0f32, pad_s));
            s_fc1.extend_from_slice(&row[V4_STATE_DENSE_DIM..]);
        }
        w5_zero.state_fc1_w = s_fc1;
        let mut v_fc1 = Vec::with_capacity(w4.val_hidden * (vin4 + pad_s));
        for r in 0..w4.val_hidden {
            let row = &w4.val_fc1_w[r * vin4..(r + 1) * vin4];
            v_fc1.extend_from_slice(&row[..V4_STATE_DENSE_DIM]);
            v_fc1.extend(std::iter::repeat_n(0.0f32, pad_s));
            v_fc1.extend_from_slice(&row[V4_STATE_DENSE_DIM..]);
        }
        w5_zero.val_fc1_w = v_fc1;
        let mut a_feat = Vec::with_capacity(w4.action_hidden * (ain4 + pad_a));
        for r in 0..w4.action_hidden {
            let row = &w4.act_feat_w[r * ain4..(r + 1) * ain4];
            a_feat.extend_from_slice(&row[..V4_ACTION_DENSE_DIM]);
            a_feat.extend(std::iter::repeat_n(0.0f32, pad_a));
            a_feat.extend_from_slice(&row[V4_ACTION_DENSE_DIM..]);
        }
        w5_zero.act_feat_w = a_feat;
        w5_zero.validate().unwrap();

        let p4 = NeuralPolicy::new(w4, NeuralConfig::default()).unwrap();
        let p5z = NeuralPolicy::new(w5_zero, NeuralConfig::default()).unwrap();
        let (es, eas) = encode_observation(&root, &know, &catalog, &summaries, &actions, init_hp);
        for &v in &es.dense {
            assert!(v.is_finite(), "v5 state dense contains non-finite value");
        }
        for ea in &eas {
            for &v in &ea.dense {
                assert!(v.is_finite(), "v5 action dense contains non-finite value");
            }
        }
        let (r4, wp4, hp4, l4) = p4.forward(&es, &eas);
        let (r5, wp5, hp5, l5) = p5z.forward(&es, &eas);
        assert!((r4 - r5).abs() < 1e-6);
        assert!((wp4 - wp5).abs() < 1e-6);
        assert!((hp4 - hp5).abs() < 1e-6);
        for (a, b) in l4.iter().zip(l5.iter()) {
            assert!((a - b).abs() < 1e-6);
        }

        // Full v5 + 48-dim RolloutHead hidden-info invariance check.
        let mut w5 = NeuralWeights::dummy_v5_for_test();
        w5.rollout_head = Some(RolloutHead {
            ctx_dim: ROLLOUT_CTX_DIM,
            w_base: (0..ACTION_DENSE_DIM)
                .map(|i| ((i as f32) * 0.11).sin())
                .collect(),
            w_ctx: (0..ROLLOUT_CTX_DIM * ACTION_DENSE_DIM)
                .map(|i| ((i as f32) * 0.05).cos() * 0.15)
                .collect(),
            card_b: vec![0.04; w5.card_vocab * 3],
            sel_b: vec![-0.01; w5.card_vocab],
            pot_b: vec![0.02; w5.potion_vocab * 3],
            tgt_b: vec![0.03; w5.monster_vocab],
        });
        w5.validate().unwrap();
        let pol5 = NeuralPolicy::new(
            w5,
            NeuralConfig {
                rollout_kind: NeuralRolloutKind::FastLearned,
                rollout_temp: 0.5,
                ..NeuralConfig::default()
            },
        )
        .unwrap();
        let params = crate::ismcts::IsmctsParams::new(crate::ismcts::Information::Hidden, 48, 555);
        let res1 = crate::ismcts::search_with_policy(&root, &know, &catalog, &params, &pol5, None)
            .unwrap();
        let res2 =
            crate::ismcts::search_with_policy(&scrambled, &know, &catalog, &params, &pol5, None)
                .unwrap();
        assert_eq!(res1.recommended, res2.recommended);
        assert_eq!(res1.nodes, res2.nodes);
        assert_eq!(res1.transitions, res2.transitions);
    }

    #[test]
    fn neural_v6_action_set_pool_zero_init_and_hidden_invariance() {
        let (root, catalog) = sample_fixture_root();
        let know = DrawKnowledge::none();
        let scrambled = scramble_hidden(&root, &know, 8888);
        let mut buf = LegalActionBuffer::new();
        let actions = engine::legal_actions_checked(&root, &catalog, &mut buf)
            .unwrap()
            .to_vec();
        let summaries = CatalogSummary::build(&catalog);
        let init_hp = crate::search::enemy_hp(&root);

        // Zero-init surgery from v5 -> v6 must produce bit-identical value & policy logits.
        let w5 = NeuralWeights::dummy_v5_for_test();
        let mut w6_zero = w5.clone();
        w6_zero.version = 6;
        let ah = w5.action_hidden;
        let vin5 = w5.val_in_dim();
        let mut v_fc1 = Vec::with_capacity(w5.val_hidden * (vin5 + 2 * ah));
        for r in 0..w5.val_hidden {
            let row = &w5.val_fc1_w[r * vin5..(r + 1) * vin5];
            v_fc1.extend_from_slice(row);
            v_fc1.extend(std::iter::repeat_n(0.0f32, 2 * ah));
        }
        w6_zero.val_fc1_w = v_fc1;
        w6_zero.act_self_w = vec![0.02; ah * ah];
        w6_zero.act_ctx_w = vec![-0.01; ah * 2 * ah];
        w6_zero.act_pool_b = vec![0.0; ah];
        w6_zero.act_pool_out_w = vec![0.0; ah];
        w6_zero.validate().unwrap();

        let p5 = NeuralPolicy::new(w5, NeuralConfig::default()).unwrap();
        let p6z = NeuralPolicy::new(w6_zero, NeuralConfig::default()).unwrap();
        let (es, eas) = encode_observation(&root, &know, &catalog, &summaries, &actions, init_hp);
        let (r5, wp5, hp5, l5) = p5.forward(&es, &eas);
        let (r6, wp6, hp6, l6) = p6z.forward(&es, &eas);
        assert!((r5 - r6).abs() < 1e-6);
        assert!((wp5 - wp6).abs() < 1e-6);
        assert!((hp5 - hp6).abs() < 1e-6);
        for (a, b) in l5.iter().zip(l6.iter()) {
            assert!((a - b).abs() < 1e-6);
        }

        // Empty-actions fallback must succeed cleanly.
        let (r_empty, _, _, l_empty) = p6z.forward(&es, &[]);
        assert!(r_empty.is_finite());
        assert!(l_empty.is_empty());

        // Non-zero v6 ActionSetPool + RolloutHead hidden-information invariance check.
        let mut w6 = NeuralWeights::dummy_v6_for_test();
        w6.rollout_head = Some(RolloutHead {
            ctx_dim: ROLLOUT_CTX_DIM,
            w_base: (0..ACTION_DENSE_DIM)
                .map(|i| ((i as f32) * 0.11).sin())
                .collect(),
            w_ctx: (0..ROLLOUT_CTX_DIM * ACTION_DENSE_DIM)
                .map(|i| ((i as f32) * 0.05).cos() * 0.15)
                .collect(),
            card_b: vec![0.04; w6.card_vocab * 3],
            sel_b: vec![-0.01; w6.card_vocab],
            pot_b: vec![0.02; w6.potion_vocab * 3],
            tgt_b: vec![0.03; w6.monster_vocab],
        });
        w6.validate().unwrap();
        let pol6 = NeuralPolicy::new(
            w6,
            NeuralConfig {
                rollout_kind: NeuralRolloutKind::FastLearned,
                rollout_temp: 0.5,
                ..NeuralConfig::default()
            },
        )
        .unwrap();
        let params = crate::ismcts::IsmctsParams::new(crate::ismcts::Information::Hidden, 48, 666);
        let res1 = crate::ismcts::search_with_policy(&root, &know, &catalog, &params, &pol6, None)
            .unwrap();
        let res2 =
            crate::ismcts::search_with_policy(&scrambled, &know, &catalog, &params, &pol6, None)
                .unwrap();
        assert_eq!(res1.recommended, res2.recommended);
        assert_eq!(res1.nodes, res2.nodes);
        assert_eq!(res1.transitions, res2.transitions);
    }

    #[test]
    fn v7_option_index_polarity_damage_caps_and_hidden_invariance() {
        let (root, catalog) = sample_fixture_root();
        let know = DrawKnowledge::none();
        let summaries = CatalogSummary::build(&catalog);

        // 1. Toasty Mittens OptionIndex selection: v6 stays ordinal (a[4]=1),
        //    v7 resolves to negative polarity via select_card_id with a[38]=1.
        let mut state = root.clone();
        let hand = state.piles.get(PileId::Hand).as_slice().to_vec();
        assert!(hand.len() >= 2);
        let entries: Vec<crate::hot::FrozenAutoBatchEntry> = hand
            .iter()
            .copied()
            .map(|card| crate::hot::FrozenAutoBatchEntry {
                card,
                state: state.card_states.get(card.uid),
            })
            .collect();
        state
            .fanouts
            .set_batch_nine_relic_pending(Some(crate::hot::RelicPendingRecord {
                kind: crate::hot::RelicPendingKind::ToastyMittens,
                entries,
            }));
        state.pending = Some(Arc::new(crate::hot::PendingSelection::relic_selection()));
        let actions: Vec<Action> = (0..hand.len() as u32)
            .map(|i| Action::Select {
                answer: SelectionAnswer::OptionIndex(i),
            })
            .collect();
        let (_, enc_v6) = encode_observation_with_holdback(
            &state,
            &know,
            &catalog,
            &summaries,
            &actions,
            50,
            PotionHoldback::unlimited(),
            0,
        );
        let (_, enc_v7) = encode_observation_v7_with_holdback(
            &state,
            &know,
            &catalog,
            &summaries,
            &actions,
            50,
            PotionHoldback::unlimited(),
            0,
        );
        for (a6, a7) in enc_v6.iter().zip(enc_v7.iter()) {
            assert_eq!(a6.dense[4], 1.0);
            assert_eq!(a6.card_id, -1);
            assert_eq!(a6.select_card_id, -1);
            assert_eq!(a7.dense[3], 1.0);
            assert_eq!(a7.dense[4], 0.0);
            assert_eq!(a7.dense[37], 1.0);
            assert_eq!(a7.dense[38], 1.0);
            assert_eq!(a7.dense[39], 0.0);
            assert_eq!(a7.card_id, -1);
            assert!(a7.select_card_id > 0);
        }

        // 2. v7 NeuralWeights validate & are bit-exact hidden-info invariant.
        let mut w7 = NeuralWeights::dummy_v6_for_test();
        w7.version = 7;
        w7.rollout_head = Some(RolloutHead {
            ctx_dim: ROLLOUT_CTX_DIM,
            w_base: (0..ACTION_DENSE_DIM)
                .map(|i| ((i as f32) * 0.11).sin())
                .collect(),
            w_ctx: (0..ROLLOUT_CTX_DIM * ACTION_DENSE_DIM)
                .map(|i| ((i as f32) * 0.05).cos() * 0.15)
                .collect(),
            card_b: vec![0.04; w7.card_vocab * 3],
            sel_b: vec![-0.01; w7.card_vocab],
            pot_b: vec![0.02; w7.potion_vocab * 3],
            tgt_b: vec![0.03; w7.monster_vocab],
        });
        w7.validate().unwrap();
        let pol7 = NeuralPolicy::new(
            w7,
            NeuralConfig {
                rollout_kind: NeuralRolloutKind::FastLearned,
                rollout_temp: 0.5,
                ..NeuralConfig::default()
            },
        )
        .unwrap();
        let mut scrambled = root.clone();
        scrambled.piles.get_mut(PileId::Draw).make_mut().reverse();
        let params = crate::ismcts::IsmctsParams::new(crate::ismcts::Information::Hidden, 48, 777);
        let r1 = crate::ismcts::search_with_policy(&root, &know, &catalog, &params, &pol7, None)
            .unwrap();
        let r2 =
            crate::ismcts::search_with_policy(&scrambled, &know, &catalog, &params, &pol7, None)
                .unwrap();
        assert_eq!(r1.recommended, r2.recommended);
        assert_eq!(r1.nodes, r2.nodes);
        assert_eq!(r1.transitions, r2.transitions);
    }

    #[test]
    fn dot_and_dot4_variants_are_bit_exact_against_scalar_reference() {
        fn ref_dot(a: &[f32], b: &[f32]) -> f32 {
            let n = a.len().min(b.len());
            let mut acc = [0.0f32; 8];
            let mut i = 0;
            while i + 8 <= n {
                for k in 0..8 {
                    acc[k] += a[i + k] * b[i + k];
                }
                i += 8;
            }
            let mut sum =
                ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7]));
            while i < n {
                sum += a[i] * b[i];
                i += 1;
            }
            sum
        }

        for n in [0usize, 1, 7, 8, 13, 16, 48, 64, 97, 128] {
            let x: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.37 - 1.2).sin()).collect();
            let w: Vec<f32> = (0..4 * n)
                .map(|i| ((i as f32) * 0.19 + 0.4).cos() * 1.7)
                .collect();
            let d4 = dot4(&w, n, &x);
            for r in 0..4 {
                let row = &w[r * n..(r + 1) * n];
                let expected = ref_dot(row, &x);
                assert_eq!(
                    dot(row, &x).to_bits(),
                    expected.to_bits(),
                    "dot n={n} r={r}"
                );
                assert_eq!(d4[r].to_bits(), expected.to_bits(), "dot4 n={n} r={r}");
            }
        }

        // Sparse 8-aligned segments match dense `dot4` bit-for-bit when skipped ranges are zero.
        let stride = 96usize;
        let mut x = vec![0.0f32; stride];
        for i in (0..48).chain(64..80) {
            x[i] = ((i as f32) * 0.23 - 0.5).sin();
        }
        let w: Vec<f32> = (0..4 * stride)
            .map(|i| ((i as f32) * 0.13 + 0.7).cos())
            .collect();
        let dense = dot4(&w, stride, &x);
        let sparse = dot4_segs(&w, stride, &x, &[(0, 48), (64, 80)]);
        for r in 0..4 {
            assert_eq!(sparse[r].to_bits(), dense[r].to_bits(), "dot4_segs r={r}");
        }
    }

    #[test]
    fn catalog_policy_summary_has_no_aba_across_dropped_catalogs() {
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::ids::CardId;

        let build_one = |id: CardId| {
            let mut b = CatalogBuilder::new();
            b.intern(CardIdentity {
                id,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
            b.build()
        };
        // Repeatedly build, query, and drop distinct single-atom catalogs so
        // the allocator may reuse addresses while `atom_count()` stays 1.
        for _ in 0..16 {
            let c_strike = build_one(CardId::StrikeIronclad);
            assert!(c_strike.policy_summary().get(0).base_damage > 0);
            assert_eq!(c_strike.policy_summary().get(0).base_block, 0);
            drop(c_strike);

            let c_defend = build_one(CardId::DefendIronclad);
            assert_eq!(c_defend.policy_summary().get(0).base_damage, 0);
            assert!(c_defend.policy_summary().get(0).base_block > 0);
            drop(c_defend);
        }
    }

    /// #4623: Killing a low-HP Phrog Parasite into 4 Wrigglers must not drop
    /// `heuristic_value` or jump `v7` `d[54]` above 1.0, and `kills_all` /
    /// `eot_all_die_to_dot` / `wins_fight_incl_dot` must stay `false` while
    /// a death continuation (`Infested` or `SteamPressure`) is pending.
    #[test]
    fn phrog_parasite_lifecycle_hp_prevents_value_cliff_and_false_fight_win() {
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::hot::{HotCard, HotMonster, HotPile, PileId};
        use crate::ids::{CardId, MonsterKind};

        let mut b = CatalogBuilder::new();
        let strike_atom = b
            .intern(CardIdentity {
                id: CardId::StrikeIronclad,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        let catalog = b.build();
        let summaries = catalog.policy_summary();

        let mut before = HotState::at_defaults();
        assert!(before.fanouts.set_ascension(10));
        before.hp = 50;
        before.max_hp = 80;
        before.energy = 3;
        *before.piles.get_mut(PileId::Hand) = HotPile::from_cards(vec![HotCard {
            uid: 1,
            atom: strike_atom,
            flags: 0,
        }]);
        let mut phrog = HotMonster::new(MonsterKind::PhrogParasite, 4);
        phrog.max_hp = 64;
        phrog
            .powers
            .set(PowerId::Poison, crate::powers::SlotWire::Int, 4);
        before.monsters_mut().push(phrog);

        let initial_hp = 64 + crate::search::pending_lifecycle_enemy_hp(&before);
        let ctx_before = StateContext::build(&before, &catalog);
        assert!(ctx_before.has_death_continuation);
        assert!(
            !ctx_before.eot_all_die_to_dot,
            "poison on Phrog Parasite must not flag eot_all_die_to_dot while Infested is pending"
        );
        let (v_before, _, _) = heuristic_value(&before, &ctx_before, initial_hp);

        let actions = vec![
            Action::Play {
                uid: 1,
                target: Some(0),
                selection: crate::engine::SelectionRef::NONE,
            },
            Action::EndTurn,
        ];
        let (enc_before, ea_before) = encode_observation_v7_with_holdback(
            &before,
            &DrawKnowledge::none(),
            &catalog,
            summaries,
            &actions,
            initial_hp,
            PotionHoldback::unlimited(),
            0,
        );
        assert_eq!(enc_before.dense[116], 0.0, "d[116] eot_all_die_to_dot");
        assert_eq!(ea_before[0].dense[23], 0.0, "a[23] kills_all");
        assert_eq!(ea_before[0].dense[46], 0.0, "a[46] wins_fight_incl_dot");

        // After killing Phrog into 4 stunned Wrigglers (80 HP total):
        let mut after = before.clone();
        after.monsters_mut()[0].hp = 0;
        for uid in 1..=4 {
            let mut w = HotMonster::new(MonsterKind::Wriggler, 20);
            w.uid = uid;
            w.max_hp = 20;
            w.spawn_noop = true;
            after.monsters_mut().push(w);
        }
        let ctx_after = StateContext::build(&after, &catalog);
        assert!(!ctx_after.has_death_continuation);
        let (v_after, _, _) = heuristic_value(&after, &ctx_after, initial_hp);
        assert!(
            v_after >= v_before,
            "killing 4-HP Phrog into Wrigglers must not drop heuristic_value: before={v_before} after={v_after}"
        );
        let (enc_after, _) = encode_observation_v7_with_holdback(
            &after,
            &DrawKnowledge::none(),
            &catalog,
            summaries,
            &[Action::EndTurn],
            initial_hp,
            PotionHoldback::unlimited(),
            0,
        );
        assert!(
            enc_after.dense[54] <= enc_before.dense[54],
            "d[54] remaining enemy HP ratio must decrease monotonically across Phrog death: before={} after={}",
            enc_before.dense[54],
            enc_after.dense[54]
        );
    }

    #[test]
    fn multicard_option_index_charge_and_guards_encode_and_score_sensibly() {
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::engine::{self, Action, SelectionAnswer, SelectionRef};
        use crate::hot::{HotCard, HotMonster, HotPile, HotState, PileId};
        use crate::ids::{CardId, MonsterKind};

        let mut b = CatalogBuilder::new();
        let charge_id = CardIdentity {
            id: CardId::Charge,
            upgrade: 1,
            enchantment: None,
        };
        let guards_id = CardIdentity {
            id: CardId::Guards,
            upgrade: 0,
            enchantment: None,
        };
        let seance_id = CardIdentity {
            id: CardId::Seance,
            upgrade: 0,
            enchantment: None,
        };
        let strike_id = CardIdentity {
            id: CardId::StrikeRegent,
            upgrade: 0,
            enchantment: None,
        };
        let infection_id = CardIdentity {
            id: CardId::Infection,
            upgrade: 0,
            enchantment: None,
        };
        let volley_id = CardIdentity {
            id: CardId::Volley,
            upgrade: 1,
            enchantment: None,
        };
        let quasar_id = CardIdentity {
            id: CardId::Quasar,
            upgrade: 1,
            enchantment: None,
        };
        for id in [
            charge_id,
            guards_id,
            seance_id,
            strike_id,
            infection_id,
            volley_id,
            quasar_id,
        ] {
            b.intern_reachable(id).unwrap();
        }
        let catalog = b.build();
        let summaries = catalog.policy_summary();
        let atom = |id: CardIdentity| catalog.atom(&id).unwrap();

        // 1. Charge!!+ pending 2-card draw selection
        let mut s = HotState::at_defaults();
        s.hp = 50;
        s.max_hp = 75;
        s.energy = 3;
        s.exact_piles = true;
        s.next_card_uid = 20;
        s.piles.set(
            PileId::Hand,
            HotPile::from_cards(vec![HotCard {
                uid: 1,
                atom: atom(charge_id),
                flags: 0,
            }]),
        );
        s.piles.set(
            PileId::Draw,
            HotPile::from_cards(vec![
                HotCard {
                    uid: 2,
                    atom: atom(strike_id),
                    flags: 0,
                },
                HotCard {
                    uid: 3,
                    atom: atom(infection_id),
                    flags: 0,
                },
                HotCard {
                    uid: 4,
                    atom: atom(volley_id),
                    flags: 0,
                },
                HotCard {
                    uid: 5,
                    atom: atom(quasar_id),
                    flags: 0,
                },
            ]),
        );
        let mut m = HotMonster::new(MonsterKind::Mawler, 60);
        m.max_hp = 60;
        s.monsters_mut().push(m);

        let mut ev = Vec::new();
        let after_charge = engine::apply_action_into(
            &s,
            &catalog,
            &Action::Play {
                uid: 1,
                target: None,
                selection: SelectionRef::NONE,
            },
            &mut ev,
        )
        .unwrap();
        let actions = engine::legal_actions(&after_charge, &catalog);
        assert_eq!(actions.len(), 12);

        let (_, enc) = encode_observation_v7_with_holdback(
            &after_charge,
            &DrawKnowledge::none(),
            &catalog,
            summaries,
            &actions,
            60,
            PotionHoldback::unlimited(),
            0,
        );
        let ctx = StateContext::build(&after_charge, &catalog);
        let h_scores = score_actions_heuristic(&after_charge, &catalog, summaries, &ctx, &actions);

        let find_pair = |a_uid: u32, b_uid: u32| -> usize {
            actions
                .iter()
                .position(|act| {
                    let Action::Select { answer } = *act else {
                        return false;
                    };
                    let uids = engine::selected_card_uids(&after_charge, &catalog, answer)
                        .unwrap()
                        .unwrap();
                    uids == [a_uid, b_uid]
                })
                .expect("pair found")
        };
        let idx_inf_str = find_pair(3, 2);
        let idx_str_inf = find_pair(2, 3);
        let idx_vol_qua = find_pair(4, 5);

        // Both orders encode bit-identically with pooled Negative-polarity features.
        assert_eq!(enc[idx_inf_str], enc[idx_str_inf]);
        assert_eq!(enc[idx_inf_str].dense[3], 1.0);
        assert_eq!(enc[idx_inf_str].dense[38], 1.0);
        assert_eq!(enc[idx_inf_str].multi_card_len, 2);
        assert!(enc[idx_inf_str].multi_is_negative);
        assert!(
            enc[idx_inf_str].dense[11] > enc[idx_vol_qua].dense[11],
            "Infection+Strike must carry positive status feature vs Volley+Quasar+"
        );
        assert!(
            h_scores[idx_inf_str] > h_scores[idx_vol_qua],
            "HeuristicPolicy must strongly prefer transforming Infection+Strike over Volley+Quasar+: {} vs {}",
            h_scores[idx_inf_str],
            h_scores[idx_vol_qua]
        );

        // Hidden draw-order invariance on encoded multi-card actions.
        let mut scrambled = after_charge.clone();
        scrambled.piles.get_mut(PileId::Draw).make_mut().reverse();
        let (_, enc_scr) = encode_observation_v7_with_holdback(
            &scrambled,
            &DrawKnowledge::none(),
            &catalog,
            summaries,
            &actions,
            60,
            PotionHoldback::unlimited(),
            0,
        );
        assert_eq!(enc, enc_scr);

        // 2. Single-card draw selection (`Seance`) resolves via `selection_policy_info`.
        let mut s_seance = s.clone();
        s_seance.piles.set(
            PileId::Hand,
            HotPile::from_cards(vec![HotCard {
                uid: 1,
                atom: atom(seance_id),
                flags: 0,
            }]),
        );
        ev.clear();
        let after_seance = engine::apply_action_into(
            &s_seance,
            &catalog,
            &Action::Play {
                uid: 1,
                target: None,
                selection: SelectionRef::NONE,
            },
            &mut ev,
        )
        .unwrap();
        let seance_info =
            engine::selection_policy_info(&after_seance, &catalog, SelectionAnswer::OptionIndex(0));
        assert!(
            matches!(
                seance_info,
                Some((PileId::Draw, _, engine::SelectionPolarity::Negative))
            ),
            "Seance OptionIndex(0) must resolve in PileId::Draw: {seance_info:?}"
        );

        // 3. Guards variable-size hand transform: HeuristicPolicy prefers
        //    transforming `{Infection, Strike}` over transforming `{Infection, Volley+, Quasar+}`.
        let mut s_guards = s.clone();
        s_guards.piles.set(
            PileId::Hand,
            HotPile::from_cards(vec![
                HotCard {
                    uid: 1,
                    atom: atom(guards_id),
                    flags: 0,
                },
                HotCard {
                    uid: 2,
                    atom: atom(strike_id),
                    flags: 0,
                },
                HotCard {
                    uid: 3,
                    atom: atom(infection_id),
                    flags: 0,
                },
                HotCard {
                    uid: 4,
                    atom: atom(volley_id),
                    flags: 0,
                },
            ]),
        );
        ev.clear();
        let after_guards = engine::apply_action_into(
            &s_guards,
            &catalog,
            &Action::Play {
                uid: 1,
                target: None,
                selection: SelectionRef::NONE,
            },
            &mut ev,
        )
        .unwrap();
        let g_actions = engine::legal_actions(&after_guards, &catalog);
        let g_ctx = StateContext::build(&after_guards, &catalog);
        let g_scores =
            score_actions_heuristic(&after_guards, &catalog, summaries, &g_ctx, &g_actions);
        let mut best_idx = 0usize;
        for (i, &sc) in g_scores.iter().enumerate() {
            if sc > g_scores[best_idx] {
                best_idx = i;
            }
        }
        let Action::Select { answer } = g_actions[best_idx] else {
            panic!("expected Select");
        };
        let mut best_uids = engine::selected_card_uids(&after_guards, &catalog, answer)
            .unwrap()
            .unwrap();
        best_uids.sort_unstable();
        assert_eq!(
            best_uids,
            vec![2, 3],
            "Guards heuristic must transform Strike+Infection and keep Volley+"
        );
    }

    #[test]
    fn fool_card_summary_aim_damage_and_non_hallucinated_skill_block() {
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::hot::{HotCard, HotMonster, HotPile, HotState, PileId};
        use crate::ids::{CardId, MonsterKind, PowerId};

        let mut builder = CatalogBuilder::new();
        let intern = |b: &mut CatalogBuilder, id: CardId, upgrade: u8| {
            b.intern_reachable(CardIdentity {
                id,
                upgrade,
                enchantment: None,
            })
            .unwrap()
        };
        let quick = intern(&mut builder, CardId::QuickShot, 0);
        let twin = intern(&mut builder, CardId::TwinShot, 0);
        let heavy_l0 = intern(&mut builder, CardId::HeavyShot, 0);
        let heavy_l1 = intern(&mut builder, CardId::HeavyShot, 1);
        let hobbling = intern(&mut builder, CardId::HobblingShot, 0);
        let coda = intern(&mut builder, CardId::Coda, 0);
        let timber = intern(&mut builder, CardId::Timber, 0);
        let wah_blast = intern(&mut builder, CardId::WahBlast, 0);
        let cho_chorus = intern(&mut builder, CardId::ChoChorus, 0);
        let recall = intern(&mut builder, CardId::Recall, 0);
        let uproot = intern(&mut builder, CardId::Uproot, 0);
        let wrest = intern(&mut builder, CardId::Wrest, 0);
        let ki_chant = intern(&mut builder, CardId::KiChant, 0);
        let ki_rest = intern(&mut builder, CardId::KiRest, 0);
        let rummage = intern(&mut builder, CardId::Rummage, 0);
        let nock = intern(&mut builder, CardId::Nock, 0);
        let encore = intern(&mut builder, CardId::Encore, 0);
        let the_fool = intern(&mut builder, CardId::TheFool, 0);
        let the_sun = intern(&mut builder, CardId::TheSun, 0);
        let wheel = intern(&mut builder, CardId::WheelOfFortune, 0);
        builder.intern_monster(MonsterKind::Nibbit).unwrap();
        let catalog = builder.build();
        let sums = catalog.policy_summary();

        // Non-blocking Fool utility skills must NEVER hallucinate `base_block = 5`.
        for (name, atom) in [
            ("Recall", recall),
            ("Uproot", uproot),
            ("Wrest", wrest),
            ("KiChant", ki_chant),
            ("KiRest", ki_rest),
            ("Rummage", rummage),
            ("Nock", nock),
            ("Encore", encore),
            ("TheFool", the_fool),
            ("TheSun", the_sun),
            ("WheelOfFortune", wheel),
        ] {
            assert_eq!(
                sums.get(atom).base_block,
                0,
                "{name} must not hallucinate block"
            );
        }
        // v0.115.0 Cho Chorus Block 10 (`get_CanonicalVars` `0xebcd3`, #4726).
        assert_eq!(sums.get(cho_chorus).base_block, 10);
        assert!(sums.get(uproot).vulnerable >= 3);
        assert!(sums.get(wrest).draw >= 2);
        assert!(sums.get(ki_rest).energy >= 4);
        assert!(sums.get(the_sun).draw >= 2 && sums.get(the_sun).energy >= 2);

        // Fool attacks have exact base damage, hits, AoE, debuffs, and `is_shoot` / `aim_multiplier`.
        assert_eq!(
            (sums.get(quick).base_damage, sums.get(quick).is_shoot),
            (10, true)
        );
        assert_eq!(
            (
                sums.get(twin).base_damage,
                sums.get(twin).hits,
                sums.get(twin).is_shoot
            ),
            // v0.115.0 (#4726): Twin Shot's DamageVar is 8 (was 7).
            (8, 2, true)
        );
        assert_eq!(
            (
                sums.get(heavy_l0).base_damage,
                sums.get(heavy_l0).aim_multiplier,
                sums.get(heavy_l0).is_shoot
            ),
            (16, 3, true)
        );
        assert_eq!(
            (
                sums.get(heavy_l1).aim_multiplier,
                sums.get(heavy_l1).is_shoot
            ),
            (4, true)
        );
        assert_eq!(
            (
                sums.get(hobbling).base_damage,
                sums.get(hobbling).weak,
                sums.get(hobbling).vulnerable
            ),
            // v0.115.0 (#4726): Hobbling Shot's DamageVar is 12 (was 13).
            (12, 1, 1)
        );
        assert_eq!(
            (sums.get(coda).base_damage, sums.get(coda).is_shoot),
            // v0.115.0 Coda Damage 45 (`get_CanonicalVars` `0xec64c`, #4726).
            (45, false)
        );
        assert_eq!(
            (sums.get(timber).base_damage, sums.get(timber).is_shoot),
            // v0.115.0 (#4726): Timber's first DamageVar is 22 (was 20).
            (22, false)
        );
        assert_eq!(
            (sums.get(wah_blast).base_damage, sums.get(wah_blast).is_aoe),
            (14, true)
        );

        // `PowerId::Aim = 5` boosts Shoot cards (1x for Quick/Twin, 3x/4x for HeavyShot),
        // and does NOT boost non-Shoot attacks like Coda or Timber.
        let mut state = HotState::at_defaults();
        state.hp = 60;
        state.max_hp = 70;
        state.energy = 3;
        state
            .powers
            .set(PowerId::Aim, crate::powers::SlotWire::Int, 5);
        state.piles.set(
            PileId::Hand,
            HotPile::from_cards(vec![
                HotCard {
                    uid: 1,
                    atom: quick,
                    flags: 0,
                },
                HotCard {
                    uid: 2,
                    atom: twin,
                    flags: 0,
                },
                HotCard {
                    uid: 3,
                    atom: heavy_l0,
                    flags: 0,
                },
                HotCard {
                    uid: 4,
                    atom: heavy_l1,
                    flags: 0,
                },
                HotCard {
                    uid: 5,
                    atom: coda,
                    flags: 0,
                },
            ]),
        );
        let mut m = HotMonster::new(MonsterKind::Nibbit, 80);
        m.max_hp = 80;
        state.monsters_mut().push(m);
        let ctx = StateContext::build(&state, &catalog);
        let tgt = state.monsters.first();
        assert_eq!(
            ctx.exact_card_damage(
                &state,
                HotCard {
                    uid: 1,
                    atom: quick,
                    flags: 0
                },
                catalog.spec(quick).unwrap(),
                sums.get(quick),
                tgt,
                true
            ),
            15 // 10 + 5 Aim
        );
        assert_eq!(
            ctx.exact_card_damage(
                &state,
                HotCard {
                    uid: 2,
                    atom: twin,
                    flags: 0
                },
                catalog.spec(twin).unwrap(),
                sums.get(twin),
                tgt,
                true
            ),
            26 // (8 + 5 Aim) * 2; v0.115.0 Twin Shot 8 (#4726)
        );
        assert_eq!(
            ctx.exact_card_damage(
                &state,
                HotCard {
                    uid: 3,
                    atom: heavy_l0,
                    flags: 0
                },
                catalog.spec(heavy_l0).unwrap(),
                sums.get(heavy_l0),
                tgt,
                true
            ),
            31 // 16 + 5 * 3 Aim
        );
        assert_eq!(
            ctx.exact_card_damage(
                &state,
                HotCard {
                    uid: 4,
                    atom: heavy_l1,
                    flags: 0
                },
                catalog.spec(heavy_l1).unwrap(),
                sums.get(heavy_l1),
                tgt,
                true
            ),
            sums.get(heavy_l1).base_damage + 20 // base + 5 * 4 Aim
        );
        assert_eq!(
            ctx.exact_card_damage(
                &state,
                HotCard {
                    uid: 5,
                    atom: coda,
                    flags: 0
                },
                catalog.spec(coda).unwrap(),
                sums.get(coda),
                tgt,
                true
            ),
            45 // non-Shoot: Aim does not apply (v0.115.0 Coda 45, #4726)
        );
    }

    #[test]
    fn bygone_effigy_slow_scales_damage_previews_and_monster_powers() {
        use crate::catalog::{CardIdentity, CatalogBuilder};
        use crate::engine::SelectionRef;
        use crate::hot::{HotCard, HotMonster, HotPile, PileId};
        use crate::ids::{CardId, MonsterKind, PowerId};

        let mut builder = CatalogBuilder::new();
        let strike = builder
            .intern_reachable(CardIdentity {
                id: CardId::StrikeNecrobinder,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        let sow = builder
            .intern_reachable(CardIdentity {
                id: CardId::Sow,
                upgrade: 0,
                enchantment: None,
            })
            .unwrap();
        builder.intern_monster(MonsterKind::BygoneEffigy).unwrap();
        let catalog = builder.build();
        let sums = catalog.policy_summary();

        let strike_card = HotCard {
            uid: 1,
            atom: strike,
            flags: 0,
        };
        let sow_card = HotCard {
            uid: 2,
            atom: sow,
            flags: 0,
        };
        let actions = [
            Action::Play {
                uid: 1,
                target: Some(0),
                selection: SelectionRef::NONE,
            },
            Action::Play {
                uid: 2,
                target: None,
                selection: SelectionRef::NONE,
            },
            Action::EndTurn,
        ];

        let mut state = HotState::at_defaults();
        state.hp = 60;
        state.max_hp = 70;
        state.energy = 3;
        state.piles.set(
            PileId::Hand,
            HotPile::from_cards(vec![strike_card, sow_card]),
        );
        let mut effigy = HotMonster::new(MonsterKind::BygoneEffigy, 127);
        effigy.max_hp = 127;
        state.monsters_mut().push(effigy);

        // Slow == 0: base damages (Strike 6, Sow 12) and no Slow power feature yet.
        let ctx0 = StateContext::build(&state, &catalog);
        assert_eq!(
            ctx0.exact_card_damage(
                &state,
                strike_card,
                catalog.spec(strike).unwrap(),
                sums.get(strike),
                state.monsters.first(),
                true
            ),
            6
        );
        assert_eq!(
            ctx0.exact_card_damage(
                &state,
                sow_card,
                catalog.spec(sow).unwrap(),
                sums.get(sow),
                None,
                true
            ),
            12
        );
        let (enc0, acts0) = encode_observation_v7_with_holdback(
            &state,
            &DrawKnowledge::none(),
            &catalog,
            sums,
            &actions,
            127,
            PotionHoldback::unlimited(),
            0,
        );
        assert!(
            !enc0
                .monster_powers
                .iter()
                .any(|&(pid, _)| pid == PowerId::Slow as u16)
        );
        assert!((acts0[1].dense[40] - 12.0 / 30.0).abs() < 1e-5);

        // Slow == 1 (after playing 1 card): Sow AoE deals floor(12 * 1.1) = 13,
        // Strike deals floor(6 * 1.1) = 6, and monster_powers exposes PowerId::Slow.
        assert!(state.monsters_mut()[0].set_bygone_effigy_slow(1));
        let ctx1 = StateContext::build(&state, &catalog);
        assert_eq!(
            ctx1.exact_card_damage(
                &state,
                strike_card,
                catalog.spec(strike).unwrap(),
                sums.get(strike),
                state.monsters.first(),
                true
            ),
            6
        );
        assert_eq!(
            ctx1.exact_card_damage(
                &state,
                sow_card,
                catalog.spec(sow).unwrap(),
                sums.get(sow),
                None,
                true
            ),
            13
        );
        let (enc1, acts1) = encode_observation_v7_with_holdback(
            &state,
            &DrawKnowledge::none(),
            &catalog,
            sums,
            &actions,
            127,
            PotionHoldback::unlimited(),
            0,
        );
        let slow_feat = enc1
            .monster_powers
            .iter()
            .find(|&&(pid, _)| pid == PowerId::Slow as u16)
            .map(|&(_, w)| w);
        assert!(
            slow_feat.is_some_and(|w| (w - signed_log(1) / 3.0).abs() < 1e-5),
            "expected PowerId::Slow weight for slow=1, got {slow_feat:?}"
        );
        assert!((acts1[1].dense[40] - 13.0 / 30.0).abs() < 1e-5);

        // Slow == 2: Strike deals floor(6 * 1.2) = 7, Sow deals floor(12 * 1.2) = 14.
        assert!(state.monsters_mut()[0].set_bygone_effigy_slow(2));
        let ctx2 = StateContext::build(&state, &catalog);
        assert_eq!(
            ctx2.exact_card_damage(
                &state,
                strike_card,
                catalog.spec(strike).unwrap(),
                sums.get(strike),
                state.monsters.first(),
                true
            ),
            7
        );
        assert_eq!(
            ctx2.est_card_damage(sums.get(strike), state.monsters.first(), state.energy),
            7
        );
        assert_eq!(
            ctx2.exact_card_damage(
                &state,
                sow_card,
                catalog.spec(sow).unwrap(),
                sums.get(sow),
                None,
                true
            ),
            14
        );
    }
}

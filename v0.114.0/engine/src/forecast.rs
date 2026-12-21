//! Upcoming-encounter HP-loss forecasting, counterfactual evaluation, and
//! `run-forecast-v1` run-review grading.
//!
//! Public, self-contained library module (`sts_sim::forecast`) shared by the
//! `deck_forecast` CLI, server workers, and future browser/WASM callers.
//!
//! Core guarantees:
//! - **Exact or refused (I5):** every simulated fight goes through
//!   `entry::opening::build`, `HotBoundary::from_canonical`, and `engine::admit`.
//!   Refused samples are counted explicitly and never silently averaged in.
//! - **Coupled draw-pile insertion/deletion:** `+card` and `-card` variants
//!   invert native `opening_shuffle` so every baseline card keeps its exact
//!   relative draw position while the added card is placed at a stratified
//!   uniform slot `0..=N`, maximizing paired covariance without biasing the
//!   marginal distribution.
//! - **Honest statistics:** paired differences (`ΔWin%`, `ΔHP loss`, `Δfinal HP`)
//!   carry exact paired standard errors and `z`-scores; Wordle tile grades
//!   (`green`/`gray`/`yellow`/`red`) compare the player's actual choice directly
//!   against every alternative on the exact same paired worlds.

use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::boundary::HotBoundary;
use crate::catalog::{Catalog, GameBuild};
use crate::dread::Dominion;
use crate::engine::{self, Action, LegalActionBuffer};
use crate::entity_policy::{EntityTransformerWeights, ValuationContext};
use crate::entry::belt::PotionSlot;
use crate::entry::deck::DeckEntry;
use crate::entry::document::EntryDocument;
use crate::entry::opening::shuffle::opening_shuffle;
use crate::entry::opening::{self, OpeningOptions};
use crate::entry::{self, EntryInput, EntryRequest};
use crate::hidden::{self, DrawKnowledge, PolicyRng};
use crate::hot::HotState;
use crate::ismcts::{self, Information, IsmctsParams, PotionHoldback, SearchBudget};
use crate::ismcts_policy::{IsmctsPolicy, NeuralConfig, NeuralPolicy, NeuralRolloutKind};
use crate::rng::Xoshiro256StarStar;
#[cfg(target_arch = "wasm32")]
use crate::wasm_clock::Instant;

/// Version identifier for the structured run-forecast JSON document.
pub const RUN_FORECAST_SCHEMA_V1: &str = "run-forecast-v1";

/// Engine build string stamped into `run-forecast-v1` reports.
pub const ENGINE_BUILD_ID: &str = "v0.114.0";

/// Thresholds separating `yellow` (minor leak) from `red` (turning point) when
/// an alternative statistically beats the player's choice (`|z| >= 2.0`).
pub const RED_REGRET_WIN_PCT: f64 = 15.0;
pub const RED_REGRET_HP: f64 = 5.0;

fn enemy_hp(s: &HotState) -> i32 {
    crate::search::lifecycle_enemy_hp(s)
}

fn combat_won(s: &HotState) -> bool {
    s.history.over && s.hp > 0 && s.monsters.iter().all(|m| m.hp <= 0)
}

/// Pilot tier used to play simulated encounters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PilotMode {
    Turn0Value,
    FastLearned,
    NeuralGreedy,
    Ismcts(u64),
}

impl PilotMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim() {
            "turn0-value" | "turn0" => Ok(Self::Turn0Value),
            "fast-learned" | "rollout" => Ok(Self::FastLearned),
            "neural-greedy" | "greedy" => Ok(Self::NeuralGreedy),
            other => {
                if let Some(rest) = other.strip_prefix("ismcts:") {
                    let iters: u64 = rest
                        .parse()
                        .map_err(|_| format!("invalid ismcts iteration count: {rest}"))?;
                    if iters == 0 {
                        return Err("ismcts iterations must be > 0".to_string());
                    }
                    Ok(Self::Ismcts(iters))
                } else {
                    Err(format!(
                        "unknown mode {other:?}; expected turn0-value, fast-learned, neural-greedy, or ismcts:<N>"
                    ))
                }
            }
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Turn0Value => "turn0-value".to_string(),
            Self::FastLearned => "fast-learned".to_string(),
            Self::NeuralGreedy => "neural-greedy".to_string(),
            Self::Ismcts(n) => format!("ismcts:{n}"),
        }
    }
}

/// Encounter entry in a forecast gauntlet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncounterSpec {
    pub id: String,
    pub node_type: String,
    /// Actual Dominion of the act this encounter belongs to (`None` for bosses or non-Dread).
    pub act_dominion: Option<Dominion>,
}

/// How Dread Dominion is resolved on non-boss encounters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DominionMode {
    /// Use the Dominion of the encounter's own act from the save (`None` in boss rooms).
    Act,
    /// Disable Dominion on every encounter.
    None,
    /// Stratify uniformly across all 12 Dominions (paired across variants on the same world).
    All,
    /// Stratify uniformly across an explicit pool of Dominions (e.g. an act's 3 possible Dominions).
    Pool(Vec<Dominion>),
    /// Pin one specific Dominion on all non-boss encounters.
    Fixed(Dominion),
}

impl DominionMode {
    fn parse_single(raw: &str) -> Result<Dominion, String> {
        let up = raw.trim().to_ascii_uppercase();
        let cleaned = up.strip_suffix("_DOMINION").unwrap_or(&up);
        Dominion::from_name(cleaned)
            .or_else(|| Dominion::from_boss_encounter(&up))
            .ok_or_else(|| {
                format!(
                    "unknown dominion {raw:?}; expected act, none, all, a Dominion name (e.g. QUEEN, INSATIABLE), or a comma-separated pool"
                )
            })
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "act" | "auto" => Ok(Self::Act),
            "none" | "off" => Ok(Self::None),
            "all" => Ok(Self::All),
            _ => {
                let body = trimmed
                    .strip_prefix("pool:")
                    .or_else(|| trimmed.strip_prefix("POOL:"))
                    .unwrap_or(trimmed);
                if body.contains(',') || trimmed.len() != body.len() {
                    let mut pool = Vec::new();
                    for part in body.split(',') {
                        let part = part.trim();
                        if part.is_empty() {
                            continue;
                        }
                        let dom = Self::parse_single(part)?;
                        if !pool.contains(&dom) {
                            pool.push(dom);
                        }
                    }
                    if pool.is_empty() {
                        return Err(format!("empty dominion pool in {raw:?}"));
                    }
                    if pool.len() == 1 {
                        return Ok(Self::Fixed(pool[0]));
                    }
                    return Ok(Self::Pool(pool));
                }
                Self::parse_single(body).map(Self::Fixed)
            }
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Act => "act".to_string(),
            Self::None => "none".to_string(),
            Self::All => "all".to_string(),
            Self::Pool(list) => list
                .iter()
                .map(|d| d.as_str())
                .collect::<Vec<_>>()
                .join(","),
            Self::Fixed(d) => d.as_str().to_string(),
        }
    }
}

/// Entering-HP override for a forecast gauntlet or variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HpOverride {
    Save,
    Full,
    Fixed(i64),
}

impl HpOverride {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "save" | "current" => Ok(Self::Save),
            "full" | "max" => Ok(Self::Full),
            other => other
                .parse::<i64>()
                .map(Self::Fixed)
                .map_err(|_| format!("invalid hp {raw:?}; expected save, full, or integer")),
        }
    }

    pub fn resolve(self, save_hp: i64, max_hp: i64) -> i64 {
        let cap = max_hp.max(1);
        match self {
            Self::Save => save_hp.clamp(1, cap),
            Self::Full => cap,
            Self::Fixed(hp) => hp.clamp(1, cap),
        }
    }
}

/// Counterfactual mutation applied to a base `EntryDocument`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VariantEdit {
    Baseline,
    AddCard {
        id: String,
        upgrade: i64,
    },
    UpgradeCard {
        id: String,
    },
    DowngradeCard {
        id: String,
    },
    RemoveCard {
        id: String,
    },
    AddPotion {
        id: String,
    },
    /// Add a purchased potion to the belt while keeping existing belt potions usable
    /// (for pre-boss shop counterfactuals where existing potions stay active).
    AddPotionAllowBelt {
        id: String,
    },
    AllowBeltPotions,
    AllowBeltSlot {
        slot: u8,
    },
    SetHp {
        hp: HpOverride,
    },
    /// Set `RELIC.WUPPY`'s `(CurrentHp, MaxHp)` counter for campfire / pet counterfactuals.
    SetWuppyHp {
        hp: i64,
        max_hp: Option<i64>,
    },
    /// Rest-site counterfactual from a post-upgrade state: downgrade one upgraded
    /// copy of `card_id` by 1 and revive `RELIC.WUPPY` to `wuppy_hp`.
    RezWuppyInsteadOfUpgrade {
        card_id: String,
        wuppy_hp: i64,
    },
    /// Rest-site counterfactual from a post-upgrade state: raise entering HP to
    /// `rested_hp` and downgrade one upgraded copy of `card_id` by 1.
    RestInsteadOfUpgrade {
        card_id: String,
        rested_hp: HpOverride,
    },
    /// Symmetric rest-site counterfactual from a post-rest state: lower entering
    /// HP to `unrested_hp` and upgrade one unupgraded copy of `card_id` by 1.
    UpgradeInsteadOfRest {
        card_id: String,
        unrested_hp: HpOverride,
    },
}

impl VariantEdit {
    /// Whether this edit changes entering HP relative to the baseline.
    /// When true, `final_hp` and `win_rate` (not `hp_loss`) are the valid
    /// comparison metrics because death caps `hp_loss` at `start_hp`.
    pub fn changes_start_hp(&self) -> bool {
        matches!(
            self,
            Self::SetHp { .. }
                | Self::RestInsteadOfUpgrade { .. }
                | Self::UpgradeInsteadOfRest { .. }
        )
    }
}

/// Named counterfactual variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariantSpec {
    pub name: String,
    pub edit: VariantEdit,
}

impl VariantSpec {
    pub fn baseline() -> Self {
        Self {
            name: "baseline".to_string(),
            edit: VariantEdit::Baseline,
        }
    }

    pub fn parse(spec: &str) -> Result<Self, String> {
        let spec = spec.trim();
        if spec == "baseline" || spec == "skip" {
            return Ok(Self {
                name: spec.to_string(),
                edit: VariantEdit::Baseline,
            });
        }
        if spec == "belt-potions" {
            return Ok(Self {
                name: "belt-potions".to_string(),
                edit: VariantEdit::AllowBeltPotions,
            });
        }
        if let Some(rest) = spec.strip_prefix("belt-slot:") {
            let slot: u8 = rest
                .parse()
                .map_err(|_| format!("invalid belt slot: {rest}"))?;
            return Ok(Self {
                name: format!("belt-slot:{slot}"),
                edit: VariantEdit::AllowBeltSlot { slot },
            });
        }
        if let Some(rest) = spec.strip_prefix("card:") {
            let (raw_id, upgrade) = if let Some((c, u)) = rest.split_once('+') {
                let lvl: i64 = u
                    .parse()
                    .map_err(|_| format!("invalid upgrade level in {spec:?}"))?;
                (c, lvl)
            } else {
                (rest, 0)
            };
            let id = canonical_id(raw_id, "CARD");
            let short = id.strip_prefix("CARD.").unwrap_or(&id);
            let name = if upgrade > 0 {
                format!("+{short}+{upgrade}")
            } else {
                format!("+{short}")
            };
            return Ok(Self {
                name,
                edit: VariantEdit::AddCard { id, upgrade },
            });
        }
        if let Some(rest) = spec.strip_prefix("upgrade:") {
            let id = canonical_id(rest, "CARD");
            let short = id.strip_prefix("CARD.").unwrap_or(&id);
            return Ok(Self {
                name: format!("upg:{short}"),
                edit: VariantEdit::UpgradeCard { id },
            });
        }
        if let Some(rest) = spec.strip_prefix("downgrade:") {
            let id = canonical_id(rest, "CARD");
            let short = id.strip_prefix("CARD.").unwrap_or(&id);
            return Ok(Self {
                name: format!("dng:{short}"),
                edit: VariantEdit::DowngradeCard { id },
            });
        }
        if let Some(rest) = spec.strip_prefix("remove:") {
            let id = canonical_id(rest, "CARD");
            let short = id.strip_prefix("CARD.").unwrap_or(&id);
            return Ok(Self {
                name: format!("-{short}"),
                edit: VariantEdit::RemoveCard { id },
            });
        }
        if let Some(rest) = spec.strip_prefix("potion:") {
            let id = canonical_id(rest, "POTION");
            let short = id.strip_prefix("POTION.").unwrap_or(&id);
            return Ok(Self {
                name: format!("pot:{short}"),
                edit: VariantEdit::AddPotion { id },
            });
        }
        if let Some(rest) = spec.strip_prefix("shop-potion:") {
            let id = canonical_id(rest, "POTION");
            let short = id.strip_prefix("POTION.").unwrap_or(&id);
            return Ok(Self {
                name: format!("shop-pot:{short}"),
                edit: VariantEdit::AddPotionAllowBelt { id },
            });
        }
        if let Some(rest) = spec.strip_prefix("wuppy:") {
            let (hp, max_hp) = if let Some((h, m)) = rest.split_once('/') {
                let hp: i64 = h
                    .parse()
                    .map_err(|_| format!("invalid wuppy HP in {spec:?}"))?;
                let max_hp: i64 = m
                    .parse()
                    .map_err(|_| format!("invalid wuppy max HP in {spec:?}"))?;
                (hp, Some(max_hp))
            } else {
                let hp: i64 = rest
                    .parse()
                    .map_err(|_| format!("invalid wuppy HP in {spec:?}"))?;
                (hp, None)
            };
            return Ok(Self {
                name: format!("wuppy:{rest}"),
                edit: VariantEdit::SetWuppyHp { hp, max_hp },
            });
        }
        if let Some(rest) = spec.strip_prefix("rez-wuppy-instead-of:") {
            let (raw_card, raw_hp) = rest.split_once('@').ok_or_else(|| {
                format!("rez-wuppy-instead-of requires CARD@WUPPY_HP (e.g. rez-wuppy-instead-of:CALL_OF_THE_VOID@30), got {spec:?}")
            })?;
            let card_id = canonical_id(raw_card, "CARD");
            let wuppy_hp: i64 = raw_hp
                .parse()
                .map_err(|_| format!("invalid wuppy HP in {spec:?}"))?;
            let short = card_id.strip_prefix("CARD.").unwrap_or(&card_id);
            return Ok(Self {
                name: format!("rez-wuppy@{wuppy_hp}(-{short}+)"),
                edit: VariantEdit::RezWuppyInsteadOfUpgrade { card_id, wuppy_hp },
            });
        }
        if let Some(rest) = spec.strip_prefix("hp:") {
            let hp = HpOverride::parse(rest)?;
            return Ok(Self {
                name: format!("hp:{rest}"),
                edit: VariantEdit::SetHp { hp },
            });
        }
        if let Some(rest) = spec.strip_prefix("rest-instead-of:") {
            let (raw_card, raw_hp) = rest.split_once('@').ok_or_else(|| {
                format!("rest-instead-of requires CARD@HP (e.g. rest-instead-of:CALL_OF_THE_VOID@56), got {spec:?}")
            })?;
            let card_id = canonical_id(raw_card, "CARD");
            let rested_hp = HpOverride::parse(raw_hp)?;
            let short = card_id.strip_prefix("CARD.").unwrap_or(&card_id);
            return Ok(Self {
                name: format!("rest@{raw_hp}(-{short}+)"),
                edit: VariantEdit::RestInsteadOfUpgrade { card_id, rested_hp },
            });
        }
        if let Some(rest) = spec.strip_prefix("upgrade-instead-of-rest:") {
            let (raw_card, raw_hp) = rest.split_once('@').ok_or_else(|| {
                format!(
                    "upgrade-instead-of-rest requires CARD@HP (e.g. upgrade-instead-of-rest:BASH@37), got {spec:?}"
                )
            })?;
            let card_id = canonical_id(raw_card, "CARD");
            let unrested_hp = HpOverride::parse(raw_hp)?;
            let short = card_id.strip_prefix("CARD.").unwrap_or(&card_id);
            return Ok(Self {
                name: format!("upg:{short}@{raw_hp}"),
                edit: VariantEdit::UpgradeInsteadOfRest {
                    card_id,
                    unrested_hp,
                },
            });
        }
        Err(format!(
            "unknown variant {spec:?}; expected card:<ID>[+N], upgrade:<ID>, downgrade:<ID>, remove:<ID>, potion:<ID>, belt-potions, belt-slot:<K>, hp:<N|full>, rest-instead-of:<CARD>@<HP>, or upgrade-instead-of-rest:<CARD>@<HP>"
        ))
    }
}

pub fn canonical_id(raw: &str, prefix: &str) -> String {
    let up = raw.trim().to_ascii_uppercase();
    let dotted = format!("{prefix}.");
    if up.starts_with(&dotted) {
        up
    } else {
        format!("{dotted}{up}")
    }
}

pub fn infer_node_type(encounter_id: &str) -> &'static str {
    if encounter_id.ends_with("_BOSS") {
        "boss"
    } else if encounter_id.ends_with("_ELITE") {
        "elite"
    } else {
        "monster"
    }
}

pub fn short_encounter_id(id: &str) -> &str {
    id.strip_prefix("ENCOUNTER.").unwrap_or(id)
}

pub fn base_holdback_from_str(mode: &str) -> Result<PotionHoldback, String> {
    match mode.trim() {
        "none" | "unlimited" => Ok(PotionHoldback::unlimited()),
        "no-potions" | "zero" => Ok(PotionHoldback::no_potions()),
        "max-1" => Ok(PotionHoldback {
            max_drinks: Some(1),
            held_slots: 0,
        }),
        other => Err(format!("unknown holdback {other:?}")),
    }
}

pub fn dominion_from_rooms(rooms: &Value) -> Option<Dominion> {
    let boss = rooms
        .get("second_boss_id")
        .and_then(Value::as_str)
        .or_else(|| rooms.get("boss_id").and_then(Value::as_str))?;
    Dominion::from_boss_encounter(boss)
}

/// Extract current-act gauntlet and/or next-act elites from a `.save` JSON string.
pub fn extract_gauntlet_from_save(
    save_json: &str,
    act_gauntlet: bool,
    next_act_elites: bool,
) -> Result<Vec<EncounterSpec>, String> {
    let val: Value = serde_json::from_str(save_json).map_err(|e| format!("parse save: {e}"))?;
    let act_idx = val
        .get("current_act_index")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let acts = val
        .get("acts")
        .and_then(Value::as_array)
        .ok_or("save missing acts array")?;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |raw: &str, act_dominion: Option<Dominion>| {
        let id = canonical_id(raw, "ENCOUNTER");
        if seen.insert(id.clone()) {
            let node_type = infer_node_type(&id).to_string();
            let dom = if node_type == "boss" {
                None
            } else {
                act_dominion
            };
            out.push(EncounterSpec {
                id,
                node_type,
                act_dominion: dom,
            });
        }
    };

    if act_gauntlet {
        let rooms = acts
            .get(act_idx)
            .and_then(|a| a.get("rooms"))
            .ok_or("save act missing rooms")?;
        let dom = dominion_from_rooms(rooms);
        if let Some(normals) = rooms.get("normal_encounter_ids").and_then(Value::as_array) {
            let mut added_normal = 0usize;
            for item in normals {
                if let Some(s) = item.as_str()
                    && !s.ends_with("_WEAK")
                {
                    push(s, dom);
                    added_normal += 1;
                    if added_normal >= 2 {
                        break;
                    }
                }
            }
            if added_normal == 0 {
                for item in normals.iter().take(2) {
                    if let Some(s) = item.as_str() {
                        push(s, dom);
                    }
                }
            }
        }
        if let Some(elites) = rooms.get("elite_encounter_ids").and_then(Value::as_array) {
            for item in elites {
                if let Some(s) = item.as_str() {
                    push(s, dom);
                }
            }
        }
        if let Some(boss) = rooms.get("boss_id").and_then(Value::as_str) {
            push(boss, None);
        }
        if let Some(boss2) = rooms.get("second_boss_id").and_then(Value::as_str) {
            push(boss2, None);
        }
    }

    if next_act_elites {
        let next_idx = act_idx + 1;
        if let Some(rooms) = acts.get(next_idx).and_then(|a| a.get("rooms")) {
            let next_dom = dominion_from_rooms(rooms);
            if let Some(elites) = rooms.get("elite_encounter_ids").and_then(Value::as_array) {
                for item in elites {
                    if let Some(s) = item.as_str() {
                        push(s, next_dom);
                    }
                }
            }
        } else {
            return Err(format!("save has no act index {next_idx}"));
        }
    }

    if out.is_empty() {
        return Err("no encounters extracted from save".to_string());
    }
    Ok(out)
}

/// Apply one counterfactual variant edit to a base `EntryDocument`.
pub fn apply_variant(
    base: &EntryDocument,
    variant: &VariantSpec,
    base_holdback: PotionHoldback,
) -> Result<(EntryDocument, PotionHoldback), String> {
    let mut entry = base.clone();
    let mut holdback = base_holdback;

    match &variant.edit {
        VariantEdit::Baseline => {}
        VariantEdit::AddCard { id, upgrade } => {
            entry.deck_entering.push(DeckEntry {
                id: id.clone(),
                upgrade_level: *upgrade,
                props: None,
                enchantment: None,
                enchant_amount: None,
            });
        }
        VariantEdit::UpgradeCard { id } => {
            upgrade_one_card(&mut entry, id, &variant.name)?;
        }
        VariantEdit::DowngradeCard { id } => {
            downgrade_one_card(&mut entry, id, &variant.name)?;
        }
        VariantEdit::RemoveCard { id } => {
            let idx = entry
                .deck_entering
                .iter()
                .position(|c| c.id == *id)
                .ok_or_else(|| format!("variant {}: deck has no {id}", variant.name))?;
            entry.deck_entering.remove(idx);
        }
        VariantEdit::AddPotion { id } => {
            let occupied_mask = push_potion_to_belt(&mut entry, id);
            // Measure the marginal value of *only* this added potion: hold all pre-existing slots.
            holdback = PotionHoldback {
                max_drinks: Some(1),
                held_slots: occupied_mask,
            };
        }
        VariantEdit::AddPotionAllowBelt { id } => {
            let _ = push_potion_to_belt(&mut entry, id);
            // Keep base_holdback (e.g. unlimited for pre-boss shops) so existing belt potions stay active.
        }
        VariantEdit::AllowBeltPotions => {
            holdback = PotionHoldback::unlimited();
        }
        VariantEdit::AllowBeltSlot { slot } => {
            let mut held = 0u64;
            let mut found = false;
            for (fallback_idx, ps) in entry.belt.slots.iter().enumerate() {
                let s = ps.slot_index.unwrap_or(fallback_idx as i64).clamp(0, 63) as u8;
                if s == *slot {
                    found = true;
                } else {
                    held |= 1u64 << s;
                }
            }
            if !found {
                return Err(format!(
                    "variant {}: belt slot {slot} is empty",
                    variant.name
                ));
            }
            holdback = PotionHoldback {
                max_drinks: Some(1),
                held_slots: held,
            };
        }
        VariantEdit::SetHp { hp } => {
            entry.hp_entering = hp.resolve(entry.hp_entering, entry.max_hp_entering);
        }
        VariantEdit::SetWuppyHp { hp, max_hp } => {
            set_wuppy_hp(&mut entry, *hp, *max_hp, &variant.name)?;
        }
        VariantEdit::RezWuppyInsteadOfUpgrade { card_id, wuppy_hp } => {
            downgrade_one_card(&mut entry, card_id, &variant.name)?;
            set_wuppy_hp(&mut entry, *wuppy_hp, None, &variant.name)?;
        }
        VariantEdit::RestInsteadOfUpgrade { card_id, rested_hp } => {
            downgrade_one_card(&mut entry, card_id, &variant.name)?;
            entry.hp_entering = rested_hp.resolve(entry.hp_entering, entry.max_hp_entering);
        }
        VariantEdit::UpgradeInsteadOfRest {
            card_id,
            unrested_hp,
        } => {
            upgrade_one_card(&mut entry, card_id, &variant.name)?;
            entry.hp_entering = unrested_hp.resolve(entry.hp_entering, entry.max_hp_entering);
        }
    }

    Ok((entry, holdback))
}

fn push_potion_to_belt(entry: &mut EntryDocument, id: &str) -> u64 {
    let max_slots = entry.belt.max_potion_slot_count.unwrap_or(3).max(1);
    let mut occupied_mask = 0u64;
    for (fallback_idx, slot) in entry.belt.slots.iter().enumerate() {
        let s = slot.slot_index.unwrap_or(fallback_idx as i64).clamp(0, 63) as u8;
        occupied_mask |= 1u64 << s;
    }
    let free_slot = (0..max_slots)
        .find(|&s| (occupied_mask & (1u64 << (s as u8))) == 0)
        .unwrap_or(max_slots);
    if free_slot >= max_slots {
        entry.belt.max_potion_slot_count = Some(free_slot + 1);
    }
    entry.belt.slots.push(PotionSlot {
        id: id.to_string(),
        slot_index: Some(free_slot),
    });
    occupied_mask
}

fn set_wuppy_hp(
    entry: &mut EntryDocument,
    hp: i64,
    max_override: Option<i64>,
    variant_name: &str,
) -> Result<(), String> {
    if !entry
        .relic_entry
        .relics_entering
        .iter()
        .any(|r| r == "RELIC.WUPPY")
    {
        return Err(format!(
            "variant {variant_name}: save does not hold RELIC.WUPPY"
        ));
    }
    let existing_max = entry
        .relic_entry
        .relic_counters
        .get("RELIC.WUPPY")
        .and_then(|v| v.get("MaxHp"))
        .and_then(Value::as_i64)
        .unwrap_or(hp.max(30));
    let new_max = max_override.unwrap_or(existing_max).max(hp).max(1);
    let new_hp = hp.clamp(0, new_max);
    entry.relic_entry.relic_counters.insert(
        "RELIC.WUPPY".to_string(),
        serde_json::json!({ "CurrentHp": new_hp, "MaxHp": new_max }),
    );
    Ok(())
}

/// Map a Dread Dominion back to the boss encounter ID that owns it.
pub fn dominion_boss_encounter(dom: Dominion) -> &'static str {
    match dom {
        Dominion::Aeonglass => "ENCOUNTER.AEONGLASS_BOSS",
        Dominion::CeremonialBeast => "ENCOUNTER.CEREMONIAL_BEAST_BOSS",
        Dominion::Insatiable => "ENCOUNTER.THE_INSATIABLE_BOSS",
        Dominion::KaiserCrab => "ENCOUNTER.KAISER_CRAB_BOSS",
        Dominion::Kin => "ENCOUNTER.THE_KIN_BOSS",
        Dominion::KnowledgeDemon => "ENCOUNTER.KNOWLEDGE_DEMON_BOSS",
        Dominion::LagavulinMatriarch => "ENCOUNTER.LAGAVULIN_MATRIARCH_BOSS",
        Dominion::Queen => "ENCOUNTER.QUEEN_BOSS",
        Dominion::SoulFysh => "ENCOUNTER.SOUL_FYSH_BOSS",
        Dominion::TestSubject => "ENCOUNTER.TEST_SUBJECT_BOSS",
        Dominion::Vantom => "ENCOUNTER.VANTOM_BOSS",
        Dominion::WaterfallGiant => "ENCOUNTER.WATERFALL_GIANT_BOSS",
    }
}

fn upgrade_one_card(entry: &mut EntryDocument, id: &str, variant_name: &str) -> Result<(), String> {
    let best_idx = entry
        .deck_entering
        .iter()
        .enumerate()
        .find(|(_, c)| c.id == id && c.upgrade_level == 0)
        .map(|(idx, _)| idx)
        .ok_or_else(|| format!("variant {variant_name}: deck has no unupgraded copy of {id}"))?;
    entry.deck_entering[best_idx].upgrade_level += 1;
    Ok(())
}

fn downgrade_one_card(
    entry: &mut EntryDocument,
    id: &str,
    variant_name: &str,
) -> Result<(), String> {
    let best_idx = entry
        .deck_entering
        .iter()
        .enumerate()
        .find(|(_, c)| c.id == id && c.upgrade_level > 0)
        .map(|(idx, _)| idx)
        .ok_or_else(|| format!("variant {variant_name}: deck has no upgraded copy of {id}"))?;
    entry.deck_entering[best_idx].upgrade_level -= 1;
    Ok(())
}

/// Stratified slot selection in `0..len`: every cycle of `len` samples visits
/// every slot `0..len` exactly once in a deterministic pseudo-random order.
pub fn stratified_slot(len: usize, mix_seed: u64, sample: u32) -> usize {
    if len <= 1 {
        return 0;
    }
    let s = sample as usize;
    let cycle = s / len;
    let pos = s % len;
    let mut slots: Vec<usize> = (0..len).collect();
    let mut rng = Xoshiro256StarStar::from_seed(
        mix_seed ^ ((cycle as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)),
    );
    rng.shuffle(&mut slots)
        .expect("deck size always fits shuffle bound");
    slots[pos]
}

/// Construct a pre-shuffled `deck_entering` for a `+card` or `-card` variant so
/// that after native `opening_shuffle` runs on `shuffle_stream`, the resulting
/// draw pile keeps all baseline cards in the exact same relative order as the
/// baseline opening, with the added card inserted at a stratified slot `k` (or
/// the removed card excised cleanly).
pub fn coupled_deck_for_sample(
    base_deck: &[DeckEntry],
    edit: &VariantEdit,
    shuffle_stream: &Xoshiro256StarStar,
    slot_seed: u64,
    sample: u32,
) -> Option<Vec<DeckEntry>> {
    let n = base_deck.len();
    let mut base_perm: Vec<usize> = (0..n).collect();
    let mut s_base = *shuffle_stream;
    opening_shuffle(&mut s_base, &mut base_perm);

    let target: Vec<DeckEntry> = match edit {
        VariantEdit::AddCard { id, upgrade } => {
            let mut out: Vec<DeckEntry> = base_perm
                .iter()
                .map(|&idx| base_deck[idx].clone())
                .collect();
            let k = stratified_slot(n + 1, slot_seed, sample);
            out.insert(
                k,
                DeckEntry {
                    id: id.clone(),
                    upgrade_level: *upgrade,
                    props: None,
                    enchantment: None,
                    enchant_amount: None,
                },
            );
            out
        }
        VariantEdit::RemoveCard { id } => {
            let removed_idx = base_deck.iter().position(|c| c.id == *id)?;
            base_perm
                .iter()
                .filter(|&&idx| idx != removed_idx)
                .map(|&idx| base_deck[idx].clone())
                .collect()
        }
        _ => return None,
    };

    let m = target.len();
    let mut var_perm: Vec<usize> = (0..m).collect();
    let mut s_var = *shuffle_stream;
    opening_shuffle(&mut s_var, &mut var_perm);

    let mut pre_input: Vec<Option<DeckEntry>> = vec![None; m];
    for (out_pos, card) in target.into_iter().enumerate() {
        pre_input[var_perm[out_pos]] = Some(card);
    }
    Some(
        pre_input
            .into_iter()
            .map(|c| c.expect("bijection covers every input slot"))
            .collect(),
    )
}

pub struct ReseedSpec<'a> {
    pub base_deck: &'a [DeckEntry],
    pub edit: &'a VariantEdit,
    pub coupled: bool,
    pub dominion_mode: &'a DominionMode,
    pub is_boss: bool,
    pub base_seed: u64,
    pub encounter_idx: usize,
    pub sample: u32,
}

pub fn reseeded_entry(entry: &EntryDocument, spec: &ReseedSpec<'_>) -> EntryDocument {
    let mut e = entry.clone();
    let mix_base = spec.base_seed
        ^ ((spec.encounter_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
        ^ ((u64::from(spec.sample) + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9));
    e.seed = format!(
        "DFC{:08X}{:06}",
        (mix_base & 0xFFFF_FFFF) as u32,
        spec.sample
    );
    for (idx, stream) in e.streams.values_mut().enumerate() {
        let mixed = mix_base ^ ((idx as u64 + 1).wrapping_mul(0x94D0_49BB_1331_11EB));
        let words = Xoshiro256StarStar::from_seed(mixed).words;
        stream.s0 = words[0];
        stream.s1 = words[1];
        stream.s2 = words[2];
        stream.s3 = words[3];
    }
    if let Some(ncg) = &mut e.non_combat_generation {
        let words = Xoshiro256StarStar::from_seed(mix_base ^ 0xA076_1D64_78BD_642F).words;
        ncg.s0 = words[0];
        ncg.s1 = words[1];
        ncg.s2 = words[2];
        ncg.s3 = words[3];
    }
    if e.dread && !spec.is_boss {
        match spec.dominion_mode {
            DominionMode::All => {
                let slot_seed = spec.base_seed
                    ^ ((spec.encounter_idx as u64).wrapping_mul(0xD1B5_4A32_D192_ED03));
                let dom_idx = stratified_slot(Dominion::ALL.len(), slot_seed, spec.sample);
                e.dominion = Some(Dominion::ALL[dom_idx]);
            }
            DominionMode::Pool(pool) if !pool.is_empty() => {
                let slot_seed = spec.base_seed
                    ^ ((spec.encounter_idx as u64).wrapping_mul(0xD1B5_4A32_D192_ED03));
                let dom_idx = stratified_slot(pool.len(), slot_seed, spec.sample);
                e.dominion = Some(pool[dom_idx]);
            }
            _ => {}
        }
    }
    if spec.coupled
        && matches!(
            spec.edit,
            VariantEdit::AddCard { .. } | VariantEdit::RemoveCard { .. }
        )
        && let Some(shuf) = e.streams.get("shuffle")
    {
        let shuffle_rng = Xoshiro256StarStar {
            words: [shuf.s0, shuf.s1, shuf.s2, shuf.s3],
            counter: shuf.counter,
        };
        let slot_seed = spec.base_seed
            ^ ((spec.encounter_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
            ^ 0x3C6E_F372_FE94_F82B;
        if let Some(pre_deck) = coupled_deck_for_sample(
            spec.base_deck,
            spec.edit,
            &shuffle_rng,
            slot_seed,
            spec.sample,
        ) {
            e.deck_entering = pre_deck;
        }
    }
    e
}

fn open_root(entry: &EntryDocument) -> Result<(Catalog, HotState), String> {
    let opened = opening::build(entry, &OpeningOptions::default()).map_err(|e| e.to_string())?;
    let catalog = HotBoundary::catalog_from_canonical(&opened.document)
        .map_err(|e| format!("catalog: {e}"))?;
    let state = HotBoundary::from_canonical(&opened.document, &catalog)
        .map_err(|e| format!("from_canonical: {e}"))?;
    engine::admit(&opened.document, &state, &catalog)
        .map_err(|e| format!("entry not admitted: {e}"))?;
    Ok((catalog, state))
}

/// Loaded neural policy configurations used by all pilot modes.
pub struct PolicyBundle {
    pub fast_learned_greedy: NeuralPolicy,
    pub neural_ismcts_50: NeuralPolicy,
    pub neural_ismcts_35: NeuralPolicy,
    pub entity_weights: Option<Arc<EntityTransformerWeights>>,
}

impl PolicyBundle {
    pub fn load(weights_json: &str) -> Result<Self, String> {
        let cfg_fast = NeuralConfig {
            rollout_kind: NeuralRolloutKind::FastLearned,
            rollout_temp: 0.05,
            leaf_value_weight: 0.50,
            ..NeuralConfig::default()
        };
        let cfg_50 = NeuralConfig {
            rollout_kind: NeuralRolloutKind::FastLearned,
            rollout_temp: 0.50,
            leaf_value_weight: 0.50,
            ..NeuralConfig::default()
        };
        let cfg_35 = NeuralConfig {
            rollout_kind: NeuralRolloutKind::FastLearned,
            rollout_temp: 0.50,
            leaf_value_weight: 0.35,
            ..NeuralConfig::default()
        };
        Ok(Self {
            fast_learned_greedy: NeuralPolicy::from_json_str(weights_json, cfg_fast)?,
            neural_ismcts_50: NeuralPolicy::from_json_str(weights_json, cfg_50)?,
            neural_ismcts_35: NeuralPolicy::from_json_str(weights_json, cfg_35)?,
            entity_weights: None,
        })
    }

    /// Attach an `ETW2` Entity Transformer model for `PilotMode::Turn0Value` pre-draw evaluation.
    #[must_use]
    pub fn with_entity_weights(mut self, weights: Arc<EntityTransformerWeights>) -> Self {
        self.entity_weights = Some(weights);
        self
    }
}

/// Result of simulating one encounter on one sampled world.
#[derive(Clone, Debug)]
pub struct SampleOutcome {
    pub ok: bool,
    pub won: bool,
    /// Continuous win probability in `[0, 1]` (`0.0`/`1.0` for simulated fights; predicted prob for `turn0-value`).
    pub win_prob: f64,
    pub start_hp: f64,
    /// Ending HP (`0.0` on defeat).
    pub final_hp: f64,
    /// Effective HP lost (`start_hp - final_hp`; equals `start_hp` on death; can be negative on net heal).
    pub hp_loss: f64,
    pub turns: f64,
    pub potions_used: u32,
    pub revives_used: u32,
    pub detail: Option<String>,
}

impl SampleOutcome {
    fn refused(detail: String, turns: f64, potions_used: u32) -> Self {
        Self {
            ok: false,
            won: false,
            win_prob: 0.0,
            start_hp: 0.0,
            final_hp: 0.0,
            hp_loss: 0.0,
            turns,
            potions_used,
            revives_used: 0,
            detail: Some(detail),
        }
    }
}

pub fn eval_single_sample(
    entry: &EntryDocument,
    holdback: PotionHoldback,
    mode: &PilotMode,
    policies: &PolicyBundle,
    sample_seed: u64,
) -> SampleOutcome {
    let (catalog, mut state) = match open_root(entry) {
        Ok(x) => x,
        Err(err) => return SampleOutcome::refused(err, 0.0, 0),
    };

    let start_hp = state.hp;
    let max_hp = state.max_hp.max(1);
    let init_enemy_hp = enemy_hp(&state).max(1);

    if matches!(mode, PilotMode::Turn0Value) {
        if let Some(ref et_w) = policies.entity_weights {
            let val = ValuationContext::infer_from_state(&state, &catalog, &[], None, None, None);
            let fc = et_w.predict_turn0_value(
                &state,
                &catalog,
                catalog.policy_summary(),
                init_enemy_hp,
                holdback,
                &val,
            );
            let wp = fc.win_prob.clamp(0.0, 1.0);
            let hp_frac = fc
                .expected_hp_frac_hist
                .unwrap_or(fc.hp_frac)
                .clamp(0.0, 1.0);
            let pred_final_hp = hp_frac * f64::from(max_hp);
            let pred_loss = f64::from(start_hp) - pred_final_hp;
            return SampleOutcome {
                ok: true,
                won: wp >= 0.5,
                win_prob: wp,
                start_hp: f64::from(start_hp),
                final_hp: pred_final_hp,
                hp_loss: pred_loss,
                turns: 0.0,
                potions_used: 0,
                revives_used: 0,
                detail: None,
            };
        }
        let mut legal_buf = LegalActionBuffer::new();
        let actions: Vec<Action> =
            match engine::legal_actions_checked(&state, &catalog, &mut legal_buf) {
                Ok(a) => a
                    .iter()
                    .copied()
                    .filter(|act| holdback.allows(act, 0))
                    .collect(),
                Err(e) => return SampleOutcome::refused(format!("enum: {e:?}"), 0.0, 0),
            };
        let know = DrawKnowledge::none();
        let ev = policies.neural_ismcts_50.evaluate_with_holdback(
            &state,
            &know,
            &catalog,
            &actions,
            init_enemy_hp,
            holdback,
            0,
        );
        let Some(ev) = ev else {
            return SampleOutcome::refused("evaluate returned None".to_string(), 0.0, 0);
        };
        let wp = ev.win_prob.unwrap_or(0.5).clamp(0.0, 1.0);
        let hp_frac = ev.final_hp_frac.unwrap_or(0.0).clamp(0.0, 1.0);
        let pred_final_hp = hp_frac * f64::from(max_hp);
        let pred_loss = f64::from(start_hp) - pred_final_hp;
        return SampleOutcome {
            ok: true,
            won: wp >= 0.5,
            win_prob: wp,
            start_hp: f64::from(start_hp),
            final_hp: pred_final_hp,
            hp_loss: pred_loss,
            turns: 0.0,
            potions_used: 0,
            revives_used: 0,
            detail: None,
        };
    }

    let mut know = DrawKnowledge::none();
    let mut events = Vec::new();
    let mut legal_buf = LegalActionBuffer::new();
    let mut rng = PolicyRng(sample_seed ^ 0x2545_F491_4F6C_DD1D);
    let mut decisions = 0u64;
    let mut potions_used = 0u32;

    while !state.history.over && state.hp > 0 && state.turn <= 35 && decisions < 400 {
        let rem_holdback = PotionHoldback {
            max_drinks: holdback.max_drinks.map(|m| m.saturating_sub(potions_used)),
            held_slots: holdback.held_slots,
        };
        let actions: Vec<Action> =
            match engine::legal_actions_checked(&state, &catalog, &mut legal_buf) {
                Ok(a) => a
                    .iter()
                    .copied()
                    .filter(|act| rem_holdback.allows(act, 0))
                    .collect(),
                Err(e) => {
                    return SampleOutcome::refused(
                        format!("enum: {e:?}"),
                        f64::from(state.turn),
                        potions_used,
                    );
                }
            };
        if actions.is_empty() {
            break;
        }
        let action = if actions.len() == 1 {
            actions[0]
        } else {
            match mode {
                PilotMode::Turn0Value => unreachable!(),
                PilotMode::FastLearned => policies
                    .fast_learned_greedy
                    .rollout_action(&state, &catalog, &actions, 0.25, &mut rng),
                PilotMode::NeuralGreedy => {
                    if let Some(ev) = policies.neural_ismcts_50.evaluate_with_holdback(
                        &state,
                        &know,
                        &catalog,
                        &actions,
                        init_enemy_hp,
                        rem_holdback,
                        0,
                    ) {
                        let best_idx = ev
                            .priors
                            .iter()
                            .enumerate()
                            .max_by(|(_, a), (_, b)| a.total_cmp(b))
                            .map(|(idx, _)| idx)
                            .unwrap_or(0);
                        actions[best_idx]
                    } else {
                        actions[0]
                    }
                }
                PilotMode::Ismcts(iters) => {
                    let policy: &dyn IsmctsPolicy = if *iters <= 600 {
                        &policies.neural_ismcts_50
                    } else {
                        &policies.neural_ismcts_35
                    };
                    let mut params = IsmctsParams::new(
                        Information::Hidden,
                        *iters,
                        sample_seed ^ decisions.wrapping_mul(0x9E37_79B9_7F4A_7C15),
                    );
                    params.threads = 1;
                    params.holdback = rem_holdback;
                    params.root_crn = true;
                    params.dedup_actions = true;
                    params.detect_lethal = true;
                    let budget = SearchBudget::flat_millis(None);
                    match ismcts::search_with_policy_budget(
                        &state, &know, &catalog, &params, policy, budget,
                    ) {
                        Ok(res) => match res.recommended {
                            Some(a) => a,
                            None => {
                                return SampleOutcome::refused(
                                    format!("no rec: {:?}", res.refusals),
                                    f64::from(state.turn),
                                    potions_used,
                                );
                            }
                        },
                        Err(e) => {
                            return SampleOutcome::refused(
                                format!("search: {e:?}"),
                                f64::from(state.turn),
                                potions_used,
                            );
                        }
                    }
                }
            }
        };

        if matches!(action, Action::UsePotion { .. }) {
            potions_used += 1;
        }
        let next = match engine::apply_action_into(&state, &catalog, &action, &mut events) {
            Ok(n) => n,
            Err(e) => {
                return SampleOutcome::refused(
                    format!("step: {e:?}"),
                    f64::from(state.turn),
                    potions_used,
                );
            }
        };
        know = match hidden::observe_step(&catalog, &state, &know, &next, &events) {
            Ok(k) => k,
            Err(e) => {
                return SampleOutcome::refused(
                    format!("observe: {e:?}"),
                    f64::from(state.turn),
                    potions_used,
                );
            }
        };
        state = next;
        decisions += 1;
    }

    let won = combat_won(&state);
    let final_hp = if won { state.hp.max(0) } else { 0 };
    let hp_loss = f64::from(start_hp - final_hp);
    SampleOutcome {
        ok: true,
        won,
        win_prob: if won { 1.0 } else { 0.0 },
        start_hp: f64::from(start_hp),
        final_hp: f64::from(final_hp),
        hp_loss,
        turns: f64::from(state.turn),
        potions_used,
        revives_used: 0,
        detail: None,
    }
}

/// Summary statistics for a single `(encounter, variant)` cell.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CellSummary {
    pub n_ok: usize,
    pub n_refused: usize,
    pub win_rate: f64,
    pub mean_hp_loss: f64,
    pub se_hp_loss: f64,
    pub mean_final_hp: f64,
    pub p50_hp_loss: f64,
    pub p75_hp_loss: f64,
    pub p90_hp_loss: f64,
    pub mean_turns: f64,
    pub revives: u32,
}

fn quantile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((p / 100.0) * (sorted.len() - 1) as f64).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

pub fn summarize_cell(outcomes: &[SampleOutcome]) -> CellSummary {
    let ok: Vec<&SampleOutcome> = outcomes.iter().filter(|o| o.ok).collect();
    let n_ok = ok.len();
    let n_refused = outcomes.len() - n_ok;
    if n_ok == 0 {
        return CellSummary {
            n_ok: 0,
            n_refused,
            win_rate: 0.0,
            mean_hp_loss: 0.0,
            se_hp_loss: 0.0,
            mean_final_hp: 0.0,
            p50_hp_loss: 0.0,
            p75_hp_loss: 0.0,
            p90_hp_loss: 0.0,
            mean_turns: 0.0,
            revives: 0,
        };
    }
    let nf = n_ok as f64;
    let win_rate = ok.iter().map(|o| o.win_prob).sum::<f64>() / nf;
    let mean_hp_loss = ok.iter().map(|o| o.hp_loss).sum::<f64>() / nf;
    let mean_final_hp = ok.iter().map(|o| o.final_hp).sum::<f64>() / nf;
    let var = if n_ok > 1 {
        ok.iter()
            .map(|o| (o.hp_loss - mean_hp_loss).powi(2))
            .sum::<f64>()
            / (nf - 1.0)
    } else {
        0.0
    };
    let se_hp_loss = (var / nf).sqrt();
    let mut losses: Vec<f64> = ok.iter().map(|o| o.hp_loss).collect();
    losses.sort_by(|a, b| a.total_cmp(b));
    let mean_turns = ok.iter().map(|o| o.turns).sum::<f64>() / nf;
    let revives = ok.iter().map(|o| o.revives_used).sum();
    CellSummary {
        n_ok,
        n_refused,
        win_rate,
        mean_hp_loss,
        se_hp_loss,
        mean_final_hp,
        p50_hp_loss: quantile(&losses, 50.0),
        p75_hp_loss: quantile(&losses, 75.0),
        p90_hp_loss: quantile(&losses, 90.0),
        mean_turns,
        revives,
    }
}

/// Paired comparison between two outcome slices (`var` relative to `base`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PairedDelta {
    pub n_pairs: usize,
    /// Percentage points (`var - base`; positive = `var` wins more often).
    pub delta_win_pct: f64,
    pub se_delta_win_pct: f64,
    /// `var.hp_loss - base.hp_loss` (negative = `var` lost less HP).
    pub delta_hp_loss: f64,
    pub se_delta_hp: f64,
    /// `var.final_hp - base.final_hp` (positive = `var` ended with more HP; valid across differing `start_hp`).
    pub delta_final_hp: f64,
    pub se_delta_final_hp: f64,
    pub delta_p90_hp: f64,
}

fn mean_and_se(xs: &[f64]) -> (f64, f64) {
    let n = xs.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    let nf = n as f64;
    let mean = xs.iter().sum::<f64>() / nf;
    if n <= 1 {
        return (mean, 0.0);
    }
    let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (nf - 1.0);
    (mean, (var / nf).sqrt())
}

pub fn paired_delta(base: &[SampleOutcome], var: &[SampleOutcome]) -> PairedDelta {
    let mut d_hp = Vec::new();
    let mut d_fhp = Vec::new();
    let mut d_win = Vec::new();
    for (b, v) in base.iter().zip(var.iter()) {
        if b.ok && v.ok {
            d_hp.push(v.hp_loss - b.hp_loss);
            d_fhp.push(v.final_hp - b.final_hp);
            d_win.push((v.win_prob - b.win_prob) * 100.0);
        }
    }
    let n = d_hp.len();
    if n == 0 {
        return PairedDelta {
            n_pairs: 0,
            delta_win_pct: 0.0,
            se_delta_win_pct: 0.0,
            delta_hp_loss: 0.0,
            se_delta_hp: 0.0,
            delta_final_hp: 0.0,
            se_delta_final_hp: 0.0,
            delta_p90_hp: 0.0,
        };
    }
    let (mean_dhp, se_dhp) = mean_and_se(&d_hp);
    let (mean_dfhp, se_dfhp) = mean_and_se(&d_fhp);
    let (mean_dwin, se_dwin) = mean_and_se(&d_win);
    let pair_len = base.len().min(var.len());
    let b_sum = summarize_cell(&base[..pair_len]);
    let v_sum = summarize_cell(&var[..pair_len]);
    PairedDelta {
        n_pairs: n,
        delta_win_pct: mean_dwin,
        se_delta_win_pct: se_dwin,
        delta_hp_loss: mean_dhp,
        se_delta_hp: se_dhp,
        delta_final_hp: mean_dfhp,
        se_delta_final_hp: se_dfhp,
        delta_p90_hp: v_sum.p90_hp_loss - b_sum.p90_hp_loss,
    }
}

/// Gauntlet-averaged paired delta (`var_idx` vs `ref_idx`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AggregateDelta {
    pub delta_win_pct: f64,
    pub se_delta_win_pct: f64,
    pub delta_hp_loss: f64,
    pub se_delta_hp: f64,
    pub delta_final_hp: f64,
    pub se_delta_final_hp: f64,
    pub delta_p90_hp: f64,
}

pub fn aggregate_pair_delta(
    outcomes: &[Vec<Vec<SampleOutcome>>],
    ref_idx: usize,
    var_idx: usize,
) -> AggregateDelta {
    let mut sum_dwin = 0.0;
    let mut sum_var_dwin = 0.0;
    let mut sum_dhp = 0.0;
    let mut sum_var_dhp = 0.0;
    let mut sum_dfhp = 0.0;
    let mut sum_var_dfhp = 0.0;
    let mut sum_dp90 = 0.0;
    let mut counted = 0usize;
    for enc_outcomes in outcomes {
        let pd = paired_delta(&enc_outcomes[ref_idx], &enc_outcomes[var_idx]);
        if pd.n_pairs > 0 {
            sum_dwin += pd.delta_win_pct;
            sum_var_dwin += pd.se_delta_win_pct * pd.se_delta_win_pct;
            sum_dhp += pd.delta_hp_loss;
            sum_var_dhp += pd.se_delta_hp * pd.se_delta_hp;
            sum_dfhp += pd.delta_final_hp;
            sum_var_dfhp += pd.se_delta_final_hp * pd.se_delta_final_hp;
            sum_dp90 += pd.delta_p90_hp;
            counted += 1;
        }
    }
    let cf = counted.max(1) as f64;
    AggregateDelta {
        delta_win_pct: sum_dwin / cf,
        se_delta_win_pct: sum_var_dwin.sqrt() / cf,
        delta_hp_loss: sum_dhp / cf,
        se_delta_hp: sum_var_dhp.sqrt() / cf,
        delta_final_hp: sum_dfhp / cf,
        se_delta_final_hp: sum_var_dfhp.sqrt() / cf,
        delta_p90_hp: sum_dp90 / cf,
    }
}

pub fn aggregate_variant_delta(
    outcomes: &[Vec<Vec<SampleOutcome>>],
    vi: usize,
) -> (f64, f64, f64, f64) {
    let agg = aggregate_pair_delta(outcomes, 0, vi);
    (
        agg.delta_win_pct,
        agg.delta_hp_loss,
        agg.se_delta_hp,
        agg.delta_p90_hp,
    )
}

pub fn pearson(xs: &[f64], ys: &[f64]) -> f64 {
    let n = xs.len().min(ys.len());
    if n < 2 {
        return f64::NAN;
    }
    let nf = n as f64;
    let mx = xs.iter().take(n).sum::<f64>() / nf;
    let my = ys.iter().take(n).sum::<f64>() / nf;
    let mut num = 0.0;
    let mut dx2 = 0.0;
    let mut dy2 = 0.0;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let dx = x - mx;
        let dy = y - my;
        num += dx * dy;
        dx2 += dx * dx;
        dy2 += dy * dy;
    }
    let denom = (dx2 * dy2).sqrt();
    if denom <= 1e-12 {
        f64::NAN
    } else {
        num / denom
    }
}

fn ranks(xs: &[f64]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..xs.len()).collect();
    order.sort_by(|&a, &b| xs[a].total_cmp(&xs[b]));
    let mut out = vec![0.0; xs.len()];
    let mut i = 0;
    while i < order.len() {
        let mut j = i + 1;
        while j < order.len() && (xs[order[j]] - xs[order[i]]).abs() <= 1e-12 {
            j += 1;
        }
        let avg_rank = 0.5 * ((i + 1) as f64 + j as f64);
        for &idx in &order[i..j] {
            out[idx] = avg_rank;
        }
        i = j;
    }
    out
}

pub fn spearman(xs: &[f64], ys: &[f64]) -> f64 {
    if xs.len() < 2 || xs.len() != ys.len() {
        return f64::NAN;
    }
    pearson(&ranks(xs), &ranks(ys))
}

fn z_ratio(val: f64, se: f64) -> f64 {
    if se <= 1e-9 {
        if val > 1e-6 {
            f64::INFINITY
        } else if val < -1e-6 {
            f64::NEG_INFINITY
        } else {
            0.0
        }
    } else {
        val / se
    }
}

/// Standard significance call for a same-starting-HP `delta_hp_loss` (`neg` = saves HP).
pub fn significance_call(delta_hp: f64, se: f64) -> (f64, &'static str) {
    let z = z_ratio(delta_hp, se);
    let label = if z <= -2.0 {
        "sig+"
    } else if z >= 2.0 {
        "worse"
    } else {
        "noise"
    };
    (z, label)
}

/// Significance call for an aggregate paired delta that works for both same-HP
/// edits (`card`, `upgrade`, `potion`) and differing-start-HP edits
/// (`hp`, `rest-instead-of`, `upgrade-instead-of-rest`).
///
/// Returns `(primary_z_negative_is_good, call_label)` so the sign convention is
/// uniform across all rows: `z <= -2.0` -> `"sig+"`, `z >= +2.0` -> `"worse"`.
pub fn aggregate_significance(agg: &AggregateDelta, hp_changed: bool) -> (f64, &'static str) {
    aggregate_significance_for_mode(agg, hp_changed, false)
}

/// Mode-aware significance call: when `all_boss` is true (only boss encounters,
/// where 80% of missing HP is healed after victory), win-rate change is the
/// primary signal and small HP-loss deltas are treated as noise.
pub fn aggregate_significance_for_mode(
    agg: &AggregateDelta,
    hp_changed: bool,
    all_boss: bool,
) -> (f64, &'static str) {
    if all_boss {
        let z_win = z_ratio(agg.delta_win_pct, agg.se_delta_win_pct);
        if z_win >= 2.0 {
            return (-z_win, "sig+");
        }
        if z_win <= -2.0 {
            return (-z_win, "worse");
        }
        // Only surface HP loss on boss fights when win% is flat AND HP swing is huge (>= 15 HP).
        let (hp_delta, hp_se) = if hp_changed {
            (-agg.delta_final_hp, agg.se_delta_final_hp)
        } else {
            (agg.delta_hp_loss, agg.se_delta_hp)
        };
        if hp_delta.abs() >= 15.0 {
            let (z_hp, call_hp) = significance_call(hp_delta, hp_se);
            if call_hp != "noise" {
                return (z_hp, call_hp);
            }
        }
        return (-z_win, "noise");
    }
    if hp_changed {
        let z_fhp = z_ratio(agg.delta_final_hp, agg.se_delta_final_hp);
        let z_win = z_ratio(agg.delta_win_pct, agg.se_delta_win_pct);
        // Positive delta_final_hp or delta_win_pct is good; negate to match neg-is-good sign.
        let best_mag = if z_win.abs() >= z_fhp.abs() {
            -z_win
        } else {
            -z_fhp
        };
        let label = if z_win >= 2.0 || z_fhp >= 2.0 {
            "sig+"
        } else if z_win <= -2.0 || z_fhp <= -2.0 {
            "worse"
        } else {
            "noise"
        };
        (best_mag, label)
    } else {
        let (z_hp, call_hp) = significance_call(agg.delta_hp_loss, agg.se_delta_hp);
        if call_hp != "noise" {
            return (z_hp, call_hp);
        }
        let z_win = z_ratio(agg.delta_win_pct, agg.se_delta_win_pct);
        if z_win >= 2.0 && agg.delta_hp_loss <= 0.0 {
            (-z_win, "sig+")
        } else if z_win <= -2.0 && agg.delta_hp_loss >= 0.0 {
            (-z_win, "worse")
        } else {
            (z_hp, "noise")
        }
    }
}

/// Wordle-style glance grade for a single run decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileGrade {
    Green,
    Gray,
    Yellow,
    Red,
}

impl TileGrade {
    pub fn emoji(self) -> &'static str {
        match self {
            Self::Green => "🟩",
            Self::Gray => "⬜",
            Self::Yellow => "🟨",
            Self::Red => "🟥",
        }
    }
}

/// Graded result of comparing `chosen_idx` against all other options on exact paired worlds.
#[derive(Clone, Debug, PartialEq)]
pub struct DecisionGradeResult {
    pub grade: TileGrade,
    pub best_idx: usize,
    /// Positive win-rate regret (`best - chosen`, percentage points; `0.0` when chosen is best/tied).
    pub regret_win_pct: f64,
    /// Positive ending-HP regret (`best - chosen`; equals HP saved when starting HP matches).
    pub regret_hp: f64,
}

/// Grade the player's actual decision (`chosen_idx`) directly from per-sample
/// paired outcomes `[encounter][option][sample]`.
pub fn grade_decision(
    outcomes: &[Vec<Vec<SampleOutcome>>],
    edits: &[VariantEdit],
    chosen_idx: usize,
) -> DecisionGradeResult {
    grade_decision_for_mode(outcomes, edits, chosen_idx, false)
}

/// Mode-aware decision grader (`all_boss = true` prioritizes Win% over HP loss
/// because 80% of missing HP is healed after boss victories).
pub fn grade_decision_for_mode(
    outcomes: &[Vec<Vec<SampleOutcome>>],
    edits: &[VariantEdit],
    chosen_idx: usize,
    all_boss: bool,
) -> DecisionGradeResult {
    let n_opt = edits.len();
    if n_opt <= 1 || chosen_idx >= n_opt || outcomes.is_empty() {
        return DecisionGradeResult {
            grade: TileGrade::Gray,
            best_idx: chosen_idx.min(n_opt.saturating_sub(1)),
            regret_win_pct: 0.0,
            regret_hp: 0.0,
        };
    }

    let any_hp_changed = edits.iter().any(VariantEdit::changes_start_hp);
    let mut best_beater: Option<(usize, f64, f64)> = None; // (idx, win_gain, hp_gain)
    let mut beat_any_alt = false;

    for (alt_idx, alt_edit) in edits.iter().enumerate() {
        if alt_idx == chosen_idx {
            continue;
        }
        let hp_differs = any_hp_changed || alt_edit.changes_start_hp();
        let alt_vs_chosen = aggregate_pair_delta(outcomes, chosen_idx, alt_idx);
        let (_, call) = aggregate_significance_for_mode(&alt_vs_chosen, hp_differs, all_boss);

        if call == "sig+" {
            let win_gain = alt_vs_chosen.delta_win_pct.max(0.0);
            let hp_gain = if hp_differs {
                alt_vs_chosen.delta_final_hp.max(0.0)
            } else {
                (-alt_vs_chosen.delta_hp_loss).max(0.0)
            };
            let better = match best_beater {
                None => true,
                Some((_, prev_win, prev_hp)) => {
                    if all_boss {
                        win_gain > prev_win + 1e-6
                            || ((win_gain - prev_win).abs() <= 1e-6 && hp_gain > prev_hp)
                    } else {
                        // Prioritize major win-rate swings, then HP saved.
                        (win_gain * 0.5 + hp_gain) > (prev_win * 0.5 + prev_hp)
                    }
                }
            };
            if better {
                best_beater = Some((alt_idx, win_gain, hp_gain));
            }
        } else if call == "worse" {
            beat_any_alt = true;
        }
    }

    if let Some((best_idx, regret_win_pct, regret_hp)) = best_beater {
        let grade = if all_boss {
            if regret_win_pct >= RED_REGRET_WIN_PCT {
                TileGrade::Red
            } else {
                TileGrade::Yellow
            }
        } else if regret_win_pct >= RED_REGRET_WIN_PCT || regret_hp >= RED_REGRET_HP {
            TileGrade::Red
        } else {
            TileGrade::Yellow
        };
        return DecisionGradeResult {
            grade,
            best_idx,
            regret_win_pct,
            regret_hp,
        };
    }

    DecisionGradeResult {
        grade: if beat_any_alt {
            TileGrade::Green
        } else {
            TileGrade::Gray
        },
        best_idx: chosen_idx,
        regret_win_pct: 0.0,
        regret_hp: 0.0,
    }
}

/// Configuration for running one gauntlet evaluation.
#[derive(Clone, Debug)]
pub struct GauntletConfig {
    pub encounters: Vec<EncounterSpec>,
    pub variants: Vec<VariantSpec>,
    /// Optional index of the player's chosen option so per-arm adaptive
    /// stopping keeps both baseline (`0`) and `chosen_idx` active as reference
    /// arms while any non-reference arm still needs more samples.
    pub chosen_idx: Option<usize>,
    pub mode: PilotMode,
    pub max_samples: u32,
    pub target_se: Option<f64>,
    pub min_samples: u32,
    pub batch_size: u32,
    pub coupled: bool,
    pub dominion_mode: DominionMode,
    pub base_holdback: PotionHoldback,
    pub hp_override: HpOverride,
    pub workers: usize,
    pub seed: u64,
}

/// Completed gauntlet evaluation for one `PilotMode`.
pub struct GauntletOutput {
    pub mode_label: String,
    pub elapsed_secs: f64,
    pub total_fights: usize,
    pub samples_completed: usize,
    pub converged_se: Option<f64>,
    pub base_entries: Vec<EntryDocument>,
    /// `[encounter_idx][variant_idx][sample_idx]`
    pub outcomes: Vec<Vec<Vec<SampleOutcome>>>,
}

pub fn build_base_entries(
    save_json: &str,
    encounters: &[EncounterSpec],
    dominion_mode: &DominionMode,
    hp_override: HpOverride,
) -> Result<Vec<EntryDocument>, String> {
    let entry_input =
        if save_json.contains("\"elites_visited\"") || save_json.contains("\"bosses_visited\"") {
            EntryInput::CaptureRun(save_json)
        } else {
            EntryInput::Save(save_json)
        };

    let mut base_entries = Vec::with_capacity(encounters.len());
    for enc in encounters {
        let mut entry = entry::entry_document(&EntryRequest {
            input: entry_input,
            encounter_id: Some(&enc.id),
            node_type: Some(&enc.node_type),
            game_build: GameBuild::V0_114_0,
            mcr_splice: false,
        })
        .map_err(|e| format!("entry_document failed for {}: {e:?}", enc.id))?;
        entry.map_point_type = Some(enc.node_type.clone());
        if entry.dread {
            let is_boss = enc.node_type == "boss";
            entry.dominion = if is_boss {
                None
            } else {
                match dominion_mode {
                    DominionMode::Act => enc.act_dominion.or(entry.dominion),
                    DominionMode::None => None,
                    DominionMode::All | DominionMode::Pool(_) => entry.dominion,
                    DominionMode::Fixed(dom) => Some(*dom),
                }
            };
        }
        entry.hp_entering = hp_override.resolve(entry.hp_entering, entry.max_hp_entering);
        base_entries.push(entry);
    }
    Ok(base_entries)
}

/// Decide whether a non-reference arm `vi` has enough samples to stop early
/// under adaptive SE sampling.
///
/// An arm settles once `samples_done >= min_samples` if:
/// - every sample on the arm (or baseline) was refused,
/// - its paired SE against baseline `0` (and `chosen_idx`, if distinct) is
///   `<= target_se`, or
/// - it is unambiguously worse (`call == "worse"` with `z >= 3.0` and
///   `se <= 1.5 * target_se`) than both baseline `0` and `chosen_idx`, so it
///   cannot be the winning option and its `"worse"` verdict is already firm.
fn arm_is_settled(
    outcomes: &[Vec<Vec<SampleOutcome>>],
    edits: &[VariantEdit],
    vi: usize,
    chosen_idx: Option<usize>,
    target_se: f64,
    all_boss: bool,
) -> (bool, f64) {
    let any_pair = outcomes
        .iter()
        .any(|enc| enc[0].iter().zip(enc[vi].iter()).any(|(b, v)| b.ok && v.ok));
    if !any_pair {
        return (true, 0.0);
    }

    let eval_vs = |ref_idx: usize| -> (f64, f64, &'static str) {
        let agg = aggregate_pair_delta(outcomes, ref_idx, vi);
        let hp_changed = edits[vi].changes_start_hp() || edits[ref_idx].changes_start_hp();
        let se = if hp_changed {
            agg.se_delta_final_hp
        } else {
            agg.se_delta_hp
        };
        let (z, call) = aggregate_significance_for_mode(&agg, hp_changed, all_boss);
        (se, z, call)
    };

    let (se_base, z_base, call_base) = eval_vs(0);
    let (se_chosen, z_chosen, call_chosen) = match chosen_idx {
        Some(c) if c != 0 && c < edits.len() => eval_vs(c),
        _ => (se_base, z_base, call_base),
    };
    let max_se = se_base.max(se_chosen);

    if max_se <= target_se {
        return (true, max_se);
    }
    let clearly_worse = call_base == "worse"
        && z_base >= 3.0
        && call_chosen == "worse"
        && z_chosen >= 3.0
        && max_se <= target_se * 1.5;
    (clearly_worse, max_se)
}

/// Evaluate a gauntlet of `(encounters x variants)` using fixed or adaptive SE sampling.
pub fn evaluate_gauntlet(
    save_json: &str,
    cfg: &GauntletConfig,
    policies: &PolicyBundle,
) -> Result<GauntletOutput, String> {
    if cfg.encounters.is_empty() {
        return Err("gauntlet has no encounters".to_string());
    }
    if cfg.variants.is_empty() {
        return Err("gauntlet has no variants".to_string());
    }
    let base_entries = build_base_entries(
        save_json,
        &cfg.encounters,
        &cfg.dominion_mode,
        cfg.hp_override,
    )?;

    let n_enc = cfg.encounters.len();
    let n_var = cfg.variants.len();
    let all_boss = cfg.encounters.iter().all(|e| e.node_type == "boss");
    let edits: Vec<VariantEdit> = cfg.variants.iter().map(|v| v.edit.clone()).collect();
    let chosen_ref = cfg.chosen_idx.filter(|&c| c < n_var);
    let mut cell_entries: Vec<Vec<(EntryDocument, PotionHoldback)>> = Vec::with_capacity(n_enc);
    for (ei, base) in base_entries.iter().enumerate() {
        let mut row = Vec::with_capacity(n_var);
        for var in &cfg.variants {
            let pair = apply_variant(base, var, cfg.base_holdback)
                .map_err(|e| format!("variant error on {}: {e}", cfg.encounters[ei].id))?;
            row.push(pair);
        }
        cell_entries.push(row);
    }

    let started = Instant::now();
    let mut outcomes: Vec<Vec<Vec<SampleOutcome>>> = (0..n_enc)
        .map(|_| (0..n_var).map(|_| Vec::new()).collect())
        .collect();
    let mut active_variants: Vec<bool> = vec![true; n_var];
    let max_samples = cfg.max_samples.max(1);
    let min_samples = cfg.min_samples.clamp(1, max_samples);
    let step_size = if cfg.target_se.is_some() {
        cfg.batch_size.max(1)
    } else {
        max_samples
    };
    let mut samples_done = 0u32;
    let mut total_fights = 0usize;
    let mut converged_se = None;

    while samples_done < max_samples {
        let active_vis: Vec<usize> = active_variants
            .iter()
            .enumerate()
            .filter_map(|(vi, &on)| on.then_some(vi))
            .collect();
        if active_vis.is_empty() {
            break;
        }
        let n_active = active_vis.len();
        let batch_start = samples_done;
        let batch_end = (samples_done + step_size).min(max_samples);
        let batch_len = (batch_end - batch_start) as usize;
        let batch_jobs = n_enc * n_active * batch_len;

        let run_one = |job: usize| -> SampleOutcome {
            let local_si = job % batch_len;
            let sample_idx = batch_start + (local_si as u32);
            let cell_idx = job / batch_len;
            let vi = active_vis[cell_idx % n_active];
            let ei = cell_idx / n_active;
            let (ref var_entry, holdback) = cell_entries[ei][vi];
            let reseeded = reseeded_entry(
                var_entry,
                &ReseedSpec {
                    base_deck: &base_entries[ei].deck_entering,
                    edit: &cfg.variants[vi].edit,
                    coupled: cfg.coupled,
                    dominion_mode: &cfg.dominion_mode,
                    is_boss: cfg.encounters[ei].node_type == "boss",
                    base_seed: cfg.seed,
                    encounter_idx: ei,
                    sample: sample_idx,
                },
            );
            let vi_mix = if cfg.coupled {
                0
            } else {
                (vi as u64).wrapping_mul(0x517C_C1B7_2722_0A95)
            };
            let sample_seed = cfg.seed
                ^ ((ei as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
                ^ vi_mix
                ^ ((u64::from(sample_idx)).wrapping_mul(0xBF58_476D_1CE4_E5B9));
            eval_single_sample(&reseeded, holdback, &cfg.mode, policies, sample_seed)
        };

        let batch_results: Vec<SampleOutcome> = {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let workers = cfg.workers.max(1);
                if workers <= 1 || batch_jobs <= 1 {
                    (0..batch_jobs).map(run_one).collect()
                } else {
                    let slots: Vec<std::sync::Mutex<Option<SampleOutcome>>> = (0..batch_jobs)
                        .map(|_| std::sync::Mutex::new(None))
                        .collect();
                    let next_idx = AtomicUsize::new(0);
                    std::thread::scope(|s| {
                        for _ in 0..workers {
                            let next_idx = &next_idx;
                            let slots = &slots;
                            let run_one = &run_one;
                            s.spawn(move || {
                                loop {
                                    let job = next_idx.fetch_add(1, Ordering::Relaxed);
                                    if job >= batch_jobs {
                                        break;
                                    }
                                    let out = run_one(job);
                                    *slots[job].lock().unwrap() = Some(out);
                                }
                            });
                        }
                    });
                    slots
                        .into_iter()
                        .map(|m| m.into_inner().unwrap().unwrap())
                        .collect()
                }
            }
            #[cfg(target_arch = "wasm32")]
            {
                (0..batch_jobs).map(run_one).collect()
            }
        };

        for (ei, enc_row) in outcomes.iter_mut().enumerate() {
            for (ai, &vi) in active_vis.iter().enumerate() {
                for local_si in 0..batch_len {
                    let job = (ei * n_active + ai) * batch_len + local_si;
                    enc_row[vi].push(batch_results[job].clone());
                }
            }
        }
        samples_done = batch_end;
        total_fights += batch_jobs;

        // Deterministic entry/engine refusal: if an entire first batch refused
        // across every encounter and variant, don't burn remaining batches.
        let any_ok = outcomes
            .iter()
            .any(|enc| enc.iter().any(|var| var.iter().any(|o| o.ok)));
        if !any_ok {
            break;
        }

        if let Some(target_se) = cfg.target_se
            && n_var > 1
            && samples_done >= min_samples
        {
            let mut worst_se = 0.0f64;
            let mut any_non_ref_active = false;
            for (vi, active) in active_variants.iter_mut().enumerate() {
                let is_ref = vi == 0 || Some(vi) == chosen_ref;
                if is_ref || !*active {
                    continue;
                }
                let (settled, se) =
                    arm_is_settled(&outcomes, &edits, vi, chosen_ref, target_se, all_boss);
                worst_se = worst_se.max(se);
                if settled {
                    *active = false;
                } else {
                    any_non_ref_active = true;
                }
            }
            if !any_non_ref_active {
                converged_se = Some(worst_se);
                break;
            }
        }
    }

    let elapsed_secs = started.elapsed().as_secs_f64();
    let samples_completed = samples_done as usize;

    Ok(GauntletOutput {
        mode_label: cfg.mode.label(),
        elapsed_secs,
        total_fights,
        samples_completed,
        converged_se,
        base_entries,
        outcomes,
    })
}

// ---------------------------------------------------------------------------
// `run-forecast-v1` Plan & Output Schema
// ---------------------------------------------------------------------------

fn default_true() -> bool {
    true
}

fn default_seed() -> u64 {
    42
}

fn default_mode() -> String {
    "ismcts:40".to_string()
}

fn default_samples() -> u32 {
    120
}

fn default_min_samples() -> u32 {
    80
}

fn default_batch_size() -> u32 {
    40
}

fn default_holdback() -> String {
    "no-potions".to_string()
}

fn default_hp() -> String {
    "full".to_string()
}

fn default_dominion() -> String {
    "act".to_string()
}

/// Metadata identifying the run being reviewed.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RunMeta {
    pub seed: String,
    pub character: String,
    pub ascension: u32,
    pub dread: bool,
    pub win: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub killed_by_encounter: Option<String>,
    pub floors_reached: u32,
}

/// Input plan describing one decision tile to evaluate.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecisionPlan {
    pub id: String,
    pub floor: u32,
    pub act_index: usize,
    /// e.g. `"card_offer"`, `"boss_card_offer"`, `"rest_site"`, `"fight_potions"`.
    pub kind: String,
    pub title: String,
    pub save_path: String,
    pub encounters: Vec<String>,
    #[serde(default = "default_dominion")]
    pub dominion: String,
    #[serde(default = "default_hp")]
    pub hp: String,
    #[serde(default = "default_holdback")]
    pub holdback: String,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default = "default_samples")]
    pub samples: u32,
    #[serde(default)]
    pub target_se: Option<f64>,
    #[serde(default = "default_min_samples")]
    pub min_samples: u32,
    #[serde(default = "default_batch_size")]
    pub batch_size: u32,
    /// Options for this decision. `options[0]` must be `"baseline"`.
    pub options: Vec<OptionPlan>,
}

/// One candidate choice inside a `DecisionPlan`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptionPlan {
    pub label: String,
    pub variant: String,
    #[serde(default)]
    pub chosen: bool,
}

/// Input plan describing an Act Dominion luck check.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DominionCheckPlan {
    pub act_index: usize,
    pub act_id: String,
    pub eval_floor: u32,
    pub save_path: String,
    pub encounters: Vec<String>,
    pub actual_dominion: String,
    #[serde(default)]
    pub compare_dominions: Vec<String>,
    #[serde(default = "default_true")]
    pub include_all: bool,
    #[serde(default)]
    pub include_boss: bool,
    #[serde(default = "default_hp")]
    pub hp: String,
    #[serde(default = "default_holdback")]
    pub holdback: String,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default = "default_samples")]
    pub samples: u32,
}

/// Complete multi-decision forecast plan fed into `execute_run_forecast_plan`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunForecastPlan {
    pub run: RunMeta,
    #[serde(default = "default_mode")]
    pub default_mode: String,
    #[serde(default = "default_true")]
    pub coupled: bool,
    #[serde(default = "default_seed")]
    pub seed: u64,
    #[serde(default)]
    pub dominion_checks: Vec<DominionCheckPlan>,
    pub decisions: Vec<DecisionPlan>,
}

/// Per-encounter baseline forecast row inside `run-forecast-v1`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EncounterBaselineForecast {
    pub encounter: String,
    pub n_ok: usize,
    pub n_refused: usize,
    pub win_rate: f64,
    pub mean_hp_loss: f64,
    pub se_hp_loss: f64,
    pub mean_final_hp: f64,
    pub p50_hp_loss: f64,
    pub p75_hp_loss: f64,
    pub p90_hp_loss: f64,
    pub mean_turns: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_refusal: Option<String>,
}

/// Per-encounter delta row for one option relative to the baseline option.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EncounterDeltaForecast {
    pub encounter: String,
    pub n_pairs: usize,
    pub delta_win_pct: f64,
    pub se_delta_win_pct: f64,
    pub delta_hp_loss: f64,
    pub se_delta_hp: f64,
    pub delta_final_hp: f64,
    pub se_delta_final_hp: f64,
    pub delta_p90_hp: f64,
}

/// One evaluated option inside a `DecisionForecast`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptionForecast {
    pub label: String,
    pub variant: String,
    pub chosen: bool,
    pub is_baseline: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub win_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_hp_loss: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_final_hp: Option<f64>,
    pub delta_win_pct: f64,
    pub se_delta_win_pct: f64,
    pub delta_hp_loss: f64,
    pub se_delta_hp: f64,
    pub delta_final_hp: f64,
    pub se_delta_final_hp: f64,
    pub delta_p90_hp: f64,
    pub z: Option<f64>,
    pub call: String,
    pub encounters: Vec<EncounterDeltaForecast>,
}

/// One Wordle-tile decision in `run-forecast-v1`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecisionForecast {
    pub id: String,
    pub floor: u32,
    pub act_index: usize,
    pub kind: String,
    pub title: String,
    pub grade: TileGrade,
    pub headline: String,
    pub chosen_option: String,
    pub best_option: String,
    pub pilot_mode: String,
    pub samples: usize,
    pub elapsed_secs: f64,
    pub dominion: String,
    pub hp_evaluated: i64,
    pub max_hp: i64,
    pub holdback: String,
    pub regret_win_pct: f64,
    pub regret_hp: f64,
    pub baseline_encounters: Vec<EncounterBaselineForecast>,
    pub options: Vec<OptionForecast>,
}

/// One Dominion row inside `DominionLuckForecast`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DominionComparisonRow {
    pub dominion: String,
    pub is_actual: bool,
    pub avg_win_pct: f64,
    pub avg_hp_loss: f64,
    pub encounters: Vec<EncounterBaselineForecast>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boss: Option<EncounterBaselineForecast>,
}

/// Act Dominion luck summary inside `run-forecast-v1`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DominionLuckForecast {
    pub act_index: usize,
    pub act_id: String,
    pub eval_floor: u32,
    pub actual_dominion: String,
    pub pilot_mode: String,
    pub samples: usize,
    pub actual_avg_win_pct: f64,
    pub actual_avg_hp_loss: f64,
    pub all_avg_win_pct: Option<f64>,
    pub all_avg_hp_loss: Option<f64>,
    pub delta_win_pct_vs_avg: Option<f64>,
    pub delta_hp_vs_avg: Option<f64>,
    pub verdict: String,
    pub comparisons: Vec<DominionComparisonRow>,
}

/// Counts of each Wordle tile color across the run.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StripCounts {
    pub green: usize,
    pub gray: usize,
    pub yellow: usize,
    pub red: usize,
}

/// Top-level glance summary powering the Wordle strip and Discord copy button.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunForecastSummary {
    pub strip: Vec<TileGrade>,
    pub counts: StripCounts,
    pub biggest_swing_floor: Option<u32>,
    pub headline: String,
    pub discord_summary: String,
}

/// Complete `run-forecast-v1` document persisted by workers and rendered by the site.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunForecastV1 {
    pub schema: String,
    pub engine_build: String,
    pub pilot_mode: String,
    pub coupled: bool,
    pub total_elapsed_secs: f64,
    pub run: RunMeta,
    pub summary: RunForecastSummary,
    pub dominion_luck: Vec<DominionLuckForecast>,
    pub decisions: Vec<DecisionForecast>,
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn finite_opt(x: f64) -> Option<f64> {
    if x.is_finite() { Some(round2(x)) } else { None }
}

fn encounter_baselines(
    encounters: &[EncounterSpec],
    outcomes: &[Vec<Vec<SampleOutcome>>],
) -> Vec<EncounterBaselineForecast> {
    encounters
        .iter()
        .enumerate()
        .map(|(ei, enc)| {
            let s = summarize_cell(&outcomes[ei][0]);
            let first_refusal = if s.n_refused > 0 {
                outcomes[ei][0]
                    .iter()
                    .find_map(|o| (!o.ok).then(|| o.detail.clone()).flatten())
            } else {
                None
            };
            EncounterBaselineForecast {
                encounter: enc.id.clone(),
                n_ok: s.n_ok,
                n_refused: s.n_refused,
                win_rate: round2(s.win_rate * 100.0),
                mean_hp_loss: round2(s.mean_hp_loss),
                se_hp_loss: round2(s.se_hp_loss),
                mean_final_hp: round2(s.mean_final_hp),
                p50_hp_loss: round1(s.p50_hp_loss),
                p75_hp_loss: round1(s.p75_hp_loss),
                p90_hp_loss: round1(s.p90_hp_loss),
                mean_turns: round1(s.mean_turns),
                first_refusal,
            }
        })
        .collect()
}

fn format_decision_headline(
    _plan: &DecisionPlan,
    grade: &DecisionGradeResult,
    options: &[OptionForecast],
    baseline_encounters: &[EncounterBaselineForecast],
    all_boss: bool,
    any_hp_changed: bool,
) -> String {
    let chosen = options
        .iter()
        .find(|o| o.chosen)
        .map(|o| o.label.as_str())
        .unwrap_or("baseline");
    let best = options
        .get(grade.best_idx)
        .map(|o| o.label.as_str())
        .unwrap_or(chosen);

    match grade.grade {
        TileGrade::Red | TileGrade::Yellow => {
            if all_boss {
                format!(
                    "{best} beat {chosen} in sim (+{:.1}% win)",
                    grade.regret_win_pct
                )
            } else if grade.regret_win_pct >= 5.0 {
                let hp_unit = if any_hp_changed { "end HP" } else { "HP" };
                format!(
                    "{best} beat {chosen} in sim (+{:.1}% win, +{:.1} {hp_unit})",
                    grade.regret_win_pct, grade.regret_hp
                )
            } else {
                format!(
                    "{best} saved {:.1} HP over {chosen} (+{:.1}% win)",
                    grade.regret_hp, grade.regret_win_pct
                )
            }
        }
        TileGrade::Green => {
            if let Some(opt) = options.iter().find(|o| o.chosen)
                && !opt.is_baseline
            {
                if all_boss {
                    return format!(
                        "{chosen} led in sim ({:+.1}% win vs base)",
                        opt.delta_win_pct
                    );
                }
                // Positive = more HP kept / saved relative to baseline.
                let (hp_delta, hp_se, hp_unit) = if any_hp_changed {
                    (opt.delta_final_hp, opt.se_delta_final_hp, "end HP")
                } else {
                    (-opt.delta_hp_loss, opt.se_delta_hp, "HP")
                };
                if opt.delta_win_pct >= 5.0 {
                    return format!(
                        "{chosen} led in sim (+{:.1}% win, {:+.2}±{:.2} {hp_unit})",
                        opt.delta_win_pct, hp_delta, hp_se
                    );
                }
                return format!(
                    "{chosen} led in sim ({:+.2}±{:.2} {hp_unit} vs base)",
                    hp_delta, hp_se
                );
            }
            format!("{chosen} led in sim (alternatives averaged worse)")
        }
        TileGrade::Gray => {
            let all_refused = !baseline_encounters.is_empty()
                && baseline_encounters
                    .iter()
                    .all(|e| e.n_ok == 0 && e.n_refused > 0);
            if all_refused {
                return "Sim refused all samples (inconclusive)".to_string();
            }
            let all_zero_wins = !baseline_encounters.is_empty()
                && !options.is_empty()
                && options.iter().all(|o| o.win_rate.is_some_and(|w| w <= 0.0));
            if all_zero_wins {
                return "All options lost 100% in sim with deck frozen here (inconclusive)"
                    .to_string();
            }
            format!("{chosen} was within sampling noise of alternatives")
        }
    }
}

/// Build the top-level Wordle strip summary and Discord copy string from graded decisions.
pub fn build_run_summary(run: &RunMeta, decisions: &[DecisionForecast]) -> RunForecastSummary {
    let mut strip = Vec::with_capacity(decisions.len());
    let mut counts = StripCounts::default();
    let mut biggest: Option<&DecisionForecast> = None;

    for d in decisions {
        strip.push(d.grade);
        match d.grade {
            TileGrade::Green => counts.green += 1,
            TileGrade::Gray => counts.gray += 1,
            TileGrade::Yellow => counts.yellow += 1,
            TileGrade::Red => counts.red += 1,
        }
        if matches!(d.grade, TileGrade::Red | TileGrade::Yellow) {
            let score = |x: &DecisionForecast| x.regret_win_pct * 0.5 + x.regret_hp;
            if biggest.is_none_or(|b| score(d) > score(b)) {
                biggest = Some(d);
            }
        }
    }

    let all_refused = !decisions.is_empty()
        && decisions.iter().all(|d| {
            !d.baseline_encounters.is_empty()
                && d.baseline_encounters
                    .iter()
                    .all(|e| e.n_ok == 0 && e.n_refused > 0)
        });
    let emoji_strip: String = strip.iter().map(|g| g.emoji()).collect();
    let (biggest_swing_floor, headline) = if let Some(b) = biggest {
        (
            Some(b.floor),
            format!("Biggest swing: F{} {}", b.floor, b.headline),
        )
    } else if counts.green > 0 {
        (
            None,
            format!(
                "Clean in sim: {}/{} top, 0 major swings",
                counts.green,
                decisions.len()
            ),
        )
    } else if all_refused {
        (None, "Sim refused all evaluated decisions".to_string())
    } else {
        (
            None,
            "All evaluated decisions were within noise".to_string(),
        )
    };

    let discord_summary = format!("{} · {} · {}", run.seed, emoji_strip, headline);
    RunForecastSummary {
        strip,
        counts,
        biggest_swing_floor,
        headline,
        discord_summary,
    }
}

/// Execute a full `RunForecastPlan` and return the structured `run-forecast-v1` document.
pub fn execute_run_forecast_plan(
    plan: &RunForecastPlan,
    policies: &PolicyBundle,
    workers: usize,
) -> Result<RunForecastV1, String> {
    let started = Instant::now();
    let default_pilot = PilotMode::parse(&plan.default_mode)?;

    let mut dominion_luck = Vec::new();
    if plan.run.dread {
        'dom_checks: for dc in &plan.dominion_checks {
            let save_json = fs::read_to_string(&dc.save_path)
                .map_err(|e| format!("dominion check save {}: {e}", dc.save_path))?;
            let mode = match &dc.mode {
                Some(m) => PilotMode::parse(m)?,
                None => default_pilot.clone(),
            };
            let hp = HpOverride::parse(&dc.hp)?;
            let holdback = base_holdback_from_str(&dc.holdback)?;
            let encounters: Vec<EncounterSpec> = dc
                .encounters
                .iter()
                .map(|raw| {
                    let id = canonical_id(raw, "ENCOUNTER");
                    let node_type = infer_node_type(&id).to_string();
                    EncounterSpec {
                        id,
                        node_type,
                        act_dominion: None,
                    }
                })
                .collect();

            let mut dom_list: Vec<(String, DominionMode, bool)> = Vec::new();
            let actual_mode = DominionMode::parse(&dc.actual_dominion)?;
            dom_list.push((actual_mode.label(), actual_mode, true));
            for raw in &dc.compare_dominions {
                let dm = DominionMode::parse(raw)?;
                let lbl = dm.label();
                if !dom_list.iter().any(|(existing, _, _)| existing == &lbl) {
                    dom_list.push((lbl, dm, false));
                }
            }
            if dc.include_all && !dom_list.iter().any(|(existing, _, _)| existing == "all") {
                dom_list.push(("all".to_string(), DominionMode::All, false));
            }

            let mut comparisons = Vec::with_capacity(dom_list.len());
            for (lbl, dm, is_actual) in dom_list {
                let fixed_dom = match dm {
                    DominionMode::Fixed(d) => Some(d),
                    _ => None,
                };
                let out = evaluate_gauntlet(
                    &save_json,
                    &GauntletConfig {
                        encounters: encounters.clone(),
                        variants: vec![VariantSpec::baseline()],
                        chosen_idx: None,
                        mode: mode.clone(),
                        max_samples: dc.samples.max(1),
                        target_se: None,
                        min_samples: dc.samples.max(1),
                        batch_size: dc.samples.max(1),
                        coupled: plan.coupled,
                        dominion_mode: dm,
                        base_holdback: holdback,
                        hp_override: hp,
                        workers,
                        seed: plan.seed ^ ((dc.act_index as u64 + 1) * 0x9E37_79B9_7F4A_7C15),
                    },
                    policies,
                )?;
                if out.base_entries.first().is_some_and(|e| !e.dread) {
                    continue 'dom_checks;
                }
                let enc_rows = encounter_baselines(&encounters, &out.outcomes);
                let n = enc_rows.len().max(1) as f64;
                let avg_win_pct = round2(enc_rows.iter().map(|r| r.win_rate).sum::<f64>() / n);
                let avg_hp_loss = round2(enc_rows.iter().map(|r| r.mean_hp_loss).sum::<f64>() / n);
                let boss_row = if dc.include_boss
                    && let Some(dom) = fixed_dom
                {
                    let boss_enc = vec![EncounterSpec {
                        id: dominion_boss_encounter(dom).to_string(),
                        node_type: "boss".to_string(),
                        act_dominion: None,
                    }];
                    let boss_out = evaluate_gauntlet(
                        &save_json,
                        &GauntletConfig {
                            encounters: boss_enc.clone(),
                            variants: vec![VariantSpec::baseline()],
                            chosen_idx: None,
                            mode: mode.clone(),
                            max_samples: dc.samples.max(1),
                            target_se: None,
                            min_samples: dc.samples.max(1),
                            batch_size: dc.samples.max(1),
                            coupled: plan.coupled,
                            dominion_mode: DominionMode::None,
                            base_holdback: holdback,
                            hp_override: hp,
                            workers,
                            seed: plan.seed ^ ((dc.act_index as u64 + 1) * 0xBF58_476D_1CE4_E5B9),
                        },
                        policies,
                    )?;
                    encounter_baselines(&boss_enc, &boss_out.outcomes)
                        .into_iter()
                        .next()
                } else {
                    None
                };
                comparisons.push(DominionComparisonRow {
                    dominion: lbl,
                    is_actual,
                    avg_win_pct,
                    avg_hp_loss,
                    encounters: enc_rows,
                    boss: boss_row,
                });
            }

            if !dc.include_all && comparisons.len() >= 2 {
                let m = comparisons.len() as f64;
                let avg_win_pct =
                    round2(comparisons.iter().map(|r| r.avg_win_pct).sum::<f64>() / m);
                let avg_hp_loss =
                    round2(comparisons.iter().map(|r| r.avg_hp_loss).sum::<f64>() / m);
                let n_enc = comparisons[0].encounters.len();
                let avg_encounters: Vec<EncounterBaselineForecast> = (0..n_enc)
                    .map(|ei| {
                        let first = &comparisons[0].encounters[ei];
                        let sum_f = |f: fn(&EncounterBaselineForecast) -> f64| {
                            comparisons
                                .iter()
                                .filter_map(|r| r.encounters.get(ei).map(f))
                                .sum::<f64>()
                                / m
                        };
                        EncounterBaselineForecast {
                            encounter: first.encounter.clone(),
                            n_ok: comparisons
                                .iter()
                                .filter_map(|r| r.encounters.get(ei).map(|e| e.n_ok))
                                .sum(),
                            n_refused: comparisons
                                .iter()
                                .filter_map(|r| r.encounters.get(ei).map(|e| e.n_refused))
                                .sum(),
                            win_rate: round2(sum_f(|e| e.win_rate)),
                            mean_hp_loss: round2(sum_f(|e| e.mean_hp_loss)),
                            se_hp_loss: round2(sum_f(|e| e.se_hp_loss)),
                            mean_final_hp: round2(sum_f(|e| e.mean_final_hp)),
                            p50_hp_loss: round1(sum_f(|e| e.p50_hp_loss)),
                            p75_hp_loss: round1(sum_f(|e| e.p75_hp_loss)),
                            p90_hp_loss: round1(sum_f(|e| e.p90_hp_loss)),
                            mean_turns: round1(sum_f(|e| e.mean_turns)),
                            first_refusal: comparisons.iter().find_map(|r| {
                                r.encounters.get(ei).and_then(|e| e.first_refusal.clone())
                            }),
                        }
                    })
                    .collect();
                let boss_rows: Vec<&EncounterBaselineForecast> =
                    comparisons.iter().filter_map(|r| r.boss.as_ref()).collect();
                let avg_boss = if boss_rows.len() == comparisons.len() {
                    let bm = boss_rows.len() as f64;
                    let sum_b = |f: fn(&EncounterBaselineForecast) -> f64| {
                        boss_rows.iter().map(|b| f(b)).sum::<f64>() / bm
                    };
                    Some(EncounterBaselineForecast {
                        encounter: "ACT_BOSS_AVG".to_string(),
                        n_ok: boss_rows.iter().map(|b| b.n_ok).sum(),
                        n_refused: boss_rows.iter().map(|b| b.n_refused).sum(),
                        win_rate: round2(sum_b(|b| b.win_rate)),
                        mean_hp_loss: round2(sum_b(|b| b.mean_hp_loss)),
                        se_hp_loss: round2(sum_b(|b| b.se_hp_loss)),
                        mean_final_hp: round2(sum_b(|b| b.mean_final_hp)),
                        p50_hp_loss: round1(sum_b(|b| b.p50_hp_loss)),
                        p75_hp_loss: round1(sum_b(|b| b.p75_hp_loss)),
                        p90_hp_loss: round1(sum_b(|b| b.p90_hp_loss)),
                        mean_turns: round1(sum_b(|b| b.mean_turns)),
                        first_refusal: boss_rows.iter().find_map(|b| b.first_refusal.clone()),
                    })
                } else {
                    None
                };
                comparisons.push(DominionComparisonRow {
                    dominion: "act_avg".to_string(),
                    is_actual: false,
                    avg_win_pct,
                    avg_hp_loss,
                    encounters: avg_encounters,
                    boss: avg_boss,
                });
            }

            let actual_row = &comparisons[0];
            let baseline_row = comparisons
                .iter()
                .find(|r| r.dominion == "act_avg" || r.dominion == "all");
            let (all_win, all_hp, d_win, d_hp, verdict) = if let Some(all) = baseline_row {
                let dw = round2(actual_row.avg_win_pct - all.avg_win_pct);
                let dh = round2(actual_row.avg_hp_loss - all.avg_hp_loss);
                let verdict = if dh <= -2.0 || dw >= 4.0 {
                    "favorable"
                } else if dh >= 2.0 || dw <= -4.0 {
                    "unfavorable"
                } else {
                    "average"
                };
                (
                    Some(all.avg_win_pct),
                    Some(all.avg_hp_loss),
                    Some(dw),
                    Some(dh),
                    verdict.to_string(),
                )
            } else {
                (None, None, None, None, "measured".to_string())
            };

            dominion_luck.push(DominionLuckForecast {
                act_index: dc.act_index,
                act_id: dc.act_id.clone(),
                eval_floor: dc.eval_floor,
                actual_dominion: actual_row.dominion.clone(),
                pilot_mode: mode.label(),
                samples: dc.samples as usize,
                actual_avg_win_pct: actual_row.avg_win_pct,
                actual_avg_hp_loss: actual_row.avg_hp_loss,
                all_avg_win_pct: all_win,
                all_avg_hp_loss: all_hp,
                delta_win_pct_vs_avg: d_win,
                delta_hp_vs_avg: d_hp,
                verdict,
                comparisons,
            });
        }
    }

    let mut decisions = Vec::with_capacity(plan.decisions.len());
    for (di, dp) in plan.decisions.iter().enumerate() {
        if dp.options.is_empty() {
            return Err(format!("decision {} has no options", dp.id));
        }
        let save_json = fs::read_to_string(&dp.save_path)
            .map_err(|e| format!("decision {} save {}: {e}", dp.id, dp.save_path))?;
        let mode = match &dp.mode {
            Some(m) => PilotMode::parse(m)?,
            None => default_pilot.clone(),
        };
        let dominion_mode = DominionMode::parse(&dp.dominion)?;
        let hp_override = HpOverride::parse(&dp.hp)?;
        let base_holdback = base_holdback_from_str(&dp.holdback)?;
        let encounters: Vec<EncounterSpec> = dp
            .encounters
            .iter()
            .map(|raw| {
                let id = canonical_id(raw, "ENCOUNTER");
                let node_type = infer_node_type(&id).to_string();
                EncounterSpec {
                    id,
                    node_type,
                    act_dominion: None,
                }
            })
            .collect();

        let mut variants = Vec::with_capacity(dp.options.len());
        for (oi, opt) in dp.options.iter().enumerate() {
            let parsed = VariantSpec::parse(&opt.variant)?;
            if oi == 0 && !matches!(parsed.edit, VariantEdit::Baseline) {
                return Err(format!(
                    "decision {}: options[0] must be baseline, got {:?}",
                    dp.id, opt.variant
                ));
            }
            variants.push(parsed);
        }
        let chosen_idx = dp.options.iter().position(|o| o.chosen).unwrap_or(0);

        let out = evaluate_gauntlet(
            &save_json,
            &GauntletConfig {
                encounters: encounters.clone(),
                variants: variants.clone(),
                chosen_idx: Some(chosen_idx),
                mode: mode.clone(),
                max_samples: dp.samples.max(1),
                target_se: dp.target_se,
                min_samples: dp.min_samples.max(1),
                batch_size: dp.batch_size.max(1),
                coupled: plan.coupled,
                dominion_mode: dominion_mode.clone(),
                base_holdback,
                hp_override,
                workers,
                seed: plan.seed ^ ((di as u64 + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9)),
            },
            policies,
        )?;

        let edits: Vec<VariantEdit> = variants.iter().map(|v| v.edit.clone()).collect();
        let all_boss = !encounters.is_empty() && encounters.iter().all(|e| e.node_type == "boss");
        let any_hp_changed = edits.iter().any(VariantEdit::changes_start_hp);
        let grade_res = grade_decision_for_mode(&out.outcomes, &edits, chosen_idx, all_boss);
        let baseline_encounters = encounter_baselines(&encounters, &out.outcomes);

        let n_enc_f = encounters.len().max(1) as f64;
        let option_abs_stats = |vi: usize| -> (f64, f64, f64) {
            let mut sum_win = 0.0;
            let mut sum_loss = 0.0;
            let mut sum_fhp = 0.0;
            for enc_row in &out.outcomes {
                let s = summarize_cell(&enc_row[vi]);
                sum_win += s.win_rate * 100.0;
                sum_loss += s.mean_hp_loss;
                sum_fhp += s.mean_final_hp;
            }
            (
                round2(sum_win / n_enc_f),
                round2(sum_loss / n_enc_f),
                round2(sum_fhp / n_enc_f),
            )
        };

        let mut option_rows = Vec::with_capacity(variants.len());
        for (vi, (opt_plan, var_spec)) in dp.options.iter().zip(variants.iter()).enumerate() {
            let (abs_win, abs_loss, abs_fhp) = option_abs_stats(vi);
            if vi == 0 {
                option_rows.push(OptionForecast {
                    label: opt_plan.label.clone(),
                    variant: opt_plan.variant.clone(),
                    chosen: vi == chosen_idx,
                    is_baseline: true,
                    win_rate: Some(abs_win),
                    mean_hp_loss: Some(abs_loss),
                    mean_final_hp: Some(abs_fhp),
                    delta_win_pct: 0.0,
                    se_delta_win_pct: 0.0,
                    delta_hp_loss: 0.0,
                    se_delta_hp: 0.0,
                    delta_final_hp: 0.0,
                    se_delta_final_hp: 0.0,
                    delta_p90_hp: 0.0,
                    z: Some(0.0),
                    call: "base".to_string(),
                    encounters: Vec::new(),
                });
            } else {
                let agg = aggregate_pair_delta(&out.outcomes, 0, vi);
                let (z, call) = aggregate_significance_for_mode(
                    &agg,
                    any_hp_changed || var_spec.edit.changes_start_hp(),
                    all_boss,
                );
                let per_enc = encounters
                    .iter()
                    .enumerate()
                    .map(|(ei, enc)| {
                        let pd = paired_delta(&out.outcomes[ei][0], &out.outcomes[ei][vi]);
                        EncounterDeltaForecast {
                            encounter: enc.id.clone(),
                            n_pairs: pd.n_pairs,
                            delta_win_pct: round2(pd.delta_win_pct),
                            se_delta_win_pct: round2(pd.se_delta_win_pct),
                            delta_hp_loss: round2(pd.delta_hp_loss),
                            se_delta_hp: round2(pd.se_delta_hp),
                            delta_final_hp: round2(pd.delta_final_hp),
                            se_delta_final_hp: round2(pd.se_delta_final_hp),
                            delta_p90_hp: round1(pd.delta_p90_hp),
                        }
                    })
                    .collect();
                option_rows.push(OptionForecast {
                    label: opt_plan.label.clone(),
                    variant: opt_plan.variant.clone(),
                    chosen: vi == chosen_idx,
                    is_baseline: false,
                    win_rate: Some(abs_win),
                    mean_hp_loss: Some(abs_loss),
                    mean_final_hp: Some(abs_fhp),
                    delta_win_pct: round2(agg.delta_win_pct),
                    se_delta_win_pct: round2(agg.se_delta_win_pct),
                    delta_hp_loss: round2(agg.delta_hp_loss),
                    se_delta_hp: round2(agg.se_delta_hp),
                    delta_final_hp: round2(agg.delta_final_hp),
                    se_delta_final_hp: round2(agg.se_delta_final_hp),
                    delta_p90_hp: round1(agg.delta_p90_hp),
                    z: finite_opt(z),
                    call: call.to_string(),
                    encounters: per_enc,
                });
            }
        }

        let first_base = &out.base_entries[0];
        let dom_label = if !first_base.dread {
            "None".to_string()
        } else if dominion_mode == DominionMode::All {
            "All".to_string()
        } else if let DominionMode::Pool(ref list) = dominion_mode {
            list.iter()
                .map(|d| d.as_str())
                .collect::<Vec<_>>()
                .join(",")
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

        let headline = format_decision_headline(
            dp,
            &grade_res,
            &option_rows,
            &baseline_encounters,
            all_boss,
            any_hp_changed,
        );
        decisions.push(DecisionForecast {
            id: dp.id.clone(),
            floor: dp.floor,
            act_index: dp.act_index,
            kind: dp.kind.clone(),
            title: dp.title.clone(),
            grade: grade_res.grade,
            headline,
            chosen_option: dp.options[chosen_idx].label.clone(),
            best_option: dp.options[grade_res.best_idx].label.clone(),
            pilot_mode: out.mode_label,
            samples: out.samples_completed,
            elapsed_secs: round2(out.elapsed_secs),
            dominion: dom_label,
            hp_evaluated: first_base.hp_entering,
            max_hp: first_base.max_hp_entering,
            holdback: dp.holdback.clone(),
            regret_win_pct: round2(grade_res.regret_win_pct),
            regret_hp: round2(grade_res.regret_hp),
            baseline_encounters,
            options: option_rows,
        });
    }

    let summary = build_run_summary(&plan.run, &decisions);
    Ok(RunForecastV1 {
        schema: RUN_FORECAST_SCHEMA_V1.to_string(),
        engine_build: ENGINE_BUILD_ID.to_string(),
        pilot_mode: default_pilot.label(),
        coupled: plan.coupled,
        total_elapsed_secs: round2(started.elapsed().as_secs_f64()),
        run: plan.run.clone(),
        summary,
        dominion_luck,
        decisions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::belt::Belt;
    use crate::entry::relics::RelicEntry;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn sample_entry() -> EntryDocument {
        EntryDocument {
            game_build: GameBuild::V0_114_0,
            save_schema_version: 22,
            seed: "TESTSEED".to_string(),
            character: Some("CHARACTER.IRONCLAD".to_string()),
            encounter_id: "ENCOUNTER.BYRDONIS_ELITE".to_string(),
            node_type: Some("elite".to_string()),
            node_index: 7,
            deck_entering: vec![
                DeckEntry {
                    id: "CARD.STRIKE_IRONCLAD".to_string(),
                    upgrade_level: 0,
                    props: None,
                    enchantment: None,
                    enchant_amount: None,
                },
                DeckEntry {
                    id: "CARD.BASH".to_string(),
                    upgrade_level: 1,
                    props: None,
                    enchantment: None,
                    enchant_amount: None,
                },
            ],
            relic_entry: RelicEntry::default(),
            belt: Belt {
                slots: vec![PotionSlot {
                    id: "POTION.WEAK_POTION".to_string(),
                    slot_index: Some(0),
                }],
                max_potion_slot_count: Some(2),
            },
            hp_entering: 37,
            max_hp_entering: 66,
            gold_entering: 100,
            ascension: Some(10),
            unlocked_card_pool_epochs: None,
            fully_unlocked_card_pool: Some(true),
            fully_unlocked_potion_pool: Some(true),
            counters: BTreeMap::new(),
            streams: BTreeMap::new(),
            non_combat_generation: None,
            map_point_type: Some("elite".to_string()),
            next_normal_encounter: None,
            murderous: false,
            blitz: false,
            dread: true,
            dominion: None,
        }
    }

    fn mk_outcome(ok: bool, won: bool, start_hp: f64, final_hp: f64) -> SampleOutcome {
        SampleOutcome {
            ok,
            won,
            win_prob: if won { 1.0 } else { 0.0 },
            start_hp,
            final_hp: if won { final_hp } else { 0.0 },
            hp_loss: start_hp - if won { final_hp } else { 0.0 },
            turns: 4.0,
            potions_used: 0,
            revives_used: 0,
            detail: None,
        }
    }

    #[test]
    fn parse_modes_and_variants_including_rest_site_counterfactuals() {
        assert_eq!(PilotMode::parse("turn0-value"), Ok(PilotMode::Turn0Value));
        assert_eq!(PilotMode::parse("fast-learned"), Ok(PilotMode::FastLearned));
        assert_eq!(
            PilotMode::parse("neural-greedy"),
            Ok(PilotMode::NeuralGreedy)
        );
        assert_eq!(PilotMode::parse("ismcts:40"), Ok(PilotMode::Ismcts(40)));
        assert!(PilotMode::parse("ismcts:0").is_err());

        let v = VariantSpec::parse("card:bludgeon+1").unwrap();
        assert_eq!(v.name, "+BLUDGEON+1");
        let rest = VariantSpec::parse("rest-instead-of:bash@56").unwrap();
        assert!(rest.edit.changes_start_hp());
        assert_eq!(
            rest.edit,
            VariantEdit::RestInsteadOfUpgrade {
                card_id: "CARD.BASH".to_string(),
                rested_hp: HpOverride::Fixed(56),
            }
        );
        let upg_rest = VariantSpec::parse("upgrade-instead-of-rest:strike_ironclad@37").unwrap();
        assert!(upg_rest.edit.changes_start_hp());
        assert!(VariantSpec::parse("rest-instead-of:bash").is_err());
    }

    #[test]
    fn apply_variant_handles_upgrades_rest_counterfactuals_and_potions() {
        let base = sample_entry();

        // Upgrading an already-upgraded card refuses cleanly instead of creating +2.
        let upg_bash = VariantSpec::parse("upgrade:BASH").unwrap();
        assert!(apply_variant(&base, &upg_bash, PotionHoldback::no_potions()).is_err());

        // Rest instead of upgrade downgrades BASH+1 -> BASH+0 and raises HP to 56.
        let rest = VariantSpec::parse("rest-instead-of:BASH@56").unwrap();
        let (rested, hb) = apply_variant(&base, &rest, PotionHoldback::unlimited()).unwrap();
        assert_eq!(rested.hp_entering, 56);
        assert_eq!(rested.deck_entering[1].upgrade_level, 0);
        assert_eq!(hb, PotionHoldback::unlimited());

        // Upgrade instead of rest upgrades STRIKE -> +1 and sets HP to 20.
        let upg_instead = VariantSpec::parse("upgrade-instead-of-rest:STRIKE_IRONCLAD@20").unwrap();
        let (unrested, _) =
            apply_variant(&base, &upg_instead, PotionHoldback::no_potions()).unwrap();
        assert_eq!(unrested.hp_entering, 20);
        assert_eq!(unrested.deck_entering[0].upgrade_level, 1);

        // Adding a potion puts it in slot 1 and holds pre-existing slot 0.
        let add_pot = VariantSpec::parse("potion:FIRE_POTION").unwrap();
        let (with_pot, hb) = apply_variant(&base, &add_pot, PotionHoldback::no_potions()).unwrap();
        assert_eq!(with_pot.belt.slots.len(), 2);
        assert_eq!(with_pot.belt.slots[1].slot_index, Some(1));
        assert_eq!(hb.max_drinks, Some(1));
        assert_eq!(hb.held_slots, 1u64 << 0);
    }

    #[test]
    fn coupled_insertion_and_deletion_reproduce_exact_target_after_opening_shuffle() {
        let base_deck: Vec<DeckEntry> = (0..10)
            .map(|i| DeckEntry {
                id: format!("CARD.C{i}"),
                upgrade_level: 0,
                props: None,
                enchantment: None,
                enchant_amount: None,
            })
            .collect();
        let shuf = Xoshiro256StarStar::from_seed(123456);

        let mut base_shuffled = base_deck.clone();
        let mut s_base = shuf;
        opening_shuffle(&mut s_base, &mut base_shuffled);

        let add_edit = VariantEdit::AddCard {
            id: "CARD.UPPERCUT".to_string(),
            upgrade: 1,
        };
        let mut seen_slots = BTreeSet::new();
        for sample in 0..11u32 {
            let pre = coupled_deck_for_sample(&base_deck, &add_edit, &shuf, 999, sample).unwrap();
            assert_eq!(pre.len(), 11);
            let mut after = pre.clone();
            let mut s_var = shuf;
            opening_shuffle(&mut s_var, &mut after);
            let pos = after
                .iter()
                .position(|c| c.id == "CARD.UPPERCUT" && c.upgrade_level == 1)
                .unwrap();
            seen_slots.insert(pos);
            let without_added: Vec<String> = after
                .iter()
                .filter(|c| c.id != "CARD.UPPERCUT")
                .map(|c| c.id.clone())
                .collect();
            let base_ids: Vec<String> = base_shuffled.iter().map(|c| c.id.clone()).collect();
            assert_eq!(without_added, base_ids);
        }
        assert_eq!(seen_slots.len(), 11);

        let rem_edit = VariantEdit::RemoveCard {
            id: "CARD.C4".to_string(),
        };
        let pre = coupled_deck_for_sample(&base_deck, &rem_edit, &shuf, 999, 0).unwrap();
        let mut after = pre.clone();
        let mut s_var = shuf;
        opening_shuffle(&mut s_var, &mut after);
        let after_ids: Vec<String> = after.iter().map(|c| c.id.clone()).collect();
        let expected: Vec<String> = base_shuffled
            .iter()
            .filter(|c| c.id != "CARD.C4")
            .map(|c| c.id.clone())
            .collect();
        assert_eq!(after_ids, expected);
    }

    #[test]
    fn wordle_tile_grading_covers_green_gray_yellow_and_red_including_rest_vs_upgrade() {
        // 1. Nailed card pick -> Green.
        let base: Vec<SampleOutcome> = (0..40)
            .map(|_| mk_outcome(true, true, 66.0, 30.0))
            .collect();
        let picked_good: Vec<SampleOutcome> = (0..40)
            .map(|i| mk_outcome(true, true, 66.0, 33.0 + (i % 2) as f64))
            .collect();
        let bad_alt: Vec<SampleOutcome> = (0..40)
            .map(|i| mk_outcome(true, true, 66.0, 27.0 + (i % 2) as f64))
            .collect();
        let edits = vec![
            VariantEdit::Baseline,
            VariantEdit::AddCard {
                id: "CARD.GOOD".to_string(),
                upgrade: 0,
            },
            VariantEdit::AddCard {
                id: "CARD.BAD".to_string(),
                upgrade: 0,
            },
        ];
        let g = grade_decision(
            &[vec![base.clone(), picked_good.clone(), bad_alt.clone()]],
            &edits,
            1,
        );
        assert_eq!(g.grade, TileGrade::Green);
        assert_eq!(g.best_idx, 1);

        // 2. Disciplined skip when offers hurt -> Green.
        let g_skip = grade_decision(&[vec![base.clone(), bad_alt.clone()]], &edits[..2], 0);
        assert_eq!(g_skip.grade, TileGrade::Green);

        // 3. Minor leak: picked a card ~2.5 HP worse than Skip -> Yellow.
        let minor_bad: Vec<SampleOutcome> = (0..40)
            .map(|i| mk_outcome(true, true, 66.0, 27.5 + (i % 2) as f64 * 0.5))
            .collect();
        let g_yellow = grade_decision(&[vec![base.clone(), minor_bad]], &edits[..2], 1);
        assert_eq!(g_yellow.grade, TileGrade::Yellow);
        assert_eq!(g_yellow.best_idx, 0);

        // 4. All options identical -> Gray.
        let g_gray = grade_decision(&[vec![base.clone(), base.clone()]], &edits[..2], 0);
        assert_eq!(g_gray.grade, TileGrade::Gray);

        // 5. Rest vs Upgrade (differing start_hp: 37 vs 56): survival jumps 15% -> 60% -> Red!
        // Notice hp_loss alone would be misleading here because dying at 56 HP has hp_loss=56 > 37,
        // while final_hp + win_prob cleanly identify the massive +45% survival gain.
        let actual_37: Vec<SampleOutcome> = (0..40)
            .map(|i| {
                let won = i < 6; // 15%
                mk_outcome(true, won, 37.0, if won { 8.0 } else { 0.0 })
            })
            .collect();
        let rested_56: Vec<SampleOutcome> = (0..40)
            .map(|i| {
                let won = i < 24; // 60%
                mk_outcome(true, won, 56.0, if won { 14.0 } else { 0.0 })
            })
            .collect();
        let rest_edits = vec![
            VariantEdit::Baseline,
            VariantEdit::RestInsteadOfUpgrade {
                card_id: "CARD.CALL_OF_THE_VOID".to_string(),
                rested_hp: HpOverride::Fixed(56),
            },
        ];
        let g_red = grade_decision(&[vec![actual_37, rested_56]], &rest_edits, 0);
        assert_eq!(g_red.grade, TileGrade::Red);
        assert_eq!(g_red.best_idx, 1);
        assert!((g_red.regret_win_pct - 45.0).abs() < 1e-6);
    }

    #[test]
    fn dominion_parsing_next_act_extraction_and_summary_strip() {
        assert_eq!(DominionMode::parse("act").unwrap(), DominionMode::Act);
        assert_eq!(DominionMode::parse("none").unwrap(), DominionMode::None);
        assert_eq!(DominionMode::parse("all").unwrap(), DominionMode::All);
        assert_eq!(
            DominionMode::parse("queen").unwrap(),
            DominionMode::Fixed(Dominion::Queen)
        );
        assert_eq!(
            DominionMode::parse("KNOWLEDGE_DEMON,KAISER_CRAB,INSATIABLE").unwrap(),
            DominionMode::Pool(vec![
                Dominion::KnowledgeDemon,
                Dominion::KaiserCrab,
                Dominion::Insatiable,
            ])
        );
        assert_eq!(
            DominionMode::parse("pool:vantom,ceremonial_beast,kin").unwrap(),
            DominionMode::Pool(vec![
                Dominion::Vantom,
                Dominion::CeremonialBeast,
                Dominion::Kin,
            ])
        );
        assert_eq!(
            DominionMode::parse("pool:queen").unwrap(),
            DominionMode::Fixed(Dominion::Queen)
        );
        assert!(DominionMode::parse("pool:").is_err());
        assert!(DominionMode::parse("not_a_dominion").is_err());

        let fake_save = json!({
            "current_act_index": 0,
            "acts": [
                {
                    "rooms": {
                        "boss_id": "VANTOM_BOSS",
                        "elite_encounter_ids": ["BYRDONIS_ELITE"]
                    }
                },
                {
                    "rooms": {
                        "boss_id": "THE_INSATIABLE_BOSS",
                        "elite_encounter_ids": ["INFESTED_PRISMS_ELITE", "DECIMILLIPEDE_ELITE"]
                    }
                }
            ]
        })
        .to_string();
        let next = extract_gauntlet_from_save(&fake_save, false, true).unwrap();
        assert_eq!(next.len(), 2);
        assert_eq!(next[0].act_dominion, Some(Dominion::Insatiable));

        let run = RunMeta {
            seed: "MLC4RUH2LK4P".to_string(),
            character: "CHARACTER.NECROBINDER".to_string(),
            ascension: 10,
            dread: true,
            win: false,
            killed_by_encounter: Some("ENCOUNTER.DECIMILLIPEDE_ELITE".to_string()),
            floors_reached: 27,
        };
        let mk_dec =
            |floor: u32, grade: TileGrade, rwin: f64, rhp: f64, hl: &str| DecisionForecast {
                id: format!("f{floor}"),
                floor,
                act_index: 1,
                kind: "card_offer".to_string(),
                title: format!("F{floor}"),
                grade,
                headline: hl.to_string(),
                chosen_option: "A".to_string(),
                best_option: "B".to_string(),
                pilot_mode: "ismcts:40".to_string(),
                samples: 80,
                elapsed_secs: 1.0,
                dominion: "KNOWLEDGE_DEMON".to_string(),
                hp_evaluated: 66,
                max_hp: 66,
                holdback: "no-potions".to_string(),
                regret_win_pct: rwin,
                regret_hp: rhp,
                baseline_encounters: Vec::new(),
                options: Vec::new(),
            };
        let summary = build_run_summary(
            &run,
            &[
                mk_dec(17, TileGrade::Green, 0.0, 0.0, "Nailed Call of the Void"),
                mk_dec(20, TileGrade::Yellow, 4.6, 2.15, "Skip beat Negative Pulse"),
                mk_dec(
                    25,
                    TileGrade::Red,
                    44.2,
                    5.0,
                    "Rest beat Upgrade (+44.2% win)",
                ),
            ],
        );
        assert_eq!(
            summary.strip,
            vec![TileGrade::Green, TileGrade::Yellow, TileGrade::Red]
        );
        assert_eq!(summary.biggest_swing_floor, Some(25));
        assert!(summary.discord_summary.contains("🟩🟨🟥"));
        assert!(summary.discord_summary.contains("F25"));

        let mut refused_dec = mk_dec(12, TileGrade::Gray, 0.0, 0.0, "Sim refused all samples");
        refused_dec.baseline_encounters = vec![EncounterBaselineForecast {
            encounter: "ENCOUNTER.WATERFALL_GIANT_BOSS".to_string(),
            n_ok: 0,
            n_refused: 60,
            win_rate: 0.0,
            mean_hp_loss: 0.0,
            se_hp_loss: 0.0,
            mean_final_hp: 0.0,
            p50_hp_loss: 0.0,
            p75_hp_loss: 0.0,
            p90_hp_loss: 0.0,
            mean_turns: 0.0,
            first_refusal: Some("entry not admitted: entry needs RELIC.BIG_HAT".to_string()),
        }];
        let refused_summary = build_run_summary(&run, &[refused_dec]);
        assert_eq!(
            refused_summary.headline,
            "Sim refused all evaluated decisions"
        );

        let enc_with_ref = encounter_baselines(
            &[EncounterSpec {
                id: "ENCOUNTER.WATERFALL_GIANT_BOSS".to_string(),
                node_type: "boss".to_string(),
                act_dominion: None,
            }],
            &[vec![vec![SampleOutcome::refused(
                "entry not admitted: entry needs RELIC.BIG_HAT".to_string(),
                0.0,
                0,
            )]]],
        );
        assert_eq!(
            enc_with_ref[0].first_refusal.as_deref(),
            Some("entry not admitted: entry needs RELIC.BIG_HAT")
        );

        // Shop potion, Wuppy rez, and boss-only win%-focused grading.
        assert_eq!(
            VariantSpec::parse("shop-potion:ENERGY_POTION")
                .unwrap()
                .edit,
            VariantEdit::AddPotionAllowBelt {
                id: "POTION.ENERGY_POTION".to_string()
            }
        );
        assert_eq!(
            VariantSpec::parse("rez-wuppy-instead-of:CALL_OF_THE_VOID@30")
                .unwrap()
                .edit,
            VariantEdit::RezWuppyInsteadOfUpgrade {
                card_id: "CARD.CALL_OF_THE_VOID".to_string(),
                wuppy_hp: 30,
            }
        );
        assert_eq!(
            dominion_boss_encounter(Dominion::Aeonglass),
            "ENCOUNTER.AEONGLASS_BOSS"
        );
        // Boss-only grading treats small HP savings at 100% win rate as noise (80% post-boss heal).
        let mk_boss = |loss: f64| SampleOutcome {
            ok: true,
            won: true,
            win_prob: 1.0,
            start_hp: 66.0,
            final_hp: 66.0 - loss,
            hp_loss: loss,
            turns: 6.0,
            potions_used: 0,
            revives_used: 0,
            detail: None,
        };
        let boss_base: Vec<SampleOutcome> = (0..40).map(|_| mk_boss(20.0)).collect();
        let boss_save3: Vec<SampleOutcome> = (0..40).map(|_| mk_boss(17.0)).collect();
        let boss_edits = vec![
            VariantEdit::Baseline,
            VariantEdit::AddCard {
                id: "CARD.DEFEND_IRONCLAD".to_string(),
                upgrade: 0,
            },
        ];
        let g_elite = grade_decision_for_mode(
            &[vec![boss_base.clone(), boss_save3.clone()]],
            &boss_edits,
            0,
            false,
        );
        assert_eq!(g_elite.grade, TileGrade::Yellow);
        let g_boss = grade_decision_for_mode(&[vec![boss_base, boss_save3]], &boss_edits, 0, true);
        assert_eq!(g_boss.grade, TileGrade::Gray);
    }

    #[test]
    fn decision_headlines_use_positive_hp_saved_and_flag_inconclusive_zero_win_runs() {
        let dummy_plan = DecisionPlan {
            id: "f17-boss-rare".to_string(),
            floor: 17,
            act_index: 0,
            kind: "boss_card_offer".to_string(),
            title: "F17 Act 1 Boss Rare".to_string(),
            save_path: String::new(),
            encounters: Vec::new(),
            dominion: "none".to_string(),
            hp: "full".to_string(),
            holdback: "no-potions".to_string(),
            mode: None,
            samples: 120,
            target_se: None,
            min_samples: 80,
            batch_size: 30,
            options: Vec::new(),
        };
        let mk_opt = |label: &str, chosen: bool, base: bool, win: f64, dwin: f64, dhploss: f64| {
            OptionForecast {
                label: label.to_string(),
                variant: if base {
                    "baseline".to_string()
                } else {
                    format!("card:{}", label.to_ascii_uppercase())
                },
                chosen,
                is_baseline: base,
                win_rate: Some(win),
                mean_hp_loss: Some(71.1 + dhploss),
                mean_final_hp: Some(8.9 - dhploss),
                delta_win_pct: dwin,
                se_delta_win_pct: 3.0,
                delta_hp_loss: dhploss,
                se_delta_hp: 0.76,
                delta_final_hp: -dhploss,
                se_delta_final_hp: 0.76,
                delta_p90_hp: 0.0,
                z: Some(-8.0),
                call: if base { "base" } else { "sig+" }.to_string(),
                encounters: Vec::new(),
            }
        };
        let enc_ok = EncounterBaselineForecast {
            encounter: "ENCOUNTER.INFESTED_PRISMS_ELITE".to_string(),
            n_ok: 120,
            n_refused: 0,
            win_rate: 50.0,
            mean_hp_loss: 71.1,
            se_hp_loss: 1.0,
            mean_final_hp: 8.9,
            p50_hp_loss: 80.0,
            p75_hp_loss: 80.0,
            p90_hp_loss: 80.0,
            mean_turns: 7.0,
            first_refusal: None,
        };
        let green_grade = DecisionGradeResult {
            grade: TileGrade::Green,
            best_idx: 1,
            regret_win_pct: 0.0,
            regret_hp: 0.0,
        };
        let opts_green = vec![
            mk_opt("Skip", false, true, 50.3, 0.0, 0.0),
            mk_opt("Juggernaut", true, false, 68.6, 18.3, -6.76),
        ];
        let hl_green = format_decision_headline(
            &dummy_plan,
            &green_grade,
            &opts_green,
            std::slice::from_ref(&enc_ok),
            false,
            false,
        );
        assert_eq!(
            hl_green,
            "Juggernaut led in sim (+18.3% win, +6.76±0.76 HP)"
        );

        let gray_grade = DecisionGradeResult {
            grade: TileGrade::Gray,
            best_idx: 0,
            regret_win_pct: 0.0,
            regret_hp: 0.0,
        };
        let opts_zero = vec![
            mk_opt("Skip", true, true, 0.0, 0.0, 0.0),
            mk_opt("Flame Barrier", false, false, 0.0, 0.0, 0.0),
        ];
        let hl_zero =
            format_decision_headline(&dummy_plan, &gray_grade, &opts_zero, &[enc_ok], true, false);
        assert!(hl_zero.contains("lost 100%"));

        let enc_refused = EncounterBaselineForecast {
            encounter: "ENCOUNTER.LAGAVULIN_MATRIARCH_BOSS".to_string(),
            n_ok: 0,
            n_refused: 60,
            win_rate: 0.0,
            mean_hp_loss: 0.0,
            se_hp_loss: 0.0,
            mean_final_hp: 0.0,
            p50_hp_loss: 0.0,
            p75_hp_loss: 0.0,
            p90_hp_loss: 0.0,
            mean_turns: 0.0,
            first_refusal: Some("RELIC.WUPPY requires an exact non-negative persistent entering counter, got absent".to_string()),
        };
        let hl_ref = format_decision_headline(
            &dummy_plan,
            &gray_grade,
            &opts_zero,
            &[enc_refused],
            true,
            false,
        );
        assert!(hl_ref.contains("refused"));
    }

    #[test]
    fn turn0_value_mode_uses_etw2_predraw_and_histogram_head() {
        let et_w = Arc::new(EntityTransformerWeights::deterministic_test_weights(
            64, 1, 4, 128,
        ));
        assert_eq!(et_w.hist_bins, crate::entity_policy::DEFAULT_HIST_BINS);
        let dummy_json =
            serde_json::to_string(&crate::ismcts_policy::NeuralWeights::dummy_for_test()).unwrap();
        let bundle = PolicyBundle::load(&dummy_json)
            .unwrap()
            .with_entity_weights(Arc::clone(&et_w));
        assert!(bundle.entity_weights.is_some());
        assert_eq!(PilotMode::parse("turn0-value"), Ok(PilotMode::Turn0Value));
    }

    #[test]
    fn paired_delta_uses_paired_prefix_and_arm_is_settled_handles_early_stopping() {
        // Unequal arm lengths (baseline ran 60 samples, arm stopped early at 30):
        // paired_delta must compute p90 over the matching 30-sample prefix, not
        // against later baseline tail samples.
        let mut base: Vec<SampleOutcome> = (0..30)
            .map(|_| mk_outcome(true, true, 60.0, 40.0)) // hp_loss = 20
            .collect();
        base.extend((0..30).map(|_| mk_outcome(true, true, 60.0, 10.0))); // hp_loss = 50 in tail
        let var: Vec<SampleOutcome> = (0..30)
            .map(|_| mk_outcome(true, true, 60.0, 40.0)) // hp_loss = 20
            .collect();
        let pd = paired_delta(&base, &var);
        assert_eq!(pd.n_pairs, 30);
        assert!((pd.delta_hp_loss - 0.0).abs() < 1e-9);
        assert!(
            (pd.delta_p90_hp - 0.0).abs() < 1e-9,
            "delta_p90_hp should compare matched prefix, got {}",
            pd.delta_p90_hp
        );

        // Per-arm settling:
        // - arm 1: tight SE (<= 1.0) -> settles
        // - arm 2: clearly worse than both baseline & chosen (z >= 3.0, se <= 1.5) -> settles
        // - arm 3: noisy promising arm (se > 1.0, sig+) -> stays active for full precision
        let edits = vec![
            VariantEdit::Baseline,
            VariantEdit::AddCard {
                id: "CARD.TIGHT".to_string(),
                upgrade: 0,
            },
            VariantEdit::AddCard {
                id: "CARD.BAD".to_string(),
                upgrade: 0,
            },
            VariantEdit::AddCard {
                id: "CARD.NOISY_GOOD".to_string(),
                upgrade: 0,
            },
        ];
        let base_40: Vec<SampleOutcome> = (0..40)
            .map(|_| mk_outcome(true, true, 60.0, 30.0))
            .collect();
        let tight_40: Vec<SampleOutcome> = (0..40)
            .map(|i| mk_outcome(true, true, 60.0, 31.0 + (i % 2) as f64 * 0.5))
            .collect();
        // Alternating +0 / -14 around -7 HP worse -> mean +7 hp_loss, sd ~7.09, se ~1.12 (>1.0, <=1.5), z ~6.2 >= 3.0
        let bad_40: Vec<SampleOutcome> = (0..40)
            .map(|i| mk_outcome(true, true, 60.0, if i % 2 == 0 { 30.0 } else { 16.0 }))
            .collect();
        // Alternating +0 / +14 around +7 HP better -> sig+ with se ~1.12 (> 1.0) -> must NOT settle early
        let noisy_good_40: Vec<SampleOutcome> = (0..40)
            .map(|i| mk_outcome(true, true, 60.0, if i % 2 == 0 { 30.0 } else { 44.0 }))
            .collect();
        let outcomes = vec![vec![base_40, tight_40, bad_40, noisy_good_40]];

        let (s1, _) = arm_is_settled(&outcomes, &edits, 1, Some(0), 1.0, false);
        assert!(s1, "tight SE arm should settle");
        let (s2, se2) = arm_is_settled(&outcomes, &edits, 2, Some(0), 1.0, false);
        assert!(
            se2 > 1.0 && se2 <= 1.5 && s2,
            "clearly worse arm (se={se2:.2}) should settle early"
        );
        let (s3, se3) = arm_is_settled(&outcomes, &edits, 3, Some(0), 1.0, false);
        assert!(
            se3 > 1.0 && !s3,
            "promising arm with se={se3:.2} > target_se must stay active"
        );
    }
}

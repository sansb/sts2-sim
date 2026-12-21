//! Bounded search runner; achieved results only, never optimality claims.
//! Usage: search_experiment ENTRY.json uct|random SEED SECONDS [C] [END_WEIGHT] [PLAYOUTS] [HORIZON]
//!        [--max-potions K] [--hold-slot SLOT]...
//! Search-policy randomness is independent of every game RNG stream.
//!
//! A potion holdback restricts the player's own choices, never the game's:
//! `--max-potions K` stops offering `UsePotion` once the line has drunk K
//! potions (a potion gained mid-fight counts when drunk), and each
//! `--hold-slot SLOT` never offers the entry belt's potion in that slot. A
//! held slot stays occupied, so no gained potion can land in it. The tree is
//! keyed by path, so a count over the line is exact at every node.
//!
//! An engine refusal ends only the playout that reached it (D6, as in
//! `bench.rs`): the refused action never enters the tree, the playout backs up
//! the worst reward, and the first refusal is reported. A state whose
//! legal-action enumeration refuses (#2985) is pruned the same way. A retained line is
//! replayed from the entry below, so an achieved result never crosses one.
//!
//! The search itself is [`search_document`], a library call over a canonical
//! document, so the browser engine runs the same UCT the review worker does
//! (#3419). [`run`] is the command line around it.
#[cfg(target_arch = "wasm32")]
use crate::wasm_clock::Instant;
use crate::{
    boundary::HotBoundary,
    canonical::CanonicalStateV2,
    catalog::Catalog,
    engine::{self, Action, BattlewornObjective, LegalActionBuffer},
    exact_solve_v1::ExactSolveActionV1,
    hot::HotState,
    ids::{CardId, MonsterKind, PotionId, PowerId},
    solo_v1::admit_exact_solve,
};
use serde_json::{Value, json};
use std::fs;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        (((z ^ (z >> 31)) >> 11) as f64) / ((1u64 << 53) as f64)
    }
    fn index(&mut self, n: usize) -> usize {
        (self.unit() * n as f64) as usize
    }
}

#[derive(Default)]
struct Node {
    visits: u64,
    value: f64,
    children: Vec<(Action, usize)>,
    untried: Option<Vec<Action>>,
    /// At least one of this node's actions was refused and pruned.
    refused: bool,
    /// The node's state, cached while [`STATE_CACHE_NODES`] has room, so a
    /// descent reads it instead of re-applying the path from the root.
    state: Option<HotState>,
}

/// How many tree nodes may cache their state. Descent through a cached node
/// costs a reference-count increment instead of a transition; past the budget
/// the descent re-applies, as it always did. Cached states share every
/// unchanged copy-on-write component with their parent, so the budget bounds
/// memory to about 80 MB at most (79 MB measured with 20,000 nodes cached on
/// f960d49055bd158f), which a browser tab can afford.
const STATE_CACHE_NODES: usize = 20_000;

pub(crate) fn won(s: &HotState) -> bool {
    s.history.over && s.hp > 0 && s.monsters.iter().all(|m| m.hp <= 0)
}
pub(crate) fn enemy_hp(s: &HotState) -> i32 {
    s.monsters.iter().map(|m| m.hp.max(0)).sum()
}

/// Expected midpoint HP for `kind` at `s`'s ascension and run mode.
#[inline]
fn band_midpoint_hp(s: &HotState, kind: MonsterKind) -> i32 {
    crate::encounters::hp_band_in(kind, s.fanouts.combat_ascension(), s.fanouts.dread())
        .map_or(0, |(low, high)| low + (high - low) / 2)
}

/// Additional enemy HP that must still be defeated after current living bodies
/// die, across all finite-lifecycle `ShouldStopCombatFromEnding` continuation
/// powers in `v0.114.0` (#4623):
///
/// * `PhrogParasite` with `InfestedPower` pending (no `Wriggler` spawned yet;
///   `InfestedPower/<AfterDeath>d__4::MoveNext` `0x33d3ec` spawns 4 Wrigglers
///   from `encounters::hp_band_in(Wriggler, ..)`).
/// * `GremlinMerc` with `SurprisePower` pending (no `FatGremlin` or
///   `SneakyGremlin` spawned yet; `SurprisePower/<AfterDeath>d__4::MoveNext`
///   `0x347044` spawns 1 `FatGremlin` + 1 `SneakyGremlin`).
/// * `Axebot` with `PowerId::Stock > 0` (`StockPower/<AfterDeath>d__4::MoveNext`
///   `0x346280` respawns `stock` replacement bodies in place, each with
///   `+AXEBOT_RESPAWN_HP_BONUS * respawn_count` over base HP).
/// * `TestSubject` with `PowerId::Adaptable > 0` and `test_subject_respawns() < 2`
///   (remaining forms `respawns + 1..=2` at exact `test_subject_form_hp`; counted
///   even while `m.hp <= 0` during the 1-turn revive window so remaining HP
///   never dips to 0 before jumping to the next form).
///
/// Strictly player-visible (reads only roster kinds, `PowerId` stacks, and
/// public ascension/mode constants — never hidden RNG or draw order). Returns
/// `0` on every fight without a pending death-spawn / multi-phase replacement.
pub fn pending_lifecycle_enemy_hp(s: &HotState) -> i32 {
    let mut pending = 0i32;
    let mut has_wriggler = false;
    let mut has_gremlin_spawn = false;
    let mut has_phrog = false;
    let mut has_gremlin_merc = false;
    for m in s.monsters.iter() {
        match m.kind {
            MonsterKind::Wriggler => has_wriggler = true,
            MonsterKind::FatGremlin | MonsterKind::SneakyGremlin => has_gremlin_spawn = true,
            MonsterKind::PhrogParasite => has_phrog = true,
            MonsterKind::GremlinMerc => has_gremlin_merc = true,
            MonsterKind::Axebot => {
                let stock = m
                    .powers
                    .value(PowerId::Stock)
                    .clamp(0, crate::engine::monsters::AXEBOT_STOCK);
                if stock > 0 {
                    let base = band_midpoint_hp(s, MonsterKind::Axebot);
                    for step in 1..=stock {
                        let respawn_count = crate::engine::monsters::AXEBOT_STOCK - stock + step;
                        let body_hp = base.saturating_add(
                            crate::engine::monsters::AXEBOT_RESPAWN_HP_BONUS
                                .saturating_mul(respawn_count),
                        );
                        pending = pending.saturating_add(body_hp);
                    }
                }
            }
            MonsterKind::TestSubject if m.powers.value(PowerId::Adaptable) > 0 => {
                let cur_form = usize::from(m.test_subject_respawns());
                for form in (cur_form + 1)..=2 {
                    if let Some(form_hp) = crate::engine::monsters::test_subject_form_hp(s, form) {
                        pending = pending.saturating_add(form_hp);
                    }
                }
            }
            _ => {}
        }
    }
    if has_phrog && !has_wriggler {
        pending =
            pending.saturating_add(band_midpoint_hp(s, MonsterKind::Wriggler).saturating_mul(4));
    }
    if has_gremlin_merc && !has_gremlin_spawn {
        pending = pending.saturating_add(band_midpoint_hp(s, MonsterKind::FatGremlin));
        pending = pending.saturating_add(band_midpoint_hp(s, MonsterKind::SneakyGremlin));
    }
    pending
}

/// Total finite-lifecycle enemy HP remaining: living monster HP plus
/// [`pending_lifecycle_enemy_hp`] (#4623). Bit-identical to [`enemy_hp`] on
/// every fight without a pending death-spawn or multi-phase replacement.
#[inline]
pub fn lifecycle_enemy_hp(s: &HotState) -> i32 {
    enemy_hp(s).saturating_add(pending_lifecycle_enemy_hp(s))
}

/// Whether killing every currently living monster would still NOT end combat
/// because a `ShouldStopCombatFromEnding` continuation is pending (Phrog
/// Parasite `Infested`, Gremlin Merc `Surprise`, Axebot `Stock`, Test Subject
/// `Adaptable`, or Waterfall Giant `SteamPressure`) (#4623).
pub(crate) fn has_pending_death_continuation(s: &HotState) -> bool {
    if pending_lifecycle_enemy_hp(s) > 0 {
        return true;
    }
    s.monsters.iter().any(|m| {
        m.kind == MonsterKind::WaterfallGiant && m.powers.value(PowerId::SteamPressure) > 0
    })
}
/// The most actions one line may take: 256 for every 20 turns of horizon, so
/// the default 20-turn horizon keeps its 256 and a 100-turn one gets 1,280.
/// A flat 256 cut long fights short of their horizon: a deck playing 5 cards
/// a turn reached it by turn 50 whatever the turn limit (#4023).
pub(crate) fn max_actions(horizon: i16) -> usize {
    256 * usize::from(horizon.max(1).unsigned_abs()).div_ceil(20)
}
pub(crate) fn stopped(s: &HotState, depth: usize, horizon: i16) -> bool {
    s.history.over || s.hp <= 0 || s.turn > horizon || depth >= max_actions(horizon)
}
/// Count how many Fairy in a Bottle potions currently occupy the player's belt.
pub(crate) fn fairy_count(s: &HotState) -> u32 {
    s.fanouts
        .potion_slots()
        .iter()
        .filter(|slot| matches!(slot, Some(PotionId::FairyInABottle)))
        .count() as u32
}

/// One-time player revive resources consumed between a search root and `s`
/// (#4411):
///
/// * Lizard Tail (`LizardTail::ShouldDieLate` RVA `0x9650c`, walked by
///   `Hook::ShouldDie` RVA `0x1063f8` IL_0048-IL_0060): flipped from unused to
///   used.
/// * Fairy in a Bottle (`FairyInABottle::ShouldDie` RVA `0xac413`): fewer
///   fairies remaining on the belt than at the root.
pub(crate) fn revives_consumed(
    s: &HotState,
    root_lizard_tail_used: bool,
    root_fairies: u32,
) -> u32 {
    let lizard_tail = u32::from(s.fanouts.lizard_tail_used() && !root_lizard_tail_used);
    let fairies = root_fairies.saturating_sub(fairy_count(s));
    lizard_tail + fairies
}

/// Bitmask of root belt slots (0..64) that currently hold a potion.
pub(crate) fn occupied_potion_slots(s: &HotState) -> u64 {
    let mut mask = 0u64;
    for (i, slot) in s.fanouts.potion_slots().iter().enumerate().take(64) {
        if slot.is_some() {
            mask |= 1u64 << i;
        }
    }
    mask
}

/// Validate per-slot potion HP costs (#4412): every value must be finite and
/// non-negative, and every strictly positive cost must name an occupied belt
/// slot below 64 on `root`. Zero entries on empty slots are admitted so
/// callers may pass dense arrays aligned with `potion_slots`.
pub(crate) fn validate_potion_hp_costs(costs: &[f32], root: &HotState) -> Result<(), u8> {
    let slots = root.fanouts.potion_slots();
    for (idx, &cost) in costs.iter().enumerate() {
        if !cost.is_finite() || cost < 0.0 {
            return Err(idx.min(u8::MAX as usize) as u8);
        }
        if cost > 0.0 && (idx >= 64 || slots.get(idx).copied().flatten().is_none()) {
            return Err(idx.min(u8::MAX as usize) as u8);
        }
    }
    Ok(())
}

/// Total HP cost of root belt slots marked in `drunk_root_slots`.
pub(crate) fn potion_cost_for_mask(costs: &[f32], drunk_root_slots: u64) -> f64 {
    if costs.is_empty() || drunk_root_slots == 0 {
        return 0.0;
    }
    let mut total = 0.0f64;
    for (idx, &cost) in costs.iter().enumerate().take(64) {
        if cost > 0.0 && (drunk_root_slots & (1u64 << idx)) != 0 {
            total += f64::from(cost);
        }
    }
    total
}

/// Total HP cost of root belt slots consumed along `line` (#4412). Drinking a
/// root slot sets its bit once, so a mid-fight potion generated into that slot
/// later is never double-charged.
pub(crate) fn potion_cost_for_line(costs: &[f32], line: &[Action], root_occupied: u64) -> f64 {
    if costs.is_empty() || root_occupied == 0 {
        return 0.0;
    }
    let mut drunk_root_slots = 0u64;
    for action in line {
        if let Action::UsePotion { slot, .. } = *action
            && slot < 64
        {
            let bit = 1u64 << slot;
            if root_occupied & bit != 0 {
                drunk_root_slots |= bit;
            }
        }
    }
    potion_cost_for_mask(costs, drunk_root_slots)
}

/// Map a won state's net HP (`hp - potion_hp_cost`) and consumed one-time
/// revives onto the `[-1, 1]` reward scale used by ISMCTS / UCT (#4411, #4412):
///
/// * Clean win (`revives == 0`, `effective_hp >= 0`): `0.5 + 0.5 * (effective_hp / max_hp)`
///   in `(0.5, 1.0]`, bit-identical to [`reward`] when no potion cost applies.
/// * Clean win with `effective_hp < 0` (e.g. spent a high-cost potion to
///   survive): continues linearly with slope `0.5 / max_hp` down to `0.05`,
///   then smoothly compresses into `(0.0, 0.05]` so every clean win stays
///   strictly above every revive-burning win and every loss while preserving
///   exact linear expected-HP tradeoffs for normal potion costs.
/// * Revive-burning win (`revives >= 1`): placed in `(-0.45, -0.05]`,
///   geometrically partitioned by `revives` (`1` in `[-0.25, -0.05]`, `2` in
///   `[-0.35, -0.25]`, etc.) so every clean win strictly outranks any
///   revive-burning win, fewer revives strictly outrank more, and every
///   revive-burning win strictly outranks every loss (`[-1.0, -0.5]`).
pub(crate) fn win_reward_from_hp(effective_hp: f64, max_hp: i32, revives: u32) -> f64 {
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

/// Battleworn Dummy timeout reward with optional potion cost and revive
/// penalty: stays in `[0, 0.25]` when clean (`revives == 0`), or drops into
/// `[-0.475, -0.45]` (below revive wins, still above losses) when a revive was
/// consumed.
pub(crate) fn battleworn_reward_from_hp(effective_hp: f64, max_hp: i32, revives: u32) -> f64 {
    let frac = (effective_hp / f64::from(max_hp.max(1))).clamp(0.0, 1.0);
    if revives == 0 {
        0.25 * frac
    } else {
        -0.475 + 0.025 * frac
    }
}

/// Playout reward. A win is in `(0.5, 1]` by HP fraction and every other
/// leaf in `[-1, -0.5]`. A Battleworn Dummy timeout (#3369) is a win that
/// forfeits the event's reward, so it takes the band between them,
/// `(0, 0.25]` by HP fraction: below any kill at any HP, above any loss.
pub(crate) fn reward(s: &HotState, initial_enemy_hp: i32, battleworn: BattlewornObjective) -> f64 {
    let hp_fraction = (f64::from(s.hp) / f64::from(s.max_hp.max(1))).clamp(0., 1.);
    if battleworn.timed_out(s) {
        0.25 * hp_fraction
    } else if won(s) {
        0.5 + 0.5 * hp_fraction
    } else {
        -0.5 - 0.5
            * (f64::from(lifecycle_enemy_hp(s)) / f64::from(initial_enemy_hp.max(1))).clamp(0., 1.)
    }
}
/// [`reward`] under a run objective: a win's HP fraction is its
/// [`Scorer::value`] over the baseline's max HP, not the state's own, so
/// losing max HP is never a bonus. The fraction may reach 1.5, so a line that
/// ends at full HP and also gains is still told apart; below zero it clamps,
/// keeping every win above every Battleworn timeout and every loss.
fn objective_reward(
    s: &HotState,
    initial_enemy_hp: i32,
    battleworn: BattlewornObjective,
    scorer: &Scorer,
    catalog: &Catalog,
    potion_cost: f64,
) -> f64 {
    let fraction = || {
        ((scorer.value(s, catalog) - potion_cost) / scorer.baseline.max_hp.max(1) as f64)
            .clamp(0., 1.5)
    };
    if battleworn.timed_out(s) {
        0.25 * fraction()
    } else if won(s) {
        0.5 + 0.5 * fraction()
    } else {
        reward(s, initial_enemy_hp, battleworn)
    }
}

/// A leaf's place in [`ranking`]'s order.
type Rank = (bool, bool, i64, i32, i16);

/// Retained-line order: wins first, then (#3369) a kill over a Battleworn
/// timeout at any HP, then HP and fewer turns; other leaves by enemy HP
/// removed. The reward flag is true for every win outside a Battleworn fight,
/// so those order exactly as before. The HP term is in thousandths of an HP:
/// with no objective or potion costs it is exactly `1000 * hp`, the order it
/// always was; with an objective and/or per-slot potion HP costs (#4412) it is
/// the net value. A loss ends the run, so a losing leaf orders by enemy HP and
/// HP alone either way.
#[cfg(test)]
fn ranking(
    s: &HotState,
    battleworn: BattlewornObjective,
    scorer: Option<(&Scorer, &Catalog)>,
) -> Rank {
    ranking_with_potion_cost(s, battleworn, scorer, 0.0)
}

fn ranking_with_potion_cost(
    s: &HotState,
    battleworn: BattlewornObjective,
    scorer: Option<(&Scorer, &Catalog)>,
    potion_cost: f64,
) -> Rank {
    if won(s) {
        let score = match scorer {
            None if potion_cost == 0.0 => 1000 * i64::from(s.hp),
            None => (1000. * (f64::from(s.hp) - potion_cost)).round() as i64,
            Some((scorer, catalog)) => {
                (1000. * (scorer.value(s, catalog) - potion_cost)).round() as i64
            }
        };
        (true, !battleworn.timed_out(s), score, 0, -s.turn)
    } else {
        (
            false,
            false,
            -i64::from(lifecycle_enemy_hp(s)),
            s.hp,
            -s.turn,
        )
    }
}

/// What a fight changes beyond itself, in HP-equivalents (#4077, CuckChair).
///
/// With no objective the search maximizes end-of-fight current HP, so
/// anything that outlasts the fight is free: Brightest Flame's max-HP loss
/// costs nothing below max HP, and Feed's max-HP gain, Hand of Greed's gold
/// and Genetic Algorithm's growing Block are worth nothing. An objective
/// prices each permanent quantity by a weight per unit, and a won line is
/// worth its end HP plus each weighted change against [`Permanents`] taken at
/// the baseline (the search's entry unless the request names one).
///
/// The quantities, and the v0.111.0 writers of each that a fight reaches
/// (DLL sha256 `9cb4f1ad8c9f284aa8fec3122ffd6d780bbf543d875c817abdd12ff63fbf12b4`):
///
/// * `max_hp`, the player's [`HotState::max_hp`]. Feed's kill reward
///   (`Feed/<OnPlay>d__9::MoveNext` RVA `0x39d834`, awaiting
///   `CreatureCmd/<GainMaxHp>d__22::MoveNext` RVA `0x3eb2f0`;
///   [`crate::steps::shared`]'s `fatal_attack_reward_exact`), Brightest
///   Flame's loss (`BrightestFlame/<OnPlay>d__5::MoveNext` RVA `0x38f4b8`,
///   `CreatureCmd::LoseMaxHp(..., isFromCard=true)`; `brightest_flame_exact`),
///   Fruit Juice (`FruitJuice/<OnUse>d__10::MoveNext` RVA `0x34e130`) and
///   Paper Cuts. The engine's own field already carries each, so the
///   objective reads the field, not a list of cards.
/// * `gold`, [`HotState::gold`]: Hand of Greed's kill reward
///   (`HandOfGreed/<OnPlay>d__10::MoveNext` RVA `0x3a35f4`, awaiting
///   `PlayerCmd/<GainGold>d__9::MoveNext` RVA `0x3ee9f0`), and whatever else
///   a fight moves gold by (Seal of Gold, a curse, a thief).
/// * `quest.genetic_algorithm`, the summed Block growth of every Genetic
///   Algorithm linked to a run-deck card: `GeneticAlgorithm/<OnPlay>d__16`
///   RVA `0x3a1118` adds Increase (3, or 4 upgraded) to the combat object at
///   IL `0x00ab..0x00ad` and to its `DeckVersion` at `0x00b2..0x00c4`
///   (`genetic_algorithm_growth_exact`).
/// * `quest.the_scythe`, the summed damage growth of every The Scythe linked
///   to a run-deck card: `TheScythe/<OnPlay>d__15::MoveNext` RVA `0x3c2ed0`
///   `BuffFromPlay`s the same Increase (5, or 7 upgraded) onto the live copy
///   (IL_00eb) and its `DeckVersion` (IL_00f0-IL_0102) (`the_scythe_exact`).
/// * `quest.goopy`, the summed Goopy `Amount` of every card linked to a
///   run-deck card (Pael's Claw enchants Defends with it). Each play of a
///   Goopy card grows its run-deck Block by one: `Goopy::AfterCardPlayed`
///   RVA `0xd6030` adds 1 to the played copy's `Amount` (IL_0020-IL_002b) and,
///   when `Card.DeckVersion != null`, to `DeckVersion.Enchantment.Amount`
///   (IL_0030-IL_0057), and `EnchantBlockAdditive` RVA `0xd6092` is `Amount -
///   1`. Only a copy `Player::PopulateCombatState` RVA `0x117a90` linked
///   (IL_0036) counts; `CardModel::AfterCloned` RVA `0x7d31c` nulls a clone's
///   link (IL_0039-IL_003b), so a mid-fight copy's growth is worth nothing
///   ([`crate::hot::CardStates::goopy_deck_links`]).
///
/// * `stolen_cards`, the run-deck cards a Thieving Hopper holds: each
///   `Stolen` loot event with no `Returned` after it in the Hopper's
///   [`crate::hot::HopperDeckState::history`]. Swipe's Steal (wrapper/body
///   `0xa8fa8`/`0x347bbc`, under Thievery `0x371428`) removes the card from
///   the run deck; the Hopper's death gives it back
///   (`SwipePower.BeforeDeath`, [`crate::engine::damage`]), and its Escape
///   (`0x370e30`) leaves with it. Not the HP the fight costs, so with no
///   objective an escape at higher HP outranks a kill (#4077). The weight is
///   a cost: the value falls by it per card held.
///
/// * `lizard_tail_used`, 1 once Lizard Tail has revived the player. Its
///   revive (`LizardTail::ShouldDieLate` RVA `0x9650c`, walked by
///   `Hook::ShouldDie` RVA `0x1063f8` IL_0048-IL_0060) heals to half of max
///   HP once a run, so with no weight a line that dies and revives at half
///   max HP outranks every line that survives below it (#4077). The weight
///   is a cost: the value falls by it when the line spends the tail.
///
/// The quest set is closed by the IL: `scan_calls.py RemoveFromDeck
/// set_DeckVersion get_DeckVersion` over the v0.111.0 DLL finds Genetic
/// Algorithm, The Scythe, the Goopy enchantment, Guilty and the Thieving
/// Hopper as the only combat-time writers of the run deck
/// ([`crate::entry::post_fight`]'s `refuse_deck_writers`). Guilty's removal
/// is not the player's choice. No v0.111.0 card upgrades a run-deck card or
/// changes its stats in combat beyond these.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Objective {
    /// HP per point of max HP.
    #[serde(default)]
    pub max_hp: f64,
    /// HP per gold.
    #[serde(default)]
    pub gold: f64,
    #[serde(default)]
    pub quest: QuestWeights,
    /// HP each card a Thieving Hopper leaves the fight holding costs.
    #[serde(default)]
    pub stolen_card: f64,
    /// HP spending Lizard Tail's revive costs.
    #[serde(default)]
    pub lizard_tail: f64,
    /// The permanent quantities the changes are measured from. A caller
    /// planning one fight turn by turn passes the fight's entry here, so a
    /// later turn's values compare with an earlier turn's; absent, it is the
    /// search's own entry.
    #[serde(default)]
    pub baseline: Option<Permanents>,
}

/// HP per point of each quest card's run-deck growth.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct QuestWeights {
    /// HP per point of Genetic Algorithm Block growth.
    #[serde(default)]
    pub genetic_algorithm: f64,
    /// HP per point of The Scythe damage growth.
    #[serde(default)]
    pub the_scythe: f64,
    /// HP per point of Goopy Block growth.
    #[serde(default)]
    pub goopy: f64,
}

/// The permanent quantities [`Objective`] prices, read from one state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Permanents {
    pub max_hp: i64,
    pub gold: i64,
    #[serde(default)]
    pub quest: QuestCounters,
    #[serde(default)]
    pub stolen_cards: i64,
    /// 1 once Lizard Tail has revived the player, else 0.
    #[serde(default)]
    pub lizard_tail_used: i64,
}

/// Summed run-deck growth of each quest card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct QuestCounters {
    #[serde(default)]
    pub genetic_algorithm: i64,
    #[serde(default)]
    pub the_scythe: i64,
    #[serde(default)]
    pub goopy: i64,
}

impl Permanents {
    /// Read from a state. A quest total whose projection is ambiguous (two
    /// copies claiming one deck row with different growth, which admission
    /// never produces) reads as zero.
    pub(crate) fn of(state: &HotState, catalog: &Catalog) -> Self {
        let total =
            |card| crate::boundary::deck_growth_total(state, Some(catalog), card).unwrap_or(0);
        Self {
            max_hp: i64::from(state.max_hp),
            gold: i64::from(state.gold),
            quest: QuestCounters {
                genetic_algorithm: total(CardId::GeneticAlgorithm),
                the_scythe: total(CardId::TheScythe),
                goopy: crate::boundary::goopy_deck_amount_total(state, catalog).unwrap_or(0),
            },
            stolen_cards: stolen_rows(state).count() as i64,
            lizard_tail_used: i64::from(state.fanouts.lizard_tail_used()),
        }
    }
}

/// The run-deck rows a Thieving Hopper holds: each `Stolen` with no
/// `Returned` of the same row after it.
fn stolen_rows(state: &HotState) -> impl Iterator<Item = &crate::hot::HopperDeckRow> {
    let history = state
        .card_states
        .hopper()
        .map_or(&[][..], |deck| deck.history.as_slice());
    history.iter().enumerate().filter_map(|(i, event)| {
        (event.kind == crate::hot::HopperLootKind::Stolen
            && !history[i + 1..].iter().any(|later| {
                later.kind == crate::hot::HopperLootKind::Returned && later.row == event.row
            }))
        .then_some(&event.row)
    })
}

impl Objective {
    fn validate(&self) -> Result<(), String> {
        let weights = [
            self.max_hp,
            self.gold,
            self.quest.genetic_algorithm,
            self.quest.the_scythe,
            self.quest.goopy,
            self.stolen_card,
            self.lizard_tail,
        ];
        if weights.iter().any(|w| !w.is_finite()) {
            return Err("objective weights must be finite".into());
        }
        if self.baseline.is_some_and(|b| b.max_hp <= 0) {
            return Err("objective baseline max_hp must be positive".into());
        }
        Ok(())
    }
}

/// An [`Objective`] with its baseline resolved.
#[derive(Clone, Copy, Debug)]
struct Scorer {
    objective: Objective,
    baseline: Permanents,
}

impl Scorer {
    /// End HP plus each weighted permanent change from the baseline. A quest
    /// total is read only when its weight is nonzero.
    fn value(&self, s: &HotState, catalog: &Catalog) -> f64 {
        let o = &self.objective;
        let b = &self.baseline;
        let quest = |weight: f64, card, base: i64| {
            if weight == 0. {
                0.
            } else {
                let now =
                    crate::boundary::deck_growth_total(s, Some(catalog), card).unwrap_or(base);
                weight * (now - base) as f64
            }
        };
        f64::from(s.hp)
            + o.max_hp * (i64::from(s.max_hp) - b.max_hp) as f64
            + o.gold * (i64::from(s.gold) - b.gold) as f64
            + quest(
                o.quest.genetic_algorithm,
                CardId::GeneticAlgorithm,
                b.quest.genetic_algorithm,
            )
            + quest(o.quest.the_scythe, CardId::TheScythe, b.quest.the_scythe)
            + if o.quest.goopy == 0. {
                0.
            } else {
                let now =
                    crate::boundary::goopy_deck_amount_total(s, catalog).unwrap_or(b.quest.goopy);
                o.quest.goopy * (now - b.quest.goopy) as f64
            }
            - o.stolen_card * (stolen_rows(s).count() as i64 - b.stolen_cards) as f64
            - o.lizard_tail * (i64::from(s.fanouts.lizard_tail_used()) - b.lizard_tail_used) as f64
    }

    /// The value, the permanents, and the cards a Hopper holds by name
    /// (`"DASH+"`), so a caller can say what a line gives up.
    fn report(&self, s: &HotState, catalog: &Catalog) -> Value {
        let stolen: Vec<String> = stolen_rows(s)
            .map(|row| match catalog.spec(row.card.atom) {
                Some(spec) => format!(
                    "{}{}",
                    spec.identity.id.as_str(),
                    "+".repeat(usize::from(spec.identity.upgrade))
                ),
                None => "?".to_owned(),
            })
            .collect();
        json!({
            "value": self.value(s, catalog),
            "permanents": Permanents::of(s, catalog),
            "stolen": stolen,
        })
    }
}
/// The player's potion holdback. The default admits every drink.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PotionLimit {
    max_drinks: Option<u32>,
    /// Bit `i` holds belt slot `i` of the entry.
    held_slots: u64,
}
impl PotionLimit {
    fn is_unlimited(&self) -> bool {
        self.max_drinks.is_none() && self.held_slots == 0
    }
    fn allows(&self, action: &Action, line: &[Action]) -> bool {
        let Action::UsePotion { slot, .. } = action else {
            return true;
        };
        if self.held_slots & (1u64 << u32::from(*slot).min(63)) != 0 {
            return false;
        }
        self.max_drinks.is_none_or(|max| {
            let drunk = line
                .iter()
                .filter(|a| matches!(a, Action::UsePotion { .. }))
                .count();
            drunk < max as usize
        })
    }
    fn held_slot_list(&self) -> Vec<u8> {
        (0..64u8)
            .filter(|i| self.held_slots & (1u64 << i) != 0)
            .collect()
    }
    fn to_json(self) -> Value {
        json!({"max_drinks": self.max_drinks, "held_slots": self.held_slot_list()})
    }
}

/// Split `--max-potions K` and repeated `--hold-slot SLOT` out of the argv,
/// returning the positional arguments that remain.
fn parse_potion_limit(args: &[String]) -> Result<(Vec<String>, PotionLimit), String> {
    let mut positional = vec![];
    let mut limit = PotionLimit::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--max-potions" => {
                if limit.max_drinks.is_some() {
                    return Err("--max-potions given twice".into());
                }
                let value = it.next().ok_or("--max-potions needs a count")?;
                limit.max_drinks = Some(value.parse().map_err(|_| "invalid --max-potions")?);
            }
            "--hold-slot" => {
                let value = it.next().ok_or("--hold-slot needs a slot")?;
                let slot: u8 = value.parse().map_err(|_| "invalid --hold-slot")?;
                if slot >= 64 {
                    return Err("--hold-slot must be below 64".into());
                }
                if limit.held_slots & (1u64 << slot) != 0 {
                    return Err(format!("--hold-slot {slot} given twice"));
                }
                limit.held_slots |= 1u64 << slot;
            }
            flag if flag.starts_with("--") => return Err(format!("unknown flag {flag}")),
            _ => positional.push(arg.clone()),
        }
    }
    Ok((positional, limit))
}

/// A held slot must name a potion the entry's belt holds; holding an empty or
/// absent slot is a malformed request, not a vacuous constraint.
fn check_held_slots(limit: &PotionLimit, slots: Option<&Value>) -> Result<(), String> {
    let slots = slots
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for slot in limit.held_slot_list() {
        if slots.get(usize::from(slot)).is_none_or(Value::is_null) {
            return Err(format!(
                "--hold-slot {slot}: the entry belt has no potion there"
            ));
        }
    }
    Ok(())
}

fn wire(line: &[Action]) -> Vec<ExactSolveActionV1> {
    line.iter().copied().map(Into::into).collect()
}

/// Rebuild the state after `line` from `root` for
/// [`engine::apply_action_owned`]. Every action in `line` already applied
/// from the same states and transitions are deterministic, so a refusal here
/// is a defect.
fn replay_line(root: &HotState, catalog: &Catalog, line: &[Action]) -> HotState {
    let mut events = Vec::new();
    line.iter().fold(root.clone(), |state, action| {
        engine::apply_action_into(&state, catalog, action, &mut events)
            .expect("an applied search line replays: transitions are deterministic")
    })
}

struct Search {
    catalog: Catalog,
    events: Vec<engine::Event>,
    legal: LegalActionBuffer,
    rng: Rng,
    transitions: u64,
    end_weight: f64,
    refusals: u64,
    first_refusal: Option<Value>,
    potion_limit: PotionLimit,
}
impl Search {
    fn apply(&mut self, s: &HotState, a: &Action, line: &[Action]) -> Result<HotState, Value> {
        self.transitions += 1;
        // Every action applied here was offered by `Search::actions` on this
        // same state, or is a tree edge applied once from it already.
        engine::apply_offered_action_into(s, &self.catalog, a, &mut self.events).map_err(|e| {
            let mut witness = wire(line);
            witness.push((*a).into());
            json!({"status":"refused", "detail":format!("{e:?}"), "actions":witness})
        })
    }
    /// Apply an action already applied once from this same state (a tree
    /// edge, or the retained line). Transitions are deterministic, so a
    /// refusal here is a defect, not an unmodeled branch.
    fn reapply(&mut self, s: &HotState, a: &Action, line: &[Action]) -> Result<HotState, String> {
        // The reported line's independent replay keeps the public legality
        // check: it re-verifies the line, so it takes nothing as offered.
        self.transitions += 1;
        engine::apply_action_into(s, &self.catalog, a, &mut self.events).map_err(|e| {
            let mut witness = wire(line);
            witness.push((*a).into());
            json!({"status":"refused", "detail":format!("{e:?}"), "actions":witness}).to_string()
        })
    }
    /// [`Search::apply`] on a state the caller gives up (#3976): descent and
    /// rollouts never return to a predecessor, so they step in place.
    /// `root` and `line` rebuild the predecessor in the rare step that needs
    /// it, which also makes the line its witness on a refusal.
    fn apply_owned(
        &mut self,
        s: HotState,
        a: &Action,
        line: &[Action],
        root: &HotState,
    ) -> Result<HotState, Value> {
        self.transitions += 1;
        let catalog = &self.catalog;
        engine::apply_offered_action_owned(s, catalog, a, &mut self.events, || {
            replay_line(root, catalog, line)
        })
        .map_err(|e| {
            let mut witness = wire(line);
            witness.push((*a).into());
            json!({"status":"refused", "detail":format!("{e:?}"), "actions":witness})
        })
    }
    /// [`Search::reapply`] in place: a tree edge applied once already.
    fn reapply_owned(
        &mut self,
        s: HotState,
        a: &Action,
        line: &[Action],
        root: &HotState,
    ) -> Result<HotState, String> {
        self.apply_owned(s, a, line, root)
            .map_err(|e| e.to_string())
    }
    fn note_refusal(&mut self, refusal: Value) {
        self.refusals += 1;
        self.first_refusal.get_or_insert(refusal);
    }
    /// Enumerate a live state's actions. An enumeration refusal (#2985) is
    /// reported like a refused transition, with the line that reached it;
    /// a nonterminal state never comes back as an empty list. The potion
    /// holdback filters only `UsePotion`, and `EndTurn` is always legal, so
    /// a filtered list is never empty either.
    fn actions(&mut self, s: &HotState, line: &[Action]) -> Result<Vec<Action>, Value> {
        let limit = self.potion_limit;
        engine::legal_actions_checked(s, &self.catalog, &mut self.legal)
            .map(|actions| {
                if limit.is_unlimited() {
                    actions.to_vec()
                } else {
                    actions
                        .iter()
                        .copied()
                        .filter(|a| limit.allows(a, line))
                        .collect()
                }
            })
            .map_err(
                |e| json!({"status":"refused", "detail":format!("{e:?}"), "actions":wire(line)}),
            )
    }
    /// One rollout step's action, drawn with `EndTurn` weighted by
    /// `end_weight` over [`Search::actions`]' list. It picks from the reused
    /// legal-action buffer rather than a fresh `Vec` per step: same order,
    /// same holdback filter, same weights and the same single draw.
    fn rollout_pick(&mut self, s: &HotState, line: &[Action]) -> Result<Action, Value> {
        let limit = self.potion_limit;
        let end_weight = self.end_weight;
        let actions = engine::legal_actions_checked(s, &self.catalog, &mut self.legal).map_err(
            |e| json!({"status":"refused", "detail":format!("{e:?}"), "actions":wire(line)}),
        )?;
        let allowed = |a: &&Action| limit.is_unlimited() || limit.allows(a, line);
        let weight = |a: &Action| {
            if matches!(a, Action::EndTurn) {
                end_weight
            } else {
                1.0
            }
        };
        let total: f64 = actions.iter().filter(allowed).map(weight).sum();
        let mut choice = self.rng.unit() * total;
        let mut last = None;
        for a in actions.iter().filter(allowed) {
            choice -= weight(a);
            if choice < 0. {
                return Ok(*a);
            }
            last = Some(*a);
        }
        Ok(last.expect("a nonterminal rollout state offers an action"))
    }
}

/// One bounded search's policy and budget: the command line's positional
/// arguments after the entry.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchParams {
    /// `"uct"` or `"random"`.
    pub mode: String,
    /// Search-policy randomness; independent of every game RNG stream.
    pub seed: u64,
    pub seconds: f64,
    pub exploration: f64,
    pub end_weight: f64,
    pub max_playouts: u64,
    pub horizon: i16,
    /// Stop early once [`cancel_searches`] moves the epoch past this one
    /// (#4077: the autopilot's map pre-search yields the moment a room is
    /// entered). `None` runs the whole budget.
    pub cancel_epoch: Option<u64>,
}

/// The search cancel epoch: a search started with `cancel_epoch: Some(e)`
/// stops at its next playout once this is no longer `e`.
static SEARCH_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The current cancel epoch, for a search that should stop at the next
/// [`cancel_searches`].
#[must_use]
pub fn search_epoch() -> u64 {
    SEARCH_EPOCH.load(std::sync::atomic::Ordering::Relaxed)
}

/// Stop every running search that was started with the current epoch, and
/// return the new one. A search started without an epoch is untouched.
pub fn cancel_searches() -> u64 {
    SEARCH_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

impl SearchParams {
    /// The command line's defaults for everything it makes optional.
    #[must_use]
    pub fn new(mode: &str, seed: u64, seconds: f64) -> Self {
        Self {
            mode: mode.to_owned(),
            seed,
            seconds,
            exploration: 1.414,
            end_weight: 0.05,
            max_playouts: u64::MAX,
            horizon: 20,
            cancel_epoch: None,
        }
    }

    fn validate(&self) -> Result<(), String> {
        if !["uct", "random"].contains(&self.mode.as_str()) {
            return Err("unknown mode".into());
        }
        if !(1..=100).contains(&self.horizon) {
            return Err("horizon must be 1..100".into());
        }
        if !self.seconds.is_finite()
            || self.seconds <= 0.
            || !self.exploration.is_finite()
            || self.exploration < 0.
            || !self.end_weight.is_finite()
            || self.end_weight <= 0.
        {
            return Err("invalid budget or policy".into());
        }
        Ok(())
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    let (args, potion_limit) = parse_potion_limit(args)?;
    let args = &args[..];
    if args.len() < 5 {
        return Err("usage: search_experiment ENTRY.json uct|random SEED SECONDS [C=1.414] [END_WEIGHT=0.05] [PLAYOUTS]".into());
    }
    if !["uct", "random"].contains(&args[2].as_str()) {
        return Err("unknown mode".into());
    }
    let mut params = SearchParams::new(
        &args[2],
        args[3].parse().map_err(|_| "invalid seed")?,
        args[4].parse().map_err(|_| "invalid seconds")?,
    );
    if let Some(c) = args.get(5) {
        params.exploration = c.parse().map_err(|_| "invalid C")?;
    }
    if let Some(weight) = args.get(6) {
        params.end_weight = weight.parse().map_err(|_| "invalid weight")?;
    }
    if let Some(playouts) = args.get(7) {
        params.max_playouts = playouts.parse().map_err(|_| "invalid playouts")?;
    }
    if let Some(horizon) = args.get(8) {
        params.horizon = horizon.parse().map_err(|_| "invalid horizon")?;
    }
    params.validate()?;
    let document: CanonicalStateV2 =
        serde_json::from_str(&fs::read_to_string(&args[1]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    println!(
        "{}",
        search_with(&document, &params, potion_limit, &[], None, true)?
    );
    Ok(())
}

/// Search one admitted fight for `params.seconds` and return the report the
/// command line prints. Its `best` is an achieved line replayed from the
/// entry, never an optimality claim; it is `null` when no playout ended.
pub fn search_document(
    document: &CanonicalStateV2,
    params: &SearchParams,
) -> Result<Value, String> {
    search_with(document, params, PotionLimit::default(), &[], None, false)
}

/// [`search_document`] under a potion holdback, as `--max-potions` and
/// `--hold-slot` give the command line: the line drinks at most `max_drinks`
/// potions, and never the entry belt's potion in a held slot. A held slot
/// must be below 64, named once, and hold a potion on the entry's belt.
pub fn search_document_holding(
    document: &CanonicalStateV2,
    params: &SearchParams,
    max_drinks: Option<u32>,
    hold_slots: &[u8],
) -> Result<Value, String> {
    search_document_scored(document, params, max_drinks, hold_slots, None)
}

/// [`search_document_holding`] that, given an [`Objective`], ranks wins by
/// their [`Scorer::value`] instead of end HP alone, in both the retained line
/// and the playout reward. The report then names the objective, with its
/// resolved baseline, and the best line's value and permanent quantities.
/// With `None` it is exactly [`search_document_holding`].
pub fn search_document_scored(
    document: &CanonicalStateV2,
    params: &SearchParams,
    max_drinks: Option<u32>,
    hold_slots: &[u8],
    objective: Option<&Objective>,
) -> Result<Value, String> {
    search_document_scored_with_potion_costs(
        document,
        params,
        max_drinks,
        hold_slots,
        &[],
        objective,
    )
}

/// [`search_document_scored`] with optional per-slot potion HP penalties
/// (#4412): each positive `potion_hp_costs[slot]` is deducted from a won
/// line's HP value when the entry belt's potion in `slot` is consumed.
pub fn search_document_scored_with_potion_costs(
    document: &CanonicalStateV2,
    params: &SearchParams,
    max_drinks: Option<u32>,
    hold_slots: &[u8],
    potion_hp_costs: &[f32],
    objective: Option<&Objective>,
) -> Result<Value, String> {
    let mut limit = PotionLimit {
        max_drinks,
        held_slots: 0,
    };
    for &slot in hold_slots {
        if slot >= 64 {
            return Err("a held slot must be below 64".into());
        }
        if limit.held_slots & (1u64 << slot) != 0 {
            return Err(format!("held slot {slot} given twice"));
        }
        limit.held_slots |= 1u64 << slot;
    }
    search_with(document, params, limit, potion_hp_costs, objective, false)
}

/// `trace` writes each improvement to stderr as it is found, as the command
/// line always has.
fn search_with(
    document: &CanonicalStateV2,
    params: &SearchParams,
    potion_limit: PotionLimit,
    potion_hp_costs: &[f32],
    objective: Option<&Objective>,
    trace: bool,
) -> Result<Value, String> {
    params.validate()?;
    if let Some(objective) = objective {
        objective.validate()?;
    }
    let SearchParams {
        mode,
        seed,
        seconds,
        exploration: c,
        end_weight,
        max_playouts,
        horizon,
        cancel_epoch,
    } = params.clone();
    admit_exact_solve(document).map_err(|e| format!("{e:?}"))?;
    check_held_slots(&potion_limit, document.player.get("potion_slots"))?;
    let catalog = HotBoundary::catalog_from_canonical(document).map_err(|e| format!("{e:?}"))?;
    let root = HotBoundary::from_canonical(document, &catalog).map_err(|e| format!("{e:?}"))?;
    engine::admit(document, &root, &catalog).map_err(|e| format!("{e:?}"))?;
    validate_potion_hp_costs(potion_hp_costs, &root)
        .map_err(|slot| format!("invalid potion HP cost for slot {slot}"))?;
    let has_potion_costs = potion_hp_costs.iter().any(|&cost| cost > 0.0);
    let root_occupied_slots = if has_potion_costs {
        occupied_potion_slots(&root)
    } else {
        0
    };
    let battleworn = BattlewornObjective::of_root(&root);
    let scorer = objective.map(|objective| Scorer {
        objective: *objective,
        baseline: objective
            .baseline
            .unwrap_or_else(|| Permanents::of(&root, &catalog)),
    });
    let mut search = Search {
        catalog,
        events: vec![],
        legal: LegalActionBuffer::new(),
        rng: Rng(seed),
        transitions: 0,
        end_weight,
        refusals: 0,
        first_refusal: None,
        potion_limit,
    };
    let mut tree = vec![Node::default()];
    let mut cached_states = 0usize;
    let (mut playouts, mut wins, mut deaths, mut cutoffs, mut refused_playouts) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut best: Option<(HotState, Vec<Action>, Rank)> = None;
    let mut improvements = vec![];
    let started = Instant::now();
    let mut cancelled = false;
    while started.elapsed().as_secs_f64() < seconds && playouts < max_playouts {
        if cancel_epoch.is_some_and(|epoch| epoch != search_epoch()) {
            cancelled = true;
            break;
        }
        let mut state = root.clone();
        let mut line = vec![];
        let mut path = vec![0];
        let mut refused = false;
        if mode == "uct" {
            loop {
                if stopped(&state, line.len(), horizon) {
                    break;
                }
                let n = *path.last().unwrap();
                if tree[n].untried.is_none() {
                    tree[n].untried = Some(match search.actions(&state, &line) {
                        Ok(actions) => actions,
                        Err(refusal) => {
                            // The state itself refused: a node with no
                            // actions and the refused mark, i.e. a dead end.
                            search.note_refusal(refusal);
                            tree[n].refused = true;
                            vec![]
                        }
                    });
                }
                let available = tree[n].untried.as_ref().unwrap().len();
                if available > 0 {
                    // Cap allocation; roll out from frontier once the cap is reached.
                    if tree.len() >= 250_000 {
                        break;
                    }
                    let a = tree[n]
                        .untried
                        .as_mut()
                        .unwrap()
                        .swap_remove(search.rng.index(available));
                    match search.apply(&state, &a, &line) {
                        Ok(next) => state = next,
                        Err(refusal) => {
                            // Pruned: the action never becomes a child.
                            search.note_refusal(refusal);
                            tree[n].refused = true;
                            continue;
                        }
                    }
                    line.push(a);
                    let child = tree.len();
                    tree.push(Node {
                        state: (cached_states < STATE_CACHE_NODES).then(|| {
                            cached_states += 1;
                            state.clone()
                        }),
                        ..Node::default()
                    });
                    tree[n].children.push((a, child));
                    path.push(child);
                    break;
                }
                if tree[n].children.is_empty() && tree[n].refused {
                    // Every action here was refused: a dead end.
                    refused = true;
                    break;
                }
                let log_n = (tree[n].visits.max(1) as f64).ln();
                let &(a, child) = tree[n]
                    .children
                    .iter()
                    .max_by(|(_, x), (_, y)| {
                        let ucb = |i: usize| {
                            let child = &tree[i];
                            child.value / child.visits as f64
                                + c * (log_n / child.visits as f64).sqrt()
                        };
                        ucb(*x).total_cmp(&ucb(*y))
                    })
                    .ok_or("no legal actions in nonterminal state")?;
                // Transitions are deterministic, so a cached child state is
                // exactly what re-applying the action would produce.
                state = match &tree[child].state {
                    Some(cached) => cached.clone(),
                    None => search.reapply_owned(state, &a, &line, &root)?,
                };
                line.push(a);
                path.push(child);
            }
        }
        while !refused && !stopped(&state, line.len(), horizon) {
            let a = match search.rollout_pick(&state, &line) {
                Ok(a) => a,
                Err(refusal) => {
                    search.note_refusal(refusal);
                    refused = true;
                    break;
                }
            };
            match search.apply_owned(state, &a, &line, &root) {
                Ok(next) => state = next,
                Err(refusal) => {
                    search.note_refusal(refusal);
                    refused = true;
                    // The refused step consumed the state and a refused
                    // playout never reads it again; this keeps it bound.
                    state = root.clone();
                }
            }
            line.push(a);
        }
        playouts += 1;
        if refused {
            // Worst reward: steer UCT away without claiming an outcome.
            refused_playouts += 1;
            if mode == "uct" {
                for n in path {
                    tree[n].visits += 1;
                    tree[n].value -= 1.0;
                }
            }
            continue;
        }
        if won(&state) {
            wins += 1;
        } else if state.history.over || state.hp <= 0 {
            deaths += 1;
        } else {
            cutoffs += 1;
        }
        let potion_cost = if has_potion_costs {
            potion_cost_for_line(potion_hp_costs, &line, root_occupied_slots)
        } else {
            0.0
        };
        let value = match &scorer {
            None if potion_cost == 0.0 => reward(&state, lifecycle_enemy_hp(&root), battleworn),
            None => {
                if battleworn.timed_out(&state) {
                    battleworn_reward_from_hp(f64::from(state.hp) - potion_cost, state.max_hp, 0)
                } else if won(&state) {
                    win_reward_from_hp(f64::from(state.hp) - potion_cost, state.max_hp, 0)
                } else {
                    reward(&state, lifecycle_enemy_hp(&root), battleworn)
                }
            }
            Some(scorer) => objective_reward(
                &state,
                lifecycle_enemy_hp(&root),
                battleworn,
                scorer,
                &search.catalog,
                potion_cost,
            ),
        };
        if mode == "uct" {
            for n in path {
                tree[n].visits += 1;
                tree[n].value += value;
            }
        }
        // Never retain a horizon leaf as an achieved loss/win.
        let rank = (state.history.over || state.hp <= 0).then(|| {
            ranking_with_potion_cost(
                &state,
                battleworn,
                scorer.as_ref().map(|scorer| (scorer, &search.catalog)),
                potion_cost,
            )
        });
        if let Some(rank) = rank
            && best.as_ref().is_none_or(|(_, _, held)| rank > *held)
        {
            improvements.push(json!({"seconds":started.elapsed().as_secs_f64(), "playout":playouts, "won":won(&state), "battleworn_timeout":battleworn.timed_out(&state), "hp":state.hp, "enemy_hp":enemy_hp(&state), "turn":state.turn}));
            if trace {
                eprintln!("{}", improvements.last().unwrap());
            }
            best = Some((state, line, rank));
        }
    }
    let achieved = if let Some((best_state, actions, _)) = best {
        // Independently replay the retained trajectory from the entry, and
        // re-check the holdback on the line that is reported.
        let mut replay = root.clone();
        for (i, a) in actions.iter().enumerate() {
            if !potion_limit.allows(a, &actions[..i]) {
                return Err("retained line breaks the potion holdback".into());
            }
            replay = search.reapply(&replay, a, &actions[..i])?;
        }
        if replay != best_state {
            return Err("retained line replay mismatch".into());
        }
        let projected = HotBoundary::try_to_canonical(&replay, &search.catalog)
            .map_err(|e| format!("{e:?}"))?;
        let mut achieved = json!({"won":won(&replay), "battleworn_timeout":battleworn.timed_out(&replay), "combat_hp":replay.hp, "enemy_hp":enemy_hp(&replay), "turn":replay.turn, "actions":wire(&actions), "final_digest":projected.differential_digest()});
        if has_potion_costs {
            achieved["potion_hp_cost"] = json!(potion_cost_for_line(
                potion_hp_costs,
                &actions,
                root_occupied_slots
            ));
        }
        if let Some(scorer) = &scorer {
            achieved["objective"] = scorer.report(&replay, &search.catalog);
        }
        Some(achieved)
    } else {
        None
    };
    let mut report = json!({"status":"incomplete", "mode":mode, "seed":seed, "budget_seconds":seconds,
        "elapsed_seconds":started.elapsed().as_secs_f64(), "exploration":c, "end_weight":end_weight,
        "max_turns":horizon, "max_actions":max_actions(horizon), "max_playouts":max_playouts, "max_tree_nodes":250_000, "entry_digest":document.differential_digest(),
        "playouts":playouts, "win_visits":wins, "deaths":deaths, "cutoffs":cutoffs,
        "refused_playouts":refused_playouts, "refusals":search.refusals, "first_refusal":search.first_refusal,
        "transitions_including_replay":search.transitions, "tree_nodes":tree.len(), "improvements":improvements, "best":achieved});
    // Only a cancelled run says so, so every other report is unchanged.
    if cancelled {
        report["cancelled"] = json!(true);
    }
    // Only a holdback run names its limit, so a default run's report is
    // byte-identical to the pre-holdback one.
    if !potion_limit.is_unlimited() {
        report["potion_limit"] = potion_limit.to_json();
    }
    if has_potion_costs {
        report["potion_hp_costs"] = json!(potion_hp_costs);
    }
    // Likewise only an objective run names its objective.
    if let Some(scorer) = &scorer {
        report["objective"] = json!(Objective {
            baseline: Some(scorer.baseline),
            ..scorer.objective
        });
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hot::HotMonster, hot::PileId, ids::MonsterKind, powers::SlotWire};

    fn battleworn_root() -> HotState {
        let mut state = HotState::at_defaults();
        state.hp = 60;
        state.max_hp = 80;
        let mut dummy = HotMonster::new(MonsterKind::BattleFriendV2, 150);
        dummy.max_hp = 150;
        dummy
            .powers
            .set(crate::ids::PowerId::BattlewornTimeLimit, SlotWire::Int, 1);
        state.monsters_mut().push(dummy);
        state
    }

    fn killed(root: &HotState, hp: i32) -> HotState {
        let mut state = root.clone();
        state.monsters_mut()[0].hp = 0;
        state.history.over = true;
        state.hp = hp;
        state
    }

    fn timed_out(root: &HotState, hp: i32) -> HotState {
        let mut state = root.clone();
        state.monsters_mut().clear();
        state.history.over = true;
        state.hp = hp;
        state
    }

    /// #3369: a kill outranks a timeout at equal HP and at lower HP, in both
    /// the retained-line ranking and the playout reward; a timeout still
    /// outranks a loss.
    #[test]
    fn a_battleworn_kill_outranks_a_timeout_in_ranking_and_reward() {
        let root = battleworn_root();
        let goal = BattlewornObjective::of_root(&root);
        let initial = enemy_hp(&root);
        let (kill_equal, kill_low, timeout_high, timeout_equal) = (
            killed(&root, 60),
            killed(&root, 1),
            timed_out(&root, 80),
            timed_out(&root, 60),
        );
        assert!(ranking(&kill_equal, goal, None) > ranking(&timeout_equal, goal, None));
        assert!(ranking(&kill_low, goal, None) > ranking(&timeout_high, goal, None));
        assert!(reward(&kill_equal, initial, goal) > reward(&timeout_equal, initial, goal));
        assert!(reward(&kill_low, initial, goal) > reward(&timeout_high, initial, goal));

        let mut lost = root.clone();
        lost.hp = 0;
        lost.history.over = true;
        assert!(ranking(&timed_out(&root, 1), goal, None) > ranking(&lost, goal, None));
        assert!(reward(&timed_out(&root, 1), initial, goal) > reward(&lost, initial, goal));
        assert!(reward(&timed_out(&root, 1), initial, goal) > 0.);
    }

    /// #3369: outside a Battleworn fight an emptied roster is the same win it
    /// was, so ranking and reward are unchanged.
    #[test]
    fn non_battleworn_scores_are_unchanged() {
        let mut root = HotState::at_defaults();
        root.hp = 60;
        root.max_hp = 80;
        root.monsters_mut()
            .push(HotMonster::new(MonsterKind::ThievingHopper, 80));
        let goal = BattlewornObjective::of_root(&root);
        let mut fled = root.clone();
        fled.monsters_mut().clear();
        fled.history.over = true;
        assert_eq!(
            ranking(&fled, goal, None),
            (true, true, 60_000, 0, -fled.turn)
        );
        assert_eq!(reward(&fled, 80, goal), 0.5 + 0.5 * 60. / 80.);
    }

    /// A Brightest Flame Silent fixture's entry (54 max HP), and its catalog.
    fn objective_root() -> (HotState, Catalog) {
        let mut document: CanonicalStateV2 = serde_json::from_str(include_str!(
            "../../../v0.111.0/eval/fights/fabfce8e9cef1e2e/entry.canonical.json"
        ))
        .unwrap();
        // v0.113.0 (#4181): a v0.111.0 capture used as a synthetic root; restamp its build.
        document.game_build = Some("v0.114.0".to_owned());
        let catalog = HotBoundary::catalog_from_canonical(&document).unwrap();
        let root = HotBoundary::from_canonical(&document, &catalog).unwrap();
        (root, catalog)
    }

    fn won_at(root: &HotState, hp: i32, max_hp: i32, gold: i32) -> HotState {
        let mut state = root.clone();
        for monster in state.monsters_mut().iter_mut() {
            monster.hp = 0;
        }
        state.history.over = true;
        (state.hp, state.max_hp, state.gold) = (hp, max_hp, gold);
        state
    }

    /// #4077: with no objective a lost point of max HP is free (and the
    /// reward even favours it); with one, the same end HP at a lower max HP
    /// ranks and rewards lower, normalized by the baseline's max HP.
    #[test]
    fn an_objective_prices_max_hp_and_gold_against_the_baseline() {
        let (root, catalog) = objective_root();
        let goal = BattlewornObjective::of_root(&root);
        let initial = enemy_hp(&root);
        let (max, gold) = (root.max_hp, root.gold);
        let scorer = Scorer {
            objective: Objective {
                max_hp: 2.0,
                gold: 0.1,
                ..Objective::default()
            },
            baseline: Permanents::of(&root, &catalog),
        };
        assert_eq!(scorer.baseline.max_hp, i64::from(max));
        let scored = Some((&scorer, &catalog));
        let (kept, burned, fed, paid) = (
            won_at(&root, 47, max, gold),
            won_at(&root, 47, max - 2, gold),
            won_at(&root, 46, max + 3, gold),
            won_at(&root, 47, max, gold + 20),
        );

        assert_eq!(ranking(&kept, goal, None), ranking(&burned, goal, None));
        assert!(reward(&burned, initial, goal) > reward(&kept, initial, goal));

        assert_eq!(scorer.value(&kept, &catalog), 47.);
        assert_eq!(scorer.value(&burned, &catalog), 43.);
        assert_eq!(scorer.value(&fed, &catalog), 52.);
        assert_eq!(scorer.value(&paid, &catalog), 49.);
        assert!(ranking(&kept, goal, scored) > ranking(&burned, goal, scored));
        assert!(ranking(&fed, goal, scored) > ranking(&kept, goal, scored));
        assert!(ranking(&paid, goal, scored) > ranking(&kept, goal, scored));
        let rewarded = |s: &HotState| objective_reward(s, initial, goal, &scorer, &catalog, 0.0);
        assert_eq!(rewarded(&burned), 0.5 + 0.5 * 43. / f64::from(max));
        assert!(rewarded(&kept) > rewarded(&burned));
        assert!(rewarded(&fed) > rewarded(&kept));

        // Every win stays above every loss, however much it spends.
        let spent = won_at(&root, 1, 20, 0);
        assert!(scorer.value(&spent, &catalog) < 0.);
        assert_eq!(rewarded(&spent), 0.5);
        let mut lost = root.clone();
        lost.hp = 0;
        lost.history.over = true;
        assert!(ranking(&spent, goal, scored) > ranking(&lost, goal, scored));
        assert!(rewarded(&lost) < 0.);
        assert_eq!(rewarded(&lost), reward(&lost, initial, goal));
    }

    /// #4077: a card a Thieving Hopper escapes with costs the objective's
    /// `stolen_card` weight; one its death gave back costs nothing. With no
    /// weight the escape at higher HP outranks the kill, as it did before.
    #[test]
    fn a_card_the_hopper_keeps_is_priced_and_one_it_returns_is_not() {
        use crate::hot::{
            CardInstanceState, HopperDeckRow, HopperDeckState, HopperLootEvent, HopperLootKind,
            HotCard,
        };
        let (root, catalog) = objective_root();
        let goal = BattlewornObjective::of_root(&root);
        let row = HopperDeckRow {
            card: HotCard {
                uid: 1,
                atom: 0,
                flags: 0,
            },
            state: CardInstanceState::default(),
        };
        let event = |kind| HopperLootEvent {
            kind,
            row: row.clone(),
        };
        let with_history = |hp, history| {
            let mut state = won_at(&root, hp, root.max_hp, root.gold);
            state.card_states.set_hopper(Some(HopperDeckState {
                master: Vec::new(),
                history,
                transformed: Vec::new(),
            }));
            state
        };
        let escaped = with_history(47, vec![event(HopperLootKind::Stolen)]);
        let killed = with_history(
            40,
            vec![
                event(HopperLootKind::Stolen),
                event(HopperLootKind::Returned),
            ],
        );
        let scorer = Scorer {
            objective: Objective {
                stolen_card: 20.0,
                ..Objective::default()
            },
            baseline: Permanents::of(&root, &catalog),
        };
        assert_eq!(Permanents::of(&escaped, &catalog).stolen_cards, 1);
        assert_eq!(Permanents::of(&killed, &catalog).stolen_cards, 0);
        assert_eq!(scorer.value(&escaped, &catalog), 27.);
        assert_eq!(scorer.value(&killed, &catalog), 40.);
        assert!(ranking(&escaped, goal, None) > ranking(&killed, goal, None));
        let scored = Some((&scorer, &catalog));
        assert!(ranking(&killed, goal, scored) > ranking(&escaped, goal, scored));

        let spec = catalog.spec(0).unwrap();
        let name = format!(
            "{}{}",
            spec.identity.id.as_str(),
            "+".repeat(usize::from(spec.identity.upgrade))
        );
        assert_eq!(scorer.report(&escaped, &catalog)["stolen"], json!([name]));
        assert_eq!(scorer.report(&killed, &catalog)["stolen"], json!([]));
    }

    /// #4077: a line that dies and revives through Lizard Tail at half max HP
    /// costs the objective's `lizard_tail` weight, so a line that survives
    /// lower outranks it; with no weight the revive wins, as it did before.
    /// A tail already spent at the baseline costs nothing more.
    #[test]
    fn a_lizard_tail_revive_is_priced_against_the_baseline() {
        let (mut root, catalog) = objective_root();
        root.fanouts
            .set_batch_eight_deep_relic_ownership(false, false, false, true, false);
        let goal = BattlewornObjective::of_root(&root);
        let mut revived = won_at(&root, root.max_hp / 2, root.max_hp, root.gold);
        revived.fanouts.set_lizard_tail_used(true);
        let survived = won_at(&root, root.max_hp / 2 - 10, root.max_hp, root.gold);
        let scorer = Scorer {
            objective: Objective {
                lizard_tail: 40.0,
                ..Objective::default()
            },
            baseline: Permanents::of(&root, &catalog),
        };
        assert_eq!(Permanents::of(&root, &catalog).lizard_tail_used, 0);
        assert_eq!(Permanents::of(&revived, &catalog).lizard_tail_used, 1);
        assert_eq!(
            scorer.value(&revived, &catalog),
            f64::from(root.max_hp / 2) - 40.
        );
        assert!(ranking(&revived, goal, None) > ranking(&survived, goal, None));
        let scored = Some((&scorer, &catalog));
        assert!(ranking(&survived, goal, scored) > ranking(&revived, goal, scored));

        let spent = Scorer {
            baseline: Permanents::of(&revived, &catalog),
            ..scorer
        };
        assert_eq!(spent.value(&revived, &catalog), f64::from(root.max_hp / 2));
    }

    /// #4123: a deck-linked Goopy Defend's play raises `quest.goopy` and the
    /// objective's value by the weight; a clone of it (no `DeckVersion`,
    /// `CardModel::AfterCloned` RVA `0x7d31c` IL_0039-IL_003b) grows on its
    /// own play but adds nothing, and neither does an unlinked Goopy copy.
    #[test]
    fn a_linked_goopy_play_is_priced_and_a_clones_is_not() {
        let mut document: CanonicalStateV2 = serde_json::from_str(include_str!(
            "../fixtures/canonical_state_v2_ironclad_toadpoles.json"
        ))
        .unwrap();
        let hand = document.piles.get_mut("hand").unwrap();
        hand[2].enchantment = Some(json!(["GOOPY", 2]));
        hand[3] = hand[2].clone();
        hand[3].uid = Some(3);
        document
            .player
            .insert("goopy_deck_links".to_owned(), json!([[2, 0]]));
        let catalog = HotBoundary::catalog_from_canonical(&document).unwrap();
        let root = HotBoundary::from_canonical(&document, &catalog).unwrap();
        let scorer = Scorer {
            objective: Objective {
                quest: QuestWeights {
                    goopy: 1.5,
                    ..QuestWeights::default()
                },
                ..Objective::default()
            },
            baseline: Permanents::of(&root, &catalog),
        };
        assert_eq!(scorer.baseline.quest.goopy, 2);
        let amount = |state: &HotState, uid: u32| {
            PileId::ALL
                .into_iter()
                .flat_map(|pile| state.piles.get(pile).as_slice().iter().copied())
                .find(|card| card.uid == uid)
                .and_then(|card| crate::catalog::goopy_amount(catalog.spec(card.atom)?.identity))
        };
        let play = |state: &HotState, uid: u32| {
            engine::apply_action_into(
                state,
                &catalog,
                &Action::Play {
                    uid,
                    target: None,
                    selection: crate::engine::SelectionRef::NONE,
                },
                &mut Vec::new(),
            )
            .unwrap()
        };
        let base = scorer.value(&root, &catalog);

        let linked = play(&root, 2);
        assert_eq!(amount(&linked, 2), Some(3));
        assert_eq!(Permanents::of(&linked, &catalog).quest.goopy, 3);
        assert_eq!(scorer.value(&linked, &catalog), base + 1.5);

        let unlinked = play(&root, 3);
        assert_eq!(amount(&unlinked, 3), Some(3));
        assert_eq!(Permanents::of(&unlinked, &catalog).quest.goopy, 2);
        assert_eq!(scorer.value(&unlinked, &catalog), base);

        let mut cloned = root.clone();
        let source = cloned.piles.get(PileId::Hand).as_slice()[2];
        crate::engine::cards::inject_generated_clones_bottom(
            &mut cloned,
            &catalog,
            source,
            1,
            PileId::Hand,
            &mut Vec::new(),
        )
        .unwrap();
        let clone = *cloned.piles.get(PileId::Hand).as_slice().last().unwrap();
        assert_ne!(clone.uid, source.uid);
        assert_eq!(cloned.card_states.goopy_deck_links(), &[(2, 0)]);
        let clone_played = play(&cloned, clone.uid);
        assert_eq!(amount(&clone_played, clone.uid), Some(3));
        assert_eq!(amount(&clone_played, 2), Some(2));
        assert_eq!(scorer.value(&clone_played, &catalog), base);
    }

    /// A malformed objective refuses rather than steering the search.
    #[test]
    fn a_malformed_objective_refuses() {
        let bad = |objective: Objective| objective.validate().is_err();
        assert!(!bad(Objective::default()));
        assert!(bad(Objective {
            max_hp: f64::NAN,
            ..Objective::default()
        }));
        assert!(bad(Objective {
            gold: f64::INFINITY,
            ..Objective::default()
        }));
        assert!(bad(Objective {
            baseline: Some(Permanents::default()),
            ..Objective::default()
        }));
        let parsed: Result<Objective, _> = serde_json::from_value(json!({"max_hp": 2, "hp": 1}));
        assert!(parsed.is_err());
    }

    /// The action cap grows with the horizon: 256 per 20 turns, so the
    /// default horizon is unchanged and a long one is not cut at 256.
    #[test]
    fn the_action_cap_grows_with_the_horizon() {
        assert_eq!(max_actions(1), 256);
        assert_eq!(max_actions(20), 256);
        assert_eq!(max_actions(21), 512);
        assert_eq!(max_actions(60), 768);
        assert_eq!(max_actions(100), 1280);

        let mut state = HotState::at_defaults();
        state.hp = 60;
        state.turn = 1;
        assert!(stopped(&state, 256, 20));
        assert!(!stopped(&state, 256, 60));
        assert!(!stopped(&state, 767, 60));
        assert!(stopped(&state, 768, 60));
    }
    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }
    fn drink(slot: u8) -> Action {
        Action::UsePotion { slot, target: None }
    }

    /// The holdback flags leave the positional grammar intact wherever they
    /// appear, and a malformed flag refuses rather than being ignored.
    #[test]
    fn potion_limit_flags_parse_around_positionals() {
        let (positional, limit) = parse_potion_limit(&argv(&[
            "search",
            "--hold-slot",
            "2",
            "e.json",
            "uct",
            "--max-potions",
            "1",
            "7",
            "3",
            "--hold-slot",
            "0",
        ]))
        .unwrap();
        assert_eq!(positional, argv(&["search", "e.json", "uct", "7", "3"]));
        assert_eq!(limit.max_drinks, Some(1));
        assert_eq!(limit.held_slot_list(), vec![0, 2]);
        assert_eq!(
            parse_potion_limit(&argv(&["search", "e.json"])).unwrap().1,
            PotionLimit::default()
        );
        for bad in [
            &["--max-potions"][..],
            &["--max-potions", "-1"],
            &["--max-potions", "1", "--max-potions", "2"],
            &["--hold-slot", "64"],
            &["--hold-slot", "1", "--hold-slot", "1"],
            &["--hold-potions"],
        ] {
            assert!(parse_potion_limit(&argv(bad)).is_err(), "{bad:?}");
        }
    }

    /// A drink budget counts every drink on the line, a held slot is never
    /// offered, and neither ever filters a non-potion action.
    #[test]
    fn potion_limit_filters_only_over_budget_or_held_drinks() {
        let limit = PotionLimit {
            max_drinks: Some(1),
            held_slots: 1 << 2,
        };
        assert!(limit.allows(&drink(0), &[]));
        assert!(!limit.allows(&drink(2), &[]));
        assert!(!limit.allows(&drink(1), &[Action::EndTurn, drink(0)]));
        assert!(limit.allows(&Action::EndTurn, &[drink(0), drink(1)]));
        let none = PotionLimit {
            max_drinks: Some(0),
            held_slots: 0,
        };
        assert!(!none.allows(&drink(0), &[]));
        assert!(PotionLimit::default().allows(&drink(5), &[drink(0), drink(1), drink(2)]));
    }

    /// Holding an empty or absent belt slot is a malformed request.
    #[test]
    fn a_held_slot_must_hold_a_potion_at_entry() {
        let belt = json!(["FirePotion", null, "BlockPotion"]);
        let hold = |slot: u8| PotionLimit {
            max_drinks: None,
            held_slots: 1 << slot,
        };
        assert!(check_held_slots(&hold(0), Some(&belt)).is_ok());
        assert!(check_held_slots(&hold(2), Some(&belt)).is_ok());
        assert!(check_held_slots(&hold(1), Some(&belt)).is_err());
        assert!(check_held_slots(&hold(3), Some(&belt)).is_err());
        assert!(check_held_slots(&hold(0), None).is_err());
        assert!(check_held_slots(&PotionLimit::default(), None).is_ok());
    }

    /// #4623: Phrog Parasite's on-death Infested spawn of 4 Wrigglers must be
    /// counted in remaining enemy HP so killing a 4-HP Phrog into Wrigglers
    /// reduces remaining HP monotonically instead of regressing reward from
    /// `-0.53` to `-0.97` and causing immediate `END` pass turns.
    #[test]
    fn lifecycle_enemy_hp_counts_phrog_wrigglers_monotonically() {
        let mut root = HotState::at_defaults();
        assert!(root.fanouts.set_ascension(10));
        root.hp = 50;
        root.max_hp = 80;
        let mut phrog = HotMonster::new(MonsterKind::PhrogParasite, 64);
        phrog.max_hp = 64;
        root.monsters_mut().push(phrog);
        let goal = BattlewornObjective::of_root(&root);

        // At A10, Wriggler HP band is 18..=22 (midpoint 20 -> 4 * 20 = 80).
        let wrig_expected = 4 * band_midpoint_hp(&root, MonsterKind::Wriggler);
        assert!(wrig_expected > 0);
        let initial = lifecycle_enemy_hp(&root);
        assert_eq!(initial, 64 + wrig_expected);
        assert!(has_pending_death_continuation(&root));

        // Dying with Phrog left alive at 4 HP (refusing to kill Phase 1).
        let mut refused_kill = root.clone();
        refused_kill.monsters_mut()[0].hp = 4;
        refused_kill.hp = 0;
        refused_kill.history.over = true;
        assert_eq!(lifecycle_enemy_hp(&refused_kill), 4 + wrig_expected);

        // Killing Phrog into 4 Wrigglers and dying after killing 1 Wriggler
        // (3 remaining at 20 HP each = 60 HP).
        let mut killed_phase1 = root.clone();
        killed_phase1.monsters_mut()[0].hp = 0;
        for uid in 1..=4 {
            let mut w = HotMonster::new(MonsterKind::Wriggler, if uid == 1 { 0 } else { 20 });
            w.uid = uid;
            w.max_hp = 20;
            killed_phase1.monsters_mut().push(w);
        }
        killed_phase1.hp = 0;
        killed_phase1.history.over = true;
        assert_eq!(pending_lifecycle_enemy_hp(&killed_phase1), 0);
        assert!(!has_pending_death_continuation(&killed_phase1));
        assert_eq!(lifecycle_enemy_hp(&killed_phase1), 60);

        // Progressing into Phase 2 and killing a Wriggler must strictly beat
        // refusing to kill Phase 1 in both reward and loss ranking.
        assert!(
            reward(&killed_phase1, initial, goal) > reward(&refused_kill, initial, goal),
            "killed_phase1 reward {:?} must beat refused_kill {:?}",
            reward(&killed_phase1, initial, goal),
            reward(&refused_kill, initial, goal)
        );
        assert!(ranking(&killed_phase1, goal, None) > ranking(&refused_kill, goal, None));
    }

    /// #4623: Gremlin Merc (`Surprise`), Axebot (`Stock`), Test Subject
    /// (`Adaptable` forms 0..=2 including dead revive turn), Waterfall Giant
    /// (`SteamPressure` continuation flag), and ordinary monsters.
    #[test]
    fn lifecycle_enemy_hp_covers_all_finite_continuations_and_leaves_ordinary_unchanged() {
        use crate::powers::SlotWire;

        // Ordinary monster: pending == 0 and no continuation.
        let mut ordinary = HotState::at_defaults();
        assert!(ordinary.fanouts.set_ascension(10));
        ordinary
            .monsters_mut()
            .push(HotMonster::new(MonsterKind::Mawler, 120));
        assert_eq!(pending_lifecycle_enemy_hp(&ordinary), 0);
        assert_eq!(lifecycle_enemy_hp(&ordinary), 120);
        assert!(!has_pending_death_continuation(&ordinary));

        // Gremlin Merc before vs after Surprise pair spawns.
        let mut merc = HotState::at_defaults();
        assert!(merc.fanouts.set_ascension(10));
        merc.monsters_mut()
            .push(HotMonster::new(MonsterKind::GremlinMerc, 49));
        let pair_hp = band_midpoint_hp(&merc, MonsterKind::FatGremlin)
            + band_midpoint_hp(&merc, MonsterKind::SneakyGremlin);
        assert!(pair_hp > 0);
        assert_eq!(pending_lifecycle_enemy_hp(&merc), pair_hp);
        assert!(has_pending_death_continuation(&merc));
        merc.monsters_mut()[0].hp = 0;
        merc.monsters_mut()
            .push(HotMonster::new(MonsterKind::FatGremlin, 13));
        merc.monsters_mut()
            .push(HotMonster::new(MonsterKind::SneakyGremlin, 12));
        assert_eq!(pending_lifecycle_enemy_hp(&merc), 0);
        assert!(!has_pending_death_continuation(&merc));

        // Axebot Stock 2 -> Stock 1 -> Stock 0.
        let mut axe = HotState::at_defaults();
        assert!(axe.fanouts.set_ascension(10));
        let mut m = HotMonster::new(MonsterKind::Axebot, 80);
        m.powers.set(PowerId::Stock, SlotWire::Int, 2);
        axe.monsters_mut().push(m);
        let base_axe = band_midpoint_hp(&axe, MonsterKind::Axebot);
        let bonus = crate::engine::monsters::AXEBOT_RESPAWN_HP_BONUS;
        assert_eq!(
            pending_lifecycle_enemy_hp(&axe),
            (base_axe + bonus) + (base_axe + 2 * bonus)
        );
        axe.monsters_mut()[0]
            .powers
            .set(PowerId::Stock, SlotWire::Int, 1);
        assert_eq!(pending_lifecycle_enemy_hp(&axe), base_axe + 2 * bonus);
        axe.monsters_mut()[0]
            .powers
            .set(PowerId::Stock, SlotWire::Int, 0);
        assert_eq!(pending_lifecycle_enemy_hp(&axe), 0);
        assert!(!has_pending_death_continuation(&axe));

        // Test Subject forms 0 -> dead revive window -> 1 -> 2.
        let mut ts = HotState::at_defaults();
        assert!(ts.fanouts.set_ascension(10));
        let mut boss = HotMonster::new(MonsterKind::TestSubject, 111);
        boss.powers.set(PowerId::Adaptable, SlotWire::Int, 1);
        ts.monsters_mut().push(boss);
        let f1 = crate::engine::monsters::test_subject_form_hp(&ts, 1).unwrap();
        let f2 = crate::engine::monsters::test_subject_form_hp(&ts, 2).unwrap();
        assert_eq!(lifecycle_enemy_hp(&ts), 111 + f1 + f2);
        // Dead revive window before RESPAWN_MOVE increments respawns: HP stays at f1 + f2.
        ts.monsters_mut()[0].hp = 0;
        assert_eq!(lifecycle_enemy_hp(&ts), f1 + f2);
        assert!(has_pending_death_continuation(&ts));
        // After RESPAWN_MOVE into Form 1: HP is still f1 + f2 (zero jump!).
        ts.monsters_mut()[0].hp = f1;
        assert!(ts.monsters_mut()[0].set_test_subject_respawns(1));
        assert_eq!(lifecycle_enemy_hp(&ts), f1 + f2);
        // After RESPAWN_MOVE into final Form 2: Adaptable cleared, pending == 0.
        ts.monsters_mut()[0].hp = f2;
        assert!(ts.monsters_mut()[0].set_test_subject_respawns(2));
        ts.monsters_mut()[0]
            .powers
            .set(PowerId::Adaptable, SlotWire::Int, 0);
        assert_eq!(pending_lifecycle_enemy_hp(&ts), 0);
        assert_eq!(lifecycle_enemy_hp(&ts), f2);
        assert!(!has_pending_death_continuation(&ts));

        // Waterfall Giant with SteamPressure: 0 extra HP, but continuation flag is true.
        let mut wf = HotState::at_defaults();
        assert!(wf.fanouts.set_ascension(10));
        let mut giant = HotMonster::new(MonsterKind::WaterfallGiant, 50);
        giant.powers.set(PowerId::SteamPressure, SlotWire::Int, 4);
        wf.monsters_mut().push(giant);
        assert_eq!(pending_lifecycle_enemy_hp(&wf), 0);
        assert!(has_pending_death_continuation(&wf));
    }
}

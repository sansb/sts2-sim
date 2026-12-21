//! The native facts the v0.114.0 lane-1 ports cite (shared damage path and
//! deaths), read back from their recordings.
//!
//! `tests/native/v0114_lane1/*.native.json` were recorded on the installed
//! v0.114.0 `sts2.dll` (SHA-256 `ae309f85…5310`) with the headless harness;
//! the README beside them says how. Each test here pins the fact a `///`
//! comment or unit test in `src/engine/` states, so a re-record that changes
//! it fails here first. The engine side of each fact is the unit test named
//! in its comment.
use serde_json::Value;
use std::path::Path;

fn recording(name: &str) -> Value {
    let path = format!(
        "{}/tests/native/v0114_lane1/{name}.native.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(recorded["build"], "v0.114.0");
    assert_eq!(
        recorded["dll_sha256"],
        "ae309f852fb69204a59c04b7b5af63acc839829c65c1349777621ce616e65310"
    );
    recorded
}

/// The snapshot after the scenario's last step.
fn last(recorded: &Value) -> &Value {
    let trace = recorded["runs"][0]["trace"].as_array().unwrap();
    &trace.last().unwrap()["snap"]
}

fn creature(snap: &Value, id: i64) -> Option<&Value> {
    snap["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|creature| creature["id"] == id)
}

/// `["dmg", receiver, dealer, blocked, unblocked, overkill, killed, props]`
/// rows of the last snapshot's history.
fn damage_rows(snap: &Value) -> Vec<Value> {
    snap["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row[0] == "dmg")
        .cloned()
        .collect()
}

fn row(
    receiver: i64,
    dealer: i64,
    blocked: i64,
    unblocked: i64,
    overkill: i64,
    killed: bool,
    props: &str,
) -> Value {
    serde_json::json!([
        "dmg", receiver, dealer, blocked, unblocked, overkill, killed, props
    ])
}

/// `damage::thorns_dead_receiver_while_combat_continues`: the receiver its
/// own retaliation killed takes the dry run's killed result, and the
/// corpse's second `Kill` runs no death walk (Gremlin Horn grants once).
#[test]
fn a_thorns_inferno_corpse_takes_the_dry_run_result() {
    for (name, overkill) in [
        ("v0114_thorns_inferno_strike", 3),
        ("v0114_thorns_inferno_twin_strike", 2),
        ("v0114_thorns_inferno_thunderclap", 1),
        ("v0114_thorns_inferno_strike_horn", 3),
    ] {
        let snap = last(&recording(name)).clone();
        assert!(
            creature(&snap, 1).is_none(),
            "{name}: the corpse left combat"
        );
        let rows = damage_rows(&snap);
        assert_eq!(
            rows[0],
            row(0, 1, 0, 2, 0, false, "Unpowered, SkipHurtAnim"),
            "{name}"
        );
        assert_eq!(rows[1], row(1, 0, 0, 3, 3, true, "Unpowered"), "{name}");
        assert_eq!(rows[3], row(1, 0, 0, 3, overkill, true, "Move"), "{name}");
        assert_eq!(snap["hp"], 78, "{name}");
    }
    let horn = last(&recording("v0114_thorns_inferno_strike_horn")).clone();
    assert_eq!(horn["energy"], 3, "one Gremlin Horn grant");
}

/// `damage::a_thorns_retaliation_that_moves_the_receiver_commits_or_refuses`.
#[test]
fn a_moved_thorns_receiver_commits_the_stale_hit() {
    let live = last(&recording("v0114_thorns_inferno_strike_live")).clone();
    assert_eq!(creature(&live, 1).unwrap()["hp"], 8);
    assert_eq!(damage_rows(&live)[3], row(1, 0, 0, 6, 0, false, "Move"));
    for name in [
        "v0114_thorns_inferno_strike_survives",
        "v0114_thorns_inferno_strike_zero",
    ] {
        let snap = last(&recording(name)).clone();
        let receiver = creature(&snap, 1).expect("still in combat");
        assert_eq!(receiver["hp"], 0, "{name}");
        assert_eq!(receiver["dead"], true, "{name}");
        assert_eq!(
            receiver["powers"],
            serde_json::json!([["ThornsPower", 2]]),
            "{name}"
        );
        assert_eq!(
            damage_rows(&snap)[3],
            row(1, 0, 0, 6, 0, false, "Move"),
            "{name}"
        );
    }
}

/// `damage::an_inferno_killed_omnislice_target_sends_its_stale_spill`.
#[test]
fn an_inferno_killed_omnislice_target_spills_its_dry_run_total() {
    let snap = last(&recording("v0114_thorns_inferno_omnislice")).clone();
    let rows = damage_rows(&snap);
    assert_eq!(rows[3], row(1, 0, 0, 3, 5, true, "Move"));
    assert_eq!(rows[4], row(2, 0, 0, 8, 0, false, "Move"));
    assert_eq!(creature(&snap, 2).unwrap()["hp"], 6);
}

/// `damage::hard_to_kill_caps_hp_lost_after_block`.
#[test]
fn hard_to_kill_caps_the_hp_lost_after_block() {
    for (name, blocked, unblocked, block, hp) in [
        ("v0114_hard_to_kill_block_5", 5, 9, 0, 16),
        ("v0114_hard_to_kill_block_12", 10, 0, 2, 25),
    ] {
        let snap = last(&recording(name)).clone();
        let exo = creature(&snap, 1).unwrap();
        assert_eq!(
            (exo["block"].clone(), exo["hp"].clone()),
            (block.into(), hp.into()),
            "{name}"
        );
        assert_eq!(
            damage_rows(&snap)[0],
            row(1, 0, blocked, unblocked, 0, false, "Move"),
            "{name}"
        );
    }
}

/// `damage::monster_attack_player_positive_results_apply`: the player's
/// result before Osty's, and Paper Cuts on a Scroll killed during its own
/// attack (`damage::scroll_paper_cuts_respects_owner_and_player_lethal_boundaries`).
#[test]
fn the_players_result_walks_first_and_a_dead_scroll_still_cuts() {
    let necro = last(&recording("v0114_necro_scroll_paper_cuts")).clone();
    let rows = damage_rows(&necro);
    assert_eq!(rows[0], row(0, 2, 0, 12, 0, false, "Move"));
    assert_eq!(rows[1], row(4, 2, 0, 2, 12, true, "Move"));
    for name in [
        "v0114_necro_scroll_paper_cuts",
        "v0114_necro_scroll_control",
        "v0114_thorns_kills_scroll_mid_attack",
    ] {
        assert_eq!(
            last(&recording(name))["max_hp"],
            60,
            "{name}: three Paper Cuts"
        );
    }
    let thorns = last(&recording("v0114_thorns_kills_scroll_mid_attack")).clone();
    assert_eq!(
        damage_rows(&thorns)[0],
        row(2, 0, 0, 2, 3, true, "Unpowered, SkipHurtAnim")
    );
    let lone = last(&recording("v0114_thorns_kills_lone_scroll_mid_attack")).clone();
    assert_eq!(lone["over"], true);
    assert_eq!(lone["max_hp"], 64, "Paper Cuts as the combat ends");
}

/// `engine::tests::a_saved_dead_wuppy_summons_without_a_death`.
#[test]
fn a_saved_dead_wuppy_is_added_without_a_death() {
    let root = last(&recording("v0114_wuppy_saved_dead")).clone();
    let wuppy = creature(&root, 3).unwrap();
    assert_eq!(wuppy["name"], "WUPPY");
    assert_eq!(
        (wuppy["hp"].clone(), wuppy["dead"].clone()),
        (0.into(), true.into())
    );
    assert_eq!(
        wuppy["powers"],
        serde_json::json!([["WuppysLoyaltyPower", 1]])
    );
    assert_eq!(root["hand_costs"], serde_json::json!([3, 1, 1, 1, 1]));
}

/// `damage::unmovable_counts_a_two_gain_play_once`: Unmovable 2, Evil Eye's
/// two gains after an exhaust (16, 16), then Defend still doubles (10).
#[test]
fn unmovable_counts_distinct_card_plays() {
    let recorded = recording("v0114_unmovable_distinct_plays");
    let snap = last(&recorded);
    assert_eq!(snap["block"], 42);
    let gains: Vec<&Value> = snap["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row[0] == "BlockGainedEntry")
        .collect();
    let amounts: Vec<String> = gains
        .iter()
        .map(|row| row[1][2][1].as_str().unwrap().to_string())
        .collect();
    assert_eq!(amounts, ["16", "16", "10"]);
}

/// `damage::an_inferno_killed_thorns_receiver_earns_echoing_slash_a_wave`:
/// the second Toadpole (21 HP, 19 after Inferno 2) survives one 10-damage
/// wave, so the combat ending proves the corpse's killed row earned another.
#[test]
fn an_inferno_killed_thorns_receiver_earns_an_echoing_slash_wave() {
    let recorded = recording("v0114_thorns_inferno_echoing_slash");
    let root = &recorded["runs"][0]["trace"][0]["snap"];
    assert_eq!(creature(root, 2).unwrap()["hp"], 21);
    assert_eq!(root["damage_bases"]["Hand"][0], "10");
    let snap = last(&recorded);
    assert_eq!(snap["over"], true);
    assert_eq!(snap["hp"], 79, "one retaliation");
}

/// `osty_damage::pending_lethal_player_deals_no_necro_damage_and_counts_one_death`
/// and `damage::necro_mastery_after_pet_hp_lost_with_catalog`: WHIRL 7 kills
/// the player (2 HP) and Osty (1 HP); Necro Mastery's damage, dealt by the
/// dead player, does nothing, and Melancholy counts one death.
#[test]
fn a_pending_lethal_player_deals_no_necro_damage() {
    let recorded = recording("v0114_osty_pending_lethal");
    let root = &recorded["runs"][0]["trace"][0]["snap"];
    assert_eq!(root["pile_costs"]["Hand"][0], 3);
    let snap = last(&recorded);
    assert_eq!(snap["over"], true);
    let rows = damage_rows(snap);
    assert_eq!(
        rows,
        [
            row(0, 2, 0, 2, 4, true, "Move"),
            row(3, 2, 0, 1, 6, true, "Move")
        ]
    );
    for id in [1, 2] {
        assert_eq!(creature(snap, id).unwrap()["hp"], 1, "Toadpole {id}");
    }
    assert_eq!(snap["piles"]["DiscardPile"][0], "MELANCHOLY");
    assert_eq!(snap["pile_costs"]["DiscardPile"][0], 2);
}

fn zombie_recording(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/native")
        .join(format!("{name}.native.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

/// v0.114.0 un-killed 0-HP Thorns receiver (`ThornsReceiver::UnkilledZeroHp`):
/// pins all 6 headless-harness recordings (`v0114_thorns_zombie_*.native.json`)
/// and verifies that the Rust engine reproduces every single step — including
/// immediate win on last enemy, skipped `Twin Strike` hit 2, skipped `Thunderclap`
/// AoE, canonical boundary round-trip while `unkilled_zero_hp == true`, and
/// enemy-turn `PerformMove` cleanup for `SPIKEN`, `WHIRL`, and `Poison`/`Vulnerable`.
#[test]
fn unkilled_zero_hp_thorns_receiver_matches_native_across_turn_and_roundtrip() {
    use sts_sim::boundary::HotBoundary;
    use sts_sim::catalog::{CardIdentity, CatalogBuilder};
    use sts_sim::engine::{self, Action, SelectionRef};
    use sts_sim::hot::{HotCard, HotMonster, HotPile, HotState, MiseryToken, PileId};
    use sts_sim::ids::{CardId, MonsterKind, PowerId};
    use sts_sim::powers::SlotWire;

    let build_state = |m0: (i32, i32, i32),
                       m1: (i32, i32, i32),
                       poison_m0: i32,
                       vuln_m0: i32,
                       gremlin_horn: bool| {
        let mut builder = CatalogBuilder::new();
        let hand_ids = [
            CardId::Inferno,
            CardId::StrikeIronclad,
            CardId::TwinStrike,
            CardId::Thunderclap,
            CardId::DefendIronclad,
        ];
        let mut hand = Vec::new();
        for (uid, id) in hand_ids.into_iter().enumerate() {
            let atom = builder
                .intern(CardIdentity {
                    id,
                    upgrade: 0,
                    enchantment: None,
                })
                .unwrap();
            hand.push(HotCard {
                uid: uid as u32,
                atom,
                flags: 0,
            });
        }
        builder.intern_monster(MonsterKind::Toadpole).unwrap();
        let catalog = builder.build();

        let mut state = HotState::at_defaults();
        state.hp = 80;
        state.max_hp = 80;
        state.energy = 3;
        state.turn = 1;
        state.player_phase = 3;
        state.next_card_uid = 10;
        state.player_side_active = true;
        state.piles.set(PileId::Hand, HotPile::from_cards(hand));
        for (uid, (hp, thorns, loop_pos)) in [m0, m1].into_iter().enumerate() {
            let mut m = HotMonster::new(MonsterKind::Toadpole, hp);
            m.uid = uid as u32;
            m.slot = uid as i32;
            m.max_hp = 22 - uid as i32;
            m.loop_pos = loop_pos;
            if thorns > 0 {
                m.powers.set(PowerId::Thorns, SlotWire::Int, thorns);
            }
            if uid == 0 && poison_m0 > 0 {
                m.powers.set(PowerId::Poison, SlotWire::Int, poison_m0);
                m.poison_uid = 0;
                m.misery_debuff_order.push(MiseryToken::Poison);
            }
            if uid == 0 && vuln_m0 > 0 {
                m.powers.set(PowerId::Vuln, SlotWire::Int, vuln_m0);
                m.misery_debuff_order.push(MiseryToken::Vuln);
            }
            state.monsters_mut().push(m);
        }
        if poison_m0 > 0 {
            state.next_poison_uid = 1;
        }
        let mut doc = HotBoundary::try_to_canonical(&state, &catalog).unwrap();
        doc.player
            .insert("ascension".to_string(), serde_json::json!(0));
        if gremlin_horn {
            doc.player.insert(
                "relics_entering".to_string(),
                serde_json::json!(["RELIC.GREMLIN_HORN"]),
            );
            doc.player
                .insert("gremlin_horn".to_string(), serde_json::json!(true));
        }
        let catalog = HotBoundary::catalog_from_canonical(&doc).unwrap();
        let state = HotBoundary::from_canonical(&doc, &catalog).unwrap();
        (state, catalog)
    };

    let play = |uid: u32, target: Option<u8>| Action::Play {
        uid,
        target,
        selection: SelectionRef::NONE,
    };

    // 1. Last enemy (m0=10 HP Thorns 2, m1=4 HP -> Inferno kills m1, Strike makes m0 zombie -> over=true).
    {
        let rec = zombie_recording("v0114_thorns_zombie_last_enemy");
        let nat = last(&rec);
        assert_eq!(nat["over"], true);
        assert_eq!(nat["hp"], 78);
        let (mut state, catalog) = build_state((10, 2, 2), (4, 0, 1), 0, 0, false);
        state.powers.set(PowerId::Inferno, SlotWire::Int, 6);
        let mut events = Vec::new();
        let after =
            engine::apply_action_into(&state, &catalog, &play(1, Some(0)), &mut events).unwrap();
        assert!(after.history.over);
        assert_eq!(after.hp, 78);
        assert_eq!(after.monsters[0].hp, 0);
        assert_eq!(after.monsters[0].powers.value(PowerId::Thorns), 2);
        assert!(after.monsters[1].hp <= 0);
    }

    // 2. End turn with zombie intending SPIKEN (+ Gremlin Horn must NOT trigger),
    //    plus canonical boundary round-trip while unkilled_zero_hp is set.
    {
        let rec = zombie_recording("v0114_thorns_zombie_end_turn_spiken");
        let after_strike_nat = &rec["runs"][0]["trace"][2]["snap"];
        let after_end_nat = last(&rec);
        assert_eq!(after_strike_nat["energy"], 1, "Gremlin Horn must not fire");
        assert_eq!(after_end_nat["hp"], 70);
        assert_eq!(creature(after_end_nat, 1), None);
        assert_eq!(creature(after_end_nat, 2).unwrap()["hp"], 8);

        let (state, catalog) = build_state((10, 2, 2), (20, 0, 1), 0, 0, true);
        let mut events = Vec::new();
        let s1 = engine::apply_action_into(&state, &catalog, &play(0, None), &mut events).unwrap();
        let s2 = engine::apply_action_into(&s1, &catalog, &play(1, Some(0)), &mut events).unwrap();
        assert_eq!(s2.energy, 1, "Gremlin Horn must not fire");
        assert_eq!(s2.hp, 78);
        assert_eq!(s2.monsters[0].hp, 0);
        assert_eq!(s2.monsters[0].powers.value(PowerId::Thorns), 2);
        assert_eq!(s2.monsters[1].hp, 14);
        // Canonical boundary round-trip mid-turn while zombie is live!
        let doc = HotBoundary::try_to_canonical(&s2, &catalog).unwrap();
        assert_eq!(
            doc.monsters[0].get("unkilled_zero_hp"),
            Some(&serde_json::json!(true))
        );
        let rt_cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
        let rt_state = HotBoundary::from_canonical(&doc, &rt_cat).unwrap();
        engine::admit(&doc, &rt_state, &rt_cat).unwrap();
        assert_eq!(
            HotBoundary::try_to_canonical(&rt_state, &rt_cat).unwrap(),
            doc
        );

        let s3 =
            engine::apply_action_into(&rt_state, &rt_cat, &Action::EndTurn, &mut events).unwrap();
        assert_eq!(s3.hp, 70);
        assert_eq!(s3.monsters[0].hp, 0);
        assert_eq!(s3.monsters[0].powers.value(PowerId::Thorns), 0);
        assert_eq!(s3.monsters[1].hp, 8);
    }

    // 3. End turn with zombie intending WHIRL (attack must deal 0 damage).
    {
        let rec = zombie_recording("v0114_thorns_zombie_end_turn_whirl");
        let after_end_nat = last(&rec);
        assert_eq!(after_end_nat["hp"], 77);
        assert_eq!(creature(after_end_nat, 1).unwrap()["hp"], 8);
        assert_eq!(creature(after_end_nat, 2), None);

        let (state, catalog) = build_state((20, 0, 2), (10, 2, 1), 0, 0, false);
        let mut events = Vec::new();
        let s1 = engine::apply_action_into(&state, &catalog, &play(0, None), &mut events).unwrap();
        let s2 = engine::apply_action_into(&s1, &catalog, &play(1, Some(1)), &mut events).unwrap();
        let s3 = engine::apply_action_into(&s2, &catalog, &Action::EndTurn, &mut events).unwrap();
        assert_eq!(s3.hp, 77);
        assert_eq!(s3.monsters[0].hp, 8);
        assert_eq!(s3.monsters[0].powers.value(PowerId::Thorns), 2);
        assert_eq!(s3.monsters[1].hp, 0);
        assert_eq!(s3.monsters[1].powers.value(PowerId::Thorns), 0);
    }

    // 4. Twin Strike (hit 2 skipped on zombie) and Thunderclap (AoE skipped on zombie).
    {
        let rec_twin = zombie_recording("v0114_thorns_zombie_twin_strike");
        assert_eq!(last(&rec_twin)["hp"], 70);
        let (state, catalog) = build_state((10, 2, 2), (20, 0, 1), 0, 0, false);
        let mut events = Vec::new();
        let s1 = engine::apply_action_into(&state, &catalog, &play(0, None), &mut events).unwrap();
        let s2 = engine::apply_action_into(&s1, &catalog, &play(2, Some(0)), &mut events).unwrap();
        assert_eq!(
            s2.hp, 78,
            "Twin Strike hit 2 must skip zombie (no second Thorns)"
        );
        assert_eq!(s2.monsters[0].hp, 0);
        assert_eq!(s2.monsters[1].hp, 14);
        let s3 = engine::apply_action_into(&s2, &catalog, &Action::EndTurn, &mut events).unwrap();
        assert_eq!(s3.hp, 70);
        assert_eq!(s3.monsters[1].hp, 8);

        let rec_aoe = zombie_recording("v0114_thorns_zombie_aoe_after");
        assert_eq!(last(&rec_aoe)["hp"], 70);
        assert_eq!(creature(last(&rec_aoe), 2).unwrap()["hp"], 4);
        let s2_aoe =
            engine::apply_action_into(&s1, &catalog, &play(1, Some(0)), &mut events).unwrap();
        let s3_aoe =
            engine::apply_action_into(&s2_aoe, &catalog, &play(3, None), &mut events).unwrap();
        assert_eq!(s3_aoe.hp, 78, "Thunderclap must skip zombie");
        assert_eq!(s3_aoe.monsters[0].powers.value(PowerId::Vuln), 0);
        assert_eq!(s3_aoe.monsters[1].hp, 10);
        assert_eq!(s3_aoe.monsters[1].powers.value(PowerId::Vuln), 1);
        let s4_aoe =
            engine::apply_action_into(&s3_aoe, &catalog, &Action::EndTurn, &mut events).unwrap();
        assert_eq!(s4_aoe.hp, 70);
        assert_eq!(s4_aoe.monsters[1].hp, 4);
    }

    // 5. Poison + Vulnerable on zombie: Poison skips IsDead, PerformMove strips all powers.
    {
        let rec = zombie_recording("v0114_thorns_zombie_turn_end_powers");
        assert_eq!(last(&rec)["hp"], 70);
        assert_eq!(creature(last(&rec), 2).unwrap()["hp"], 8);

        let (state, catalog) = build_state((10, 2, 2), (20, 0, 1), 3, 2, false);
        let mut events = Vec::new();
        let s1 = engine::apply_action_into(&state, &catalog, &play(0, None), &mut events).unwrap();
        let s2 = engine::apply_action_into(&s1, &catalog, &play(1, Some(0)), &mut events).unwrap();
        assert_eq!(s2.monsters[0].hp, 0);
        assert_eq!(s2.monsters[0].powers.value(PowerId::Poison), 3);
        assert_eq!(s2.monsters[0].powers.value(PowerId::Vuln), 2);
        let s3 = engine::apply_action_into(&s2, &catalog, &Action::EndTurn, &mut events).unwrap();
        assert_eq!(s3.hp, 70);
        assert_eq!(s3.monsters[0].powers.value(PowerId::Poison), 0);
        assert_eq!(s3.monsters[0].powers.value(PowerId::Vuln), 0);
        assert_eq!(s3.monsters[0].powers.value(PowerId::Thorns), 0);
        assert_eq!(s3.monsters[1].hp, 8);
    }
}

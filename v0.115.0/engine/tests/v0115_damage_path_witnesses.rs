//! v0.115.0 lane A (#4726) native witnesses for the shared damage path,
//! recorded on the archived v0.115.0 `sts2.dll` (SHA-256 `370a9fc5…f76d`)
//! through `probe.py drive`. Spec:
//! `native/v0115_damage_path/v0115_damage_path.spec.json`; see that
//! directory's README.
//!
//! v0.115.0 `CreatureCmd/<Damage>d__13::MoveNext` (`0x457504`) calls
//! `GetDamageResults` again at IL_04b2, after `Hook.BeforeDamageReceived`
//! (IL_0424, Thorns) and before `ApplyDamageResults` (IL_04ce), so a Thorns
//! receiver takes the hit recomputed on its HP after the retaliation: a
//! zero, unkilled result on a corpse, an ordinary kill on a moved receiver.
//! v0.114.0's dry-run freeze (and its un-killed 0-HP receiver) is gone.

#[allow(dead_code)]
#[path = "../examples/composition_sweep/sweep.rs"]
mod sweep;

#[allow(dead_code)]
#[path = "native/replay.rs"]
mod replay;

use replay::{Powers, compare};
use serde_json::Value;

fn recording(name: &str) -> Value {
    let path = format!(
        "{}/tests/native/v0115_damage_path/{name}.native.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(recorded["build"], "v0.115.0");
    assert_eq!(
        recorded["dll_sha256"],
        "370a9fc5e3067839d4007b17d976cdb27a4f6ae9f9aa6714471c1ca5db77f76d"
    );
    recorded
}

macro_rules! rec {
    ($name:literal) => {
        include_str!(concat!("native/v0115_damage_path/", $name, ".native.json"))
    };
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

/// `["dmg", receiver, dealer, blocked, unblocked, overkill, killed, props]`.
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
    dealer: Option<i64>,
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

/// `damage::commit_thorns_dead_receiver_zero_result`: a receiver its own
/// Thorns retaliation killed (Inferno) takes the recomputed all-zero,
/// unkilled result, and its one death walk is Inferno's (one Gremlin Horn
/// grant). Unit tests: `damage::tests::thorns_inferno_killing_*_zero_result`.
#[test]
fn a_thorns_inferno_corpse_takes_a_zero_result() {
    for name in [
        "v0115_thorns_inferno_strike",
        "v0115_thorns_inferno_twin_strike",
        "v0115_thorns_inferno_thunderclap",
        "v0115_thorns_inferno_strike_horn",
    ] {
        let snap = last(&recording(name)).clone();
        assert!(
            creature(&snap, 1).is_none(),
            "{name}: the corpse left combat"
        );
        let rows = damage_rows(&snap);
        assert_eq!(
            rows[0],
            row(0, Some(1), 0, 2, 0, false, "Unpowered, SkipHurtAnim"),
            "{name}"
        );
        assert_eq!(
            rows[1],
            row(1, Some(0), 0, 3, 3, true, "Unpowered"),
            "{name}"
        );
        assert_eq!(rows[3], row(1, Some(0), 0, 0, 0, false, "Move"), "{name}");
        assert_eq!(snap["hp"], 78, "{name}");
    }
    let horn = last(&recording("v0115_thorns_inferno_strike_horn")).clone();
    assert_eq!(horn["energy"], 3, "one Gremlin Horn grant");
    let ends = last(&recording("v0115_thorns_inferno_strike_ends")).clone();
    assert_eq!(ends["over"], true);
}

/// `damage::tests::a_thorns_retaliation_that_moves_the_receiver_commits_the_recomputed_hit`:
/// Inferno moves the receiver (10 -> 4, 8 -> 2) and the Strike's 6 is
/// recomputed on that HP: an ordinary kill, the receiver leaves combat.
#[test]
fn a_moved_thorns_receiver_takes_the_recomputed_hit() {
    let live = last(&recording("v0115_thorns_inferno_strike_live")).clone();
    assert_eq!(creature(&live, 1).unwrap()["hp"], 8);
    assert_eq!(
        damage_rows(&live)[3],
        row(1, Some(0), 0, 6, 0, false, "Move")
    );
    for (name, unblocked, overkill) in [
        ("v0115_thorns_inferno_strike_survives", 4, 2),
        ("v0115_thorns_inferno_strike_zero", 2, 4),
    ] {
        let snap = last(&recording(name)).clone();
        assert!(creature(&snap, 1).is_none(), "{name}: killed");
        assert_eq!(
            damage_rows(&snap)[3],
            row(1, Some(0), 0, unblocked, overkill, true, "Move"),
            "{name}"
        );
    }
}

/// `damage::tests::an_inferno_killed_omnislice_target_still_sends_a_zero_spill`.
#[test]
fn an_inferno_killed_omnislice_target_spills_zero() {
    let snap = last(&recording("v0115_thorns_inferno_omnislice")).clone();
    let rows = damage_rows(&snap);
    assert_eq!(rows[3], row(1, Some(0), 0, 0, 0, false, "Move"));
    assert_eq!(rows[4], row(2, Some(0), 0, 0, 0, false, "Move"));
    assert_eq!(creature(&snap, 2).unwrap()["hp"], 14);
}

/// Echoing Slash: the receiver (3 HP, Thorns 1) is moved to 1 by Inferno 2
/// and killed by the recomputed 10, which earns the second wave that ends
/// the fight (the other Toadpole: 21 -> 19 -> 9 -> dead).
#[test]
fn an_inferno_moved_thorns_receiver_earns_an_echoing_slash_wave() {
    let recorded = recording("v0115_thorns_inferno_echoing_slash");
    let root = &recorded["runs"][0]["trace"][0]["snap"];
    assert_eq!(creature(root, 2).unwrap()["hp"], 21);
    let snap = last(&recorded);
    assert_eq!(snap["over"], true);
    assert_eq!(snap["hp"], 79, "one retaliation");
}

/// `damage::tests::a_player_thorns_retaliation_that_moves_the_player_commits_after_it`:
/// the player's Thorns 3 kills the 1-HP dealer (Explosive 5 hits the player
/// first), and the dealer's WHIRL 7 is then recomputed and committed in full.
#[test]
fn a_player_thorns_kill_lets_the_recomputed_attack_land() {
    let snap = last(&recording("v0115_player_thorns_explosive")).clone();
    assert_eq!(
        damage_rows(&snap),
        [
            row(2, Some(0), 0, 1, 2, true, "Unpowered, SkipHurtAnim"),
            row(0, None, 0, 5, 0, false, "Unpowered, SkipHurtAnim"),
            row(0, Some(2), 0, 7, 0, false, "Move"),
        ]
    );
    assert_eq!(snap["hp"], 68);
    // Beside Osty the recomputed 7 still routes through Osty's redirect.
    let osty = last(&recording("v0115_player_thorns_osty")).clone();
    assert_eq!(
        damage_rows(&osty),
        [
            row(2, Some(0), 0, 2, 1, true, "Unpowered, SkipHurtAnim"),
            row(0, Some(2), 0, 6, 0, false, "Move"),
            row(3, Some(2), 0, 1, 6, true, "Move"),
        ]
    );
    assert_eq!(osty["hp"], 74);
}

/// The Thorns-killed player's Thunderclap still lands on both Toadpoles
/// (`AttackCommand` gates only the attacker's death at a hit's head).
#[test]
fn a_thorns_killed_player_still_finishes_its_hit() {
    let snap = last(&recording("v0115_thorns_boot_dead_dealer")).clone();
    assert_eq!(snap["over"], true);
    assert_eq!(snap["hp"], 0);
    for id in [1, 2] {
        assert_eq!(creature(&snap, id).unwrap()["hp"], 15, "Toadpole {id}");
    }
}

const SUCK: Powers = Powers {
    player: &[],
    monster: &[("StrengthPower", "strength")],
};

/// v0.115.0 `SuckPower/<AfterAttack>d__6` (`0x39c280` IL_0092-IL_00bd,
/// predicate `<>c::<AfterAttack>b__6_0` `0x39c250`): a hit counts when the
/// player's own (non-pet) result lost HP. Osty's loss never counts.
#[test]
fn suck_counts_the_players_own_unblocked_loss() {
    for (name, strength) in [
        ("v0115_suck_osty_spills", 3),
        ("v0115_suck_osty_absorbs", 0),
        ("v0115_suck_osty_fully_blocked", 0),
        ("v0115_suck_no_osty_block", 3),
    ] {
        let snap = last(&recording(name)).clone();
        let stalker = creature(&snap, 1).unwrap();
        let native = stalker["powers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|power| power[0] == "StrengthPower")
            .map_or(0, |power| power[1].as_i64().unwrap());
        assert_eq!(native, strength, "{name}");
    }
}

#[test]
fn suck_osty_spills_matches_native() {
    compare(rec!("v0115_suck_osty_spills"), SUCK);
}

#[test]
fn suck_osty_absorbs_matches_native() {
    compare(rec!("v0115_suck_osty_absorbs"), SUCK);
}

#[test]
fn suck_osty_fully_blocked_matches_native() {
    compare(rec!("v0115_suck_osty_fully_blocked"), SUCK);
}

#[test]
fn suck_no_osty_block_matches_native() {
    compare(rec!("v0115_suck_no_osty_block"), SUCK);
}

/// v0.115.0 `TaintedPower/<BeforeSideTurnStart>d__5` (`0x39d344`): Tainted
/// still adds to the enemy's hit (15 + 3 = 18, 5 blocked) and is removed at
/// the player's next turn start (`turn::tainted_before_player_side_start`).
#[test]
fn tainted_matches_native() {
    // The crate's `EncounterId` names the game's `INFESTED_PRISMS_ELITE`
    // `INFESTED_PRISMS`.
    let recorded = rec!("v0115_tainted_prism").replace(
        "\"encounter\":\"INFESTED_PRISMS_ELITE\"",
        "\"encounter\":\"INFESTED_PRISMS\"",
    );
    let native = compare(
        &recorded,
        Powers {
            player: &[("TaintedPower", "tainted")],
            monster: &[],
        },
    );
    assert_eq!(native[0].player_powers, [3]);
    assert_eq!(native[1].player_powers, [0]);
    assert_eq!(native[1].hp, 65);
}

/// The v0.114.0 un-killed 0-HP receiver scenarios
/// (`v0114_thorns_zombie_*`, retired) re-recorded on v0.115.0: the Strike
/// that follows Inferno's move is recomputed and kills the receiver
/// outright, so it takes its death walk at once (Gremlin Horn grants), Twin
/// Strike's second hit and Thunderclap skip a removed corpse, and the end
/// turn is the survivor's alone. The engine is driven on the same states.
#[test]
fn a_thorns_receiver_moved_into_lethal_dies_on_the_recomputed_hit() {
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

    // 1. Last enemy: Inferno kills m1 (4 HP) and moves m0 to 4; the Strike kills m0.
    {
        let rec = recording("v0115_thorns_zombie_last_enemy");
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
        assert!(after.monsters[0].hp <= 0);
        assert!(after.monsters[1].hp <= 0);
    }

    // 2. End turn after the kill, with Gremlin Horn: the death walk grants.
    {
        let rec = recording("v0115_thorns_zombie_end_turn_spiken");
        let after_strike_nat = &rec["runs"][0]["trace"][2]["snap"];
        let after_end_nat = last(&rec);
        assert_eq!(after_strike_nat["energy"], 2, "Gremlin Horn grants");
        assert_eq!(
            after_strike_nat["rows"].as_array().unwrap()[3],
            row(1, Some(0), 0, 4, 2, true, "Move")
        );
        assert_eq!(after_end_nat["hp"], 70);
        assert_eq!(creature(after_end_nat, 1), None);
        assert_eq!(creature(after_end_nat, 2).unwrap()["hp"], 8);

        let (state, catalog) = build_state((10, 2, 2), (20, 0, 1), 0, 0, true);
        let mut events = Vec::new();
        let s1 = engine::apply_action_into(&state, &catalog, &play(0, None), &mut events).unwrap();
        let s2 = engine::apply_action_into(&s1, &catalog, &play(1, Some(0)), &mut events).unwrap();
        assert_eq!(s2.energy, 2, "Gremlin Horn grants");
        assert_eq!(s2.hp, 78);
        assert!(s2.monsters[0].hp <= 0);
        assert_eq!(s2.monsters[1].hp, 14);
        let doc = HotBoundary::try_to_canonical(&s2, &catalog).unwrap();
        let rt_cat = HotBoundary::catalog_from_canonical(&doc).unwrap();
        let rt_state = HotBoundary::from_canonical(&doc, &rt_cat).unwrap();
        engine::admit(&doc, &rt_state, &rt_cat).unwrap();
        let s3 =
            engine::apply_action_into(&rt_state, &rt_cat, &Action::EndTurn, &mut events).unwrap();
        assert_eq!(s3.hp, 70);
        assert_eq!(s3.monsters[1].hp, 8);
    }

    // 3. The killed receiver would have WHIRLed: only the survivor acts.
    {
        let rec = recording("v0115_thorns_zombie_end_turn_whirl");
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
        assert!(s3.monsters[1].hp <= 0);
    }

    // 4. Twin Strike (hit 2 skips the corpse) and Thunderclap (skips it).
    {
        let rec_twin = recording("v0115_thorns_zombie_twin_strike");
        assert_eq!(last(&rec_twin)["hp"], 70);
        let (state, catalog) = build_state((10, 2, 2), (20, 0, 1), 0, 0, false);
        let mut events = Vec::new();
        let s1 = engine::apply_action_into(&state, &catalog, &play(0, None), &mut events).unwrap();
        let s2 = engine::apply_action_into(&s1, &catalog, &play(2, Some(0)), &mut events).unwrap();
        assert_eq!(s2.hp, 78, "Twin Strike hit 2 skips the corpse");
        assert!(s2.monsters[0].hp <= 0);
        assert_eq!(s2.monsters[1].hp, 14);
        let s3 = engine::apply_action_into(&s2, &catalog, &Action::EndTurn, &mut events).unwrap();
        assert_eq!(s3.hp, 70);
        assert_eq!(s3.monsters[1].hp, 8);

        let rec_aoe = recording("v0115_thorns_zombie_aoe_after");
        assert_eq!(last(&rec_aoe)["hp"], 70);
        assert_eq!(creature(last(&rec_aoe), 2).unwrap()["hp"], 4);
        let s2_aoe =
            engine::apply_action_into(&s1, &catalog, &play(1, Some(0)), &mut events).unwrap();
        let s3_aoe =
            engine::apply_action_into(&s2_aoe, &catalog, &play(3, None), &mut events).unwrap();
        assert_eq!(s3_aoe.hp, 78, "Thunderclap skips the corpse");
        assert_eq!(s3_aoe.monsters[1].hp, 10);
        assert_eq!(s3_aoe.monsters[1].powers.value(PowerId::Vuln), 1);
        let s4_aoe =
            engine::apply_action_into(&s3_aoe, &catalog, &Action::EndTurn, &mut events).unwrap();
        assert_eq!(s4_aoe.hp, 70);
        assert_eq!(s4_aoe.monsters[1].hp, 4);
    }

    // 5. Poison and Vulnerable on the receiver: Vulnerable's 9 kills (overkill 5).
    {
        let rec = recording("v0115_thorns_zombie_turn_end_powers");
        let after_strike_nat = &rec["runs"][0]["trace"][2]["snap"];
        assert_eq!(
            after_strike_nat["rows"].as_array().unwrap()[3],
            row(1, Some(0), 0, 4, 5, true, "Move")
        );
        assert_eq!(last(&rec)["hp"], 70);
        assert_eq!(creature(last(&rec), 2).unwrap()["hp"], 8);

        let (state, catalog) = build_state((10, 2, 2), (20, 0, 1), 3, 2, false);
        let mut events = Vec::new();
        let s1 = engine::apply_action_into(&state, &catalog, &play(0, None), &mut events).unwrap();
        let s2 = engine::apply_action_into(&s1, &catalog, &play(1, Some(0)), &mut events).unwrap();
        assert!(s2.monsters[0].hp <= 0);
        assert_eq!(s2.monsters[0].powers.value(PowerId::Poison), 0);
        let s3 = engine::apply_action_into(&s2, &catalog, &Action::EndTurn, &mut events).unwrap();
        assert_eq!(s3.hp, 70);
        assert_eq!(s3.monsters[1].hp, 8);
    }
}

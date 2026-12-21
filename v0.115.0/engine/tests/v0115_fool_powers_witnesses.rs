//! v0.115.0 lane A (#4726) native witnesses for the Fool power rework,
//! recorded on the archived v0.115.0 `sts2.dll` through `probe.py drive`
//! (`build: v0.115.0`). Spec: `native/v0115_fool_powers/v0115_fool_powers.spec.json`;
//! see that directory's README.

#[allow(dead_code)]
#[path = "../examples/composition_sweep/sweep.rs"]
mod sweep;

#[allow(dead_code)]
#[path = "native/replay.rs"]
mod replay;

use replay::{Powers, compare};
use serde_json::Value;

macro_rules! rec {
    ($name:literal) => {
        include_str!(concat!("native/v0115_fool_powers/", $name, ".native.json"))
    };
}

const DISLIKE_YOU: Powers = Powers {
    player: &[],
    monster: &[("DislikeYouPower", "dislike_you")],
};
const SHOW_OFF: Powers = Powers {
    player: &[("AimPower", "aim")],
    monster: &[],
};

/// The engine's canonical player document after each scripted step, driven
/// the way `replay::views` drives it (which `compare` checks step by step).
fn engine_docs(recorded: &str) -> Vec<serde_json::Map<String, Value>> {
    use sts_sim::boundary::HotBoundary;
    use sts_sim::engine::{self, Action, SelectionRef};
    let recorded_json: Value = serde_json::from_str(recorded).unwrap();
    let (mut state, catalog) = replay::root(&recorded_json);
    let enemies: Vec<i64> = recorded_json["runs"][0]["trace"][0]["snap"]["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|creature| creature["name"] != "PLAYER" && creature["pet"] == false)
        .map(|creature| creature["id"].as_i64().unwrap())
        .collect();
    let player = |state: &sts_sim::hot::HotState| {
        let doc = HotBoundary::try_to_canonical(state, &catalog).unwrap();
        serde_json::to_value(&doc.player)
            .unwrap()
            .as_object()
            .cloned()
            .unwrap_or_default()
    };
    let mut docs = vec![player(&state)];
    for line in recorded_json["spec"]["script"].as_array().unwrap() {
        let action = match line[0].as_str().unwrap() {
            "play" => {
                let label = line[1].as_str().unwrap();
                let doc = HotBoundary::try_to_canonical(&state, &catalog).unwrap();
                let uid = doc.piles["hand"]
                    .iter()
                    .find(|card| card.id == label)
                    .and_then(|card| card.uid)
                    .unwrap() as u32;
                Action::Play {
                    uid,
                    target: line
                        .get(2)
                        .and_then(Value::as_i64)
                        .map(|id| enemies.iter().position(|enemy| *enemy == id).unwrap() as u8),
                    selection: SelectionRef::NONE,
                }
            }
            "end" => Action::EndTurn,
            _ => continue,
        };
        state = engine::apply_action(&state, &catalog, &action)
            .unwrap()
            .state;
        docs.push(player(&state));
    }
    docs
}

/// `fool_show_off`: the live instances' amounts.
fn engine_show_off(doc: &serde_json::Map<String, Value>) -> Vec<i64> {
    doc.get("fool_show_off")
        .and_then(Value::as_array)
        .map(|instances| {
            instances
                .iter()
                .map(|instance| instance[1].as_i64().unwrap())
                .collect()
        })
        .unwrap_or_default()
}

/// `fool_show_off_growth`: the grown cards' `IncreasedAim`.
fn engine_growth(doc: &serde_json::Map<String, Value>) -> Vec<i64> {
    doc.get("fool_show_off_growth")
        .and_then(Value::as_array)
        .map(|cards| cards.iter().map(|card| card[1].as_i64().unwrap()).collect())
        .unwrap_or_default()
}

/// The recording's own snapshot field, step by step (`root` first).
fn native(recorded: &str, pick: impl Fn(&Value) -> Value) -> Vec<Value> {
    let recorded: Value = serde_json::from_str(recorded).unwrap();
    recorded["runs"][0]["trace"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| pick(&entry["snap"]))
        .collect()
}

fn monster_power(snap: &Value, id: i64, class: &str) -> i64 {
    snap["creatures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|creature| creature["id"] == id)
        .and_then(|creature| {
            creature["powers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|power| power[0] == class)
                .map(|power| power[1].as_i64().unwrap())
        })
        .unwrap_or(0)
}

fn player_power(snap: &Value, class: &str) -> i64 {
    snap["powers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|power| power[0] == class)
        .map_or(0, |power| power[1].as_i64().unwrap())
}

fn show_off_aim(snap: &Value) -> Vec<i64> {
    ["Hand", "DrawPile", "DiscardPile", "ExhaustPile", "PlayPile"]
        .iter()
        .flat_map(|pile| snap["show_off_aim"][pile].as_array().unwrap().clone())
        .map(|aim| aim.as_i64().unwrap())
        .collect()
}

/// v0.115.0 deletes `DislikeYouPower::AfterSideTurnEnd`: Dislike You survives
/// the end turn, and the next arrow command at its owner (Quick Shot) is
/// multiplied (10 -> 15 through Curl Up's block) and then removes it (`<AfterAttack>d__8`
/// `0x38be38` IL_0024-IL_0035).
#[test]
fn native_dislike_you_persists_and_the_next_arrow_spends_it() {
    let recorded = rec!("v0115_dislike_you_next_turn_arrow");
    let dy = native(recorded, |snap| {
        monster_power(snap, 1, "DislikeYouPower").into()
    });
    assert_eq!(dy, [0, 50, 50, 0].map(Value::from));
    compare(recorded, DISLIKE_YOU);
}

/// `RainShot` `0x4e3120` IL_0266-IL_0271: Remove<DislikeYouPower> on the
/// primary target before the spill.
#[test]
fn native_rain_shot_removes_dislike_you() {
    let recorded = rec!("v0115_rain_shot_removes_dislike_you");
    let dy = native(recorded, |snap| {
        monster_power(snap, 1, "DislikeYouPower").into()
    });
    assert_eq!(dy, [0, 50, 0].map(Value::from));
    compare(recorded, DISLIKE_YOU);
}

/// v0.115.0 deletes `KiVersePower::AfterSideTurnEnd` (v0.114.0 `0xae81c`):
/// an unused Ki Verse survives the end turn and Wah Blast spends it next turn.
#[test]
fn native_ki_verse_survives_the_side_end() {
    let recorded = rec!("v0115_ki_verse_next_turn");
    let kv = native(recorded, |snap| player_power(snap, "KiVersePower").into());
    assert_eq!(kv, [0, 1, 1, 0].map(Value::from));
    compare(
        recorded,
        Powers {
            player: &[("KiVersePower", "ki_verse")],
            monster: &[],
        },
    );
}

/// Show Off latched by Quick Shot, bound by its attack; the kill grows the
/// card (Aim 5 -> 8) and the instance leaves (`<AfterDeath>d__14`
/// `0x399388` IL_0097-IL_00af).
#[test]
fn native_show_off_arrow_kill_grows_the_card() {
    let recorded = rec!("v0115_show_off_arrow_kill");
    let aim = native(recorded, |snap| show_off_aim(snap).into());
    assert_eq!(aim, [vec![5], vec![5], vec![8], vec![8]].map(Value::from));
    compare(recorded, SHOW_OFF);
    let docs = engine_docs(recorded);
    let show_off: Vec<_> = docs.iter().map(engine_show_off).collect();
    assert_eq!(show_off, [vec![], vec![3], vec![], vec![]]);
    assert_eq!(engine_growth(&docs[3]), [3]);
}

/// An arrow that does not kill: `<AfterAttack>d__15` (`0x3991c4`) removes
/// the instance, the card does not grow.
#[test]
fn native_show_off_arrow_without_a_kill_removes_it() {
    let recorded = rec!("v0115_show_off_arrow_no_kill");
    let so = native(recorded, |snap| player_power(snap, "ShowOffPower").into());
    assert_eq!(so, [0, 3, 0, 0].map(Value::from));
    let aim = native(recorded, |snap| show_off_aim(snap).into());
    assert!(aim.iter().all(|aim| *aim == Value::from(vec![5])));
    compare(recorded, SHOW_OFF);
    let docs = engine_docs(recorded);
    let show_off: Vec<_> = docs.iter().map(engine_show_off).collect();
    assert_eq!(show_off, [vec![], vec![3], vec![], vec![]]);
    assert!(docs.iter().all(|doc| engine_growth(doc).is_empty()));
}

/// No `ShowOffPower::AfterSideTurnEnd` in v0.115.0: an unused instance
/// survives the end turn.
#[test]
fn native_show_off_survives_the_side_end() {
    let recorded = rec!("v0115_show_off_persists");
    let so = native(recorded, |snap| player_power(snap, "ShowOffPower").into());
    assert_eq!(so, [0, 3, 3].map(Value::from));
    compare(recorded, SHOW_OFF);
    let docs = engine_docs(recorded);
    assert_eq!(engine_show_off(&docs[2]), [3]);
}

/// A Strike kill (no arrow, nothing latched) leaves Show Off and the card
/// alone.
#[test]
fn native_show_off_ignores_a_non_arrow_kill() {
    let recorded = rec!("v0115_show_off_strike_kill");
    let so = native(recorded, |snap| player_power(snap, "ShowOffPower").into());
    assert_eq!(so, [0, 3, 3, 3].map(Value::from));
    compare(recorded, SHOW_OFF);
    let docs = engine_docs(recorded);
    assert_eq!(engine_show_off(&docs[3]), [3]);
    assert!(engine_growth(&docs[3]).is_empty());
}

/// `CountsAsKill` (`0xb47cb`): a Minion (Fabricator's Zapbot) counts. The
/// Shot kills it and the card grows 5 -> 8.
///
/// Native-only: the engine's Fabricator opening turn summons a different
/// pair (Guardbot and Stabbot) from this root, so the replay cannot reach the
/// Zapbot. The engine side is `fool_powers::show_off_after_enemy_death`,
/// which excludes only illusions.
#[test]
fn native_show_off_minion_kill_counts() {
    let recorded = rec!("v0115_show_off_minion_kill");
    let zapbot_minion = native(recorded, |snap| {
        monster_power(snap, 2, "MinionPower").into()
    });
    assert_eq!(zapbot_minion[2], Value::from(1));
    let so = native(recorded, |snap| player_power(snap, "ShowOffPower").into());
    assert_eq!(so, [0, 0, 3, 0, 0].map(Value::from));
    let aim = native(recorded, |snap| show_off_aim(snap).into());
    // After Show Off (index 2) and after The Shot (index 3).
    assert_eq!(aim[2], Value::from(vec![5]));
    assert_eq!(aim[3], Value::from(vec![8]));
}

/// `CompostPower/<AfterDeath>d__8` (`0x38992c` IL_001d-IL_0025): no side
/// test, so Osty's death (Bone Shards, after Bodyguard summons it) grants 1
/// energy (8 - 1 + 1).
#[test]
fn native_compost_grants_on_osty_death() {
    let recorded = rec!("v0115_compost_osty_death");
    let energy = native(recorded, |snap| snap["energy"].clone());
    assert_eq!(energy, [9, 8, 8, 8].map(Value::from));
    compare(
        recorded,
        Powers {
            player: &[("CompostPower", "compost")],
            monster: &[],
        },
    );
}

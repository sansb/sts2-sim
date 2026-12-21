//! Per-relic witnesses for the post-fight projection (#4091).

use serde_json::{Value, json};

use super::*;
use crate::canonical::{CanonicalRngV2, STATE_SCHEMA_V2};

/// A won terminal state owning `relics`, with `fields` over the player.
fn terminal(relics: &[&str], fields: Value) -> CanonicalStateV2 {
    let mut player = serde_json::Map::new();
    player.insert("hp".into(), json!(50));
    player.insert("max_hp".into(), json!(80));
    player.insert("gold".into(), json!(99));
    player.insert("over".into(), json!(true));
    player.insert("relics_entering".into(), json!(relics));
    player.insert("potion_slots".into(), json!(["FIRE_POTION", null, null]));
    for (key, value) in fields.as_object().unwrap() {
        player.insert(key.clone(), value.clone());
    }
    let rng = COMBAT_STREAMS
        .iter()
        .enumerate()
        .map(|(index, (_, engine))| {
            let n = index as u64 + 1;
            (
                (*engine).to_string(),
                CanonicalRngV2 {
                    counter: 100 + n,
                    words: [n, n + 10, n + 20, u64::MAX - n],
                },
            )
        })
        .collect();
    CanonicalStateV2 {
        schema: STATE_SCHEMA_V2.to_string(),
        game_build: None,
        player: player.into_iter().collect(),
        monsters: Vec::new(),
        piles: Default::default(),
        rng,
        continuations: Vec::new(),
        refusal: None,
    }
}

/// A node-entry save holding `relics` (each `{id, props?}`) and `deck`.
fn save(relics: Value, deck: Value) -> String {
    let streams: Vec<String> = [
        "up_front",
        "shuffle",
        "unknown_map_point",
        "combat_card_generation",
        "combat_potion_generation",
        "combat_card_selection",
        "combat_energy_costs",
        "combat_targets",
        "monster_ai",
        "niche",
        "combat_orbs",
        "treasure_room_relics",
    ]
    .into_iter()
    .map(|name| format!(r#""{name}": {{"counter": 1, "s0": 1, "s1": 2, "s2": 3, "s3": 4}}"#))
    .collect();
    // Written by hand rather than through `Value`, which would sort the keys.
    format!(
        r#"{{
  "schema_version": 22,
  "players": [
    {{
      "current_hp": 70,
      "max_hp": 80,
      "gold": 10,
      "deck": {deck},
      "potions": [
        {{
          "id": "POTION.FIRE_POTION",
          "slot_index": 0
        }},
        {{
          "id": "POTION.BLOCK_POTION",
          "slot_index": 1
        }}
      ],
      "relics": {relics}
    }}
  ],
  "rng": {{
    "rngs": {{{streams}}},
    "seed": "TESTSEED"
  }},
  "acts": []
}}"#,
        deck = deck,
        relics = relics,
        streams = streams.join(", "),
    )
}

fn project(relics: &[&str], fields: Value, saved: Value) -> Result<Value, PostFightRefusal> {
    project_in(RoomType::Boss, relics, fields, saved, json!([]))
}

fn project_in(
    room: RoomType,
    relics: &[&str],
    fields: Value,
    saved: Value,
    deck: Value,
) -> Result<Value, PostFightRefusal> {
    let text = post_fight_save(&terminal(relics, fields), &save(saved, deck), room)?;
    Ok(serde_json::from_str(&text).unwrap())
}

fn player(projected: &Value) -> &Value {
    &projected["players"][0]
}

fn relic_props(projected: &Value, index: usize) -> &Value {
    &player(projected)["relics"][index]["props"]
}

fn ints(name: &str, value: i64) -> Value {
    json!({"ints": [{"name": name, "value": value}]})
}

#[test]
fn hp_gold_belt_and_streams_come_from_the_terminal_state() {
    let projected = project(&[], json!({}), json!([])).unwrap();
    let player = player(&projected);
    assert_eq!(player["current_hp"], 50);
    assert_eq!(player["max_hp"], 80);
    assert_eq!(player["gold"], 99);
    // The Block Potion was drunk; the Fire Potion keeps its row.
    assert_eq!(
        player["potions"],
        json!([{"id": "POTION.FIRE_POTION", "slot_index": 0}])
    );
    for (index, (save_key, _)) in COMBAT_STREAMS.iter().enumerate() {
        let n = index as u64 + 1;
        let stream = &projected["rng"]["rngs"][save_key];
        assert_eq!(stream["counter"], 100 + n, "{save_key}");
        assert_eq!(stream["s3"], json!(u64::MAX - n), "{save_key}");
    }
    // Run streams the fight does not own are untouched.
    assert_eq!(projected["rng"]["rngs"]["up_front"]["counter"], 1);
}

#[test]
fn a_potion_the_fight_added_gets_a_save_row() {
    let projected = project(
        &[],
        json!({"potion_slots": [null, "BLOCK_POTION", "SWIFT_POTION"]}),
        json!([]),
    )
    .unwrap();
    assert_eq!(
        player(&projected)["potions"],
        json!([
            {"id": "POTION.BLOCK_POTION", "slot_index": 1},
            {"id": "POTION.SWIFT_POTION", "slot_index": 2},
        ])
    );
}

#[test]
fn key_order_and_untouched_text_survive() {
    let text = post_fight_save(
        &terminal(&[], json!({})),
        &save(json!([]), json!([])),
        RoomType::Boss,
    )
    .unwrap();
    let keys: Vec<usize> = [
        "\"current_hp\"",
        "\"max_hp\"",
        "\"gold\"",
        "\"deck\"",
        "\"potions\"",
        "\"relics\"",
    ]
    .iter()
    .map(|key| text.find(key).unwrap())
    .collect();
    assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{text}");
    assert!(text.find("\"rngs\"").unwrap() < text.find("\"seed\"").unwrap());
    assert!(text.find("\"up_front\"").unwrap() < text.find("\"shuffle\"").unwrap());
    assert!(text.contains("\"schema_version\": 22,\n"));
}

#[test]
fn only_a_won_fight_projects() {
    let lost = terminal(&[], json!({"hp": 0}));
    let refusal = post_fight_save(&lost, &save(json!([]), json!([])), RoomType::Boss).unwrap_err();
    assert_eq!(refusal.class(), "not_won");
    let running = terminal(&[], json!({"over": false}));
    let refusal =
        post_fight_save(&running, &save(json!([]), json!([])), RoomType::Boss).unwrap_err();
    assert_eq!(refusal.class(), "not_won");
}

#[test]
fn the_terminal_state_must_hold_the_saves_relics() {
    let refusal =
        project(&["RELIC.ANCHOR"], json!({}), json!([{"id": "RELIC.VAJRA"}])).unwrap_err();
    assert_eq!(refusal, PostFightRefusal::RelicsDisagree);
}

#[test]
fn a_melted_relic_is_neither_owned_nor_written() {
    let melted = json!({"id": "RELIC.NUNCHAKU", "props": {
        "bools": [{"name": "IsWax", "value": true}, {"name": "IsMelted", "value": true}],
        "ints": [{"name": "AttacksPlayed", "value": 4}]}});
    let projected = project(&[], json!({}), json!([melted])).unwrap();
    assert_eq!(relic_props(&projected, 0), &melted["props"]);
}

/// The QGKT78ER4DY8 gauntlet's four relics (#4091), with the values the game
/// saved after the first boss.
#[test]
fn the_qgkt_counters_are_written_back() {
    let relics = [
        "RELIC.VENERABLE_TEA_SET",
        "RELIC.POLLINOUS_CORE",
        "RELIC.NUNCHAKU",
        "RELIC.TUNING_FORK",
    ];
    let projected = project(
        &relics,
        json!({"pollinous_core": 3, "nunchaku": 7, "tuning_fork_skills": 2}),
        json!([
            {"id": relics[0], "props": {"bools": [{"name": "GainEnergyInNextCombat", "value": true}]}},
            {"id": relics[1], "props": ints("TurnsSeen", 1)},
            {"id": relics[2], "props": ints("AttacksPlayed", 12)},
            {"id": relics[3], "props": ints("SkillsPlayed", 6)},
        ]),
    )
    .unwrap();
    assert_eq!(
        relic_props(&projected, 0),
        &json!({"bools": [{"name": "GainEnergyInNextCombat", "value": false}]})
    );
    assert_eq!(relic_props(&projected, 1), &ints("TurnsSeen", 3));
    // Native saved 27 (15 attacks); the engine's residue 7 gives the smallest
    // consistent count, 17, which every native reader reads alike.
    assert_eq!(relic_props(&projected, 2), &ints("AttacksPlayed", 17));
    assert_eq!(relic_props(&projected, 3), &ints("SkillsPlayed", 2));
}

#[test]
fn exact_counters_take_the_engine_value() {
    for (relic, property, field) in [
        ("RELIC.PEN_NIB", "AttacksPlayed", "pen_nib"),
        ("RELIC.HAPPY_FLOWER", "TurnsSeen", "flower"),
        ("RELIC.FAKE_HAPPY_FLOWER", "TurnsSeen", "fake_flower"),
        ("RELIC.PENDULUM", "TurnsSeen", "pendulum"),
        ("RELIC.GALACTIC_DUST", "StarsSpent", "galactic_dust"),
        ("RELIC.BONE_TEA", "CombatsLeft", "bone_tea_combats_left"),
        ("RELIC.EMBER_TEA", "CombatsLeft", "ember_tea_combats_left"),
        (
            "RELIC.TEA_OF_DISCOURTESY",
            "CombatsLeft",
            "tea_discourtesy_combats_left",
        ),
    ] {
        let projected = project(
            &[relic],
            json!({ field: 1 }),
            json!([{"id": relic, "props": ints(property, 2)}]),
        )
        .unwrap();
        assert_eq!(relic_props(&projected, 0), &ints(property, 1), "{relic}");
    }
}

#[test]
fn an_unseeded_counter_refuses() {
    let refusal = project(
        &["RELIC.PEN_NIB"],
        json!({}),
        json!([{"id": "RELIC.PEN_NIB", "props": ints("AttacksPlayed", 2)}]),
    )
    .unwrap_err();
    assert_eq!(refusal, PostFightRefusal::MalformedTerminal("pen_nib"));
}

#[test]
fn iron_club_advances_by_its_residue() {
    let projected = project(
        &["RELIC.IRON_CLUB"],
        json!({"iron_club_cards": 1}),
        json!([{"id": "RELIC.IRON_CLUB", "props": ints("CardsPlayed", 10)}]),
    )
    .unwrap();
    assert_eq!(relic_props(&projected, 0), &ints("CardsPlayed", 13));
}

#[test]
fn lizard_tail_and_the_fake_tea_set_are_flags() {
    let projected = project(
        &["RELIC.LIZARD_TAIL", "RELIC.FAKE_VENERABLE_TEA_SET"],
        json!({"lizard_tail_used": 1}),
        json!([
            {"id": "RELIC.LIZARD_TAIL", "props": {"bools": [{"name": "WasUsed", "value": false}]}},
            {"id": "RELIC.FAKE_VENERABLE_TEA_SET", "props": {"bools": [{"name": "GainEnergyInNextCombat", "value": true}]}},
        ]),
    )
    .unwrap();
    assert_eq!(relic_props(&projected, 0)["bools"][0]["value"], true);
    assert_eq!(relic_props(&projected, 1)["bools"][0]["value"], false);
}

#[test]
fn pumpkin_candle_burns_down_at_combat_end() {
    for (fight, saved) in [(2, 1), (0, 0)] {
        let projected = project(
            &["RELIC.PUMPKIN_CANDLE"],
            json!({ "pumpkin_candle_kindle_count": fight }),
            json!([{"id": "RELIC.PUMPKIN_CANDLE", "props": ints("KindleCount", 2)}]),
        )
        .unwrap();
        assert_eq!(relic_props(&projected, 0), &ints("KindleCount", saved));
    }
}

#[test]
fn joss_paper_omits_its_zero_counters() {
    let relic = "RELIC.JOSS_PAPER";
    let projected = project(
        &[relic],
        json!({"joss_paper_cards_exhausted": 0}),
        json!([{"id": relic, "props": {"ints": [
            {"name": "CardsExhausted", "value": 3},
            {"name": "EtherealCount", "value": 0}]}}]),
    )
    .unwrap();
    assert_eq!(player(&projected)["relics"][0], json!({"id": relic}));
    let projected = project(
        &[relic],
        json!({"joss_paper_cards_exhausted": 4}),
        json!([{"id": relic}]),
    )
    .unwrap();
    assert_eq!(relic_props(&projected, 0), &ints("CardsExhausted", 4));
}

#[test]
fn toy_box_counts_and_refuses_its_melt() {
    let relic = "RELIC.TOY_BOX";
    let saved = |seen| json!([{"id": relic, "props": ints("CombatsSeen", seen)}]);
    let projected = project(&[relic], json!({}), saved(3)).unwrap();
    assert_eq!(relic_props(&projected, 0), &ints("CombatsSeen", 4));
    assert_eq!(
        project(&[relic], json!({}), saved(5)).unwrap_err().class(),
        "post_fight_unmodeled"
    );
    // Used up: 15 combats is every relic melted.
    let projected = project(&[relic], json!({}), saved(15)).unwrap();
    assert_eq!(relic_props(&projected, 0), &ints("CombatsSeen", 15));
}

#[test]
fn fishing_rod_counts_monster_rooms_only() {
    let relic = "RELIC.FISHING_ROD";
    let saved = |seen| json!([{"id": relic, "props": ints("CombatsSeen", seen)}]);
    let run = |room, seen| project_in(room, &[relic], json!({}), saved(seen), json!([]));
    assert_eq!(
        relic_props(&run(RoomType::Monster, 0).unwrap(), 0),
        &ints("CombatsSeen", 1)
    );
    assert_eq!(
        relic_props(&run(RoomType::Boss, 0).unwrap(), 0),
        &ints("CombatsSeen", 0)
    );
    assert_eq!(
        run(RoomType::Monster, 2).unwrap_err().class(),
        "post_fight_unmodeled"
    );
}

#[test]
fn wongos_ticket_counts_every_combat() {
    let relic = "RELIC.WONGOS_MYSTERY_TICKET";
    let projected = project(
        &[relic],
        json!({}),
        json!([{"id": relic, "props": {
            "bools": [{"name": "GaveRelic", "value": false}],
            "ints": [{"name": "CombatsFinished", "value": 2}]}}]),
    )
    .unwrap();
    assert_eq!(
        relic_props(&projected, 0)["ints"],
        ints("CombatsFinished", 3)["ints"]
    );
    assert_eq!(relic_props(&projected, 0)["bools"][0]["value"], false);
}

#[test]
fn sword_of_stone_and_war_hammer_act_after_elites() {
    let stone = "RELIC.SWORD_OF_STONE";
    let saved = |n| json!([{"id": stone, "props": ints("ElitesDefeated", n)}]);
    let run = |room, n| project_in(room, &[stone], json!({}), saved(n), json!([]));
    assert_eq!(
        relic_props(&run(RoomType::Elite, 2).unwrap(), 0),
        &ints("ElitesDefeated", 3)
    );
    assert_eq!(
        relic_props(&run(RoomType::Boss, 2).unwrap(), 0),
        &ints("ElitesDefeated", 2)
    );
    assert_eq!(
        run(RoomType::Elite, 4).unwrap_err().class(),
        "post_fight_unmodeled"
    );

    let hammer = "RELIC.WAR_HAMMER";
    let run = |room| {
        project_in(
            room,
            &[hammer],
            json!({}),
            json!([{"id": hammer}]),
            json!([]),
        )
    };
    assert!(run(RoomType::Boss).is_ok());
    assert_eq!(
        run(RoomType::Elite).unwrap_err().class(),
        "post_fight_unmodeled"
    );
}

fn hp_after(relics: &[&str], hp: i64, max_hp: i64) -> (Value, Value) {
    let saved: Vec<Value> = relics.iter().map(|id| json!({"id": id})).collect();
    let projected = project(relics, json!({"hp": hp, "max_hp": max_hp}), json!(saved)).unwrap();
    let player = player(&projected);
    (player["current_hp"].clone(), player["max_hp"].clone())
}

#[test]
fn the_blood_relics_heal_after_victory_capped_at_max() {
    assert_eq!(
        hp_after(&["RELIC.BURNING_BLOOD"], 50, 80),
        (json!(56), json!(80))
    );
    assert_eq!(
        hp_after(&["RELIC.BLACK_BLOOD"], 50, 80),
        (json!(62), json!(80))
    );
    assert_eq!(
        hp_after(&["RELIC.BLACK_BLOOD"], 75, 80),
        (json!(80), json!(80))
    );
}

#[test]
fn meat_on_the_bone_heals_at_or_below_half() {
    assert_eq!(
        hp_after(&["RELIC.MEAT_ON_THE_BONE"], 40, 81),
        (json!(52), json!(81))
    );
    assert_eq!(
        hp_after(&["RELIC.MEAT_ON_THE_BONE"], 41, 81),
        (json!(41), json!(81))
    );
    // Then Burning Blood, after it.
    assert_eq!(
        hp_after(&["RELIC.BURNING_BLOOD", "RELIC.MEAT_ON_THE_BONE"], 40, 80),
        (json!(58), json!(80))
    );
}

#[test]
fn chosen_cheese_runs_before_meat_on_the_bone_reads_hp() {
    assert_eq!(
        hp_after(&["RELIC.CHOSEN_CHEESE"], 50, 80),
        (json!(51), json!(81))
    );
    // `AfterCombatEnd` comes first: 41/81 is above half, so Meat does not
    // heal. Applied the other way round, 40/80 would heal to 52 first.
    assert_eq!(
        hp_after(&["RELIC.MEAT_ON_THE_BONE", "RELIC.CHOSEN_CHEESE"], 40, 80),
        (json!(41), json!(81))
    );
}

#[test]
fn a_property_with_an_unread_writer_refuses() {
    let refusal = project(
        &["RELIC.LAVA_LAMP"],
        json!({}),
        json!([{"id": "RELIC.LAVA_LAMP", "props": {"bools": [{"name": "TookDamageThisCombat", "value": false}]}}]),
    )
    .unwrap_err();
    assert_eq!(refusal.class(), "unprojected_property");
}

#[test]
fn fight_invariant_properties_are_kept() {
    let relic = "RELIC.SILVER_CRUCIBLE";
    let props = json!({"ints": [{"name": "TimesUsed", "value": 3}, {"name": "TreasureRoomsEntered", "value": 4}]});
    let projected = project(&[relic], json!({}), json!([{"id": relic, "props": props}])).unwrap();
    assert_eq!(relic_props(&projected, 0), &props);
}

#[test]
fn deck_writers_refuse() {
    let guilty = json!([{"id": "CARD.GUILTY"}]);
    let refusal = project_in(RoomType::Boss, &[], json!({}), json!([]), guilty).unwrap_err();
    assert_eq!(refusal.class(), "post_fight_unmodeled");
    let goopy = json!([{"id": "CARD.STRIKE_IRONCLAD", "enchantment": {"amount": 1, "id": "ENCHANTMENT.GOOPY"}}]);
    let refusal = project_in(RoomType::Boss, &[], json!({}), json!([]), goopy).unwrap_err();
    assert_eq!(refusal.class(), "post_fight_unmodeled");
    let refusal = project(&[], json!({"scythe_deck_growth": [[0, 3]]}), json!([])).unwrap_err();
    assert_eq!(refusal.class(), "post_fight_unmodeled");
    let refusal = project(&[], json!({"improvement": 1}), json!([])).unwrap_err();
    assert_eq!(refusal.class(), "post_fight_unmodeled");
}

#[test]
fn byrdpip_swoops_played_advances_and_caps_at_six() {
    let relic = "RELIC.BYRDPIP";
    // Omitted at entry (0 default), 0 played -> still omitted.
    let zero = project(&[relic], json!({}), json!([{"id": relic}])).unwrap();
    assert_eq!(zero["players"][0]["relics"][0].get("props"), None);
    // Omitted at entry, 2 played -> writes 2.
    let two = project(
        &[relic],
        json!({"byrdpip_swoops_played": 2}),
        json!([{"id": relic}]),
    )
    .unwrap();
    assert_eq!(
        relic_props(&two, 0),
        &json!({"ints": [{"name": "SwoopsPlayed", "value": 2}]})
    );
    // Saved 4 + played 5 -> capped at 6.
    let capped = project(
        &[relic],
        json!({"byrdpip_swoops_played": 5}),
        json!([{"id": relic, "props": {"ints": [{"name": "SwoopsPlayed", "value": 4}]}}]),
    )
    .unwrap();
    assert_eq!(
        relic_props(&capped, 0),
        &json!({"ints": [{"name": "SwoopsPlayed", "value": 6}]})
    );
    // Saved 6 + played 1 -> stays 6.
    let full = project(
        &[relic],
        json!({"byrdpip_swoops_played": 1}),
        json!([{"id": relic, "props": {"ints": [{"name": "SwoopsPlayed", "value": 6}]}}]),
    )
    .unwrap();
    assert_eq!(
        relic_props(&full, 0),
        &json!({"ints": [{"name": "SwoopsPlayed", "value": 6}]})
    );
}

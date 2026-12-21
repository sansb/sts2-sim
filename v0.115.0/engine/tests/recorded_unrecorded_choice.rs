//! #4281: a choice the capture did not record (e.g. played through
//! `AutopilotMod`'s `PlannedSelector` on `CardSelectorStack.LocalSelector`,
//! which skips `PlayerChoiceSynchronizer::SyncLocalChoice`) is read from the
//! paused action's completed-action checkpoint
//! (`recorded::unrecorded_choice_answers`).

use serde_json::{Value, json};
use sts_sim::canonical::CanonicalStateV2;
use sts_sim::exact_solve_v1::{ExactSolveActionV1, ExactSolveSelectionV1};
use sts_sim::recorded::{self, RecordedOptions};
use sts_sim::rng::Xoshiro256StarStar;

const SHUFFLE_WORDS: [u64; 4] = [
    14118584688975139523,
    5690387697838979155,
    7833465613803712846,
    11750194295494494842,
];

/// Build a canonical v0.115.0 fight whose Hand holds `hand_ids` (uids
/// `0..hand_ids.len()`), Draw is empty, and one Toadpole starts at `monster_hp`.
fn fight_entry(hand_ids: &[&str], monster_hp: i64, wuppy: Option<[i64; 2]>) -> CanonicalStateV2 {
    let hand: Vec<Value> = hand_ids
        .iter()
        .enumerate()
        .map(|(uid, id)| json!({"id": id, "uid": uid, "upgrade": 0}))
        .collect();
    let mut relics = vec!["RELIC.BURNING_BLOOD"];
    if wuppy.is_some() {
        relics.push("RELIC.WUPPY");
    }
    let mut player = json!({
        "cards_drawn_combat": hand_ids.len(),
        "gold": 99,
        "hp": 68,
        "inky_attack_damage": 0,
        "max_hp": 80,
        "next_card_uid": hand_ids.len(),
        "player_phase": 3,
        "ps_strikes": hand_ids.iter().filter(|&&id| id == "STRIKE_IRONCLAD").count(),
        "regalite_block_amount": 4,
        "relics_entering": relics,
        "reward_card_pool": "Ironclad",
        "reward_card_rarity_odds": "RegularEncounter",
    });
    if let Some([hp, max_hp]) = wuppy {
        player["wuppy"] = json!([hp, max_hp]);
    }
    let doc = json!({
        "game_build": "v0.115.0",
        "monsters": [{
            "hp": monster_hp,
            "kind": "TOADPOLE",
            "loop_pos": 2,
            "max_hp": monster_hp,
        }],
        "piles": {
            "discard": [],
            "draw": [],
            "hand": hand,
        },
        "player": player,
        "rng": {
            "ai": {"counter": 0, "words": [1511027600742093213u64, 16251170903561519497u64, 12348828721540227439u64, 15862077661637937000u64]},
            "combat_orbs": {"counter": 0, "words": [16452943454101452638u64, 5525124908612069843u64, 10373153506651793454u64, 1658981437511799834u64]},
            "energy_costs": {"counter": 0, "words": [8094771566706114574u64, 10753743034168667217u64, 9632650723074124962u64, 559159816671775524u64]},
            "generation": {"counter": 0, "words": [12227643034331527504u64, 15435788670216592397u64, 10853771780815554458u64, 2728473906158725665u64]},
            "niche": {"counter": 2, "words": [4858694066161000806u64, 1694859406351784433u64, 15951007701312378353u64, 1312339868190625827u64]},
            "potion_generation": {"counter": 0, "words": [10393160305098529657u64, 7718541581003256493u64, 15123970454127270348u64, 10495919820082714198u64]},
            "rng": {"counter": 9, "words": SHUFFLE_WORDS},
            "sel": {"counter": 0, "words": [7557399763150217568u64, 14092847658624760256u64, 1697317569859099328u64, 6227991489106853527u64]},
            "targets": {"counter": 0, "words": [8434190451361578055u64, 17923574036259276623u64, 4644508695626405717u64, 9632872944875350050u64]},
        },
        "schema": "sts-sim-canonical-v2",
    });
    serde_json::from_value(doc).unwrap()
}

/// Build a master deck whose `SHUFFLE_WORDS` combat-start shuffle produces
/// `hand_ids` in exact order (`combat_card_index == uid`).
fn master_deck_for_deal(hand_ids: &[&str]) -> Vec<Value> {
    let mut rows: Vec<usize> = (0..hand_ids.len()).collect();
    let mut rng = Xoshiro256StarStar {
        words: SHUFFLE_WORDS,
        counter: 0,
    };
    rng.shuffle(&mut rows).unwrap();
    let mut deck = vec![Value::Null; hand_ids.len()];
    for (combat_idx, &master_row) in rows.iter().enumerate() {
        deck[master_row] = json!({
            "id": format!("CARD.{}", hand_ids[combat_idx]),
            "upgrade_level": 0,
        });
    }
    deck
}

fn native_card(id: &str) -> Value {
    json!({"card": {"id": id, "upgrade_level": 0, "enchantment": null}})
}

fn play_event(combat_card_index: u32, card_id: &str, target_id: Option<u32>) -> Value {
    json!({
        "event_type": "GameAction",
        "player_id": 1,
        "action": {
            "type": "NetPlayCardAction",
            "combat_card_index": combat_card_index,
            "card_id": card_id,
            "target_id": target_id,
        }
    })
}

fn resume_event(action_id: u32) -> Value {
    json!({"event_type": "ResumeAction", "action_id": action_id})
}

#[allow(clippy::too_many_arguments)]
fn checkpoint_row(
    context: &str,
    player_hp: i64,
    energy: i64,
    monster_hp: i64,
    monster_max_hp: i64,
    hand: &[&str],
    discard: &[&str],
    exhaust: &[&str],
    extra_creatures: &[Value],
) -> Value {
    let mut creatures = vec![
        json!({"player_id": 1, "monster_id": null, "current_hp": player_hp, "max_hp": 80, "block": 0}),
        json!({"player_id": null, "monster_id": "TOADPOLE", "current_hp": monster_hp, "max_hp": monster_max_hp, "block": 0}),
    ];
    creatures.extend_from_slice(extra_creatures);
    json!({
        "context": context,
        "full_state": {
            "creatures": creatures,
            "players": [{
                "energy": energy,
                "turn_number": 1,
                "piles": [
                    {"pile_type": "Draw", "cards": []},
                    {"pile_type": "Hand", "cards": hand.iter().map(|id| native_card(id)).collect::<Vec<_>>()},
                    {"pile_type": "Discard", "cards": discard.iter().map(|id| native_card(id)).collect::<Vec<_>>()},
                    {"pile_type": "Exhaust", "cards": exhaust.iter().map(|id| native_card(id)).collect::<Vec<_>>()},
                ],
            }],
        }
    })
}

fn replay_doc(hand_ids: &[&str], events: Vec<Value>, checksums: Vec<Value>) -> Value {
    json!({
        "version": "v0.115.0",
        "run": {
            "rng": {
                "seed": "TESTSEED",
                "states": {"Shuffle": SHUFFLE_WORDS},
                "counters": {"Shuffle": 0},
            },
            "players": [{"deck": master_deck_for_deal(hand_ids)}],
        },
        "events": events,
        "checksums": checksums,
    })
}

#[test]
fn brand_unrecorded_hand_choice_is_read_from_checkpoint_with_relic_pet() {
    let hand = ["BRAND", "STRIKE_IRONCLAD", "DEFEND_IRONCLAD"];
    let entry = fight_entry(&hand, 7, None);
    let pet = json!({"player_id": null, "monster_id": "PAELS_LEGION", "current_hp": 9999, "max_hp": 9999, "block": 0});
    let replay = replay_doc(
        &hand,
        vec![
            play_event(0, "BRAND", None),
            resume_event(10),
            play_event(1, "STRIKE_IRONCLAD", Some(1)),
        ],
        vec![
            // Brand costs 0, loses 1 HP (68 -> 67), exhausts DEFEND_IRONCLAD, grants +1 Strength.
            checkpoint_row(
                "finished action execution PlayCardAction card: CARD.BRAND (1) index: 0 targetid: ",
                67,
                3,
                7,
                7,
                &["STRIKE_IRONCLAD"],
                &["BRAND"],
                &["DEFEND_IRONCLAD"],
                &[pet],
            ),
        ],
    );

    let line = recorded::recorded_line(&entry, &replay).expect("Brand choice should recover");
    assert_eq!(
        line.actions,
        vec![
            ExactSolveActionV1::Play {
                uid: 0,
                target: None,
                selection: None,
            },
            ExactSolveActionV1::Select {
                answer: ExactSolveSelectionV1::OptionIndex { index: 1 },
            },
            ExactSolveActionV1::Play {
                uid: 1,
                target: Some(0),
                selection: None,
            },
        ]
    );
    assert_eq!(line.terminal["won"], true);
    assert_eq!(line.terminal["hp"], 67);
}

#[test]
fn burning_pact_play_carried_unrecorded_choice_is_read_from_checkpoint() {
    let hand = ["BURNING_PACT", "STRIKE_IRONCLAD", "DEFEND_IRONCLAD"];
    let entry = fight_entry(&hand, 6, None);
    let replay = replay_doc(
        &hand,
        vec![
            play_event(0, "BURNING_PACT", None),
            resume_event(10),
            play_event(1, "STRIKE_IRONCLAD", Some(1)),
        ],
        vec![checkpoint_row(
            "finished action execution PlayCardAction card: CARD.BURNING_PACT (1) index: 0 targetid: ",
            68,
            2,
            6,
            6,
            &["STRIKE_IRONCLAD"],
            &["BURNING_PACT"],
            &["DEFEND_IRONCLAD"],
            &[],
        )],
    );

    let line =
        recorded::recorded_line(&entry, &replay).expect("Burning Pact choice should recover");
    assert_eq!(
        line.actions,
        vec![
            ExactSolveActionV1::Play {
                uid: 0,
                target: None,
                selection: Some(2),
            },
            ExactSolveActionV1::Play {
                uid: 1,
                target: Some(0),
                selection: None,
            },
        ]
    );
    assert_eq!(line.terminal["won"], true);
}

#[test]
fn identical_cards_in_unrecorded_choice_are_settled_by_later_play() {
    // Two identical Strikes beside Brand. Both option_index 0 and
    // option_index 1 reach Brand's checkpoint; the subsequent play of the
    // surviving Strike (by its combat_card_index) settles which copy was
    // exhausted.
    let hand = [
        "BRAND",
        "STRIKE_IRONCLAD",
        "STRIKE_IRONCLAD",
        "POMMEL_STRIKE",
    ];
    let entry = fight_entry(&hand, 16, None);
    let make_replay = |played_strike_idx: u32| {
        replay_doc(
            &hand,
            vec![
                play_event(0, "BRAND", None),
                resume_event(10),
                play_event(played_strike_idx, "STRIKE_IRONCLAD", Some(1)),
                play_event(3, "POMMEL_STRIKE", Some(1)),
            ],
            vec![
                checkpoint_row(
                    "finished action execution PlayCardAction card: CARD.BRAND (1) index: 0 targetid: ",
                    67,
                    3,
                    16,
                    16,
                    &["STRIKE_IRONCLAD", "POMMEL_STRIKE"],
                    &["BRAND"],
                    &["STRIKE_IRONCLAD"],
                    &[],
                ),
                checkpoint_row(
                    &format!(
                        "finished action execution PlayCardAction card: CARD.STRIKE_IRONCLAD (2) index: {played_strike_idx} targetid: 1"
                    ),
                    67,
                    2,
                    9,
                    16,
                    &["POMMEL_STRIKE"],
                    &["BRAND", "STRIKE_IRONCLAD"],
                    &["STRIKE_IRONCLAD"],
                    &[],
                ),
            ],
        )
    };

    // Playing index 2 leaves uid 1 to be exhausted (option_index 0);
    // playing index 1 forces backtracking to option_index 1 (uid 2).
    let line_a = recorded::recorded_line(&entry, &make_replay(2)).expect("index 2 should settle");
    let line_b = recorded::recorded_line(&entry, &make_replay(1)).expect("index 1 should settle");
    assert_ne!(
        line_a.actions[1], line_b.actions[1],
        "distinct surviving Strikes must settle to distinct exhausted copies"
    );
    assert_eq!(line_a.terminal["won"], true);
    assert_eq!(line_b.terminal["won"], true);
}

#[test]
fn missing_and_unreachable_checkpoints_and_budget_refuse_by_name() {
    let hand = ["BRAND", "STRIKE_IRONCLAD", "DEFEND_IRONCLAD"];
    let entry = fight_entry(&hand, 7, None);
    let events = vec![
        play_event(0, "BRAND", None),
        resume_event(10),
        play_event(1, "STRIKE_IRONCLAD", Some(1)),
    ];

    // Missing checkpoint -> unrecorded_choice.
    let no_cs = replay_doc(&hand, events.clone(), vec![]);
    let err = recorded::recorded_line(&entry, &no_cs).unwrap_err();
    assert_eq!(err.check, "unrecorded_choice", "{err:?}");

    // Unreachable checkpoint -> unrecorded_choice naming "no offered answer".
    let bad_cs = replay_doc(
        &hand,
        events.clone(),
        vec![checkpoint_row(
            "finished action execution PlayCardAction card: CARD.BRAND (1) index: 0 targetid: ",
            67,
            3,
            7,
            7,
            &["NOT_A_CARD"],
            &["BRAND"],
            &["DEFEND_IRONCLAD"],
            &[],
        )],
    );
    let err = recorded::recorded_line(&entry, &bad_cs).unwrap_err();
    assert_eq!(err.check, "unrecorded_choice", "{err:?}");
    assert!(err.detail.contains("no offered answer"), "{err:?}");

    // Over answer budget -> selection_budget.
    let ok_cs = replay_doc(
        &hand,
        events,
        vec![checkpoint_row(
            "finished action execution PlayCardAction card: CARD.BRAND (1) index: 0 targetid: ",
            67,
            3,
            7,
            7,
            &["STRIKE_IRONCLAD"],
            &["BRAND"],
            &["DEFEND_IRONCLAD"],
            &[],
        )],
    );
    let err = recorded::recorded_line_with(
        &entry,
        &ok_cs,
        &RecordedOptions {
            max_selection_answers: Some(0),
        },
    )
    .unwrap_err();
    assert_eq!(err.check, "selection_budget", "{err:?}");
}

#[test]
fn wuppy_pet_in_checkpoint_is_compared_against_wuppy_slot() {
    let hand = ["BRAND", "STRIKE_IRONCLAD", "DEFEND_IRONCLAD"];
    let entry = fight_entry(&hand, 7, Some([15, 25]));
    let events = vec![
        play_event(0, "BRAND", None),
        resume_event(10),
        play_event(1, "STRIKE_IRONCLAD", Some(1)),
    ];

    let wuppy_ok = json!({"player_id": null, "monster_id": "WUPPY", "current_hp": 15, "max_hp": 25, "block": 0});
    let ok_replay = replay_doc(
        &hand,
        events.clone(),
        vec![checkpoint_row(
            "finished action execution PlayCardAction card: CARD.BRAND (1) index: 0 targetid: ",
            67,
            3,
            7,
            7,
            &["STRIKE_IRONCLAD"],
            &["BRAND"],
            &["DEFEND_IRONCLAD"],
            &[wuppy_ok],
        )],
    );
    let line = recorded::recorded_line(&entry, &ok_replay).expect("matching Wuppy should recover");
    assert_eq!(line.terminal["won"], true);

    let wuppy_wrong_hp = json!({"player_id": null, "monster_id": "WUPPY", "current_hp": 14, "max_hp": 25, "block": 0});
    let bad_replay = replay_doc(
        &hand,
        events,
        vec![checkpoint_row(
            "finished action execution PlayCardAction card: CARD.BRAND (1) index: 0 targetid: ",
            67,
            3,
            7,
            7,
            &["STRIKE_IRONCLAD"],
            &["BRAND"],
            &["DEFEND_IRONCLAD"],
            &[wuppy_wrong_hp],
        )],
    );
    let err = recorded::recorded_line(&entry, &bad_replay).unwrap_err();
    assert_eq!(err.check, "unrecorded_choice", "{err:?}");
}

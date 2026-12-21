//! The opening, measured against the oracle's own save-rooted document.
//!
//! # The comparison, and why it is stated this way
//!
//! Acceptance (a) for E4 is *"Rust's save-rooted canonical v2 document is
//! digest-identical to **Python's** save-rooted document on the same save"* —
//! never "equals the checked-in fixture", because the pinned
//! `fixtures/canonical_state_v2_ironclad_toadpoles.json` was rooted from a
//! hand-written entry dict rather than from a save
//! (`fixtures/entry_builder_v1.json`,
//! `cases[0].relation_to_the_pinned_canonical_fixture`).
//!
//! `fixtures/entry_builder_v1.json` records exactly that comparison: a
//! complete synthetic schema-20 save and the digest **Python's**
//! `start_from_save` roots it to. `PYTHON_SAVE_ROOTED` below is that document,
//! and every assertion here is against it rather than against a number typed
//! into a test.
//!
//! Nothing here registers a roster builder. `TOADPOLES` is
//! `encounters::weak::build_toadpoles`, landed by #2531's F1 lane and reached
//! through the generated `content_tables::ENCOUNTER_ROSTER_BUILDERS` and the
//! substring dispatch in [`super::roster`] — so this is the production path
//! end to end: save bytes in, canonical document out.
//!
//! # v0.113.0 re-baseline (#4181): which pins are still the oracle's
//!
//! Every digest and document here was printed by the frozen v0.111.0 Python
//! oracle on saves written by v0.111.0. The oracle cannot run at v0.113.0
//! (deleted, #2827 item F), so **every digest literal in this module that
//! moved for v0.113.0 is Rust-derived**, pending a v0.113.0 native
//! re-record; where a test's prose says "matches the oracle", read the
//! moved pin as Rust's. The 277 full literals (and four 8-hex prefixes) were re-pinned from
//! the old digest to the new one, and only after each digested document
//! was diffed field by field against the document the v0.111.0 crate
//! digests for the same test (both crates instrumented, outside the tree).
//! Every difference falls in one of these v0.113.0 causes and nothing else:
//!
//! * `game_build` is stamped `v0.114.0` (every document).
//! * The child-Rng `UnstableShuffle` (`ListExtensions::UnstableShuffle`
//!   `0x1287f0`: IL_000d `Rng::NextUnsignedLong` seeds `new Rng(ulong)`,
//!   Fisher-Yates on the child): the dealt order of `piles.hand`/`draw`
//!   (and the per-card `upgrade`, `uid`, `enchantment`, `physical_state`,
//!   `local_keywords` that follow a card into the hand), and the Shuffle
//!   stream (`rng.rng`) now one draw per shuffle. Witnessed independently of
//!   the crate: recomputing both rules in Python from the Toadpoles save
//!   alone, v0.111.0's parent-stream Fisher-Yates gives the old order at
//!   counter 9 and v0.113.0's child shuffle gives the new one at counter 1,
//!   each word for word equal to its crate's document. `python_save_rooted_toadpoles.json`
//!   and `cases[0].expected_entry_digest` carry that recomputed half.
//! * The same shuffle under `StableShuffle`: Stone Cracker's `Sel` draw
//!   (`rng.sel`) and Toolbox's colorless pick on `rng.generation` (49 draws
//!   to 1), and Slither copies the new deal puts in hand roll
//!   `rng.energy_costs`.
//! * New v0.113.0 content: `player.splash_unlock_epochs` gains the new
//!   epochs (e.g. 57 to 66), the Spectrum Shift colorless pool grows (50 to
//!   51; My Shinies joined `ColorlessCardPool`), and Toolbox's offered cards
//!   move with the pool. `GetDistinctForCombat` (`TakeRandom` ->
//!   `UnstableShuffle`) generates a different card for Crossbow and Vexing
//!   Puzzlebox, so an Ironclad Puzzlebox's `ps_strikes` moves with it.
//!
//! The non-digest pins that moved are commented at their sites, each with
//! its cause: the same deal (pile positions, uids, Hand order), the Stone
//! Cracker and Power Cell `Sel` draws, Jeweled Mask's
//! `SetToFreeThisCombat`, and Delicate Frond / Entropic Brew drawing the
//! player's `NonCombatGeneration` (`with_player_rng`).
//!
//! # v0.114.0 re-pins
//!
//! Most v0.114.0 pins moved by the `game_build` stamp alone. The first batch
//! was proven by stamping `v0.113.1` back in [`python_view`]; a second batch
//! (23 tests, plus Crossbow's digests, among them the tea sets, the pets, Bellows/Popper, Stone
//! Cracker, Blood Vial, Slither, the listener pools, the A7/A8 roots and
//! `cases[0].expected_entry_digest`) digests without `python_view`, and was
//! proven the same way at every `differential_digest` call in this module:
//! with the stamp put back, each such test passed against its old pin, and
//! each new pin is the same document's digest under the `v0.114.0` stamp.
//! The pins that moved for a content reason say so at their sites (Toolbox's
//! `total_floor`, the Fool's Big Hat Ethereal pool).

use serde_json::Value;

use crate::catalog::GameBuild;
use crate::entry::opening::refusal::OpeningRefusal;
use crate::entry::opening::{
    Opening, OpeningOptions, PreHook, build as build_opening, build_pre_hook,
};
use crate::entry::{EntryOutcome, EntryRequest, build as build_entry};

const FIXTURE: &str = include_str!("../../../fixtures/entry_builder_v1.json");

/// Python's save-rooted canonical v2 document for the fixture's Toadpoles
/// case, reproduced from the oracle rather than transcribed:
///
/// ```text
/// cd sim/v0.111.0/engine && python3.12 -c "
/// import json, sys; sys.path[:0] = ['tools', '../solver']
/// import project_state as projector, mcr_replay
/// case = json.load(open('fixtures/entry_builder_v1.json'))['cases'][0]
/// st = mcr_replay.start_from_save(case['save'], case['encounter_id'],
///                                 case['node_type'], build='v0.111.0')
/// doc = projector.project_state(st, game_build='v0.111.0')
/// print(projector.differential_digest(doc))
/// print(json.dumps(doc, sort_keys=True))"
/// ```
///
/// The first line is `cases[0].expected_entry_digest`, asserted below, so this
/// constant cannot drift from the fixture without a test going red.
const PYTHON_SAVE_ROOTED: &str =
    include_str!("../../../fixtures/python_save_rooted_toadpoles.json");

fn case() -> Value {
    serde_json::from_str::<Value>(FIXTURE).expect("the entry-builder fixture is JSON")["cases"]
        .as_array()
        .expect("the fixture carries cases")
        .iter()
        .find(|case| case["name"].as_str() == Some("ironclad_starter_vs_toadpoles"))
        .expect("the Toadpoles case")
        .clone()
}

fn oracle() -> Value {
    serde_json::from_str(PYTHON_SAVE_ROOTED).expect("the oracle document is JSON")
}

fn entry_facts(case: &Value) -> crate::entry::document::EntryDocument {
    let save = serde_json::to_string(&case["save"]).expect("the synthetic save serializes");
    match build_entry(&EntryRequest {
        input: crate::entry::EntryInput::Save(&save),
        encounter_id: case["encounter_id"].as_str(),
        node_type: case["node_type"].as_str(),
        game_build: GameBuild::V0_114_0,
        mcr_splice: false,
    }) {
        EntryOutcome::Built(entry) => *entry,
        outcome => panic!("the synthetic save builds its entry facts: {outcome:?}"),
    }
}

fn pre_hook(case: &Value) -> Result<PreHook, OpeningRefusal> {
    build_pre_hook(&entry_facts(case))
}

/// The frozen oracle's digest of an opening with combat-start pets (#3039).
///
/// The oracle never tracked native `CombatState._nextCreatureId`, which the
/// pets advance (`engine::seed_creature_uid_counter`), so the Rust document
/// carries one field it could not. Check that field, then digest the rest,
/// which is still the oracle's document byte for byte.
fn oracle_pet_digest(
    document: &crate::canonical::CanonicalStateV2,
    next_creature_uid: i64,
) -> String {
    let mut document = python_view(document);
    assert_eq!(
        document.player.remove("next_creature_uid"),
        Some(Value::from(next_creature_uid))
    );
    document.differential_digest()
}

/// The opening as the frozen oracle documents record it.
///
/// The oracle never carried the AfterEnergyReset ledger: its review root
/// stamped `after_energy_reset_order` onto the document afterwards (frozen
/// Python `rust_review._replay_opening`, deleted #2827). The opening emits
/// the ledger itself since #3687, so every oracle digest and document here
/// compares without it. [`open_with_reset_ledger`] is the unstripped opening,
/// and the tests that use it pin the ledger.
fn open(case: &Value) -> Result<Opening, OpeningRefusal> {
    let mut opening = open_with_reset_ledger(case)?;
    opening.document.player.remove("after_energy_reset_order");
    Ok(opening)
}

fn open_with_reset_ledger(case: &Value) -> Result<Opening, OpeningRefusal> {
    build_opening(&entry_facts(case), &OpeningOptions::default())
}

#[test]
fn the_checked_in_oracle_document_is_the_fixtures_own() {
    // The whole comparison rests on this constant being the oracle's answer
    // for this save, so it is checked against the digest the fixture records
    // rather than trusted.
    let document: crate::canonical::CanonicalStateV2 =
        serde_json::from_str(PYTHON_SAVE_ROOTED).expect("the oracle document parses as v2");
    assert_eq!(
        Value::from(document.differential_digest()),
        case()["expected_entry_digest"]
    );
}

#[test]
fn the_opening_shuffle_reproduces_the_oracles_pile_order() {
    // The oracle's post-deal document splits the shuffled pile across `hand`
    // and `draw`; concatenating them in `_ALL_CARD_PILES` order recovers it.
    let built = pre_hook(&case()).expect("the pre-hook opening builds");
    let oracle = oracle();
    let expected: Vec<&str> = oracle["piles"]["hand"]
        .as_array()
        .unwrap()
        .iter()
        .chain(oracle["piles"]["draw"].as_array().unwrap())
        .map(|card| card["id"].as_str().unwrap())
        .collect();
    let observed: Vec<&str> = built.document.piles["draw"]
        .iter()
        .map(|card| card.id.as_str())
        .collect();
    assert_eq!(observed, expected);
}

#[test]
fn creation_reproduces_the_oracles_roster_and_hp_rolls() {
    // Through the PRODUCTION registry: `TOADPOLES` is F1's
    // `encounters::weak::build_toadpoles`, reached by the substring dispatch.
    let built = pre_hook(&case()).expect("the pre-hook opening builds");
    let oracle = oracle();
    let observed = Value::Array(
        built
            .document
            .monsters
            .iter()
            .map(|monster| Value::Object(monster.clone().into_iter().collect()))
            .collect(),
    );
    assert_eq!(observed, oracle["monsters"]);
}

#[test]
fn the_opening_consumes_exactly_the_draws_the_oracle_does() {
    // I6, and the #2527 pre-splice net in miniature. The oracle's document is
    // post-deal, and the deal draws from an already-shuffled pile without
    // touching a stream, so every one of the nine must already agree here.
    let built = pre_hook(&case()).expect("the pre-hook opening builds");
    let oracle = oracle();
    let observed: Value = serde_json::to_value(&built.rng).expect("streams serialize");
    assert_eq!(observed, oracle["rng"]);
    // Named separately so a failure says which half moved: one `Shuffle`
    // draw for a ten-card deck, two `Niche` draws for a two-monster roster.
    // v0.113.0 (#4181): 9 -> 1, the child-Rng UnstableShuffle (`0x1287f0`
    // IL_000d) spends one parent draw whatever the pile length.
    assert_eq!(built.rng["rng"].counter, crate::rng::SHUFFLE_PARENT_DRAWS);
    assert_eq!(built.rng["niche"].counter, 2);
}

#[test]
fn every_player_field_the_opening_writes_agrees_with_the_oracle() {
    // The post-deal fields (`cards_drawn_combat`, `next_card_uid`,
    // `player_phase`) are the engine's and are absent here by construction;
    // everything else the opening computes is compared value for value, in
    // both directions, so a field this builder invents fails as loudly as one
    // it omits.
    const POST_DEAL: [&str; 3] = ["cards_drawn_combat", "next_card_uid", "player_phase"];
    let built = pre_hook(&case()).expect("the pre-hook opening builds");
    let oracle = oracle();
    let oracle_player = oracle["player"].as_object().expect("player");
    for (name, value) in oracle_player {
        if POST_DEAL.contains(&name.as_str()) {
            continue;
        }
        assert_eq!(
            built.document.player.get(name),
            Some(value),
            "player.{name} differs from the oracle"
        );
    }
    // Fields the opening writes that the frozen Python oracle document never
    // held: the AfterEnergyReset ledger's known-empty witness (#3687), and the
    // explicit empty-unlock-profile marker (`unlock_profile_recorded`) for
    // saves with `unlock_state.unlocked_epochs == []`. Pinned by value instead.
    const RUST_ONLY: [&str; 2] = ["after_energy_reset_order", "unlock_profile_recorded"];
    for key in RUST_ONLY {
        assert!(!oracle_player.contains_key(key));
    }
    assert_eq!(
        built.document.player.get("after_energy_reset_order"),
        Some(&Value::Array(Vec::new()))
    );
    assert_eq!(
        built.document.player.get("unlock_profile_recorded"),
        Some(&Value::Bool(true))
    );
    for name in built.document.player.keys() {
        assert!(
            oracle_player.contains_key(name)
                || POST_DEAL.contains(&name.as_str())
                || RUST_ONLY.contains(&name.as_str()),
            "player.{name} is written by the opening and absent from the oracle"
        );
    }
}

/// A save whose `unlock_state.unlocked_epochs` is explicitly recorded as `[]`
/// now carries `unlock_profile_recorded: true` and opens through the potion
/// belt boundary with the base (0-epoch) potion pool. Removing `unlock_state`
/// (an unrecorded profile), or loading the pre-marker oracle document directly,
/// still stops at the `fully_unlocked_potion_pool` boundary.
#[test]
fn the_post_deal_document_stops_at_the_existing_potion_belt_boundary() {
    let opened = open(&case()).expect("recorded empty unlock profile opens with base potion pool");
    assert_eq!(
        opened.document.player.get("unlock_profile_recorded"),
        Some(&Value::Bool(true))
    );

    let mut unrecorded = case();
    unrecorded["save"]["players"][0]
        .as_object_mut()
        .unwrap()
        .remove("unlock_state");
    let refusal = open(&unrecorded).unwrap_err();
    assert_eq!(refusal.class(), "boundary_unrepresentable");
    assert!(
        refusal.to_string().contains("fully_unlocked_potion_pool"),
        "{refusal}"
    );

    let oracle: crate::canonical::CanonicalStateV2 =
        serde_json::from_str(PYTHON_SAVE_ROOTED).expect("the oracle document parses as v2");
    let catalog =
        crate::boundary::HotBoundary::catalog_from_canonical(&oracle).expect("catalog builds");
    let oracle_refusal = crate::boundary::HotBoundary::from_canonical(&oracle, &catalog)
        .expect_err("the oracle's own document is refused by the same gate");
    assert!(
        format!("{oracle_refusal:?}").contains("fully_unlocked_potion_pool"),
        "{oracle_refusal:?}"
    );
}

// ---------------------------------------------------------------------------
// The high-tier review findings on #2544, each pinned against the oracle
// ---------------------------------------------------------------------------
//
// These four cases need a state the boundary actually admits, and the fixture
// save's materialised two-slot potion belt is the standing ceiling the test
// above pins. `max_potion_slot_count: 0` empties the belt without touching
// anything else in the save, and on that variant Rust and Python agree
// end to end — which is what makes the digests below a comparison and not a
// transcription. Every expected value here was printed by the oracle:
//
// ```text
// cd sim/v0.111.0/engine && python3.12 -c "
// import copy, json, sys; sys.path[:0] = ['tools', '../solver']
// import project_state as projector, mcr_replay
// case = [c for c in json.load(open('fixtures/entry_builder_v1.json'))['cases']
//         if c['name'] == 'ironclad_starter_vs_toadpoles'][0]
// save = copy.deepcopy(case['save'])
// save['players'][0]['max_potion_slot_count'] = 0
// # ... the per-case mutation named in each test ...
// st = mcr_replay.start_from_save(save, case['encounter_id'], case['node_type'],
//                                 build='v0.111.0')
// doc = projector.project_state(st, game_build='v0.111.0')
// print(projector.differential_digest(doc)); print(json.dumps(doc, sort_keys=True))"
// ```

/// The fixture case with an empty potion belt, so the opening reaches the
/// post-deal document instead of the potion-pool boundary ceiling.
fn empty_belt_case() -> Value {
    let mut case = case();
    case["save"]["players"][0]["max_potion_slot_count"] = Value::from(0);
    case
}

/// The oracle's digest for [`empty_belt_case`] untouched — the control the
/// three mutated cases below are read against.
const EMPTY_BELT_DIGEST: &str = "f969a3ca6f63b4f3dfee8b59d485e0c0dce58c03db5a105d8f3ef8b50d882947";

fn deck_row(case: &mut Value, row: Value) {
    case["save"]["players"][0]["deck"]
        .as_array_mut()
        .expect("the save's deck is an array")
        .insert(0, row);
}

fn relic(case: &mut Value, row: Value) {
    case["save"]["players"][0]["relics"]
        .as_array_mut()
        .expect("the save's relics are an array")
        .push(row);
}

fn card_named(document: &crate::canonical::CanonicalStateV2, id: &str) -> Vec<Value> {
    document
        .piles
        .values()
        .flatten()
        .filter(|card| card.id == id)
        .map(|card| serde_json::to_value(card).expect("a canonical card serializes"))
        .collect()
}

#[test]
fn the_empty_belt_variant_opens_end_to_end_and_matches_the_oracle() {
    // The control. Without it the three pins below could pass for the wrong
    // reason — a shared upstream divergence that happens to cancel.
    let opening = open(&empty_belt_case()).expect("the empty-belt variant opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
}

/// Gold Plated Cables opens (#3381): it has no body on a hook the opening
/// fires, only the orb-passive trigger-count modifier the engine already runs
/// (the IL is on `TURN_ONE_ORB_RELICS`). The opened document is the control's
/// except for the ownership mirrors.
#[test]
fn gold_plated_cables_opens_and_changes_only_its_ownership_mirror() {
    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        let player = value["player"].as_object_mut().unwrap();
        player.remove("gold_plated");
        player.remove("relics_entering");
        value
    };
    let control = open(&empty_belt_case()).expect("the control opens");
    let mut case = empty_belt_case();
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.GOLD_PLATED_CABLES"}),
    );
    let opening = open(&case).unwrap_or_else(|refusal| panic!("opens: {refusal}"));
    assert_eq!(
        opening.document.player.get("gold_plated"),
        Some(&Value::Bool(true))
    );
    assert_eq!(strip(&opening.document), strip(&control.document));
}

/// High-tier review finding P1-2 (#2544): a saved Genetic Algorithm copy's
/// growth and deck-row link were silently dropped.
///
/// Mutation: `save['players'][0]['deck'].insert(0, {'floor_added_to_deck': 1,
/// 'id': 'CARD.GENETIC_ALGORITHM', 'props': {'ints': [
/// {'name': 'CurrentBlock', 'value': 4},
/// {'name': 'IncreasedBlock', 'value': 3}]}})`.
#[test]
fn a_saved_genetic_algorithm_copy_carries_its_growth_and_deck_row() {
    let mut case = empty_belt_case();
    deck_row(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1,
            "id": "CARD.GENETIC_ALGORITHM",
            "props": {"ints": [
                {"name": "CurrentBlock", "value": 4},
                {"name": "IncreasedBlock", "value": 3}]}
        }),
    );
    let opening = open(&case).expect("a Genetic Algorithm deck opens");

    assert_eq!(
        card_named(&opening.document, "GENETIC_ALGORITHM"),
        vec![serde_json::json!({
            "id": "GENETIC_ALGORITHM",
            "upgrade": 0,
            // v0.113.0 (#4181): deck row 0's shuffled position (child-Rng shuffle).
            "uid": 3,
            "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []],
            "extra": [["GENETIC_ALGORITHM_STATE", 3, 0]],
        })],
        "the copy must carry its saved growth and its DeckVersion row"
    );
    assert_eq!(
        opening.document.player.get("genetic_algorithm_deck_growth"),
        Some(&serde_json::json!([[0, 3]])),
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "e7e1a5fc0c9b5b86729848ac91f8a82a0c16733e80ad8ce94280260c8201092f"
    );
    // And it is a different document from the control, so the assertion above
    // is measuring the state rather than an elision that happens to match.
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
}

#[test]
fn a_genetic_algorithm_copy_outside_the_native_domain_refuses() {
    for props in [
        // No props at all.
        Value::Null,
        // `CurrentBlock != 1 + IncreasedBlock`.
        serde_json::json!({"ints": [
            {"name": "CurrentBlock", "value": 9},
            {"name": "IncreasedBlock", "value": 3}]}),
        // A negative growth.
        serde_json::json!({"ints": [
            {"name": "CurrentBlock", "value": -1},
            {"name": "IncreasedBlock", "value": -2}]}),
        // A stranger field in place of one of the two.
        serde_json::json!({"ints": [
            {"name": "CurrentBlock", "value": 4},
            {"name": "Stranger", "value": 3}]}),
        // Extreme values: `1 + IncreasedBlock` must refuse, not overflow.
        serde_json::json!({"ints": [
            {"name": "CurrentBlock", "value": i64::MIN},
            {"name": "IncreasedBlock", "value": i64::MAX}]}),
        serde_json::json!({"ints": [
            {"name": "CurrentBlock", "value": i64::MAX},
            {"name": "IncreasedBlock", "value": i64::MAX}]}),
    ] {
        let mut case = empty_belt_case();
        let mut row = serde_json::json!({
            "floor_added_to_deck": 1, "id": "CARD.GENETIC_ALGORITHM"});
        if !props.is_null() {
            row["props"] = props.clone();
        }
        deck_row(&mut case, row);
        let refusal = open(&case).expect_err("an inexact payload refuses");
        assert_eq!(refusal.class(), "card_entry_props_not_exact", "{props}");
    }
}

/// A save's Mad Science props, in the decoder's `TinkerTimeType`-first order.
fn mad_science_props(tinker_type: i64, rider: i64) -> Value {
    serde_json::json!({"ints": [
        {"name": "TinkerTimeType", "value": tinker_type},
        {"name": "TinkerTimeRider", "value": rider}]})
}

/// An empty-belt case whose deck gains one Mad Science copy per `(upgrade,
/// props)`.
fn mad_science_case(copies: &[(i64, Value)]) -> Value {
    let mut case = empty_belt_case();
    for (upgrade, props) in copies {
        deck_row(
            &mut case,
            serde_json::json!({
                "floor_added_to_deck": 1,
                "id": "CARD.MAD_SCIENCE",
                "current_upgrade_level": upgrade,
                "props": props,
            }),
        );
    }
    case
}

/// Every one of the eighteen saved variants (#2942), at both levels, opens as
/// its own card or refuses by name, and every opened document round-trips the
/// boundary with its Tinker row intact.
///
/// The ported seven bodies (Chaos since #3322) open: the copy carries exactly
/// one `["MAD_SCIENCE_TINKER", type, rider]` `extra` row and no slot-7
/// payload, the catalog built from the document records that fight variant,
/// and the Mad Science spec is the generated variant row (type, target, body,
/// Innate at level 1, Nimble eligibility from `get_GainsBlock`). The two
/// unported bodies refuse as `card_entry_variant_not_modeled`, naming the
/// rider.
#[test]
fn every_saved_mad_science_variant_opens_as_its_own_card_or_refuses_by_name() {
    use crate::content_tables::MAD_SCIENCE_VARIANT_ROWS;
    assert_eq!(MAD_SCIENCE_VARIANT_ROWS.len(), 18);
    let mut opened = 0;
    for variant in &MAD_SCIENCE_VARIANT_ROWS {
        let upgrade = MAD_SCIENCE_VARIANT_ROWS
            .iter()
            .position(|row| std::ptr::eq(row, variant))
            .unwrap()
            / 9;
        let mut case = mad_science_case(&[(
            upgrade as i64,
            mad_science_props(variant.tinker_type.into(), variant.rider.into()),
        )]);
        if variant.rider_name == "Chaos" {
            // Chaos is an owner-pool generator (#3322), which the opening
            // roots only for a recorded owner and unlock profile.
            case = owner_deck_with("CHARACTER.DEFECT", &[]);
            deck_row(
                &mut case,
                serde_json::json!({
                    "floor_added_to_deck": 1,
                    "id": "CARD.MAD_SCIENCE",
                    "current_upgrade_level": upgrade,
                    "props": mad_science_props(2, 6),
                }),
            );
        }
        let Some(row) = variant.row.as_ref() else {
            let refusal = open(&case).expect_err("an unported body refuses");
            assert_eq!(refusal.class(), "card_entry_variant_not_modeled");
            assert!(
                refusal.to_string().contains(variant.rider_name),
                "{refusal}"
            );
            continue;
        };
        opened += 1;
        let opening = open(&case)
            .unwrap_or_else(|refusal| panic!("{} L{upgrade} opens: {refusal}", variant.rider_name));
        let [ref copy] = card_named(&opening.document, "MAD_SCIENCE")[..] else {
            panic!("one Mad Science copy");
        };
        let mut shape = copy.clone();
        shape.as_object_mut().unwrap().remove("uid");
        assert_eq!(
            shape,
            serde_json::json!({
                "id": "MAD_SCIENCE",
                "upgrade": upgrade,
                "extra": [["MAD_SCIENCE_TINKER", variant.tinker_type, variant.rider]],
            }),
            "{} L{upgrade}",
            variant.rider_name
        );
        let catalog =
            crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
        assert_eq!(
            catalog.mad_science_variant(),
            Some(crate::catalog::MadScienceVariant {
                tinker_type: variant.tinker_type,
                rider: variant.rider,
            })
        );
        let spec = catalog
            .specs()
            .find(|spec| spec.identity.id == crate::ids::CardId::MadScience)
            .expect("the copy is interned");
        assert!(std::ptr::eq(spec.row, row), "the spec is the variant row");
        assert_eq!(spec.card_type as u8, variant.tinker_type);
        assert_eq!(
            spec.target_type,
            if variant.tinker_type == 1 {
                crate::catalog::CardTargetType::AnyEnemy
            } else {
                crate::catalog::CardTargetType::SelfTarget
            }
        );
        assert_eq!(
            spec.innate,
            upgrade == 1,
            "MadScience::OnUpgrade adds Innate"
        );
        assert_eq!(row.nimble_eligible, variant.tinker_type == 2);
        let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .unwrap_or_else(|refusal| panic!("{} L{upgrade}: {refusal}", variant.rider_name));
        crate::engine::admit(&opening.document, &state, &catalog).unwrap_or_else(|refusal| {
            panic!("{} L{upgrade} admits: {refusal}", variant.rider_name)
        });
        assert_eq!(
            crate::boundary::HotBoundary::to_canonical(&state, &catalog),
            opening.document,
            "{} L{upgrade}: the Tinker row round-trips",
            variant.rider_name
        );
    }
    assert_eq!(opened, 18, "all nine ported bodies at two levels");
}

/// A Mad Science copy whose saved props are not a pair `TinkerTime` can
/// write refuses (#2942): the `entry_props_growth` shape rules, plus the legal
/// `(type, rider)` domain of `TinkerTime::ChooseRiderEffect`.
#[test]
fn a_mad_science_copy_outside_the_saved_domain_refuses() {
    for props in [
        // No props at all: `FromSerializable` would leave CardType.None.
        Value::Null,
        // Legal fields, illegal pairs: a rider of another type, RiderEffect
        // None, CardType None, a Status type, and out-of-range values.
        mad_science_props(1, 4),
        mad_science_props(3, 1),
        mad_science_props(2, 0),
        mad_science_props(0, 0),
        mad_science_props(4, 1),
        mad_science_props(1, 10),
        mad_science_props(-1, 1),
        mad_science_props(i64::MAX, i64::MIN),
        // A stranger name, a duplicated name, one row, a second key.
        serde_json::json!({"ints": [
            {"name": "TinkerTimeType", "value": 2},
            {"name": "Stranger", "value": 4}]}),
        serde_json::json!({"ints": [
            {"name": "TinkerTimeType", "value": 2},
            {"name": "TinkerTimeType", "value": 4}]}),
        serde_json::json!({"ints": [{"name": "TinkerTimeType", "value": 2}]}),
        serde_json::json!({
            "ints": [
                {"name": "TinkerTimeType", "value": 2},
                {"name": "TinkerTimeRider", "value": 4}],
            "bools": []}),
    ] {
        let mut case = empty_belt_case();
        let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": "CARD.MAD_SCIENCE"});
        if !props.is_null() {
            row["props"] = props.clone();
        }
        deck_row(&mut case, row);
        let refusal = open(&case).expect_err("an inexact payload refuses");
        assert_eq!(refusal.class(), "card_entry_props_not_exact", "{props}");
    }
    // The rows arriving Rider-first is the same pair.
    let case = mad_science_case(&[(
        0,
        serde_json::json!({"ints": [
            {"name": "TinkerTimeRider", "value": 4},
            {"name": "TinkerTimeType", "value": 2}]}),
    )]);
    open(&case).expect("the row order is not the pair");
}

/// Each ported Mad Science body plays its own native program (#2942), one
/// witness per rider branch of `MadScience/<OnPlay>d__51::MoveNext`
/// (`0x3aaf08`): the type body (`ExecuteAttack` `0x3aa530`, `ExecuteSkill`
/// `0x3aae28`, `ExecutePower` `0x3aa660`), then `ExecuteRider` (`0x3aa9c4`)
/// only for Sapping, Choking, Energized and Wisdom. The numbers are the
/// canonical vars (Damage 12, ViolenceHits 3, SappingWeak/Vulnerable 2,
/// ChokingDamage 6, Block 8, EnergizedEnergy 2, WisdomCards 3,
/// ExpertiseStrength/Dexterity 2).
#[test]
fn each_ported_mad_science_body_plays_its_native_program() {
    use crate::hot::PileId;
    use crate::ids::{CardId, PowerId};
    let root = |tinker_type: i64, rider: i64| {
        let case = mad_science_case(&[(0, mad_science_props(tinker_type, rider))]);
        let (_document, catalog, mut state) = owner_pool_root(&case, &["MAD_SCIENCE"]);
        // A target that survives every hit, so the witnesses read whole
        // amounts rather than a death clamp.
        for monster in state.monsters_mut() {
            monster.hp = 500;
            monster.max_hp = 500;
        }
        let uid = hand_card_uid(&state, &catalog, CardId::MadScience);
        (catalog, state, uid)
    };
    let pile_len = |state: &crate::hot::HotState, pile| state.piles.get(pile).as_slice().len();

    // Attack + Sapping: 12 damage, then Weak 2 and Vulnerable 2 on the target.
    let (catalog, state, uid) = root(1, 1);
    let after = play(&state, &catalog, uid, Some(0)).expect("Sapping plays");
    assert_eq!(state.monsters[0].hp - after.monsters[0].hp, 12);
    assert_eq!(after.monsters[0].powers.value(PowerId::Weak), 2);
    assert_eq!(after.monsters[0].powers.value(PowerId::Vuln), 2);
    // Attack + Violence: three hits of 12 and no rider.
    let (catalog, state, uid) = root(1, 2);
    let after = play(&state, &catalog, uid, Some(0)).expect("Violence plays");
    assert_eq!(state.monsters[0].hp - after.monsters[0].hp, 36);
    assert_eq!(after.monsters[0].powers.value(PowerId::Weak), 0);
    // Attack + Choking: 12 damage, then Strangle 6 on the target.
    let (catalog, state, uid) = root(1, 3);
    let after = play(&state, &catalog, uid, Some(0)).expect("Choking plays");
    assert_eq!(state.monsters[0].hp - after.monsters[0].hp, 12);
    assert_eq!(after.monsters[0].powers.value(PowerId::Strangle), 6);
    // An Attack variant needs its enemy target; the Skill and Power ones take
    // none.
    assert!(play(&state, &catalog, uid, None).is_err());

    // Skill + Energized: 8 Block, then 2 Energy (net +1 after the cost).
    let (catalog, state, uid) = root(2, 4);
    assert!(
        play(&state, &catalog, uid, Some(0)).is_err(),
        "a Self card takes no target"
    );
    let after = play(&state, &catalog, uid, None).expect("Energized plays");
    assert_eq!(after.block - state.block, 8);
    assert_eq!(after.energy - state.energy, 1);
    assert_eq!(
        pile_len(&after, PileId::Discard),
        pile_len(&state, PileId::Discard) + 1
    );
    // Skill + Wisdom: 8 Block, then a Draw of 3.
    let (catalog, state, uid) = root(2, 5);
    let after = play(&state, &catalog, uid, None).expect("Wisdom plays");
    assert_eq!(after.block - state.block, 8);
    assert_eq!(
        pile_len(&after, PileId::Hand),
        pile_len(&state, PileId::Hand) - 1 + 3
    );
    assert_eq!(
        pile_len(&after, PileId::Draw),
        pile_len(&state, PileId::Draw) - 3
    );

    // Power + Expertise: Strength 2 then Dexterity 2, and the played Power
    // leaves every pile.
    let (catalog, state, uid) = root(3, 7);
    let after = play(&state, &catalog, uid, None).expect("Expertise plays");
    assert_eq!(after.powers.value(PowerId::Strength), 2);
    assert_eq!(after.powers.value(PowerId::Dexterity), 2);
    assert_eq!(after.block, state.block, "a Power variant gains no Block");
    assert!(
        PileId::ALL.into_iter().all(|pile| after
            .piles
            .get(pile)
            .as_slice()
            .iter()
            .all(|card| card.uid != uid)),
        "the played Power is removed from combat"
    );
}

/// Mad Science's Curious rider (#3427) plays its native program:
/// `<ExecutePower>d__54` `0x3aa660` IL_01f5-IL_0228 applies CuriousPower
/// `CuriousReduction` (1), and no `ExecuteRider` runs for rider 8. The live
/// power then lowers the next Power card's cost through
/// `CuriousPower::TryModifyEnergyCostInCombat` `0xa102c`: here that is the
/// second Curious copy (a Power costing 1), which becomes free, and playing
/// it stacks the power to 2 without spending Energy.
#[test]
fn a_curious_mad_science_applies_curious_and_frees_the_next_power() {
    use crate::hot::PileId;
    use crate::ids::{CardId, PowerId};
    let props = mad_science_props(3, 8);
    let case = mad_science_case(&[(0, props.clone()), (1, props)]);
    let (document, catalog, state) = owner_pool_root(&case, &["MAD_SCIENCE"]);
    crate::engine::admit(&document, &state, &catalog).expect("a Curious root admits");
    let copies: Vec<crate::hot::HotCard> = PileId::ALL
        .into_iter()
        .flat_map(|pile| state.piles.get(pile).as_slice().iter().copied())
        .filter(|card| catalog.spec(card.atom).unwrap().identity.id == CardId::MadScience)
        .collect();
    assert_eq!(copies.len(), 2);
    for card in &copies {
        let spec = catalog.spec(card.atom).unwrap();
        assert_eq!(
            crate::engine::play::resolved_energy_cost(&state, *card, spec),
            1
        );
    }
    let uid = hand_card_uid(&state, &catalog, CardId::MadScience);
    let after = play(&state, &catalog, uid, None).expect("Curious plays");
    assert_eq!(after.powers.value(PowerId::Curious), 1);
    assert_eq!(state.energy - after.energy, 1);
    assert_eq!(after.block, state.block, "a Power variant gains no Block");
    let other = *copies.iter().find(|card| card.uid != uid).unwrap();
    let spec = catalog.spec(other.atom).unwrap();
    assert_eq!(
        crate::engine::play::resolved_energy_cost(&after, other, spec),
        0,
        "Curious frees the next Power"
    );
    let boundary = crate::boundary::HotBoundary::to_canonical(&after, &catalog);
    assert_eq!(boundary.player.get("curious"), Some(&Value::from(1)));

    // Put the second copy in hand and play it for free: Curious stacks.
    let mut ready = after.clone();
    for pile in [PileId::Draw, PileId::Discard] {
        ready
            .piles
            .get_mut(pile)
            .make_mut()
            .retain(|card| card.uid != other.uid);
    }
    if !ready
        .piles
        .get(PileId::Hand)
        .as_slice()
        .iter()
        .any(|card| card.uid == other.uid)
    {
        ready.piles.get_mut(PileId::Hand).make_mut().push(other);
    }
    let twice = play(&ready, &catalog, other.uid, None).expect("the free copy plays");
    assert_eq!(twice.powers.value(PowerId::Curious), 2);
    assert_eq!(twice.energy, ready.energy, "the second Power cost nothing");
}

/// Mad Science's Improvement rider (#4117) plays its native program:
/// `<ExecutePower>d__54` v0.113.1 RVA `0x3f82b0` `IL_0288`-`IL_02ab` applies
/// `ImprovementPower` of literal 1 (`Decimal.One`) on the owner, and no
/// `ExecuteRider` runs for rider 9. The live power has no combat-time hook,
/// stacks on replay, round-trips through the canonical boundary as
/// `"improvement"`, and is refused by `entry::post_fight` because
/// `ImprovementPower::AfterCombatEnd` (`0xad6bc`) upgrades random deck cards.
#[test]
fn an_improvement_mad_science_applies_and_stacks_improvement_power() {
    use crate::hot::PileId;
    use crate::ids::{CardId, PowerId};
    let props = mad_science_props(3, 9);
    let case = mad_science_case(&[(0, props.clone()), (1, props)]);
    let (document, catalog, state) = owner_pool_root(&case, &["MAD_SCIENCE"]);
    crate::engine::admit(&document, &state, &catalog).expect("an Improvement root admits");
    let copies: Vec<crate::hot::HotCard> = PileId::ALL
        .into_iter()
        .flat_map(|pile| state.piles.get(pile).as_slice().iter().copied())
        .filter(|card| catalog.spec(card.atom).unwrap().identity.id == CardId::MadScience)
        .collect();
    assert_eq!(copies.len(), 2);
    let uid = hand_card_uid(&state, &catalog, CardId::MadScience);
    let after = play(&state, &catalog, uid, None).expect("Improvement plays");
    assert_eq!(after.powers.value(PowerId::Improvement), 1);
    assert_eq!(state.energy - after.energy, 1);
    assert_eq!(after.block, state.block, "a Power variant gains no Block");
    let boundary = crate::boundary::HotBoundary::to_canonical(&after, &catalog);
    assert_eq!(boundary.player.get("improvement"), Some(&Value::from(1)));
    let reloaded_catalog = crate::boundary::HotBoundary::catalog_from_canonical(&boundary)
        .expect("Improvement boundary rebuilds catalog");
    let reloaded_state = crate::boundary::HotBoundary::from_canonical(&boundary, &reloaded_catalog)
        .expect("Improvement boundary hydrates");
    crate::engine::admit(&boundary, &reloaded_state, &reloaded_catalog)
        .expect("Improvement root with live power admits");

    let other = *copies.iter().find(|card| card.uid != uid).unwrap();
    let mut ready = after.clone();
    for pile in [PileId::Draw, PileId::Discard] {
        ready
            .piles
            .get_mut(pile)
            .make_mut()
            .retain(|card| card.uid != other.uid);
    }
    if !ready
        .piles
        .get(PileId::Hand)
        .as_slice()
        .iter()
        .any(|card| card.uid == other.uid)
    {
        ready.piles.get_mut(PileId::Hand).make_mut().push(other);
    }
    let twice = play(&ready, &catalog, other.uid, None).expect("second copy plays");
    assert_eq!(twice.powers.value(PowerId::Improvement), 2);
    assert_eq!(ready.energy - twice.energy, 1);
}

/// Mad Science's Chaos rider (#3322) plays its native program: the Skill body
/// (`<ExecuteSkill>d__53` `0x3aae28`, Block 8), then `<ExecuteRider>d__57`
/// `0x3aa9c4` IL_031e-IL_0395 — the first card of one `GetDistinctForCombat`
/// shuffle of the owner's unlocked pool, `SetToFreeThisTurn`, into Hand.
///
/// One witness per branch the port can take:
/// * the pool is the RECORDED profile's (`DEFECT7_EPOCH` hidden drops its
///   rows) and the fully-unlocked control's, for both levels;
/// * the minted card is free this turn (the Energy Set-0 `ThisTurnOrPlayed`
///   row and one temporary Star row, as Distraction's tail writes);
/// * the Generation stream advances by exactly one complete shuffle;
/// * the minted card round-trips the boundary;
/// * a document with no recorded owner refuses admission by name
///   (`mad science chaos generation provenance`), as does one beside a seeded
///   Bundle of Joy preview (`mad science chaos generation ordering`).
#[test]
fn mad_science_chaos_mints_one_free_card_of_the_recorded_owner_pool() {
    use crate::ids::CardId;
    for upgrade in [0, 1] {
        for (hidden, partial) in [(&["DEFECT7_EPOCH"][..], true), (&[][..], false)] {
            let mut case = with_hidden_epochs(owner_deck_with("CHARACTER.DEFECT", &[]), hidden);
            deck_row(
                &mut case,
                serde_json::json!({
                    "floor_added_to_deck": 1,
                    "id": "CARD.MAD_SCIENCE",
                    "current_upgrade_level": upgrade,
                    "props": mad_science_props(2, 6),
                }),
            );
            let (document, catalog, state) = owner_pool_root(&case, &["MAD_SCIENCE"]);
            crate::engine::admit(&document, &state, &catalog)
                .unwrap_or_else(|refusal| panic!("L{upgrade} hidden={hidden:?}: {refusal}"));
            let pool = catalog.owner_generation_pool(crate::catalog::RewardPool::Defect);
            let full = crate::steps::neutral::owner_generation_pool(
                crate::catalog::RewardPool::Defect,
                None,
            );
            assert_eq!(pool.len() < full.len(), partial);
            // The complete closure is interned whatever the stream position.
            for id in &pool {
                assert!(
                    catalog
                        .atom(&crate::catalog::CardIdentity {
                            id: *id,
                            upgrade: 0,
                            enchantment: None,
                        })
                        .is_some(),
                    "{id:?} is interned"
                );
            }
            let mut rng = generation_rng(&state);
            let expected = distinct_prefix(&mut rng, &pool, 1)[0];
            let uid = hand_card_uid(&state, &catalog, CardId::MadScience);
            let played = play(&state, &catalog, uid, None)
                .unwrap_or_else(|refusal| panic!("Chaos plays: {refusal:?}"));
            assert_eq!(played.block - state.block, 8, "the Skill body's Block");
            assert_eq!(
                played.rng.get(crate::hot::RngStream::Generation).counter,
                rng.counter,
                "one complete shuffle"
            );
            let minted = *played
                .piles
                .get(crate::hot::PileId::Hand)
                .as_slice()
                .last()
                .expect("the minted card is in Hand");
            let spec = catalog.spec(minted.atom).unwrap();
            assert_eq!(spec.identity.id, expected, "L{upgrade} hidden={hidden:?}");
            assert_eq!(spec.identity.upgrade, 0);
            let instance = played.card_states.get(minted.uid);
            if spec.cost >= 0 {
                assert_eq!(
                    instance.local_cost_modifiers.resolve(99),
                    0,
                    "free this turn"
                );
            }
            assert_eq!(instance.free_star_cost_this_turn_or_played_rows, 1);
            let wire = crate::boundary::HotBoundary::to_canonical(&played, &catalog);
            let back = crate::boundary::HotBoundary::from_canonical(&wire, &catalog)
                .expect("the played state hydrates");
            assert_eq!(
                crate::boundary::HotBoundary::to_canonical(&back, &catalog),
                wire
            );
        }
    }

    // The Sly-parent census counts a Chaos copy as two future copies of every
    // owner-pool card (Scrape is a Defect discard parent), none of a card
    // outside the pool, and nothing for any other variant.
    for (rider, expected) in [(6, 2), (4, 0)] {
        let mut case = owner_deck_with("CHARACTER.DEFECT", &[]);
        deck_row(
            &mut case,
            serde_json::json!({
                "floor_added_to_deck": 1,
                "id": "CARD.MAD_SCIENCE",
                "props": mad_science_props(2, rider),
            }),
        );
        let (_document, catalog, state) = owner_pool_root(&case, &["MAD_SCIENCE"]);
        assert!(
            catalog
                .owner_generation_pool(crate::catalog::RewardPool::Defect)
                .contains(&CardId::Scrape)
        );
        assert_eq!(
            crate::engine::admission::mad_science_chaos_sly_parent_multiplicity(
                &state,
                &catalog,
                CardId::Scrape
            ),
            expected,
            "rider {rider}"
        );
        assert_eq!(
            crate::engine::admission::mad_science_chaos_sly_parent_multiplicity(
                &state,
                &catalog,
                CardId::StrikeDefect
            ),
            0
        );
    }

    // No recorded owner: the owner-pool provenance is missing.
    let mut case = owner_deck_with("CHARACTER.DEFECT", &[]);
    deck_row(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1,
            "id": "CARD.MAD_SCIENCE",
            "props": mad_science_props(2, 6),
        }),
    );
    let (mut document, _catalog, _state) = owner_pool_root(&case, &["MAD_SCIENCE"]);
    document.player.remove("reward_card_pool");
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document).unwrap();
    let state = crate::boundary::HotBoundary::from_canonical(&document, &catalog).unwrap();
    let refusal = crate::engine::admit(&document, &state, &catalog).unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("mad science chaos generation provenance"),
        "{refusal}"
    );

    // A catalog that does not hold the owner's pool: a Defect root whose hot
    // owner is swapped for Silent, whose pool the boundary never interned.
    let mut case = owner_deck_with("CHARACTER.DEFECT", &[]);
    deck_row(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1,
            "id": "CARD.MAD_SCIENCE",
            "props": mad_science_props(2, 6),
        }),
    );
    let (document, catalog, mut state) = owner_pool_root(&case, &["MAD_SCIENCE"]);
    state.reward_card_pool = Some(crate::catalog::RewardPool::Silent);
    let refusal = crate::engine::admit(&document, &state, &catalog).unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("mad science chaos generation closure"),
        "{refusal}"
    );
    // A Regent owner without its Colorless-pool provenance, the guard
    // Discovery shares.
    state.reward_card_pool = Some(crate::catalog::RewardPool::Regent);
    state.set_spectrum_shift_generation_pool(false);
    let refusal = crate::engine::admit(&document, &state, &catalog).unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("mad science chaos generation provenance"),
        "{refusal}"
    );
    // The body refuses both on its own, before any write: the Regent guard,
    // and a missing owner.
    let uid = hand_card_uid(&state, &catalog, CardId::MadScience);
    assert!(matches!(
        play(&state, &catalog, uid, None),
        Err(crate::engine::EngineRefusal::MalformedArgs(
            "mad_science_chaos_exact Regent pool provenance"
        ))
    ));
    state.reward_card_pool = None;
    assert!(matches!(
        play(&state, &catalog, uid, None),
        Err(crate::engine::EngineRefusal::MalformedArgs(
            "mad_science_chaos_exact"
        ))
    ));

    // Beside an Abundance, the boundary closes Abundance's complete L1 Power
    // pool (`mad_science_chaos_reachable`), so Chaos + Abundance admits cleanly.
    let mut case = owner_deck_with("CHARACTER.DEFECT", &["ABUNDANCE"]);
    deck_row(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1,
            "id": "CARD.MAD_SCIENCE",
            "props": mad_science_props(2, 6),
        }),
    );
    let (document, catalog, state) = owner_pool_root(&case, &["MAD_SCIENCE", "ABUNDANCE"]);
    assert_eq!(crate::engine::admit(&document, &state, &catalog), Ok(()));
    assert!(crate::boundary::reusable_abundance_closure_is_exact(
        &catalog,
        crate::catalog::RewardPool::Defect,
    ));

    // Beside a Metamorphosis (or any unclosed seeded preview), Chaos still
    // refuses by name.
    let mut case = owner_deck_with("CHARACTER.DEFECT", &["METAMORPHOSIS"]);
    deck_row(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1,
            "id": "CARD.MAD_SCIENCE",
            "props": mad_science_props(2, 6),
        }),
    );
    let (document, catalog, state) = owner_pool_root(&case, &["MAD_SCIENCE", "METAMORPHOSIS"]);
    let refusal = crate::engine::admit(&document, &state, &catalog).unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("mad science chaos generation ordering"),
        "{refusal}"
    );
}

/// The boundary's half of the Tinker row (#2942), both directions: every
/// document that misspells, misplaces, omits or disagrees about the row is
/// refused by name, never read as a different card.
#[test]
fn the_boundary_refuses_every_malformed_mad_science_tinker_row() {
    use crate::boundary::{BoundaryRefusal, HotBoundary};
    use crate::catalog::CatalogError;
    let opening = open(&mad_science_case(&[(0, mad_science_props(2, 4))])).unwrap();
    let with_extra = |document: &crate::canonical::CanonicalStateV2, id: &str, extra: Value| {
        let mut document = document.clone();
        let card = document
            .piles
            .values_mut()
            .flatten()
            .find(|card| card.id == id)
            .expect("the card is in a pile");
        card.extra = serde_json::from_value(extra).unwrap();
        document
    };
    let load = |document: &crate::canonical::CanonicalStateV2| {
        HotBoundary::catalog_from_canonical(document)
            .and_then(|catalog| HotBoundary::from_canonical(document, &catalog).map(|_| ()))
    };
    let unrepresentable = |refusal: BoundaryRefusal| match refusal {
        BoundaryRefusal::UnrepresentableValue { field, detail, .. } if field == "extra" => detail,
        other => panic!("expected an `extra` refusal, got {other}"),
    };
    assert!(load(&opening.document).is_ok(), "the control loads");

    // No row: no fight variant, so Mad Science cannot be interned.
    assert_eq!(
        load(&with_extra(
            &opening.document,
            "MAD_SCIENCE",
            serde_json::json!([])
        )),
        Err(BoundaryRefusal::Catalog(
            CatalogError::MadScienceVariantUnknown
        ))
    );
    // A row naming a pair TinkerTime cannot write, or of the wrong arity.
    for row in [
        serde_json::json!(["MAD_SCIENCE_TINKER", 1, 4]),
        serde_json::json!(["MAD_SCIENCE_TINKER", 2]),
        serde_json::json!(["MAD_SCIENCE_TINKER", 2, 4, 0]),
        serde_json::json!(["MAD_SCIENCE_TINKER", "2", 4]),
    ] {
        let detail = unrepresentable(
            load(&with_extra(
                &opening.document,
                "MAD_SCIENCE",
                serde_json::json!([row]),
            ))
            .unwrap_err(),
        );
        assert!(detail.contains("not a legal saved"), "{row}: {detail}");
    }
    // #4117: Improvement (3, 9) is now ported and loads cleanly.
    load(&with_extra(
        &opening.document,
        "MAD_SCIENCE",
        serde_json::json!([["MAD_SCIENCE_TINKER", 3, 9]]),
    ))
    .expect("Improvement (3, 9) loads");
    // The row after another tail row, or on a card that is not Mad Science.
    let misplaced = with_extra(
        &opening.document,
        "MAD_SCIENCE",
        serde_json::json!([
            ["CARD_AFFLICTION", "BOUND", 3],
            ["MAD_SCIENCE_TINKER", 2, 4]
        ]),
    );
    assert!(unrepresentable(load(&misplaced).unwrap_err()).contains("first"));
    let foreign = with_extra(
        &opening.document,
        "STRIKE_IRONCLAD",
        serde_json::json!([["MAD_SCIENCE_TINKER", 2, 4]]),
    );
    assert!(unrepresentable(load(&foreign).unwrap_err()).contains("belongs only"));
    // Two copies that disagree.
    let mut mixed = opening.document.clone();
    let mut second = mixed
        .piles
        .values()
        .flatten()
        .find(|card| card.id == "MAD_SCIENCE")
        .unwrap()
        .clone();
    second.uid = Some(999);
    second.extra = vec![serde_json::json!(["MAD_SCIENCE_TINKER", 2, 5])];
    mixed.piles.get_mut("discard").unwrap().push(second);
    let detail = unrepresentable(HotBoundary::catalog_from_canonical(&mixed).unwrap_err());
    assert!(
        detail.contains("different Tinker Time variants"),
        "{detail}"
    );
}

/// An in-combat copy of a Mad Science keeps its variant (#2942): the engine's
/// one physical-clone primitive (`engine::cards::inject_generated_clones_bottom`,
/// the Juggling / relic clone path) copies the Sapping Attack, and the clone
/// is the same generated row and re-emits the same Tinker row. A native clone
/// is `CardModel` memberwise (`AbstractModel::MutableClone` `0x79f0c`
/// IL_000d), and `MadScience` overrides no `AfterCloned`, so both saved fields
/// travel with it.
#[test]
fn an_in_combat_mad_science_copy_keeps_its_variant() {
    use crate::ids::CardId;
    let case = mad_science_case(&[(0, mad_science_props(1, 1))]);
    let (_document, catalog, mut cloned) = owner_pool_root(&case, &["MAD_SCIENCE"]);
    let mad_science_in_hand = |state: &crate::hot::HotState| -> Vec<crate::hot::HotCard> {
        state
            .piles
            .get(crate::hot::PileId::Hand)
            .as_slice()
            .iter()
            .filter(|card| catalog.spec(card.atom).unwrap().identity.id == CardId::MadScience)
            .copied()
            .collect()
    };
    let [source] = mad_science_in_hand(&cloned)[..] else {
        panic!("one Mad Science in hand");
    };
    crate::engine::cards::inject_generated_clones_bottom(
        &mut cloned,
        &catalog,
        source,
        1,
        crate::hot::PileId::Hand,
        &mut Vec::new(),
    )
    .expect("a Mad Science clones");
    let copies = mad_science_in_hand(&cloned);
    assert_eq!(copies.len(), 2, "the source and its clone");
    let sapping = crate::catalog::MadScienceVariant {
        tinker_type: 1,
        rider: 1,
    };
    for copy in &copies {
        assert!(std::ptr::eq(
            catalog.spec(copy.atom).unwrap().row,
            sapping.row(0).unwrap().unwrap()
        ));
    }
    let projected = crate::boundary::HotBoundary::to_canonical(&cloned, &catalog);
    let rows: Vec<_> = card_named(&projected, "MAD_SCIENCE")
        .into_iter()
        .map(|card| card["extra"].clone())
        .collect();
    assert_eq!(
        rows,
        vec![serde_json::json!([["MAD_SCIENCE_TINKER", 1, 1]]); 2]
    );
}

/// Two copies in one deck: the same variant opens (and the upgraded copy is
/// the same variant's level-1 row), two different variants refuse by name,
/// because the catalog keys every Mad Science spec by one fight variant.
#[test]
fn mad_science_copies_share_one_fight_variant() {
    let same = mad_science_case(&[(0, mad_science_props(2, 4)), (1, mad_science_props(2, 4))]);
    let opening = open(&same).expect("two copies of one variant open");
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
    let levels: Vec<(u8, bool)> = catalog
        .specs()
        .filter(|spec| spec.identity.id == crate::ids::CardId::MadScience)
        .map(|spec| (spec.identity.upgrade, spec.is_skill))
        .collect();
    assert!(
        levels.contains(&(0, true)) && levels.contains(&(1, true)),
        "{levels:?}"
    );

    let mixed = mad_science_case(&[(0, mad_science_props(2, 4)), (0, mad_science_props(2, 5))]);
    let refusal = open(&mixed).expect_err("two variants refuse");
    assert_eq!(refusal.class(), "card_entry_variant_not_modeled");
}

/// One oracle-printed witness for the default slot-7 physical payload (#2827).
struct PhysicalWitness {
    id: &'static str,
    upgrade: i64,
    enchantment: Option<(&'static str, i64)>,
    copies: usize,
    digest: &'static str,
    /// The oracle's post-deal rows for the inserted copies, in `uid` order.
    cards: &'static str,
}

/// Every `_PHYSICAL_COST_CARD_IDS` id except `THE_SCYTHE` and `WITHER` (whose
/// opening stops at an existing boundary gate; see the test after this one),
/// one fresh copy each
/// at the head of the empty-belt deck, plus three variants on the same branch:
/// an upgraded copy, a two-copy group (the `exact_piles` deck rule's
/// divergent-card arm), and an upgraded copy carrying a mutable enchantment
/// (slot 5 and slot 7 together).
///
/// Every digest and every card row was printed by the oracle with the recipe
/// above `empty_belt_case`, the mutation being `copies` insertions at index 0
/// of `{'floor_added_to_deck': 1, 'id': 'CARD.<id>'}`, with
/// `'current_upgrade_level': <upgrade>` when it is nonzero and
/// `'enchantment': {'id': 'ENCHANTMENT.<name>', 'amount': <amount>}` when one
/// is named.
///
/// The Kingly Kick and Kingly Punch rows are *not* the default payload: both
/// are drawn into the opening hand, and their `AfterCardDrawn` bodies
/// (`KinglyKick::AfterCardDrawn` `0xe3abb`, `KinglyPunch::AfterCardDrawn`
/// `0xe3b80`) write a cost row and damage growth there. They pin that the
/// opening hands the engine the default payload and the engine's draw hook
/// does the rest, exactly as it does for a Python-rooted document.
// v0.113.0 (#4181): every `cards` row's uid moved with the child-Rng
// UnstableShuffle (deck row 0 now lands at pile position 3, not 4; the two
// Claw copies at 1 and 4); each row was read back from the opened document,
// with the extraction first checked to reproduce every v0.111.0 row.
const PHYSICAL_WITNESSES: [PhysicalWitness; 22] = [
    PhysicalWitness {
        id: "BANSHEES_CRY",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "6c44512c4273afae68bcbe3d350103fb1f343d6b66c15d38d7b1088b45290df6",
        cards: r#"[{"id": "BANSHEES_CRY", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "BULLET_TIME",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "c51ac6a866e7611d5323f3a6a5285e63ea019dfbcff152e0ad5523f9f8246e22",
        cards: r#"[{"id": "BULLET_TIME", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "CLAW",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "4cbe2e673b35caba1cae53e482412d07923b71a8a910b7bcdbba04ed6e516306",
        cards: r#"[{"id": "CLAW", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "ENLIGHTENMENT",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "64502c6ec86dfa6ffa5d30eab9b47a72d10d7aba9adf012a90869a135007a554",
        cards: r#"[{"id": "ENLIGHTENMENT", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "FLATTEN",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "3d1cb80ca5af5d7012106815845f921ec81e66950b6d6f98bbf68675b86aa119",
        cards: r#"[{"id": "FLATTEN", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "KINGLY_KICK",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "c181fd064c6b8ee80f7002ee99e3ad46ad77c6ebb26cc54d36edcf26ae169ca5",
        cards: r#"[{"id": "KINGLY_KICK", "physical_state": ["PHYSICAL_CARD_STATE", [[2, -1, 0, false]], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "KINGLY_PUNCH",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "f2d11f7147a30f15c87a9994167db1a21979066c54535b89902c05e6cb5a64f1",
        cards: r#"[{"id": "KINGLY_PUNCH", "physical_state": ["PHYSICAL_CARD_STATE", [], 4, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "MAUL",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "ad7587c82431cf2e4569652513df839540cdeafc684ee4aa5dbb99cd5f0f17c6",
        cards: r#"[{"id": "MAUL", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "MELANCHOLY",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "2186dc82e197c7cabbd7c798ab981d9bd41ce0510744c81b5e98ee2c51fbdea8",
        cards: r#"[{"id": "MELANCHOLY", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "MIDNIGHT",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "33fdfb12ea749097ce0ab1855adad4ff062f82ce9bb771c049cb1c11e99a6cbb",
        cards: r#"[{"id": "MIDNIGHT", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "MODDED",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "1130539504a838da7bd0c068882dc7613f0643d2dc75919bb184272b94dad257",
        cards: r#"[{"id": "MODDED", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "MOMENTUM_STRIKE",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "55fc1cb82dae3de60cf70195da65754bdf3c215b1c156021fc4158dfbff6e29f",
        cards: r#"[{"id": "MOMENTUM_STRIKE", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "PINPOINT",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "8f380ba57e225dcae44add4b17d3b627f7fa6969c594b6baf3fe3e805fd0000f",
        cards: r#"[{"id": "PINPOINT", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "RAMPAGE",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "8a3d05c911d600759b5a528614fae9d8062e8ed56120ea4210ea9cdebe6aa9eb",
        cards: r#"[{"id": "RAMPAGE", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "ROCKET_PUNCH",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "c9f856e9e819e75321fc69f0182a96d1c1e0eacc63006e49346d5e9a9e9f3080",
        cards: r#"[{"id": "ROCKET_PUNCH", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "STOMP",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "1258d5007ae0a6820146e6f64c0f9dd76f4a1e7cf169204184118b1478ebe1bd",
        cards: r#"[{"id": "STOMP", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "THE_BALL",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "090651b9cf62bc657fc061709aa6590860f8b86fb8c6a277ebf85c1a23f42916",
        cards: r#"[{"id": "THE_BALL", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "THRASH",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "9a13088aaf50a68b2dcc39b77214f1a5716f64c84cbf819819f85cad91ddf8c5",
        cards: r#"[{"id": "THRASH", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "UP_MY_SLEEVE",
        upgrade: 0,
        enchantment: None,
        copies: 1,
        digest: "ff1c8c8639139772e0681c7871dc19977e826f36d52354cccecb04489364f68c",
        cards: r#"[{"id": "UP_MY_SLEEVE", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "RAMPAGE",
        upgrade: 1,
        enchantment: None,
        copies: 1,
        digest: "7b0c53887679575c3bf1cf922928b93eb0a8acb7c6caee859af43423cafe0c2e",
        cards: r#"[{"id": "RAMPAGE", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 1}]"#,
    },
    PhysicalWitness {
        id: "CLAW",
        upgrade: 0,
        enchantment: None,
        copies: 2,
        digest: "07f66cfb6b3a2e8bbf8a2ea5d795a3ad9b38db78e634a6324653b8dad67ed8b1",
        cards: r#"[{"id": "CLAW", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 1, "upgrade": 0}, {"id": "CLAW", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 4, "upgrade": 0}]"#,
    },
    PhysicalWitness {
        id: "RAMPAGE",
        upgrade: 1,
        enchantment: Some(("VIGOROUS", 3)),
        copies: 1,
        digest: "68cc4a9b2c67aa4e7e2694e49a6511d3ac41a451b7b8c0b63fc9591f1f1fb9b0",
        cards: r#"[{"enchantment": ["VIGOROUS", 3], "enchantment_state": ["VIGOROUS", 0], "id": "RAMPAGE", "physical_state": ["PHYSICAL_CARD_STATE", [], 0, false, []], "uid": 3, "upgrade": 1}]"#,
    },
];

#[test]
fn every_physical_cost_card_but_the_scythe_opens_with_the_oracles_default_payload() {
    let mut ids = std::collections::BTreeSet::new();
    for witness in &PHYSICAL_WITNESSES {
        let mut case = empty_belt_case();
        let mut row = serde_json::json!({
            "floor_added_to_deck": 1, "id": format!("CARD.{}", witness.id)});
        if witness.upgrade != 0 {
            row["current_upgrade_level"] = Value::from(witness.upgrade);
        }
        if let Some((name, amount)) = witness.enchantment {
            row["enchantment"] =
                serde_json::json!({"id": format!("ENCHANTMENT.{name}"), "amount": amount});
        }
        for _ in 0..witness.copies {
            deck_row(&mut case, row.clone());
        }
        let opening =
            open(&case).unwrap_or_else(|refusal| panic!("{} opens: {refusal}", witness.id));
        let mut cards = card_named(&opening.document, witness.id);
        cards.sort_by_key(|card| card["uid"].as_u64());
        let expected: Value = serde_json::from_str(witness.cards).expect("oracle rows parse");
        assert_eq!(Value::Array(cards), expected, "{} card rows", witness.id);
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            witness.digest,
            "{} digest",
            witness.id
        );
        ids.insert(witness.id);
    }
    // The table covers the whole id set the branch writes, so a new
    // `PHYSICAL_STATE_CARDS` entry without a witness fails here.
    let covered: std::collections::BTreeSet<&str> = super::PHYSICAL_STATE_CARDS
        .iter()
        .map(|id| id.as_str())
        .filter(|id| !matches!(*id, "THE_SCYTHE" | "WITHER"))
        .collect();
    assert_eq!(ids, covered);
}

/// Wither takes the same default-payload arm, but its opening stops at the
/// boundary's pre-existing Aeonglass gate
/// (`engine::cards::aeonglass_state_is_exact`): a Wither card makes the
/// Aeonglass surface reachable (`_aeonglass_state_reachable`, frozen Python, deleted #2827) and a Toadpoles roster has no Aeonglass owner.
///
/// The oracle roots this save (digest
/// `f6f661648366accca40e38eeb3945a9d1b1c9a2424fbf70e63e84171b3871189`, the
/// Wither row being exactly the default payload), and its OWN document is
/// refused by `HotBoundary::from_canonical` with this same field and detail —
/// checked by feeding the oracle's printed document through the boundary on
/// 2026-09-23. So this is the crate's standing admission ceiling for a deck
/// Wither, not something the opening introduced, and it is a refusal by name
/// rather than a silently different document. The pre-hook document still
/// pins the payload the opening wrote.
#[test]
fn a_deck_wither_carries_the_default_payload_and_stops_at_the_aeonglass_gate() {
    let mut case = empty_belt_case();
    deck_row(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "CARD.WITHER"}),
    );
    let built = pre_hook(&case).expect("the pre-hook opening builds");
    let wither: Vec<Value> = card_named(&built.document, "WITHER");
    assert_eq!(wither.len(), 1);
    assert_eq!(
        wither[0]["physical_state"],
        serde_json::json!(["PHYSICAL_CARD_STATE", [], 0, false, []])
    );
    let refusal = open(&case).expect_err("the boundary's Aeonglass gate refuses");
    assert_eq!(refusal.class(), "boundary_unrepresentable");
    assert!(
        refusal
            .to_string()
            .contains("Aeonglass owner/counters/countdown/Wither state is not exact"),
        "{refusal}"
    );
}

/// A saved The Scythe row, as `save['players'][0]['deck']` spells it.
fn scythe_row(current: i64, increased: i64, upgrade: i64) -> Value {
    let mut row = serde_json::json!({
        "floor_added_to_deck": 1,
        "id": "CARD.THE_SCYTHE",
        "props": {"ints": [
            {"name": "CurrentDamage", "value": current},
            {"name": "IncreasedDamage", "value": increased}]}
    });
    if upgrade != 0 {
        row["current_upgrade_level"] = Value::from(upgrade);
    }
    row
}

/// One oracle-printed The Scythe opening (#2827).
struct ScytheWitness {
    /// The inserted deck rows, in save-array order (row 0 first).
    rows: Vec<Value>,
    /// The oracle's `differential_digest` for the save, recorded as the
    /// provenance of the rows below (see the test's doc for why the Rust
    /// document cannot be digest-compared yet).
    oracle_digest: &'static str,
    /// The oracle's slot-7 payloads for the Scythe copies, in deck-row order.
    payloads: Value,
    /// The oracle's `player.scythe_deck_growth`.
    deck_growth: Value,
    /// The oracle's `player.exact_piles` (absent = its `false` default).
    exact_piles: Option<bool>,
}

/// A saved The Scythe copy enters with its growth and its `DeckVersion` row,
/// exactly as `start_combat` builds it, and opens to the oracle's document
/// (#2941).
///
/// Every value was printed by the oracle with the recipe above
/// `empty_belt_case`, the mutation being the rows inserted at the head of the
/// deck in the order listed (`scythe_row` spells each). The five shapes: a
/// grown copy, a fresh copy (growth 0, which skips `_card_add_damage_growth`
/// and must land on the same seven-field payload), an upgraded copy (the base
/// is still 13: `UpdateDamage` `0xee9a6`), two copies with different growth
/// (two deck rows, and the oracle's `exact_piles` deck rule), and an enchanted
/// copy (slots 2 and 7 together).
///
/// The oracle's post-deal document links each copy to its deck row (`0`,
/// `1`) while numbering it by pile position (`uid` 4, 5, 7). Until #2941 the
/// canonical boundary admitted a seven-field Scythe payload only as a
/// Thieving Hopper master-deck link, whose row *is* the uid; it now carries
/// an ordinary fight's link as `CardStates::scythe_deck_links`, so the
/// opening's document is compared whole with the oracle's digest.
#[test]
fn a_saved_scythe_copy_carries_its_growth_and_deck_row_and_opens() {
    let witnesses = [
        ScytheWitness {
            rows: vec![scythe_row(16, 3, 0)],
            oracle_digest: "bb4e3d3e150d4607c4f055a0d9f139ddd346d967e84b92eae6dff38560c40b16",
            payloads: serde_json::json!([["PHYSICAL_CARD_STATE", [], 3, false, [], 0, 0]]),
            deck_growth: serde_json::json!([[0, 3]]),
            exact_piles: None,
        },
        ScytheWitness {
            rows: vec![scythe_row(13, 0, 0)],
            oracle_digest: "db6388b2dafdb5f18a0f573bf3994f02c46b54cccf905c16be66e15b753fd249",
            payloads: serde_json::json!([["PHYSICAL_CARD_STATE", [], 0, false, [], 0, 0]]),
            deck_growth: serde_json::json!([[0, 0]]),
            exact_piles: None,
        },
        ScytheWitness {
            rows: vec![scythe_row(20, 7, 1)],
            oracle_digest: "ac189e226cb75647dea9c1f8bed7e5bbe0ecb228806b0c21909ca355fe179e40",
            payloads: serde_json::json!([["PHYSICAL_CARD_STATE", [], 7, false, [], 0, 0]]),
            deck_growth: serde_json::json!([[0, 7]]),
            exact_piles: None,
        },
        ScytheWitness {
            rows: vec![scythe_row(20, 7, 0), scythe_row(27, 14, 0)],
            oracle_digest: "71a268ab8c2a6726b3c3dfda3457fdcd5f01f0dabe7797487f01324936bb5883",
            payloads: serde_json::json!([
                ["PHYSICAL_CARD_STATE", [], 7, false, [], 0, 0],
                ["PHYSICAL_CARD_STATE", [], 14, false, [], 0, 1]
            ]),
            deck_growth: serde_json::json!([[0, 7], [1, 14]]),
            exact_piles: Some(true),
        },
        ScytheWitness {
            rows: vec![{
                let mut row = scythe_row(16, 3, 0);
                row["enchantment"] = serde_json::json!({"id": "ENCHANTMENT.SHARP", "amount": 2});
                row
            }],
            oracle_digest: "561c5a2592611bce5f5ea28d3e719c36550010a1414ac4dfd460a904ca48cec6",
            payloads: serde_json::json!([["PHYSICAL_CARD_STATE", [], 3, false, [], 0, 0]]),
            deck_growth: serde_json::json!([[0, 3]]),
            exact_piles: None,
        },
    ];
    for witness in witnesses {
        let mut case = empty_belt_case();
        for row in witness.rows.iter().rev() {
            deck_row(&mut case, row.clone());
        }
        let built = pre_hook(&case).expect("the pre-hook opening builds");
        let mut scythes = card_named(&built.document, "THE_SCYTHE");
        // Deck-row order: the payload's seventh field.
        scythes.sort_by_key(|card| card["physical_state"][6].as_u64());
        let payloads: Vec<Value> = scythes
            .iter()
            .map(|card| card["physical_state"].clone())
            .collect();
        assert_eq!(
            Value::Array(payloads),
            witness.payloads,
            "{}",
            witness.oracle_digest
        );
        for (card, row) in scythes.iter().zip(&witness.rows) {
            assert_eq!(
                card["upgrade"],
                row.get("current_upgrade_level")
                    .cloned()
                    .unwrap_or(Value::from(0))
            );
            match row.get("enchantment") {
                Some(_) => assert_eq!(card["enchantment"], serde_json::json!(["SHARP", 2])),
                None => assert!(card.get("enchantment").is_none()),
            }
        }
        assert_eq!(
            built.document.player.get("scythe_deck_growth"),
            Some(&witness.deck_growth),
            "{}",
            witness.oracle_digest
        );
        assert_eq!(
            built.document.player.get("exact_piles"),
            witness.exact_piles.map(Value::from).as_ref(),
            "{}",
            witness.oracle_digest
        );
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{refusal}"));
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            witness.oracle_digest
        );
    }
}

/// The Scythe's saved props outside the native domain refuse by name, each
/// one a save the oracle also refuses (printed with the recipe above
/// `empty_belt_case`: *"violate CurrentDamage == 13 + IncreasedDamage"* or
/// *"are not the exact two native integer fields"*), except the last row,
/// which is the validator's one documented narrowing: the oracle ignores a
/// second key of `props` and roots that save (digest `e5ca8fae…`, the same
/// document as the first Scythe witness), this refuses it.
#[test]
fn a_scythe_copy_outside_the_native_domain_refuses() {
    for props in [
        // No props at all.
        Value::Null,
        // `CurrentDamage != 13 + IncreasedDamage`.
        serde_json::json!({"ints": [
            {"name": "CurrentDamage", "value": 9},
            {"name": "IncreasedDamage", "value": 3}]}),
        // A negative growth that satisfies the relation.
        serde_json::json!({"ints": [
            {"name": "CurrentDamage", "value": 11},
            {"name": "IncreasedDamage", "value": -2}]}),
        // A stranger field in place of one of the two.
        serde_json::json!({"ints": [
            {"name": "CurrentDamage", "value": 16},
            {"name": "Stranger", "value": 3}]}),
        // A duplicated field.
        serde_json::json!({"ints": [
            {"name": "IncreasedDamage", "value": 3},
            {"name": "IncreasedDamage", "value": 3}]}),
        // Genetic Algorithm's names on a Scythe.
        serde_json::json!({"ints": [
            {"name": "CurrentBlock", "value": 4},
            {"name": "IncreasedBlock", "value": 3}]}),
        // Extreme values: `13 + IncreasedDamage` must refuse, not overflow.
        serde_json::json!({"ints": [
            {"name": "CurrentDamage", "value": i64::MIN},
            {"name": "IncreasedDamage", "value": i64::MAX}]}),
        // The narrowing: a second `props` key.
        serde_json::json!({"ints": [
            {"name": "CurrentDamage", "value": 16},
            {"name": "IncreasedDamage", "value": 3}], "bools": []}),
    ] {
        let mut case = empty_belt_case();
        let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": "CARD.THE_SCYTHE"});
        if !props.is_null() {
            row["props"] = props.clone();
        }
        deck_row(&mut case, row);
        let refusal = open(&case).expect_err("an inexact payload refuses");
        assert_eq!(refusal.class(), "card_entry_props_not_exact", "{props}");
        assert!(refusal.to_string().starts_with("THE_SCYTHE"), "{refusal}");
    }
}

/// High-tier review finding P1-3 (#2544): Ember Tea was excluded from the
/// room-entry relic gate and then never seeded or applied.
///
/// Mutation: `save['players'][0]['relics'].append({'floor_added_to_deck': 1,
/// 'id': 'RELIC.EMBER_TEA', 'props': {'ints':
/// [{'name': 'CombatsLeft', 'value': 3}]}})`.
#[test]
fn an_ember_tea_charge_of_three_grants_strength_and_decrements() {
    let mut case = empty_belt_case();
    relic(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "RELIC.EMBER_TEA",
            "props": {"ints": [{"name": "CombatsLeft", "value": 3}]}}),
    );
    let opening = open(&case).expect("an Ember Tea fight opens");
    assert_eq!(
        opening.document.player.get("strength"),
        Some(&Value::from(2)),
        "EmberTea applies its CanonicalVars Strength on entering the room"
    );
    assert_eq!(
        opening.document.player.get("ember_tea_combats_left"),
        Some(&Value::from(2)),
        "and the persistent charge decrements after the awaited Apply"
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "41ab24d35de2108f08d9dcfd81632bd3cc3051bc88e3a90fb082f75a155598a0"
    );
}

/// The grant goes through the engine's own owner-Strength command, so Ruined
/// Helmet's first-positive doubling and its latch are the engine's single
/// implementation rather than a second copy in the opening.
#[test]
fn ruined_helmet_doubles_the_ember_tea_grant_and_latches() {
    let mut case = empty_belt_case();
    relic(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "RELIC.EMBER_TEA",
            "props": {"ints": [{"name": "CombatsLeft", "value": 3}]}}),
    );
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.RUINED_HELMET"}),
    );
    let opening = open(&case).expect("Ember Tea with Ruined Helmet opens");
    assert_eq!(
        opening.document.player.get("strength"),
        Some(&Value::from(4))
    );
    assert_eq!(
        opening.document.player.get("ruined_helmet_used"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        opening.document.player.get("ember_tea_combats_left"),
        Some(&Value::from(2))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "f74bcdf14b78d4c418b5156cc807271259d27654ca9d0c6d6dd08220aa34ed62"
    );

    // A second source with a DIFFERENT amount makes the doubling depend on
    // unrecorded acquisition order, and the oracle refuses the same fight:
    // `RUINED_HELMET with distinct AfterRoomEntered Strength sources
    // [('RELIC.SWORD_OF_JADE', 3), ('RELIC.EMBER_TEA', 2)]`.
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.SWORD_OF_JADE"}),
    );
    let refusal = open(&case).expect_err("distinct Strength amounts refuse");
    assert_eq!(refusal.class(), "ruined_helmet_strength_order");
    assert!(
        refusal.to_string().contains("RELIC.SWORD_OF_JADE=3"),
        "{refusal}"
    );
}

/// An untouched Ember Tea (its constructor's charge of 5,
/// `EmberTea::.ctor` RVA `0x92fdf` IL_0002) opens, grants its Strength and
/// leaves 4 (#3381). The boundary's compact counter used to stop at 4, so the
/// pre-hook document carrying 5 refused as `ember_tea_combats_left` out of
/// domain (TZZ1FU1T6K9G n24). The boundary now takes 5 and still refuses 6.
#[test]
fn a_fresh_ember_tea_charge_of_five_opens() {
    let mut case = empty_belt_case();
    relic(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "RELIC.EMBER_TEA",
            "props": {"ints": [{"name": "CombatsLeft", "value": 5}]}}),
    );
    let opening = open(&case).unwrap_or_else(|refusal| panic!("opens: {refusal}"));
    assert_eq!(
        opening.document.player.get("strength"),
        Some(&Value::from(2))
    );
    assert_eq!(
        opening.document.player.get("ember_tea_combats_left"),
        Some(&Value::from(4))
    );
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
    for (charge, accepted) in [(5, true), (6, false)] {
        let mut document = opening.document.clone();
        document
            .player
            .insert("ember_tea_combats_left".to_string(), Value::from(charge));
        let loaded = crate::boundary::HotBoundary::from_canonical(&document, &catalog);
        assert_eq!(loaded.is_ok(), accepted, "charge {charge}");
        if let Ok(state) = loaded {
            assert_eq!(state.ember_tea_combats_left(), 5);
            assert!(state.relic_state_is_exact());
        }
    }
}

#[test]
fn an_ember_tea_counter_outside_its_native_domain_refuses() {
    for counter in [Value::from(-1), Value::from(6), Value::Null] {
        let mut case = empty_belt_case();
        let props = if counter.is_null() {
            serde_json::json!({})
        } else {
            serde_json::json!({"ints": [{"name": "CombatsLeft", "value": counter}]})
        };
        relic(
            &mut case,
            serde_json::json!({
                "floor_added_to_deck": 1, "id": "RELIC.EMBER_TEA", "props": props}),
        );
        let refusal = open(&case).expect_err("an unseeded charge refuses");
        assert_eq!(refusal.class(), "relic_counter_not_exact", "{counter}");
        assert!(refusal.to_string().contains("RELIC.EMBER_TEA"), "{refusal}");
    }
}

/// Every room-entry Strength source the oracle lists reaches
/// [`super::ruined_helmet_room_entry_strength_is_ordered`] counted: none is
/// still behind the body gate. (`RELIC.GIRYA` left it when #2827 modeled its
/// lifts, and `RELIC.SLING_OF_COURAGE` when #2827 item B modeled its elite
/// Strength; `sling_of_courage_opens_and_matches_the_oracle` pins its row.)
#[test]
fn no_room_entry_strength_source_is_still_gated_above() {
    for relic in [
        "RELIC.VAJRA",
        "RELIC.SLING_OF_COURAGE",
        "RELIC.SWORD_OF_JADE",
        "RELIC.GIRYA",
        "RELIC.EMBER_TEA",
        "RELIC.RED_SKULL",
    ] {
        assert!(
            !super::OPENING_WINDOW_RELIC_BODIES.contains(&relic),
            "{relic} would refuse before the Ruined Helmet gate counts it"
        );
    }
}

/// `RELIC.VAJRA` grants one Strength on entering a combat room (#2827).
///
/// `Vajra/<AfterRoomEntered>d__6::MoveNext` (`0x333abc`) applies
/// `StrengthPower` for `Decimal::One` at `IL_0062`. Every digest here was
/// printed by the oracle with the recipe above `empty_belt_case`, appending
/// `{'floor_added_to_deck': 1, 'id': 'RELIC.VAJRA'}` (plus the Ember Tea row
/// of [`an_ember_tea_charge_of_three_grants_strength_and_decrements`] or
/// `RELIC.RUINED_HELMET` where named), so these compare against Python rather
/// than transcribing Rust.
#[test]
fn a_vajra_save_grants_one_strength_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.VAJRA")).expect("Vajra opens");
    assert_eq!(
        opening.document.player.get("strength"),
        Some(&Value::from(1))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "e1c1348d5aadaa55a67c72280f83ac814bacf7f0e4b36cd64db6c1e26663df81"
    );
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
}

/// Vajra's grant goes through the engine's owner-Strength command, so Ruined
/// Helmet doubles it and latches; with Ember Tea both grants stack; and with
/// both plus Ruined Helmet the doubled amount depends on unrecorded
/// acquisition order, which the oracle refuses by the same name.
#[test]
fn vajra_stacks_with_ember_tea_and_ruined_helmet_like_the_oracle() {
    let tea = serde_json::json!({
        "floor_added_to_deck": 1, "id": "RELIC.EMBER_TEA",
        "props": {"ints": [{"name": "CombatsLeft", "value": 3}]}});
    let helmet = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.RUINED_HELMET"});

    let mut with_helmet = with_relic("RELIC.VAJRA");
    relic(&mut with_helmet, helmet.clone());
    let opening = open(&with_helmet).expect("Vajra with Ruined Helmet opens");
    assert_eq!(
        opening.document.player.get("strength"),
        Some(&Value::from(2))
    );
    assert_eq!(
        opening.document.player.get("ruined_helmet_used"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "a9116df281dadefb317be60042c1d08403313561496c0cf390738ee1f7324c36"
    );

    let mut with_tea = with_relic("RELIC.VAJRA");
    relic(&mut with_tea, tea);
    let opening = open(&with_tea).expect("Vajra with Ember Tea opens");
    assert_eq!(
        opening.document.player.get("strength"),
        Some(&Value::from(3))
    );
    assert_eq!(
        opening.document.player.get("ember_tea_combats_left"),
        Some(&Value::from(2))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "386a157c960970a6a5d682ff15284d56af9a2c906c3dc5657a6d86c84181f098"
    );

    // Oracle: `RUINED_HELMET with distinct AfterRoomEntered Strength sources
    // [('RELIC.VAJRA', 1), ('RELIC.EMBER_TEA', 2)]`.
    relic(&mut with_tea, helmet);
    let refusal = open(&with_tea).expect_err("distinct Strength amounts refuse");
    assert_eq!(refusal.class(), "ruined_helmet_strength_order");
    assert!(refusal.to_string().contains("RELIC.VAJRA=1"), "{refusal}");
    assert!(
        refusal.to_string().contains("RELIC.EMBER_TEA=2"),
        "{refusal}"
    );
}

/// `RELIC.CRACKED_CORE` channels one Lightning on the first turn-start walk
/// (#2827).
///
/// `CrackedCore/<BeforeSideTurnStart>d__7::MoveNext` (`0x3221d4`); the body is
/// `engine::relics::cracked_core_before_side_turn_start`. On this Ironclad save
/// the base slot count is zero, so `channel` bootstraps a one-slot queue,
/// the oracle's `[['LIGHTNING', None]]` with `orb_slots` 1. Before #2827
/// every corpus fight holding this relic produced a document missing that
/// queue, which is why it was gated. The Metronome case proves the channel
/// runs through the shared command (Metronome counts channels), not a direct
/// queue write. Digests printed by the oracle with the recipe above
/// `empty_belt_case`.
#[test]
fn a_cracked_core_save_channels_one_lightning_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.CRACKED_CORE")).expect("Cracked Core opens");
    assert_eq!(
        opening.document.player.get("orbs"),
        Some(&serde_json::json!([["LIGHTNING", null]]))
    );
    assert_eq!(
        opening.document.player.get("orb_slots"),
        Some(&Value::from(1))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "7a93a212f688b685d15ce420f3b08812aab23805fa02524a476aa411f24327f8"
    );

    let mut with_metronome = with_relic("RELIC.CRACKED_CORE");
    relic(
        &mut with_metronome,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.METRONOME"}),
    );
    let opening = open(&with_metronome).expect("Cracked Core with Metronome opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "7471cae8098b289b1a3fbd861317bd0a627d9f70ddcb32a4a1e904bc6755c9a1"
    );
}

fn with_voltaic(mut case: Value, upgrade: i64) -> Value {
    let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": "CARD.VOLTAIC"});
    if upgrade != 0 {
        row["current_upgrade_level"] = Value::from(upgrade);
    }
    deck_row(&mut case, row);
    case
}

fn opens_and_admits(case: &Value, what: &str) -> Opening {
    let opening = open(case).unwrap_or_else(|refusal| panic!("{what} opens: {refusal}"));
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
        .unwrap_or_else(|refusal| panic!("{what} catalog: {refusal}"));
    let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
        .unwrap_or_else(|refusal| panic!("{what} loads: {refusal}"));
    crate::engine::admission::admit(&opening.document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("{what} admits: {refusal}"));
    opening
}

/// Voltaic's Lightning count is seeded by the opening (#3003).
///
/// See `voltaic_lightning_channeled_seed` for the IL: Voltaic counts the
/// combat's `OrbChanneledEntry` Lightning history, which is empty at combat
/// start, so a Voltaic deck opens at `0` and a deck without one keeps the
/// `-1` sentinel (the field elided). Before #3003 the opening never wrote the
/// field, and `engine::admission`'s Voltaic/sentinel pairing refused every
/// Voltaic root as `OrbState`. Cracked Core's turn-one `BeforeSideTurnStart`
/// Lightning runs through the shared channel command, so beside a Voltaic it
/// is counted (`1`) and without one it is not.
#[test]
fn a_voltaic_deck_opens_with_its_lightning_count_and_admits() {
    let control = opens_and_admits(&empty_belt_case(), "the control");
    assert_eq!(control.document.player.get("lightning_channeled"), None);

    for upgrade in [0, 1] {
        let opening = opens_and_admits(
            &with_voltaic(empty_belt_case(), upgrade),
            &format!("Voltaic L{upgrade}"),
        );
        assert_eq!(
            opening.document.player.get("lightning_channeled"),
            Some(&Value::from(0)),
            "Voltaic L{upgrade}"
        );
    }

    let opening = opens_and_admits(
        &with_voltaic(with_relic("RELIC.CRACKED_CORE"), 0),
        "Voltaic + Cracked Core",
    );
    assert_eq!(
        opening.document.player.get("orbs"),
        Some(&serde_json::json!([["LIGHTNING", null]]))
    );
    assert_eq!(
        opening.document.player.get("lightning_channeled"),
        Some(&Value::from(1))
    );

    let opening = opens_and_admits(&with_relic("RELIC.CRACKED_CORE"), "Cracked Core alone");
    assert_eq!(opening.document.player.get("lightning_channeled"), None);
}

/// `document` with the `lightning_channeled: 0` seed that #3389 added for a
/// Voltaic reachable only by generation removed, after asserting it is there
/// exactly when `seeded`.
///
/// The frozen oracle's opening digests predate #3389: it seeded the count
/// only for a deck Voltaic. A deck-only opening is otherwise unchanged, so
/// stripping the one field recovers the oracle's document.
/// #3660: the opening writes the bookkeeping record itself, and the oracle
/// digests above are compared with it removed, so the record is pinned here:
/// present, with exactly the bits its deck's closure keeps, and absent for a
/// deck that keeps none.
#[test]
fn the_opening_records_exactly_the_bookkeeping_its_deck_keeps() {
    for (cards, expected) in [
        (&[][..], None),
        (&["MISERY"][..], Some(serde_json::json!(["misery_ledger"]))),
        (
            &["NORMALITY"][..],
            Some(serde_json::json!(["normality_count"])),
        ),
        (
            &["THRUMMING_HATCHET"][..],
            Some(serde_json::json!(["self_return_uids"])),
        ),
        (
            &["MISERY", "NORMALITY", "THRUMMING_HATCHET"][..],
            Some(serde_json::json!([
                "misery_ledger",
                "normality_count",
                "self_return_uids"
            ])),
        ),
    ] {
        let opening = open(&owner_deck_with("CHARACTER.IRONCLAD", cards))
            .unwrap_or_else(|refusal| panic!("{cards:?} opens: {refusal}"));
        assert_eq!(
            opening.document.player.get("session_bookkeeping"),
            expected.as_ref(),
            "{cards:?}"
        );
        // The record is the opening catalog's own: loading the document
        // without it derives the same bits.
        let mut without = opening.document.clone();
        without.player.remove("session_bookkeeping");
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&without).unwrap();
        let state = crate::boundary::HotBoundary::from_canonical(&without, &catalog).unwrap();
        assert_eq!(
            crate::boundary::HotBoundary::try_to_canonical(&state, &catalog).unwrap(),
            opening.document,
            "{cards:?}"
        );
    }
}

/// The document as the frozen Python oracle would have written it: without
/// Rust-only provenance markers (`session_bookkeeping` #3660,
/// `unlock_profile_recorded`). The oracle digests below were taken before
/// those records existed.
fn python_view(
    document: &crate::canonical::CanonicalStateV2,
) -> crate::canonical::CanonicalStateV2 {
    let mut document = document.clone();
    document.player.remove("session_bookkeeping");
    document.player.remove("unlock_profile_recorded");
    document
}

fn without_generated_voltaic_seed(
    document: &crate::canonical::CanonicalStateV2,
    seeded: bool,
) -> crate::canonical::CanonicalStateV2 {
    let mut document = python_view(document);
    let seed = document.player.remove("lightning_channeled");
    assert_eq!(seed, seeded.then(|| Value::from(0)), "the #3389 seed");
    document
}

fn admits_as_loaded(document: &crate::canonical::CanonicalStateV2) -> Result<(), String> {
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document)
        .map_err(|refusal| refusal.to_string())?;
    let state = crate::boundary::HotBoundary::from_canonical(document, &catalog)
        .map_err(|refusal| refusal.to_string())?;
    crate::engine::admission::admit(document, &state, &catalog)
        .map(|_| ())
        .map_err(|refusal| refusal.to_string())
}

/// A Voltaic reachable only by generation is counted from combat start
/// (#3389), one assertion block per branch of the seed and of
/// `engine::admission::lightning_channeled_tracking_is_admissible`.
///
/// Voltaic's multiplier reads the combat's `OrbChanneledEntry` history
/// (`<>c::<get_CanonicalVars>b__5_0`, RVA `0x3c6c9c`, `IL_0019`–`IL_0039`),
/// which exists whether or not a Voltaic does, so a Skill Potion Voltaic
/// counts the Lightning channeled before it was generated. The opening
/// therefore seeds the count for any closure Voltaic, not only a deck one.
#[test]
fn a_generation_reachable_voltaic_opens_tracked_and_admits() {
    use crate::ids::CardId;
    let voltaic = crate::catalog::CardIdentity {
        id: CardId::Voltaic,
        upgrade: 0,
        enchantment: None,
    };
    let in_a_pile = |document: &crate::canonical::CanonicalStateV2| {
        document
            .piles
            .values()
            .flatten()
            .any(|card| card.id == "VOLTAIC")
    };

    // Skill Potion, full profile: Voltaic is in the closure and in no pile,
    // and the opening seeds its count.
    let (document, catalog, state) =
        generation_potion_root_with("CHARACTER.DEFECT", "SKILL_POTION", &[], &[]);
    assert!(
        catalog.atom(&voltaic).is_some(),
        "Skill Potion reaches Voltaic"
    );
    assert!(crate::engine::admission::closure_holds_voltaic(&catalog));
    assert!(!in_a_pile(&document));
    assert_eq!(
        document.player.get("lightning_channeled"),
        Some(&Value::from(0))
    );
    assert_eq!(state.orbs.lightning_channeled(), 0);
    crate::engine::admit(&document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("the tracked root admits: {refusal}"));

    // The same root untracked still admits: only a generated Voltaic can
    // read it, and `channel_voltaic` refuses that play by name.
    let mut untracked = document.clone();
    untracked.player.remove("lightning_channeled");
    assert_eq!(admits_as_loaded(&untracked), Ok(()));

    // Control: a Block Potion closure holds no Voltaic. The count stays
    // untracked at the opening. A count beside no Voltaic has no reader and
    // is admitted (#3877): it is what a fight holds once the potion that put
    // a Voltaic in its closure has been used.
    let (control, control_catalog, _) =
        generation_potion_root_with("CHARACTER.DEFECT", "BLOCK_POTION", &[], &[]);
    assert!(control_catalog.atom(&voltaic).is_none());
    assert!(!crate::engine::admission::closure_holds_voltaic(
        &control_catalog
    ));
    assert_eq!(control.player.get("lightning_channeled"), None);
    assert_eq!(admits_as_loaded(&control), Ok(()));
    let mut forced = control.clone();
    forced
        .player
        .insert("lightning_channeled".to_string(), Value::from(0));
    assert_eq!(admits_as_loaded(&forced), Ok(()));

    // A physically present Voltaic still needs its count.
    let present = opens_and_admits(&with_voltaic(empty_belt_case(), 0), "Voltaic L0");
    assert!(in_a_pile(&present.document));
    let mut present_untracked = present.document.clone();
    present_untracked.player.remove("lightning_channeled");
    assert!(
        admits_as_loaded(&present_untracked)
            .unwrap_err()
            .contains("unsupported orb queue state")
    );
}

/// `RELIC.BOUND_PHYLACTERY` summons a 1/1 Osty at combat start (#2827).
///
/// `BoundPhylactery/<BeforeCombatStart>d__8::MoveNext` (`0x3206b8`) calls
/// `SummonPet`, which is `OstyCmd::Summon(Owner, Summon = Decimal::One)`
/// (`0x32077c`, `IL_0039`). The body is
/// `engine::phylactery_before_combat_start`. The oracle projects
/// `ally: ['OSTY', 1, 1]` for this save, and the digest is the one it printed
/// with the recipe above `empty_belt_case`. This is not the control: a gate
/// that dropped the relic would still carry `bound_phylactery` but no Osty.
#[test]
fn a_bound_phylactery_save_summons_a_one_hp_osty_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.BOUND_PHYLACTERY")).expect("Bound Phylactery opens");
    assert_eq!(
        opening.document.player.get("ally"),
        Some(&serde_json::json!(["OSTY", 1, 1]))
    );
    assert_eq!(
        oracle_pet_digest(&opening.document, 3),
        "b713cf098f445f0f30bc21a45ff690242e77f5eed3db6e56e1542e48a8e25c21"
    );
}

/// `RELIC.BYRDPIP` adds its 9999/9999 passive pet at combat start (#2827).
///
/// `Byrdpip/<BeforeCombatStart>d__17::MoveNext` (`0x321120`) calls
/// `SummonPet`, which is `PlayerCmd::AddPet<Byrdpip>(Owner)` (`0x3211e4`,
/// `IL_0023`). The body is `engine::passive_relic_pets_before_combat_start`.
/// The oracle projects `relic_pets: [['BYRDPIP', 0, 9999, 9999]]` for this
/// save, and the digest is the one it printed with the recipe above
/// `empty_belt_case`.
#[test]
fn a_byrdpip_save_adds_its_passive_pet_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.BYRDPIP")).expect("Byrdpip opens");
    assert_eq!(
        opening.document.player.get("relic_pets"),
        Some(&serde_json::json!([["BYRDPIP", 0, 9999, 9999]]))
    );
    assert_eq!(
        oracle_pet_digest(&opening.document, 3),
        "ea7fce5cfa1d02c745256e15dbcd3f93452d64a091a7a44941e5aa580e9bfafc"
    );
}

/// `RELIC.PAELS_LEGION` adds its passive pet at combat start and leaves its
/// cooldown at the ready value through turn 1's `AfterSideTurnStart` (#2827).
///
/// `PaelsLegion/<BeforeCombatStart>d__32::MoveNext` (`0x32cbc4`) calls
/// `SummonPet` → `PlayerCmd::AddPet<PaelsLegion>(Owner)` (`0x32cc88`,
/// `IL_0023`). The turn-1 tick (`<AfterSideTurnStart>d__36`, `0x32c9d4`) runs
/// in `engine::relics::after_side_turn_start`. The cooldown starts at 0,
/// so the tick changes nothing the oracle projects. Digest printed by the
/// oracle with the recipe above `empty_belt_case`.
#[test]
fn a_paels_legion_save_adds_its_passive_pet_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.PAELS_LEGION")).expect("Pael's Legion opens");
    let player = &opening.document.player;
    assert_eq!(
        player.get("relic_pets"),
        Some(&serde_json::json!([["PAELS_LEGION", 0, 9999, 9999]]))
    );
    assert_eq!(
        player.get("paels_legion_cooldown"),
        Some(&serde_json::json!(0))
    );
    assert_eq!(
        oracle_pet_digest(&opening.document, 3),
        "afad72d068b70a6dce04d7227f58dcfc59136e63618220eca397f70bbc17376e"
    );
}

/// Both pets together, in both acquisition orders (#2827).
///
/// The oracle sorts the pet roster by kind (frozen Python `start_combat`, deleted #2827), so
/// `relic_pets` is the same either way. The digests differ only because
/// `relics_entering` keeps the save's order. Each is the oracle's, from the
/// recipe above `empty_belt_case` with both relics appended in the stated
/// order.
#[test]
fn byrdpip_and_paels_legion_together_match_the_oracle_in_either_order() {
    let pets = serde_json::json!([["BYRDPIP", 0, 9999, 9999], ["PAELS_LEGION", 0, 9999, 9999]]);
    for (order, digest) in [
        (
            ["RELIC.BYRDPIP", "RELIC.PAELS_LEGION"],
            "f7cbb5e9cb6e850b7e108e74968c39cd1df829f18a187cd2345fc447504447ee",
        ),
        (
            ["RELIC.PAELS_LEGION", "RELIC.BYRDPIP"],
            "58ca4b92b9d2f7eea178507606fb4cf81dea10011ee739117ca7f0840ba4d035",
        ),
    ] {
        let mut case = empty_belt_case();
        for id in order {
            relic(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": id}),
            );
        }
        let opening = open(&case).expect("both pets open");
        assert_eq!(opening.document.player.get("relic_pets"), Some(&pets));
        assert_eq!(oracle_pet_digest(&opening.document, 4), digest, "{order:?}");
    }
}

/// The Hand as `(id, upgrade)`, in pile order.
fn hand_levels(document: &crate::canonical::CanonicalStateV2) -> Vec<(String, i64)> {
    document.piles["hand"]
        .iter()
        .map(|card| (card.id.clone(), card.upgrade))
        .collect()
}

/// Every monster's `hp`, in roster order.
fn monster_hps(document: &crate::canonical::CanonicalStateV2) -> Vec<Value> {
    document
        .monsters
        .iter()
        .map(|monster| monster.get("hp").cloned().unwrap_or(Value::Null))
        .collect()
}

/// `RELIC.FESTIVE_POPPER` deals 9 unpowered damage to every hittable enemy on
/// the first `AfterPlayerTurnStart` walk (#2827).
///
/// `FestivePopper/<AfterPlayerTurnStart>d__4::MoveNext` (`0x324b94`); the body
/// is `engine::relics::festive_popper_after_player_turn_start`. The two
/// Toadpoles open at 26 and 25 in the control ([`EMPTY_BELT_DIGEST`]) and at 17
/// and 16 here, which is the oracle's document value for value. Popper beside
/// Emotion Chip is admitted by the oracle and runs in the shared fixed suffix,
/// so it is pinned too. Digests printed by the oracle with the recipe above
/// `empty_belt_case`.
#[test]
fn a_festive_popper_save_hits_every_enemy_for_nine_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.FESTIVE_POPPER")).expect("Festive Popper opens");
    assert_eq!(
        monster_hps(&opening.document),
        vec![Value::from(17), Value::from(16)]
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "7f60abeccd6577aa7b2d075ab4cea4e9790d38c43c93f33de5e3ab1536f968f1"
    );

    let mut with_chip = with_relic("RELIC.FESTIVE_POPPER");
    relic(
        &mut with_chip,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.EMOTION_CHIP"}),
    );
    let opening = open(&with_chip).expect("Festive Popper with Emotion Chip opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "2881e436341c2c670d33cfe5b9cca3416cbd30fc12c88b6e7890e57682c5351b"
    );
}

/// `RELIC.BELLOWS` upgrades the dealt Hand once on the first
/// `AfterPlayerTurnStart` walk (#2827).
///
/// `Bellows::AfterPlayerTurnStart` (`0x906dc`, synchronous); the body is
/// `engine::relics::bellows_after_player_turn_start`. Three shapes:
///
/// * the starter Hand, every card taken from level 0 to 1;
/// * a deck with a Curse (`CLUMSY`, not upgradable) and `BASH`+1 (already at
///   its maximum) dealt into the Hand: both are skipped, and the rest upgrade.
///   `CardCmd.Upgrade` skips a card it cannot upgrade instead of refusing;
/// * Bellows with Festive Popper, the two new bodies in the one suffix.
///
/// Digests printed by the oracle with the recipe above `empty_belt_case`, the
/// deck rows inserted at index 0 as `{'floor_added_to_deck': 1, 'id': …,
/// 'current_upgrade_level': …}` in the order listed.
#[test]
fn a_bellows_save_upgrades_the_opening_hand_once_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.BELLOWS")).expect("Bellows opens");
    assert!(
        hand_levels(&opening.document)
            .iter()
            .all(|(_, upgrade)| *upgrade == 1),
        "{:?}",
        hand_levels(&opening.document)
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "86fd00018bcde6785d1ae8bcf71598955c07ff7cc75057f4a5cfabe4977c0352"
    );

    let mut mixed = with_relic("RELIC.BELLOWS");
    // Inserted at index 0 one by one, so the listed order is reversed in the
    // save, exactly as the oracle's recipe inserts them.
    for (id, level) in [
        ("CARD.BASH", 1),
        ("CARD.BASH", 1),
        ("CARD.CLUMSY", 0),
        ("CARD.CLUMSY", 0),
        ("CARD.STRIKE_IRONCLAD", 1),
    ] {
        let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": id});
        if level > 0 {
            row["current_upgrade_level"] = Value::from(level);
        }
        deck_row(&mut mixed, row);
    }
    let opening = open(&mixed).expect("Bellows with a mixed deck opens");
    // v0.113.0 (#4181): the child-Rng shuffle's deal; Clumsy and a maxed
    // Bash are still dealt, and both still stay as they were.
    assert_eq!(
        hand_levels(&opening.document),
        [
            ("STRIKE_IRONCLAD", 1),
            ("CLUMSY", 0),
            ("BASH", 1),
            ("STRIKE_IRONCLAD", 1),
            ("BASH", 1),
        ]
        .map(|(id, level)| (id.to_string(), level))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "f65fc0db12d5d9a2f1d6b6955e152179b957ffbfa3ee4de943390f9d70982da6"
    );

    let mut with_popper = with_relic("RELIC.BELLOWS");
    relic(
        &mut with_popper,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.FESTIVE_POPPER"}),
    );
    let opening = open(&with_popper).expect("Bellows with Festive Popper opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "892768e17cabcd939bb63f9d8abe82d05fb52b1f03b951abe32c87da1500713d"
    );
}

/// The same-`AfterPlayerTurnStart` co-ownerships the oracle **admits** beside
/// Bellows open digest-equal to it (#2827).
///
/// Both engines run the hook as one fixed suffix, and `start_combat` admits
/// Bellows beside each of these. So the order Rust runs them in has to be the
/// oracle's, and it is, peer by peer. Mercury Hourglass is a template relic, so
/// this also pins that the hand-authored suffix runs before
/// `_fire_relic_templates(s, "AfterPlayerTurnStart")`. Digests printed by the
/// oracle with the recipe above `empty_belt_case`.
#[test]
fn bellows_beside_each_oracle_admitted_peer_matches_the_oracle() {
    for (peer, digest) in [
        (
            "RELIC.MR_STRUGGLES",
            "195143ec082f7bc477d7a7ca8447e6b89be3a1aff783f6a21ad814206816c5da",
        ),
        (
            "RELIC.MERCURY_HOURGLASS",
            "76c5f1ad96cb2715fe9dada6c1996482a3fa481482c8775d91bc4f63243b7642",
        ),
        (
            "RELIC.ROYAL_POISON",
            "3ed041580b6e14604af2dd20a3242d39c04b3ec36ba72f1d76e94cb5b0cfcf69",
        ),
        (
            "RELIC.EMOTION_CHIP",
            "fe9cd570a92d85d7ee48c007f27f359761e927adc9e494af6f8f428ce71f8df1",
        ),
    ] {
        let mut case = with_relic("RELIC.BELLOWS");
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": peer}),
        );
        let opening = open(&case).unwrap_or_else(|refusal| panic!("Bellows + {peer}: {refusal}"));
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "Bellows + {peer}"
        );
    }
}

/// Every same-`AfterPlayerTurnStart` co-ownership the oracle refuses around
/// the two new bodies refuses here too, by name (#2827).
///
/// Each pair below was fed to the oracle on the fixture save, and each raised
/// `NotImplementedError` in `start_combat`. Gambling Chip and Toasty Mittens
/// refuse for their peers (frozen Python, deleted #2827). Choices Paradox and
/// Vexing Puzzlebox refuse on this save for its partial unlock, ahead of their
/// peer rule. Bone Tea refuses beside Popper
/// once its charge is live. The enemy-damage count and Royal Poison refuse. Rust refuses all of them by
/// [`OpeningRefusal::TurnStartRelicOrderUnrecorded`] instead of emitting a
/// fixed-order document, which the pre-#2827 gate did only because it refused
/// the two relics outright.
///
/// The gate stands for an **unvouched** inventory only (#3635): the fixture's
/// save vouches for its inventory, so each case clears that vouch, as a
/// `.run`-only root has it. Vouched, every pair opens, because the engine
/// runs the hook's relic bodies in recorded order
/// (`every_same_hook_pair_around_bellows_and_popper_opens_on_a_vouched_inventory`).
#[test]
fn the_oracles_same_hook_refusals_around_bellows_and_popper_refuse_by_name() {
    let cases = [
        ("RELIC.BELLOWS", "RELIC.GAMBLING_CHIP"),
        ("RELIC.BELLOWS", "RELIC.TOASTY_MITTENS"),
        ("RELIC.BELLOWS", "RELIC.CHOICES_PARADOX"),
        ("RELIC.BELLOWS", "RELIC.VEXING_PUZZLEBOX"),
        ("RELIC.FESTIVE_POPPER", "RELIC.CHOICES_PARADOX"),
        ("RELIC.FESTIVE_POPPER", "RELIC.BONE_TEA"),
        ("RELIC.FESTIVE_POPPER", "RELIC.MR_STRUGGLES"),
        ("RELIC.FESTIVE_POPPER", "RELIC.ROYAL_POISON"),
    ];
    for (owner, peer) in cases {
        let mut case = with_relic(owner);
        let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": peer});
        if peer == "RELIC.BONE_TEA" {
            row["props"] = serde_json::json!({"ints": [{"name": "CombatsLeft", "value": 1}]});
        }
        relic(&mut case, row);
        let mut facts = entry_facts(&case);
        facts.relic_entry.dispatch_ordered = false;
        let refusal = build_opening(&facts, &OpeningOptions::default()).unwrap_err();
        assert_eq!(
            refusal.class(),
            "turn_start_relic_order_unrecorded",
            "{owner} + {peer}: {refusal}"
        );
        assert!(refusal.to_string().contains(owner), "{refusal}");
        assert!(refusal.to_string().contains(peer), "{refusal}");
    }
}

/// #3635: on a vouched inventory the opening gate refuses none of those
/// pairs, in either recorded order. Whatever still refuses is not this gate.
#[test]
fn every_same_hook_pair_around_bellows_and_popper_opens_on_a_vouched_inventory() {
    for (owner, peer) in [
        ("RELIC.BELLOWS", "RELIC.GAMBLING_CHIP"),
        ("RELIC.BELLOWS", "RELIC.TOASTY_MITTENS"),
        ("RELIC.FESTIVE_POPPER", "RELIC.MR_STRUGGLES"),
        ("RELIC.FESTIVE_POPPER", "RELIC.ROYAL_POISON"),
        ("RELIC.BELLOWS", "RELIC.MR_STRUGGLES"),
    ] {
        for relics in [[owner, peer], [peer, owner]] {
            let opening = open_in_order(&relics, false, true)
                .unwrap_or_else(|refusal| panic!("{relics:?} opens: {refusal}"));
            let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
                .expect("the opened document builds a catalog");
            let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
                .expect("the opened document hydrates");
            crate::engine::admit(&opening.document, &state, &catalog)
                .unwrap_or_else(|refusal| panic!("{relics:?} is admitted: {refusal}"));
        }
    }
}

// ---------------------------------------------------------------------------
// Same-`AfterPlayerTurnStart` relic order read from the inventory (#2884)
// ---------------------------------------------------------------------------

/// [`coach_case`] holding `relics` in that inventory order, opened with the
/// inventory vouched for as dispatch order or not. A `full_profile` case also
/// records the `combat_orbs` stream, which a generation relic's pool reaches.
fn open_in_order(
    relics: &[&str],
    full_profile: bool,
    dispatch_ordered: bool,
) -> Result<Opening, OpeningRefusal> {
    let mut facts = entry_facts(&coach_case(None, relics, &[], full_profile, full_profile));
    facts.relic_entry.dispatch_ordered = dispatch_ordered;
    build_opening(&facts, &OpeningOptions::default())
}

fn monster_damage_taken(document: &crate::canonical::CanonicalStateV2) -> Vec<i64> {
    document
        .monsters
        .iter()
        .map(|monster| monster["max_hp"].as_i64().unwrap() - monster["hp"].as_i64().unwrap())
        .collect()
}

/// Resolve the opening's pending relic choice with its first legal action.
fn resolve_first_choice(opening: &Opening) -> (crate::hot::HotState, crate::catalog::Catalog) {
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
        .expect("the opened document builds a catalog");
    let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
        .expect("the opened document hydrates");
    let actions = crate::engine::legal_actions(&state, &catalog);
    assert!(
        actions
            .iter()
            .all(|action| matches!(action, crate::engine::Action::Select { .. })),
        "the opening waits on the relic choice: {actions:?}"
    );
    let next = crate::engine::apply_action(&state, &catalog, &actions[0])
        .expect("the relic choice resolves");
    (next.state, catalog)
}

/// Festive Popper and Toasty Mittens do not commute, and the engine runs
/// Popper on whichever side of Toasty the vouched inventory records (#2884).
///
/// `FestivePopper/<AfterPlayerTurnStart>d__4` (RVA `0x324b94`) hits every
/// enemy for 9 on turn one; `ToastyMittens/<AfterPlayerTurnStart>d__6` (RVA
/// `0x33285c`) pauses on a Hand choice (`CardSelectCmd::FromHand`,
/// `IL_0068`), then exhausts it and grants 1 Strength. Native awaits them in
/// `Player.Relics` order, so the two orders offer the choice against different
/// enemy HP:
///
/// * **Popper first** (every corpus fight that met the refusal, e.g.
///   MT2A8Y7JG6V5 with Popper at index 3 and Toasty at 8): the choice is
///   offered after the 9 has landed, and resolving it deals nothing more;
/// * **Toasty first:** the choice is offered to undamaged enemies, and Popper's
///   9 lands after it resolves.
///
/// An unvouched inventory cannot say which, and refuses by name either way.
#[test]
fn festive_popper_runs_on_its_recorded_side_of_toasty_mittens() {
    const POPPER: &str = "RELIC.FESTIVE_POPPER";
    const TOASTY: &str = "RELIC.TOASTY_MITTENS";
    let popper_first = open_in_order(&[POPPER, TOASTY], false, true)
        .unwrap_or_else(|refusal| panic!("Popper then Toasty opens: {refusal}"));
    let toasty_first = open_in_order(&[TOASTY, POPPER], false, true)
        .unwrap_or_else(|refusal| panic!("Toasty then Popper opens: {refusal}"));
    for opening in [&popper_first, &toasty_first] {
        assert_eq!(
            opening.document.player["pending"][0],
            Value::from("toasty_mittens_select")
        );
    }
    assert_eq!(monster_damage_taken(&popper_first.document), [9, 9]);
    assert_eq!(monster_damage_taken(&toasty_first.document), [0, 0]);
    assert_ne!(
        popper_first.document.differential_digest(),
        toasty_first.document.differential_digest(),
        "the two orders are distinct decision points"
    );

    for (opening, order) in [
        (&popper_first, "Popper first"),
        (&toasty_first, "Toasty first"),
    ] {
        let (state, catalog) = resolve_first_choice(opening);
        let after = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog).unwrap();
        assert_eq!(
            monster_damage_taken(&after),
            [9, 9],
            "{order}: Popper hit once"
        );
        assert_eq!(
            state.powers.value(crate::ids::PowerId::Strength),
            1,
            "{order}: Toasty's Strength"
        );
        assert_eq!(
            state.piles.get(crate::hot::PileId::Exhaust).len(),
            1,
            "{order}"
        );
        assert!(state.pending.is_none(), "{order}: the turn is the player's");
    }

    for relics in [[POPPER, TOASTY], [TOASTY, POPPER]] {
        let refusal = open_in_order(&relics, false, false).unwrap_err();
        assert_eq!(
            refusal.class(),
            "turn_start_relic_order_unrecorded",
            "{relics:?}: {refusal}"
        );
        let text = refusal.to_string();
        assert!(text.contains(POPPER) && text.contains(TOASTY), "{text}");
    }
}

/// Festive Popper and Gambling Chip do not commute, and the engine runs Popper
/// on whichever side of Chip the vouched inventory records.
///
/// `FestivePopper/<AfterPlayerTurnStart>d__4` (RVA `0x324b94`) hits every
/// enemy for 9 on turn one; `GamblingChip/<AfterPlayerTurnStart>d__2` (RVA
/// `0x325788`) pauses on a discard choice
/// (`CardSelectCmd::FromHandForDiscard`, `IL_0071`). Native awaits them in
/// `Player.Relics` order, so the two orders offer the choice against different
/// enemy HP:
///
/// * **Popper first** (8M2X57B83DNY, Popper acquired on floor 8 and Chip on
///   10): the choice is offered after the 9 has landed, and resolving it deals
///   nothing more;
/// * **Chip first:** the choice is offered to undamaged enemies, and Popper's
///   9 lands after it resolves.
///
/// An unvouched inventory cannot say which, and refuses by name either way.
#[test]
fn festive_popper_runs_on_its_recorded_side_of_gambling_chip() {
    const POPPER: &str = "RELIC.FESTIVE_POPPER";
    const CHIP: &str = "RELIC.GAMBLING_CHIP";
    let popper_first = open_in_order(&[POPPER, CHIP], false, true)
        .unwrap_or_else(|refusal| panic!("Popper then Chip opens: {refusal}"));
    let chip_first = open_in_order(&[CHIP, POPPER], false, true)
        .unwrap_or_else(|refusal| panic!("Chip then Popper opens: {refusal}"));
    for opening in [&popper_first, &chip_first] {
        assert_eq!(
            opening.document.player["pending"][0],
            Value::from("gambling_chip_select")
        );
    }
    assert_eq!(monster_damage_taken(&popper_first.document), [9, 9]);
    assert_eq!(monster_damage_taken(&chip_first.document), [0, 0]);
    assert_ne!(
        popper_first.document.differential_digest(),
        chip_first.document.differential_digest(),
        "the two orders are distinct decision points"
    );

    for (opening, order) in [(&popper_first, "Popper first"), (&chip_first, "Chip first")] {
        let (state, catalog) = resolve_first_choice(opening);
        let after = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog).unwrap();
        assert_eq!(
            monster_damage_taken(&after),
            [9, 9],
            "{order}: Popper hit once"
        );
        assert!(state.pending.is_none(), "{order}: the turn is the player's");
    }

    for relics in [[POPPER, CHIP], [CHIP, POPPER]] {
        let refusal = open_in_order(&relics, false, false).unwrap_err();
        assert_eq!(
            refusal.class(),
            "turn_start_relic_order_unrecorded",
            "{relics:?}: {refusal}"
        );
        let text = refusal.to_string();
        assert!(text.contains(POPPER) && text.contains(CHIP), "{text}");
    }
}

/// Festive Popper beside both Gambling Chip and Toasty Mittens: the engine
/// always runs Chip before Toasty, so an inventory recording Toasty first is
/// refused at the pause, and every other order opens with Popper's 9 landed
/// exactly when the inventory puts Popper ahead of the first choice.
#[test]
fn festive_popper_beside_gambling_chip_and_toasty_mittens_follows_the_inventory() {
    const POPPER: &str = "RELIC.FESTIVE_POPPER";
    const CHIP: &str = "RELIC.GAMBLING_CHIP";
    const TOASTY: &str = "RELIC.TOASTY_MITTENS";
    // #3635: all six orders open. The first pause is the first Hand-choice
    // relic recorded, and Popper's 9 has landed there exactly when Popper is
    // recorded ahead of it.
    const CHIP_SELECT: &str = "gambling_chip_select";
    const TOASTY_SELECT: &str = "toasty_mittens_select";
    for (relics, first_pause, popper_landed) in [
        ([POPPER, CHIP, TOASTY], CHIP_SELECT, true),
        ([CHIP, POPPER, TOASTY], CHIP_SELECT, false),
        ([CHIP, TOASTY, POPPER], CHIP_SELECT, false),
        ([POPPER, TOASTY, CHIP], TOASTY_SELECT, true),
        ([TOASTY, POPPER, CHIP], TOASTY_SELECT, false),
        ([TOASTY, CHIP, POPPER], TOASTY_SELECT, false),
    ] {
        let opening = open_in_order(&relics, false, true)
            .unwrap_or_else(|refusal| panic!("{relics:?} opens: {refusal}"));
        assert_eq!(
            opening.document.player["pending"][0],
            Value::from(first_pause),
            "{relics:?}"
        );
        let expected = if popper_landed { [9, 9] } else { [0, 0] };
        assert_eq!(
            monster_damage_taken(&opening.document),
            expected,
            "{relics:?}"
        );
    }
}

/// Choices Paradox and Bellows do not commute, and only the order the engine's
/// fixed suffix runs is admitted (#2884).
///
/// `ChoicesParadox/<AfterPlayerTurnStart>d__6` (RVA `0x321b0c`) adds its pick
/// to the Hand (`CardPileCmd::AddGeneratedCardToCombat`, `IL_01d0`), and
/// `Bellows::AfterPlayerTurnStart` (RVA `0x906dc`) upgrades the Hand
/// (`CardCmd::Upgrade`, `IL_004c`), so the pick is upgraded exactly when
/// Choices Paradox runs first. That is the corpus order (TZZ1FU1T6K9G, Choices
/// Paradox at index 13 and Bellows at 15) and the fixed suffix's, so it opens,
/// and after the pick the whole Hand, the pick included, is upgraded. Bellows
/// first, or an unvouched inventory, refuses by name. The profile is fully
/// unlocked so the Paradox's owner pool is exact.
#[test]
fn choices_paradox_and_bellows_open_in_either_recorded_order() {
    const PARADOX: &str = "RELIC.CHOICES_PARADOX";
    const BELLOWS: &str = "RELIC.BELLOWS";
    let opening = open_in_order(&[PARADOX, BELLOWS], true, true)
        .unwrap_or_else(|refusal| panic!("Choices Paradox then Bellows opens: {refusal}"));
    assert!(
        opening
            .document
            .piles
            .get("hand")
            .into_iter()
            .flatten()
            .all(|card| card.upgrade == 0),
        "Bellows has not run while the Paradox choice is open"
    );
    let (state, catalog) = resolve_first_choice(&opening);
    let after = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog).unwrap();
    let hand = &after.piles["hand"];
    assert_eq!(hand.len(), 6, "the five dealt cards and the pick");
    for card in hand {
        assert_eq!(card.upgrade, 1, "{} is upgraded by Bellows", card.id);
    }

    // #3635: Bellows recorded first upgrades the dealt Hand before the grid
    // opens, and the pick arrives behind it, not upgraded.
    let bellows_first = open_in_order(&[BELLOWS, PARADOX], true, true)
        .unwrap_or_else(|refusal| panic!("Bellows then Choices Paradox opens: {refusal}"));
    assert!(
        bellows_first.document.piles["hand"]
            .iter()
            .all(|card| card.upgrade == 1),
        "Bellows ran ahead of the Paradox choice"
    );
    let (state, catalog) = resolve_first_choice(&bellows_first);
    let after = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog).unwrap();
    let hand = &after.piles["hand"];
    assert_eq!(hand.len(), 6, "the five dealt cards and the pick");
    assert_eq!(
        hand.iter().map(|card| card.upgrade).collect::<Vec<_>>(),
        [1, 1, 1, 1, 1, 0],
        "the pick arrived behind Bellows"
    );

    for (relics, ordered) in [([BELLOWS, PARADOX], false), ([PARADOX, BELLOWS], false)] {
        let refusal = open_in_order(&relics, true, ordered).unwrap_err();
        assert_eq!(
            refusal.class(),
            "turn_start_relic_order_unrecorded",
            "{relics:?} vouched {ordered}: {refusal}"
        );
        let text = refusal.to_string();
        assert!(text.contains(BELLOWS) && text.contains(PARADOX), "{text}");
    }
}

/// The #2884 rows among *other* same-hook relics: Gambling Chip or Toasty
/// Mittens beside Mr Struggles never run as a silent fixed order.
///
/// Both pause on a Hand choice (`GamblingChip/<AfterPlayerTurnStart>d__2` RVA
/// `0x325788`, `CardSelectCmd::FromHandForDiscard` at `IL_0071`; Toasty at
/// `IL_0068` as above), and Mr Struggles acts every turn, so native runs its
/// damage before or after that pause by inventory order. At the pause the
/// engine's `after_player_turn_start_pause_order_is_native` admits the vouched
/// order it runs (the pauser first) and refuses the reverse and an unvouched
/// inventory by name.
#[test]
fn hand_choice_relics_beside_mr_struggles_follow_the_recorded_order() {
    const STRUGGLES: &str = "RELIC.MR_STRUGGLES";
    const PAUSE_ORDER: &str =
        "AfterPlayerTurnStart relic order around a paused SetupPlayerTurn choice";
    for pauser in ["RELIC.GAMBLING_CHIP", "RELIC.TOASTY_MITTENS"] {
        let opening = open_in_order(&[pauser, STRUGGLES], false, true)
            .unwrap_or_else(|refusal| panic!("{pauser} then Mr Struggles opens: {refusal}"));
        assert!(
            opening.document.player.contains_key("pending"),
            "{pauser}: the choice is open"
        );
        assert_eq!(
            monster_damage_taken(&opening.document),
            [0, 0],
            "{pauser}: Mr Struggles runs after the choice"
        );
        // #3635: Mr Struggles recorded first has hit for the turn number
        // before the choice opens.
        let struggles_first = open_in_order(&[STRUGGLES, pauser], false, true)
            .unwrap_or_else(|refusal| panic!("Mr Struggles then {pauser} opens: {refusal}"));
        assert!(
            struggles_first.document.player.contains_key("pending"),
            "{pauser}: the choice is open"
        );
        assert_eq!(
            monster_damage_taken(&struggles_first.document),
            [1, 1],
            "{pauser}: Mr Struggles ran ahead of the choice"
        );
        for relics in [[STRUGGLES, pauser], [pauser, STRUGGLES]] {
            let refusal = open_in_order(&relics, false, false).unwrap_err();
            assert!(
                refusal.to_string().contains(PAUSE_ORDER),
                "{relics:?} unvouched: {refusal}"
            );
        }
    }
}

/// #3635: Bellows beside Vexing Puzzlebox opens in either vouched order, and
/// the boundary has the free card's upgraded identity interned for the order
/// that needs it. `Bellows::AfterPlayerTurnStart` (RVA `0x906dc`) upgrades
/// the Hand at `IL_003a`-`IL_004c`; `VexingPuzzlebox/<AfterPlayerTurnStart>d__2`
/// (RVA `0x333de0`) adds its card at `IL_00b7`. Recorded behind the
/// Puzzlebox, Bellows upgrades all six cards; recorded ahead, the five dealt.
#[test]
fn bellows_upgrades_the_puzzlebox_card_only_when_recorded_behind_it() {
    const IRONCLAD: &str = "CHARACTER.IRONCLAD";
    const BELLOWS: &str = "RELIC.BELLOWS";
    const PUZZLEBOX: &str = "RELIC.VEXING_PUZZLEBOX";
    for (relics, expected) in [
        ([PUZZLEBOX, BELLOWS], [1, 1, 1, 1, 1, 1]),
        ([BELLOWS, PUZZLEBOX], [1, 1, 1, 1, 1, 0]),
    ] {
        let opening = open_owner_in_order(IRONCLAD, &relics, true)
            .unwrap_or_else(|refusal| panic!("{relics:?} opens: {refusal}"));
        let upgrades = opening.document.piles["hand"]
            .iter()
            .map(|card| card.upgrade)
            .collect::<Vec<_>>();
        assert_eq!(upgrades, expected, "{relics:?}");
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
            .expect("the opened document builds a catalog");
        let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .expect("the opened document hydrates");
        crate::engine::admit(&opening.document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("{relics:?} is admitted: {refusal}"));
    }
    let refusal = open_owner_in_order(IRONCLAD, &[PUZZLEBOX, BELLOWS], false).unwrap_err();
    assert_eq!(
        refusal.class(),
        "turn_start_relic_order_unrecorded",
        "{refusal}"
    );
}

// ---------------------------------------------------------------------------
// Mercury Hourglass and Vexing Puzzlebox recorded before Choices Paradox (#3321)
// ---------------------------------------------------------------------------

/// A `character` owner's starter deck on a fully unlocked profile, holding
/// `relics` in that inventory order, opened with the inventory vouched for
/// as dispatch order or not.
fn open_owner_in_order(
    character: &str,
    relics: &[&str],
    dispatch_ordered: bool,
) -> Result<Opening, OpeningRefusal> {
    let mut case = with_orb_stream(owner_deck_with(character, &[]));
    for id in relics {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    let mut facts = entry_facts(&case);
    facts.relic_entry.dispatch_ordered = dispatch_ordered;
    build_opening(&facts, &OpeningOptions::default())
}

fn generation_options(document: &crate::canonical::CanonicalStateV2) -> Vec<String> {
    assert_eq!(
        document.player["pending"][0],
        Value::from("generation_relic_select")
    );
    document.player["pending"][2]
        .as_array()
        .expect("the options are an array")
        .iter()
        .map(|option| option[0].as_str().unwrap().to_owned())
        .collect()
}

/// The BR2R60965GJ1 shape (#3321): a Necrobinder holding Mercury Hourglass
/// (inventory index 2), Vexing Puzzlebox (14) and Choices Paradox (15), the
/// inventory vouched for. Native awaits the three in `Player.Relics` order
/// (`Hook/<AfterPlayerTurnStart>d__56` RVA `0x3cff0c`, `IL_012d`/`IL_017a`), so
/// Hourglass's 3 (`MercuryHourglass/<AfterPlayerTurnStart>d__4` RVA
/// `0x32a854`, `IL_0067`) and the Puzzlebox card (`0x333de0`, `IL_00b7`) are
/// both in place when the Paradox grid pauses (`0x321b0c`, `IL_0144`), and
/// the Puzzlebox draws `CombatCardGeneration` first, so the grid differs from
/// the fixed order's. Both orders are witnessed:
///
/// * recorded first, the opening pauses with the enemies hit and a six-card
///   Hand;
/// * the fixed order recorded (Paradox, Puzzlebox, Hourglass), it pauses
///   before either, on a different grid;
/// * after the pick, both hold seven cards and exactly one Hourglass hit;
/// * each move alone: Puzzlebox before Paradox without Hourglass;
/// * an unvouched inventory, and Hourglass recorded between the two (so it
///   cannot lead), still refuse at the pause by name.
#[test]
fn hourglass_and_puzzlebox_recorded_before_choices_paradox_run_ahead_of_its_grid() {
    const NECROBINDER: &str = "CHARACTER.NECROBINDER";
    const HOURGLASS: &str = "RELIC.MERCURY_HOURGLASS";
    const PUZZLEBOX: &str = "RELIC.VEXING_PUZZLEBOX";
    const PARADOX: &str = "RELIC.CHOICES_PARADOX";
    const PAUSE_ORDER: &str =
        "AfterPlayerTurnStart relic order around a paused SetupPlayerTurn choice";
    let recorded = open_owner_in_order(NECROBINDER, &[HOURGLASS, PUZZLEBOX, PARADOX], true)
        .unwrap_or_else(|refusal| panic!("the recorded order opens: {refusal}"));
    let fixed = open_owner_in_order(NECROBINDER, &[PARADOX, PUZZLEBOX, HOURGLASS], true)
        .unwrap_or_else(|refusal| panic!("the fixed order opens: {refusal}"));
    assert!(
        monster_damage_taken(&recorded.document)
            .iter()
            .all(|taken| *taken == 3),
        "Hourglass hit ahead of the grid"
    );
    assert!(
        monster_damage_taken(&fixed.document)
            .iter()
            .all(|taken| *taken == 0),
        "Hourglass waits behind the grid"
    );
    assert_eq!(
        recorded.document.piles["hand"].len(),
        6,
        "the Puzzlebox card"
    );
    assert_eq!(fixed.document.piles["hand"].len(), 5);
    assert_ne!(
        generation_options(&recorded.document),
        generation_options(&fixed.document),
        "the Puzzlebox drew CombatCardGeneration first"
    );
    for (opening, order) in [(&recorded, "recorded"), (&fixed, "fixed")] {
        let (state, catalog) = resolve_first_choice(opening);
        let after = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog).unwrap();
        assert!(
            monster_damage_taken(&after).iter().all(|taken| *taken == 3),
            "{order}: Hourglass hit once"
        );
        assert_eq!(after.piles["hand"].len(), 7, "{order}");
        assert!(state.pending.is_none(), "{order}");
    }

    let puzzlebox_first = open_owner_in_order(NECROBINDER, &[PUZZLEBOX, PARADOX], true)
        .unwrap_or_else(|refusal| panic!("Puzzlebox then Paradox opens: {refusal}"));
    let paradox_first = open_owner_in_order(NECROBINDER, &[PARADOX, PUZZLEBOX], true)
        .unwrap_or_else(|refusal| panic!("Paradox then Puzzlebox opens: {refusal}"));
    assert_eq!(puzzlebox_first.document.piles["hand"].len(), 6);
    assert_eq!(paradox_first.document.piles["hand"].len(), 5);
    assert_eq!(
        generation_options(&recorded.document),
        generation_options(&puzzlebox_first.document),
        "Hourglass draws no RNG"
    );

    // #3635: Hourglass recorded between the two runs between them. It draws
    // no RNG, so the pause is the recorded order's.
    let between = open_owner_in_order(NECROBINDER, &[PUZZLEBOX, HOURGLASS, PARADOX], true)
        .unwrap_or_else(|refusal| panic!("Puzzlebox, Hourglass, Paradox opens: {refusal}"));
    assert_eq!(between.document.monsters, recorded.document.monsters);
    assert_eq!(between.document.piles, recorded.document.piles);
    assert_eq!(
        generation_options(&between.document),
        generation_options(&recorded.document)
    );
    // Hourglass between Paradox and the Puzzlebox waits behind the grid.
    let behind = open_owner_in_order(NECROBINDER, &[PARADOX, HOURGLASS, PUZZLEBOX], true)
        .unwrap_or_else(|refusal| panic!("Paradox, Hourglass, Puzzlebox opens: {refusal}"));
    assert_eq!(behind.document.monsters, fixed.document.monsters);
    assert_eq!(
        generation_options(&behind.document),
        generation_options(&fixed.document)
    );

    let refusal =
        open_owner_in_order(NECROBINDER, &[HOURGLASS, PUZZLEBOX, PARADOX], false).unwrap_err();
    assert!(
        refusal.to_string().contains(PAUSE_ORDER)
            || refusal.class() == "turn_start_relic_order_unrecorded",
        "unvouched: {refusal}"
    );
}

/// Festive Popper beside Vexing Puzzlebox, and beside Mercury Hourglass, opens
/// in either vouched order (#3756).
///
/// A save and a capture's embedded run both list `relics` in `Player.Relics`
/// order (`Player::ToSerializable` RVA `0x116dec`, `get_Relics` at `IL_00ef`
/// through `set_Relics` at `IL_011d`), which is the order native awaits the
/// hook's relic listeners in (`CombatState/<IterateHookListeners>d__69` RVA
/// `0x3f9720`, `IL_00c9`-`IL_00ef`), so the order is recorded on every such
/// root and the engine runs it:
///
/// * Popper and the Puzzlebox run in recorded order
///   (`engine::relics::relic_walk_order`). Nothing listens to the hit on
///   this fixture, so the two reach one state: every enemy hit for 9 and the
///   free card at the Hand's bottom;
/// * Popper and Hourglass hit in recorded order. Every enemy takes 12.
///
/// Each opened root is admitted, the mixed three-relic shapes included
/// (#3635). An unvouched inventory refuses by name.
#[test]
fn festive_popper_opens_on_its_recorded_side_of_puzzlebox_and_hourglass() {
    const IRONCLAD: &str = "CHARACTER.IRONCLAD";
    const POPPER: &str = "RELIC.FESTIVE_POPPER";
    const PUZZLEBOX: &str = "RELIC.VEXING_PUZZLEBOX";
    const HOURGLASS: &str = "RELIC.MERCURY_HOURGLASS";
    const CHIP: &str = "RELIC.GAMBLING_CHIP";
    let admitted = |opening: &Opening, relics: &[&str]| {
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
            .expect("the opened document builds a catalog");
        let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .expect("the opened document hydrates");
        crate::engine::admit(&opening.document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("{relics:?} is admitted: {refusal}"));
    };
    let mut reached = Vec::new();
    for (relics, damage, hand) in [
        (&[POPPER, PUZZLEBOX][..], 9, 6),
        (&[PUZZLEBOX, POPPER], 9, 6),
        (&[POPPER, HOURGLASS], 12, 5),
        (&[HOURGLASS, POPPER], 12, 5),
        (&[HOURGLASS, POPPER, PUZZLEBOX], 12, 6),
        (&[PUZZLEBOX, POPPER, HOURGLASS], 12, 6),
        // #3635: Hourglass recorded between the two, where the fixed tail
        // could not put it.
        (&[PUZZLEBOX, HOURGLASS, POPPER], 12, 6),
        (&[POPPER, HOURGLASS, PUZZLEBOX], 12, 6),
    ] {
        let opening = open_owner_in_order(IRONCLAD, relics, true)
            .unwrap_or_else(|refusal| panic!("{relics:?} opens: {refusal}"));
        assert!(
            monster_damage_taken(&opening.document)
                .iter()
                .all(|taken| *taken == damage),
            "{relics:?}: {:?}",
            monster_damage_taken(&opening.document)
        );
        assert_eq!(opening.document.piles["hand"].len(), hand, "{relics:?}");
        assert!(
            !opening.document.player.contains_key("pending"),
            "{relics:?}: the turn is the player's"
        );
        admitted(&opening, relics);
        reached.push(opening.document);
    }
    assert_eq!(
        reached[0].piles, reached[1].piles,
        "Popper and Puzzlebox commute where nothing listens to the hit"
    );
    assert_eq!(reached[0].monsters, reached[1].monsters);
    assert_eq!(reached[0].rng, reached[1].rng);
    assert_eq!(reached[2].monsters, reached[3].monsters);

    // #3635: a Puzzlebox recorded before a Popper that precedes Gambling
    // Chip. The card is generated, Popper hits, and the Chip then offers the
    // six-card Hand.
    let chip_last = open_owner_in_order(IRONCLAD, &[PUZZLEBOX, POPPER, CHIP], true)
        .unwrap_or_else(|refusal| panic!("Puzzlebox, Popper, Chip opens: {refusal}"));
    assert_eq!(
        chip_last.document.player["pending"][0],
        Value::from("gambling_chip_select")
    );
    assert_eq!(chip_last.document.piles["hand"].len(), 6);
    assert!(
        monster_damage_taken(&chip_last.document)
            .iter()
            .all(|taken| *taken == 9)
    );
    admitted(&chip_last, &[PUZZLEBOX, POPPER, CHIP]);

    for (relics, peer) in [
        (&[POPPER, PUZZLEBOX][..], PUZZLEBOX),
        (&[PUZZLEBOX, POPPER], PUZZLEBOX),
        (&[POPPER, HOURGLASS], HOURGLASS),
        (&[HOURGLASS, POPPER], HOURGLASS),
    ] {
        let ordered = false;
        let refusal = open_owner_in_order(IRONCLAD, relics, ordered).unwrap_err();
        assert_eq!(
            refusal.class(),
            "turn_start_relic_order_unrecorded",
            "{relics:?} vouched {ordered}: {refusal}"
        );
        let text = refusal.to_string();
        assert!(text.contains(POPPER) && text.contains(peer), "{text}");
    }
}

/// Toasty Mittens recorded before Vexing Puzzlebox, alone and with Festive
/// Popper at each recorded place (#3756). The F8GKB1DJ96L1 shape is Popper,
/// Toasty, Puzzlebox.
///
/// Native awaits the three in `Player.Relics` order
/// (`Hook/<AfterPlayerTurnStart>d__56` RVA `0x3cff0c`), so a Toasty-first
/// inventory offers its Hand choice over the dealt five, before the
/// Puzzlebox card exists (`engine::relics::relic_walk_order` carries the
/// listener-walk IL). Popper's 9 has
/// landed at that pause exactly when Popper is recorded before Toasty. Once
/// the pick is exhausted every order holds four dealt cards and the free
/// card, with one Popper hit and one Strength. The Puzzlebox-first control
/// offers six. Each opened root is admitted, and an unvouched inventory
/// refuses.
#[test]
fn toasty_mittens_opens_ahead_of_a_puzzlebox_recorded_after_it() {
    const IRONCLAD: &str = "CHARACTER.IRONCLAD";
    const POPPER: &str = "RELIC.FESTIVE_POPPER";
    const TOASTY: &str = "RELIC.TOASTY_MITTENS";
    const PUZZLEBOX: &str = "RELIC.VEXING_PUZZLEBOX";
    for (relics, offered, hit_at_pause, popper) in [
        (&[TOASTY, PUZZLEBOX][..], 5, 0, false),
        (&[PUZZLEBOX, TOASTY], 6, 0, false),
        (&[POPPER, TOASTY, PUZZLEBOX], 5, 9, true),
        (&[TOASTY, POPPER, PUZZLEBOX], 5, 0, true),
        (&[TOASTY, PUZZLEBOX, POPPER], 5, 0, true),
    ] {
        let opening = open_owner_in_order(IRONCLAD, relics, true)
            .unwrap_or_else(|refusal| panic!("{relics:?} opens: {refusal}"));
        assert_eq!(
            opening.document.player["pending"][0],
            Value::from("toasty_mittens_select"),
            "{relics:?}"
        );
        assert_eq!(
            opening.document.piles["hand"].len(),
            offered,
            "{relics:?}: the Hand the choice is offered over"
        );
        assert!(
            monster_damage_taken(&opening.document)
                .iter()
                .all(|taken| *taken == hit_at_pause),
            "{relics:?}: {:?}",
            monster_damage_taken(&opening.document)
        );
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
            .expect("the opened document builds a catalog");
        let root = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .expect("the opened document hydrates");
        crate::engine::admit(&opening.document, &root, &catalog)
            .unwrap_or_else(|refusal| panic!("{relics:?} is admitted: {refusal}"));

        let (state, catalog) = resolve_first_choice(&opening);
        let after = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog).unwrap();
        assert!(state.pending.is_none(), "{relics:?}");
        assert_eq!(after.piles["hand"].len(), 5, "{relics:?}");
        assert_eq!(state.piles.get(crate::hot::PileId::Exhaust).len(), 1);
        assert_eq!(state.powers.value(crate::ids::PowerId::Strength), 1);
        let hit = if popper { 9 } else { 0 };
        assert!(
            monster_damage_taken(&after)
                .iter()
                .all(|taken| *taken == hit),
            "{relics:?}: Popper hit once"
        );
    }
    let refusal = open_owner_in_order(IRONCLAD, &[TOASTY, PUZZLEBOX], false).unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("Toasty Mittens + Vexing Puzzlebox recorded order"),
        "{refusal}"
    );
}

/// Choices Paradox draws its owner's unlocked pool (#3321):
/// `ChoicesParadox/<AfterPlayerTurnStart>d__6::MoveNext` (RVA `0x321b0c`)
/// reads `Owner.Character.CardPool.GetUnlockedCards(..)` at
/// `IL_0064`-`IL_0089`. A Necrobinder's grid is Necrobinder cards, and its
/// pick lands in the Hand; an Ironclad's is the frozen row, unchanged; a
/// profile hiding the Necrobinder's gating epochs refuses by name, as Vexing
/// Puzzlebox's does.
#[test]
fn choices_paradox_offers_its_owners_pool() {
    use crate::catalog::RewardPool;
    use crate::steps::neutral::owner_generation_pool;
    const PARADOX: &str = "RELIC.CHOICES_PARADOX";
    let necrobinder = open_owner_in_order("CHARACTER.NECROBINDER", &[PARADOX], true)
        .unwrap_or_else(|refusal| panic!("a Necrobinder Paradox opens: {refusal}"));
    let pool = owner_generation_pool(RewardPool::Necrobinder, None);
    let options = generation_options(&necrobinder.document);
    assert_eq!(options.len(), 5);
    for option in &options {
        let id = crate::ids::CardId::from_str(option).unwrap();
        assert!(pool.contains(&id), "{option} is a Necrobinder card");
    }
    let (state, catalog) = resolve_first_choice(&necrobinder);
    let after = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog).unwrap();
    assert_eq!(
        after.piles["hand"].last().map(|card| card.id.as_str()),
        Some(options[0].as_str())
    );

    let ironclad = open_owner_in_order("CHARACTER.IRONCLAD", &[PARADOX], true)
        .unwrap_or_else(|refusal| panic!("an Ironclad Paradox opens: {refusal}"));
    let frozen = crate::content_tables::GENERATION_RELIC_POOLS
        .iter()
        .find_map(|(name, pool)| (*name == "CHOICES_PARADOX").then_some(*pool))
        .unwrap();
    for option in generation_options(&ironclad.document) {
        let id = crate::ids::CardId::from_str(&option).unwrap();
        assert!(frozen.contains(&id), "{option} is in the frozen row");
    }

    let mut hidden = with_orb_stream(owner_deck_with("CHARACTER.NECROBINDER", &[]));
    relic(
        &mut hidden,
        serde_json::json!({"floor_added_to_deck": 1, "id": PARADOX}),
    );
    hidden["save"]["players"][0]["unlock_state"]["unlocked_epochs"]
        .as_array_mut()
        .expect("the profile is an array")
        .retain(|epoch| {
            !matches!(
                epoch.as_str(),
                Some(
                    "EPOCH.NECROBINDER2_EPOCH"
                        | "EPOCH.NECROBINDER5_EPOCH"
                        | "EPOCH.NECROBINDER7_EPOCH"
                )
            )
        });
    let refusal = open(&hidden).expect_err("a hidden owner profile refuses");
    assert!(
        refusal
            .to_string()
            .contains("Choices Paradox owner pool under a profile hiding"),
        "{refusal}"
    );
}

/// Ghost Seed's room-entry Ethereal survives Bellows' turn-one upgrade (#2827,
/// the cross-slice pass against #2905).
///
/// Ghost Seed marks every Basic Strike and Defend with a **local** Ethereal
/// keyword at `AfterRoomEntered`, long before the first `AfterPlayerTurnStart`
/// walk, and Bellows then upgrades the dealt Hand. `CardCmd.Upgrade` changes
/// the card's level in place and keeps its local keywords —
/// `CardModel::UpgradeInternal` (v0.111.0 RVA `0x7e0c8`) only bumps
/// `CurrentUpgradeLevel` on the same instance, calls `OnUpgrade` (for the
/// starter Strike and Defend, `DynamicVar::UpgradeValueBy` on Damage/Block:
/// `0xed3c7`, `0xdd23f`) and recalculates dynamic vars, touching no keyword —
/// and
/// `engine::cards::upgrade_live_cards_once` rewrites only the pile atom, so the
/// per-uid keyword state is untouched. Both acquisition orders are pinned
/// (they differ only in `relics_entering`), and a third case adds Ring of the
/// Snake so the upgrade reaches the two extra turn-one draws as well. Digests
/// printed by the oracle with the recipe above `empty_belt_case`.
#[test]
fn ghost_seed_ethereal_survives_the_bellows_upgrade_and_matches_the_oracle() {
    for (relics, hand, digest) in [
        (
            &["RELIC.GHOST_SEED", "RELIC.BELLOWS"][..],
            5,
            "98c2fadfd20ab29c882aef363647d907b6770166d8a0d9ef1e6cac3c3ad6955c",
        ),
        (
            &["RELIC.BELLOWS", "RELIC.GHOST_SEED"][..],
            5,
            "ce9ae02991a4c3274891a36dc610f33c047b2c36e5964c8beaee2e5ba7183371",
        ),
        (
            &[
                "RELIC.GHOST_SEED",
                "RELIC.BELLOWS",
                "RELIC.RING_OF_THE_SNAKE",
            ][..],
            7,
            "6db842dd88e3288d91fb06fd2fd40e96f77cf73626edc4f5465dd725a5977062",
        ),
    ] {
        let mut case = empty_belt_case();
        for id in relics {
            relic(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": id}),
            );
        }
        let opening = open(&case).unwrap_or_else(|err| panic!("{relics:?} opens: {err}"));
        let dealt = &opening.document.piles["hand"];
        assert_eq!(dealt.len(), hand, "{relics:?}");
        for card in dealt {
            assert_eq!(card.upgrade, 1, "{relics:?}: {} upgraded", card.id);
            assert!(
                card.local_keywords.iter().any(|k| k == "Ethereal"),
                "{relics:?}: {} kept Ghost Seed's Ethereal through the upgrade",
                card.id
            );
        }
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{relics:?}"
        );
    }
}

/// The two new bodies beside each relic the parallel #2827 lanes retired, all
/// admitted by the oracle and digest-equal to it (cross-slice pass).
///
/// None of these share `AfterPlayerTurnStart`, so none reorders the fixed
/// suffix; what the pass has to rule out is an earlier hook changing what the
/// suffix sees. Ring of the Snake and Pollinous Core (`TurnsSeen` 3, which
/// fires on turn one) grow the Hand Bellows upgrades to seven. Girya and Vajra
/// give Strength, which Festive Popper's unpowered damage must ignore (both
/// stay at 17 and 16). Pael's Flesh and Letter Opener are `AfterSideTurnStart`
/// peers whose turn-one effect is nil, Symbiotic Virus channels on turn one,
/// Vambrace, Kusarigama, Phylactery Unbound, Byrdpip and Pael's Legion act at
/// combat start. Digests printed by the oracle with the recipe above
/// `empty_belt_case`, the owner appended first and the peer second (the order
/// is in `relics_entering`, so it moves the digest), counter rows in
/// `with_relic_counter`'s shape.
#[test]
fn bellows_and_popper_beside_the_parallel_lanes_relics_match_the_oracle() {
    // (owner, (peer, saved counter), dealt Hand size, oracle digest)
    type Peer = (&'static str, Option<(&'static str, i64)>);
    let cases: [(&str, Peer, usize, &str); 16] = [
        (
            "RELIC.BELLOWS",
            ("RELIC.RING_OF_THE_SNAKE", None),
            7,
            "25d3c6806ad98dc75adad02bc51db620af73288608e5e080693b0407117d525c",
        ),
        (
            "RELIC.BELLOWS",
            ("RELIC.POLLINOUS_CORE", Some(("TurnsSeen", 3))),
            7,
            "80237a5891c38804531d137d7c5299174140d6c4febf281870dcdc11c06b7242",
        ),
        (
            "RELIC.BELLOWS",
            ("RELIC.PAELS_FLESH", None),
            5,
            "9b0926fa482ee0a876c209622ced7a5d9c8e9f69f668f182d5aa081d53c262b6",
        ),
        (
            "RELIC.BELLOWS",
            ("RELIC.LETTER_OPENER", None),
            5,
            "1c9b5b6bfd8f2fd3c6b4b836271999381ad3929aad9bafc334d1021765a36f11",
        ),
        (
            "RELIC.BELLOWS",
            ("RELIC.KUSARIGAMA", None),
            5,
            "9751a84e1b94b5fc0d3afc8fcbac8aa8d60456b579b2507a5ae34b1208f6ca15",
        ),
        (
            "RELIC.BELLOWS",
            ("RELIC.PHYLACTERY_UNBOUND", None),
            5,
            "d9f44b4a86be6911c92daabcd2ddd28db589760bd137ec85ec453d0e7a7570d1",
        ),
        (
            "RELIC.BELLOWS",
            ("RELIC.SYMBIOTIC_VIRUS", None),
            5,
            "61f2b4eff81dc573c686cc050d9dbdf067031e7a76544843f3695cbc3c5bc188",
        ),
        (
            "RELIC.FESTIVE_POPPER",
            ("RELIC.GIRYA", Some(("TimesLifted", 2))),
            5,
            "609e093641a55d36442425a42662e56f809b2f5547465e6c24203f412e5fb251",
        ),
        (
            "RELIC.FESTIVE_POPPER",
            ("RELIC.VAJRA", None),
            5,
            "48113ea2194ffb97360028f5a0f91c03ba373c809dbb926ae3bd34f429b7e421",
        ),
        (
            "RELIC.FESTIVE_POPPER",
            ("RELIC.PAELS_FLESH", None),
            5,
            "716cddfe684e2e72c9438020a34a758a1ba66b5c6f0d28b3301984ec1349f4cb",
        ),
        (
            "RELIC.FESTIVE_POPPER",
            ("RELIC.LETTER_OPENER", None),
            5,
            "a26566347ba51de770d5a84349ef4b33bd0d266f6000084a5eacee1044878e31",
        ),
        (
            "RELIC.FESTIVE_POPPER",
            ("RELIC.SYMBIOTIC_VIRUS", None),
            5,
            "9be78ef96cccd77be9a7ee66a0361e9b695d234f1d09c75d2ca7280a867d08a9",
        ),
        (
            "RELIC.FESTIVE_POPPER",
            ("RELIC.VAMBRACE", None),
            5,
            "a83621db54b37f8bad415a5838ced5f7ffab99d3abb665d7603cbdf52b2bb6b0",
        ),
        (
            "RELIC.FESTIVE_POPPER",
            ("RELIC.BYRDPIP", None),
            5,
            "40b2a5249ed067a5c2b860c4d2be0097ed2cd1108aa691ce5fb336ec696713fa",
        ),
        (
            "RELIC.FESTIVE_POPPER",
            ("RELIC.PAELS_LEGION", None),
            5,
            "6e78cf3efd3656515376df4c6d372cb1828440fa26c5e58f2fde40876baad2a4",
        ),
        (
            "RELIC.FESTIVE_POPPER",
            ("RELIC.GHOST_SEED", None),
            5,
            "f5bebcbaabdec43fecbdca2dc282c35c7c296adfade0fbb5f09858501179c496",
        ),
    ];
    for (owner, (peer, counter), hand, digest) in cases {
        let mut case = with_relic(owner);
        let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": peer});
        if let Some((name, value)) = counter {
            row["props"] = serde_json::json!({"ints": [{"name": name, "value": value}]});
        }
        relic(&mut case, row);
        let opening = open(&case).unwrap_or_else(|err| panic!("{owner} + {peer} opens: {err}"));
        assert_eq!(hand_size(&opening.document), hand, "{owner} + {peer}");
        if owner == "RELIC.BELLOWS" {
            assert!(
                hand_levels(&opening.document)
                    .iter()
                    .all(|(_, upgrade)| *upgrade == 1),
                "{owner} + {peer}"
            );
        } else {
            assert_eq!(
                monster_hps(&opening.document),
                vec![Value::from(17), Value::from(16)],
                "{owner} + {peer}"
            );
        }
        // A pet peer advances the creature counter the oracle never
        // tracked (#3039); the rest is still its document.
        let actual = if matches!(
            peer,
            "RELIC.BYRDPIP" | "RELIC.PAELS_LEGION" | "RELIC.PHYLACTERY_UNBOUND"
        ) {
            oracle_pet_digest(&opening.document, 3)
        } else {
            python_view(&opening.document).differential_digest()
        };
        assert_eq!(actual, digest, "{owner} + {peer}");
    }
}

// ---------------------------------------------------------------------------
// Girya and Petrified Toad (#2827)
// ---------------------------------------------------------------------------
//
// Every digest below was printed by the oracle with the recipe in the comment
// block above `empty_belt_case`, the per-case mutation named in each test, and
// the control `EMPTY_BELT_DIGEST` reproduced by the same script in the same
// run. Girya's saved property is the shape every corpus save records:
// `{'id': 'RELIC.GIRYA', 'props': {'ints': [{'name': 'TimesLifted',
// 'value': n}]}}`.

fn with_girya(lifts: i64) -> Value {
    with_relic_counter("RELIC.GIRYA", "TimesLifted", lifts)
}

/// `RELIC.GIRYA` applies its saved lift count as Strength on entering a
/// combat room, and nothing at all with no lifts.
///
/// `Girya/<AfterRoomEntered>d__14::MoveNext` (`0x325a60`) `leave`s at
/// `IL_0029` unless `TimesLifted > 0`, then applies `StrengthPower` for
/// `(decimal)TimesLifted` at `IL_006e`. The zero case is not the control: its
/// document still carries the relic in `relics_entering`, so a digest equal to
/// `EMPTY_BELT_DIGEST` would mean the relic was dropped.
#[test]
fn a_girya_save_grants_its_lift_count_as_strength_and_matches_the_oracle() {
    for (lifts, strength, digest) in [
        (
            0,
            None,
            "b516114e273b33a4863b734cb76b588c9c53424d80e195010e56ee00e6f49b85",
        ),
        (
            1,
            Some(1),
            "2f08bff80646b58a9ed7a43b158a7dbc118a2657a675538e4eb215a4426a6754",
        ),
        (
            2,
            Some(2),
            "a850cd7388a153d42009d53594888e42dc9512b515cf198b652ec1f5cedfcf9d",
        ),
        (
            3,
            Some(3),
            "9d78188526038845a4b4b8bfbb95891414d5871e04cd4121d6a17b84a50f5d35",
        ),
    ] {
        let opening = open(&with_girya(lifts)).expect("a Girya save opens");
        assert_eq!(
            opening.document.player.get("strength"),
            strength.map(Value::from).as_ref(),
            "TimesLifted {lifts}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "TimesLifted {lifts}"
        );
        assert_ne!(
            python_view(&opening.document).differential_digest(),
            EMPTY_BELT_DIGEST
        );
    }
}

/// Girya's grant goes through the engine's owner-Strength command beside
/// Vajra's and Ember Tea's, so Ruined Helmet doubles the first one and
/// latches; equal amounts commute and open; distinct amounts refuse by the
/// oracle's own name.
#[test]
fn girya_stacks_with_the_other_room_entry_strength_sources_like_the_oracle() {
    let tea = serde_json::json!({
        "floor_added_to_deck": 1, "id": "RELIC.EMBER_TEA",
        "props": {"ints": [{"name": "CombatsLeft", "value": 3}]}});
    let helmet = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.RUINED_HELMET"});
    let vajra = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.VAJRA"});
    let build = |lifts: i64, rows: &[&Value]| {
        let mut case = with_girya(lifts);
        for row in rows {
            relic(&mut case, (*row).clone());
        }
        case
    };

    // (case, Strength, Ruined Helmet latched, Ember Tea charge left, digest)
    for (name, case, strength, latched, tea_left, digest) in [
        (
            "Girya 2 + Ruined Helmet",
            build(2, &[&helmet]),
            4,
            Some(true),
            None,
            "328c96c28c7df040e291570f0a32b50059f4abbb487b86eb0be49f7e19e74e90",
        ),
        (
            "Girya 1 + Ruined Helmet",
            build(1, &[&helmet]),
            2,
            Some(true),
            None,
            "7db713cffaef636ed838cc04e2f69b36812568a99f07abc5d44218199e807d56",
        ),
        (
            "Girya 2 + Ember Tea",
            build(2, &[&tea]),
            4,
            None,
            Some(2),
            "f298d31d0f8b9b1de67dcaaf99571f2703e325ffb5b708aaccb152ff8da878af",
        ),
        // Girya 2 and Ember Tea 2 are equal amounts, so the doubled one is
        // the same whichever the game applies first.
        (
            "Girya 2 + Ember Tea + Ruined Helmet",
            build(2, &[&tea, &helmet]),
            6,
            Some(true),
            Some(2),
            "038bc34f8e2ff1c8d441b60eb22f00686c0009a80d8521b4830d2d2b90893f38",
        ),
        (
            "Girya 1 + Vajra + Ruined Helmet",
            build(1, &[&vajra, &helmet]),
            3,
            Some(true),
            None,
            "6f6856e13bd5491e77cc18f0991ea04082b968b8df15eaed271b605ca2e2ee99",
        ),
    ] {
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        let player = &opening.document.player;
        assert_eq!(
            player.get("strength"),
            Some(&Value::from(strength)),
            "{name}"
        );
        assert_eq!(
            player.get("ruined_helmet_used"),
            latched.map(Value::Bool).as_ref(),
            "{name}"
        );
        assert_eq!(
            player.get("ember_tea_combats_left"),
            tea_left.map(Value::from).as_ref(),
            "{name}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{name}"
        );
    }

    // Oracle: `RUINED_HELMET with distinct AfterRoomEntered Strength sources
    // [('RELIC.GIRYA', 1), ('RELIC.EMBER_TEA', 2)]`.
    let refusal = open(&build(1, &[&tea, &helmet])).expect_err("distinct amounts refuse");
    assert_eq!(refusal.class(), "ruined_helmet_strength_order");
    assert!(refusal.to_string().contains("RELIC.GIRYA=1"), "{refusal}");
    assert!(
        refusal.to_string().contains("RELIC.EMBER_TEA=2"),
        "{refusal}"
    );

    // A Girya with no lifts applies nothing and is not a source, exactly as
    // the oracle leaves it out of the list: the refusal names only the two
    // relics that apply (`[('RELIC.VAJRA', 1), ('RELIC.EMBER_TEA', 2)]`).
    let refusal = open(&build(0, &[&vajra, &tea, &helmet])).expect_err("Vajra and Tea refuse");
    assert_eq!(refusal.class(), "ruined_helmet_strength_order");
    assert!(!refusal.to_string().contains("RELIC.GIRYA"), "{refusal}");
}

/// A Girya counter outside `0..=GIRYA_MAX_LIFTS`, or absent, refuses as the
/// oracle does (`GIRYA TimesLifted is not an exact integer in the native 0..3
/// range: 4` / `-1` / `None`).
#[test]
fn a_girya_counter_outside_its_native_domain_refuses() {
    for counter in [Value::from(-1), Value::from(4), Value::Null] {
        let mut case = empty_belt_case();
        let props = if counter.is_null() {
            serde_json::json!({})
        } else {
            serde_json::json!({"ints": [{"name": "TimesLifted", "value": counter}]})
        };
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.GIRYA", "props": props}),
        );
        let refusal = open(&case).expect_err("an inexact lift count refuses");
        assert_eq!(refusal.class(), "relic_counter_not_exact", "{counter}");
        assert!(refusal.to_string().contains("RELIC.GIRYA"), "{refusal}");
    }
}

/// The fixture case with its standing two-slot belt admitted: every epoch in
/// the universe unlocked, which makes the potion pool fully unlocked and
/// proves a materialised belt's pool at the boundary (see
/// `the_post_deal_document_stops_at_the_existing_potion_belt_boundary`).
/// Mutation: `save['players'][0]['unlock_state']['unlocked_epochs'] =
/// ['EPOCH.' + e for e in UNLOCK_EPOCH_UNIVERSE_V1101]`; the oracle's digest
/// for it untouched is [`FULL_PROFILE_DIGEST`].
fn full_profile_case() -> Value {
    let mut case = case();
    case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = Value::Array(
        crate::content_tables::UNLOCK_EPOCH_UNIVERSE_V1101
            .iter()
            .map(|epoch| Value::from(format!("EPOCH.{epoch}")))
            .collect(),
    );
    case
}

/// The oracle's digest for [`full_profile_case`] untouched: the control for
/// the Petrified Toad witnesses.
const FULL_PROFILE_DIGEST: &str =
    "cb4d9c90788667935420d86a12fe8e06e4b5dd9631b14b9d23e33afd81e605a7";

fn potion_row(id: &str, slot_index: i64) -> Value {
    serde_json::json!({"id": id, "slot_index": slot_index})
}

#[test]
fn the_full_profile_control_opens_and_matches_the_oracle() {
    let opening = open(&full_profile_case()).expect("the full-profile control opens");
    assert_eq!(
        opening.document.player.get("potion_slots"),
        Some(&serde_json::json!([null, null]))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        FULL_PROFILE_DIGEST
    );
}

/// #3347, end to end through Rust's own opening: a save whose profile hides
/// one of the three epochs the solo-Ironclad flag needs (`IRONCLAD4`,
/// `POTION1`, `POTION2`) writes no `fully_unlocked_potion_pool`, but it does
/// record `splash_unlock_epochs`, and that recorded profile now proves the
/// materialised `[null, null]` belt. Before #3347 each of these refused at the
/// boundary on `fully_unlocked_potion_pool`. Mutation on
/// [`full_profile_case`]: the named epoch removed from `unlocked_epochs`.
#[test]
fn issue3347_a_profile_hiding_a_flag_epoch_still_opens_with_its_belt() {
    for hidden in ["IRONCLAD4_EPOCH", "POTION1_EPOCH", "POTION2_EPOCH"] {
        let mut case = full_profile_case();
        case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = Value::Array(
            crate::content_tables::UNLOCK_EPOCH_UNIVERSE_V1101
                .iter()
                .filter(|epoch| **epoch != hidden)
                .map(|epoch| Value::from(format!("EPOCH.{epoch}")))
                .collect(),
        );
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{hidden}: {refusal}"));
        let player = &opening.document.player;
        assert_eq!(
            player.get("potion_slots"),
            Some(&serde_json::json!([null, null])),
            "{hidden}"
        );
        assert_eq!(player.get("fully_unlocked_potion_pool"), None, "{hidden}");
        let recorded = player
            .get("splash_unlock_epochs")
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("{hidden}: the profile is recorded"));
        assert!(!recorded.contains(&Value::from(hidden)), "{hidden}");
    }
}

/// `RELIC.PETRIFIED_TOAD` procures one Shaped Rock into the first empty slot
/// in `BeforeCombatStartLate`, and a full belt makes it a no-op (#2827).
///
/// `PetrifiedToad/<BeforeCombatStartLate>d__4::MoveNext` (`0x32dd04`) is an
/// unconditional `TryToProcure<PotionShapedRock>(Owner)` at `IL_0029`. The body
/// is `engine::petrified_toad_before_combat_start_late`. Mutations on
/// [`full_profile_case`]: `RELIC.PETRIFIED_TOAD` appended, plus the stated
/// `save['players'][0]['potions']` rows.
#[test]
fn a_petrified_toad_save_procures_a_shaped_rock_and_matches_the_oracle() {
    for (name, potions, slots, digest) in [
        (
            "empty belt: the rock takes slot 0",
            vec![],
            serde_json::json!(["POTION_SHAPED_ROCK", null]),
            "92f9547634b0f931b5011ba973d32c49f2906d2022ef1d3e78f48e94e9562176",
        ),
        (
            "slot 0 held: the rock takes slot 1",
            vec![potion_row("POTION.FIRE_POTION", 0)],
            serde_json::json!(["FIRE_POTION", "POTION_SHAPED_ROCK"]),
            "5eca521fd068f88eae24833a65a30163c1629b6123cda1234e2908530b1a8271",
        ),
        (
            "slot 1 held: the rock takes the FIRST empty slot, 0",
            vec![potion_row("POTION.FIRE_POTION", 1)],
            serde_json::json!(["POTION_SHAPED_ROCK", "FIRE_POTION"]),
            "bef04e01b92b0e92493fbd9b27fef3eb1dab65cd57dcffc230f5a149d5a6d5dc",
        ),
        (
            "full belt: no procurement",
            vec![
                potion_row("POTION.FIRE_POTION", 0),
                potion_row("POTION.BLOCK_POTION", 1),
            ],
            serde_json::json!(["FIRE_POTION", "BLOCK_POTION"]),
            "d74f8b66da5796d12c5274fa4ae35702bf12618e2d33b893f5f2d0ad332e3aa2",
        ),
    ] {
        let mut case = full_profile_case();
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.PETRIFIED_TOAD"}),
        );
        case["save"]["players"][0]["potions"] = Value::Array(potions);
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        assert_eq!(
            opening.document.player.get("potion_slots"),
            Some(&slots),
            "{name}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{name}"
        );
        assert_ne!(
            python_view(&opening.document).differential_digest(),
            FULL_PROFILE_DIGEST,
            "{name}"
        );
    }
}

fn sozu_row() -> Value {
    serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.SOZU"})
}

/// [`full_profile_case`] owning Sozu: the control for the Sozu witnesses.
fn sozu_case() -> Value {
    let mut case = full_profile_case();
    relic(&mut case, sozu_row());
    case
}

/// The player fields of `opening` that differ from `control`'s, by name.
fn player_fields_differing(opening: &Opening, control: &Opening) -> Vec<String> {
    let (a, b) = (&opening.document.player, &control.document.player);
    let names: std::collections::BTreeSet<&String> = a
        .keys()
        .chain(b.keys())
        .filter(|key| a.get(*key) != b.get(*key))
        .collect();
    names.into_iter().cloned().collect()
}

/// A Sozu save opens, carrying the veto and the extra energy (#2890).
///
/// `Sozu` (v0.111.0) is `ShouldProcurePotion` (RVA `0x9bbf3`, false for its
/// owner) and `ModifyMaxEnergy` (`0x9bc01`, `+ EnergyVar(1)`), with no window
/// hook and no per-fight state; `pre_hook_document` carries the IL. So against
/// the same save without it, the opened document differs in the relic lists,
/// the `sozu` carrier and turn one's energy, and in nothing else: the belt,
/// every pile, every monster and every stream are the control's. Before the
/// seed this save refused as `boundary_unrepresentable`.
#[test]
fn a_sozu_save_opens_with_the_veto_carrier_and_one_more_energy() {
    let control = open(&full_profile_case()).expect("the control opens");
    let opening = open(&sozu_case()).expect("a Sozu save opens");

    assert_eq!(control.document.player.get("sozu"), None);
    assert_eq!(
        opening.document.player.get("sozu"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        opening.document.player.get("potion_slots"),
        Some(&serde_json::json!([null, null]))
    );
    // The control's 3 is the field default and so elided.
    assert_eq!(control.document.player.get("energy"), None);
    assert_eq!(opening.document.player.get("energy"), Some(&Value::from(4)));
    assert_eq!(
        player_fields_differing(&opening, &control),
        ["energy", "relics_entering", "sozu", "template_relics"]
    );
    assert_eq!(opening.document.piles, control.document.piles);
    assert_eq!(opening.document.monsters, control.document.monsters);
    assert_eq!(opening.document.rng, control.document.rng);

    // The empty-topology belt (capacity 0) takes the carrier too: the veto is
    // a fact about the owner, not about a slot, and the boundary accepts it
    // with the relic.
    let opening = open(&with_relic("RELIC.SOZU")).expect("a Sozu save without a belt opens");
    assert_eq!(
        opening.document.player.get("sozu"),
        Some(&Value::Bool(true))
    );
    assert_eq!(opening.document.player.get("potion_slots"), None);
}

/// Sozu vetoes Petrified Toad's rock: the belt stays as it was (#2890).
///
/// `PetrifiedToad/<BeforeCombatStartLate>d__4::MoveNext` (`0x32dd04`) calls
/// `PotionCmd::TryToProcure<PotionShapedRock>` unconditionally, and
/// `<TryToProcure>d__1::MoveNext` (`0x3ef588`) returns a failed result at
/// `IL_0052`-`IL_0072` when `Hook::ShouldProcurePotion` (`IL_004b`) is false,
/// before `AddPotionInternal` (`IL_008b`). So Toad + Sozu is the Sozu save
/// with one more relic row: no rock in an empty belt, a held potion kept and
/// its neighbour left empty, and no stream moved. Without Sozu the same saves
/// take the rock
/// (`a_petrified_toad_save_procures_a_shaped_rock_and_matches_the_oracle`).
///
/// The digest is the deleted Python oracle's for the empty-belt save, as
/// #2890 recorded it before the deletion. It cannot be regenerated, so it is
/// corroboration of the IL read above and not the authority for it.
#[test]
fn a_petrified_toad_save_with_sozu_opens_with_the_rock_vetoed() {
    let toad = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.PETRIFIED_TOAD"});
    let sozu_only = open(&sozu_case()).expect("the Sozu control opens");

    for (name, potions, slots) in [
        ("empty belt", vec![], serde_json::json!([null, null])),
        (
            "slot 1 held",
            vec![potion_row("POTION.FIRE_POTION", 1)],
            serde_json::json!([null, "FIRE_POTION"]),
        ),
    ] {
        let mut case = full_profile_case();
        relic(&mut case, toad.clone());
        relic(&mut case, sozu_row());
        let empty = potions.is_empty();
        case["save"]["players"][0]["potions"] = Value::Array(potions);
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        assert_eq!(
            opening.document.player.get("potion_slots"),
            Some(&slots),
            "{name}"
        );
        assert_eq!(
            opening.document.player.get("sozu"),
            Some(&Value::Bool(true)),
            "{name}"
        );
        assert_eq!(opening.document.rng, sozu_only.document.rng, "{name}");
        assert_eq!(opening.document.piles, sozu_only.document.piles, "{name}");
        if empty {
            assert_eq!(
                python_view(&opening.document).differential_digest(),
                "c80266321b1d4713accf52e225804370d8afaa0ccb51c671fa36759a6a8ff70a",
                "{name}"
            );
        }
    }

    // Acquisition order does not matter: the veto is a `Should` hook over
    // every listener, not a same-hook race with the Toad.
    let mut case = sozu_case();
    relic(&mut case, toad);
    let opening = open(&case).expect("Sozu before the Toad opens");
    assert_eq!(
        opening.document.player.get("potion_slots"),
        Some(&serde_json::json!([null, null]))
    );
}

/// Sozu vetoes Delicate Frond's fill after one generated potion (#2890).
///
/// `DelicateFrond/<BeforeCombatStart>d__2::MoveNext` (`0x3229bc`) enters its
/// loop on an open slot, generates one potion (`IL_0044`, two
/// `CombatPotionGeneration` draws) and leaves on the failed procurement
/// (`IL_00b7`-`IL_00bc`). So the belt stays empty and the stream moves two
/// draws, not two per open slot; a full belt never enters the loop.
#[test]
fn a_delicate_frond_save_with_sozu_spends_one_generation_and_fills_nothing() {
    // v0.113.0 (#4181): the two draws are the player's NonCombatGeneration
    // ([`with_player_rng`]); CombatPotionGeneration no longer moves.
    let control = open(&with_player_rng(sozu_case())).expect("the Sozu control opens");
    let base = non_combat_generation_counter(&control);

    let mut case = frond_case(vec![]);
    relic(&mut case, sozu_row());
    let opening = open(&case).expect("Frond + Sozu opens");
    assert_eq!(
        opening.document.player.get("potion_slots"),
        Some(&serde_json::json!([null, null]))
    );
    assert_eq!(non_combat_generation_counter(&opening), base + 2);
    assert_eq!(
        potion_generation_counter(&opening),
        potion_generation_counter(&control)
    );

    let mut full = frond_case(vec![
        potion_row("POTION.FIRE_POTION", 0),
        potion_row("POTION.BLOCK_POTION", 1),
    ]);
    relic(&mut full, sozu_row());
    let opening = open(&full).expect("a full belt opens");
    assert_eq!(non_combat_generation_counter(&opening), base);
}

/// What stays refused under Sozu, each by its own name (#2890).
///
/// The seed admits the carrier; it widens no other gate. A procuring relic
/// still needs the exact belt capacity (its guard reads the slots before Sozu
/// is asked). Belt Buckle was this test's second example until #3617 ported
/// its combat-start body; it now opens, with Sozu and without, to the same
/// empty-belt grant, since Sozu vetoes procurement and not the Buckle.
#[test]
fn a_sozu_save_keeps_the_procuring_relics_own_refusals() {
    for procurer in ["RELIC.PETRIFIED_TOAD", "RELIC.DELICATE_FROND"] {
        let refusal = open(&with_relics(procurer, "RELIC.SOZU")).expect_err("capacity 0 refuses");
        assert_eq!(refusal.class(), "potion_belt_not_exact", "{procurer}");
        assert!(refusal.to_string().contains(procurer), "{refusal}");
    }
    let buckle = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.BELT_BUCKLE"});
    let mut without = full_profile_case();
    relic(&mut without, buckle.clone());
    let without = open(&without).expect("Belt Buckle opens without Sozu");
    let mut with = sozu_case();
    relic(&mut with, buckle);
    let with = open(&with).expect("and with it");
    assert_eq!(buckle_state(&with), buckle_state(&without));
    assert_eq!(buckle_state(&with), (Some(true), Some(true), 2));
}

/// A Petrified Toad fight without an exact positive belt capacity refuses,
/// as the oracle does (`_potion_slots_from_entry` with `require_capacity`:
/// *"requires exact positive max_potion_slot_count and save-backed potion slot
/// rows"*). `empty_belt_case` is exactly that save: capacity 0.
#[test]
fn a_petrified_toad_save_without_an_exact_belt_capacity_refuses() {
    let refusal = open(&with_relic("RELIC.PETRIFIED_TOAD")).expect_err("capacity 0 refuses");
    assert_eq!(refusal.class(), "potion_belt_not_exact");
    assert!(
        refusal.to_string().contains("RELIC.PETRIFIED_TOAD"),
        "{refusal}"
    );

    // A slot row past the recorded capacity is the other arm.
    let mut case = full_profile_case();
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.PETRIFIED_TOAD"}),
    );
    case["save"]["players"][0]["potions"] = Value::Array(vec![potion_row("POTION.FIRE_POTION", 2)]);
    let refusal = open(&case).expect_err("an out-of-range row refuses");
    // Since #2791 the malformed row refuses by its own name, before the
    // Toad's capacity gate is consulted.
    assert_eq!(refusal.class(), "potion_belt_row_malformed");
}

/// The opened document's `CombatPotionGeneration` counter.
fn potion_generation_counter(opening: &Opening) -> u64 {
    opening.document.rng["potion_generation"].counter
}

/// The opened document's player `NonCombatGeneration` counter, the stream
/// Delicate Frond draws since v0.113.0.
fn non_combat_generation_counter(opening: &Opening) -> u64 {
    opening.document.rng["non_combat_generation"].counter
}

/// A recorded player seed (`SerializablePlayerRngSet.Seed`, from
/// `fixtures/capture_run_pair_v1/save.json`).
const PLAYER_RNG_SEED: u64 = 17_904_998_161_031_602_919;

/// `case` with a player RNG set that records only its seed.
///
/// v0.113.0 (#4181): Delicate Frond and Entropic Brew draw the player's
/// `NonCombatGeneration` (`DelicateFrond/<BeforeCombatStart>d__2::MoveNext`
/// `0x360fd8` IL_0034-IL_0039 `Player::get_PlayerRng`,
/// `PlayerRngSet::get_NonCombatGeneration`; v0.111.0 `0x3229bc` read
/// `RunRngSet::get_CombatPotionGeneration`), so a save without `players[0].rng`
/// leaves that stream vacant and both refuse by name. Every real schema-20
/// save records the set; the synthetic fixture save does not, so the cases
/// that reach either body add it. With no recorded rows the stream starts at
/// counter 0 from the seed, as `PlayerRngSet::FromSerializable` creates it.
fn with_player_rng(mut case: Value) -> Value {
    case["save"]["players"][0]["rng"] = serde_json::json!({"seed": PLAYER_RNG_SEED, "rngs": {}});
    case
}

fn frond_case(potions: Vec<Value>) -> Value {
    let mut case = with_orb_stream(with_player_rng(full_profile_case()));
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.DELICATE_FROND"}),
    );
    case["save"]["players"][0]["potions"] = Value::Array(potions);
    case
}

/// `RELIC.DELICATE_FROND` fills every open slot at `BeforeCombatStart`
/// (#3533).
///
/// `DelicateFrond/<BeforeCombatStart>d__2::MoveNext` (`0x3229bc`) is
/// `while (Owner.HasOpenPotionSlots)` around one out-of-combat factory potion
/// and a first-empty-slot `TryToProcure`. The body is
/// `engine::potions::delicate_frond_before_combat_start`, whose own tests
/// carry the native witness (a recorded run's ten fights). There is no oracle
/// digest for these saves, since the Python simulator was deleted before the
/// port, so this pins what the opening does with the body: which slots fill,
/// that held potions stay, and that the stream moves two draws per open slot
/// and nothing else moves with it.
#[test]
fn a_delicate_frond_save_fills_every_open_slot_from_the_potion_stream() {
    // v0.113.0 (#4181): the stream is the player's NonCombatGeneration
    // ([`with_player_rng`]).
    let control = open(&with_player_rng(full_profile_case())).expect("the control opens");
    let base = non_combat_generation_counter(&control);

    let empty = open(&frond_case(vec![])).expect("an empty belt opens");
    let filled = empty.document.player["potion_slots"]
        .as_array()
        .expect("the belt materialises")
        .clone();
    assert_eq!(filled.len(), 2);
    assert!(filled.iter().all(Value::is_string), "{filled:?}");
    assert_eq!(non_combat_generation_counter(&empty), base + 4);

    for (name, held_slot, open_slot) in [("slot 0 held", 0, 1), ("slot 1 held", 1, 0)] {
        let opening = open(&frond_case(vec![potion_row(
            "POTION.FIRE_POTION",
            held_slot,
        )]))
        .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        let slots = &opening.document.player["potion_slots"];
        assert_eq!(slots[held_slot as usize], "FIRE_POTION", "{name}");
        // One open slot takes the stream's first potion, which is the empty
        // belt's slot 0.
        assert_eq!(slots[open_slot], filled[0], "{name}");
        assert_eq!(non_combat_generation_counter(&opening), base + 2, "{name}");
    }

    // Everything but the belt and its stream is the control's.
    let mut rng = empty.document.rng.clone();
    rng.insert(
        "non_combat_generation".to_string(),
        control.document.rng["non_combat_generation"].clone(),
    );
    assert_eq!(rng, control.document.rng);
    assert_eq!(empty.document.piles, control.document.piles);
    assert_eq!(empty.document.monsters, control.document.monsters);
}

/// #3684: the Misery ledger follows the ROOT's catalog, not the pre-hook
/// one ([`super::build`]).
///
/// The save holds no `Misery` and nothing that reaches one, so the opening
/// loads with the ledger off. Delicate Frond then fills the belt from the
/// potion stream. Over a range of seeds some fills reach `Misery` (a
/// Colorless Potion's pool holds it) and some do not. Where the opened
/// document's own catalog reaches it, the Strength the opening itself wrote
/// (Brimstone's turn-one enemy tick, a literal null applier, amount 1) is
/// recorded behind Red Mask's Weak token, exactly as in the save that held a
/// physical Misery
/// (`a_rust_opened_root_records_the_brimstone_strength_behind_red_masks_weak_token`);
/// before, such a root carried "Strength, a token, no row" and refused at
/// admission by `unplaceable entering Strength beside a reachable reducer`.
/// Where it does not, nothing is recorded and the document is the one the
/// single run built. Either way the document reloads to itself.
///
/// The potion stream is reseeded per case to find both arms; a fill that
/// reaches `Misery` is, for example, an Entropic Brew, whose procurable
/// set is the whole potion pool.
#[test]
fn an_opening_whose_procured_potion_reaches_misery_records_its_strength_rows() {
    use crate::boundary::HotBoundary;
    let wall = "unplaceable entering Strength beside a reachable reducer";
    let mut seen = [0usize; 2];
    for n in 0..48 {
        let mut case = frond_case(vec![]);
        for id in ["RELIC.BRIMSTONE", "RELIC.RED_MASK"] {
            relic(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": id}),
            );
        }
        // Another potion stream per case; every other stream is the save's.
        let words =
            crate::rng::run_stream_at_zero(&format!("E3684S{n}"), "potion_generation").words;
        // v0.113.0 (#4181): the Frond's stream is the player's
        // NonCombatGeneration, so that is the one reseeded.
        case["save"]["players"][0]["rng"]["rngs"]["non_combat_generation"] = serde_json::json!({
            "counter": 0, "s0": words[0], "s1": words[1], "s2": words[2], "s3": words[3]});
        let Ok(opening) = open(&case) else {
            continue;
        };
        let root = HotBoundary::catalog_from_canonical(&opening.document)
            .unwrap_or_else(|refusal| panic!("seed {n}: {refusal}"));
        let reaches = root.session_bookkeeping().misery_ledger;
        let rows = monster_field(&opening.document, "power_attachments");
        assert!(!rows.is_empty(), "seed {n}");
        for row in &rows {
            if reaches {
                assert_eq!(
                    *row,
                    serde_json::json!([["strength", "none", 0, 1, 1]]),
                    "seed {n}: potions {}",
                    opening.document.player["potion_slots"]
                );
            } else {
                assert_eq!(*row, Value::Null, "seed {n}");
            }
        }
        let state = HotBoundary::from_canonical(&opening.document, &root)
            .unwrap_or_else(|refusal| panic!("seed {n}: {refusal}"));
        // The root reloads to itself. The one field left out is the record
        // itself: the root's catalog can keep the other two session bits by
        // closure, which the opening does not carry back.
        let mut reloaded = HotBoundary::to_canonical(&state, &root);
        let mut opened = opening.document.clone();
        reloaded.player.remove("session_bookkeeping");
        opened.player.remove("session_bookkeeping");
        assert_eq!(reloaded, opened, "seed {n}: the root reloads to itself");
        if let Err(refusal) = crate::engine::admit(&opening.document, &state, &root) {
            assert!(!refusal.to_string().contains(wall), "seed {n}: {refusal}");
        }
        // #3756: the record names every bit the root keeps, the ledger's
        // among them.
        let recorded = crate::catalog::SessionBookkeeping::NAMES
            .into_iter()
            .zip(root.session_bookkeeping().bits())
            .filter_map(|(name, bit)| bit.then_some(Value::from(name)))
            .collect::<Vec<_>>();
        assert_eq!(
            opening.document.player.get("session_bookkeeping"),
            (!recorded.is_empty())
                .then_some(Value::Array(recorded))
                .as_ref(),
            "seed {n}: the record is written exactly where a bit was carried back"
        );
        seen[usize::from(reaches)] += 1;
    }
    assert!(seen[0] > 0 && seen[1] > 0, "both arms: {seen:?}");
}

/// #3756: the other two session bits follow the ROOT's catalog too
/// ([`super::build`]).
///
/// Delicate Frond fills the belt from a reseeded potion stream and
/// Whispering Earring auto-plays the dealt Hand, so the opening starts card
/// plays of its own. Where the opened document's catalog holds a
/// `Normality` (a fill whose pool reaches the curse pool) the root's
/// started-play count is the number of plays the opening started; before,
/// it was zero beside a catalog that could put a `Normality` in Hand that
/// same turn. Where it does not, the field stays at its default.
///
/// `self_return_uids` has nothing to carry: every card a Rust opening writes
/// has a uid, so building with that bit recorded gives the same document.
/// The loop establishes that for every fill it meets.
#[test]
fn an_opening_whose_procured_potion_reaches_normality_counts_its_own_plays() {
    use crate::boundary::HotBoundary;
    use crate::catalog::SessionBookkeeping;
    let count = "normality_card_plays_started_this_turn";
    let mut seen = [0usize; 2];
    let mut self_return_seen = 0usize;
    let mut defect_seen = 0usize;
    for n in 0..64 {
        let mut case = with_whispering_earring(frond_case(vec![]));
        let words =
            crate::rng::run_stream_at_zero(&format!("E3756N{n}"), "potion_generation").words;
        // v0.113.0 (#4181): the Frond's stream is the player's
        // NonCombatGeneration, so that is the one reseeded.
        case["save"]["players"][0]["rng"]["rngs"]["non_combat_generation"] = serde_json::json!({
            "counter": 0, "s0": words[0], "s1": words[1], "s2": words[2], "s3": words[3]});
        let Ok(opening) = open(&case) else {
            continue;
        };
        let root = HotBoundary::catalog_from_canonical(&opening.document)
            .unwrap_or_else(|refusal| panic!("seed {n}: {refusal}"));
        let implied = root.session_bookkeeping();
        let started = opening
            .document
            .player
            .get(count)
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let plays = opening
            .document
            .player
            .get("card_plays_started_this_turn")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if implied.normality_count {
            assert!(started > 0, "seed {n}: the opening's plays are counted");
            if plays > 0 {
                assert_eq!(started, plays, "seed {n}");
            }
        } else {
            assert_eq!(started, 0, "seed {n}");
        }
        seen[usize::from(implied.normality_count)] += 1;

        // The record names exactly the bits the root keeps.
        let recorded = SessionBookkeeping::NAMES
            .into_iter()
            .zip(implied.bits())
            .filter_map(|(name, bit)| bit.then_some(Value::from(name)))
            .collect::<Vec<_>>();
        assert_eq!(
            opening.document.player.get("session_bookkeeping"),
            (!recorded.is_empty())
                .then_some(Value::Array(recorded))
                .as_ref(),
            "seed {n}"
        );

        // `self_return_uids` alone changes nothing but its own record.
        {
            let entry = entry_facts(&case);
            let options = OpeningOptions::default();
            let (plain, kept) =
                super::build_keeping(&entry, &options, SessionBookkeeping::default())
                    .expect("the first run opens");
            // The defect: the single run, which is what the opening used to
            // hand over, counted nothing.
            if implied.normality_count && !kept.normality_count {
                assert_eq!(plain.document.player.get(count), None, "seed {n}");
                defect_seen += 1;
            }
            let mut with_bit = kept;
            with_bit.self_return_uids = true;
            let (forced, _) =
                super::build_keeping(&entry, &options, with_bit).expect("the forced run opens");
            let strip = |document: &crate::canonical::CanonicalStateV2| {
                let mut document = document.clone();
                document.player.remove("session_bookkeeping");
                document
            };
            assert_eq!(strip(&plain.document), strip(&forced.document), "seed {n}");
            self_return_seen += usize::from(implied.self_return_uids);
        }

        // The root reloads to itself and is not refused for its count.
        let state = HotBoundary::from_canonical(&opening.document, &root)
            .unwrap_or_else(|refusal| panic!("seed {n}: {refusal}"));
        assert_eq!(
            HotBoundary::to_canonical(&state, &root),
            opening.document,
            "seed {n}: the root reloads to itself"
        );
    }
    assert!(seen[0] > 0 && seen[1] > 0, "both arms: {seen:?}");
    assert!(self_return_seen > 0, "a fill reached a self-return card");
    assert!(defect_seen > 0, "a single run that dropped its own plays");
}

/// A full belt never enters the loop (`IL_0023` branches to the guard at
/// `IL_00be`), so the fight is the same save without the relic's effect: no
/// draw, no procurement.
#[test]
fn a_delicate_frond_save_with_a_full_belt_draws_nothing() {
    let potions = vec![
        potion_row("POTION.FIRE_POTION", 0),
        potion_row("POTION.BLOCK_POTION", 1),
    ];
    // v0.113.0 (#4181): the Frond case carries the player's RNG set
    // ([`with_player_rng`]), so the control does too.
    let mut control = with_player_rng(full_profile_case());
    control["save"]["players"][0]["potions"] = Value::Array(potions.clone());
    let control = open(&control).expect("the full-belt control opens");
    let opening = open(&frond_case(potions)).expect("a full belt opens");
    assert_eq!(
        opening.document.player.get("potion_slots"),
        Some(&serde_json::json!(["FIRE_POTION", "BLOCK_POTION"]))
    );
    assert_eq!(opening.document.rng, control.document.rng);
}

/// Frond runs in the ordinary `BeforeCombatStart` walk and Petrified Toad in
/// the `…Late` one (`Hook/<BeforeCombatStart>d__18::MoveNext` `0x3d2574`), so
/// the Frond fills the belt first and the Toad's Shaped Rock finds no slot,
/// whichever relic was acquired first.
#[test]
fn a_delicate_frond_fills_the_belt_before_petrified_toad_procures() {
    let frond_only = open(&frond_case(vec![])).expect("Frond alone opens");
    for toad_first in [false, true] {
        let mut case = frond_case(vec![]);
        let toad = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.PETRIFIED_TOAD"});
        let relics = case["save"]["players"][0]["relics"]
            .as_array_mut()
            .expect("the save's relics are an array");
        if toad_first {
            relics.insert(0, toad);
        } else {
            relics.push(toad);
        }
        let opening = open(&case).expect("Frond + Toad opens");
        assert_eq!(
            opening.document.player.get("potion_slots"),
            frond_only.document.player.get("potion_slots"),
            "toad_first={toad_first}"
        );
        assert_eq!(opening.document.rng, frond_only.document.rng);
    }
}

/// Like the Toad, a Frond fight without an exact positive belt capacity
/// refuses: "every open slot" is a count only the recorded capacity gives.
#[test]
fn a_delicate_frond_save_without_an_exact_belt_capacity_refuses() {
    let refusal = open(&with_relic("RELIC.DELICATE_FROND")).expect_err("capacity 0 refuses");
    assert_eq!(refusal.class(), "potion_belt_not_exact");
    assert!(
        refusal.to_string().contains("RELIC.DELICATE_FROND"),
        "{refusal}"
    );
}

/// A Frond save whose owner's pool is not proven never reaches the body: the
/// boundary already refuses a materialised belt without a pool proof
/// (`potions::potion_belt_state_is_exact`), Frond or not. [`case`] records no
/// unlock profile. The body's own provenance refusal is witnessed in
/// `engine::potions::delicate_frond_tests`.
#[test]
fn a_delicate_frond_save_without_a_pool_proof_refuses_like_the_same_save_without_it() {
    let mut base = with_orb_stream(case());
    base["save"]["players"][0]
        .as_object_mut()
        .unwrap()
        .remove("unlock_state");
    let control = open(&base).expect_err("an unproven belt refuses at the boundary");
    let mut with_frond = base;
    relic(
        &mut with_frond,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.DELICATE_FROND"}),
    );
    let refusal = open(&with_frond).expect_err("so does the same save with the Frond");
    assert_eq!(refusal.class(), "boundary_unrepresentable");
    assert_eq!(refusal.to_string(), control.to_string());
}

// ---------------------------------------------------------------------------
// Every potion-belt row is placed exactly or refused by name (#2791)
// ---------------------------------------------------------------------------
//
// Until #2791 three `?` arms in `potion_slots` — a row with no `slot_index`, a
// negative one, one at or past the recorded capacity — returned `None`, which
// *elided* the belt: a well-formed document silently missing the saved
// potions. Each arm is witnessed twice below: directly on `potion_slots`, and
// end to end through a synthetic save, where the refusal must surface from
// `open` rather than a document without `potion_slots`.

/// [`recorded_belt_case`] at capacity two holding `relics` in that order.
fn buckle_case(rows: Vec<Value>, relics: &[&str]) -> Value {
    let mut case = recorded_belt_case(2, rows);
    for id in relics {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    case
}

/// `(belt_buckle, belt_buckle_applied, dexterity)` of an opened root.
fn buckle_state(opening: &Opening) -> (Option<bool>, Option<bool>, i64) {
    let player = &opening.document.player;
    (
        player.get("belt_buckle").and_then(Value::as_bool),
        player.get("belt_buckle_applied").and_then(Value::as_bool),
        player.get("dexterity").and_then(Value::as_i64).unwrap_or(0),
    )
}

/// `RELIC.BELT_BUCKLE` opens (#3617): two Dexterity and the latch on an empty
/// belt, neither with a potion held.
///
/// `BeltBuckle/<BeforeCombatStart>d__11::MoveNext` (`0x31f444`), cited on
/// `engine::potions::belt_buckle_before_combat_start`. Each root is compared,
/// whole, with the same save without the relic: the ownership flag, the
/// latch and the Dexterity are the only fields that move. Both roots load and
/// admit.
#[test]
fn a_belt_buckle_save_opens_with_dexterity_only_on_an_empty_belt() {
    const BUCKLE: &str = "RELIC.BELT_BUCKLE";
    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        let player = value["player"].as_object_mut().unwrap();
        for field in [
            "belt_buckle",
            "belt_buckle_applied",
            "dexterity",
            "relics_entering",
        ] {
            player.remove(field);
        }
        value
    };
    for (name, rows, expected) in [
        ("empty belt", vec![], (Some(true), Some(true), 2)),
        (
            "one potion held",
            vec![potion_row("POTION.FIRE_POTION", 0)],
            (Some(true), None, 0),
        ),
    ] {
        let control = opens_and_admits(&buckle_case(rows.clone(), &[]), name);
        let opening = opens_and_admits(&buckle_case(rows, &[BUCKLE]), name);
        assert_eq!(buckle_state(&opening), expected, "{name}");
        assert_eq!(buckle_state(&control), (None, None, 0), "{name} control");
        assert_eq!(
            strip(&opening.document),
            strip(&control.document),
            "{name}: nothing else moves"
        );
    }
}

/// Belt Buckle beside each combat-start procurer on an empty belt, in both
/// inventory orders: the procured potion takes the Dexterity back.
///
/// `CombatManager.IsInProgress` is already set when `BeforeCombatStart` runs,
/// so a procurement reaches `<AfterPotionProcured>d__13` (`0x31f164`) and its
/// `RemoveDexterity`. Delicate Frond is a same-walk peer: Buckle first grants
/// and loses the two, Frond first leaves a belt the Buckle finds non-empty.
/// Petrified Toad runs in the later walk and always takes them back. Every
/// case ends with no Dexterity and a clear latch, and equals the same save
/// without the Buckle but for its ownership flag.
#[test]
fn belt_buckle_beside_a_combat_start_procurer_ends_without_its_dexterity() {
    const BUCKLE: &str = "RELIC.BELT_BUCKLE";
    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        let player = value["player"].as_object_mut().unwrap();
        player.remove("belt_buckle");
        player.remove("relics_entering");
        value
    };
    for procurer in ["RELIC.DELICATE_FROND", "RELIC.PETRIFIED_TOAD"] {
        // v0.113.0 (#4181): the Frond needs the player's RNG set
        // ([`with_player_rng`]).
        let case = |relics: &[&str]| {
            let case = buckle_case(vec![], relics);
            if procurer == "RELIC.DELICATE_FROND" {
                with_orb_stream(with_player_rng(case))
            } else {
                case
            }
        };
        let control = open(&case(&[procurer]))
            .unwrap_or_else(|refusal| panic!("{procurer} control: {refusal}"));
        for order in [[BUCKLE, procurer], [procurer, BUCKLE]] {
            let opening = opens_and_admits(&case(&order), procurer);
            assert_eq!(
                buckle_state(&opening),
                (Some(true), None, 0),
                "{order:?}: the procurement took the Dexterity back"
            );
            assert_eq!(
                strip(&opening.document),
                strip(&control.document),
                "{order:?}"
            );
        }
    }
    // Without an exact positive belt capacity the Buckle's question (does the
    // belt hold a potion) has no answer the belt state can carry: refused by
    // name, as the procurers are.
    let refusal = open(&with_relic(BUCKLE)).expect_err("capacity 0 refuses");
    assert_eq!(refusal.class(), "potion_belt_not_exact");
    assert!(refusal.to_string().contains(BUCKLE), "{refusal}");
    // A procurer that cannot procure leaves the Buckle's grant alone: Sozu
    // blocks the Toad, so the empty belt keeps its two Dexterity.
    let blocked = open(&buckle_case(
        vec![],
        &[BUCKLE, "RELIC.PETRIFIED_TOAD", "RELIC.SOZU"],
    ))
    .expect("Sozu beside the Toad opens");
    assert_eq!(buckle_state(&blocked), (Some(true), Some(true), 2));
}

/// The fixture save with `rows` as its potion belt and `capacity` recorded.
fn recorded_belt_case(capacity: i64, rows: Vec<Value>) -> Value {
    let mut case = full_profile_case();
    case["save"]["players"][0]["max_potion_slot_count"] = Value::from(capacity);
    case["save"]["players"][0]["potions"] = Value::Array(rows);
    case
}

fn belt_refusal(slots: Result<Option<Vec<Value>>, OpeningRefusal>) -> OpeningRefusal {
    match slots {
        Err(refusal) => refusal,
        Ok(slots) => panic!("expected a named refusal, got {slots:?}"),
    }
}

#[test]
fn a_well_formed_belt_materialises_every_row_at_its_slot() {
    // Out of save order, with an empty slot between: the rows land at their
    // recorded indices and the recorded capacity fixes the trailing empties.
    let entry = entry_facts(&recorded_belt_case(
        4,
        vec![
            potion_row("POTION.BLOCK_POTION", 2),
            potion_row("POTION.FIRE_POTION", 0),
        ],
    ));
    assert_eq!(
        super::potion_slots(&entry).expect("a well-formed belt places"),
        Some(vec![
            Value::from("FIRE_POTION"),
            Value::Null,
            Value::from("BLOCK_POTION"),
            Value::Null,
        ])
    );

    // The last in-range slot, capacity - 1, is admitted.
    let entry = entry_facts(&recorded_belt_case(
        2,
        vec![potion_row("POTION.FIRE_POTION", 1)],
    ));
    assert_eq!(
        super::potion_slots(&entry).unwrap(),
        Some(vec![Value::Null, Value::from("FIRE_POTION")])
    );
    let opening = open(&recorded_belt_case(
        2,
        vec![potion_row("POTION.FIRE_POTION", 1)],
    ))
    .expect("an in-range belt opens");
    assert_eq!(
        opening.document.player.get("potion_slots"),
        Some(&serde_json::json!([null, "FIRE_POTION"]))
    );

    // No rows and no positive capacity is the elided default, natively a belt
    // of no slots; it is not a refusal.
    for capacity in [0, -1] {
        let entry = entry_facts(&recorded_belt_case(capacity, vec![]));
        assert_eq!(super::potion_slots(&entry).unwrap(), None, "{capacity}");
    }
}

#[test]
fn a_belt_row_without_a_slot_index_refuses_by_name() {
    let rows = vec![serde_json::json!({"id": "POTION.FIRE_POTION"})];
    let entry = entry_facts(&recorded_belt_case(3, rows.clone()));
    assert_eq!(
        belt_refusal(super::potion_slots(&entry)),
        OpeningRefusal::PotionBeltRowMalformed {
            potion: "POTION.FIRE_POTION".to_string(),
            slot_index: None,
            capacity: Some(3),
        }
    );
    let refusal = open(&recorded_belt_case(3, rows)).expect_err("a missing slot_index refuses");
    assert_eq!(refusal.class(), "potion_belt_row_malformed");
}

#[test]
fn a_negative_belt_slot_index_refuses_by_name() {
    // Natively `AddPotionInternal` would redirect it to the first empty slot;
    // the game never writes one, so it refuses rather than guessing.
    let rows = vec![
        potion_row("POTION.BLOCK_POTION", 0),
        potion_row("POTION.FIRE_POTION", -1),
    ];
    let entry = entry_facts(&recorded_belt_case(3, rows.clone()));
    assert_eq!(
        belt_refusal(super::potion_slots(&entry)),
        OpeningRefusal::PotionBeltRowMalformed {
            potion: "POTION.FIRE_POTION".to_string(),
            slot_index: Some(-1),
            capacity: Some(3),
        }
    );
    let refusal = open(&recorded_belt_case(3, rows)).expect_err("a negative slot_index refuses");
    assert_eq!(refusal.class(), "potion_belt_row_malformed");
}

#[test]
fn a_belt_row_at_or_past_the_recorded_capacity_refuses_by_name() {
    // At the capacity, past it, and any row under a zero capacity (natively a
    // belt of no slots, where every index is out of range).
    for (capacity, index) in [(2, 2), (2, 7), (0, 0)] {
        let rows = vec![potion_row("POTION.FIRE_POTION", index)];
        let entry = entry_facts(&recorded_belt_case(capacity, rows.clone()));
        assert_eq!(
            belt_refusal(super::potion_slots(&entry)),
            OpeningRefusal::PotionBeltRowMalformed {
                potion: "POTION.FIRE_POTION".to_string(),
                slot_index: Some(index),
                capacity: Some(capacity),
            },
            "capacity {capacity}, index {index}"
        );
        let refusal = open(&recorded_belt_case(capacity, rows))
            .expect_err("an out-of-range slot_index refuses end to end");
        assert_eq!(refusal.class(), "potion_belt_row_malformed");
    }
}

#[test]
fn without_a_recorded_capacity_the_belt_runs_to_the_highest_row_and_malformed_rows_refuse() {
    // No save omits `max_potion_slot_count`, but an entry-facts document may,
    // so the capacity-free branch is witnessed on the document directly.
    let mut entry = entry_facts(&recorded_belt_case(
        3,
        vec![potion_row("POTION.FIRE_POTION", 1)],
    ));
    entry.belt.max_potion_slot_count = None;
    assert_eq!(
        super::potion_slots(&entry).unwrap(),
        Some(vec![Value::Null, Value::from("FIRE_POTION")])
    );
    // With no rows either, nothing materialises.
    let mut empty = entry.clone();
    empty.belt.slots.clear();
    assert_eq!(super::potion_slots(&empty).unwrap(), None);
    // The missing and negative arms refuse on this branch too; before #2791
    // an all-unindexed belt fell out of the `max()?` and was elided.
    for slot_index in [None, Some(-2)] {
        let mut malformed = entry.clone();
        malformed.belt.slots[0].slot_index = slot_index;
        assert_eq!(
            belt_refusal(super::potion_slots(&malformed)),
            OpeningRefusal::PotionBeltRowMalformed {
                potion: "POTION.FIRE_POTION".to_string(),
                slot_index,
                capacity: None,
            }
        );
    }
}

// ---------------------------------------------------------------------------
// The gate tables are DERIVED, so the derivation is pinned (#2731)
// ---------------------------------------------------------------------------
//
// Until #2731 the derivation of `OPENING_WINDOW_RELIC_BODIES` lived only in a
// doc comment, and nothing went red when the oracle named a relic with an
// opening-window body that this crate has no subscriber for. That is exactly
// how Red Mask, Bag of Marbles, Twisted Funnel and Lantern came to emit a
// document silently missing their effect for the whole life of the slice.
//
// `fixtures/opening_relic_hooks_v1.json` is the oracle's own relic-hook
// manifest, written by `tools/gen_opening_relic_pins.py` from frozen
// `combat_sim`. Since #2827 item D it is frozen data pinned by
// `tools/frozen_oracle_data.py`, and #2999 deleted the generator. The two
// tests below re-derive the gate from it in both directions.
//
// v0.113.0 (#4181): the eleven relics this build gives an opening hook
// (Bath Robes, Bizarre Lamp, Byrdine, Conductor's Baton, Exercise Mat,
// Ocarina, Ringing Triangle, Song Bow, Storyteller, Tormentous Collar,
// Wuppy) are rows `tools/opening_relic_hooks.py` derived from the v0.113.0
// assembly's declared hook methods; the frozen v0.111.0 rows are unchanged.

const ORACLE_RELIC_HOOKS: &str = include_str!("../../../fixtures/opening_relic_hooks_v1.json");

fn manifest() -> Value {
    serde_json::from_str(ORACLE_RELIC_HOOKS).expect("the relic-hook manifest is JSON")
}

/// One relic row of the manifest, in the three terms the derivation uses.
struct ManifestRow {
    relic: String,
    /// Declares a body on one of the five combat-start / first-deal hooks.
    window: bool,
    /// Declares a body on one of the three turn-start hooks.
    turn_one: bool,
    /// In `combat_sim.TEMPLATE_RELICS`, so its rules compile in Rust.
    template: bool,
    /// Named from somewhere in Rust that can run a body — derived by the
    /// generator (deleted #2999, frozen), never by hand.
    rust_body: bool,
}

fn manifest_rows() -> Vec<ManifestRow> {
    let manifest = manifest();
    let rows = manifest["relics"]
        .as_array()
        .expect("the manifest carries relic rows")
        .clone();
    rows.iter()
        .map(|row| {
            let hooks = |key: &str| {
                !row[key]
                    .as_array()
                    .expect("hook lists are arrays")
                    .is_empty()
            };
            let flag = |key: &str| row[key].as_bool().expect("a boolean flag");
            ManifestRow {
                relic: row["relic"].as_str().expect("a relic name").to_string(),
                window: hooks("window_hooks"),
                turn_one: hooks("turn_one_hooks"),
                template: flag("template"),
                rust_body: flag("rust_body_site"),
            }
        })
        .collect()
}

/// The manifest is this build's, and its hook groups are the eight the two
/// tables were derived over.
///
/// Without this the tests below could pass against a manifest derived over a
/// narrower hook set — which is the original defect restated, not a fix.
#[test]
fn the_relic_hook_manifest_is_this_builds_and_covers_the_eight_hooks() {
    let manifest = manifest();
    assert_eq!(
        manifest["schema"],
        Value::from("sts-sim-opening-relic-hooks-v1")
    );
    // v0.113.0 (#4181): the stamp is honest once the rows this build adds
    // are in (`tools/opening_relic_hooks.py`, from the v0.113.0 assembly).
    assert_eq!(manifest["game_build"], Value::from("v0.114.0"));
    assert_eq!(
        manifest["opening_window_hooks"],
        serde_json::json!([
            "AfterRoomEntered",
            "BeforeCombatStart",
            "BeforeCombatStartLate",
            "BeforeHandDraw",
            "ModifyHandDraw"
        ])
    );
    assert_eq!(
        manifest["turn_one_hooks"],
        serde_json::json!([
            "BeforeSideTurnStart",
            "AfterSideTurnStart",
            "AfterPlayerTurnStart"
        ])
    );
}

/// A non-template relic with a body on one of the eight hooks is gated, or has
/// a Rust body, or is an explicitly justified exclusion — and every gate entry
/// is one the oracle still names.
///
/// This is the assertion the slice was missing. It fails if a relic acquires a
/// turn-1 opening-window body with no Rust subscriber and no gate entry, and it
/// fails the other way too: an entry left in a table after its relic gained a
/// body, or stopped declaring one, is a stale refusal that over-refuses real
/// fights.
#[test]
fn every_opening_window_relic_body_is_gated_or_explicitly_excluded() {
    let rows = manifest_rows();
    let mut window = 0;
    let mut turn_one = 0;
    let mut turn_one_unsubscribed = 0;
    for row in &rows {
        if row.template {
            continue;
        }
        let relic = row.relic.as_str();
        if row.window {
            window += 1;
            // The five-hook half is unchanged by #2731 and rests on the
            // template argument alone: the opening's gate positions are the
            // oracle's, and the five state-seeding exclusions are written by
            // the opening itself.
            assert!(
                super::OPENING_WINDOW_RELIC_BODIES.contains(&relic)
                    || super::OPENING_WINDOW_GATE_EXCLUSIONS.contains(&relic),
                "{relic} declares a combat-start/first-deal body and is \
                 neither gated nor an explicit exclusion"
            );
        }
        if !row.turn_one {
            continue;
        }
        turn_one += 1;
        if row.rust_body {
            // A Rust body exists, so the hook reaches real code. Whether that
            // body is *correct* is the engine's business and its own tests';
            // this gate is only about bodies that are not there at all.
            continue;
        }
        turn_one_unsubscribed += 1;
        // The turn-1 half accepts the five-hook table too: `POCKETWATCH`
        // declares bodies in both groups and already refuses there, and
        // `BOOMING_CONCH` is a window exclusion with its own gate.
        // (`PAELS_LEGION`, `LETTER_OPENER`, `PAELS_FLESH` and
        // `PHYLACTERY_UNBOUND` were also here until #2827 retired their window
        // gates; their turn-1 bodies are in `engine::relics`, so they never
        // reach here.)
        assert!(
            super::TURN_ONE_RELIC_BODIES.contains(&relic)
                || super::TURN_ONE_ORB_RELICS.contains(&relic)
                || super::TURN_ONE_GATE_EXCLUSIONS.contains(&relic)
                || super::OPENING_WINDOW_RELIC_BODIES.contains(&relic)
                || super::OPENING_WINDOW_GATE_EXCLUSIONS.contains(&relic),
            "{relic} declares a turn-1 body the opening runs, this crate has \
             no subscriber for it, and it is neither gated nor an explicit \
             exclusion — so the opening would emit a document missing the \
             effect with nothing to refuse it (#2731)"
        );
    }
    // The counts the doc comments quote, so prose and code cannot drift. The
    // third one is what keeps the loop above non-vacuous: a manifest whose
    // `rust_body_site` was true everywhere would skip every assertion.
    // v0.113.0 (#4181): 46 -> 54 and 53 -> 56 with the eleven relics the
    // build adds an opening hook to (eight window, three turn-1; all three
    // turn-1 ones have Rust bodies, so the unsubscribed count stays 1).
    assert_eq!(window, 54, "non-template relics with a five-hook body");
    assert_eq!(turn_one, 56, "non-template relics with a turn-1 body");
    // 11 until 2026-09-22; `RED_MASK`, `BAG_OF_MARBLES` and `LANTERN` gained
    // engine bodies in this slice, so the generator now finds all three from a
    // body root (`engine/relics.rs`). 7 since `CRACKED_CORE` gained its
    // turn-1 channel there the same day (#2827). 6 since `SYMBIOTIC_VIRUS`
    // gained its turn-1 Dark channel there too (#2827,
    // `engine::relics::symbiotic_virus_after_side_turn_start`). 4 since
    // `BELLOWS` and `FESTIVE_POPPER` gained their `AfterPlayerTurnStart`
    // bodies in `engine::relics::after_player_turn_start_body` (#2827,
    // 2026-09-23). 3 since `FENCING_MANUAL` gained its turn-1 Forge in
    // `engine::relics::fencing_manual_after_side_turn_start` (#3090,
    // 2026-09-25; the manifest's `rust_body_site` flipped by hand, since its
    // generator is deleted). 2 since `RUNIC_CAPACITOR` gained its turn-1
    // `AddSlots` in `engine::relics::runic_capacitor_after_side_turn_start`
    // (#3756, 2026-10-10; flipped by hand the same way).
    // 1 since `TWISTED_FUNNEL` gained its turn-1 Poison row in
    // `engine::relics::TURN_ONE_ALL_ENEMY_DEBUFFS` (#3756, 2026-10-10;
    // flipped by hand as well). 0 since `AKABEKO` moved into
    // `engine::relics::after_side_turn_start_body` (#3891).
    assert_eq!(
        turn_one_unsubscribed, 0,
        "of those, the ones with no Rust body at all"
    );

    // The reverse direction: no table entry is stale, and no relic is in two
    // tables with two different reasons.
    let named: std::collections::BTreeMap<&str, &ManifestRow> =
        rows.iter().map(|row| (row.relic.as_str(), row)).collect();
    let row_for = |relic: &str| -> &ManifestRow {
        named
            .get(relic)
            .copied()
            .unwrap_or_else(|| panic!("{relic} is not in the oracle's manifest at all"))
    };
    for relic in super::OPENING_WINDOW_RELIC_BODIES
        .into_iter()
        .chain(super::OPENING_WINDOW_GATE_EXCLUSIONS)
    {
        let row = row_for(relic);
        assert!(row.window, "{relic} no longer declares a five-hook body");
        assert!(
            !row.template,
            "{relic} is a template relic with a subscriber"
        );
    }
    for relic in super::TURN_ONE_RELIC_BODIES
        .into_iter()
        .chain(super::TURN_ONE_GATE_EXCLUSIONS)
    {
        let row = row_for(relic);
        assert!(row.turn_one, "{relic} no longer declares a turn-1 body");
        assert!(
            !row.template,
            "{relic} is a template relic with a subscriber"
        );
        assert!(
            !row.rust_body,
            "{relic} now HAS a Rust body, so gating it over-refuses — retire \
             the entry with the modeling slice that added the body"
        );
        assert!(
            !super::OPENING_WINDOW_RELIC_BODIES.contains(&relic)
                && !super::TURN_ONE_ORB_RELICS.contains(&relic),
            "{relic} is gated twice, so its census class depends on table order"
        );
    }
    for relic in super::TURN_ONE_RELIC_BODIES {
        assert!(
            !super::TURN_ONE_GATE_EXCLUSIONS.contains(&relic),
            "{relic} cannot be both gated and excluded"
        );
    }

    // The five-hook half cannot borrow the turn-1 half's `!rust_body`
    // assertion: 18 of its gate entries name a `RelicId` from a body root for
    // some OTHER hook (Pocketwatch's turn-start play counting, …), so "has a
    // Rust body" does not mean "has one for its window hook"; Letter Opener
    // was the other example here until #2827. That is exactly how
    // `RELIC.PENDULUM` sat in the gate while `engine::relics` ran both halves
    // of its body for its whole life (#2693). What replaces the assertion is a counter: a body added to a
    // gated relic moves this number and the author has to say which it is.
    let gated_with_a_body: Vec<&str> = super::OPENING_WINDOW_RELIC_BODIES
        .into_iter()
        .filter(|relic| row_for(relic).rust_body)
        .collect();
    // 24 until #2827 retired `RELIC.BOUND_PHYLACTERY`: its body site was the
    // turn>1 `AfterEnergyResetLate` re-summon, and its WINDOW body (the
    // `BeforeCombatStart` summon) is now `engine::phylactery_before_combat_start`,
    // with the parity witness below. 22 since #2827 retired
    // `RELIC.PAELS_LEGION`: its body sites were the `AfterSideTurnStart`
    // cooldown tick and the `AfterCardPlayed` trigger, and its WINDOW body
    // (the `BeforeCombatStart` pet) is now
    // `engine::passive_relic_pets_before_combat_start`, with the parity
    // witnesses below. `RELIC.BYRDPIP` left the gate in the same change but
    // never counted here: it had no Rust body site until that function named it.
    // 21 since #2827 retired `RELIC.RING_OF_THE_SNAKE`, the one entry whose
    // WINDOW body (`ModifyHandDraw`, folded in `engine::relics::modifier_total`)
    // this crate already ran: it was a measured over-refusal, and it now has
    // the parity witnesses beside Bag of Preparation's below.
    // 20 since #2827 retired `RELIC.PETRIFIED_TOAD`: its only body site was
    // `engine::fire_before_combat_start`'s by-name refusal, and that site is
    // now its WINDOW body (`engine::petrified_toad_before_combat_start_late`),
    // with the parity witnesses below. `RELIC.GIRYA` left in the same change
    // and never counted here: its body is in `entry::opening`, whose
    // `mod fixture_tests;` marker ends the generator's production text.
    // 18 since #2827 retired `RELIC.LETTER_OPENER` and `RELIC.PAELS_FLESH`:
    // their body sites were the `AfterCardPlayed` skill counter and the
    // turn>=3 `ModifyMaxEnergy` row, and their WINDOW bodies
    // (`BeforeCombatStart`) are inert in IL — a counter reset a fresh state
    // already holds, and a display call — with parity witnesses below.
    // 17 since #2827 retired `RELIC.GHOST_SEED`: its body site was the
    // generated-card `AfterCardEnteredCombat` half in `engine::cards`, and its
    // WINDOW body (the `AfterRoomEntered` Ethereal pass) is now
    // `engine::cards::ghost_seed_after_room_entered`, with the parity
    // witnesses below. `RELIC.ETERNAL_FEATHER` left in the same change and
    // never counted here: its heal is rest-site only, so it has no body site.
    // 15 after #2827 retired `RELIC.POLLINOUS_CORE` and `RELIC.VAMBRACE`.
    // Pollinous Core's body site WAS its window body (`BeforeHandDraw` /
    // `ModifyHandDraw` in `engine::relics::before_hand_draw`); the gate was
    // an over-refusal that also hid the opening's wrong seed modulus, fixed
    // with it. Vambrace's sites were its in-combat block doubling; its WINDOW
    // body (`BeforeCombatStart`) is now `engine::vambrace_before_combat_start`.
    // Parity witnesses for both are at the end of this file.
    // 13 since #2827 also retired `RELIC.KUSARIGAMA` and
    // `RELIC.PHYLACTERY_UNBOUND`:
    // their body sites were Kusarigama's `AfterCardPlayed` hit and
    // `AfterSideTurnEnd` reset, and Phylactery Unbound's turn-start summon in
    // `after_side_turn_start`. Their WINDOW bodies are Kusarigama's inert
    // counter reset (already seeded) and Phylactery Unbound's combat-start
    // summon, now `engine::phylactery_before_combat_start`, with parity
    // witnesses below.
    // 12 since #2827 item B retired `RELIC.TOOLBOX`, whose body site WAS its
    // window body (the turn-1 `BeforeHandDraw` choice in
    // `engine::relics::before_hand_draw`), with the parity witnesses at the
    // end of this file. `RELIC.SLING_OF_COURAGE` left in the same change and
    // never counted here: its body is in `entry::opening`.
    // 11 since #2827 item B also retired `RELIC.POCKETWATCH`: its body sites
    // were the turn>1 `ModifyHandDraw` row and the play counting, and its
    // WINDOW body is inert on turn one in IL, with parity witnesses at the end
    // of this file. `RELIC.MEAT_ON_THE_BONE` left in the same change and never
    // counted here: it has no Rust body site.
    // 10 since #2827 item B retired `RELIC.UNSETTLING_LAMP`: its body sites
    // were the in-fight card-debuff doubling, and its WINDOW body (the
    // `BeforeCombatStart` armed-state reset) is now a
    // `PER_FIGHT_RELIC_STATE_SEEDED` row, with parity witnesses at the end of
    // this file.
    // 9 since #2992 retired `RELIC.BLESSED_ANTLER`: its body site WAS its
    // window body (the turn-1 `BeforeHandDraw` Dazed arm of
    // `engine::relics::before_hand_draw`'s walk), so the gate
    // was an over-refusal; parity witnesses are at the end of this file.
    // 5 since #3162 retired `RELIC.JEWELED_MASK`, `RELIC.FUNERARY_MASK`,
    // `RELIC.RADIANT_PEARL` and `RELIC.BIG_MUSHROOM`: each body site WAS its
    // window body (the three turn-1 `BeforeHandDraw` rows in
    // `engine::relics` and Big Mushroom's turn-1 `ModifyHandDraw` row; Big
    // Mushroom's `AfterRoomEntered` is a visual scale in IL). The census
    // opening checkpoint is their witness, with fixture witnesses at the end
    // of this file. `RELIC.TEA_OF_DISCOURTESY` left in the same change and
    // never counted here: it had no Rust body site then, and a spent Tea's
    // `BeforeCombatStart` is inert in IL. Its charged body followed in
    // #3756 (`engine::relics::tea_of_discourtesy_before_combat_start`).
    // Still 5 after #3533 retired `RELIC.DELICATE_FROND`: it had no Rust
    // body site while gated, and its manifest row flipped by hand with the
    // port (`engine::potions::delicate_frond_before_combat_start`).
    // 4 since #2758 retired `RELIC.RING_OF_THE_DRAKE`: its body site WAS its
    // window body (the `turn <= 3` `ModifyHandDraw` row), with fixture
    // witnesses at the end of this file. The four left are Fake Snecko Eye,
    // Snecko Eye, Fur Coat and Philosopher's Stone, each named from a body
    // root for a hook other than the one that keeps it gated (the audit above
    // `OPENING_WINDOW_RELIC_BODIES` says which).
    // 3 since #3620 retired `RELIC.PHILOSOPHERS_STONE`: its body sites were
    // the `ModifyMaxEnergy` row and the mid-fight `AfterCreatureAddedToCombat`
    // body, and its WINDOW body (the room-entry enemy Strength) is now
    // `entry::opening`'s `philosophers_stone_after_room_entered`, with fixture
    // witnesses beside the other turn-one relic tests and the census opening
    // checkpoint on every fight that owns it.
    // 1 since #3618 retired `RELIC.SNECKO_EYE` and `RELIC.FAKE_SNECKO_EYE`:
    // their WINDOW body (`BeforeCombatStart`'s Confused) is the ownership
    // projection `engine::draw::confused_after_card_drawn` rolls from, and
    // Snecko Eye's `ModifyHandDraw` was already a row of the fold. Fixture
    // witnesses are beside the other hand-draw relic tests; the census opening
    // checkpoint covers the one capture that owns either. The one left is Fur
    // Coat, for a save whose marked rooms are unprovable.
    assert_eq!(
        gated_with_a_body.len(),
        1,
        "a five-hook gate entry gained or lost a Rust body site — check whether \
         the body is for its WINDOW hook, and if it is, retire the entry with \
         a parity witness instead of adjusting this number: {gated_with_a_body:?}"
    );
}

/// The half of the derivation that is a claim about **Rust**: a template relic
/// has a compiled subscriber and a non-template one does not.
///
/// The whole gate rests on "this crate reaches a subscriber for those hooks
/// only through `content_tables::TEMPLATE_RELIC_STEPS`". If a gated relic
/// turned out to have a compiled program the gate would be over-refusing, and
/// if a template relic lost its program the hook would fire into nothing with
/// no gate to catch it.
#[test]
fn template_membership_and_compiled_subscribers_agree() {
    let relic_id = |name: &str| {
        crate::content_tables::RELIC_LEDGER
            .iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("{name} has no RelicId"))
            .id
    };
    for row in manifest_rows() {
        let compiled = crate::content_tables::template_relic(relic_id(&row.relic)).is_some();
        assert_eq!(
            compiled, row.template,
            "{}: oracle template={} but compiled subscriber={compiled}",
            row.relic, row.template
        );
    }
    for relic in super::OPENING_WINDOW_RELIC_BODIES
        .into_iter()
        .chain(super::TURN_ONE_RELIC_BODIES)
        .chain(super::TURN_ONE_ORB_RELICS)
    {
        assert!(
            crate::content_tables::template_relic(relic_id(relic)).is_none(),
            "{relic} is gated but HAS a compiled subscriber, so the gate \
             over-refuses"
        );
    }
}

// ---------------------------------------------------------------------------
// Witnesses for the turn-1 gate (#2731)
// ---------------------------------------------------------------------------
//
// Expected values printed by the oracle with the recipe in the comment block
// above `empty_belt_case`, adding `save['players'][0]['relics'].append(
// {'floor_added_to_deck': 1, 'id': <relic>})` per case.

fn with_relic(id: &str) -> Value {
    let mut case = empty_belt_case();
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": id}),
    );
    case
}

/// Every still-gated turn-1 relic refuses by its own name, so a census row
/// points at one relic.
///
/// `RELIC.RED_MASK`, `RELIC.BAG_OF_MARBLES` and `RELIC.LANTERN` were in this
/// loop until 2026-09-22 and are now witnessed by their parity tests further
/// down, as are `RELIC.BELLOWS` and `RELIC.FESTIVE_POPPER` since 2026-09-23
/// (#2827), `RELIC.FENCING_MANUAL` since #3090 and `RELIC.TWISTED_FUNNEL`
/// since #3756, which emptied the table: the loop is vacuous today, and the
/// class and its message are pinned on a constructed refusal instead. The
/// refusal must also say *which half* of the opening the body is in — a reader
/// chasing a census row to the wrong half is what the distinct variant exists
/// to prevent.
#[test]
fn every_turn_one_gated_relic_refuses_by_its_own_name() {
    let constructed = OpeningRefusal::TurnOneRelicBodyNotModeled {
        relic: "RELIC.X".to_string(),
    };
    assert_eq!(constructed.class(), "turn_one_relic_body_not_modeled");
    assert!(
        constructed.to_string().contains("RELIC.X")
            && constructed.to_string().contains("begin_player_turn"),
        "{constructed}"
    );
    for relic in super::TURN_ONE_RELIC_BODIES {
        let refusal = open(&with_relic(relic)).unwrap_err();
        assert_eq!(
            refusal.class(),
            "turn_one_relic_body_not_modeled",
            "{relic} must refuse in the turn-1 class"
        );
        assert!(refusal.to_string().contains(relic), "{refusal}");
        assert!(
            refusal.to_string().contains("begin_player_turn"),
            "the refusal must say which half of the opening the body is in: \
             {refusal}"
        );
    }
}

/// `RELIC.VERY_HOT_COCOA` is **not** touched by the turn-1 gate: it is a
/// template relic with an `AfterSideTurnStart` rule, so the hook reaches a
/// compiled subscriber and there is nothing for that gate to refuse.
///
/// Until #2736 it did not open either: [`super::pre_hook_document`] never wrote
/// the `template_relics` player field, and the boundary requires it whenever
/// the catalog derives a non-empty effective-template inventory (`boundary.rs`,
/// *"effective template inventory is missing"*), so every fight holding any of
/// the eighteen template relics refused there. The field now comes from
/// `boundary::relic_derived_player_scalars` — the oracle's
/// `tuple(r for r in entry["relics_entering"] if r in TEMPLATE_RELICS)`
/// (frozen Python `start_combat`, deleted #2827) — and the save opens **digest-equal to the
/// oracle**: `5cf0008c…`, with `energy: 7` (the Cocoa's +4 over the default 3
/// applied by its compiled `AfterSideTurnStart` rule) and the field carrying
/// exactly the one template relic.
///
/// Together with [`a_brimstone_save_still_opens_with_its_strength_rows`] this is
/// the positive half of the turn-1 gate's scope: a template relic and a
/// hand-authored one both reach a document, and both agree with the oracle.
#[test]
fn a_very_hot_cocoa_save_opens_with_its_template_relics_field_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.VERY_HOT_COCOA")).expect("Very Hot Cocoa opens");
    assert_eq!(
        opening.document.player.get("template_relics"),
        Some(&serde_json::json!(["RELIC.VERY_HOT_COCOA"]))
    );
    assert_eq!(opening.document.player.get("energy"), Some(&Value::from(7)));
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "9324b45dafac572277da34fe30e2ba14169610a582628c3e7f2b7fccbc327c82"
    );
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
}

/// A Regent save under a **fully-unlocked** profile opens with its
/// `spectrum_shift_generation_pool`, digest-equal to the oracle.
///
/// This is the corpus shape #2736 reached: every Regent save holds
/// `RELIC.DIVINE_RIGHT`, a template relic, so no Regent fight opened before
/// `template_relics` was written — and the first two that did diverged from
/// the oracle by exactly this field, which `start_combat` writes for a Regent
/// with a non-empty profile (frozen Python, deleted #2827) and the opening did
/// not. Mutation on the fixture case with its standing two-slot belt (a
/// fully-unlocked profile also unlocks the potion pool, which is what admits
/// that belt, and is incoherent with the empty-belt variant):
/// `character_id = "CHARACTER.REGENT"`, `unlock_state.unlocked_epochs` = the
/// two corpus Regent fights' own 55-epoch profile (the universe less
/// `DEFECT6_EPOCH`/`DEFECT7_EPOCH`), `RELIC.DIVINE_RIGHT` appended. That
/// profile is still *partial* to the catalog — the two missing epochs gate
/// Defect rows — but no Colorless row is gated on them, so the profile-exact
/// pool is the full 50 rows (`ANOINTED, AUTOMATION, BEAT_DOWN, …`), which is
/// what the boundary re-emits, and the document round-trips losslessly.
///
/// The digest was the frozen oracle's `f8152b81…` until #3024, which found
/// that the oracle (and Rust with it) zeroed `stars_gained_this_turn` at the
/// opening's first turn start. Native keeps Divine Right's three pre-turn
/// Stars for turn one (`engine::turn::roll_stars_gained_window` carries the
/// IL), so the document now carries `stars_gained_this_turn: 3` and the pin
/// moved deliberately to the Rust value.
#[test]
fn a_regent_save_under_a_full_profile_writes_its_spectrum_shift_pool_and_matches_the_oracle() {
    let mut case = case();
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.DIVINE_RIGHT"}),
    );
    case["save"]["players"][0]["character_id"] = Value::from("CHARACTER.REGENT");
    case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = Value::Array(
        crate::content_tables::UNLOCK_EPOCH_UNIVERSE_V1101
            .iter()
            .filter(|epoch| !matches!(**epoch, "DEFECT6_EPOCH" | "DEFECT7_EPOCH"))
            .map(|epoch| Value::from(format!("EPOCH.{epoch}")))
            .collect(),
    );
    let opening = open(&case).expect("a Regent save under a full profile opens");
    let pool = opening.document.player["spectrum_shift_generation_pool"]
        .as_array()
        .expect("the pool is written as an array");
    // v0.113.0 (#4181): +1, My Shinies joined `ColorlessCardPool::GenerateAllCards` (`0x104434` IL_0148).
    assert_eq!(pool.len(), 51);
    assert_eq!(
        &pool[..3],
        &[
            Value::from("ANOINTED"),
            Value::from("AUTOMATION"),
            Value::from("BEAT_DOWN")
        ]
    );
    assert_eq!(
        opening.document.player.get("template_relics"),
        Some(&serde_json::json!(["RELIC.DIVINE_RIGHT"]))
    );
    // #3024: Divine Right's pre-turn Stars count for all of turn one, so the
    // opening's first `begin_player_turn` must not roll them.
    assert_eq!(opening.document.player.get("stars"), Some(&Value::from(3)));
    assert_eq!(
        opening.document.player.get("stars_gained_this_turn"),
        Some(&Value::from(3))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "2f09eccfde9351627d13efc87d09ef1fe320d8110d62c38546a0df9d44b488d3"
    );
}

/// A Regent save under a **partial** profile opens with its profile-exact
/// 42-card pool, and the opened document round-trips losslessly (#2739).
///
/// Under `COLORLESS1_EPOCH` + `COLORLESS2_EPOCH` the derivation yields the
/// oracle's 42-card pool (`AUTOMATION, BOLAS, CATASTROPHE, …`). Until #2739
/// `HotBoundary::to_canonical` re-emitted the fully-unlocked 50-row constant
/// for this field whatever profile it was admitted under, and the opening's
/// output IS that re-emission, so this case refused by name
/// (`GenerationPoolPartialUnlock { source: "Spectrum Shift" }`) rather than
/// open to a document the oracle disagrees with. The projection is now the
/// same derivation in both directions and the refusal is retired.
///
/// The frozen oracle's digest for this case is `e38d3ebd…`. Rust's differs
/// from it by exactly the #3024 correction the full-profile sibling above
/// carries (Divine Right's three pre-turn Stars count for turn one, so
/// `stars_gained_this_turn` is 3 where the oracle zeroed and so elided it):
/// dropping that one field reproduces `e38d3ebd…` byte for byte.
#[test]
fn a_regent_save_under_a_partial_profile_opens_with_its_profile_exact_pool() {
    let mut case = with_relic("RELIC.DIVINE_RIGHT");
    case["save"]["players"][0]["character_id"] = Value::from("CHARACTER.REGENT");
    case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] =
        serde_json::json!(["EPOCH.COLORLESS1_EPOCH", "EPOCH.COLORLESS2_EPOCH"]);
    let opening = open(&case).expect("a partial-profile Regent opens since #2739");
    let pool: Vec<&str> = opening.document.player["spectrum_shift_generation_pool"]
        .as_array()
        .expect("the pool is written as an array")
        .iter()
        .map(|id| id.as_str().expect("pool rows are ids"))
        .collect();
    // v0.113.0 (#4181): +1, My Shinies joined `ColorlessCardPool::GenerateAllCards` (`0x104434` IL_0148).
    assert_eq!(pool.len(), 43);
    assert_eq!(&pool[..3], &["AUTOMATION", "BOLAS", "CATASTROPHE"]);
    for dropped in [
        "ANOINTED",
        "BEAT_DOWN",
        "CALAMITY",
        "NOSTALGIA",
        "PROWESS",
        "REND",
        "SCRAWL",
        "SPLASH",
    ] {
        assert!(
            !pool.contains(&dropped),
            "{dropped} is gated on an unrecorded epoch"
        );
    }
    // The pre-hook document carries the same pool: nothing downstream of the
    // opening's input changed it on the way through the hot state.
    let built = pre_hook(&case).expect("the pre-hook document builds");
    assert_eq!(
        built.document.player.get("spectrum_shift_generation_pool"),
        opening
            .document
            .player
            .get("spectrum_shift_generation_pool")
    );
    // from_canonical -> to_canonical is the identity on the opened document.
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
    let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
    assert_eq!(
        crate::boundary::HotBoundary::to_canonical(&state, &catalog),
        opening.document
    );

    assert_eq!(
        opening.document.player.get("stars_gained_this_turn"),
        Some(&Value::from(3))
    );
    // The oracle zeroed the counter, and zero is the default it elides.
    let mut oracle_shape = opening.document.clone();
    oracle_shape.player.remove("stars_gained_this_turn");
    assert_eq!(
        oracle_shape.differential_digest(),
        "10ab7a5126a724d132aaf8d87bac2f8a4a089acc426e5f9f3831a7e7920fb896"
    );
}

/// The same Regent with **no** recorded profile writes no pool at all: the
/// oracle's condition is `character == "CHARACTER.REGENT" and
/// normalized_card_pool_epochs`, and an empty profile is the empty tuple,
/// elided. Oracle digest `45ecbbe7…` (no Divine Right here, so the only
/// difference from the empty-belt control is the character and its pool).
#[test]
fn a_regent_save_without_a_profile_writes_no_spectrum_shift_pool() {
    let mut case = empty_belt_case();
    case["save"]["players"][0]["character_id"] = Value::from("CHARACTER.REGENT");
    case["save"]["players"][0]
        .as_object_mut()
        .unwrap()
        .remove("unlock_state");
    let opening = open(&case).expect("a Regent save without a profile opens");
    assert_eq!(
        opening
            .document
            .player
            .get("spectrum_shift_generation_pool"),
        None
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "a6316129cf0afa4771d7cee4ae11f35ff7472d9bb8b8d48e5e6e30d8975c2d6c"
    );
}

/// The pre-hook document itself carries the field, before any hook fires.
///
/// The digest test above could pass with the field arriving from somewhere
/// downstream (the boundary's own `to_canonical` re-emits it); this pins that
/// the opening's **input** document is boundary-admissible on its own, which
/// is the claim #2736 makes. Ectoplasm is a second template relic with no
/// opening-window body at all, so the only thing that can differ from the
/// control is the field itself and its two-relic order.
#[test]
fn the_pre_hook_document_writes_template_relics_in_inventory_order() {
    let mut case = empty_belt_case();
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.ECTOPLASM"}),
    );
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 2, "id": "RELIC.VERY_HOT_COCOA"}),
    );
    let built = pre_hook(&case).expect("two template relics build a pre-hook");
    assert_eq!(
        built.document.player.get("template_relics"),
        Some(&serde_json::json!([
            "RELIC.ECTOPLASM",
            "RELIC.VERY_HOT_COCOA"
        ]))
    );
    // And the control carries none: the empty tuple is the default and is
    // elided, exactly as the oracle elides it.
    let control = pre_hook(&empty_belt_case()).expect("the control builds");
    assert_eq!(control.document.player.get("template_relics"), None);
}

/// `RELIC.BRIMSTONE` still opens with its Strength rows unchanged.
///
/// Brimstone shares `AfterSideTurnStart` with `RELIC.LANTERN` and is the reason
/// the gate had to be derived rather than swept: it is a non-template relic
/// with a hand-authored engine body (`engine::relics::after_side_turn_start`,
/// `Brimstone/<AfterSideTurnStart>d__8::MoveNext` `0x32098c`), so a gate keyed
/// on "non-template" alone would have refused it. Oracle: `cd63aaa2…`, owner
/// Strength 2 and +1 on each Toadpole.
#[test]
fn a_brimstone_save_still_opens_with_its_strength_rows() {
    let opening = open(&with_relic("RELIC.BRIMSTONE")).expect("Brimstone opens");
    assert_eq!(
        opening.document.player.get("strength"),
        Some(&Value::from(2))
    );
    let monster_strength: Vec<Option<i64>> = opening
        .document
        .monsters
        .iter()
        .map(|monster| monster.get("strength").and_then(Value::as_i64))
        .collect();
    assert_eq!(monster_strength, vec![Some(1), Some(1)]);
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "6dcf98bd396e94b25eb4f92c544047303364941e5bba923c98ef056301efa49b"
    );
}

// ---------------------------------------------------------------------------
// The three room-entry relic bodies (#2693)
// ---------------------------------------------------------------------------
//
// `BAG_OF_PREPARATION`, `MEAL_TICKET` and `PENDULUM` left
// `OPENING_WINDOW_RELIC_BODIES` on 2026-09-22; these are their parity
// witnesses. Every expected digest below was printed by the oracle with the
// recipe in the comment block above `empty_belt_case`, and the fixture's own
// `EMPTY_BELT_DIGEST` was reproduced by the same script in the same run — so
// these are comparisons against Python, not transcriptions of Rust's output.
//
// The measured hand sizes are what makes each one non-vacuous: the control
// deals five, and a relic whose effect were dropped would still produce a
// document (a different one) rather than a refusal, which is the failure mode
// #2731 was filed about.

/// The fixture case with an empty belt plus one relic carrying a saved
/// single-integer counter (the `relic_counters` shape `entry::relics` routes a
/// one-row `"ints"` bag into — the same shape Ember Tea's `CombatsLeft` uses).
fn with_relic_counter(id: &str, counter: &str, value: i64) -> Value {
    let mut case = empty_belt_case();
    relic(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": id,
            "props": {"ints": [{"name": counter, "value": value}]}}),
    );
    case
}

fn hand_size(document: &crate::canonical::CanonicalStateV2) -> usize {
    document.piles["hand"].len()
}

/// `RELIC.BAG_OF_PREPARATION` draws two extra cards on the first player turn.
///
/// The gate entry was not stale: nothing in the crate read the `bag_draws`
/// mirror `boundary.rs` has always written, so before this slice the relic
/// reached the projected inventory and its effect did not — the same shape as
/// Red Mask's missing Weak tokens. `engine::relics::modifier_total` now folds
/// it, and the oracle's document for this save says the hand is seven cards.
#[test]
fn a_bag_of_preparation_save_draws_two_extra_cards_on_turn_one() {
    let opening = open(&with_relic("RELIC.BAG_OF_PREPARATION")).expect("Bag of Preparation opens");
    assert_eq!(
        opening.document.player.get("bag_draws"),
        Some(&Value::from(2)),
        "the mirror is `2 * (owns(BagOfPreparation) + owns(RingOfTheSnake))`"
    );
    assert_eq!(
        hand_size(&opening.document),
        7,
        "five dealt plus the bag's two"
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "0e47285912da3a5ae1e06313f8c89e160ee85c74ba1c4f57a902ef900383d899"
    );
    // Not the control: the two cards really moved out of the draw pile.
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
}

/// `RELIC.RING_OF_THE_SNAKE` draws two extra cards on the first player turn
/// (#2827).
///
/// `RingOfTheSnake::ModifyHandDraw` (v0.111.0 RVA `0x9a749`) is Bag of
/// Preparation's body byte for byte — `TurnNumber; ldc.i4.1; ble.s` at
/// `IL_000c`-`IL_001d`, then `draw + DynamicVars.Cards.BaseValue` at
/// `IL_0021`-`IL_0037`, with `get_CanonicalVars` (`0x9a73c`) `CardsVar(2)` —
/// and it declares no other hook. The digest is the oracle's for the fixture
/// save with `{'floor_added_to_deck': 1, 'id': 'RELIC.RING_OF_THE_SNAKE'}`
/// appended, printed with the recipe above `empty_belt_case`. The hand matches
/// Bag of Preparation's card for card (same save, same shuffle, same +2), and
/// the digest differs from it only by the relic row.
#[test]
fn a_ring_of_the_snake_save_draws_two_extra_cards_on_turn_one() {
    let opening = open(&with_relic("RELIC.RING_OF_THE_SNAKE")).expect("Ring of the Snake opens");
    assert_eq!(
        opening.document.player.get("bag_draws"),
        Some(&Value::from(2))
    );
    assert_eq!(
        hand_size(&opening.document),
        7,
        "five dealt plus the ring's two"
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "041d6dee4ea39f761066c1aa0561a4ad3d056c24abaa0b715457fda842587067"
    );
    let bag = open(&with_relic("RELIC.BAG_OF_PREPARATION")).expect("Bag of Preparation opens");
    assert_eq!(opening.document.piles, bag.document.piles);
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        bag.document.differential_digest()
    );
}

/// Ring of the Snake beside Bag of Preparation, the relic its `ModifyHandDraw`
/// row shares a field with (#2827).
///
/// The digest is the oracle's, from the recipe above `empty_belt_case` with
/// the ring then the bag appended. The shared `bag_draws` field reads 4 and the
/// hand is nine (frozen Python `start_combat`, deleted #2827, sums both). A fold that made
/// either row exclusive (the #2755 guarded-arm shape) draws seven and fails.
///
/// Big Mushroom, the other turn-1 row in that fold, is not paired here: it is
/// still in `OPENING_WINDOW_RELIC_BODIES` for its room-entry body and refuses
/// before the deal.
#[test]
fn ring_of_the_snake_and_bag_of_preparation_sum_to_four_extra_cards() {
    let mut case = with_relic("RELIC.RING_OF_THE_SNAKE");
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.BAG_OF_PREPARATION"}),
    );
    let opening = open(&case).expect("ring and bag open");
    assert_eq!(
        opening.document.player.get("bag_draws"),
        Some(&Value::from(4))
    );
    assert_eq!(hand_size(&opening.document), 9);
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "77fd368c6e89212795ac9940e950258ffd581ad6835b62be74fa79a20bf24e19"
    );
}

/// A Silent starter save with Ring of the Snake, the relic's real home (#2827).
///
/// Mutation, on top of the recipe above `empty_belt_case`:
/// `character_id = 'CHARACTER.SILENT'`, `max_hp = current_hp = 70`, the deck
/// replaced by five `CARD.STRIKE_SILENT`, five `CARD.DEFEND_SILENT`,
/// `CARD.NEUTRALIZE` and `CARD.SURVIVOR`, and the relics replaced by
/// `[RELIC.RING_OF_THE_SNAKE]`. The digest is the oracle's for that save. No
/// starter card is a generation source, so the Silent generation-pool gate is
/// not reached; the corpus Silent fights that do hold one refuse there by name.
#[test]
fn a_silent_starter_save_with_ring_of_the_snake_matches_the_oracle() {
    let mut case = empty_belt_case();
    let player = &mut case["save"]["players"][0];
    player["character_id"] = Value::from("CHARACTER.SILENT");
    player["max_hp"] = Value::from(70);
    player["current_hp"] = Value::from(70);
    let card = |id: &str| serde_json::json!({"floor_added_to_deck": 1, "id": id});
    let mut deck = Vec::new();
    deck.extend(std::iter::repeat_n(card("CARD.STRIKE_SILENT"), 5));
    deck.extend(std::iter::repeat_n(card("CARD.DEFEND_SILENT"), 5));
    deck.push(card("CARD.NEUTRALIZE"));
    deck.push(card("CARD.SURVIVOR"));
    player["deck"] = Value::Array(deck);
    player["relics"] = serde_json::json!([card("RELIC.RING_OF_THE_SNAKE")]);
    let opening = open(&case).expect("the Silent starter opens");
    assert_eq!(hand_size(&opening.document), 7);
    assert_eq!(opening.document.player.get("hp"), Some(&Value::from(70)));
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "e479f2a61a4e4be7c9954eac11732123331ba91001ea8aea948b9cd5c37bc14e"
    );
}

/// `RELIC.LETTER_OPENER` opens with the oracle's document (#2827).
///
/// Its `BeforeCombatStart` (`0x963a0`) zeroes `SkillsPlayedThisTurn`, which a
/// fresh combat already holds, and its turn-1 `AfterSideTurnStart`
/// (`0x963b8`) returns on turn one. The digest is Python's for the fixture save
/// with the relic appended (recipe above `empty_belt_case`), and it is **not**
/// the control's: the ownership mirror `letter_opener` is projected, so a gate
/// that dropped the relic would fail here. Nothing else moves.
#[test]
fn a_letter_opener_save_opens_with_the_oracles_document() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.LETTER_OPENER")).expect("Letter Opener opens");
    assert_eq!(
        opening.document.player.get("letter_opener"),
        Some(&Value::from(true))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "eff2972e60939083d5df3c89781be4317be7ec4b96c299dd7b7c1aa763017748"
    );
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
    assert_eq!(opening.document.piles, control.document.piles);
    assert_eq!(opening.document.rng, control.document.rng);
    assert_eq!(opening.document.monsters, control.document.monsters);
}

/// `RELIC.PAELS_FLESH` opens with the oracle's document (#2827).
///
/// Its three opening hooks (`BeforeCombatStart` `0x98351`,
/// `BeforeSideTurnStart` `0x9835e`, `AfterSideTurnStart` `0x98384`) are
/// display calls on turn one, and its `ModifyMaxEnergy` (`0x9831e`) adds only
/// from turn three. The digest is Python's for the fixture save with the relic
/// appended; the turn-one energy is the control's, so a `ModifyMaxEnergy` row
/// that fired early would fail here.
#[test]
fn a_paels_flesh_save_opens_with_the_oracles_document_and_no_turn_one_energy() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.PAELS_FLESH")).expect("Pael's Flesh opens");
    assert_eq!(
        opening.document.player.get("paels_flesh"),
        Some(&Value::from(true))
    );
    assert_eq!(
        opening.document.player.get("energy"),
        control.document.player.get("energy")
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "ee5c502c365046fca7ca2210d78d985032c87910aa9f4b858996e47507c0bb9a"
    );
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
    assert_eq!(opening.document.piles, control.document.piles);
    assert_eq!(opening.document.rng, control.document.rng);
}

/// Both relics together, Letter Opener appended first (#2827). They share
/// `BeforeCombatStart` and `AfterSideTurnStart`, and every body on either is
/// inert on turn one, so the order cannot matter; the digest is Python's for
/// that save.
#[test]
fn letter_opener_and_paels_flesh_open_together_with_the_oracles_document() {
    let mut case = with_relic("RELIC.LETTER_OPENER");
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.PAELS_FLESH"}),
    );
    let opening = open(&case).expect("Letter Opener and Pael's Flesh open");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "eeefd0d2ce662fa71da05259bfaa32b3ef04b4dfe37f885e1596280147a653de"
    );
}

/// `RELIC.MEAL_TICKET` opens and changes nothing, because its body is
/// combat-inert in IL.
///
/// `MealTicket/<AfterRoomEntered>d__5::MoveNext` (`0x32a63c`) `leave`s at
/// `IL_0041` unless `room isinst MerchantRoom`, so in a combat room the only
/// thing it can do is return. The oracle agrees by running no body for it at
/// all. Both halves are load-bearing here: the digest is **Python's** for this
/// save, and it is **not** the control's — the relic is in `relics_entering`
/// and its immutable mirrors, so a gate that had simply dropped the relic would
/// fail this test too.
#[test]
fn a_meal_ticket_save_opens_because_its_heal_is_merchant_room_only() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.MEAL_TICKET")).expect("Meal Ticket opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "5c6c4dc46893797f0ded5a011c20ab8ae68ed0b6372846d53a34a6e84a42fc22"
    );
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
    // No heal, and nothing else moved either: the relic row is the whole diff.
    assert_eq!(
        opening.document.player.get("hp"),
        control.document.player.get("hp")
    );
    assert_eq!(hand_size(&opening.document), 5);
    assert_eq!(opening.document.piles, control.document.piles);
    assert_eq!(opening.document.rng, control.document.rng);
}

/// `RELIC.PENDULUM`'s counter advances every player turn and grants on the wrap.
///
/// Three saved counters, three different documents. `TurnsSeen = 2` wraps to
/// `0` and draws the sixth card; `0` and `1` advance without granting, and
/// their documents still differ from each other and from the control because
/// the counter itself is projected. That is what distinguishes a modeled
/// advance from an absent one — a gate that ran no body at all would leave the
/// seeded value untouched and produce neither `1`, `2` nor `0`.
#[test]
fn a_pendulum_save_advances_its_counter_and_grants_on_the_wrap() {
    for (seen, after, hand, digest) in [
        (
            0,
            1,
            5,
            "71731733afbdae089bbbd343bc2a78fcb910ebe079119cc7ad1f08288338769b",
        ),
        (
            1,
            2,
            5,
            "d1d7d039457b11ad861e50cfc81d47b58bf6da20d1b440facf92fb509359c89e",
        ),
        (
            2,
            0,
            6,
            "47c87a7187ced1d84aa5e91838d2ca6fea9c16164642f4b524c5d06706fae103",
        ),
    ] {
        let case = with_relic_counter("RELIC.PENDULUM", "TurnsSeen", seen);
        let opening = open(&case).unwrap_or_else(|err| panic!("Pendulum {seen} opens: {err}"));
        assert_eq!(
            opening.document.player.get("pendulum"),
            Some(&Value::from(after)),
            "TurnsSeen {seen} advances to {after}"
        );
        assert_eq!(hand_size(&opening.document), hand, "TurnsSeen {seen}");
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "TurnsSeen {seen}"
        );
        assert_ne!(
            python_view(&opening.document).differential_digest(),
            EMPTY_BELT_DIGEST
        );
    }
}

/// The two draw relics on one save, because the fold they share used to be
/// exclusive.
///
/// Bag of Preparation's `+2` and Pendulum's `+1` are separate statements over
/// one running total in the oracle (`_begin_player_turn_hand_draw`, frozen Python, deleted #2827) and separate listeners in native, so the hand is eight. The
/// same commit made `engine::relics::modifier_total`'s `ModifyHandDraw` arm one
/// non-exclusive fold; before it, Big Mushroom's turn-1 arm silently skipped
/// every row below it, and the two relics here are the ones that would have
/// inherited that trap.
#[test]
fn the_turn_one_draw_relics_stack_on_one_save() {
    // Appended in the oracle recipe's order: `relics_entering` is projected as
    // a list, so a different acquisition order is a different document.
    let mut case = with_relic("RELIC.BAG_OF_PREPARATION");
    let pendulum = serde_json::json!({
        "floor_added_to_deck": 1, "id": "RELIC.PENDULUM",
        "props": {"ints": [{"name": "TurnsSeen", "value": 2}]}});
    relic(&mut case, pendulum.clone());
    let opening = open(&case).expect("both draw relics open");
    assert_eq!(hand_size(&opening.document), 8, "five plus two plus one");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "51f2cace7de20631e0f3ebe781b947b0acce8ef82e76718e782995ef896c1c56"
    );

    // And all three of this slice's relics together, which is the relic subset
    // the #2693 residual roots carry.
    let mut case = with_relic("RELIC.BAG_OF_PREPARATION");
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.MEAL_TICKET"}),
    );
    relic(&mut case, pendulum);
    let opening = open(&case).expect("all three open");
    assert_eq!(hand_size(&opening.document), 8, "Meal Ticket adds nothing");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "f3e2b96f711015140adc9557160eacfebfec35674ec2f8930e9895370ba3ddb6"
    );
}

/// The relic whose per-fight field this crate cannot represent refuses by
/// name, and it really would have opened.
///
/// The second half is what makes this non-vacuous and is the whole reason the
/// gate exists: on the tree that retired the three room-entry bodies of #2755,
/// every member of the original six **opened** and emitted a document Python
/// disagrees with — measured, two of them in the corpus census itself
/// (`f9fa9758fb0ef32c` and `f59f9a50bb55bf0b`, both on
/// `player.throwing_axe_available`) and all six by the per-relic sweep the
/// gate's doc comment records. Five are modeled by #2756 (the four flags below
/// plus Blood Vial's heal) and the sixth, `RELIC.DRAGON_FRUIT`, by #3320
/// (witnessed below), so the table is empty and its loops are vacuous today.
#[test]
fn the_unseeded_per_fight_state_refusal_names_the_relic_and_the_field() {
    for (relic, field) in super::PER_FIGHT_RELIC_STATE_UNSEEDED {
        let refusal = open(&with_relic(relic)).expect_err("it refuses");
        assert_eq!(
            refusal.class(),
            "per_fight_relic_state_not_seeded",
            "{relic} must refuse in its own class"
        );
        let text = refusal.to_string();
        assert!(text.contains(relic), "{text}");
        assert!(text.contains(field), "{text}");
    }
    // No relic is in this table and a body table too, so its census class does
    // not depend on the order the loops run in — and, since #2756, no relic is
    // in both the gated and the seeded table, which would be a document that
    // is written and then refused.
    for (relic, _) in super::PER_FIGHT_RELIC_STATE_UNSEEDED {
        assert!(
            !super::OPENING_WINDOW_RELIC_BODIES.contains(&relic)
                && !super::TURN_ONE_RELIC_BODIES.contains(&relic)
                && !super::TURN_ONE_ORB_RELICS.contains(&relic)
                && !super::PER_FIGHT_RELIC_STATE_SEEDED
                    .iter()
                    .any(|(seeded, _)| *seeded == relic),
            "{relic} is gated twice"
        );
    }
    // #3320 emptied the table; the class and its message survive for the
    // #2779 derivation.
    let refusal = OpeningRefusal::PerFightRelicStateNotSeeded {
        relic: "RELIC.X".to_string(),
        field: "x_field",
    };
    assert_eq!(refusal.class(), "per_fight_relic_state_not_seeded");
    let text = refusal.to_string();
    assert!(
        text.contains("RELIC.X") && text.contains("x_field"),
        "{text}"
    );
}

/// Dragon Fruit opens (#3320): its `dragon_fruit` mirror is written and
/// nothing else in the document moves, because the relic has no instance
/// field and no body on any hook the opening fires.
///
/// Before #3320 this save refused as `per_fight_relic_state_not_seeded`. The
/// comparison against the control is what makes the witness non-vacuous: the
/// document must differ from the control in exactly `relics_entering` and
/// `dragon_fruit`, so a max-HP or HP write at combat start would fail it. The
/// opened root must then load and admit.
#[test]
fn a_dragon_fruit_save_opens_with_only_its_ownership_mirror() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.DRAGON_FRUIT")).expect("Dragon Fruit opens");
    assert_eq!(
        opening.document.player.get("dragon_fruit"),
        Some(&Value::Bool(true))
    );
    assert_eq!(control.document.player.get("dragon_fruit"), None);
    let mut expected = control.document.clone();
    expected
        .player
        .get_mut("relics_entering")
        .and_then(Value::as_array_mut)
        .expect("the control owns its starter relic")
        .push(Value::from("RELIC.DRAGON_FRUIT"));
    expected
        .player
        .insert("dragon_fruit".to_owned(), Value::Bool(true));
    assert_eq!(opening.document, expected);
    let catalog =
        crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).expect("catalog");
    let state =
        crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).expect("state");
    assert!(state.max_hp == control_max_hp(&control), "max HP unchanged");
    crate::engine::admission::admit(&opening.document, &state, &catalog)
        .expect("a Dragon Fruit root admits");
}

fn control_max_hp(control: &Opening) -> i32 {
    control.document.player["max_hp"].as_i64().expect("max_hp") as i32
}

/// The fixture case at `hp`, with `relics` appended and then a Maw Bank whose
/// saved `HasItemBeenBought` is `bought` (`None` omits `props`).
///
/// Mutation: `p['current_hp'] = hp`, each relic
/// `relics.append({'floor_added_to_deck': 1, 'id': id})`, then
/// `relics.append({'floor_added_to_deck': 1, 'id': 'RELIC.MAW_BANK', 'props':
/// {'bools': [{'name': 'HasItemBeenBought', 'value': bought}]}})`.
fn with_maw_bank(hp: i64, relics: &[&str], bought: Option<bool>) -> Value {
    let mut case = at_hp(hp, relics);
    let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.MAW_BANK"});
    if let Some(bought) = bought {
        row["props"] =
            serde_json::json!({"bools": [{"name": "HasItemBeenBought", "value": bought}]});
    }
    relic(&mut case, row);
    case
}

/// `(gold, hp, max_hp)` of an opened document; an elided gold is the default 0.
fn gold_hp_max(document: &crate::canonical::CanonicalStateV2) -> (i64, i64, i64) {
    let field = |name: &str| document.player.get(name).and_then(Value::as_i64);
    (
        field("gold").unwrap_or(0),
        field("hp").expect("hp"),
        field("max_hp").expect("max_hp"),
    )
}

/// Maw Bank's room-entry gold (#3328), one row per branch of
/// `MawBank/<AfterRoomEntered>d__12::MoveNext` (`0x32a534`) and of the
/// `GainGold` it calls:
///
/// * nothing bought: `+12` gold (`IL_0064`), and nothing else moves;
/// * an item bought: the body `leave`s at `IL_0042`, the document is the
///   control's;
/// * Ectoplasm: `ModifyGoldGained` zeroes the gain, so no gold;
/// * Bowler Hat: `floor(12 * 1.25)` = `+15`;
/// * Dragon Fruit: the gain's `AfterGoldGained` adds 1 max HP and heals 1;
/// * Dragon Fruit with Planisphere on a `?` point: the heal commutes, 6 in
///   all.
///
/// Every armed row is compared with the same save opened without the Maw
/// Bank row, so the only difference is what the body wrote. Every opened root
/// must load and admit.
#[test]
fn maw_bank_gains_its_room_entry_gold_only_when_nothing_was_bought() {
    const HP: i64 = 40;
    for (label, relics, bought, delta) in [
        ("nothing bought", &[][..], false, (12, 0, 0)),
        ("item bought", &[][..], true, (0, 0, 0)),
        ("Ectoplasm", &["RELIC.ECTOPLASM"][..], false, (0, 0, 0)),
        ("Bowler Hat", &["RELIC.BOWLER_HAT"][..], false, (15, 0, 0)),
        (
            "Dragon Fruit",
            &["RELIC.DRAGON_FRUIT"][..],
            false,
            (12, 1, 1),
        ),
        (
            "Dragon Fruit, item bought",
            &["RELIC.DRAGON_FRUIT"][..],
            true,
            (0, 0, 0),
        ),
    ] {
        let control = open(&at_hp(HP, relics)).unwrap_or_else(|r| panic!("{label} control: {r}"));
        let opening = open(&with_maw_bank(HP, relics, Some(bought)))
            .unwrap_or_else(|r| panic!("{label}: {r}"));
        let (gold, hp, max_hp) = gold_hp_max(&control.document);
        assert_eq!(
            gold_hp_max(&opening.document),
            (gold + delta.0, hp + delta.1, max_hp + delta.2),
            "{label}"
        );
        // Nothing but relics_entering and the three scalars moves.
        let mut expected = control.document.clone();
        expected
            .player
            .get_mut("relics_entering")
            .and_then(Value::as_array_mut)
            .expect("relics_entering")
            .push(Value::from("RELIC.MAW_BANK"));
        for (field, value) in [
            ("gold", gold + delta.0),
            ("hp", hp + delta.1),
            ("max_hp", max_hp + delta.2),
        ] {
            if value != 0 {
                expected.player.insert(field.to_owned(), Value::from(value));
            }
        }
        assert_eq!(opening.document, expected, "{label}");
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
            .expect("catalog");
        let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .expect("state");
        crate::engine::admission::admit(&opening.document, &state, &catalog)
            .unwrap_or_else(|r| panic!("{label} admits: {r:?}"));
    }
}

/// Planisphere's `?`-point heal and Dragon Fruit's `+1/+1` commute
/// ([`super::maw_bank_after_room_entered`]): at 1 below max the pair ends at
/// the new max whichever runs first, and far below max it heals 6.
#[test]
fn maw_bank_dragon_fruit_heal_commutes_with_planisphere() {
    let relics = ["RELIC.DRAGON_FRUIT", "RELIC.PLANISPHERE"];
    for (hp_below_max, healed) in [(1, 2), (20, 6)] {
        let at_point = |case: &Value| {
            let mut entry = entry_facts(case);
            entry.hp_entering = entry.max_hp_entering - hp_below_max;
            entry.map_point_type = Some("unknown".to_string());
            entry.next_normal_encounter = Some(entry.encounter_id.clone());
            entry
        };
        let control = at_point(&at_hp(40, &relics));
        let armed = at_point(&with_maw_bank(40, &relics, Some(false)));
        let (hp, max_hp) = (armed.hp_entering, armed.max_hp_entering);
        let control = open_facts(&control).expect("the ? control opens");
        assert_eq!(gold_hp_max(&control.document).1, (hp + 5).min(max_hp));
        let opening = open_facts(&armed).expect("the armed ? case opens");
        let (_, opened_hp, opened_max) = gold_hp_max(&opening.document);
        assert_eq!(
            (opened_hp, opened_max),
            (hp + healed, max_hp + 1),
            "{hp_below_max} below max"
        );
    }
}

/// An armed Maw Bank beside Dragon Fruit **and** Red Skull refuses by Maw
/// Bank's name: Red Skull's room-entry threshold and latch would see a heal in
/// an acquisition order this opening does not run. A spent Maw Bank beside the
/// same pair is inert, so it does not take the refusal, and neither does an
/// armed one beside either relic alone.
#[test]
fn an_armed_maw_bank_beside_dragon_fruit_and_red_skull_refuses_by_name() {
    let both = ["RELIC.DRAGON_FRUIT", "RELIC.RED_SKULL"];
    assert_eq!(
        open(&with_maw_bank(40, &both, Some(false))).expect_err("the armed triple refuses"),
        OpeningRefusal::RoomEntryRelicNotModeled {
            relic: "RELIC.MAW_BANK".to_string()
        }
    );
    for (label, relics, bought) in [
        ("spent", &both[..], true),
        ("Dragon Fruit alone", &both[..1], false),
        ("Red Skull alone", &both[1..], false),
    ] {
        assert!(
            !matches!(
                open(&with_maw_bank(40, relics, Some(bought))),
                Err(OpeningRefusal::RoomEntryRelicNotModeled { .. })
            ),
            "{label} is not this refusal"
        );
    }
}

/// A Maw Bank the save does not vouch for refuses rather than guessing which
/// branch the body takes: no `props`, and the flag outside `bools`.
#[test]
fn an_unproven_maw_bank_flag_refuses_as_an_inexact_counter() {
    let mut in_ints = at_hp(40, &[]);
    relic(
        &mut in_ints,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.MAW_BANK",
                           "props": {"ints": [{"name": "HasItemBeenBought", "value": 0}]}}),
    );
    for (label, case) in [("absent", with_maw_bank(40, &[], None)), ("ints", in_ints)] {
        assert_eq!(
            open(&case).expect_err(label),
            OpeningRefusal::RelicCounterNotExact {
                relic: "RELIC.MAW_BANK",
                value: "absent".to_string()
            },
            "{label}"
        );
    }
}

// ---------------------------------------------------------------------------
// The five per-fight relic states the opening now seeds (#2756)
// ---------------------------------------------------------------------------
//
// Every expected digest below was printed by the oracle with the recipe in the
// comment block above `empty_belt_case`, and the fixture's own
// `EMPTY_BELT_DIGEST` was reproduced by the same script in the same run — so
// these are comparisons against Python, not transcriptions of Rust's output.
//
// The field assertion beside each digest is what makes it non-vacuous: before
// this slice each relic already reached `relics_entering` and its immutable
// mirrors, so an `assert_ne!(…, EMPTY_BELT_DIGEST)` alone would have passed on
// a document whose per-fight flag was still `false`. That document is exactly
// what #2755 measured diverging.

/// The fixture case with an empty belt and the player's entering HP moved, so
/// Blood Vial's clamp is observable.
fn at_hp(hp: i64, relics: &[&str]) -> Value {
    let mut case = empty_belt_case();
    case["save"]["players"][0]["current_hp"] = Value::from(hp);
    for id in relics {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    case
}

fn flag(document: &crate::canonical::CanonicalStateV2, field: &str) -> Option<Value> {
    document.player.get(field).cloned()
}

/// Each of the four seeded flags opens digest-equal to Python with its own
/// field set, and the flag is what distinguishes it from the control.
#[test]
fn the_four_seeded_per_fight_flags_match_the_oracle_one_relic_at_a_time() {
    for (relic, field, digest) in [
        (
            "RELIC.THROWING_AXE",
            "throwing_axe_available",
            "c310598474e9eb4e8541f0a7d64aa0a71000e6effb8a5cf6d8cfa43e78c0e88e",
        ),
        (
            "RELIC.PERMAFROST",
            "permafrost",
            "a7efe2987f937f30e574b7bf7ce5d8da7be0293c61ee09c432b0fa67b9d5dc63",
        ),
        (
            "RELIC.UNCEASING_TOP",
            "unceasing_top",
            "cfdc8bad971444b53ab6bf6738ebaf5fbdf663482279892cc6ebe9cda930404f",
        ),
        (
            "RELIC.CENTENNIAL_PUZZLE",
            "puzzle",
            "8e41094d2f013843962eb95883c50fa5402915c27d25a0be3321142e9ead2931",
        ),
    ] {
        let opening = open(&with_relic(relic)).unwrap_or_else(|e| panic!("{relic} opens: {e:?}"));
        assert_eq!(
            flag(&opening.document, field),
            Some(Value::Bool(true)),
            "{relic} must seed {field}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{relic} must match the oracle"
        );
    }
    // The control writes none of them, so the flags are the relic's and not a
    // default this builder emits unconditionally.
    let control = open(&empty_belt_case()).expect("the control opens");
    for (_, field) in super::PER_FIGHT_RELIC_STATE_SEEDED {
        assert_eq!(
            flag(&control.document, field),
            None,
            "{field} is not a default"
        );
    }
}

/// All the seeded flags on one save, which is the combination the corpus
/// reaches (the four #2756 seeded), plus Unsettling Lamp's since #2827 item B.
///
/// Stacked rather than only measured singly because each flag has its own
/// `PlayerSlot` and a write that clobbered a neighbour would pass every
/// single-relic case above. Both digests were printed by the oracle with
/// `at_hp`'s mutation.
#[test]
fn the_four_seeded_per_fight_flags_stack_on_one_save() {
    let four = [
        "RELIC.THROWING_AXE",
        "RELIC.PERMAFROST",
        "RELIC.UNCEASING_TOP",
        "RELIC.CENTENNIAL_PUZZLE",
    ];
    let opening = open(&at_hp(68, &four)).expect("all four open together");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "8f650138b80dda39c86b8a0bfcd155e8136f4259be5f02b33599185af56db785"
    );
    let mut five = four.to_vec();
    five.push("RELIC.UNSETTLING_LAMP");
    let opening = open(&at_hp(68, &five)).expect("all five open together");
    for (_, field) in super::PER_FIGHT_RELIC_STATE_SEEDED {
        assert_eq!(flag(&opening.document, field), Some(Value::Bool(true)));
    }
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "5c7d266a27e6045d8d0b6de490fab0e649ba4f8f7aea8f4e3922df4e41ece803"
    );
}

/// `RELIC.BLOOD_VIAL` heals 2 at the player's first `AfterPlayerTurnStartLate`.
///
/// Its `blood_vial` flag was always projected (it is a catalog mirror, not hot
/// state); what the opening was missing is the `hp` the heal writes, which is
/// why the assertion is on HP and not on the flag. The oracle's document for
/// this save has the entering 68 at **70**.
#[test]
fn a_blood_vial_save_heals_two_at_the_first_player_turn_start_late() {
    let opening = open(&with_relic("RELIC.BLOOD_VIAL")).expect("Blood Vial opens");
    assert_eq!(
        flag(&opening.document, "blood_vial"),
        Some(Value::Bool(true))
    );
    assert_eq!(flag(&opening.document, "hp"), Some(Value::from(70)));
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "f442f3460a855f865c7071b8bbafad7daed4580ddd9ca8ca8d16d1269655a7d4"
    );
}

/// The heal clamps at `max_hp` rather than overshooting it.
///
/// Both directions, because a body that simply added 2 would pass the case
/// above: entering at 79 of 80 heals **one** point, and entering at 80 heals
/// none — so the two documents are digest-**identical** to each other and both
/// differ from a no-relic control at the same entering HP.
#[test]
fn the_blood_vial_heal_clamps_at_max_hp() {
    const CAPPED: &str = "560c1f0924a9dc6db4d1a6c5ccaea50df16a6432593c297798c09221201e35b8";
    let at_79 = open(&at_hp(79, &["RELIC.BLOOD_VIAL"])).expect("79 of 80 opens");
    assert_eq!(flag(&at_79.document, "hp"), Some(Value::from(80)));
    assert_eq!(python_view(&at_79.document).differential_digest(), CAPPED);

    let at_80 = open(&at_hp(80, &["RELIC.BLOOD_VIAL"])).expect("80 of 80 opens");
    assert_eq!(flag(&at_80.document, "hp"), Some(Value::from(80)));
    assert_eq!(python_view(&at_80.document).differential_digest(), CAPPED);

    // The controls at the same entering HP, so "clamped" is not "the relic did
    // nothing": at 79 the relic moves the document, at 80 only its own mirror
    // separates the two.
    let control_79 = open(&at_hp(79, &[])).expect("the 79 control opens");
    assert_eq!(flag(&control_79.document, "hp"), Some(Value::from(79)));
    assert_eq!(
        python_view(&control_79.document).differential_digest(),
        "3d31f26522127b87e1a9b1eae82851578aeb06136837c521fa30110ec4c74ac8"
    );
    let control_80 = open(&at_hp(80, &[])).expect("the 80 control opens");
    assert_eq!(
        python_view(&control_80.document).differential_digest(),
        "b376c835ee2c12d47f929a660d0058e5cc8471c0c60544298da0f2cec3f5bb13"
    );
    assert_ne!(
        python_view(&control_80.document).differential_digest(),
        CAPPED
    );
}

/// The engine's bag fold and the boundary's `bag_draws` mirror are one fact.
///
/// `modifier_total` computes the pair's contribution from ownership and
/// `boundary.rs` projects the same sum as a player field; if they ever
/// disagreed the document would contradict the draw it produced. Read off the
/// same catalog rather than asserted twice.
#[test]
fn the_bag_relic_fold_agrees_with_the_projected_mirror() {
    let opening = open(&with_relic("RELIC.BAG_OF_PREPARATION")).expect("Bag of Preparation opens");
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
        .expect("the opened document builds a catalog");
    assert_eq!(
        crate::boundary::relic_derived_player_scalars(&catalog).get("bag_draws"),
        Some(&Value::from(2))
    );
    let mut state = crate::hot::HotState::at_defaults();
    state.turn = 1;
    assert_eq!(
        crate::engine::modifier_total(&catalog, crate::hooks::HookEvent::ModifyHandDraw, &state),
        Ok(2),
        "the fold must contribute exactly the mirror"
    );
    state.turn = 2;
    assert_eq!(
        crate::engine::modifier_total(&catalog, crate::hooks::HookEvent::ModifyHandDraw, &state),
        Ok(0),
        "and nothing past the first player turn (`ble` at IL_001d)"
    );
}

// ---------------------------------------------------------------------------
// The two turn-1 bodies this slice modeled (#2693)
// ---------------------------------------------------------------------------
//
// `RED_MASK`, `BAG_OF_MARBLES` and `LANTERN` left `TURN_ONE_RELIC_BODIES` on
// 2026-09-22. Every expected digest below was printed by the oracle with the
// recipe in the comment block above `empty_belt_case`, in the same run that
// reproduced `EMPTY_BELT_DIGEST` — so these compare against Python, not
// against Rust's own output.
//
// What makes each non-vacuous is that the pre-gate Rust document (#2735's
// mutation table) was **not** the control's: the relic always reached
// `relics_entering` and its immutable mirrors, and only the effect was
// missing. So `assert_ne!(…, EMPTY_BELT_DIGEST)` alone would have passed
// before this slice; the positive assertion on the effect is the witness.

fn monster_field(document: &crate::canonical::CanonicalStateV2, field: &str) -> Vec<Value> {
    document
        .monsters
        .iter()
        .map(|monster| monster.get(field).cloned().unwrap_or(Value::Null))
        .collect()
}

/// `RELIC.RED_MASK` applies Weak 1 to every hittable enemy on turn 1.
///
/// `RedMask/<BeforeSideTurnStart>d__6::MoveNext` `0x32f4b8`, cited at the body
/// in `engine::relics::TURN_ONE_ALL_ENEMY_DEBUFFS`. Both halves matter: the
/// scalar **and** the `misery_debuff_order` token, because the acquisition
/// position is what #2693's residual turns on — a Weak that landed without
/// recording its token would leave a later Strength row at the wrong index.
#[test]
fn a_red_mask_save_applies_weak_to_every_enemy_and_records_its_token() {
    let opening = open(&with_relic("RELIC.RED_MASK")).expect("Red Mask opens");
    assert_eq!(
        monster_field(&opening.document, "weak"),
        vec![Value::from(1), Value::from(1)]
    );
    assert_eq!(
        monster_field(&opening.document, "misery_debuff_order"),
        vec![serde_json::json!(["weak"]), serde_json::json!(["weak"])]
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "79b023d7aa0a4cdc7e30fb5872a47134cb063e22c5dd3e568a38fc08c67a0623"
    );
}

/// `RELIC.BAG_OF_MARBLES` applies Vulnerable 1, from the same loop.
///
/// It rides this slice because its body is the same shape **offset for
/// offset** (`0x31ee48`, same guard at `IL_0043`-`IL_004e`, same
/// `Owner.Creature` applier, same `Decimal::One`), which is the only reason
/// one table-driven loop is exact for both. Witnessed separately because
/// "same shape" is a claim, and a shared loop that silently applied the wrong
/// power or amount would pass Red Mask's test alone.
#[test]
fn a_bag_of_marbles_save_applies_vulnerable_to_every_enemy() {
    let opening = open(&with_relic("RELIC.BAG_OF_MARBLES")).expect("Bag of Marbles opens");
    assert_eq!(
        monster_field(&opening.document, "vuln"),
        vec![Value::from(1), Value::from(1)]
    );
    assert_eq!(
        monster_field(&opening.document, "misery_debuff_order"),
        vec![serde_json::json!(["vuln"]), serde_json::json!(["vuln"])]
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "dd9276f16ffc47f9745778b28009de51544b534e9de7bcb2f2900ca46322285d"
    );
}

/// Both together, in the oracle's order: `weak` then `vuln`.
///
/// This is the ledger-position assertion, and it is the one the fixed order in
/// `TURN_ONE_ALL_ENEMY_DEBUFFS` owes a witness. On a roster with no Artifact
/// the two applications commute in every observable except the token order,
/// and the token order is exactly what `Misery` reads.
#[test]
fn the_two_all_enemy_debuff_relics_record_their_tokens_in_the_oracles_order() {
    let mut case = empty_belt_case();
    for id in ["RELIC.RED_MASK", "RELIC.BAG_OF_MARBLES"] {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    let opening = open(&case).expect("both debuff relics open");
    assert_eq!(
        monster_field(&opening.document, "misery_debuff_order"),
        vec![
            serde_json::json!(["weak", "vuln"]),
            serde_json::json!(["weak", "vuln"])
        ]
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "c31fd2ac62136a13b5ff899360ec9d22b6e28f8d529f785e2ed49651bbe46421"
    );
}

/// The fixture case holding `ids` in that inventory order.
fn with_relics_in_order(ids: &[&str]) -> Value {
    let mut case = empty_belt_case();
    for id in ids {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    case
}

/// `RELIC.TWISTED_FUNNEL` applies Poison 4 to every hittable enemy on turn 1
/// (#3756).
///
/// `TwistedFunnel/<BeforeSideTurnStart>d__6::MoveNext` `0x3336e8`, cited on
/// `engine::relics::TURN_ONE_ALL_ENEMY_DEBUFFS`. The frozen oracle is deleted,
/// so this is a direct assertion against the same save without the relic:
/// each enemy gains the Poison, its acquisition token and a fresh instance
/// identity (allocated in roster order from the combat's allocator, which
/// ends one past the last), and nothing else in the document moves. The opened
/// root loads and admits.
#[test]
fn a_twisted_funnel_save_poisons_every_enemy_and_allocates_each_identity() {
    let control = opens_and_admits(&empty_belt_case(), "the control");
    let opening = opens_and_admits(&with_relic("RELIC.TWISTED_FUNNEL"), "Twisted Funnel");
    assert_eq!(
        monster_field(&opening.document, "poison"),
        vec![Value::from(4), Value::from(4)]
    );
    assert_eq!(
        monster_field(&opening.document, "misery_debuff_order"),
        vec![serde_json::json!(["poison"]), serde_json::json!(["poison"])]
    );
    assert_eq!(
        monster_field(&opening.document, "poison_uid"),
        vec![Value::from(0), Value::from(1)]
    );
    assert_eq!(
        opening.document.player.get("next_poison_uid"),
        Some(&Value::from(2))
    );
    assert_eq!(
        monster_field(&control.document, "poison"),
        vec![Value::Null; 2]
    );

    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        let player = value["player"].as_object_mut().unwrap();
        player.remove("twisted_funnel");
        player.remove("relics_entering");
        player.remove("next_poison_uid");
        for monster in value["monsters"].as_array_mut().unwrap() {
            let monster = monster.as_object_mut().unwrap();
            monster.remove("poison");
            monster.remove("poison_uid");
            monster.remove("misery_debuff_order");
        }
        value
    };
    assert_eq!(strip(&opening.document), strip(&control.document));
}

/// Snecko Skull adds its one to the Funnel's Poison, because the body passes
/// the owner's Creature as applier (`0x3336e8` `IL_0185`-`IL_018b`) and
/// `SneckoSkull::ModifyPowerAmountGivenAdditive` (`0x9bb8d`) answers for a
/// `PoisonPower` whose applier is its owner.
#[test]
fn a_twisted_funnel_beside_snecko_skull_applies_five_poison() {
    let opening = opens_and_admits(
        &with_relics_in_order(&["RELIC.TWISTED_FUNNEL", "RELIC.SNECKO_SKULL"]),
        "Twisted Funnel + Snecko Skull",
    );
    assert_eq!(
        monster_field(&opening.document, "poison"),
        vec![Value::from(5), Value::from(5)]
    );
}

/// The three all-enemy debuff relics follow a vouched inventory once the
/// Funnel is among them, and refuse without one (#3756).
///
/// Native awaits the bodies in `Player.Relics` order, and the order an enemy
/// acquires its debuffs in is the Misery token order. Every permutation of
/// the trio opens with its own recorded order; the same saves with the
/// inventory not vouched refuse by the Funnel's name and its peers'. The
/// Funnel alone needs no order, and Red Mask beside Bag of Marbles without it
/// keeps #2693's table order even when the inventory records the reverse.
#[test]
fn twisted_funnel_follows_the_recorded_order_of_the_all_enemy_debuffs() {
    const MASK: &str = "RELIC.RED_MASK";
    const BAG: &str = "RELIC.BAG_OF_MARBLES";
    const FUNNEL: &str = "RELIC.TWISTED_FUNNEL";
    let token = |relic: &str| match relic {
        MASK => "weak",
        BAG => "vuln",
        _ => "poison",
    };
    let open_as = |ids: &[&str], vouched: bool| {
        let mut facts = entry_facts(&with_relics_in_order(ids));
        facts.relic_entry.dispatch_ordered = vouched;
        open_facts(&facts)
    };
    for order in [
        [MASK, BAG, FUNNEL],
        [MASK, FUNNEL, BAG],
        [BAG, MASK, FUNNEL],
        [BAG, FUNNEL, MASK],
        [FUNNEL, MASK, BAG],
        [FUNNEL, BAG, MASK],
    ] {
        let opening = open_as(&order, true).unwrap_or_else(|err| panic!("{order:?}: {err}"));
        let tokens: Vec<&str> = order.iter().map(|relic| token(relic)).collect();
        assert_eq!(
            monster_field(&opening.document, "misery_debuff_order"),
            vec![serde_json::json!(tokens), serde_json::json!(tokens)],
            "{order:?}"
        );
        for (field, amount) in [("weak", 1), ("vuln", 1), ("poison", 4)] {
            assert_eq!(
                monster_field(&opening.document, field),
                vec![Value::from(amount); 2],
                "{order:?} {field}"
            );
        }

        let refusal = open_as(&order, false).unwrap_err();
        assert_eq!(refusal.class(), "relic_combination_refused", "{order:?}");
        for relic in order {
            assert!(refusal.to_string().contains(relic), "{refusal}");
        }
    }
    // One peer is enough to need the order, in either position.
    for (order, tokens) in [
        ([FUNNEL, MASK], ["poison", "weak"]),
        ([BAG, FUNNEL], ["vuln", "poison"]),
    ] {
        let opening = open_as(&order, true).unwrap_or_else(|err| panic!("{order:?}: {err}"));
        assert_eq!(
            monster_field(&opening.document, "misery_debuff_order"),
            vec![serde_json::json!(tokens), serde_json::json!(tokens)],
            "{order:?}"
        );
        let peer = order.into_iter().find(|relic| *relic != FUNNEL).unwrap();
        match open_as(&order, false).unwrap_err() {
            OpeningRefusal::RelicCombinationRefused { relics, reason } => {
                assert_eq!(relics, [FUNNEL.to_string(), peer.to_string()], "{order:?}");
                assert!(reason.contains("BeforeSideTurnStart"), "{reason}");
            }
            other => panic!("{order:?}: wrong refusal {other}"),
        }
    }
    // The Funnel alone opens without a vouched inventory.
    let alone = open_as(&[FUNNEL], false).expect("the Funnel alone needs no order");
    assert_eq!(
        monster_field(&alone.document, "misery_debuff_order"),
        vec![serde_json::json!(["poison"]); 2]
    );
    // #3765: without the Funnel the pair follows a vouched inventory too,
    // in either order, and refuses by name without one.
    for (order, tokens) in [
        ([BAG, MASK], ["vuln", "weak"]),
        ([MASK, BAG], ["weak", "vuln"]),
    ] {
        let pair = open_as(&order, true).expect("the vouched pair opens");
        assert_eq!(
            monster_field(&pair.document, "misery_debuff_order"),
            vec![serde_json::json!(tokens); 2],
            "{order:?}"
        );
        match open_as(&order, false).unwrap_err() {
            OpeningRefusal::RelicCombinationRefused { relics, reason } => {
                assert_eq!(relics, [BAG.to_string(), MASK.to_string()], "{order:?}");
                assert!(reason.contains("BeforeSideTurnStart"), "{reason}");
            }
            other => panic!("{order:?}: wrong refusal {other}"),
        }
    }
    // Either of the pair alone opens without a vouched inventory.
    for (relic, token) in [(MASK, "weak"), (BAG, "vuln")] {
        let alone = open_as(&[relic], false).expect("one debuff relic needs no order");
        assert_eq!(
            monster_field(&alone.document, "misery_debuff_order"),
            vec![serde_json::json!([token]); 2],
            "{relic}"
        );
    }
}

/// `RELIC.INFUSED_CORE` channels three Lightning on the first turn-start walk
/// (#3756).
///
/// `InfusedCore/<AfterSideTurnStart>d__8::MoveNext` (`0x326d00`); the body is
/// `engine::relics::infused_core_after_side_turn_start`. The frozen oracle is
/// deleted, so this compares the opened document, whole, with the same Defect
/// save without the relic: the three orbs and the ownership mirrors are the
/// only fields that move, with no evoke, no damage and no RNG draw. The root
/// loads and admits. Metronome counts the three channels, which shows they
/// run through the shared command.
#[test]
fn an_infused_core_save_opens_with_three_lightning_in_a_defects_queue() {
    let defect = |ids: &[&str]| {
        let mut case = with_relics_in_order(ids);
        case["save"]["players"][0]["character_id"] = Value::from("CHARACTER.DEFECT");
        case
    };
    let control = opens_and_admits(&defect(&[]), "the Defect control");
    let opening = opens_and_admits(&defect(&["RELIC.INFUSED_CORE"]), "Infused Core");
    assert_eq!(
        opening.document.player.get("orbs"),
        Some(&serde_json::json!([
            ["LIGHTNING", null],
            ["LIGHTNING", null],
            ["LIGHTNING", null]
        ]))
    );
    assert_eq!(
        opening.document.player.get("orb_slots"),
        Some(&Value::from(3))
    );
    assert_eq!(control.document.player.get("orbs"), None);
    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        let player = value["player"].as_object_mut().unwrap();
        player.remove("orbs");
        player.remove("infused_core");
        player.remove("relics_entering");
        value
    };
    assert_eq!(strip(&opening.document), strip(&control.document));

    let with_metronome = open(&defect(&["RELIC.INFUSED_CORE", "RELIC.METRONOME"]))
        .expect("Infused Core with Metronome opens");
    assert_eq!(
        with_metronome.document.player.get("metronome"),
        Some(&Value::from(3))
    );
}

/// Where the three channels do not fit, they evoke.
///
/// * Defect behind Cracked Core's Lightning (the earlier hook): the third
///   channel evokes the front orb, 8 + Infused Core's 1 at one enemy, and the
///   queue ends at three Lightning.
/// * Ironclad (no base slots): the first channel bootstraps one slot and the
///   next two each evoke, so 18 damage lands in total and one Lightning is
///   left in a one-slot queue.
///
/// Both are the shared channel command's own behaviour, alone on the hook, so
/// they open; the peers that could observe the evoke refuse in
/// `infused_core_refuses_beside_the_peers_that_observe_its_channels`.
#[test]
fn infused_core_evokes_when_its_three_channels_do_not_fit() {
    let damage =
        |opening: &Opening| -> i64 { monster_damage_taken(&opening.document).iter().sum() };
    let lightning =
        |count: usize| Value::Array(vec![serde_json::json!(["LIGHTNING", null]); count]);

    let mut defect = with_relics_in_order(&["RELIC.CRACKED_CORE", "RELIC.INFUSED_CORE"]);
    defect["save"]["players"][0]["character_id"] = Value::from("CHARACTER.DEFECT");
    let opening = opens_and_admits(&defect, "Defect, Cracked Core + Infused Core");
    assert_eq!(opening.document.player.get("orbs"), Some(&lightning(3)));
    assert_eq!(
        opening.document.player.get("orb_slots"),
        Some(&Value::from(3))
    );
    assert_eq!(damage(&opening), 9);

    let opening = opens_and_admits(
        &with_relics_in_order(&["RELIC.INFUSED_CORE"]),
        "Ironclad, Infused Core",
    );
    assert_eq!(opening.document.player.get("orbs"), Some(&lightning(1)));
    assert_eq!(
        opening.document.player.get("orb_slots"),
        Some(&Value::from(1))
    );
    assert_eq!(damage(&opening), 18);
}

/// Every arm of `infused_core_turn_start_order_is_recorded`, and the same
/// refusals through `open` (#3756).
///
/// Runic Capacitor, Bread and Brimstone refuse beside Infused Core exactly
/// when the three channels do not fit: at zero base slots, or with Cracked
/// Core. With a Defect's base slots and no Cracked Core they open. Symbiotic
/// Virus and Fencing Manual refuse at any capacity, in their own gates.
#[test]
fn infused_core_refuses_beside_the_peers_that_observe_its_channels() {
    const IC: &str = "RELIC.INFUSED_CORE";
    const CC: &str = "RELIC.CRACKED_CORE";
    let vouched = |owned: &[&str], base: i64| {
        let relics: std::collections::BTreeSet<&str> = owned.iter().copied().collect();
        super::infused_core_turn_start_order_is_recorded(&relics, base, true)
    };
    // #3635: a vouched inventory records the order the walk runs.
    for peer in ["RELIC.BREAD", "RELIC.BRIMSTONE", "RELIC.RUNIC_CAPACITOR"] {
        for base in [0, 3] {
            assert_eq!(vouched(&[IC, CC, peer], base), Ok(()), "{peer} vouched");
            assert_eq!(vouched(&[IC, peer], base), Ok(()), "{peer} vouched");
        }
    }
    let check = |owned: &[&str], base: i64| {
        let relics: std::collections::BTreeSet<&str> = owned.iter().copied().collect();
        super::infused_core_turn_start_order_is_recorded(&relics, base, false)
            .err()
            .map(|refusal| match refusal {
                OpeningRefusal::RelicCombinationRefused { relics, .. } => relics,
                other => panic!("wrong refusal {other:?}"),
            })
    };
    for peer in ["RELIC.BREAD", "RELIC.BRIMSTONE", "RELIC.RUNIC_CAPACITOR"] {
        assert_eq!(check(&[IC, peer], 3), None, "{peer} fits at base three");
        assert_eq!(
            check(&[IC, peer], 0),
            Some(vec![IC.to_string(), peer.to_string()]),
            "{peer} at zero base slots"
        );
        assert_eq!(
            check(&[IC, CC, peer], 3),
            Some(vec![IC.to_string(), CC.to_string(), peer.to_string()]),
            "{peer} behind Cracked Core"
        );
        assert_eq!(check(&[CC, peer], 0), None, "{peer} without Infused Core");
    }
    assert_eq!(check(&[IC], 0), None);
    assert_eq!(check(&[IC, CC], 3), None);
    assert_eq!(check(&[IC, CC], 0), None);
    assert_eq!(check(&[IC, "RELIC.LANTERN"], 0), None);

    // Through `open`, on an unvouched inventory. The fixture save is an
    // Ironclad's (zero base slots).
    let refusal = open_unvouched(&with_relics_in_order(&[IC, "RELIC.BRIMSTONE"])).unwrap_err();
    assert_eq!(refusal.class(), "relic_combination_refused");
    assert!(
        refusal.to_string().contains(IC) && refusal.to_string().contains("RELIC.BRIMSTONE"),
        "{refusal}"
    );
    let defect = |ids: &[&str]| {
        let mut case = with_relics_in_order(ids);
        case["save"]["players"][0]["character_id"] = Value::from("CHARACTER.DEFECT");
        case
    };
    let refusal = open_unvouched(&defect(&[CC, IC, "RELIC.RUNIC_CAPACITOR"])).unwrap_err();
    assert_eq!(refusal.class(), "relic_combination_refused");
    assert!(
        refusal.to_string().contains("RELIC.RUNIC_CAPACITOR"),
        "{refusal}"
    );
    // A Defect without Cracked Core: the Capacitor's slots and the three
    // channels commute, so it opens with three Lightning in six slots.
    let opening = opens_and_admits(
        &defect(&[IC, "RELIC.RUNIC_CAPACITOR"]),
        "Defect, Infused Core + Runic Capacitor",
    );
    assert_eq!(
        opening.document.player.get("orb_slots"),
        Some(&Value::from(6))
    );
    assert_eq!(
        opening.document.player["orbs"].as_array().map(Vec::len),
        Some(3)
    );
    // Symbiotic Virus and Fencing Manual refuse beside it in their own gates,
    // at a Defect's capacity too.
    assert_eq!(
        open_unvouched(&defect(&[IC, "RELIC.SYMBIOTIC_VIRUS"])).unwrap_err(),
        OpeningRefusal::SymbioticVirusTurnStartOrder {
            peers: vec![IC.to_string()]
        }
    );
    let refusal = open_unvouched(&defect(&[IC, "RELIC.FENCING_MANUAL"])).unwrap_err();
    assert_eq!(refusal.class(), "relic_combination_refused");
    assert!(
        refusal.to_string().contains("RELIC.FENCING_MANUAL"),
        "{refusal}"
    );
}

/// The fixture case holding Power Cell (when `owned`) and `cards` on top of
/// the starter deck.
fn power_cell_case(owned: bool, cards: &[&str], relics: &[&str]) -> Value {
    let mut ids: Vec<&str> = relics.to_vec();
    if owned {
        ids.push("RELIC.POWER_CELL");
    }
    let mut case = with_relics_in_order(&ids);
    for card in cards {
        deck_row(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": format!("CARD.{card}")}),
        );
    }
    case
}

fn hand_ids(document: &crate::canonical::CanonicalStateV2) -> Vec<String> {
    document.piles["hand"]
        .iter()
        .map(|card| card.id.clone())
        .collect()
}

/// A Power Cell root opens with its free cards at the Hand's head (#3767).
///
/// `PowerCell/<BeforeSideTurnStart>d__4::MoveNext` (`0x32e780`) lifts up to
/// two zero-cost Draw cards into the Hand before the hand draw. Until #3767
/// every such root refused as `card_identity_allocation_diverged`, because
/// the allocation check read `hand ++ draw` as one prefix deal. The lifted
/// cards keep their deck uids, the five dealt after them are the control's
/// deal with those cards skipped, and the root loads and admits.
#[test]
fn a_power_cell_root_opens_with_its_free_cards_ahead_of_the_deal() {
    let free = ["ANGER", "BLOODLETTING"];
    let control = opens_and_admits(&power_cell_case(false, &free, &[]), "the control");
    let opening = opens_and_admits(&power_cell_case(true, &free, &[]), "Power Cell");
    assert_eq!(hand_size(&control.document), 5);
    assert_eq!(hand_size(&opening.document), 7);
    let mut head = hand_ids(&opening.document)[..2].to_vec();
    head.sort();
    assert_eq!(head, free, "both free cards lead the Hand");

    // Same cards, same uids: only where they sit differs.
    let all = |opening: &Opening| {
        let mut cards = pile_ids_and_uids(&opening.document, "hand");
        cards.extend(pile_ids_and_uids(&opening.document, "draw"));
        cards.sort();
        cards
    };
    assert_eq!(all(&opening), all(&control));
    // What follows the lifted cards is the control's order with them removed.
    let lifted: Vec<_> = pile_ids_and_uids(&opening.document, "hand")[..2].to_vec();
    let rest = |opening: &Opening| {
        let mut cards = pile_ids_and_uids(&opening.document, "hand");
        cards.extend(pile_ids_and_uids(&opening.document, "draw"));
        cards.retain(|card| !lifted.contains(card));
        cards
    };
    assert_eq!(rest(&opening), rest(&control));
}

/// Power Cell takes at most two, and none when nothing in Draw is free.
#[test]
fn power_cell_lifts_at_most_two_cards_and_none_without_a_free_one() {
    let opening = opens_and_admits(
        &power_cell_case(true, &["ANGER", "BLOODLETTING", "BATTLE_TRANCE"], &[]),
        "three free cards",
    );
    assert_eq!(hand_size(&opening.document), 7, "two lifted, five dealt");

    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        let player = value["player"].as_object_mut().unwrap();
        player.remove("power_cell");
        player.remove("relics_entering");
        value
    };
    let control = opens_and_admits(&power_cell_case(false, &[], &[]), "the control");
    let inert = opens_and_admits(&power_cell_case(true, &[], &[]), "no free card");
    // v0.113.0 (#4181): with nothing free Power Cell still moves no card, but
    // it is no longer inert. `PowerCell/<BeforeSideTurnStart>d__4::MoveNext`
    // (`0x36d664`) `StableShuffle`s the non-Innate and the Innate halves with
    // no empty-list exit (IL_00d5, IL_0119), and each child-Rng shuffle
    // spends one `Sel` draw (`0x1287f0` IL_000d); the body then commits
    // `exact_piles`. Everything else is the control's.
    assert_eq!(
        inert.document.rng["sel"].counter,
        control.document.rng["sel"].counter + 2 * crate::rng::SHUFFLE_PARENT_DRAWS
    );
    assert_eq!(
        inert.document.player.get("exact_piles"),
        Some(&Value::Bool(true))
    );
    let strip_shuffles = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = strip(document);
        value["rng"].as_object_mut().unwrap().remove("sel");
        value["player"]
            .as_object_mut()
            .unwrap()
            .remove("exact_piles");
        value
    };
    assert_eq!(
        strip_shuffles(&inert.document),
        strip_shuffles(&control.document)
    );
}

/// Power Cell beside another pre-deal Hand writer, and the one case
/// `power_cell_moved_order` still refuses rather than reorder.
///
/// Power Cell's hook is `BeforeSideTurnStart`, the one before
/// `SetupPlayerTurn` (`CombatManager/<StartTurn>d__100::MoveNext` RVA
/// `0x3f781c`, IL_0203), so its two cards head the Hand whatever the
/// inventory order, ahead of a `BeforeHandDraw` writer's (#3635). Native, the
/// harness on the v0.111.0 DLL: Power Cell with Ninja Scroll, Radiant Pearl,
/// Funerary Mask, Blessed Antler or Jeweled Mask, granted on either side,
/// opens with Anger and Bloodletting first, then the Shivs, the Luminesce or
/// the lifted Power, then the deal. Until #3635 the opening refused this as
/// an unmodeled Hand head.
///
/// When Power Cell takes an Innate card while the turn-one draw is the
/// Innate clamp, native clamps to the Innate cards left in Draw and this
/// crate to the deck's count: six free Innate cards make the clamp six and
/// Power Cell takes two of them.
#[test]
fn power_cell_heads_the_hand_beside_another_writer_and_refuses_a_clamped_innate_lift() {
    for (peer, head) in [
        ("RELIC.RADIANT_PEARL", &["LUMINESCE"][..]),
        ("RELIC.NINJA_SCROLL", &["SHIV", "SHIV", "SHIV"][..]),
        ("RELIC.FUNERARY_MASK", &[][..]),
    ] {
        for cell_first in [false, true] {
            for vouched in [true, false] {
                let ids = if cell_first {
                    ["RELIC.POWER_CELL", peer]
                } else {
                    [peer, "RELIC.POWER_CELL"]
                };
                let mut case = with_relics_in_order(&ids);
                for card in ["ANGER", "BLOODLETTING"] {
                    deck_row(
                        &mut case,
                        serde_json::json!({"floor_added_to_deck": 1, "id": format!("CARD.{card}")}),
                    );
                }
                let mut facts = entry_facts(&case);
                facts.relic_entry.dispatch_ordered = vouched;
                let opening = open_facts(&facts)
                    .unwrap_or_else(|refusal| panic!("{ids:?} vouched {vouched}: {refusal}"));
                let hand: Vec<String> = pile_ids_and_uids(&opening.document, "hand")
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                let mut lifted = hand[..2].to_vec();
                lifted.sort();
                assert_eq!(lifted, ["ANGER", "BLOODLETTING"], "{ids:?}: {hand:?}");
                assert_eq!(
                    hand[2..2 + head.len()],
                    *head,
                    "{ids:?} vouched {vouched}: {hand:?}"
                );
                let catalog =
                    crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
                        .unwrap();
                let state =
                    crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
                        .unwrap();
                crate::engine::admit(&opening.document, &state, &catalog)
                    .unwrap_or_else(|refusal| panic!("{ids:?} vouched {vouched}: {refusal}"));
            }
        }
    }

    let clamped = open(&power_cell_case(true, &["BACKSTAB"; 6], &[])).unwrap_err();
    assert_eq!(clamped.class(), "card_identity_allocation_diverged");
    assert!(clamped.to_string().contains("Innate"), "{clamped}");
    // The same six Innate cards without Power Cell open: the gate is the
    // relic's.
    open(&power_cell_case(false, &["BACKSTAB"; 6], &[])).expect("six Innate cards open");
}

/// Every arm of `power_cell_moved_order`, on a document's Hand directly.
#[test]
fn power_cell_moved_order_reorders_only_free_cards_at_the_hand_head() {
    let opening = open(&power_cell_case(true, &["ANGER", "BLOODLETTING"], &[]))
        .expect("the Power Cell root opens");
    let document = &opening.document;
    let hand: Vec<Option<u64>> = document.piles["hand"].iter().map(|card| card.uid).collect();
    let draw: Vec<Option<u64>> = document.piles["draw"].iter().map(|card| card.uid).collect();
    let dealt_order: Vec<Option<u64>> = hand.iter().chain(&draw).copied().collect();
    let mut deck_order = dealt_order.clone();
    deck_order.sort();
    let owner = vec!["RELIC.POWER_CELL".to_string()];

    // The deck's own numbering becomes the dealt order: the two lifted uids
    // move to the front, nothing else moves.
    assert_eq!(
        super::power_cell_moved_order(document, deck_order.clone(), &owner).unwrap(),
        (dealt_order.clone(), 2)
    );
    // Already in place: unchanged.
    assert_eq!(
        super::power_cell_moved_order(document, dealt_order.clone(), &owner).unwrap(),
        (dealt_order.clone(), 0)
    );
    // Not an owner: untouched, whatever the Hand says.
    assert_eq!(
        super::power_cell_moved_order(document, deck_order.clone(), &[]).unwrap(),
        (deck_order.clone(), 0)
    );
    // A leading card that is out of place and not free is not Power Cell's
    // move: the reorder stops, and the allocation check then refuses.
    let mut costly = document.clone();
    costly.piles.get_mut("hand").unwrap().swap(0, 6);
    assert_ne!(
        canonical_cost(&costly.piles["hand"][0]),
        Some(0),
        "the fixture's dealt card is not free"
    );
    let (untouched, moved) =
        super::power_cell_moved_order(&costly, deck_order.clone(), &owner).unwrap();
    assert_eq!((&untouched, moved), (&deck_order, 0));
    // Beside Whispering Earring's turn-one loop a lift is still refused.
    let beside_earring = vec![
        "RELIC.POWER_CELL".to_string(),
        "RELIC.WHISPERING_EARRING".to_string(),
    ];
    let refusal =
        super::power_cell_moved_order(document, deck_order.clone(), &beside_earring).unwrap_err();
    assert_eq!(refusal.class(), "card_identity_allocation_diverged");
    assert!(refusal.to_string().contains("Whispering"), "{refusal}");
    assert!(
        super::check_card_identity_allocation(&costly, &untouched, 0u64).is_err(),
        "the unreordered layout still refuses"
    );
}

fn canonical_cost(card: &crate::canonical::CanonicalCardV2) -> Option<i64> {
    super::canonical_card_row(card).map(|row| row.cost)
}

/// `RELIC.PHILOSOPHERS_STONE` gives every enemy of the initial roster one
/// Strength at room entry (#3620).
///
/// `PhilosophersStone/<AfterRoomEntered>d__8::MoveNext` (`0x32dff0`), cited on
/// `super::philosophers_stone_after_room_entered`. One, not two: the initial
/// roster is created by `CombatState::CreateCreature`, which does not raise
/// `AfterCreatureAddedToCombat`. The frozen oracle is deleted, so this
/// compares the opened document, whole, with the same save without the relic:
/// each enemy's `strength` and the ownership mirrors are the only fields that
/// move. The owner's own Strength does not, and the extra Energy is the
/// relic's `ModifyMaxEnergy` row. The root loads and admits.
#[test]
fn a_philosophers_stone_save_opens_with_one_strength_on_every_enemy() {
    let control = opens_and_admits(&empty_belt_case(), "the control");
    let opening = opens_and_admits(
        &with_relic("RELIC.PHILOSOPHERS_STONE"),
        "Philosopher's Stone",
    );
    assert_eq!(
        monster_field(&opening.document, "strength"),
        vec![Value::from(1), Value::from(1)]
    );
    assert_eq!(
        monster_field(&control.document, "strength"),
        vec![Value::Null; 2]
    );
    assert_eq!(opening.document.player.get("strength"), None);
    assert_eq!(
        opening.document.player.get("energy"),
        Some(&Value::from(4)),
        "three plus the Stone's ModifyMaxEnergy one"
    );

    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        let player = value["player"].as_object_mut().unwrap();
        player.remove("philosophers_stone");
        player.remove("relics_entering");
        player.remove("energy");
        player.remove("max_energy");
        for monster in value["monsters"].as_array_mut().unwrap() {
            monster.as_object_mut().unwrap().remove("strength");
        }
        value
    };
    assert_eq!(strip(&opening.document), strip(&control.document));
}

/// The Stone's enemy Strength is independent of the owner's room-entry
/// grants: beside Vajra and Ruined Helmet the owner still gets Vajra's one,
/// doubled, and every enemy still gets exactly one.
/// `RuinedHelmet::TryModifyPowerAmountReceived` (`0x9aa00`) answers only for
/// its owner's Creature (`IL_001e`-`IL_002a`), so it neither doubles an
/// enemy's Strength nor spends its latch on one, in either inventory order.
#[test]
fn philosophers_stone_does_not_touch_the_owners_strength_or_ruined_helmet() {
    for order in [
        [
            "RELIC.PHILOSOPHERS_STONE",
            "RELIC.RUINED_HELMET",
            "RELIC.VAJRA",
        ],
        [
            "RELIC.VAJRA",
            "RELIC.RUINED_HELMET",
            "RELIC.PHILOSOPHERS_STONE",
        ],
    ] {
        let opening = open(&with_relics_in_order(&order))
            .unwrap_or_else(|refusal| panic!("{order:?}: {refusal}"));
        assert_eq!(
            monster_field(&opening.document, "strength"),
            vec![Value::from(1), Value::from(1)],
            "{order:?}"
        );
        assert_eq!(
            opening.document.player.get("strength"),
            Some(&Value::from(2)),
            "{order:?}: Vajra's one, doubled by the Helmet"
        );
    }
}

fn with_modifiers(mut case: Value, ids: &[&str]) -> Value {
    case["save"]["modifiers"] = Value::Array(
        ids.iter()
            .map(|id| serde_json::json!({"id": id, "props": null}))
            .collect(),
    );
    case
}

/// The Murderous run modifier gives the player and every enemy of the initial
/// roster three Strength at room entry (#3934).
///
/// `Murderous/<AfterRoomEntered>d__1::MoveNext` (`0x377cf8`), cited on
/// `super::murderous_after_room_entered`. The opened document, whole, is
/// compared with the same save without the modifier: the three Strengths and
/// the `murderous` flag the enemy-add listener reads are the only fields that
/// move. The inert modifiers the daily run carried beside it (Flight,
/// Insanity) move nothing. The root loads and admits, and the flag survives
/// the load.
#[test]
fn a_murderous_run_opens_with_three_strength_on_every_creature() {
    let control = opens_and_admits(&empty_belt_case(), "the control");
    let inert = opens_and_admits(
        &with_modifiers(empty_belt_case(), &["FLIGHT", "INSANITY"]),
        "Flight and Insanity",
    );
    assert_eq!(inert.document, control.document);
    for spelling in ["MURDEROUS", "MODIFIER.MURDEROUS"] {
        let opening = opens_and_admits(
            &with_modifiers(empty_belt_case(), &["FLIGHT", "INSANITY", spelling]),
            "Murderous",
        );
        assert_eq!(
            monster_field(&opening.document, "strength"),
            vec![Value::from(3), Value::from(3)],
            "{spelling}"
        );
        assert_eq!(
            opening.document.player.get("strength"),
            Some(&Value::from(3)),
            "{spelling}"
        );
        assert_eq!(
            opening.document.player.get("murderous"),
            Some(&Value::Bool(true)),
            "{spelling}"
        );
        assert_eq!(control.document.player.get("murderous"), None);
        let catalog =
            crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
        let state =
            crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
        assert!(state.fanouts.murderous());

        let strip = |document: &crate::canonical::CanonicalStateV2| {
            let mut value = serde_json::to_value(document).unwrap();
            let player = value["player"].as_object_mut().unwrap();
            player.remove("murderous");
            player.remove("strength");
            for monster in value["monsters"].as_array_mut().unwrap() {
                monster.as_object_mut().unwrap().remove("strength");
            }
            value
        };
        assert_eq!(
            strip(&opening.document),
            strip(&control.document),
            "{spelling}"
        );
    }
}

/// Murderous runs after every relic's `AfterRoomEntered`
/// (`CombatState/<IterateHookListeners>d__69::MoveNext` `0x3f9720`
/// IL_0219-IL_0225 appends modifiers after the player's relics), so beside
/// Vajra its three stack on Vajra's one; beside Ruined Helmet alone its grant
/// is the first positive Strength and is doubled; beside both the Helmet is
/// spent on Vajra's; and Philosopher's Stone's enemy Strength adds to it.
#[test]
fn murderous_stacks_after_the_relic_room_entry_strength() {
    let strengths = |relics: &[&str]| {
        let opening = open(&with_modifiers(
            with_relics_in_order(relics),
            &["MODIFIER.MURDEROUS"],
        ))
        .unwrap_or_else(|refusal| panic!("{relics:?}: {refusal}"));
        (
            opening.document.player.get("strength").cloned(),
            monster_field(&opening.document, "strength"),
        )
    };
    let enemies = |amount: i64| vec![Value::from(amount), Value::from(amount)];
    assert_eq!(
        strengths(&["RELIC.VAJRA"]),
        (Some(Value::from(4)), enemies(3))
    );
    assert_eq!(
        strengths(&["RELIC.RUINED_HELMET"]),
        (Some(Value::from(6)), enemies(3))
    );
    assert_eq!(
        strengths(&["RELIC.VAJRA", "RELIC.RUINED_HELMET"]),
        (Some(Value::from(5)), enemies(3))
    );
    assert_eq!(
        strengths(&["RELIC.PHILOSOPHERS_STONE"]),
        (Some(Value::from(3)), enemies(4))
    );
}

/// `RELIC.LANTERN` grants one Energy on the first `AfterSideTurnStart`.
///
/// `Lantern/<AfterSideTurnStart>d__6::MoveNext` `0x328268`, `get_CanonicalVars`
/// `0x95adf`. The oracle's document for this save carries `energy: 4` — the
/// default 3 plus one — and the relic is **additive**, not an exclusive arm:
/// the row sits beside Booming Conch's and the flowers' in the same function.
#[test]
fn a_lantern_save_gains_one_energy_on_the_first_turn() {
    let opening = open(&with_relic("RELIC.LANTERN")).expect("Lantern opens");
    assert_eq!(
        opening.document.player.get("energy"),
        Some(&Value::from(4)),
        "the default 3 plus Lantern's EnergyVar(1)"
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "9c508d941aa1b5546cca7ccb129d12c8d75f6d2686c2797fbd29079b38defeb2"
    );
}

/// Red Mask beside Lantern: one document, both effects, still Python's.
///
/// The two residual #2693 roots that stop on `LANTERN` also hold `RED_MASK`,
/// so the combination is the shape that actually has to open — not either
/// relic alone.
#[test]
fn red_mask_and_lantern_together_still_match_the_oracle() {
    let mut case = empty_belt_case();
    for id in ["RELIC.RED_MASK", "RELIC.LANTERN"] {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    let opening = open(&case).expect("Red Mask and Lantern open together");
    assert_eq!(opening.document.player.get("energy"), Some(&Value::from(4)));
    assert_eq!(
        monster_field(&opening.document, "weak"),
        vec![Value::from(1), Value::from(1)]
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "826daee8bc0c5198594d03c5cba6ad664ff347329c7507005ab33c1bda518708"
    );
}

/// An entering `ArtifactPower` **eats** the turn-1 debuff (#148).
///
/// This is the interaction the scoping named, and it is measured rather than
/// argued: the innate Artifact is applied at `AfterAddedToRoom`, which precedes
/// the player's first `BeforeSideTurnStart`, so it is already on the monster
/// when Red Mask fires and consumes one stack per blocked **application**
/// instead of being stacked on top of a landed Weak.
/// `ENCOUNTER.MECHA_KNIGHT_ELITE` is the one registered roster with an innate
/// Artifact (`encounters::elite::build_mecha_knight_elite`, amount **3**), and
/// the oracle's three documents for it differ in exactly the Artifact count:
/// 3 with no debuff relic, 2 with Red Mask, 1 with Red Mask and Bag of Marbles
/// — and **no** `weak` or `vuln` in any of them.
///
/// The gate itself is not re-implemented in the relic body: it is
/// `damage::apply_relic_monster_debuff`'s shared received-side
/// `ArtifactPower.TryModifyPowerAmountReceived` command, which is why this test
/// is a witness for the wiring and not for a second copy of the rule.
#[test]
fn an_entering_artifact_eats_the_turn_one_debuffs_instead_of_stacking_under_them() {
    fn mecha(relics: &[&str]) -> Value {
        let mut case = empty_belt_case();
        case["encounter_id"] = Value::from("ENCOUNTER.MECHA_KNIGHT_ELITE");
        case["node_type"] = Value::from("elite");
        for id in relics {
            relic(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": id}),
            );
        }
        case
    }
    for (relics, artifact, digest) in [
        (
            &[][..],
            3,
            "15b65b592999be7c93dcc2e5e94270d35d4ff421624b1bdf2bd303450da810ac",
        ),
        (
            &["RELIC.RED_MASK"][..],
            2,
            "070b3944f48c1e62984564324427141f7fb271b2ad6b7ee834b612927349d302",
        ),
        (
            &["RELIC.RED_MASK", "RELIC.BAG_OF_MARBLES"][..],
            1,
            "28ef5ae644a6ba725c2d756b24197968da4eeeb796f8c77cc37848473ce38e17",
        ),
    ] {
        let opening = open(&mecha(relics)).unwrap_or_else(|refusal| {
            panic!("the Mecha Knight roster opens with {relics:?}: {refusal}")
        });
        assert_eq!(
            monster_field(&opening.document, "artifact"),
            vec![Value::from(artifact)],
            "one stack per blocked application, with {relics:?}"
        );
        assert_eq!(
            monster_field(&opening.document, "weak"),
            vec![Value::Null],
            "a blocked application adds nothing, with {relics:?}"
        );
        assert_eq!(
            monster_field(&opening.document, "vuln"),
            vec![Value::Null],
            "a blocked application adds nothing, with {relics:?}"
        );
        assert_eq!(
            monster_field(&opening.document, "misery_debuff_order"),
            vec![Value::Null],
            "and no acquisition token, with {relics:?}"
        );
        assert_eq!(python_view(&opening.document).differential_digest(), digest);
    }
}

/// A roster whose Artifact blocks **some but not all** of the owner's debuff
/// relics refuses rather than guessing their `Player.Relics` order, and is
/// admitted when the inventory records that order (#3756; the engine witness
/// is `relics::tests::the_all_enemy_debuffs_land_in_the_recorded_order_beside_the_funnel`).
///
/// The oracle's `partial_artifact` (frozen Python `start_combat`, deleted #2827), ported as
/// `OpeningRefusal::TurnOneDebuffPartialArtifact`. Asserted against
/// `turn_one_debuff_artifact_is_unambiguous` directly rather than end to end:
/// the condition needs `0 < artifact < n`, `n` was at most 2 until
/// `RELIC.TWISTED_FUNNEL` left its gate (#3756) and is 3 with all three owned,
/// and the one registered roster with an innate Artifact carries 3 (above),
/// which blocks all three. That makes this an exact guard with no corpus
/// witness yet — stated here rather than left as an unexplained branch, and
/// the boundary cases either side of it are pinned in the same loop so the
/// comparison is not off by one.
#[test]
fn a_partial_artifact_roster_refuses_rather_than_guessing_the_relic_order() {
    use crate::encounters::MonsterSpec;
    use crate::ids::MonsterKind;

    let roster = |artifact: i64| {
        vec![
            MonsterSpec::new(MonsterKind::Toadpole, 26),
            MonsterSpec::new(MonsterKind::Toadpole, 25)
                .slot(1)
                .with_state("artifact", artifact),
        ]
    };
    fn owned<'a>(ids: &[&'a str]) -> std::collections::BTreeSet<&'a str> {
        ids.iter().copied().collect()
    }

    // One relic: no amount of Artifact is ambiguous, because there is nothing
    // to order.
    for artifact in 0..=3 {
        assert!(
            super::turn_one_debuff_artifact_is_unambiguous(
                &owned(&["RELIC.RED_MASK"]),
                &roster(artifact),
                false,
            )
            .is_ok(),
            "a single debuff relic is order-free at artifact {artifact}"
        );
    }
    // Two relics: 0 lands both, 2 and 3 block both, and exactly 1 refuses.
    for artifact in [0, 2, 3] {
        assert!(
            super::turn_one_debuff_artifact_is_unambiguous(
                &owned(&["RELIC.RED_MASK", "RELIC.BAG_OF_MARBLES"]),
                &roster(artifact),
                false,
            )
            .is_ok(),
            "artifact {artifact} against two relics is order-free"
        );
    }
    let refusal = super::turn_one_debuff_artifact_is_unambiguous(
        &owned(&["RELIC.RED_MASK", "RELIC.BAG_OF_MARBLES"]),
        &roster(1),
        false,
    )
    .expect_err("artifact 1 against two relics is ambiguous");
    assert_eq!(refusal.class(), "turn_one_debuff_partial_artifact");
    assert!(refusal.to_string().contains("RELIC.RED_MASK"), "{refusal}");
    assert!(
        refusal.to_string().contains("(1, TOADPOLE, 1)"),
        "the refusal carries the oracle's own (slot, kind, artifact) tuple: \
         {refusal}"
    );
    // The third member counts toward `n` (#3756 retired its gate): with all
    // three owned, 0 lands every debuff, 3 blocks every one, and 1 or 2
    // refuses on an unvouched inventory.
    assert!(
        super::TURN_ONE_ALL_ENEMY_DEBUFF_RELICS.contains(&"RELIC.TWISTED_FUNNEL"),
        "the oracle's set is carried whole"
    );
    let trio = owned(&[
        "RELIC.RED_MASK",
        "RELIC.BAG_OF_MARBLES",
        "RELIC.TWISTED_FUNNEL",
    ]);
    for artifact in [0, 3, 4] {
        assert!(
            super::turn_one_debuff_artifact_is_unambiguous(&trio, &roster(artifact), false).is_ok(),
            "artifact {artifact} against three relics is order-free"
        );
    }
    for artifact in [1, 2] {
        let refusal =
            super::turn_one_debuff_artifact_is_unambiguous(&trio, &roster(artifact), false)
                .expect_err("a partial Artifact against three relics is ambiguous");
        assert_eq!(refusal.class(), "turn_one_debuff_partial_artifact");
        assert!(
            refusal.to_string().contains("RELIC.TWISTED_FUNNEL"),
            "{refusal}"
        );
    }
    // A vouched inventory is the recorded order: nothing is ambiguous, at
    // any Artifact, for the pair or the trio (#3756).
    for artifact in 0..=4 {
        for relics in [&owned(&["RELIC.RED_MASK", "RELIC.BAG_OF_MARBLES"]), &trio] {
            assert!(
                super::turn_one_debuff_artifact_is_unambiguous(relics, &roster(artifact), true)
                    .is_ok(),
                "artifact {artifact} under a vouched inventory"
            );
        }
    }
    // The Funnel beside one peer is the two-relic case.
    assert!(
        super::turn_one_debuff_artifact_is_unambiguous(
            &owned(&["RELIC.RED_MASK", "RELIC.TWISTED_FUNNEL"]),
            &roster(1),
            false,
        )
        .is_err()
    );
}

/// The #2693 S4b shape, on a save: a Brimstone Strength row that sits **behind
/// Red Mask's Weak token**, because Rust ran the opening.
///
/// This is the residual the 2026-09-22 decision record holds #2637 for. The
/// three census roots carry `weak: 1` (Red Mask, `BeforeSideTurnStart`) beside
/// `strength: 1` (Brimstone, `AfterSideTurnStart`, applier null at `0x32098c`
/// `IL_012d`); natively `Before` strictly precedes `After`, so the order is
/// unique — but a root built through frozen Python's opening cannot record it,
/// because `combat_sim.Monster` has no attachment ledger. A **Rust-built** root
/// records it, which is what "Rust owns the opening" was supposed to buy.
///
/// Measured here rather than only on the corpus. `power_attachments` is only
/// written while `catalog.misery_is_reachable()`, so the case adds one
/// `CARD.MISERY` to the deck — which is also the closure the three census roots
/// reach, there through two Splash copies rather than a physical copy.
///
/// Both directions are asserted: with Red Mask the row is at `after_tokens` 1,
/// and without it at 0. A row that ignored the ledger would pass one and fail
/// the other.
#[test]
fn a_rust_opened_root_records_the_brimstone_strength_behind_red_masks_weak_token() {
    fn misery_case(relics: &[&str]) -> Value {
        let mut case = empty_belt_case();
        deck_row(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": "CARD.MISERY"}),
        );
        for id in relics {
            relic(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": id}),
            );
        }
        case
    }
    for (relics, after_tokens, python_digest) in [
        (
            &["RELIC.BRIMSTONE"][..],
            0,
            "e4a95e65484c602abba4b59ddd5c957593bbc3201966c3d9c71be58f5489d35c",
        ),
        (
            &["RELIC.BRIMSTONE", "RELIC.RED_MASK"][..],
            1,
            "3ba7b8908bf9821942b9e0205e1b540f4c603641145097ee3a2c8a10b057f835",
        ),
    ] {
        let opening = open(&misery_case(relics))
            .unwrap_or_else(|refusal| panic!("the Misery-reachable case opens: {refusal}"));
        assert_eq!(
            monster_field(&opening.document, "power_attachments"),
            vec![
                serde_json::json!([["strength", "none", 0, 1, after_tokens]]),
                serde_json::json!([["strength", "none", 0, 1, after_tokens]])
            ],
            "Brimstone's enemy application passes a literal null applier \
             (`0x32098c` IL_012d), amount 1, behind {after_tokens} token(s)"
        );
        // Digest-equal to Python **except** for the registered Rust-only slot
        // (#2747's decision record: strip registered slots from the advisory
        // comparison). Nothing else may differ, so the stripped document's
        // digest is compared rather than a field-by-field diff.
        let mut stripped = python_view(&opening.document);
        for monster in &mut stripped.monsters {
            monster.remove("power_attachments");
        }
        assert_eq!(
            stripped.differential_digest(),
            python_digest,
            "the only difference from Python may be `power_attachments`, with \
             {relics:?}"
        );
        assert_ne!(
            python_view(&opening.document).differential_digest(),
            python_digest,
            "and the row really is in the unstripped document, with {relics:?}"
        );
    }
}

/// #2908: a Mysterious Knight opening carries **Block 6** and, when `Misery`
/// is reachable, a **`["strength", "monster", 0, 6, 0]`** attachment row that
/// Python's save-rooted document lacks. Both are the IL-correct answer, so
/// this pins them rather than "fixing" them toward the oracle.
///
/// Native authority: v0.111.0 DLL SHA256
/// `9cb4f1ad8c9f284aa8fec3122ffd6d780bbf543d875c817abdd12ff63fbf12b4`.
///
/// * **Spawn state.** `MysteriousKnight/<AfterAddedToRoom>d__0::MoveNext`
///   `0x3642a0` awaits the base hook, then `PowerCmd::Apply<StrengthPower>`
///   with amount `6` and the knight's own `Creature` as applier
///   (`IL_0087`-`IL_00a0`), then `Apply<PlatingPower>` with `6`
///   (`IL_00fb`-`IL_0114`). Both engines seed `strength` / `mplating` 6.
/// * **Block 6.** `PlatingPower::BeforeSideTurnStart` `0xa5b9c` continues for
///   `side == Player` (`IL_000c`-`IL_000e`) and a non-player owner
///   (`IL_0017`-`IL_0021`), and while `RoundNumber <= 1`
///   (`IL_0029`-`IL_0031`) calls `CreatureCmd::GainBlock(Owner, Amount,
///   Unpowered, null)` (`IL_0039`-`IL_004d`). So the knight holds Block 6
///   through round one's player turn — the document's checkpoint. Frozen
///   Python grants Plating Block only at the monster's side start for
///   `round_number > 1`; #2809 measured that timing wrong against the
///   Lagavulin capture and made Rust the authority
///   ([`crate::engine::turn`]'s `monster_plating_before_player_side_start`).
/// * **The attachment row.** `power_attachments` is the registered Rust-only
///   slot (`boundary.rs` `// Rust-only:`, `eval_suite.RUST_ONLY_PROVENANCE_SLOTS`,
///   the #2751 decision): `combat_sim.Monster` has no ledger, so Python can
///   never emit it. The row is
///   `damage::materialize_entering_strength_provenance`'s entering-Strength
///   record (#2693 S4), written only while `Misery` is reachable: amount 6 is
///   the native `Apply` amount, position 0 behind no token is forced because
///   nothing is recorded before `AfterAddedToRoom`, and the applier is the
///   knight itself (uid 0, `monster`). The ledger records an entering
///   instance `unknown`, because a mid-fight document cannot say whose it
///   is; the opening can, because its pre-hook roster is exactly what
///   `AfterAddedToRoom` left, so
///   `damage::attribute_spawn_strength_to_its_owner` names the self-applier
///   the IL proves (#3364). Deliberately moved from `unknown` by #3364: a
///   `Misery` copy of the row now carries the knight, which Sleight of Flesh
///   ignores, instead of refusing by name (#2727).
///
/// Both directions are asserted: without `Misery` the only difference from
/// the oracle is `block`; with it, `block` and the row. Stripping exactly
/// those fields gives the oracle's digest, so nothing else differs. The
/// digests were printed by the oracle recipe above
/// [`empty_belt_case`], with `encounter_id` set to
/// `ENCOUNTER.MYSTERIOUS_KNIGHT_EVENT_ENCOUNTER` and, for the second, a
/// `CARD.MISERY` deck row inserted at 0.
#[test]
fn a_mysterious_knight_opens_with_its_round_one_plating_block_and_strength_row() {
    for (misery, python_digest) in [
        (
            false,
            "30c6c2926475ac4e56491d4d5d1128005dfe8c3019b0bb86143e21b4ae1a4544",
        ),
        (
            true,
            "8c8ba68dc662794ab63e87c66d7e039d02127038912abc23d1a2009214ebfde0",
        ),
    ] {
        let mut case = empty_belt_case();
        case["encounter_id"] = Value::from("ENCOUNTER.MYSTERIOUS_KNIGHT_EVENT_ENCOUNTER");
        if misery {
            deck_row(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": "CARD.MISERY"}),
            );
        }
        let opening = open(&case)
            .unwrap_or_else(|refusal| panic!("the Mysterious Knight case opens: {refusal}"));
        assert_eq!(
            monster_field(&opening.document, "kind"),
            vec![Value::from("MYSTERIOUS_KNIGHT")]
        );
        assert_eq!(
            monster_field(&opening.document, "strength"),
            vec![Value::from(6)],
            "`Apply<StrengthPower>` 6 at `0x3642a0` IL_0092"
        );
        assert_eq!(
            monster_field(&opening.document, "mplating"),
            vec![Value::from(6)],
            "`Apply<PlatingPower>` 6 at `0x3642a0` IL_0106"
        );
        assert_eq!(
            monster_field(&opening.document, "block"),
            vec![Value::from(6)],
            "round-one Plating Block at the player side start (`0xa5b9c`), \
             misery {misery}"
        );
        let expected_rows = if misery {
            serde_json::json!([["strength", "monster", 0, 6, 0]])
        } else {
            Value::Null
        };
        assert_eq!(
            monster_field(&opening.document, "power_attachments"),
            vec![expected_rows],
            "the entering-Strength row exists exactly when Misery is reachable"
        );

        let mut stripped = python_view(&opening.document);
        for monster in &mut stripped.monsters {
            monster.remove("power_attachments");
            monster.remove("block");
        }
        assert_eq!(
            stripped.differential_digest(),
            python_digest,
            "the only differences from Python are `block` and the Rust-only \
             slot, misery {misery}"
        );
        assert_ne!(
            python_view(&opening.document).differential_digest(),
            python_digest,
            "and the Block really is in the unstripped document, misery {misery}"
        );
    }
}

/// #2693 S4b criterion 5, on a **Rust-opened** root: a loss wrapper drives the
/// Brimstone Strength negative and `Misery` then reads it, with nothing
/// refusing anywhere along the line.
///
/// This is the line the whole #2637 hold was about. On a Python-built root the
/// entering `strength: 1` sits beside Red Mask's `weak` token with no recorded
/// order, so a `Crush Under` taking it negative left it *unrecorded* and the
/// following `Misery` refused `Misery concrete Type-2 power state` inside an
/// admitted root. Rust's opening records the row
/// (`a_rust_opened_root_records_the_brimstone_strength_behind_red_masks_weak_token`
/// above), so the wrapper's `ModifyAmount` keeps it in step and the snapshot
/// is exact.
///
/// **Two** copies of `Crush Under`, for an arithmetic reason worth stating so
/// the shape is not mistaken for padding: its wrapper is **1**
/// (`content_tables`, `AttackAllTempStrengthSnapshot(8, 1)`), so the first copy
/// takes the entering `strength: 1` to exactly zero — where
/// `PowerModel::ShouldRemoveDueToAmount` `0x83b0d` IL_0012-IL_0023 **removes**
/// the instance rather than making it Type-2 — and only the second drives it
/// below zero, on a row re-appended behind the wrapper that erased the first.
/// That is a strictly harder line than a single big wrapper, and it is the
/// removal-then-reattach edge `write_monster_strength` owes. (`Dying Star`, the
/// other producer the three corpus roots reach, would do it in one play but
/// costs 3 stars, which this Ironclad save has none of.)
///
/// The corpus roots reach it through two `Splash` copies; this case puts the
/// card in the deck directly, because what criterion 5 asks about is the
/// *line*, not the generation closure, and the generation closure is already
/// what `admission::monster_strength_can_be_driven_negative` rides. Stated
/// rather than hidden: this is a constructed line, not a recorded one.
#[test]
fn a_rust_opened_root_replays_a_wrapper_then_misery_without_refusing() {
    let mut case = empty_belt_case();
    for id in ["CARD.MISERY", "CARD.CRUSH_UNDER", "CARD.CRUSH_UNDER"] {
        deck_row(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    for id in ["RELIC.BRIMSTONE", "RELIC.RED_MASK"] {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    let opening = open(&case).expect("the criterion-5 case opens under Rust's opening");
    assert_eq!(
        monster_field(&opening.document, "power_attachments"),
        vec![
            serde_json::json!([["strength", "none", 0, 1, 1]]),
            serde_json::json!([["strength", "none", 0, 1, 1]])
        ],
        "the entering Brimstone Strength is recorded behind Red Mask's token",
    );

    // Rust's opening decides the ROW; the shuffle decides which pile each card
    // landed in, and that is not what criterion 5 is about. Both cards are
    // moved into hand so the line is deterministic, leaving every other field
    // of the Rust-built document — `power_attachments` included — untouched.
    let mut document = opening.document.clone();
    let mut piles: Value = serde_json::to_value(&document.piles).expect("the piles serialize");
    let wanted = ["CRUSH_UNDER", "MISERY"];
    let mut moved: Vec<Value> = Vec::new();
    for name in ["hand", "draw", "discard"] {
        let Some(pile) = piles.get_mut(name).and_then(Value::as_array_mut) else {
            continue;
        };
        let mut kept = Vec::new();
        for card in pile.drain(..) {
            if card
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| wanted.contains(&id))
            {
                moved.push(card);
            } else {
                kept.push(card);
            }
        }
        *pile = kept;
    }
    assert_eq!(
        moved.len(),
        3,
        "two Crush Under and one Misery, found once each"
    );
    let uids_of = |id: &str| {
        moved
            .iter()
            .filter(|card| card.get("id").and_then(Value::as_str) == Some(id))
            .map(|card| {
                card.get("uid")
                    .and_then(Value::as_u64)
                    .unwrap_or_else(|| panic!("{id} carries a uid")) as u32
            })
            .collect::<Vec<_>>()
    };
    let wrappers = uids_of("CRUSH_UNDER");
    assert_eq!(wrappers.len(), 2);
    let misery = uids_of("MISERY")[0];
    piles["hand"] = Value::Array(moved);
    document.piles = serde_json::from_value(piles).expect("the piles round-trip");

    let document = &document;
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document)
        .expect("the Rust-opened root builds a catalog");
    let state = crate::boundary::HotBoundary::from_canonical(document, &catalog)
        .expect("the Rust-opened root hydrates");
    // The #2693 S4b gate does NOT fire: the Strength is recorded, so there is
    // no unplaceable position for a reducer to threaten.
    crate::engine::admit(document, &state, &catalog)
        .expect("a Rust-built root admits with a reducer and a Misery reachable");

    let play = |from: &crate::hot::HotState, card: u32, target: Option<u8>| {
        crate::engine::apply_action_into(
            from,
            &catalog,
            &crate::engine::Action::Play {
                uid: card,
                target,
                selection: crate::engine::SelectionRef::NONE,
            },
            &mut Vec::new(),
        )
    };

    // `CRUSH_UNDER` is `targeted: false` / `AllEnemies`; `MISERY` is
    // `targeted: true` / `AnyEnemy` (`content_tables`).
    let once = play(&state, wrappers[0], None).expect("the first Crush Under plays");
    assert_eq!(
        once.monsters[0].powers.value(crate::ids::PowerId::Strength),
        0,
        "wrapper 1 takes the entering Strength to exactly zero",
    );
    assert!(
        crate::engine::monsters::strength_attachment(&once.monsters[0]).is_none(),
        "`ShouldRemoveDueToAmount` `0x83b0d` erases the instance at exactly \
         zero, so the row goes with it",
    );
    let wrapped = play(&once, wrappers[1], None).expect("the second Crush Under plays");
    assert_eq!(
        wrapped.monsters[0]
            .powers
            .value(crate::ids::PowerId::Strength),
        -1,
        "wrapper 2 drives it below zero, which is what makes it \
         `Misery`-selectable (`0x83a94` IL_0028-IL_003e)",
    );
    assert!(
        crate::engine::monsters::strength_attachment(&wrapped.monsters[0]).is_some(),
        "and the re-application APPENDS a fresh row, so the provenance is \
         recorded again rather than left unplaceable",
    );
    let after = play(&wrapped, misery, Some(0)).expect(
        "#2693 S4b: the frozen row makes `Misery`'s snapshot exact, so the \
         play that used to refuse inside an admitted root now replays",
    );
    assert!(!after.history.over || after.hp > 0);
}

#[test]
fn the_mcr_splice_is_a_step_and_not_a_default() {
    use crate::entry::counters::COMBAT_STREAMS;
    use crate::entry::opening::mcr::{McrOpeningChecksum, OPENING_CHECKSUM_CONTEXT};

    let mut rng = serde_json::Map::new();
    for (_save, canonical) in COMBAT_STREAMS {
        rng.insert(
            canonical.to_string(),
            serde_json::json!({"counter": 41, "words": [5, 6, 7, 8]}),
        );
    }
    let checksum = McrOpeningChecksum::from_first_checksum(&serde_json::json!({
        "context": OPENING_CHECKSUM_CONTEXT,
        "full_state": {"rng": Value::Object(rng)},
    }))
    .expect("the synthetic checksum parses");

    // The splice acts on the post-opening document, so on this fixture it is
    // reached only if the boundary admits — which it does not. What is pinned
    // here is the contract itself: the checksum parses, applying it overwrites
    // all nine streams, and the pre-splice reading survives (§A5 obligation 3).
    let mut streams = std::collections::BTreeMap::new();
    streams.insert(
        "rng".to_string(),
        crate::canonical::CanonicalRngV2 {
            counter: 9,
            words: [1, 2, 3, 4],
        },
    );
    let before = streams.clone();
    checksum.splice_into(&mut streams);
    assert_eq!(streams["rng"].counter, 41);
    assert_eq!(before["rng"].counter, 9);
    assert_eq!(streams.len(), COMBAT_STREAMS.len());
}

// ---------------------------------------------------------------------------
// The held potion identity (#2770)
// ---------------------------------------------------------------------------
//
// The belt is the one surface where the opening spoke a *different name space*
// from the boundary: `entry::belt` carries full `POTION.` model ids (the save's
// own `SerializablePotion.Id`), while `State.potion_slots`, `State.potions` and
// `KNOWN_POTIONS` all speak the bare identity, because
// `_potion_slots_from_entry` strips the prefix (frozen Python `unmodeled_potion_caveat`, deleted #2827) and
// `KNOWN_POTIONS = set(_REGISTRY.potions)` (`_route_card_play_result`) is a set of bare names.
// `pre_hook_document` stripped it on the dense `potions` mirror and not on the
// authoritative sparse `potion_slots`, so `PotionId::from_str` was handed
// `"POTION.WEAK_POTION"`, found no variant, and `hydrate_potion_belt` refused
// the belt as an *"unknown/inert potion identity"*.
//
// Why no existing witness caught it: the fixture save's
// `unlock_state.unlocked_epochs` is empty, so every belt it can materialise is
// refused one gate earlier on `fully_unlocked_potion_pool` — the ceiling
// `the_post_deal_document_stops_at_the_existing_potion_belt_boundary` pins.
// **No case in the tree had both a belt and a proven pool**, which is exactly
// the combination the corpus's three #2693 residual roots have. These cases
// add the three epochs `live_coach.potion_pool_fully_unlocked` requires
// (`entry::unlocks::FULLY_UNLOCKED_POTION_POOL_FLAG_EPOCHS`) so the belt survives to the
// identity decode.
//
// Every digest below was printed by the oracle with the recipe in the comment
// block above `empty_belt_case`, plus the belt/epoch mutation each test names,
// in the same run that reproduced `EMPTY_BELT_DIGEST` — so these are
// comparisons against Python, not transcriptions of Rust's output.

/// The three epochs that prove the solo-Ironclad potion pool, in the save's
/// own `EPOCH.`-prefixed spelling.
const POOL_EPOCHS: [&str; 3] = [
    "EPOCH.IRONCLAD4_EPOCH",
    "EPOCH.POTION1_EPOCH",
    "EPOCH.POTION2_EPOCH",
];

/// The fixture case with a two-slot belt, a proven potion pool, and the given
/// `(model_id, slot_index)` rows — the shape the corpus's residual roots have.
fn belt_case(rows: &[(&str, i64)]) -> Value {
    let mut case = case();
    case["save"]["players"][0]["max_potion_slot_count"] = Value::from(2);
    case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = Value::Array(
        POOL_EPOCHS
            .iter()
            .map(|epoch| Value::from(*epoch))
            .collect(),
    );
    case["save"]["players"][0]["potions"] = Value::Array(
        rows.iter()
            .map(|(id, index)| serde_json::json!({"id": *id, "slot_index": *index}))
            .collect(),
    );
    case
}

/// The control: a proven pool and an **empty** two-slot belt. It opens on
/// `origin/main` too, which is what makes it a control — it isolates the
/// epochs (`potion_slots: [null, null]` plus the flag) from the identity
/// decode the three cases below add.
#[test]
fn a_proven_pool_opens_an_empty_materialised_belt() {
    let opening = open(&belt_case(&[])).expect("the proven-pool empty belt opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "156e81f4f50004813e2ca51fe50b95e4006d93455b501c743113442570dcca48"
    );
    assert_eq!(
        flag(&opening.document, "potion_slots"),
        Some(serde_json::json!([null, null]))
    );
    assert_eq!(
        flag(&opening.document, "fully_unlocked_potion_pool"),
        Some(Value::from(true))
    );
    // The dense mirror is absent, not empty: `State.potions` defaults to `()`
    // and an at-default field is elided.
    assert_eq!(flag(&opening.document, "potions"), None);
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
}

/// A held identity opens digest-equal to Python, and the **bare** name is what
/// both belt mirrors carry.
///
/// Three rows, because a single occupied slot cannot separate the two mirrors:
/// with the potion at index 0 the sparse slots and the dense list are the same
/// sequence, so only the index-1 case witnesses that the sparse topology keeps
/// its hole while the dense mirror does not — the cross-field check
/// `hydrate_potion_belt` makes (*"dense mirror must equal the sparse slots'
/// ordered non-null identities"*), which was unreachable behind the identity
/// refusal.
#[test]
fn a_held_potion_identity_opens_digest_equal_to_the_oracle() {
    for (rows, digest, slots, dense) in [
        (
            &[("POTION.WEAK_POTION", 0)][..],
            "f7d2456b76c75abf5ea0b0fe195a49a6288d5ddaaaa28ac033510f9ada380c45",
            serde_json::json!(["WEAK_POTION", null]),
            serde_json::json!(["WEAK_POTION"]),
        ),
        (
            &[("POTION.WEAK_POTION", 1)][..],
            "28edb2d80ee813b07380ab97720155a98a8d9bc755e53442fea622f9e67e438f",
            serde_json::json!([null, "WEAK_POTION"]),
            serde_json::json!(["WEAK_POTION"]),
        ),
        (
            &[("POTION.FIRE_POTION", 0), ("POTION.BEETLE_JUICE", 1)][..],
            "cb65c263180e085101193daf83b5baf82da5624c08cb1651dec2a133f251063b",
            serde_json::json!(["FIRE_POTION", "BEETLE_JUICE"]),
            serde_json::json!(["FIRE_POTION", "BEETLE_JUICE"]),
        ),
    ] {
        let opening = open(&belt_case(rows))
            .unwrap_or_else(|refusal| panic!("the belt {rows:?} opens, got {refusal}"));
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "belt {rows:?} must be Python's document"
        );
        // The field assertions are what make each digest non-vacuous: a belt
        // whose identity had been dropped entirely would also differ from the
        // control's digest.
        assert_eq!(
            flag(&opening.document, "potion_slots"),
            Some(slots),
            "belt {rows:?} sparse slots"
        );
        assert_eq!(
            flag(&opening.document, "potions"),
            Some(dense),
            "belt {rows:?} dense mirror"
        );
    }
}

/// The opened belt survives a **cold reload**: hydrating the document the
/// opening emitted and re-projecting the engine's own state returns the same
/// document.
///
/// This is the half a digest comparison cannot see. `pre_hook_document` writes
/// the belt; `hydrate_potion_belt` decodes it into `HotState.fanouts`; the
/// projection re-emits it from `PlayerSlot::PotionSlots`/`Potions`. A strip
/// applied on only one of those three edges would still produce a document
/// equal to Python's and then fail to round-trip — the same class of asymmetry
/// as the defect itself.
#[test]
fn the_opened_belt_round_trips_through_the_boundary() {
    let opening = open(&belt_case(&[
        ("POTION.FIRE_POTION", 0),
        ("POTION.BEETLE_JUICE", 1),
    ]))
    .expect("the two-potion belt opens");
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
        .expect("the opened document builds a catalog");
    let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
        .expect("the opened document hydrates");
    let reprojected = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog)
        .expect("the hydrated state re-projects");
    assert_eq!(
        reprojected.player.get("potion_slots"),
        Some(&serde_json::json!(["FIRE_POTION", "BEETLE_JUICE"])),
        "the hydrated belt is the typed identity, in slot order"
    );
    assert_eq!(
        reprojected.differential_digest(),
        python_view(&opening.document).differential_digest(),
        "the cold reload must be the state the engine built"
    );
}

/// The fail-closed guard is **preserved**, not widened: an identity the crate
/// genuinely has no variant for still refuses, and the refusal detail now
/// describes only that case.
///
/// This case is the one where Rust and Python deliberately differ, and it is a
/// named narrowing rather than a divergence: `combat_sim` *roots* it, carrying
/// `potion_slots: ["NOT_A_POTION", null]` and `inert_potions:
/// ["NOT_A_POTION"]` (oracle digest
/// `1b4455059a65cfb567749bab74d17cd7e4dd72c5f95dc1a54fb33ee3f5687141`), on the
/// #634 argument that an unmodeled potion nobody drinks is exactly an
/// undrinkable item. This crate has no `inert_potions` counterpart and refuses
/// instead — the standing *"Part A refuses every unknown/inert potion
/// identity"* narrowing — so Rust's admitted set stays a subset of Python's
/// here. Measured unreachable from the capture corpus: all 54 distinct
/// identities held across 2,342 occupied belts in 3,387 saves are in
/// `PotionId::NAMES`, so no corpus root turns on it either way.
///
/// It therefore also fails on `origin/main` — for the *wrong reason*, which is
/// why it is carried: before the strip, every identity took this arm.
#[test]
fn an_identity_outside_the_vocabulary_still_refuses_by_name() {
    let refusal = open(&belt_case(&[("POTION.NOT_A_POTION", 0)]))
        .expect_err("an unknown potion identity is refused");
    assert_eq!(refusal.class(), "boundary_unrepresentable");
    let text = refusal.to_string();
    assert!(text.contains("potion_slots"), "{text}");
    assert!(
        text.contains("unknown/inert potion identity is not represented"),
        "{text}"
    );
    // And a known identity beside it in the same belt does not rescue it — the
    // decode is per identity, not per belt.
    let mixed = open(&belt_case(&[
        ("POTION.FIRE_POTION", 0),
        ("POTION.NOT_A_POTION", 1),
    ]))
    .expect_err("a mixed belt refuses on the unknown member");
    assert!(
        mixed.to_string().contains("unknown/inert potion identity"),
        "{mixed}"
    );
}

// ---------------------------------------------------------------------------
// #2539: the save's ascension selects the roster's tier
// ---------------------------------------------------------------------------

/// The oracle's save-rooted digests for [`empty_belt_case`] at A7 and A8, from
/// the documented `mcr_replay.start_from_save` command with
/// `case['save']['ascension'] = 7` / `8` (and `max_potion_slot_count = 0`).
/// At A7 the two Toadpoles roll from `GetValueIfAscension(8, 22..26, 21..25)`
/// (25 and 24); at A8 they are the A10 bytes' 26 and 25 plus
/// `player.ascension: 8`. At 10 the digest is [`EMPTY_BELT_DIGEST`], i.e. the
/// fixture's bytes are unchanged by #2539.
const A7_EMPTY_BELT_DIGEST: &str =
    "c7f0d114633773555bd9f02d12545a58a4f67b8429f458e3fe1e0de59910517a";
const A8_EMPTY_BELT_DIGEST: &str =
    "5478de5bc6985bb6c20b28fb9887e0f4f66e90c0bcdfe6412fc67cc365ce054b";

fn at_ascension(ascension: Value) -> Value {
    let mut case = empty_belt_case();
    case["save"]["ascension"] = ascension;
    case
}

#[test]
fn the_opening_rolls_the_saves_ascension_tier_digest_equal_to_the_oracle() {
    for (ascension, digest, hps) in [
        (7, A7_EMPTY_BELT_DIGEST, [25, 24]),
        (8, A8_EMPTY_BELT_DIGEST, [26, 25]),
    ] {
        let opening = open(&at_ascension(Value::from(ascension))).expect("the case opens");
        assert_eq!(
            opening.document.player.get("ascension"),
            Some(&Value::from(ascension))
        );
        let rolled: Vec<i64> = opening
            .document
            .monsters
            .iter()
            .map(|monster| monster["max_hp"].as_i64().unwrap())
            .collect();
        assert_eq!(rolled, hps, "A{ascension}");
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "A{ascension}"
        );
    }
    let modeled = open(&at_ascension(Value::from(10))).expect("the case opens");
    assert!(!modeled.document.player.contains_key("ascension"));
    assert_eq!(
        python_view(&modeled.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
}

#[test]
fn an_absent_or_out_of_range_ascension_refuses_by_name() {
    let mut absent = case();
    absent["save"]
        .as_object_mut()
        .expect("the save is an object")
        .remove("ascension");
    assert_eq!(
        pre_hook(&absent).map(|_| ()),
        Err(OpeningRefusal::AscensionNotExact { recorded: None })
    );
    assert_eq!(
        pre_hook(&at_ascension(Value::from(11))).map(|_| ()),
        Err(OpeningRefusal::AscensionNotExact { recorded: Some(11) })
    );
    assert_eq!(
        pre_hook(&at_ascension(Value::from(-1))).map(|_| ()),
        Err(OpeningRefusal::AscensionNotExact { recorded: Some(-1) })
    );
}

/// Cross-lane witness for #2829 (Vajra, #2827) and #2828 (tiered move rows).
///
/// A Vajra save opened at A8 and at A10. The opening's catalog is built from
/// the pre-hook document, which carries `player.ascension`, so its monster
/// move rows compile at the fight's tier: `Toadpole::get_WhirlDamage` RVA
/// `0xc2722` is `GetValueIfAscension(9, 8, 7)`. Vajra's one Strength
/// (`<AfterRoomEntered>d__6` `0x333abc` `IL_0062`) is the **player's**, so it
/// never reaches a monster's hit. A monster's own Strength does: it adds to
/// the tiered base in `monster_attack_hit_damage`, which the intents query and
/// the executed enemy phase share, so the priced intent is what is dealt.
#[test]
fn vajra_strength_composes_with_the_tiered_monster_rows() {
    use crate::ids::{MonsterKind, PowerId};
    let row = |name: &str| {
        i32::try_from(
            crate::content_tables::monster_loop(MonsterKind::Toadpole)
                .unwrap()
                .iter()
                .position(|row| row.name == name)
                .unwrap(),
        )
        .unwrap()
    };
    for (ascension, whirl) in [(8_i64, 7_i64), (10, 8)] {
        let mut case = with_relic("RELIC.VAJRA");
        case["save"]["ascension"] = Value::from(ascension);
        let opening = open(&case).expect("the Vajra case opens");
        assert_eq!(
            opening.document.player.get("strength"),
            Some(&Value::from(1))
        );
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
            .expect("the opened document loads");
        assert_eq!(i64::from(catalog.ascension()), ascension);
        let mut state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .expect("the opened document decodes");

        // One Toadpole on WHIRL, the other on SPIKEN (no attack), so every
        // point of damage the enemy phase deals is the one priced WHIRL.
        let (whirl_row, spiken_row) = (row("WHIRL"), row("SPIKEN"));
        for (index, monster) in state.monsters_mut().iter_mut().enumerate() {
            assert_eq!(monster.kind, MonsterKind::Toadpole);
            monster.loop_pos = if index == 0 { whirl_row } else { spiken_row };
        }
        let whirl_intent = |state: &crate::hot::HotState| {
            crate::engine::turn::monster_intents(state, &catalog)
                .into_iter()
                .find(|intent| intent.intent == Some("WHIRL"))
                .expect("WHIRL is named")
        };
        let priced = whirl_intent(&state);
        assert_eq!(
            (priced.damage, priced.hits),
            (Some(whirl), Some(1)),
            "A{ascension}: the player's Vajra Strength leaves the monster hit alone"
        );

        // The same opening with the WHIRL Toadpole carrying Strength 2, loaded
        // through the boundary like any document.
        let mut strong = opening.document.clone();
        strong.monsters[0].insert("strength".to_owned(), Value::from(2));
        let mut state = crate::boundary::HotBoundary::from_canonical(&strong, &catalog)
            .expect("the Strength document decodes");
        for (index, monster) in state.monsters_mut().iter_mut().enumerate() {
            monster.loop_pos = if index == 0 { whirl_row } else { spiken_row };
        }
        assert_eq!(whirl_intent(&state).damage, Some(whirl + 2), "A{ascension}");
        state.block = 0;
        let hp = state.hp;
        let next = crate::engine::apply_action(&state, &catalog, &crate::engine::Action::EndTurn)
            .expect("the enemy phase runs");
        assert_eq!(i64::from(hp - next.state.hp), whirl + 2, "A{ascension}");
        assert_eq!(next.state.powers.value(PowerId::Strength), 1);
    }
}

// ---------------------------------------------------------------------------
// Eternal Feather and Ghost Seed (#2827)
// ---------------------------------------------------------------------------
//
// Both left `OPENING_WINDOW_RELIC_BODIES` on 2026-09-23. Every expected digest
// below was printed by the oracle with the recipe in the comment block above
// `empty_belt_case`, appending `{'floor_added_to_deck': 1, 'id': <relic>}` to
// `save['players'][0]['relics']` per relic in the order named, and the
// fixture's own `EMPTY_BELT_DIGEST` was reproduced by the same script in the
// same run.

/// Every Basic Strike and Defend in the opened document, and whether each
/// carries the local Ethereal keyword, in hand-then-draw order.
fn ethereal_basics(document: &crate::canonical::CanonicalStateV2) -> Vec<(String, bool)> {
    ["hand", "draw"]
        .into_iter()
        .flat_map(|pile| document.piles[pile].iter())
        .filter(|card| card.id.starts_with("STRIKE_") || card.id.starts_with("DEFEND_"))
        .map(|card| {
            (
                card.id.clone(),
                card.local_keywords
                    .iter()
                    .any(|keyword| keyword == "Ethereal"),
            )
        })
        .collect()
}

/// `RELIC.ETERNAL_FEATHER` opens and changes nothing, because its heal is
/// rest-site only in IL.
///
/// `EternalFeather/<AfterRoomEntered>d__4::MoveNext` (`0x323ea8`) `leave`s at
/// `IL_002d` unless `room isinst RestSiteRoom` (`IL_0026`), so in a combat room
/// it only returns. The oracle runs no body for it. As with Meal Ticket, the
/// digest is **Python's** and is **not** the control's: the relic row is the
/// whole difference.
#[test]
fn an_eternal_feather_save_opens_because_its_heal_is_rest_site_only() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.ETERNAL_FEATHER")).expect("Eternal Feather opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "d9cfdb08de96d1ce9677670c76b36f95eb538a164ddec23af546c35b366b14cd"
    );
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );
    assert_eq!(
        opening.document.player.get("hp"),
        control.document.player.get("hp")
    );
    assert_eq!(opening.document.piles, control.document.piles);
    assert_eq!(opening.document.rng, control.document.rng);
}

/// `RELIC.GHOST_SEED` marks every Basic Strike and Defend Ethereal on
/// entering a combat room, and nothing else.
///
/// `GhostSeed::AfterRoomEntered` (`0x9453c`) walks `AllCards` and applies
/// Ethereal to each card `CanAffect` (`0x945bc`) accepts. The deck is five
/// Strikes, four Defends and a Bash: nine marked, Bash untouched. The shuffle,
/// the deal and every stream are the control's, because the body reads no RNG,
/// and `exact_piles` stays unset because every copy of each group is marked
/// alike (the oracle's document carries no `exact_piles` either).
#[test]
fn a_ghost_seed_save_marks_every_basic_strike_and_defend_ethereal() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.GHOST_SEED")).expect("Ghost Seed opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "052291977abfdc77c4f9f69ccdd7cd58ab699dad003533b39c70e3078ae1a251"
    );
    let marked = ethereal_basics(&opening.document);
    assert_eq!(marked.len(), 9);
    assert!(marked.iter().all(|(_, ethereal)| *ethereal), "{marked:?}");
    assert!(
        ethereal_basics(&control.document)
            .iter()
            .all(|(_, ethereal)| !*ethereal)
    );
    assert_eq!(
        card_named(&opening.document, "BASH"),
        card_named(&control.document, "BASH")
    );
    assert_eq!(opening.document.player.get("exact_piles"), None);
    assert_eq!(opening.document.rng, control.document.rng);
    assert_eq!(hand_size(&opening.document), 5);
}

/// Ghost Seed beside Eternal Feather, in both acquisition orders, and beside
/// Vajra, whose room-entry Strength runs before the template walk Ghost Seed
/// follows.
///
/// The two Feather orders are different documents only because
/// `relics_entering` is projected as a list; both digests are the oracle's.
#[test]
fn ghost_seed_opens_beside_eternal_feather_and_vajra() {
    for (relics, digest) in [
        (
            ["RELIC.GHOST_SEED", "RELIC.ETERNAL_FEATHER"],
            "732c66639615085c3273046e61a76d42c41b92abe90829eaeb29a2eb3d1eb593",
        ),
        (
            ["RELIC.ETERNAL_FEATHER", "RELIC.GHOST_SEED"],
            "1e7e1a63676cce9fd627047cbd72f89edaaf3653c0b52b5eae8a45662f3850c5",
        ),
        (
            ["RELIC.GHOST_SEED", "RELIC.VAJRA"],
            "55377804cc12396da95dc26cdc91ffe3e4df81583f28f0519dc298e350a89339",
        ),
    ] {
        let mut case = with_relic(relics[0]);
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": relics[1]}),
        );
        let opening = open(&case).unwrap_or_else(|err| panic!("{relics:?} opens: {err}"));
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{relics:?}"
        );
        assert!(
            ethereal_basics(&opening.document)
                .iter()
                .all(|(_, ethereal)| *ethereal),
            "{relics:?}"
        );
    }
}

/// An upgraded Strike is still Basic and still tagged Strike, so it is marked
/// too: `CanAffect` reads rarity and tags, never the upgrade level.
///
/// Mutation: `save['players'][0]['deck'].insert(0, {'floor_added_to_deck': 1,
/// 'id': 'CARD.STRIKE_IRONCLAD', 'current_upgrade_level': 1})`, then Ghost Seed
/// appended.
#[test]
fn ghost_seed_marks_an_upgraded_strike() {
    let mut case = with_relic("RELIC.GHOST_SEED");
    deck_row(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD",
            "current_upgrade_level": 1}),
    );
    let opening = open(&case).expect("an upgraded-Strike Ghost Seed save opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "0b04af0e2a3f1389498cb89e4bc301f1c4a47e3fa61d0526af8c91d111435763"
    );
    let upgraded: Vec<&crate::canonical::CanonicalCardV2> = opening
        .document
        .piles
        .values()
        .flatten()
        .filter(|card| card.id == "STRIKE_IRONCLAD" && card.upgrade == 1)
        .collect();
    assert_eq!(upgraded.len(), 1);
    assert_eq!(upgraded[0].local_keywords, vec!["Ethereal".to_owned()]);
    assert_eq!(ethereal_basics(&opening.document).len(), 10);
}

/// An enchanted Strike is marked too, and the document is the oracle's.
///
/// Mutation: `save['players'][0]['deck'].insert(0, {'floor_added_to_deck': 1,
/// 'id': 'CARD.STRIKE_IRONCLAD', 'enchantment': {'id': 'ENCHANTMENT.SHARP',
/// 'amount': 2}})`, with and without Ghost Seed appended. The Sharp copy makes
/// the `(STRIKE_IRONCLAD, 0)` group mixed-payload, so the oracle's
/// `start_combat` sets `exact_piles` (frozen Python, deleted #2827), and since
/// #2885 so does the opening. Ghost Seed does not change that: its own effect
/// (the Sharp Strike carries Ethereal beside its enchantment, which
/// `CanAffect` never reads) is exact in both documents.
#[test]
fn ghost_seed_marks_an_enchanted_strike_in_a_mixed_payload_group() {
    for (with_seed, oracle) in [
        (
            false,
            "74f5274c6815d66e2d3655c7f0bccec8cb376f427bdd233c051a3b96f4a079a2",
        ),
        (
            true,
            "ce18b3d8b69b0fc7ed9bcb9e76a8e09c1592a1a7528124c98e6514a32600cb0a",
        ),
    ] {
        let mut case = if with_seed {
            with_relic("RELIC.GHOST_SEED")
        } else {
            empty_belt_case()
        };
        deck_row(
            &mut case,
            serde_json::json!({
                "floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD",
                "enchantment": {"id": "ENCHANTMENT.SHARP", "amount": 2}}),
        );
        let opening = open(&case).expect("a Sharp Strike save opens");
        let sharp: Vec<&crate::canonical::CanonicalCardV2> = opening
            .document
            .piles
            .values()
            .flatten()
            .filter(|card| card.enchantment.is_some())
            .collect();
        assert_eq!(sharp.len(), 1);
        assert_eq!(
            sharp[0].local_keywords.iter().any(|k| k == "Ethereal"),
            with_seed
        );
        assert_eq!(
            opening.document.player.get("exact_piles"),
            Some(&Value::Bool(true)),
            "Ghost Seed {with_seed}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            oracle,
            "Ghost Seed {with_seed}"
        );
    }
}

// ---------------------------------------------------------------------------
// `exact_piles` at combat start (#2885)
// ---------------------------------------------------------------------------
//
// Every digest below was printed by the oracle with the recipe above
// `empty_belt_case`, inserting the named deck rows at the front of
// `save['players'][0]['deck']` (a Strike row is `{'floor_added_to_deck': 1,
// 'id': 'CARD.STRIKE_IRONCLAD', 'current_upgrade_level': <up>,
// 'enchantment': {'id': 'ENCHANTMENT.<id>', 'amount': <n>}}`). The same run
// printed whether the oracle's document carries `exact_piles`, which is the
// third column. The fixture deck already holds five plain `(STRIKE_IRONCLAD,
// 0)` copies, so every upgraded-Strike row forms its own `(id, 1)` group and
// cannot be mixed with them — that separation is itself one of the rows.

fn strike_row(upgrade: i64, enchantment: &str, amount: i64) -> Value {
    serde_json::json!({
        "floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD",
        "current_upgrade_level": upgrade,
        "enchantment": {"id": format!("ENCHANTMENT.{enchantment}"), "amount": amount}})
}

fn genetic_algorithm_row() -> Value {
    serde_json::json!({
        "floor_added_to_deck": 1, "id": "CARD.GENETIC_ALGORITHM",
        "props": {"ints": [
            {"name": "CurrentBlock", "value": 1},
            {"name": "IncreasedBlock", "value": 0}]}})
}

/// The oracle's grouping rule, one row per arm, each on both sides of the
/// line.
///
/// * **Distinct payloads.** Sharp 2 beside Sharp 3 in one `(id, upgrade)`
///   group is exact; two identical Sharp 2 copies are not, and neither is one
///   Sharp copy at an upgrade level no plain copy shares (the grouping key is
///   `(id, upgrade)`, never the id alone).
/// * **Divergent-identity enchantments.** Two identical copies of seven of
///   the eight classes are exact, because the payload flips after one copy
///   plays; a single Glam, Momentum or Vigorous copy is not (a group of one
///   has no sibling to diverge from). Goopy is held out: its `CanEnchant`
///   needs a Defend, so it cannot go on a Strike. Momentum and Vigorous rows
///   also carry their seeded `enchantment_state` (#2891, pinned row by row in
///   `mutable_enchantments_enter_with_their_zero_slot_five_state`). A single
///   Slither copy is not a deck-rule case at all: a dealt copy is promoted
///   after the deal by its draw-time cost roll (#2926, pinned in
///   `one_slither_copy_dealt_in_the_opening_rolls_its_cost`).
/// * **Divergent physical cards.** Two fresh Genetic Algorithm copies are
///   exact; one is not.
#[test]
fn exact_piles_follows_the_oracles_deck_group_rule() {
    let cases: Vec<(&str, Vec<Value>, &str, bool)> = vec![
        (
            "Sharp 2 beside Sharp 3",
            vec![strike_row(1, "SHARP", 2), strike_row(1, "SHARP", 3)],
            "161a5d4375e9ff417b0314cecafa18451fdb4aedf25128040d6eb884efda245d",
            true,
        ),
        (
            "two identical Sharp 2",
            vec![strike_row(1, "SHARP", 2), strike_row(1, "SHARP", 2)],
            "5156c54c66397808bddbf079997505c0ff8ced06997119daa3e8139258b5bc0c",
            false,
        ),
        (
            "one Sharp at an unshared upgrade",
            vec![strike_row(1, "SHARP", 2)],
            "6110692ce2bc743bfa4b406178e25ccd1783229b451c5cb672de9b9f726695cb",
            false,
        ),
        (
            "two identical Glam",
            vec![strike_row(1, "GLAM", 1), strike_row(1, "GLAM", 1)],
            "7520598bc95fd8ff6a611b7ce18946c27337c36252757ec64bb701d246b98fdb",
            true,
        ),
        (
            "one Glam",
            vec![strike_row(1, "GLAM", 1)],
            "b6eb21495ba9e2eab4e97085f7e8b515e12d8bf179ecfb90be85c34d143ea31b",
            false,
        ),
        (
            "two identical Swift",
            vec![strike_row(1, "SWIFT", 1), strike_row(1, "SWIFT", 1)],
            "f94e546cc6cc49e83ed391504ac33989b1a6f6c665d808055a6353b023f36169",
            true,
        ),
        (
            "two identical Sown",
            vec![strike_row(1, "SOWN", 1), strike_row(1, "SOWN", 1)],
            "c997a579a9dfa0c21f93d7fcdb7728eed9296581395ef33d384a46763b5c6e4f",
            true,
        ),
        (
            "two identical Momentum",
            vec![strike_row(1, "MOMENTUM", 2), strike_row(1, "MOMENTUM", 2)],
            "04436781de0e0f1e56743a99b724ca988c3c4558dbde85d4e27faad5138ae2f3",
            true,
        ),
        (
            "one Momentum",
            vec![strike_row(1, "MOMENTUM", 2)],
            "186bd947a2e22b5d7df2853b4799bfa37935e25747749f73ac51fb150051a535",
            false,
        ),
        (
            "two identical Vigorous",
            vec![strike_row(1, "VIGOROUS", 3), strike_row(1, "VIGOROUS", 3)],
            "8c1f9e0bfde06a47680f367e3599e9e942b2dc7afe3ad3d4fb7bfbf49ab3eb46",
            true,
        ),
        (
            "one Vigorous",
            vec![strike_row(1, "VIGOROUS", 3)],
            "11ac42253f9549c96a79e0953f4097a958f70c76b6bbd3c6fa8a105950ed9989",
            false,
        ),
        (
            "two identical Slither",
            vec![strike_row(1, "SLITHER", 1), strike_row(1, "SLITHER", 1)],
            "e31a46bb24732facad46740293cc6104c2893373949d4121386a62746411c5e7",
            true,
        ),
        (
            "two identical Slumbering Essence",
            vec![
                strike_row(1, "SLUMBERING_ESSENCE", 1),
                strike_row(1, "SLUMBERING_ESSENCE", 1),
            ],
            "25680061149ad5e63625c8f2c9c6a10586943767622e18e26f969f827920072b",
            true,
        ),
        (
            "two fresh Genetic Algorithms",
            vec![genetic_algorithm_row(), genetic_algorithm_row()],
            "0f4e12651189d5ae08e6ed41f713bdf3d7c356d05041a8394f5d6dc1b678394d",
            true,
        ),
        (
            "one fresh Genetic Algorithm",
            vec![genetic_algorithm_row()],
            "6674e34ab5574d9537642c1bc93707d10c5592a2e2f3ac471096f90617cbe4d2",
            false,
        ),
    ];
    for (name, rows, oracle, exact) in cases {
        let mut case = empty_belt_case();
        for row in rows {
            deck_row(&mut case, row);
        }
        let opening = open(&case).unwrap_or_else(|err| panic!("{name} opens: {err}"));
        assert_eq!(
            opening.document.player.get("exact_piles"),
            exact.then_some(&Value::Bool(true)),
            "{name}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            oracle,
            "{name}"
        );
    }
}

/// #2926: a single Slither Strike dealt into the opening hand rolls its
/// combat-long cost on `CombatEnergyCosts` (`Slither::AfterCardDrawn` RVA
/// `0xd636c`; the IL is on `engine::draw::slither_after_card_drawn`).
///
/// The digest and the three moved fields are the oracle's, recorded on the
/// issue: the recipe above `empty_belt_case` with
/// `strike_row(1, "SLITHER", 1)` inserted at the front of the deck. The copy
/// lands at Hand index 4 and rolls 3; the dedicated stream advances once and
/// the cost row promotes `exact_piles`.
#[test]
fn one_slither_copy_dealt_in_the_opening_rolls_its_cost() {
    let mut case = empty_belt_case();
    deck_row(&mut case, strike_row(1, "SLITHER", 1));
    let opening = open(&case).expect("a single Slither Strike opens");
    let document = &opening.document;
    // v0.113.0 (#4181): the child-Rng shuffle deals the copy at Hand index 3
    // (v0.111.0: 4); it still rolls 3 on one CombatEnergyCosts draw.
    let slither = &document.piles["hand"][3];
    assert_eq!(
        serde_json::to_value(slither).expect("a canonical card serializes")["physical_state"],
        serde_json::json!(["PHYSICAL_CARD_STATE", [[1, 3, 0, false]], 0, false, []])
    );
    assert_eq!(document.player.get("exact_piles"), Some(&Value::Bool(true)));
    assert_eq!(
        serde_json::to_value(&document.rng["energy_costs"]).expect("rng serializes")["counter"],
        Value::from(1)
    );
    assert_eq!(
        python_view(document).differential_digest(),
        "2fe86fd9ac66d166376c936daeb67e69ede9b3cb418741f445a0155028a5ab66"
    );
}

/// #2891: every entering copy enchanted with a mutable-per-combat enchantment
/// carries the state the game's combat clone starts with — `[NAME, 0]` for
/// Momentum (`_extraDamage`) and Vigorous (`Status`), nothing for any other
/// enchantment (Glam/Sown/Swift carry theirs as the unspent plain id; the IL
/// is on `super::entry_enchantment_state`).
///
/// Every row and the digest were printed by the oracle with the recipe above
/// `empty_belt_case`, inserting `strike_row(1, "MOMENTUM", 2)` and then
/// `strike_row(1, "VIGOROUS", 3)` at the front of the deck.
#[test]
fn mutable_enchantments_enter_with_their_zero_slot_five_state() {
    let mut case = empty_belt_case();
    deck_row(&mut case, strike_row(1, "MOMENTUM", 2));
    deck_row(&mut case, strike_row(1, "VIGOROUS", 3));
    let opening = open(&case).expect("a Momentum + Vigorous deck opens");
    let enchanted: Vec<Value> = opening
        .document
        .piles
        .values()
        .flatten()
        .filter(|card| card.enchantment.is_some())
        .map(|card| serde_json::to_value(card).expect("a canonical card serializes"))
        .collect();
    // v0.113.0 (#4181): both copies are dealt now (uids from the child-Rng
    // shuffle), so the hand lists Momentum first; the state rows are as before.
    assert_eq!(
        enchanted,
        vec![
            serde_json::json!({
                "enchantment": ["MOMENTUM", 2], "enchantment_state": ["MOMENTUM", 0],
                "id": "STRIKE_IRONCLAD", "uid": 1, "upgrade": 1}),
            serde_json::json!({
                "enchantment": ["VIGOROUS", 3], "enchantment_state": ["VIGOROUS", 0],
                "id": "STRIKE_IRONCLAD", "uid": 4, "upgrade": 1}),
        ]
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "e35e3e22d7be4d50792de607b3182048caf815193aedf335d9c999a90ae0bc9b"
    );
}

/// The seeded set is exactly Momentum and Vigorous over every enchantment this
/// crate names; the other twenty enter with no slot-5 row, as the oracle's
/// `_MUTABLE_ENCHANTMENTS` (frozen Python, deleted #2827) has it.
#[test]
fn only_momentum_and_vigorous_seed_a_slot_five_state() {
    for id in crate::ids::EnchantmentId::ALL {
        let state = super::entry_enchantment_state(id.as_str());
        match id {
            crate::ids::EnchantmentId::Momentum | crate::ids::EnchantmentId::Vigorous => {
                assert_eq!(state, Some(serde_json::json!([id.as_str(), 0])), "{id:?}");
            }
            _ => assert_eq!(state, None, "{id:?}"),
        }
    }
    assert_eq!(super::entry_enchantment_state("NOT_AN_ENCHANTMENT"), None);
}

// ---------------------------------------------------------------------------
// Thieving Hopper's master deck (#2928)
// ---------------------------------------------------------------------------
//
// Every digest below was printed by the oracle with the recipe above
// `empty_belt_case`, with `encounter_id` replaced by
// `'ENCOUNTER.THIEVING_HOPPER_WEAK'` in the `start_from_save` call and the
// named rows `insert(0, ...)`-ed into `save['players'][0]['deck']` (the same
// row shapes `strike_row`, `scythe_row` and `genetic_algorithm_row` build).

fn hopper_case(rows: &[Value]) -> Value {
    let mut case = empty_belt_case();
    case["encounter_id"] = Value::from("ENCOUNTER.THIEVING_HOPPER_WEAK");
    for row in rows.iter().rev() {
        deck_row(&mut case, row.clone());
    }
    case
}

/// A Thieving Hopper fight opens with the oracle's `hopper_master_deck`: one
/// `(deck_row, payload)` row per entering card in save-array order, each
/// combat copy's uid equal to its row, and `exact_piles` forced
/// (frozen Python `start_combat`, deleted #2827). Each witness is byte-identical to the
/// oracle's document.
///
/// * the fixture's uniform deck, where only the forced `exact_piles` and the
///   master rows distinguish the document from an ordinary fight's;
/// * a `SHARP 2` Strike, an enchantment payload on a master row, beside five
///   equal-payload siblings the deck-row uids keep distinct;
/// * a saved The Scythe (growth 3), whose master row carries the seven-field
///   slot-7 row with its deck row, the one Scythe link the boundary admits;
/// * a saved Genetic Algorithm, whose master row carries its state row;
/// * a `MOMENTUM 2` Strike, whose master row carries the zero mutable
///   enchantment state;
/// * a `CLONE 1` Strike, which the oracle keeps on a Hopper copy
///   (frozen Python `start_combat`, deleted #2827).
#[test]
fn a_thieving_hopper_fight_opens_with_the_oracles_master_deck() {
    let witnesses: [(&str, Vec<Value>, &str, Value); 6] = [
        (
            "uniform deck",
            Vec::new(),
            "f464e9bf7d4adddb95bf23d89077023d3f87bbde67e90d2985520214df7869a1",
            serde_json::json!(["STRIKE_IRONCLAD", 0]),
        ),
        (
            "Sharp Strike",
            vec![strike_row(0, "SHARP", 2)],
            "98bbd9e99585e62cdcf46b2d28427cbcc3dd9c97afedc1afc93aa7d2680ca0e9",
            serde_json::json!(["STRIKE_IRONCLAD", 0, ["SHARP", 2]]),
        ),
        (
            "The Scythe",
            vec![scythe_row(16, 3, 0)],
            "b0023e2166c43afcedf24dc1526feda04ba6e06ecf8b56f5480801fa57842235",
            serde_json::json!([
                "THE_SCYTHE",
                0,
                null,
                [],
                [],
                null,
                null,
                ["PHYSICAL_CARD_STATE", [], 3, false, [], 0, 0]
            ]),
        ),
        (
            "Genetic Algorithm",
            vec![genetic_algorithm_row()],
            "f0af3fa1d996c3e5e349e82ff8834e973ff020fd66a395edc74078cc9f4a5b6b",
            serde_json::json!([
                "GENETIC_ALGORITHM",
                0,
                null,
                [],
                [],
                null,
                null,
                ["PHYSICAL_CARD_STATE", [], 0, false, []],
                ["GENETIC_ALGORITHM_STATE", 0, 0]
            ]),
        ),
        (
            "Momentum Strike",
            vec![strike_row(0, "MOMENTUM", 2)],
            "7feac713b907968110292065ab730f63f874c3a660831330397f150694621ec3",
            serde_json::json!([
                "STRIKE_IRONCLAD",
                0,
                ["MOMENTUM", 2],
                [],
                [],
                ["MOMENTUM", 0]
            ]),
        ),
        (
            "Clone Strike",
            vec![strike_row(0, "CLONE", 1)],
            "8be7bafda0983ee800ad64a73f5108e82fc74585310e67fdbc3ce201f8a08a50",
            serde_json::json!(["STRIKE_IRONCLAD", 0, ["CLONE", 1]]),
        ),
    ];
    for (name, rows, digest, first_payload) in witnesses {
        let case = hopper_case(&rows);
        let built = pre_hook(&case).expect("the Hopper pre-hook half builds");
        let deck_len = case["save"]["players"][0]["deck"]
            .as_array()
            .expect("deck")
            .len();
        let master = built.document.player["hopper_master_deck"]
            .as_array()
            .expect("the master deck is a row list")
            .clone();
        assert_eq!(master.len(), deck_len, "{name}");
        for (row, entry) in master.iter().enumerate() {
            assert_eq!(entry[0], Value::from(row), "{name}: rows in save order");
        }
        assert_eq!(master[0][1], first_payload, "{name}");
        assert_eq!(
            built.document.player.get("exact_piles"),
            Some(&Value::Bool(true)),
            "{name}"
        );
        // Each combat copy's uid is its row, carried through the shuffle.
        let mut uids: Vec<u64> = built.document.piles["draw"]
            .iter()
            .map(|card| card.uid.expect("identified"))
            .collect();
        uids.sort_unstable();
        assert_eq!(uids, (0..deck_len as u64).collect::<Vec<_>>(), "{name}");

        let opening = open(&case).unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{name}"
        );
    }
}

/// Stone Cracker on a Hopper fight: the master rows are taken before the
/// upgrade, stay at upgrade 0, and the fight opens (#2965).
///
/// Oracle, with the deck replaced by `stone_distinct_deck` and Stone Cracker
/// appended (so the oracle's first-equal-copy upgrade lands on the chosen
/// card): it roots (digest
/// `be63dfac732270181732bb767344cebf97808412bcaee45a8712549589af4ab1`) with
/// Defend and Strike upgraded in the piles and every master row at upgrade 0.
/// That matches native: `CardCmd::Upgrade` (RVA `0x12f660`) upgrades the
/// combat object only (`CardModel::UpgradeInternal` IL_0081, whose body
/// `0x7e0c8` never reads `DeckVersion`). The engine's Hopper validator now
/// holds a live copy to its master row's card id and enchantment only
/// (`monsters::hopper_live_identity_matches_master`), so the deal admits the
/// upgraded copies. Corpus: `f67d5d884f70c34b`.
#[test]
fn a_stone_cracker_hopper_fight_keeps_its_master_rows_unupgraded_and_opens() {
    let mut case = stone_case(stone_distinct_deck(), true);
    case["encounter_id"] = Value::from("ENCOUNTER.THIEVING_HOPPER_WEAK");
    let built = pre_hook(&case).expect("the Hopper pre-hook half builds");
    let master = built.document.player["hopper_master_deck"]
        .as_array()
        .expect("the master deck is a row list")
        .clone();
    assert_eq!(master.len(), 9);
    assert!(master.iter().all(|row| row[1][1] == 0), "{master:?}");
    assert_eq!(
        built.document.piles["draw"]
            .iter()
            .filter(|card| card.upgrade == 1)
            .count(),
        2
    );
    let opening = open(&case).unwrap_or_else(|refusal| panic!("{refusal}"));
    let master = opening.document.player["hopper_master_deck"]
        .as_array()
        .expect("the master deck is a row list")
        .clone();
    assert!(master.iter().all(|row| row[1][1] == 0), "{master:?}");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "3d181722e9db1226f2c40318c702248032d6fb0e097ef1f0f5b28f847dca1929"
    );
}

/// A Hopper pile's expected post-deal uids are the deck rows it carried
/// (`expected_identity_order`), not `0..n-1`.
#[test]
fn a_hopper_pile_is_held_to_its_deck_rows() {
    use super::expected_identity_order;
    let built = pre_hook(&hopper_case(&[])).expect("the Hopper pre-hook half builds");
    let carried: Vec<Option<u64>> = built.document.piles["draw"]
        .iter()
        .map(|card| card.uid)
        .collect();
    assert_ne!(carried, (0..10).map(Some).collect::<Vec<_>>());
    assert_eq!(expected_identity_order(&built.document, None), carried);
}

// ---------------------------------------------------------------------------
// Pollinous Core, Symbiotic Virus and Vambrace (#2827)
// ---------------------------------------------------------------------------
//
// Every expected digest below was printed by the oracle with the recipe above
// `empty_belt_case`, appending the named relic rows (and, for Pollinous Core,
// `'props': {'ints': [{'name': 'TurnsSeen', 'value': N}]}`) to
// `save['players'][0]['relics']`. The same run reproduced
// `EMPTY_BELT_DIGEST` for the unmutated save.

/// `RELIC.POLLINOUS_CORE` advances its saved `TurnsSeen` at the first
/// `BeforeHandDraw` and grants two cards on the fourth turn.
///
/// Five saved counters. `0`, `1` and `2` advance without granting, and `3`
/// is the turn that grants: the hand is seven and the counter resets to `0`.
/// A saved `4` is reduced modulo the oracle's `POLLINOUS_CORE_TURNS` and opens
/// exactly as `0` does. The `3` case is the one the opening's old modulus of 3
/// got wrong (it would have opened at `0`, advanced to `1`, and dealt five), so
/// it is the load-bearing row.
#[test]
fn a_pollinous_core_save_advances_its_counter_and_grants_on_the_fourth_turn() {
    for (seen, after, hand, digest) in [
        (
            0,
            1,
            5,
            "c6ce67715532ba2f7262142c1458e76c357e7be074385ce645dc782e67612f51",
        ),
        (
            1,
            2,
            5,
            "e0de5dbe88bc46b0af1616ba2054bd54dee405fdbb7a7bc09d7d4369e83895af",
        ),
        (
            2,
            3,
            5,
            "0268df7b76cf200dff833ef7c310cc7940331c59144c7dd43fabbbdd52a92394",
        ),
        (
            3,
            0,
            7,
            "b5f82c744853d7f68a9292bbbe9da976208e684a42093248dd080fe38e18d083",
        ),
        (
            4,
            1,
            5,
            "c6ce67715532ba2f7262142c1458e76c357e7be074385ce645dc782e67612f51",
        ),
    ] {
        let case = with_relic_counter("RELIC.POLLINOUS_CORE", "TurnsSeen", seen);
        let opening =
            open(&case).unwrap_or_else(|err| panic!("Pollinous Core {seen} opens: {err}"));
        assert_eq!(
            opening.document.player.get("pollinous_core"),
            Some(&Value::from(after)),
            "TurnsSeen {seen} advances to {after}"
        );
        assert_eq!(hand_size(&opening.document), hand, "TurnsSeen {seen}");
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "TurnsSeen {seen}"
        );
    }
}

/// `RELIC.FAKE_HAPPY_FLOWER` seeds its saved `TurnsSeen` modulo 5, not 2
/// (#2906).
///
/// `FakeHappyFlower::get_CanonicalVars` (RVA `0x932f3`) builds
/// `DynamicVar("Turns", 5)` at `IL_0012`-`IL_001d`. The first turn start
/// advances the counter, and a saved `4` is the turn that grants the energy
/// and resets to `0`. Under the old modulus of 2, saved `2`, `3` and `4` opened
/// as `0`, `1` and `0`, so all three rows below failed; `4` is the one whose
/// energy grant moved. Every digest was printed by the oracle with the recipe
/// above `empty_belt_case`, appending the relic with
/// `'props': {'ints': [{'name': 'TurnsSeen', 'value': N}]}`.
#[test]
fn a_fake_happy_flower_save_seeds_its_counter_modulo_five() {
    for (seen, after, digest) in [
        (
            0,
            1,
            "8565a17c48308f949aaa847f92dbde9d89d54b24f6795430e641b3bdfc08a727",
        ),
        (
            1,
            2,
            "bb59a8eebf0e7284c9368574abd54e75e36f3478733b530cffdcfa97975a6596",
        ),
        (
            2,
            3,
            "544efd010be93bfb60b06d02376d4b6cb6aa42d1e27f26e1dfbe9b2a01433e21",
        ),
        (
            3,
            4,
            "9cc257ad2a13b54935c4ea134e8fc239f4f8ac4ecc4226b0ed692c5075488099",
        ),
        (
            4,
            0,
            "5070f3c574df4ffebce1c275c0afe0cbdb1a366cdf475cda317f4537e37a440e",
        ),
    ] {
        let case = with_relic_counter("RELIC.FAKE_HAPPY_FLOWER", "TurnsSeen", seen);
        let opening =
            open(&case).unwrap_or_else(|err| panic!("Fake Happy Flower {seen} opens: {err}"));
        assert_eq!(
            opening.document.player.get("fake_flower"),
            Some(&Value::from(after)),
            "TurnsSeen {seen} advances to {after}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "TurnsSeen {seen}"
        );
    }
}

/// Pollinous Core beside Blessed Antler refuses, as the oracle's
/// `BeforeHandDraw` acquisition-order gate does (frozen Python `start_combat`, deleted #2827).
///
/// The oracle refuses this save outright ("BeforeHandDraw relic acquisition
/// order is unrecorded for ['RELIC.BLESSED_ANTLER', 'RELIC.POLLINOUS_CORE']
/// …"); the opening must not produce a document for it. Until #2992 the
/// refusal was Blessed Antler's own room-entry gate; since Antler left
/// `OPENING_WINDOW_RELIC_BODIES` it is the oracle's peer gate, ported as
/// `refuse_unordered_blessed_antler_peers`, naming the same two relics.
///
/// That is the unvouched inventory. A vouched one opens (#3635): the Core's
/// counter write and the Antler's Dazed run in the recorded order, and the
/// fourth turn deals seven.
#[test]
fn pollinous_core_beside_blessed_antler_refuses_like_the_oracle() {
    let mut case = with_relic("RELIC.BLESSED_ANTLER");
    relic(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "RELIC.POLLINOUS_CORE",
            "props": {"ints": [{"name": "TurnsSeen", "value": 3}]}}),
    );
    let vouched = opens_and_admits(&case, "vouched Blessed Antler + Pollinous Core");
    assert_eq!(hand_size(&vouched.document), 7);
    assert_eq!(
        vouched.document.player.get("pollinous_core"),
        Some(&Value::from(0))
    );
    let mut facts = entry_facts(&case);
    facts.relic_entry.dispatch_ordered = false;
    let refusal = open_facts(&facts).unwrap_err();
    assert_eq!(refusal.class(), "relic_combination_refused", "{refusal}");
    match refusal {
        OpeningRefusal::RelicCombinationRefused { relics, .. } => assert_eq!(
            relics,
            ["RELIC.BLESSED_ANTLER", "RELIC.POLLINOUS_CORE"].map(String::from)
        ),
        other => panic!("wrong refusal: {other}"),
    }
}

/// `RELIC.SYMBIOTIC_VIRUS` channels one Dark orb on the first turn-start walk.
///
/// `SymbioticVirus/<AfterSideTurnStart>d__7::MoveNext` (`0x332298`); the body
/// is `engine::relics::symbiotic_virus_after_side_turn_start`. On this
/// Ironclad save the base slot count is zero, so `channel` bootstraps a
/// one-slot queue: the oracle's `[['DARK', 6]]` with `orb_slots` 1.
///
/// The Cracked Core case is the one that exercises order and the evoke path:
/// Cracked Core channels its Lightning at `BeforeSideTurnStart`, filling the
/// bootstrapped slot, and the Dark channel at `AfterSideTurnStart` then evokes
/// that Lightning (one `CombatTargets` roll and a hit) before queueing. The
/// oracle's document is the Dark orb alone, and the digest covers the damage
/// and the stream. Metronome proves the channel runs through the shared
/// command, and Brimstone is the late-group peer that follows it.
#[test]
fn a_symbiotic_virus_save_channels_one_dark_orb_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.SYMBIOTIC_VIRUS")).expect("Symbiotic Virus opens");
    assert_eq!(
        opening.document.player.get("orbs"),
        Some(&serde_json::json!([["DARK", 6]]))
    );
    assert_eq!(
        opening.document.player.get("orb_slots"),
        Some(&Value::from(1))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "d3711418f40ab0bac6917fcd4fc82e72b35f03f66908aa0285418c6e0646ac1d"
    );

    for (peer, digest) in [
        (
            "RELIC.CRACKED_CORE",
            "51a27831e46eb67abd1c5933b00219bbcaec9511e00bbbef2383c28216ca7fc8",
        ),
        (
            "RELIC.METRONOME",
            "90848ab1f3abc688dfe26281ef5b961baa2adef61aa63f72efbd0b5c087717ec",
        ),
        (
            "RELIC.BRIMSTONE",
            "46e1502d2b1322d3f4bb56eb3681813459fe514c140c0fdfed082fa1f92c0470",
        ),
    ] {
        let mut case = with_relic("RELIC.SYMBIOTIC_VIRUS");
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": peer}),
        );
        let opening =
            open(&case).unwrap_or_else(|err| panic!("Symbiotic Virus with {peer} opens: {err}"));
        assert_eq!(
            opening.document.player.get("orbs"),
            Some(&serde_json::json!([["DARK", 6]])),
            "{peer}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{peer}"
        );
    }
}

/// Symbiotic Virus + Cracked Core + Brimstone at zero base slots refuses on
/// an unvouched inventory, as the oracle's `start_combat` does (frozen
/// Python, deleted #2827): the Dark channel's evoke can kill before or after
/// Brimstone's live-opponent snapshot depending on unrecorded acquisition
/// order. A vouched inventory records it and passes the gate (#3635).
#[test]
fn symbiotic_virus_with_cracked_core_and_brimstone_refuses_like_the_oracle() {
    let mut case = with_relic("RELIC.SYMBIOTIC_VIRUS");
    for peer in ["RELIC.CRACKED_CORE", "RELIC.BRIMSTONE"] {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": peer}),
        );
    }
    if let Err(refusal) = open(&case) {
        assert_ne!(refusal.class(), "symbiotic_virus_turn_start_order");
    }
    let refusal = open_unvouched(&case).unwrap_err();
    assert_eq!(refusal.class(), "symbiotic_virus_turn_start_order");
    assert!(
        refusal.to_string().contains("RELIC.BRIMSTONE")
            && refusal.to_string().contains("RELIC.CRACKED_CORE"),
        "{refusal}"
    );
}

/// Every arm of the oracle's Symbiotic Virus refusal, and the capacities at
/// which it does not refuse (frozen Python `start_combat`, deleted #2827).
///
/// Called directly so every arm is pinned at both capacities. Through `open`
/// the Infused Core arm is reached by
/// `infused_core_refuses_beside_the_peers_that_observe_its_channels` (#3756),
/// the Runic Capacitor arm by
/// `runic_capacitor_with_symbiotic_virus_refuses_only_without_base_slots`
/// (#3756), and the Fencing Manual arm by
/// `fencing_manual_with_symbiotic_virus_and_cracked_core_refuses_like_the_oracle`. The base-slot argument is the
/// character's (`orb_base_slots`): 0 for Ironclad, 3 for Defect.
#[test]
fn every_symbiotic_virus_order_refusal_arm_matches_the_oracle() {
    // #3635: a vouched inventory records the order the walk runs.
    for peers in [
        vec!["RELIC.INFUSED_CORE"],
        vec!["RELIC.RUNIC_CAPACITOR"],
        vec!["RELIC.CRACKED_CORE", "RELIC.BRIMSTONE"],
        vec!["RELIC.CRACKED_CORE", "RELIC.FENCING_MANUAL"],
    ] {
        let relics: std::collections::BTreeSet<&str> = peers
            .iter()
            .copied()
            .chain(["RELIC.SYMBIOTIC_VIRUS"])
            .collect();
        for base in [0, 3] {
            assert_eq!(
                super::symbiotic_virus_turn_start_order_is_recorded(&relics, base, true),
                Ok(()),
                "{peers:?} vouched"
            );
        }
    }
    let check = |owned: &[&str], base: i64| {
        let relics: std::collections::BTreeSet<&str> = owned.iter().copied().collect();
        super::symbiotic_virus_turn_start_order_is_recorded(&relics, base, false)
            .err()
            .map(|refusal| match refusal {
                OpeningRefusal::SymbioticVirusTurnStartOrder { peers } => peers,
                other => panic!("wrong refusal {other:?}"),
            })
    };
    const SV: &str = "RELIC.SYMBIOTIC_VIRUS";
    // Infused Core refuses at any capacity.
    for base in [0, 3] {
        assert_eq!(
            check(&[SV, "RELIC.INFUSED_CORE"], base),
            Some(vec!["RELIC.INFUSED_CORE".to_string()]),
            "base {base}"
        );
    }
    // Runic Capacitor only at zero base slots.
    assert_eq!(
        check(&[SV, "RELIC.RUNIC_CAPACITOR"], 0),
        Some(vec!["RELIC.RUNIC_CAPACITOR".to_string()])
    );
    assert_eq!(check(&[SV, "RELIC.RUNIC_CAPACITOR"], 3), None);
    // Cracked Core only at zero base slots, and only with Fencing Manual or
    // Brimstone.
    for peer in ["RELIC.FENCING_MANUAL", "RELIC.BRIMSTONE"] {
        assert_eq!(
            check(&[SV, "RELIC.CRACKED_CORE", peer], 0),
            Some(vec!["RELIC.CRACKED_CORE".to_string(), peer.to_string()]),
            "{peer}"
        );
        assert_eq!(check(&[SV, "RELIC.CRACKED_CORE", peer], 3), None, "{peer}");
        assert_eq!(check(&[SV, peer], 0), None, "{peer} without Cracked Core");
    }
    assert_eq!(check(&[SV, "RELIC.CRACKED_CORE"], 0), None);
    // Without Symbiotic Virus nothing here refuses.
    assert_eq!(
        check(&["RELIC.INFUSED_CORE", "RELIC.CRACKED_CORE"], 0),
        None
    );
    assert_eq!(check(&[SV], 0), None);
}

/// `RELIC.RUNIC_CAPACITOR` adds three orb slots on the first turn-start walk
/// (#3756).
///
/// `RunicCapacitor/<AfterSideTurnStart>d__4::MoveNext` (`0x32ffac`); the body
/// is `engine::relics::runic_capacitor_after_side_turn_start`. The frozen
/// oracle is deleted, so these are direct assertions, and the opened document
/// is compared whole against the same save without the relic: the slot count
/// and the ownership mirrors are the only fields that move.
///
/// * Ironclad (no base slots): three slots, no bootstrap.
/// * Ironclad with Cracked Core: the Lightning is channeled on the earlier
///   `BeforeSideTurnStart` hook and bootstraps one slot, so the queue ends at
///   four with the Lightning still in it.
/// * Defect (base three), with and without Cracked Core: six.
#[test]
fn a_runic_capacitor_save_opens_with_three_more_orb_slots() {
    const RC: &str = "RELIC.RUNIC_CAPACITOR";
    let add = |mut case: Value, ids: &[&str]| {
        for id in ids {
            relic(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": id}),
            );
        }
        case
    };
    let defect = || {
        let mut case = empty_belt_case();
        case["save"]["players"][0]["character_id"] = Value::from("CHARACTER.DEFECT");
        case
    };
    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        let player = value["player"].as_object_mut().unwrap();
        player.remove("orb_slots");
        player.remove("runic_capacitor");
        player.remove("relics_entering");
        value
    };
    for (what, base, peers, slots, orbs) in [
        ("Ironclad", empty_belt_case(), &[][..], 3, None),
        (
            "Ironclad + Cracked Core",
            empty_belt_case(),
            &["RELIC.CRACKED_CORE"][..],
            4,
            Some(serde_json::json!([["LIGHTNING", null]])),
        ),
        ("Defect", defect(), &[][..], 6, None),
        (
            "Defect + Cracked Core",
            defect(),
            &["RELIC.CRACKED_CORE"][..],
            6,
            Some(serde_json::json!([["LIGHTNING", null]])),
        ),
    ] {
        let control = opens_and_admits(&add(base.clone(), peers), &format!("{what} control"));
        let mut owned: Vec<&str> = peers.to_vec();
        owned.push(RC);
        let opening = opens_and_admits(&add(base, &owned), what);
        assert_eq!(
            opening.document.player.get("orb_slots"),
            Some(&Value::from(slots)),
            "{what}"
        );
        assert_eq!(
            opening
                .document
                .player
                .get("orb_slots")
                .and_then(Value::as_i64),
            Some(
                control
                    .document
                    .player
                    .get("orb_slots")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    + 3
            ),
            "{what}: exactly three more than the control"
        );
        assert_eq!(opening.document.player.get("orbs"), orbs.as_ref(), "{what}");
        assert_eq!(
            opening.document.player.get("runic_capacitor"),
            Some(&Value::Bool(true)),
            "{what}"
        );
        assert_eq!(
            strip(&opening.document),
            strip(&control.document),
            "{what}: nothing else moves"
        );
    }
}

/// Runic Capacitor beside Symbiotic Virus (#3756): the one same-hook order
/// the opening can now reach.
///
/// At zero base slots the Dark channel bootstraps a slot before or after the
/// three are added (four slots or three), so an unvouched Ironclad inventory
/// refuses by the Capacitor's name. A Defect's channel never reads the
/// capacity at three slots or six, so that save opens with the Dark orb in a
/// six-slot queue.
#[test]
fn runic_capacitor_with_symbiotic_virus_refuses_only_without_base_slots() {
    let both = |mut case: Value| {
        for id in ["RELIC.RUNIC_CAPACITOR", "RELIC.SYMBIOTIC_VIRUS"] {
            relic(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": id}),
            );
        }
        case
    };
    let refusal = open_unvouched(&both(empty_belt_case())).unwrap_err();
    assert_eq!(
        refusal,
        OpeningRefusal::SymbioticVirusTurnStartOrder {
            peers: vec!["RELIC.RUNIC_CAPACITOR".to_string()]
        }
    );
    // #3635: a vouched Ironclad inventory runs the two as recorded. The
    // fixture records Runic Capacitor first: three slots, then the Dark orb
    // into one of them (the native harness's `rc_sv_ic` order).
    let opening = opens_and_admits(&both(empty_belt_case()), "vouched Ironclad with both");
    assert_eq!(
        opening.document.player.get("orbs"),
        Some(&serde_json::json!([["DARK", 6]]))
    );
    assert_eq!(
        opening.document.player.get("orb_slots"),
        Some(&Value::from(3))
    );

    let mut defect = empty_belt_case();
    defect["save"]["players"][0]["character_id"] = Value::from("CHARACTER.DEFECT");
    let opening = opens_and_admits(&both(defect), "Defect with both");
    assert_eq!(
        opening.document.player.get("orbs"),
        Some(&serde_json::json!([["DARK", 6]]))
    );
    assert_eq!(
        opening.document.player.get("orb_slots"),
        Some(&Value::from(6))
    );
}

/// `RELIC.VAMBRACE`'s `BeforeCombatStart` makes the first-card-block doubling
/// available (`engine::vambrace_before_combat_start`).
///
/// The control emits no `vambrace_available`, so the flag is the relic's and
/// not a default. Before #2827 the opening wrote nothing here, which is why
/// the relic was gated: the document would have said `false`.
#[test]
fn a_vambrace_save_arms_its_block_doubling_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.VAMBRACE")).expect("Vambrace opens");
    assert_eq!(
        flag(&opening.document, "vambrace_available"),
        Some(Value::Bool(true))
    );
    assert_eq!(flag(&opening.document, "vambrace_trigger_uid"), None);
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "7c03b71fa123fb8ff48b2149572a64373cbf8707ff629bf26253abc501293574"
    );
    let control = open(&empty_belt_case()).expect("the control opens");
    assert_eq!(flag(&control.document, "vambrace_available"), None);
}

/// All three on one save, in the oracle recipe's order (Vambrace, Pollinous
/// Core at `TurnsSeen` 3, Symbiotic Virus): seven cards, the Dark orb and the
/// armed Vambrace together.
#[test]
fn pollinous_core_symbiotic_virus_and_vambrace_stack_on_one_save() {
    let mut case = with_relic("RELIC.VAMBRACE");
    relic(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "RELIC.POLLINOUS_CORE",
            "props": {"ints": [{"name": "TurnsSeen", "value": 3}]}}),
    );
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.SYMBIOTIC_VIRUS"}),
    );
    let opening = open(&case).expect("all three open");
    assert_eq!(hand_size(&opening.document), 7);
    assert_eq!(
        opening.document.player.get("orbs"),
        Some(&serde_json::json!([["DARK", 6]]))
    );
    assert_eq!(
        flag(&opening.document, "vambrace_available"),
        Some(Value::Bool(true))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "b580c655181c11702e75b69c7b95f7d3e9b11c490241bbf652e18d8e7e41273d"
    );
}

// ---------------------------------------------------------------------------
// Kusarigama and Phylactery Unbound (#2827)
// ---------------------------------------------------------------------------
//
// Expected digests printed by the oracle with the recipe above
// `empty_belt_case`, appending each relic as `with_relic` does (and, for the
// Juggernaut cases, inserting `{'floor_added_to_deck': 1, 'id':
// 'CARD.JUGGERNAUT'}` at the front of the deck as `deck_row` does).

fn with_relics(first: &str, second: &str) -> Value {
    let mut case = with_relic(first);
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": second}),
    );
    case
}

fn with_juggernaut(mut case: Value) -> Value {
    deck_row(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "CARD.JUGGERNAUT"}),
    );
    case
}

/// `RELIC.KUSARIGAMA`'s `BeforeCombatStart` (`0x959e4`) only zeroes
/// `AttacksPlayedThisTurn` and `Status`, and the opening already seeds the
/// `kusarigama` counter to 0 for an owner (frozen Python `start_combat`, deleted #2827). Not the
/// control: the control projects no `kusarigama` field at all.
#[test]
fn a_kusarigama_save_opens_with_a_zero_counter_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.KUSARIGAMA")).expect("Kusarigama opens");
    assert_eq!(
        opening.document.player.get("kusarigama"),
        Some(&Value::from(0))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "d21eb73e9627c7cf0f05afb958b7507cbe337b71ebff1d6dfff795e9fa48afe5"
    );
}

/// `RELIC.PHYLACTERY_UNBOUND` summons Osty 5 at `BeforeCombatStart`
/// (`<BeforeCombatStart>d__10` `0x32e234`, `IL_003e`) and 2 more on the first
/// `AfterSideTurnStart` (`<AfterSideTurnStart>d__11` `0x32e134`, `IL_005b`,
/// no turn test). Both hooks are covered, so the oracle's 7/7 is what the
/// opening emits: a 5/5 would mean the turn-1 half was lost, a 2/2 the
/// combat-start half.
#[test]
fn a_phylactery_unbound_save_summons_a_seven_hp_osty_and_matches_the_oracle() {
    let opening = open(&with_relic("RELIC.PHYLACTERY_UNBOUND")).expect("Phylactery Unbound opens");
    assert_eq!(
        opening.document.player.get("ally"),
        Some(&serde_json::json!(["OSTY", 7, 7]))
    );
    assert_eq!(
        oracle_pet_digest(&opening.document, 3),
        "2ce0f9953a74d36d75a8929cffb5b15c0ada2737005e28d4ca13c43d4df0a62b"
    );
}

/// Both relics of the bundle on one save, which the oracle roots.
#[test]
fn kusarigama_and_phylactery_unbound_open_together_and_match_the_oracle() {
    let opening = open(&with_relics("RELIC.KUSARIGAMA", "RELIC.PHYLACTERY_UNBOUND"))
        .expect("Kusarigama with Phylactery Unbound opens");
    assert_eq!(
        oracle_pet_digest(&opening.document, 3),
        "5b53bbeee9c05fd6be878e8deedd1feae3031b370080c1ba5ab9a11125bb9a2c"
    );
}

/// The near misses of the Kusarigama order gate, each rooted by the oracle:
/// Daughter of the Wind without Juggernaut, and Juggernaut without Daughter of
/// the Wind. The gate must not over-refuse either.
#[test]
fn kusarigama_near_misses_of_the_order_gate_open_and_match_the_oracle() {
    let daughter = open(&with_relics(
        "RELIC.DAUGHTER_OF_THE_WIND",
        "RELIC.KUSARIGAMA",
    ))
    .expect("Daughter of the Wind with Kusarigama opens");
    assert_eq!(
        python_view(&daughter.document).differential_digest(),
        "630674237f332caf41792e611809e7ea55a2dcdbf7942ae7e346457e6e8a6158"
    );
    let juggernaut = open(&with_juggernaut(with_relic("RELIC.KUSARIGAMA")))
        .expect("Kusarigama with Juggernaut opens");
    assert_eq!(
        python_view(&juggernaut.document).differential_digest(),
        "6fce8fffeab48506acec35dbbf32d9fc014bcff5dcaf005679c18c7339721365"
    );
}

/// The three `start_combat` combinations the oracle refused for this bundle.
/// Bound Phylactery + Phylactery Unbound is still refused by name; Music Box +
/// Kusarigama and Daughter of the Wind + Kusarigama (with Juggernaut) open and
/// admit when the save vouches for relic acquisition order (`dispatch_ordered`),
/// because `engine::relics::in_after_card_played_walk` dispatches all three in
/// native inventory order, while an unordered entry still refuses by name.
#[test]
fn the_oracles_kusarigama_and_phylactery_combinations_refuse_by_name() {
    let refusal = open(&with_relics(
        "RELIC.BOUND_PHYLACTERY",
        "RELIC.PHYLACTERY_UNBOUND",
    ))
    .unwrap_err();
    assert_eq!(refusal.class(), "relic_combination_refused", "{refusal}");
    match refusal {
        OpeningRefusal::RelicCombinationRefused { relics: named, .. } => {
            assert_eq!(
                named,
                vec![
                    "RELIC.BOUND_PHYLACTERY".to_string(),
                    "RELIC.PHYLACTERY_UNBOUND".to_string(),
                ]
            );
        }
        other => panic!("wrong refusal: {other}"),
    }

    for (case, relics) in [
        (
            with_relics("RELIC.MUSIC_BOX", "RELIC.KUSARIGAMA"),
            ["RELIC.MUSIC_BOX", "RELIC.KUSARIGAMA"],
        ),
        (
            with_juggernaut(with_relics(
                "RELIC.DAUGHTER_OF_THE_WIND",
                "RELIC.KUSARIGAMA",
            )),
            ["RELIC.DAUGHTER_OF_THE_WIND", "RELIC.KUSARIGAMA"],
        ),
    ] {
        let mut facts = entry_facts(&case);
        assert!(facts.relic_entry.dispatch_ordered, "the fixture is a save");
        let opened =
            open_facts(&facts).unwrap_or_else(|err| panic!("vouched {relics:?} must open: {err}"));
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opened.document)
            .expect("catalog");
        let state =
            crate::boundary::HotBoundary::from_canonical(&opened.document, &catalog).expect("root");
        crate::engine::admit(&opened.document, &state, &catalog)
            .unwrap_or_else(|err| panic!("vouched {relics:?} must admit: {err}"));

        facts.relic_entry.dispatch_ordered = false;
        let refusal = open_facts(&facts).unwrap_err();
        assert_eq!(refusal.class(), "relic_combination_refused", "{refusal}");
        match refusal {
            OpeningRefusal::RelicCombinationRefused { relics: named, .. } => {
                assert_eq!(named, relics.map(String::from).to_vec());
            }
            other => panic!("wrong refusal: {other}"),
        }
    }
}

// ---------------------------------------------------------------------------
// Blessed Antler (#2992)
// ---------------------------------------------------------------------------
//
// Expected digests printed by the oracle with the recipe above
// `empty_belt_case`, appending each relic as `with_relic` does (Pendulum with
// `TurnsSeen` 2 as `with_relic_counter` writes it).

/// `RELIC.BLESSED_ANTLER`'s turn-1 `BeforeHandDraw`
/// (`<BeforeHandDraw>d__7::MoveNext` `0x31fe64`, one
/// `AddGeneratedCardsToCombat(Draw, Random)` of three fresh Dazed at
/// `IL_0094`-`IL_009d`) runs in the opening, before the five-card deal, and its
/// `ModifyMaxEnergy` `+1` (`0x90d38`) is read by the first energy reset.
///
/// Pinned piecewise as well as by digest, so a failure says which half moved:
/// the hand is the control's five cards, the three Dazed (the oracle's uids
/// 10, 11, 12) sit in Draw at the oracle's random indices, the Shuffle-stream
/// `rng` counter is three draws past the control's, energy is 4, and
/// `exact_piles` is promoted. The first digest this produced missed only that
/// last field: the engine row had never set it, because before #2992 no root
/// reached the row.
#[test]
fn a_blessed_antler_save_shuffles_three_dazed_into_draw_and_matches_the_oracle() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.BLESSED_ANTLER")).expect("Blessed Antler opens");
    let ids = |pile: &str| -> Vec<(String, u64)> {
        opening.document.piles[pile]
            .iter()
            .map(|card| (card.id.clone(), card.uid.expect("card uid")))
            .collect()
    };
    assert_eq!(
        opening.document.piles["hand"],
        control.document.piles["hand"]
    );
    let draw = ids("draw");
    let dazed: Vec<(usize, u64)> = draw
        .iter()
        .enumerate()
        .filter(|(_, (id, _))| id == "DAZED")
        .map(|(index, (_, uid))| (index, *uid))
        .collect();
    // v0.113.0 (#4181): the three `NextInt` insert positions are drawn from
    // the Shuffle stream after a one-draw child shuffle, not a nine-draw one.
    assert_eq!(dazed, [(3, 11), (5, 12), (6, 10)], "{draw:?}");
    assert_eq!(draw.len(), 8, "five of the ten dealt, plus three Dazed");
    assert_eq!(
        opening.document.rng["rng"].counter,
        control.document.rng["rng"].counter + 3,
        "one Shuffle-stream draw per Dazed"
    );
    assert_eq!(opening.document.player.get("energy"), Some(&Value::from(4)));
    // The oracle's `force_exact=True` commit; the control carries no field.
    assert_eq!(
        opening.document.player.get("exact_piles"),
        Some(&Value::Bool(true))
    );
    assert_eq!(control.document.player.get("exact_piles"), None);
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "ca9fbd158e06b2a758de7f680c3200ff0c37f9dfc1b1cbb3338d0ec6530b01ba"
    );
}

/// Blessed Antler beside the two turn-1 draw relics the oracle does NOT group
/// with it on `BeforeHandDraw`, each rooted by the oracle: Pendulum (its
/// counter advance shares the hook but touches no pile or stream) at the
/// granting `TurnsSeen` 2, and Bag of Preparation (`ModifyHandDraw` only). The
/// Dazed land before the larger draw, so the draw can reach them.
#[test]
fn blessed_antler_beside_the_ungrouped_draw_relics_opens_and_matches_the_oracle() {
    let mut pendulum = with_relic("RELIC.BLESSED_ANTLER");
    relic(
        &mut pendulum,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "RELIC.PENDULUM",
            "props": {"ints": [{"name": "TurnsSeen", "value": 2}]}}),
    );
    let pendulum = open(&pendulum).expect("Blessed Antler with Pendulum opens");
    assert_eq!(hand_size(&pendulum.document), 6);
    assert_eq!(
        python_view(&pendulum.document).differential_digest(),
        "1839f6de907ef2cfef5ddaa511ea80ab0ea651811879c518642a9445d76842a7"
    );
    let bag = open(&with_relics(
        "RELIC.BLESSED_ANTLER",
        "RELIC.BAG_OF_PREPARATION",
    ))
    .expect("Blessed Antler with Bag of Preparation opens");
    assert_eq!(hand_size(&bag.document), 7);
    assert_eq!(
        python_view(&bag.document).differential_digest(),
        "0ff4f4cf56525c43ae6dfcf996290927159f57ddbc075e17e5a79e37692597d7"
    );
}

/// The uid check's pre-deal arm (#2992), on the real Antler document: it
/// admits the three Dazed wherever the deal left them, and refuses when the
/// arm is not told about them (they are then neither the hand's tail nor the
/// deck), when one of them is not a Dazed, and when `next_card_uid` claims
/// fewer allocations than were inserted.
#[test]
fn the_uid_check_admits_blessed_antlers_pre_deal_dazed_and_nothing_else() {
    use super::{check_card_identity_allocation, expected_identity_order};
    let case = with_relic("RELIC.BLESSED_ANTLER");
    let built = pre_hook(&case).expect("the pre-hook opening builds");
    let opened = open(&case).expect("Blessed Antler opens").document;
    let expected = expected_identity_order(&built.document, None);
    assert_eq!(expected.len(), 10);
    assert_eq!(
        check_card_identity_allocation(&opened, &expected, 3),
        Ok(())
    );
    let refuses = |document: &crate::canonical::CanonicalStateV2, pre_deal: u64| {
        matches!(
            check_card_identity_allocation(document, &expected, pre_deal),
            Err(OpeningRefusal::CardIdentityAllocationDiverged { .. })
        )
    };
    assert!(refuses(&opened, 0), "unannounced pre-deal cards refuse");
    let mut renamed = opened.clone();
    let dazed = renamed
        .piles
        .get_mut("draw")
        .expect("draw")
        .iter_mut()
        .find(|card| card.id == "DAZED")
        .expect("a Dazed in Draw");
    dazed.id = "WOUND".to_string();
    assert!(
        refuses(&renamed, 3),
        "a non-Dazed at an inserted uid refuses"
    );
    let mut undercounted = opened.clone();
    undercounted
        .player
        .insert("next_card_uid".to_string(), Value::from(12));
    assert!(
        refuses(&undercounted, 3),
        "next_card_uid short of the inserts refuses"
    );
}

/// Every other member of the oracle's `BeforeHandDraw` group beside Blessed
/// Antler refuses (frozen Python `start_combat`, deleted #2827). Pollinous Core reaches the
/// ported gate (its own test above), and so, since #3162, do Funerary Mask,
/// Jeweled Mask and Radiant Pearl; Ninja Scroll is still in
/// `OPENING_WINDOW_RELIC_BODIES`, which is reached later but refuses it by its
/// own name. Either way no document is emitted, as the oracle emits
/// none.
///
/// That is the unvouched inventory. One that records its order is walked in
/// it (#3635), and the gate passes it: whatever a vouched pair then reports
/// is not this gate's refusal.
#[test]
fn every_before_hand_draw_peer_of_blessed_antler_refuses() {
    for peer in super::BEFORE_HAND_DRAW_ORDER_RELICS
        .into_iter()
        .filter(|relic| *relic != "RELIC.BLESSED_ANTLER")
    {
        let mut facts = entry_facts(&with_relics("RELIC.BLESSED_ANTLER", peer));
        assert!(facts.relic_entry.dispatch_ordered, "the fixture is a save");
        if let Err(OpeningRefusal::RelicCombinationRefused { reason, .. }) = open_facts(&facts) {
            panic!("vouched Blessed Antler with {peer}: {reason}");
        }
        facts.relic_entry.dispatch_ordered = false;
        let refusal = open_facts(&facts)
            .err()
            .unwrap_or_else(|| panic!("Blessed Antler with {peer} must refuse"));
        match &refusal {
            OpeningRefusal::RelicCombinationRefused { relics, .. } => {
                assert!(
                    relics.contains(&"RELIC.BLESSED_ANTLER".to_string()),
                    "{refusal}"
                );
                assert!(relics.contains(&peer.to_string()), "{refusal}");
            }
            OpeningRefusal::RoomEntryRelicNotModeled { relic } => {
                assert_eq!(relic, peer, "{refusal}");
            }
            other => panic!("Blessed Antler with {peer}: wrong refusal {other}"),
        }
    }
}

// ---------------------------------------------------------------------------
// #2847: the charged Tea Sets and the owner-pool listener provenance
// ---------------------------------------------------------------------------
//
// Every digest below was printed by the oracle with the recipe in the comment
// block above `empty_belt_case`, in the same run that reproduced
// `EMPTY_BELT_DIGEST`. The per-case mutations are named on each test.

/// The fixture case with an empty belt plus one Tea Set whose saved
/// `GainEnergyInNextCombat` is `charged` (`None`: the property is absent).
///
/// Mutation: `save['players'][0]['relics'].append({'floor_added_to_deck': 1,
/// 'id': <relic>, 'props': {'bools': [{'name': 'GainEnergyInNextCombat',
/// 'value': <charged>}]}})`, the `props` key omitted for `None`.
fn with_tea_set(id: &str, charged: Option<bool>) -> Value {
    let mut case = empty_belt_case();
    let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": id});
    if let Some(charged) = charged {
        row["props"] = serde_json::json!({"bools": [
            {"name": "GainEnergyInNextCombat", "value": charged}]});
    }
    relic(&mut case, row);
    case
}

/// A charged `RELIC.VENERABLE_TEA_SET` grants its 2 energy on turn 1 and the
/// charge is spent (#2847).
///
/// Before the fix the opening never seeded the charge the save carries, so the
/// document came back at 3 energy: a well-formed, silently wrong answer.
///
/// The one field the Rust document deliberately differs from the oracle's on
/// is `tea_set`. Native clears `_gainEnergyInNextCombat` right after the grant
/// (`VenerableTeaSet/<AfterEnergyReset>d__11::MoveNext`, RVA `0x333bc4`:
/// `PlayerCmd::GainEnergy` at `IL_0059`, then `ldc.i4.0;
/// set_GainEnergyInNextCombat` at `IL_00b0`-`IL_00b2`, unconditionally once
/// the await completes), and `engine::relics::after_energy_reset` does the
/// same. Frozen Python keeps `tea_set` true for the whole fight and gates the
/// grant on `turn == 1` instead (frozen Python `begin_player_turn`, deleted #2827), so its post-opening
/// document says `tea_set: true` where native's relic is already spent, while
/// the same oracle clears the identically shaped Fake Tea Set
/// (`begin_player_turn`; witnessed below). Rust is the engine authority (#1282) and
/// follows the IL. So the pin is: Rust equals the oracle's document with
/// `tea_set` removed (`31437103…`), and the oracle's full digest (`79da0f5f…`)
/// differs from Rust's by exactly that key.
#[test]
fn a_charged_venerable_tea_set_grants_two_energy_and_is_spent() {
    let opening = open(&with_tea_set("RELIC.VENERABLE_TEA_SET", Some(true)))
        .expect("a charged Tea Set opens");
    let player = &opening.document.player;
    assert_eq!(player.get("energy"), Some(&Value::from(5)));
    assert_eq!(player.get("tea_set"), None, "the charge is spent on turn 1");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "fc149223752d7801e31c20b9d3bd07fef48c3c7a5bb37963cd5f233237a7f5c8",
        "the oracle's document with `tea_set` removed"
    );
    let mut with_python_flag = python_view(&opening.document);
    with_python_flag
        .player
        .insert("tea_set".to_string(), Value::Bool(true));
    assert_eq!(
        with_python_flag.differential_digest(),
        "1bf4a3e70efe541acb2c1620c1094d7002ee24fd5e09ed70f3729b6005f7bd69",
        "the oracle's full document differs by `tea_set` alone"
    );
}

/// An uncharged Tea Set is inert, as it was before.
#[test]
fn an_uncharged_venerable_tea_set_is_inert() {
    let opening = open(&with_tea_set("RELIC.VENERABLE_TEA_SET", Some(false)))
        .expect("an uncharged Tea Set opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "cfe45584c4e7e62cf2b9d32c0605413e8d6bc63d96be5169567426c95fcb81db"
    );
}

/// A charged `RELIC.FAKE_VENERABLE_TEA_SET` grants 1 and is spent. The oracle
/// clears this one too, so here the whole document matches.
/// `FakeVenerableTeaSet/<AfterEnergyReset>d__13::MoveNext` (`0x32497c`) has
/// the same shape: `GainEnergy` at `IL_0059`, `set_GainEnergyInNextCombat(false)`
/// at `IL_00b1`-`IL_00b2`. It was silently inert in the opening before #2847.
#[test]
fn a_charged_fake_tea_set_grants_one_energy_and_matches_the_oracle() {
    let opening = open(&with_tea_set("RELIC.FAKE_VENERABLE_TEA_SET", Some(true)))
        .expect("a charged Fake Tea Set opens");
    assert_eq!(opening.document.player.get("energy"), Some(&Value::from(4)));
    assert_eq!(opening.document.player.get("fake_tea_set_charged"), None);
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "d67fc5583bb2674d57c1e7fa2b85418a44f32ec403599deed599e8622c85fece"
    );
    let uncharged = open(&with_tea_set("RELIC.FAKE_VENERABLE_TEA_SET", Some(false)))
        .expect("an uncharged Fake Tea Set opens");
    assert_eq!(
        python_view(&uncharged.document).differential_digest(),
        "60cfc626f1155d950fb19ad51f96635c11ee1fd7dd23c48b17815856b68deb03"
    );
}

/// Either Tea Set with no saved charge refuses by its own name, as the oracle
/// does (frozen Python `start_combat`, deleted #2827; the Fake one's exact-bool gate too).
#[test]
fn an_undated_tea_set_refuses_by_its_own_name() {
    for relic in ["RELIC.VENERABLE_TEA_SET", "RELIC.FAKE_VENERABLE_TEA_SET"] {
        let refusal = open(&with_tea_set(relic, None)).unwrap_err();
        assert_eq!(refusal.class(), "tea_set_charge_undated");
        assert!(
            matches!(
                refusal,
                OpeningRefusal::TeaSetChargeUndated { relic: named } if named == relic
            ),
            "{refusal}"
        );
    }
}

/// The other two saved run-state relics the entry routes (#2847's sweep for
/// Tea-Set-shaped state): a spent `RELIC.LIZARD_TAIL` opened unspent, and a
/// `RELIC.PUMPKIN_CANDLE` owner could not open at all. Both now carry the
/// saved value.
///
/// Mutations: `relics.append({'floor_added_to_deck': 1, 'id':
/// 'RELIC.LIZARD_TAIL', 'props': {'bools': [{'name': 'WasUsed', 'value':
/// <used>}]}})`, and the same for `RELIC.PUMPKIN_CANDLE` with `{'ints':
/// [{'name': 'KindleCount', 'value': <n>}]}`; the absent rows omit `props`.
/// Oracle: *"LIZARD_TAIL WasUsed is not an exact saved bool: None"* and
/// *"PUMPKIN_CANDLE persistent counter is not an exact integer in >=0: None"*.
#[test]
fn saved_lizard_tail_and_pumpkin_candle_state_is_seeded_from_the_save() {
    for (id, props, digest) in [
        (
            "RELIC.LIZARD_TAIL",
            serde_json::json!({"bools": [{"name": "WasUsed", "value": true}]}),
            "30910d81ccaab8315b4813a2a36814f41b4aea14cd289aec61d8fbf0cf768c0e",
        ),
        (
            "RELIC.LIZARD_TAIL",
            serde_json::json!({"bools": [{"name": "WasUsed", "value": false}]}),
            "ab90d6a407dec1522fb74dcb31e2adceb83a1afce249f9a5b419164e04d4a404",
        ),
        (
            "RELIC.PUMPKIN_CANDLE",
            serde_json::json!({"ints": [{"name": "KindleCount", "value": 3}]}),
            "36e637f99274d7b05e99d3ab06a53f0edfc8b901ff3099f2c0246608f10d9407",
        ),
        (
            "RELIC.PUMPKIN_CANDLE",
            serde_json::json!({"ints": [{"name": "KindleCount", "value": 0}]}),
            "6da6a8fbdb829a1645491ee2acc745e74618492022cf5f56e59cfc7b215fa2a9",
        ),
    ] {
        let mut case = empty_belt_case();
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id, "props": props}),
        );
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{id} {props}: {refusal}"));
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{id} {props}"
        );
    }
    for id in ["RELIC.LIZARD_TAIL", "RELIC.PUMPKIN_CANDLE"] {
        let refusal = open(&with_relic(id)).unwrap_err();
        assert!(
            matches!(
                refusal,
                OpeningRefusal::RelicCounterNotExact { relic, .. } if relic == id
            ),
            "{refusal}"
        );
    }
}

/// `unlocked_epochs` for the listener-pool witnesses: two Defect epochs, so
/// the derived pools are **partial** (Hello World loses `BARRAGE`, Creative AI
/// loses `SMOKESTACK`) and a fully-unlocked fallback would be caught.
const TWO_DEFECT_EPOCHS: [&str; 2] = ["DEFECT1_EPOCH", "DEFECT2_EPOCH"];

/// The oracle's `combat_orbs` stream at counter 0 for the fixture seed, read
/// off its projected control document, so a save can record the stream
/// Creative AI's gate needs without changing any other byte.
fn with_orb_stream(mut case: Value) -> Value {
    case["save"]["rng"]["rngs"]["combat_orbs"] = serde_json::json!({
        "counter": 0,
        "s0": 16_452_943_454_101_452_638_u64,
        "s1": 5_525_124_908_612_069_843_u64,
        "s2": 10_373_153_506_651_793_454_u64,
        "s3": 1_658_981_437_511_799_834_u64,
    });
    case
}

/// The fixture case as a Defect deck holding `cards`, under `epochs`.
///
/// Mutation: `p['character_id'] = 'CHARACTER.DEFECT'`, each card
/// `p['deck'].insert(0, {'floor_added_to_deck': 1, 'id': 'CARD.' + card})` in
/// the order given, and `p['unlock_state']['unlocked_epochs'] = epochs`.
fn defect_with(cards: &[&str], epochs: &[&str]) -> Value {
    let mut case = empty_belt_case();
    case["save"]["players"][0]["character_id"] = Value::from("CHARACTER.DEFECT");
    for card in cards {
        deck_row(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": format!("CARD.{card}")}),
        );
    }
    case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = serde_json::json!(epochs);
    case
}

fn pool(document: &crate::canonical::CanonicalStateV2, field: &str) -> Vec<String> {
    document.player[field]
        .as_array()
        .unwrap_or_else(|| panic!("{field} is written"))
        .iter()
        .map(|id| id.as_str().expect("a card id").to_string())
        .collect()
}

/// Hello World's pool is written from the fight's own profile (#2847). The
/// four corpus rows that diverged on exactly this field
/// (`f38bb375c766e99c`, `f4ca0c5a5b106a68`, `ffc952a3c07213ae`,
/// `f10c37c16e49f633`) now match the oracle in the opening census.
#[test]
fn a_hello_world_deck_writes_its_profile_exact_owner_pool() {
    let opening = open(&defect_with(&["HELLO_WORLD"], &TWO_DEFECT_EPOCHS))
        .expect("a Hello World Defect deck opens");
    assert_eq!(
        pool(&opening.document, "hello_world_generation_pool"),
        [
            "BALL_LIGHTNING",
            "BEAM_CELL",
            "BOOST_AWAY",
            "CHARGE_BATTERY",
            "CLAW",
            "COLD_SNAP",
            "COMPILE_DRIVER",
            "COOLHEADED",
            "FOCUSED_STRIKE",
            "GO_FOR_THE_EYES",
            "GUNK_UP",
            "HOLOGRAM",
            "HOTFIX",
            "LEAP",
            "LIGHTNING_ROD",
            "MOMENTUM_STRIKE",
            "SWEEPING_BEAM",
            "UPROAR",
        ]
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "b301b6c8d28f0c33b5bbbf9b18c6f8542701aeb4642ef213a837272b8942fd8e"
    );
    // The control: the same Defect save without the card writes no pool.
    let plain = open(&defect_with(&[], &TWO_DEFECT_EPOCHS)).expect("the plain Defect opens");
    assert!(
        !plain
            .document
            .player
            .contains_key("hello_world_generation_pool")
    );
    assert_eq!(
        plain.document.differential_digest(),
        "2d0515c71e054de86f043c2ef85230fce63bcd1e609cca12b179e0f561a409cd"
    );
}

/// Creative AI's pool, alone and beside Hello World's.
#[test]
fn a_creative_ai_deck_writes_its_profile_exact_power_pool() {
    let opening = open(&with_orb_stream(defect_with(
        &["CREATIVE_AI"],
        &TWO_DEFECT_EPOCHS,
    )))
    .expect("a Creative AI Defect deck opens");
    assert_eq!(
        pool(&opening.document, "creative_ai_generation_pool"),
        [
            "BUFFER",
            "BULK_UP",
            "CAPACITOR",
            "CONSUMING_SHADOW",
            "COOLANT",
            "CREATIVE_AI",
            "DEFRAGMENT",
            "ECHO_FORM",
            "FERAL",
            "HAILSTORM",
            "ITERATION",
            "LOOP",
            "MACHINE_LEARNING",
            "SPINNER",
            "STORM",
            "SUBROUTINE",
            "THUNDER",
            "TRASH_TO_TREASURE",
        ]
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "934e225a4fc70a1abd7710263ee33ce25ee50f28a6d29853a42db50ad1ec6a0a"
    );
    let both = open(&with_orb_stream(defect_with(
        &["HELLO_WORLD", "CREATIVE_AI"],
        &TWO_DEFECT_EPOCHS,
    )))
    .expect("both listener cards open");
    assert_eq!(
        both.document.differential_digest(),
        "8a810fba924fb096adbb97daafff5b833c93439fe640ded77bafd836a0022523"
    );
}

/// The oracle's listener-card gates refuse here too, by name, rather than
/// opening a document without the pool (frozen Python `start_combat`, deleted #2827). Each row was measured refusing in the oracle:
/// *"... requires a recorded card-pool unlock profile"*, *"CombatCardGeneration
/// counter must be an exact non-negative integer for Hello World"* and
/// *"CombatOrbGeneration counter unknown for this fight"*. The oracle's fourth,
/// *"Hello World requires an explicit Defect owner"*, is retired (#3375):
/// only a fight with no character card pool at all refuses on the owner now.
#[test]
fn the_oracles_listener_card_gates_refuse_by_name() {
    for card in ["HELLO_WORLD", "CALL_OF_THE_VOID", "CREATIVE_AI"] {
        let mut ownerless = with_orb_stream(defect_with(&[card], &TWO_DEFECT_EPOCHS));
        ownerless["save"]["players"][0]
            .as_object_mut()
            .unwrap()
            .remove("character_id");
        assert_eq!(
            open(&ownerless).unwrap_err(),
            OpeningRefusal::ListenerPoolProvenance {
                source: card,
                requires: "an explicit character owner with a card pool",
            },
            "{card}"
        );
    }
    for card in ["HELLO_WORLD", "CREATIVE_AI"] {
        let refusal = open(&with_orb_stream(defect_with(&[card], &[]))).unwrap_err();
        assert!(
            matches!(
                refusal,
                OpeningRefusal::ListenerPoolProvenance {
                    source,
                    requires: "a recorded card-pool unlock profile",
                } if source == card
            ),
            "{refusal}"
        );
    }
    let mut no_generation = defect_with(&["HELLO_WORLD"], &TWO_DEFECT_EPOCHS);
    no_generation["save"]["rng"]["rngs"]
        .as_object_mut()
        .expect("the save's streams are an object")
        .remove("combat_card_generation");
    assert_eq!(
        open(&no_generation).unwrap_err(),
        OpeningRefusal::CombatStreamAbsent {
            stream: "combat_card_generation",
        }
    );
    assert_eq!(
        open(&defect_with(&["CREATIVE_AI"], &TWO_DEFECT_EPOCHS)).unwrap_err(),
        OpeningRefusal::CombatStreamAbsent {
            stream: "combat_orbs",
        }
    );
}

/// Call of the Void, the Necrobinder row of `OWNER_LISTENER_POOL_FIELDS`
/// (#2847 review): its pool, its control, and each of its four oracle gates.
///
/// Mutation: `p['character_id'] = 'CHARACTER.NECROBINDER'`,
/// `p['deck'].insert(0, {'floor_added_to_deck': 1, 'id':
/// 'CARD.CALL_OF_THE_VOID'})` (absent for the control),
/// `p['unlock_state']['unlocked_epochs'] = ['NECROBINDER1_EPOCH',
/// 'NECROBINDER2_EPOCH']`, and the `combat_orbs` stream of [`with_orb_stream`].
/// Oracle: pool `0e2d491d…` (72 cards), control `d46c357a…`, and the refusals
/// *"Call of the Void requires an explicit Necrobinder owner"*, *"... requires
/// a recorded card-pool unlock profile"*, *"CombatCardGeneration counter must
/// be an exact non-negative integer for Call of the Void"* and
/// *"CombatOrbGeneration counter unknown for this fight"*.
#[test]
fn a_call_of_the_void_deck_writes_its_owner_pool_and_refuses_by_name() {
    const EPOCHS: [&str; 2] = ["NECROBINDER1_EPOCH", "NECROBINDER2_EPOCH"];
    let necrobinder_with = |cards: &[&str], epochs: &[&str]| {
        let mut case = defect_with(cards, epochs);
        case["save"]["players"][0]["character_id"] = Value::from("CHARACTER.NECROBINDER");
        with_orb_stream(case)
    };
    let opening = open(&necrobinder_with(&["CALL_OF_THE_VOID"], &EPOCHS))
        .expect("a Call of the Void Necrobinder deck opens");
    let written = pool(&opening.document, "call_of_the_void_generation_pool");
    assert_eq!(written.len(), 72, "{written:?}");
    assert_eq!(written.first().map(String::as_str), Some("BLIGHT_STRIKE"));
    assert_eq!(written.last().map(String::as_str), Some("WISP"));
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "71eb9101761c057f57c5721b2e0977507f6469ba930006c294196a41c53ffdd9"
    );
    let plain = open(&necrobinder_with(&[], &EPOCHS)).expect("the plain Necrobinder opens");
    assert!(
        !plain
            .document
            .player
            .contains_key("call_of_the_void_generation_pool")
    );
    assert_eq!(
        plain.document.differential_digest(),
        "4924414ed81c4e0fbb18f62d8852b47f7614a65ca0f66c9619104b06f2811ab8"
    );

    // A Defect owner is no longer refused (#3375): the pool is the Defect's
    // own, pinned in `a_listener_card_owned_by_any_character_writes_its_owners_pool`.
    assert_eq!(
        open(&necrobinder_with(&["CALL_OF_THE_VOID"], &[])).unwrap_err(),
        OpeningRefusal::ListenerPoolProvenance {
            source: "CALL_OF_THE_VOID",
            requires: "a recorded card-pool unlock profile",
        }
    );
    for stream in ["combat_card_generation", "combat_orbs"] {
        let mut absent = necrobinder_with(&["CALL_OF_THE_VOID"], &EPOCHS);
        absent["save"]["rng"]["rngs"]
            .as_object_mut()
            .expect("the save's streams are an object")
            .remove(stream);
        assert_eq!(
            open(&absent).unwrap_err(),
            OpeningRefusal::CombatStreamAbsent { stream },
            "{stream}"
        );
    }
}

/// Hello World, Call of the Void and Creative AI in ANY character's deck
/// (#3375): each opens, writes its OWNER's pool under the recorded profile,
/// and the document round-trips through `HotBoundary` and `engine::admit`.
///
/// `CreativeAiPower/<BeforeHandDraw>d__4::MoveNext` RVA `0x338180` reads
/// `player.Character.CardPool` (IL_0044-IL_0055) under `player.UnlockState`
/// (IL_005a-IL_0060); `HelloWorldPower` `0x33bfd0` (IL_0062-IL_0091) and
/// `CallOfTheVoidPower` `0x336b08` (IL_0043-IL_0068) read the same. No body
/// names a character, so the frozen oracle's own-character owner gate was a
/// modeling limit, not native semantics. The pinned lengths are the owner
/// derivation under `TWO_DEFECT_EPOCHS`, which reveals no gating epoch of any
/// other character: an Ironclad's Creative AI pool is its Power rows minus
/// its epoch-gated ones.
#[test]
fn a_listener_card_owned_by_any_character_writes_its_owners_pool() {
    use crate::catalog::RewardPool;
    use crate::ids::PowerId;
    let owners = [
        ("CHARACTER.IRONCLAD", RewardPool::Ironclad),
        ("CHARACTER.SILENT", RewardPool::Silent),
        ("CHARACTER.DEFECT", RewardPool::Defect),
        ("CHARACTER.NECROBINDER", RewardPool::Necrobinder),
        ("CHARACTER.REGENT", RewardPool::Regent),
    ];
    let cards = [
        (
            "HELLO_WORLD",
            "hello_world_generation_pool",
            PowerId::HelloWorld,
        ),
        (
            "CALL_OF_THE_VOID",
            "call_of_the_void_generation_pool",
            PowerId::CallOfTheVoid,
        ),
        (
            "CREATIVE_AI",
            "creative_ai_generation_pool",
            PowerId::CreativeAi,
        ),
    ];
    let mut lengths = Vec::new();
    let mut engine_refusals: Vec<String> = Vec::new();
    for (character, owner) in owners {
        for (card, field, power) in cards {
            let mut case = with_orb_stream(defect_with(&[card], &TWO_DEFECT_EPOCHS));
            case["save"]["players"][0]["character_id"] = Value::from(character);
            let opening = open_with_reset_ledger(&case)
                .unwrap_or_else(|refusal| panic!("{character} {card} opens: {refusal}"));
            assert_eq!(
                opening.document.player["reward_card_pool"],
                Value::from(owner.as_str()),
                "{character}"
            );
            let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
                .unwrap_or_else(|refusal| panic!("{character} {card} catalog: {refusal}"));
            let expected: Vec<String> = catalog
                .owner_listener_pool(owner, power)
                .iter()
                .map(|id| id.as_str().to_string())
                .collect();
            assert!(!expected.is_empty(), "{character} {card}");
            if power == PowerId::CreativeAi {
                // The same one-type projection White Noise draws, whose
                // fully-unlocked rows are pinned as `ABUNDANCE_POWER_POOLS_V1101`.
                let white_noise = crate::steps::neutral::owner_type_generation_pool(
                    owner,
                    catalog.splash_unlock_epochs(),
                    crate::content_tables::CardType::Power,
                );
                assert_eq!(
                    catalog.owner_listener_pool(owner, power),
                    white_noise,
                    "{character}"
                );
            }
            assert_eq!(
                pool(&opening.document, field),
                expected,
                "{character} {card}"
            );
            for (other, other_field, _) in cards {
                if other != card {
                    assert!(
                        !opening.document.player.contains_key(other_field),
                        "{character} {card} writes no {other} pool"
                    );
                }
            }
            let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
                .unwrap_or_else(|refusal| panic!("{character} {card} admits: {refusal}"));
            if let Err(refusal) = crate::engine::admit(&opening.document, &state, &catalog) {
                engine_refusals.push(format!("{character} {card}: {refusal}"));
            }
            assert_eq!(
                crate::boundary::HotBoundary::to_canonical(&state, &catalog),
                opening.document,
                "{character} {card} round-trips"
            );
            lengths.push((character, card, expected.len()));
        }
    }
    assert_eq!(
        lengths,
        [
            ("CHARACTER.IRONCLAD", "HELLO_WORLD", 17),
            ("CHARACTER.IRONCLAD", "CALL_OF_THE_VOID", 69),
            ("CHARACTER.IRONCLAD", "CREATIVE_AI", 16),
            ("CHARACTER.SILENT", "HELLO_WORLD", 19),
            ("CHARACTER.SILENT", "CALL_OF_THE_VOID", 69),
            ("CHARACTER.SILENT", "CREATIVE_AI", 13),
            ("CHARACTER.DEFECT", "HELLO_WORLD", 18),
            ("CHARACTER.DEFECT", "CALL_OF_THE_VOID", 74),
            ("CHARACTER.DEFECT", "CREATIVE_AI", 18),
            ("CHARACTER.NECROBINDER", "HELLO_WORLD", 17),
            ("CHARACTER.NECROBINDER", "CALL_OF_THE_VOID", 69),
            ("CHARACTER.NECROBINDER", "CREATIVE_AI", 15),
            ("CHARACTER.REGENT", "HELLO_WORLD", 17),
            ("CHARACTER.REGENT", "CALL_OF_THE_VOID", 70),
            ("CHARACTER.REGENT", "CREATIVE_AI", 13),
        ]
    );
    // Until #3687 the Regent's two orb-reaching listeners refused here by
    // name, on the star/orb `AfterEnergyReset` ordering gate: the opened root
    // dropped the ledger, so it reloaded legacy-unknown. The opening now
    // emits the known-empty witness and all fifteen admit.
    assert_eq!(engine_refusals, Vec::<String>::new());
}

/// A saved Bone Tea charge reaches the opening (#2884, reached by #2827's
/// slot-7 freed fights).
///
/// The charge is `exact_finite_counter("RELIC.BONE_TEA", 1)`
/// (frozen Python `start_combat`, deleted #2827); the IL for the `0..=1` domain is on
/// `super::seeded_counters`. A charged copy upgrades the dealt Hand on turn
/// one and spends itself; a spent one does nothing; anything outside the
/// native domain refuses. Bellows beside it is admitted by both engines
/// (the oracle's only same-hook exception), in either acquisition order.
///
/// Digests printed by the oracle with the recipe above `empty_belt_case`,
/// appending `{'floor_added_to_deck': 1, 'id': 'RELIC.BONE_TEA', 'props':
/// {'ints': [{'name': 'CombatsLeft', 'value': N}]}}` (and, for the last two,
/// `{'floor_added_to_deck': 1, 'id': 'RELIC.BELLOWS'}` after or before it).
/// Before the seed the first case opened as `4b01ff0b…`, the spent-charge
/// document: the Hand upgrade was silently dropped.
#[test]
fn a_saved_bone_tea_charge_upgrades_the_turn_one_hand_like_the_oracle() {
    let bone_tea = |value: Option<i64>| {
        let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.BONE_TEA"});
        if let Some(value) = value {
            row["props"] = serde_json::json!({"ints": [{"name": "CombatsLeft", "value": value}]});
        }
        row
    };
    let bellows = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.BELLOWS"});
    for (label, rows, upgrade, digest) in [
        (
            "charged",
            vec![bone_tea(Some(1))],
            1,
            "f03bcde147f3c57a760538e247eb878748399dd691969c8a99718af8182943d4",
        ),
        (
            "spent",
            vec![bone_tea(Some(0))],
            0,
            "7e79097c0cced17738dfa42de1fd6aef00400ed988ffe56ac7930f97ad795e9c",
        ),
        (
            "Bellows then Bone Tea",
            vec![bellows.clone(), bone_tea(Some(1))],
            1,
            "97f8f66b86745fcb2a99f0b364dd7efd57c370e2b92e2051d5a96f1c08b0643c",
        ),
        (
            "Bone Tea then Bellows",
            vec![bone_tea(Some(1)), bellows.clone()],
            1,
            "fd44a523023f719ddf96e49876e094eea39be28279e0a4ca89dede00ba435865",
        ),
    ] {
        let mut case = empty_belt_case();
        for row in rows {
            relic(&mut case, row);
        }
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{label} opens: {refusal}"));
        let hand = &opening.document.piles["hand"];
        assert_eq!(hand.len(), 5, "{label}");
        assert!(
            hand.iter().all(|card| card.upgrade == upgrade),
            "{label}: every dealt Hand card at level {upgrade}"
        );
        assert_eq!(
            opening.document.player.get("bone_tea_combats_left"),
            Some(&Value::from(0)),
            "{label}: the charge is spent (or was already)"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{label}"
        );
    }
    // The oracle refuses all three: `BONE_TEA persistent counter is not an
    // exact integer in 0..1`.
    for value in [None, Some(2), Some(-1)] {
        let mut case = empty_belt_case();
        relic(&mut case, bone_tea(value));
        let refusal = open(&case).expect_err("an inexact Bone Tea charge refuses");
        assert_eq!(refusal.class(), "relic_counter_not_exact", "{value:?}");
        assert!(refusal.to_string().contains("BONE_TEA"), "{refusal}");
    }
}

/// Kaiser Crab's `SurroundedPower` facing is seeded at `0` (#2827).
///
/// `start_combat` writes `kaiser_facing = 0` for exactly the `(CRUSHER,
/// ROCKET)` roster (frozen Python, deleted #2827); the IL for the zero-default
/// `_facing` is at the seed in `super::pre_hook_document`. Before it the
/// opening left the field at its `-1` default for the owned roster. The
/// digests were printed by the oracle with the recipe above
/// `empty_belt_case`, `encounter_id` set to `ENCOUNTER.KAISER_CRAB_BOSS` and,
/// for the second, `node_type` set to `boss` (which also moves the reward
/// odds field).
#[test]
fn a_kaiser_crab_opening_seeds_the_surrounded_facing_like_the_oracle() {
    for (node_type, digest) in [
        (
            None,
            "7f86409df0d483c20e070ff98a358847fb46d0b83ea438ab34214f7d2d796e3e",
        ),
        (
            Some("boss"),
            "1b1d541e6af32e27348d86000a58ce143f4ad77308d298ddab9dd0246f313e9b",
        ),
    ] {
        let mut case = empty_belt_case();
        case["encounter_id"] = Value::from("ENCOUNTER.KAISER_CRAB_BOSS");
        if let Some(node_type) = node_type {
            case["node_type"] = Value::from(node_type);
        }
        let opening =
            open(&case).unwrap_or_else(|refusal| panic!("the Kaiser Crab case opens: {refusal}"));
        assert_eq!(
            monster_field(&opening.document, "kind"),
            vec![Value::from("CRUSHER"), Value::from("ROCKET")]
        );
        assert_eq!(
            opening.document.player.get("kaiser_facing"),
            Some(&Value::from(0))
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{node_type:?}"
        );
    }
    // And a roster without the pair keeps the elided `-1` default.
    let control = open(&empty_belt_case()).expect("the control opens");
    assert_eq!(control.document.player.get("kaiser_facing"), None);
}

// ---------------------------------------------------------------------------
// Physical-card uid allocation after the turn-one fixup (#2827)
// ---------------------------------------------------------------------------
//
// Digests printed by the oracle with the recipe above `empty_belt_case`, the
// named deck rows inserted at the FRONT of `save['players'][0]['deck']` (in
// the order listed) and the named relic rows appended to
// `save['players'][0]['relics']`. Every one of these decks is reordered by
// `_apply_turn_one_pile_fixups`, so on `main` before this change every one
// refused `card_identity_allocation_diverged`.

fn with_deck_front(rows: &[Value]) -> Value {
    let mut case = empty_belt_case();
    for row in rows.iter().rev() {
        deck_row(&mut case, row.clone());
    }
    case
}

fn deck_card(id: &str) -> Value {
    serde_json::json!({"floor_added_to_deck": 1, "id": format!("CARD.{id}")})
}

fn hand_ids_and_uids(document: &crate::canonical::CanonicalStateV2) -> Vec<(String, Option<u64>)> {
    document.piles["hand"]
        .iter()
        .map(|card| (card.id.clone(), card.uid))
        .collect()
}

/// One Innate card the shuffle left mid-pile: the oracle numbers the pile
/// AFTER the fixup moved it to the front.
///
/// Rows: `CARD.WRITHE`. The shuffle leaves Writhe (deck row 0) at pile
/// position 4; the fixup lifts it to the top, and the oracle's first
/// allocation — after the deal, since nothing earlier normalizes — gives it
/// uid 0. The pre-fixup stamping gave it 4 and refused.
#[test]
fn an_innate_card_the_shuffle_left_mid_pile_is_numbered_after_the_fixup() {
    let case = with_deck_front(&[deck_card("WRITHE")]);
    let built = pre_hook(&case).expect("the pre-hook opening builds");
    // v0.113.0 (#4181): the child-Rng UnstableShuffle leaves Writhe (deck row
    // 0) at shuffled position 3, not v0.111.0's 4; still mid-pile.
    assert_eq!(
        built.pile.iter().position(|row| *row == 0),
        Some(3),
        "the shuffle leaves Writhe mid-pile, so the fixup moves it"
    );
    assert_eq!(built.document.piles["draw"][0].id, "WRITHE");
    let opening = open(&case).expect("an Innate deck opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "d72d1ff14bd82c50de403e1876fe56f9dff73728481f0d8a7b5ba27c6c9ef576"
    );
    assert_eq!(
        hand_ids_and_uids(&opening.document)[0],
        ("WRITHE".to_string(), Some(0))
    );
}

/// Two Innate cards: the fixup reverses them onto the front, and the uids
/// follow that reversed order.
///
/// Rows: `CARD.WRITHE`, `CARD.BACKSTAB`. The oracle's hand opens
/// `BACKSTAB:0, WRITHE:1`; numbering by the Innate cards' shuffled order
/// instead would swap them.
#[test]
fn two_innate_cards_are_numbered_in_the_fixups_reversed_order() {
    let case = with_deck_front(&[deck_card("WRITHE"), deck_card("BACKSTAB")]);
    let opening = open(&case).expect("a two-Innate deck opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "812f2e99d41d072b4bda94ad9e7e3c791063edf7706df13bbb693e8bc095a5a7"
    );
    // v0.113.0 (#4181): the child-Rng shuffle leaves Backstab before Writhe,
    // so the reversed fixup heads the Hand with Writhe.
    assert_eq!(
        hand_ids_and_uids(&opening.document)[..2],
        [
            ("WRITHE".to_string(), Some(0)),
            ("BACKSTAB".to_string(), Some(1))
        ]
    );
}

/// #3178: a `ROYALLY_APPROVED` card is Innate (`RoyallyApproved::OnEnchant`
/// RVA `0xd62c9` IL_0007-0008 is `Card.AddKeyword(3)`), so the turn-one fixup
/// lifts it to the front, counts it in `innate_min_draw` and numbers it 0,
/// exactly as a canonical Innate row. Its bare twin stays where the shuffle
/// left it.
#[test]
fn a_royally_approved_card_is_lifted_by_the_turn_one_fixup() {
    let royal = with_deck_front(&[stone_row("ANGER", 0, Some(("ROYALLY_APPROVED", 1)))]);
    let built = pre_hook(&royal).expect("the pre-hook opening builds");
    let shuffled = built
        .pile
        .iter()
        .position(|row| *row == 0)
        .expect("deck row 0 is in the pile");
    assert_ne!(
        shuffled, 0,
        "the shuffle leaves it mid-pile, so the fixup moves it"
    );
    let top = &built.document.piles["draw"][0];
    assert_eq!(top.id, "ANGER");
    assert_eq!(
        top.enchantment,
        Some(serde_json::json!(["ROYALLY_APPROVED", 1]))
    );
    let opening = open(&royal).expect("a Royally Approved deck opens");
    assert_eq!(
        opening.document.player.get("innate_min_draw"),
        Some(&Value::from(1))
    );
    assert_eq!(
        hand_ids_and_uids(&opening.document)[0],
        ("ANGER".to_string(), Some(0))
    );

    let bare = with_deck_front(&[deck_card("ANGER")]);
    let built = pre_hook(&bare).expect("the bare control builds");
    assert_eq!(
        built.pile.iter().position(|row| *row == 0),
        Some(shuffled),
        "the enchantment does not move the shuffle"
    );
    assert_ne!(built.document.piles["draw"][0].id, "ANGER");
    let opening = open(&bare).expect("the bare control opens");
    assert_eq!(opening.document.player.get("innate_min_draw"), None);
}

/// A Ghost Seed owner is numbered over the SHUFFLED pile: its
/// `AfterRoomEntered` body allocates before the fixup, and the fixup then
/// carries the identified cards.
///
/// Rows: `CARD.WRITHE`; relic `RELIC.GHOST_SEED`. The oracle's hand opens
/// `WRITHE:4, STRIKE_IRONCLAD:0, …` — Writhe keeps its shuffled position as
/// its uid. The post-fixup numbering the Innate witnesses above use would
/// give it 0 here and still pass the prefix-draw check, which is why the
/// allocator relic decides the numbering rather than the check.
#[test]
fn a_ghost_seed_owner_keeps_the_shuffled_numbering_through_the_fixup() {
    let mut case = with_deck_front(&[deck_card("WRITHE")]);
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.GHOST_SEED"}),
    );
    let opening = open(&case).expect("Ghost Seed with an Innate deck opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "053f1f0793f8909309c1839115c1be5702b39e5bb27bb921cf0712f30b8cfc23"
    );
    // v0.113.0 (#4181): the child-Rng UnstableShuffle leaves Writhe (deck row
    // 0) at shuffled position 3, not v0.111.0's 4; still mid-pile.
    assert_eq!(
        hand_ids_and_uids(&opening.document)[..2],
        [
            ("WRITHE".to_string(), Some(3)),
            ("STRIKE_IRONCLAD".to_string(), Some(0))
        ]
    );
}

/// The post-fixup numbering is `0..n-1` over an Innate deck, and the Ghost
/// Seed numbering fails it at the moved card (`expected_identity_order`).
///
/// The oracle, for the record, with the Writhe row and Tea of Discourtesy:
/// with `CombatsLeft = 0` Tea allocates nothing and the hand opens
/// `WRITHE:0` (`a55a448c…`, witnessed through `build` by
/// `a_charged_tea_of_discourtesy_inserts_into_the_shuffled_pile`); with
/// `CombatsLeft = 1` it allocates over the shuffled pile and opens `WRITHE:4`
/// with two Dazed at uids 11 and 12 (`d5c4c1c5…`).
#[test]
fn the_post_fixup_order_refuses_a_ghost_seed_numbering() {
    use super::{check_card_identity_allocation, expected_identity_order};
    let case = with_deck_front(&[deck_card("WRITHE")]);
    let built = pre_hook(&case).expect("the pre-hook opening builds");
    let opened = open(&case).expect("the Innate deck opens").document;
    let strict: Vec<Option<u64>> = (0..11).map(Some).collect();
    assert_eq!(expected_identity_order(&built.document, None), strict);

    // The Ghost Seed numbering (shuffled positions carried through the fixup)
    // passes its own expectation and fails the strict one at position 0.
    let mut ghost = case.clone();
    relic(
        &mut ghost,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.GHOST_SEED"}),
    );
    let ghost_pre = pre_hook(&ghost).expect("the Ghost Seed pre-hook builds");
    let ghost_opened = open(&ghost).expect("Ghost Seed opens").document;
    let carried = expected_identity_order(&ghost_pre.document, None);
    // v0.113.0 (#4181): the child-Rng UnstableShuffle leaves Writhe (deck row
    // 0) at shuffled position 3, not v0.111.0's 4; still mid-pile.
    assert_eq!(carried[0], Some(3));
    assert_eq!(
        check_card_identity_allocation(&ghost_opened, &carried, 0),
        Ok(())
    );
    assert!(matches!(
        check_card_identity_allocation(&ghost_opened, &strict, 0),
        Err(OpeningRefusal::CardIdentityAllocationDiverged { detail })
            if detail.starts_with("hand + draw position 0 carries uid Some(3)")
    ));
    // And a document with more live cards than the deck (Tea's two Dazed)
    // refuses. Its `next_card_uid` (11) says two uids were allocated past a
    // nine-card deck, which the fresh-tail arm admits only as the Hand's tail
    // in allocation order (uids 9, 10); they are not, so that arm refuses.
    // With the allocator claiming none past the deck, the count arm does.
    assert!(matches!(
        check_card_identity_allocation(&opened, &strict[..9], 0),
        Err(OpeningRefusal::CardIdentityAllocationDiverged { detail })
            if detail.contains("not the hand's tail")
    ));
    let mut unallocated = opened.clone();
    unallocated
        .player
        .insert("next_card_uid".to_string(), Value::from(9));
    assert!(matches!(
        check_card_identity_allocation(&unallocated, &strict[..9], 0),
        Err(OpeningRefusal::CardIdentityAllocationDiverged { detail })
            if detail == "hand + draw holds 11 cards, the entering deck 9"
    ));
}

/// An `IMBUED` deck card is auto-played at turn one's AutoPre phase (#3381,
/// `engine::play::autoplay_imbued_turn_one`), and two refuse by name.
///
/// Rows: `CARD.DEFEND_IRONCLAD` with `{'id': 'ENCHANTMENT.IMBUED',
/// 'amount': 1}`. The frozen oracle played it (`b8a7ef53…`: `block` 5, the
/// Defend in the discard pile, `card_plays_finished_combat` 1), and so does
/// this opening, with the oracle's digest prefix. The played Defend leaves
/// `hand ++ draw`, which the uid allocation check allows for exactly that
/// card. The opened root admits: its Imbued listener has run, so the
/// enchantment is inert (`engine::play::imbued_identity_is_inert`).
#[test]
fn an_imbued_deck_card_is_auto_played_on_turn_one() {
    let imbued_defend = serde_json::json!({
        "floor_added_to_deck": 1, "id": "CARD.DEFEND_IRONCLAD",
        "enchantment": {"id": "ENCHANTMENT.IMBUED", "amount": 1}});
    let case = with_deck_front(std::slice::from_ref(&imbued_defend));
    let opening = open(&case).unwrap_or_else(|refusal| panic!("opens: {refusal}"));
    let document = &opening.document;
    assert_eq!(document.player.get("block"), Some(&Value::from(5)));
    let discard: Vec<_> = document.piles["discard"]
        .iter()
        .map(|card| (card.id.as_str(), card.enchantment.is_some()))
        .collect();
    assert_eq!(discard, [("DEFEND_IRONCLAD", true)]);
    // v0.113.0 (#4181): Rust-derived, the oracle's `b8a7ef53…` document
    // moved only by `game_build` and the child-Rng shuffle's deal.
    assert!(
        python_view(document)
            .differential_digest()
            .starts_with("95cbabde"),
        "{}",
        python_view(document).differential_digest()
    );
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document).unwrap();
    let state = crate::boundary::HotBoundary::from_canonical(document, &catalog).unwrap();
    crate::engine::admit(document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("the post-AutoPre root admits: {refusal}"));

    // #3392: native's opening checksum precedes `RunAutoPrePlayPhase`
    // (`CombatManager/<StartTurn>d__100` RVA `0x3f781c` IL_096f, then
    // IL_0b1e). A recording opening reports that state: the Imbued Defend not
    // yet played, the root itself unchanged.
    let recording = OpeningOptions {
        record_native_checkpoints: true,
        ..OpeningOptions::default()
    };
    let recorded = build_opening(&entry_facts(&case), &recording)
        .unwrap_or_else(|refusal| panic!("opens: {refusal}"));
    assert_eq!(
        recorded.document,
        open_with_reset_ledger(&case).expect("opens").document
    );
    assert!(opening.native_checkpoints.is_none(), "recording is opt-in");
    let checkpoints = recorded.native_checkpoints.expect("recorded");
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(
        checkpoints[0].kind,
        crate::engine::native_checkpoint::NativeCheckpointKind::AfterPlayerTurnStart
    );
    let before = checkpoints[0].state.as_ref().expect("projects");
    assert_ne!(before.player.get("block"), Some(&Value::from(5)));
    assert!(before.piles.get("discard").is_none_or(Vec::is_empty));
    let unplayed = ["hand", "draw"]
        .into_iter()
        .filter_map(|pile| before.piles.get(pile))
        .flatten()
        .filter(|card| card.id == "DEFEND_IRONCLAD" && card.enchantment.is_some())
        .count();
    assert_eq!(unplayed, 1, "the Imbued Defend is still in hand ++ draw");

    // With no AutoPre work the checkpoint is the root's own state.
    let plain = build_opening(&entry_facts(&empty_belt_case()), &recording)
        .unwrap_or_else(|refusal| panic!("opens: {refusal}"));
    let checkpoints = plain.native_checkpoints.as_ref().expect("recorded");
    assert_eq!(checkpoints.len(), 1);
    let before = checkpoints[0].state.as_ref().expect("projects");
    assert_eq!(before.piles, plain.document.piles);
    assert_eq!(before.rng, plain.document.rng);

    // Two `IMBUED` copies both auto-play on turn one in native `AllPiles` order.
    let two = with_deck_front(&[imbued_defend.clone(), imbued_defend]);
    let opened_two = open(&two).unwrap_or_else(|refusal| panic!("two Imbued opens: {refusal}"));
    assert_eq!(
        opened_two.document.player.get("block"),
        Some(&Value::from(10))
    );
    assert_eq!(
        opened_two.document.player.get("card_plays_finished_combat"),
        Some(&Value::from(2))
    );
    let discard_imbued = opened_two.document.piles["discard"]
        .iter()
        .filter(|card| card.id == "DEFEND_IRONCLAD")
        .count();
    assert_eq!(discard_imbued, 2);
}

#[test]
fn an_imbued_x_cost_targeted_skill_auto_plays_on_turn_one_and_beside_toolbox() {
    let imbued_malaise = serde_json::json!({
        "floor_added_to_deck": 1, "id": "CARD.MALAISE",
        "enchantment": {"id": "ENCHANTMENT.IMBUED", "amount": 1}});
    let case = with_deck_front(std::slice::from_ref(&imbued_malaise));
    let opening = open(&case).unwrap_or_else(|refusal| panic!("Imbued Malaise opens: {refusal}"));
    let document = &opening.document;
    let exhaust: Vec<_> = document.piles["exhaust"]
        .iter()
        .map(|card| (card.id.as_str(), card.enchantment.is_some()))
        .collect();
    assert_eq!(exhaust, [("MALAISE", true)]);
    // AutoPlay captures live energy (3) without spending it and rolls an enemy target.
    let target_debuffed = document.monsters.iter().any(|monster| {
        monster.get("weak") == Some(&Value::from(3))
            && monster.get("strength") == Some(&Value::from(-3))
    });
    assert!(
        target_debuffed,
        "Imbued Malaise must apply Weak(3) and Strength(-3) to a random hittable enemy: {:?}",
        document.monsters
    );
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document).unwrap();
    let state = crate::boundary::HotBoundary::from_canonical(document, &catalog).unwrap();
    assert_eq!(state.energy, 3);
    crate::engine::admit(document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("Imbued Malaise post-AutoPre root admits: {refusal}"));

    // Beside Toolbox, turn-one opening pauses before AutoPre; the parked root
    // admits (Imbued is inert until AutoPre runs on resume), and answering
    // Toolbox runs Imbued Malaise synchronously in AutoPre.
    let with_toolbox = imbued_case("MALAISE", 0, &["RELIC.TOOLBOX"]);
    let parked_opening = open_with_reset_ledger(&with_toolbox)
        .unwrap_or_else(|refusal| panic!("Imbued Malaise beside Toolbox opens: {refusal}"));
    let parked_doc = &parked_opening.document;
    assert!(parked_doc.player.contains_key("pending"));
    let parked_catalog = crate::boundary::HotBoundary::catalog_from_canonical(parked_doc).unwrap();
    let parked_state =
        crate::boundary::HotBoundary::from_canonical(parked_doc, &parked_catalog).unwrap();
    crate::engine::admit(parked_doc, &parked_state, &parked_catalog)
        .unwrap_or_else(|refusal| panic!("Imbued Malaise beside Toolbox admits: {refusal}"));
    let actions = crate::engine::legal_actions(&parked_state, &parked_catalog);
    assert!(!actions.is_empty());
    let resumed = crate::engine::apply_action(&parked_state, &parked_catalog, &actions[0])
        .unwrap_or_else(|refusal| panic!("Toolbox answer resumes Imbued Malaise: {refusal}"))
        .state;
    assert!(resumed.pending.is_none());
    let resumed_doc = crate::boundary::HotBoundary::to_canonical(&resumed, &parked_catalog);
    assert!(
        resumed_doc
            .piles
            .get("exhaust")
            .is_some_and(|pile| pile.iter().any(|card| card.id == "MALAISE"))
    );
}

#[test]
fn an_imbued_card_generating_or_reshuffling_skill_passes_allocation_check() {
    use super::{check_card_identity_allocation, expected_identity_order};

    // Card-generating (Discard: Boost Away; Draw: Glimpse Beyond), reshuffling
    // (Reboot), and return-to-Hand (Particle Wall) Imbued Skills all run their
    // bodies during turn-one AutoPre and must pass uid-allocation validation
    // and admit cleanly.
    for card_id in [
        "BOOST_AWAY",
        "OVERCLOCK",
        "GLIMPSE_BEYOND",
        "REBOOT",
        "PARTICLE_WALL",
    ] {
        let case = imbued_case(card_id, 0, &[]);
        let opening = open_with_reset_ledger(&case)
            .unwrap_or_else(|refusal| panic!("Imbued {card_id} opens: {refusal}"));
        let doc = &opening.document;
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(doc).unwrap();
        let state = crate::boundary::HotBoundary::from_canonical(doc, &catalog).unwrap();
        crate::engine::admit(doc, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("Imbued {card_id} admits: {refusal}"));
    }

    // Tampering with a duplicate fresh uid in Draw after an Imbued Skill's
    // AutoPre still refuses.
    let case = imbued_case("GLIMPSE_BEYOND", 0, &[]);
    let built = pre_hook(&case).expect("pre-hook builds");
    let expected = expected_identity_order(&built.document, None);
    let mut tampered = open_with_reset_ledger(&case)
        .expect("Imbued Glimpse Beyond opens")
        .document;
    let fresh = tampered
        .piles
        .get("draw")
        .unwrap()
        .iter()
        .find(|card| card.uid.is_some_and(|uid| uid >= expected.len() as u64))
        .expect("Glimpse Beyond inserts fresh Souls into Draw")
        .clone();
    tampered.piles.get_mut("draw").unwrap().push(fresh);
    assert!(matches!(
        check_card_identity_allocation(&tampered, &expected, 0u64),
        Err(OpeningRefusal::CardIdentityAllocationDiverged { detail })
            if detail.contains("appears twice in hand + draw")
    ));
}

/// The fixture case as `character`'s deck holding `cards`, under the corpus's
/// own Necrobinder profile: every epoch this build declares except
/// `DEFECT7_EPOCH`, which is what all 24 corpus fights this slice freed carry.
///
/// Mutation: `p['character_id'] = character`, each card
/// `p['deck'].insert(0, {'floor_added_to_deck': 1, 'id': 'CARD.' + card})` in
/// the order given, and `p['unlock_state']['unlocked_epochs'] = ['EPOCH.' + e
/// for e in UNLOCK_EPOCH_UNIVERSE_V1101 if e != 'DEFECT7_EPOCH']`. The belt is
/// the fixture's own two-slot one, which this profile's potion pool admits.
fn owner_deck_with(character: &str, cards: &[&str]) -> Value {
    let mut case = with_orb_stream(case());
    case["save"]["players"][0]["character_id"] = Value::from(character);
    for card in cards {
        deck_row(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": format!("CARD.{card}")}),
        );
    }
    case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = Value::Array(
        crate::content_tables::UNLOCK_EPOCH_UNIVERSE_V1101
            .iter()
            .filter(|epoch| **epoch != "DEFECT7_EPOCH")
            .map(|epoch| Value::from(format!("EPOCH.{epoch}")))
            .collect(),
    );
    case
}

/// The Necrobinder owner-pool generators open and match the oracle (#2827).
///
/// Jackpot and Discovery draw from their owner's `CharacterCardPool`
/// (`Jackpot/<OnPlay>d__3::MoveNext` RVA `0x3a80d4`,
/// `Discovery/<OnPlay>d__4::MoveNext` RVA `0x399254` IL_0043..IL_0063), and
/// nothing about that pool is written into the combat-entry document: the
/// oracle's entry gates (frozen Python `start_combat`, deleted #2827) only decide whether the
/// fight roots, and its `entropy_card_pool` stays `None` for every owner but
/// Ironclad and Regent (`start_combat`). So the opening's only
/// Necrobinder question is the gate, and each document below is the oracle's
/// byte for byte. Digests printed by the oracle with the recipe above
/// `empty_belt_case`, starting from `case` rather than the empty-belt variant
/// and applying [`owner_deck_with`]'s mutation. Before this slice the three
/// generator decks refused as `generation_pool_unmodeled`; the plain deck is
/// the control.
#[test]
fn necrobinder_owner_pool_generators_open_and_match_the_oracle() {
    for (cards, digest) in [
        (
            &[][..],
            "e3b24059f31fe4cf46cf7366ee4237af7b9425574a9fb17adbd3ddb1e9745911",
        ),
        (
            &["JACKPOT"][..],
            "617b997a6a54e722b7d6f8b0b5646f9b3b4e5a81368c42efe8e644cb38e3f803",
        ),
        (
            &["DISCOVERY"][..],
            "b555cdf859b69f7f641f8bbf0b7216ae349b395b7746666fe6204c5cc6a2557c",
        ),
        (
            &["JACKPOT", "DISCOVERY"][..],
            "5dbf421410e04807c10925b644746fa3d81a72558f64da22593837c67bc481ce",
        ),
    ] {
        let opening = open(&owner_deck_with("CHARACTER.NECROBINDER", cards))
            .unwrap_or_else(|refusal| panic!("{cards:?} opens: {refusal}"));
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{cards:?}"
        );
        assert_eq!(
            opening.document.player.get("reward_card_pool"),
            Some(&Value::from("Necrobinder")),
            "{cards:?}"
        );
        // The oracle writes no Entropy owner provenance for a Necrobinder.
        assert!(
            !opening.document.player.contains_key("entropy_card_pool"),
            "{cards:?}"
        );
    }
}

/// What the Necrobinder slice deliberately does NOT widen, each pinned.
///
/// * The profile gate is reachable for a Necrobinder owner. Since #3336 it
///   refuses only an UNRECORDED profile: a partial one opens, because the
///   engine draws the Necrobinder pool that profile derives. The oracle
///   refused this partial profile on the Ironclad 2/5/7 epochs (*"Jackpot
///   requires the explicitly fully-unlocked owner card pool"*, frozen Python
///   `start_combat`, deleted #2827), which cannot move a Necrobinder row.
/// * Infernal Blade is no longer one of them (#3816): the oracle's
///   *"INFERNAL_BLADE requires an explicit Ironclad owner"* (`start_combat`)
///   is gone, and
///   `a_foreign_owners_infernal_blade_opens_on_a_recorded_profile` pins what
///   replaced it.
/// * Silent and Defect joined `MODELED_GENERATION_CHARACTERS` in #2827 item B;
///   `silent_and_defect_generators_open_and_match_the_oracle` is their parity
///   witness.
#[test]
fn the_necrobinder_slice_keeps_its_remaining_gates() {
    let mut partial = with_hidden_epochs(
        owner_deck_with("CHARACTER.NECROBINDER", &["JACKPOT"]),
        &["IRONCLAD7_EPOCH", "NECROBINDER7_EPOCH"],
    );
    open(&partial).expect("a recorded partial profile opens (#3336)");
    partial["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = serde_json::json!([]);
    let refusal = open(&partial).expect_err("an unrecorded profile refuses");
    assert_eq!(refusal.class(), "generation_pool_partial_unlock");
    assert!(refusal.to_string().contains("JACKPOT"), "{refusal}");
}

/// #3816: Infernal Blade in another character's deck opens. Native names no
/// character (`InfernalBlade/<OnPlay>d__3::MoveNext` RVA `0x3a7164` reads
/// `Owner.Character.CardPool` at IL_0021-IL_0031 and `Owner.UnlockState` at
/// IL_0037-IL_003c), and the engine body draws that owner's Attack pool under
/// the recorded profile, so the opening asks for a recorded profile and
/// nothing else: a partial one opens (`owner_deck_with` hides
/// `DEFECT7_EPOCH`), an unrecorded one refuses naming the card. The Ironclad
/// gate is `infernal_blade_alone_still_needs_the_ironclad_pool_revealed`,
/// unchanged. A character with no modeled pool still refuses as unmodeled.
#[test]
fn a_foreign_owners_infernal_blade_opens_on_a_recorded_profile() {
    for character in [
        "CHARACTER.DEFECT",
        "CHARACTER.NECROBINDER",
        "CHARACTER.SILENT",
        "CHARACTER.REGENT",
    ] {
        let case = owner_deck_with(character, &["INFERNAL_BLADE"]);
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{character}: {refusal}"));
        assert_eq!(
            opening.document.player.get("entropy_card_pool"),
            (character == "CHARACTER.REGENT")
                .then(|| Value::from("regent"))
                .as_ref(),
            "{character}"
        );
        let catalog =
            crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
        let state =
            crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
        let owner = state
            .reward_card_pool
            .expect("the opening writes the owner");
        assert_ne!(owner, crate::catalog::RewardPool::Ironclad);
        let pool = catalog.infernal_blade_attack_pool(owner);
        assert_eq!(pool, catalog.crossbow_attack_pool(owner), "{character}");
        for id in pool {
            assert!(
                catalog.is_reachable(crate::catalog::CardIdentity {
                    id,
                    upgrade: 0,
                    enchantment: None,
                }),
                "{character} {id:?}"
            );
        }
        let refused = crate::engine::admit(&opening.document, &state, &catalog)
            .err()
            .map(|refusal| refusal.to_string())
            .unwrap_or_default();
        assert!(
            !refused.contains("infernal blade"),
            "{character}: {refused}"
        );

        let mut unrecorded = case.clone();
        unrecorded["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = serde_json::json!([]);
        match open(&unrecorded) {
            Err(OpeningRefusal::GenerationPoolPartialUnlock { source, .. }) => {
                assert_eq!(source, "INFERNAL_BLADE", "{character}");
            }
            other => panic!("{character}: {other:?}"),
        }
    }
    assert_eq!(
        open(&owner_deck_with("CHARACTER.WATCHER", &["INFERNAL_BLADE"])).unwrap_err(),
        OpeningRefusal::GenerationPoolUnmodeled {
            source: "INFERNAL_BLADE".to_string(),
            character: "CHARACTER.WATCHER".to_string(),
        }
    );
}

/// The opened Necrobinder document is ADMITTED by the solver (#2946; this pin
/// flipped when it landed).
///
/// Before #2946 the engine's Jackpot, Discovery and Calamity provenance
/// required `entropy_card_pool == reward_card_pool` and every card-pool gating
/// epoch of all six pools. The Necrobinder document carries neither — the
/// opening writes no Entropy owner for a Necrobinder, and every freed corpus
/// fight lacks `DEFECT7_EPOCH` — so each refused by name. Native reads only the
/// owner's pool through `GetUnlockedCards(Owner.UnlockState, ..)`
/// (`Jackpot/<OnPlay>d__3::MoveNext` `0x3a80d4` IL_010b,
/// `Discovery/<OnPlay>d__4::MoveNext` `0x399254` IL_0063,
/// `CalamityPower/<AfterCardPlayed>d__7::MoveNext` `0x3368bc` IL_0089), so a
/// recorded profile is the whole provenance
/// (`engine::cards::owner_pool_generation_provenance_is_exact`).
///
/// Jack of All Trades was the refusal control until the Colorless half of
/// #2560: it reads the COLORLESS pool (`JackOfAllTrades/<OnPlay>d__6::MoveNext`
/// `0x3a7ecc` IL_0026-IL_0046), and its body now shuffles
/// `Catalog::jack_of_all_trades_pool` under the recorded profile, so it admits
/// too. The refusal half is `an_unrecorded_profile_still_refuses_the_owner_pool_generators_by_name`.
#[test]
fn an_opened_necrobinder_generator_deck_is_admitted_on_its_recorded_profile() {
    for card in ["JACKPOT", "DISCOVERY", "CALAMITY", "JACK_OF_ALL_TRADES"] {
        let opening = open(&owner_deck_with("CHARACTER.NECROBINDER", &[card])).expect("opens");
        assert!(!opening.document.player.contains_key("entropy_card_pool"));
        let catalog =
            crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
        let state =
            crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
        assert!(
            catalog.splash_unlock_epochs().is_some(),
            "{card}: the profile is partial"
        );
        assert!(!state.fully_unlocked_card_pool_epochs, "{card}");
        crate::engine::admit(&opening.document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("{card}: {refusal}"));
    }
}

/// The Necrobinder Jack of All Trades and Calamity documents open and match
/// the oracle (#2947 review); since #2946 Calamity also admits.
///
/// `MODELED_GENERATION_CHARACTERS` gates every id in
/// `OWNER_POOL_GENERATION_CARDS`, not only Jackpot and Discovery, so admitting
/// Necrobinder also opens Jack of All Trades and Calamity for that owner. Both
/// documents are the oracle's byte for byte (digests printed by the oracle
/// with [`owner_deck_with`]'s mutation, as in the test above). Calamity reads
/// the owner's pool and admits on the recorded profile; Jack of All Trades
/// reads the Colorless pool and, since the Colorless half of #2560, admits on
/// it as well. Splash is deliberately
/// not pinned here: the oracle refuses it for every owner on this fixture
/// (`CombatOrbGeneration counter unknown`) while the Rust opening roots
/// Ironclad, Regent and Necrobinder alike, the pre-existing absent-stream gap
/// tracked as #2931.
#[test]
fn necrobinder_jack_and_calamity_open_and_match_the_oracle() {
    for (card, digest, missing) in [
        (
            "JACK_OF_ALL_TRADES",
            "edb72782aaab0a4b8fd1e736047971350cad17939cd0c61c5030c26cec9bfcb6",
            None::<&str>,
        ),
        (
            "CALAMITY",
            "0753835d9c83433959cf4f6fd1b687030b50400098471558e84f8271bfb91663",
            None,
        ),
    ] {
        let opening = open(&owner_deck_with("CHARACTER.NECROBINDER", &[card]))
            .unwrap_or_else(|refusal| panic!("{card} opens: {refusal}"));
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{card}"
        );
        let catalog =
            crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
        let state =
            crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
        let admitted = crate::engine::admit(&opening.document, &state, &catalog);
        match missing {
            Some(missing) => {
                let refusal = admitted.expect_err("the Colorless list is still frozen");
                assert!(
                    format!("{refusal:?}").contains(missing),
                    "{card}: {refusal:?}"
                );
            }
            None => {
                admitted.unwrap_or_else(|refusal| panic!("{card}: {refusal}"));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Turn-1 intents rolled during combat setup (#2827)
// ---------------------------------------------------------------------------
//
// Digests printed by the oracle with the recipe above `empty_belt_case`,
// `encounter_id` set as named. The `advanced` rows also replace
// `save['rng']['rngs']['monster_ai']` with the stream one draw on, as
// `sts2_rng.RunRngSet('ZPJHU3WSH2', {'MonsterAi': 1}, build='v0.111.0')`
// prints it: the fixture's counter-0 stream draws `NextFloat(2.0f)` =
// 0.8636 (the first branch) and the counter-1 stream 1.6497 (the second),
// so the two rows reach both arms of every kind's roll. On `main` before
// this change every one refused `initial_random_ai_not_modeled`.

/// The fixture's `MonsterAi` stream advanced to counter 1.
fn monster_ai_at_counter_one(case: &mut Value) {
    case["save"]["rng"]["rngs"]["monster_ai"] = serde_json::json!({
        "counter": 1,
        "s0": 2_980_984_770_716_981_116_u64,
        "s1": 6_782_460_650_723_619_195_u64,
        "s2": 4_327_062_275_640_979_698_u64,
        "s3": 9_861_800_941_660_424_172_u64,
    });
}

fn ai_counter(document: &crate::canonical::CanonicalStateV2) -> u64 {
    document.rng["ai"].counter
}

#[test]
fn the_advanced_monster_ai_stream_alone_moves_no_intent() {
    // The control for the mutation: Toadpoles roll nothing at setup, so the
    // counter-1 stream reaches the document untouched.
    let mut case = empty_belt_case();
    monster_ai_at_counter_one(&mut case);
    let opening = open(&case).expect("the counter-1 control opens");
    assert_eq!(ai_counter(&opening.document), 1);
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "d75675f29cf700b68e5c04fe99db58a0412da26010f871878d85cb56439dfa90"
    );
}

/// One row per INITIAL-RAND kind and stream position: the encounter, whether
/// the stream is advanced, the rolled creature's roster index, the move it
/// rolls, and the oracle's digest.
const INITIAL_RANDOM_AI_WITNESSES: [(&str, bool, usize, &str, &str); 8] = [
    (
        "ENCOUNTER.SLIMES_WEAK",
        false,
        0,
        "TACKLE_MOVE",
        "293afe1a27abaa349fde9274ce7379e5a7f01fdddbd5d209f84db6b05b3d5dbb",
    ),
    (
        "ENCOUNTER.SLIMES_WEAK",
        true,
        0,
        "GOOP_MOVE",
        "f8a9256614d14941dbf3eefcc143aafa8e0b7c2d40ab458def96e30364a04948",
    ),
    (
        "ENCOUNTER.EXOSKELETONS_NORMAL",
        false,
        3,
        "SKITTER_MOVE",
        "807582a7466e6d7df622afdd36fef08d230a0aba49637562d3662e39107685b4",
    ),
    (
        "ENCOUNTER.EXOSKELETONS_NORMAL",
        true,
        3,
        "MANDIBLES_MOVE",
        "a3b50b727229b18d412a42bb3a3328365686477fa56062acdd6bd59292a01880",
    ),
    (
        "ENCOUNTER.FLYCONID_NORMAL",
        false,
        1,
        "FRAIL_SPORES_MOVE",
        "0669d836db39259f576e39504e9b2fd4934f9116ca1c5f74e75a13655175f4fe",
    ),
    (
        "ENCOUNTER.FLYCONID_NORMAL",
        true,
        1,
        "SMASH_MOVE",
        "49ce08f19537db242db35b84571c42aa5af246e171af3c9bd69f1273f5e5f83b",
    ),
    (
        "ENCOUNTER.FABRICATOR_NORMAL",
        false,
        0,
        "FABRICATE_MOVE",
        "6824900224773df6077c096163c91ca1399d6d2545e2bacf70ae4ac631775080",
    ),
    (
        "ENCOUNTER.FABRICATOR_NORMAL",
        true,
        0,
        "FABRICATING_STRIKE_MOVE",
        "f87eb951c77b0379dd238206cc747b4a1a27f2f93a5e00129f885366517a9801",
    ),
];

#[test]
fn each_initial_random_ai_kind_rolls_its_turn_one_intent_like_the_oracle() {
    for (encounter, advanced, index, rolled, digest) in INITIAL_RANDOM_AI_WITNESSES {
        let mut case = empty_belt_case();
        case["encounter_id"] = Value::from(encounter);
        if advanced {
            monster_ai_at_counter_one(&mut case);
        }
        let opening = open(&case)
            .unwrap_or_else(|refusal| panic!("{encounter} (advanced {advanced}) opens: {refusal}"));
        let monster = &opening.document.monsters[index];
        assert_eq!(
            monster.get("next_move"),
            Some(&Value::from(rolled)),
            "{encounter}"
        );
        assert_eq!(
            monster.get("move_log"),
            Some(&serde_json::json!([rolled])),
            "{encounter}"
        );
        // Exactly one `MonsterAi` draw, whichever position it started at.
        assert_eq!(
            ai_counter(&opening.document),
            if advanced { 2 } else { 1 },
            "{encounter}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{encounter} (advanced {advanced})"
        );
    }
}

/// Two enrolled creatures roll in roster order off one shared stream.
///
/// No registered roster holds two, so this drives the roll directly. The
/// draws are the fixture stream's first two `NextFloat(2.0f)` values as
/// `sts2_rng` prints them (0.8636, 1.6497): the first creature takes its
/// first branch and the second its second, and the stream ends at counter 2.
#[test]
fn two_initial_random_ai_creatures_roll_in_roster_order_off_one_stream() {
    use crate::encounters::MonsterSpec;
    use crate::ids::MonsterKind;
    let pre = pre_hook(&empty_belt_case()).expect("the control pre-hook builds");
    let mut rng = pre.rng.clone();
    assert_eq!(rng["ai"].counter, 0);
    let mut monsters = vec![
        MonsterSpec::new(MonsterKind::LeafSlimeS, 12),
        MonsterSpec::new(MonsterKind::TwigSlimeS, 8).slot(1),
        MonsterSpec::new(MonsterKind::LeafSlimeS, 13).slot(2),
    ];
    super::roll_initial_random_ai(&mut monsters, &mut rng).expect("both roll");
    assert_eq!(monsters[0].next_move, "TACKLE_MOVE");
    assert_eq!(monsters[0].move_log, &["TACKLE_MOVE"]);
    assert_eq!(monsters[1].next_move, "");
    assert_eq!(monsters[2].next_move, "GOOP_MOVE");
    assert_eq!(monsters[2].move_log, &["GOOP_MOVE"]);
    assert_eq!(rng["ai"].counter, 2);
}

/// Every refusal the roll keeps, and the stream left untouched by each.
///
/// A non-empty entering state is outside the empty-log weight reading, and a
/// Fabricator beside three more living enemies would take the DISINTEGRATE
/// follow (`get_CanFabricate` `0xb3d2c`), which no corpus roster reaches. A
/// dead creature is not enrolled at all, as `_initialize_random_ai` filters
/// `m.hp > 0`, and an Exoskeleton outside slot 3 is not either.
#[test]
fn the_initial_random_ai_roll_refuses_outside_its_exact_domain() {
    use crate::encounters::MonsterSpec;
    use crate::ids::MonsterKind;
    let pre = pre_hook(&empty_belt_case()).expect("the control pre-hook builds");
    let refusal = |kind: &'static str| OpeningRefusal::InitialRandomAiNotModeled { kind };

    let mut rng = pre.rng.clone();
    let mut entered = vec![
        MonsterSpec::new(MonsterKind::Flyconid, 50).opening_move("SMASH_MOVE", &["SMASH_MOVE"]),
    ];
    assert_eq!(
        super::roll_initial_random_ai(&mut entered, &mut rng),
        Err(refusal("FLYCONID"))
    );
    assert_eq!(rng, pre.rng);

    let mut crowded = vec![
        MonsterSpec::new(MonsterKind::Fabricator, 150).slot(2),
        MonsterSpec::new(MonsterKind::Zapbot, 20),
        MonsterSpec::new(MonsterKind::Stabbot, 20).slot(1),
        MonsterSpec::new(MonsterKind::Noisebot, 20).slot(3),
    ];
    assert_eq!(
        super::roll_initial_random_ai(&mut crowded, &mut rng),
        Err(refusal("FABRICATOR"))
    );
    assert_eq!(rng, pre.rng);
    // The same roster with one bot dead is back under the threshold.
    crowded[3].hp = 0;
    super::roll_initial_random_ai(&mut crowded, &mut rng).expect("three living enemies fabricate");
    assert_eq!(crowded[0].next_move, "FABRICATE_MOVE");
    assert_eq!(rng["ai"].counter, 1);

    let mut rng = pre.rng.clone();
    let mut not_enrolled = vec![
        MonsterSpec::new(MonsterKind::LeafSlimeS, 0),
        MonsterSpec::new(MonsterKind::Exoskeleton, 27).slot(2),
    ];
    super::roll_initial_random_ai(&mut not_enrolled, &mut rng).expect("nothing to roll");
    assert_eq!(not_enrolled[0].next_move, "");
    assert_eq!(not_enrolled[1].next_move, "");
    assert_eq!(rng, pre.rng);
}

/// Every enrolled kind's two branch indexes name, in the generated
/// random-move table, the moves its IL `AddBranch` calls add (tabulated on
/// `roll_initial_random_ai`).
#[test]
fn the_initial_random_ai_branches_name_the_il_moves() {
    use crate::encounters::MonsterSpec;
    use crate::ids::MonsterKind;
    for (spec, names) in [
        (
            MonsterSpec::new(MonsterKind::LeafSlimeS, 12),
            ["TACKLE_MOVE", "GOOP_MOVE"],
        ),
        (
            MonsterSpec::new(MonsterKind::Exoskeleton, 27).slot(3),
            ["SKITTER_MOVE", "MANDIBLES_MOVE"],
        ),
        (
            MonsterSpec::new(MonsterKind::Flyconid, 50),
            ["FRAIL_SPORES_MOVE", "SMASH_MOVE"],
        ),
        (
            MonsterSpec::new(MonsterKind::Fabricator, 150),
            ["FABRICATE_MOVE", "FABRICATING_STRIKE_MOVE"],
        ),
    ] {
        let branches = super::initial_random_ai_branches(&spec).expect("enrolled");
        let moves = crate::content_tables::random_moves(spec.kind).expect("a random-move table");
        assert_eq!(
            branches.map(|index| moves[usize::from(index)].name),
            names,
            "{:?}",
            spec.kind
        );
    }
}

// ---------------------------------------------------------------------------
// Stone Cracker's pre-draw upgrade (#2827)
// ---------------------------------------------------------------------------
//
// `super::stone_cracker_upgrades` carries the IL. Every digest below except
// the divergence witness's Rust-side one was printed by the oracle with the
// recipe above `empty_belt_case`, the save's `players[0]['deck']` replaced by
// the rows each test names (`{'floor_added_to_deck': 1, 'id': 'CARD.X'}`, plus
// `'current_upgrade_level': n` and `'enchantment': {'id': 'ENCHANTMENT.E',
// 'amount': a}` where given) and `players[0]['relics']` extended by
// `{'floor_added_to_deck': 1, 'id': 'RELIC.STONE_CRACKER'}`.
//
// Every deck here except the starter's has its upgradable cards pairwise
// distinct, so the oracle's first-equal-copy upgrade and native's
// chosen-object upgrade land on the same card and the two documents must be
// byte-identical. The starter deck is the divergence witness.

/// One saved deck row.
fn stone_row(id: &str, upgrade: i64, enchantment: Option<(&str, i64)>) -> Value {
    let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": format!("CARD.{id}")});
    if upgrade != 0 {
        row["current_upgrade_level"] = Value::from(upgrade);
    }
    if let Some((id, amount)) = enchantment {
        row["enchantment"] =
            serde_json::json!({"id": format!("ENCHANTMENT.{id}"), "amount": amount});
    }
    row
}

/// `n` copies of a plain saved row.
fn stone_rows(id: &str, upgrade: i64, n: usize) -> Vec<Value> {
    (0..n).map(|_| stone_row(id, upgrade, None)).collect()
}

/// The empty-belt case with its deck replaced and, when `stone_cracker`,
/// Stone Cracker appended to its relics.
fn stone_case(deck: Vec<Value>, stone_cracker: bool) -> Value {
    let mut case = empty_belt_case();
    case["save"]["players"][0]["deck"] = Value::Array(deck);
    if stone_cracker {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.STONE_CRACKER"}),
        );
    }
    case
}

/// Nine distinct upgradable cards, so the pool is the whole pile.
fn stone_distinct_deck() -> Vec<Value> {
    [
        "BASH",
        "STRIKE_IRONCLAD",
        "DEFEND_IRONCLAD",
        "ANGER",
        "IRON_WAVE",
        "POMMEL_STRIKE",
        "SHRUG_IT_OFF",
        "TWIN_STRIKE",
        "HEADBUTT",
    ]
    .into_iter()
    .map(|id| stone_row(id, 0, None))
    .collect()
}

fn upgrades(document: &crate::canonical::CanonicalStateV2, pile: &str) -> Vec<(String, i64)> {
    document.piles[pile]
        .iter()
        .map(|card| (card.id.clone(), card.upgrade))
        .collect()
}

fn sel_counter(document: &crate::canonical::CanonicalStateV2) -> u64 {
    document.rng["sel"].counter
}

/// The normal case: a nine-card pool, two upgraded, one `Sel` draw (v0.113.0:
/// the `StableShuffle`'s child-Rng `UnstableShuffle` spends one parent draw;
/// v0.111.0 spent `n - 1` = 8). Which two it took is Rust-derived.
#[test]
fn stone_cracker_upgrades_two_of_a_distinct_pool_like_the_oracle() {
    let control = open(&stone_case(stone_distinct_deck(), false)).expect("the control opens");
    let opening = open(&stone_case(stone_distinct_deck(), true)).expect("Stone Cracker opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "77de979d7a635a63279150375f927852b0203f63d16bb88767212e04bbc60594"
    );
    assert_eq!(sel_counter(&control.document), 0);
    // v0.113.0 (#4181): one parent draw (`0x1287f0` IL_000d), was 8.
    assert_eq!(
        sel_counter(&opening.document),
        crate::rng::SHUFFLE_PARENT_DRAWS,
        "one parent draw"
    );
    let upgraded: Vec<(String, i64)> = upgrades(&opening.document, "hand")
        .into_iter()
        .chain(upgrades(&opening.document, "draw"))
        .filter(|(_, upgrade)| *upgrade == 1)
        .collect();
    // v0.113.0 (#4181): the child-Rng shuffle picks a different two.
    assert_eq!(
        upgraded,
        vec![
            ("STRIKE_IRONCLAD".to_string(), 1),
            ("POMMEL_STRIKE".to_string(), 1)
        ]
    );
    // Same pile order as the control: the upgrade moves no card.
    let ids = |document: &crate::canonical::CanonicalStateV2| -> Vec<String> {
        upgrades(document, "hand")
            .into_iter()
            .chain(upgrades(document, "draw"))
            .map(|(id, _)| id)
            .collect()
    };
    assert_eq!(ids(&opening.document), ids(&control.document));
}

/// Fewer than two: a one-card pool is upgraded, and an empty pool changes
/// nothing but the stream. The two saves differ only in Bash's saved level,
/// so both documents are the same document — which is the point.
///
/// v0.113.0 (#4181): each still spends one `Sel` draw. `StoneCracker/
/// <AfterRoomEntered>d__4::MoveNext` (`0x370c78`) calls `StableShuffle`
/// (IL_0087) right after the `CombatRoom` test (IL_0026-IL_002b) with no
/// count test between, and the child-Rng `UnstableShuffle` (`0x1287f0`
/// IL_000d) draws its seed for any length; v0.111.0's parent-stream
/// Fisher-Yates drew nothing for a pool of one or none.
#[test]
fn stone_cracker_takes_what_a_short_pool_holds_and_spends_one_draw() {
    let deck = |bash: i64| {
        let mut deck = stone_rows("STRIKE_IRONCLAD", 1, 5);
        deck.extend(stone_rows("DEFEND_IRONCLAD", 1, 4));
        deck.push(stone_row("BASH", bash, None));
        deck
    };
    const DIGEST: &str = "e273e173045f715e6b2833e6259bb32385e5bd7ab9ea237ccdec3f72283477c3";
    let one = open(&stone_case(deck(0), true)).expect("a one-card pool opens");
    let none = open(&stone_case(deck(1), true)).expect("an empty pool opens");
    let unowned = open(&stone_case(deck(0), false)).expect("the control opens");
    assert_eq!(python_view(&one.document).differential_digest(), DIGEST);
    assert_eq!(python_view(&none.document).differential_digest(), DIGEST);
    assert_eq!(sel_counter(&one.document), crate::rng::SHUFFLE_PARENT_DRAWS);
    assert_eq!(
        sel_counter(&none.document),
        crate::rng::SHUFFLE_PARENT_DRAWS
    );
    // And the relic did the work: without it, Bash stays at 0.
    assert_ne!(unowned.document.differential_digest(), DIGEST);
    assert!(
        upgrades(&unowned.document, "draw").contains(&("BASH".to_string(), 0)),
        "{:?}",
        upgrades(&unowned.document, "draw")
    );
}

/// Already-upgraded and unupgradable cards stay out of the pool: an
/// Ascender's Bane (`MaxUpgradeLevel` 0) and seven `+1` basics beside exactly
/// two upgradable cards. Both are taken, for one `Sel` draw.
#[test]
fn stone_cracker_skips_maxed_and_unupgradable_cards_like_the_oracle() {
    let mut deck = vec![stone_row("ASCENDERS_BANE", 0, None)];
    deck.extend(stone_rows("STRIKE_IRONCLAD", 1, 4));
    deck.extend(stone_rows("DEFEND_IRONCLAD", 1, 3));
    deck.push(stone_row("BASH", 0, None));
    deck.push(stone_row("ANGER", 0, None));
    let opening = open(&stone_case(deck, true)).expect("a mixed deck opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "a107e81e391911bb248de0fcc05aca0a908f29d0bb665ead12eba856f5c26aa5"
    );
    assert_eq!(sel_counter(&opening.document), 1);
    let all: Vec<(String, i64)> = upgrades(&opening.document, "hand")
        .into_iter()
        .chain(upgrades(&opening.document, "draw"))
        .collect();
    assert!(all.contains(&("ASCENDERS_BANE".to_string(), 0)));
    assert!(all.contains(&("BASH".to_string(), 1)));
    assert!(all.contains(&("ANGER".to_string(), 1)));
}

/// `exact = exact or _has_distinguishable_sort_ties(pile)`
/// (frozen Python `start_combat`, deleted #2827), one witness per way the post-upgrade pile can
/// need exact order that the entering deck did not. In each deck the one
/// upgradable card is a `+0` copy beside a `+1` copy of the same id, and every
/// other card is maxed (the rows named, then `DEFEND_IRONCLAD+1` x7 and
/// `BASH+1`), so the upgrade merges the two into one `(id, 1)` group:
///
/// * `sharp` — the two differ (a Sharp copy and a plain one);
/// * `rampage` — equal copies of a card whose copies diverge on play
///   (`engine::cards::divergent_physical_card`);
/// * `momentum` — equal copies carrying a diverging enchantment
///   (`engine::cards::divergent_identity_enchantment`).
///
/// Each deck's control, without the relic, keeps `exact_piles` unset.
#[test]
fn a_stone_cracker_upgrade_that_merges_distinguishable_copies_sets_exact_piles() {
    let filler = || {
        let mut rows = stone_rows("DEFEND_IRONCLAD", 1, 7);
        rows.push(stone_row("BASH", 1, None));
        rows
    };
    for (label, pair, control_digest, digest) in [
        (
            "sharp",
            vec![
                stone_row("STRIKE_IRONCLAD", 1, Some(("SHARP", 2))),
                stone_row("STRIKE_IRONCLAD", 0, None),
            ],
            "5d173f838c28493bba5115592877c26b1010ad95cb486137a90b703525bb6958",
            "ab9ec575f62ce015c1749213bd691043c0e828d43ff1e3e9da07bee7c3a03674",
        ),
        (
            "rampage",
            // The maxed Strike keeps `ps_strikes` off its zero default, which
            // the boundary refuses as non-canonical for a Strike-less deck.
            vec![
                stone_row("RAMPAGE", 1, None),
                stone_row("RAMPAGE", 0, None),
                stone_row("STRIKE_IRONCLAD", 1, None),
            ],
            "48373024a5d1d1f791a83730ed3126ea818c94a3fec9c6df03ef395141b68a95",
            "d1bb63c419f00752cd94945a179d435a28fb35da5d1eea29d732e2c78790b428",
        ),
        (
            "momentum",
            vec![
                stone_row("STRIKE_IRONCLAD", 1, Some(("MOMENTUM", 1))),
                stone_row("STRIKE_IRONCLAD", 0, Some(("MOMENTUM", 1))),
            ],
            "c48285b41ffdefbc76ce9c0da2770f0f026a535daaa1b69f269b986b88d15467",
            "a1a48d81bb4506af5f654eacc05433096e00241bc682a521975ab243b9ca95fd",
        ),
    ] {
        let deck: Vec<Value> = pair.into_iter().chain(filler()).collect();
        let unowned = open(&stone_case(deck.clone(), false))
            .unwrap_or_else(|refusal| panic!("{label} control opens: {refusal}"));
        assert_eq!(unowned.document.player.get("exact_piles"), None, "{label}");
        assert_eq!(
            python_view(&unowned.document).differential_digest(),
            control_digest,
            "{label}"
        );
        let opening = open(&stone_case(deck, true))
            .unwrap_or_else(|refusal| panic!("{label} opens: {refusal}"));
        assert_eq!(
            opening.document.player.get("exact_piles"),
            Some(&Value::Bool(true)),
            "{label}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{label}"
        );
    }
}

/// An upgrade that grants Innate (`JUGGLING+1`) is written before the turn-1
/// fixup reads the pile, so the upgraded copy is lifted to the front and
/// dealt first, as in the oracle.
#[test]
fn a_stone_cracker_upgrade_that_grants_innate_is_dealt_first() {
    let mut deck = vec![stone_row("JUGGLING", 0, None)];
    deck.extend(stone_rows("STRIKE_IRONCLAD", 1, 5));
    deck.extend(stone_rows("DEFEND_IRONCLAD", 1, 4));
    deck.push(stone_row("BASH", 1, None));
    let opening = open(&stone_case(deck, true)).expect("the Juggling deck opens");
    assert_eq!(
        upgrades(&opening.document, "hand")[0],
        ("JUGGLING".to_string(), 1)
    );
    assert_eq!(
        opening.document.player.get("innate_min_draw"),
        Some(&Value::from(1))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "9c2c0e16059cdf0735cfef2ef156cd6505db9d42dc19a967187e9d7608cf40cc"
    );
}

/// Ghost Seed's `AfterRoomEntered` Ethereal pass runs later, on the hot
/// state; the two commute (the oracle's own
/// `test_ghost_seed_and_stone_cracker_commute_on_exact_physical_payload`).
#[test]
fn stone_cracker_with_ghost_seed_matches_the_oracle() {
    let mut case = stone_case(stone_distinct_deck(), true);
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.GHOST_SEED"}),
    );
    let opening = open(&case).expect("Stone Cracker with Ghost Seed opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "d28aff82da1fcfcf9583e3f07f1d82a4535a729fcbe2586f1ea3cabd6549ecdc"
    );
}

/// The divergence witness: the starter deck, whose pool holds equal copies.
///
/// The `StableShuffle` takes one Strike and one Defend. Native upgrades the
/// two **objects** `Take` returned (`<AfterRoomEntered>d__4::MoveNext`
/// IL_00a6-IL_00a9) — the Strike at pile position 3 and the Defend at 6. The
/// oracle upgrades `pile[pile.index(chosen)]`, the first equal copy of each
/// value (frozen Python `start_combat`, deleted #2827): positions 0 and 2. Same values, same
/// `Sel` advance, different cards.
///
/// The Rust digest is therefore **not** the oracle's
/// (`f8397d7a…`). It is the oracle's document with exactly those two upgrades
/// moved, digested by the oracle's own projector:
///
/// ```text
/// d = copy.deepcopy(doc)   # the oracle's document for this save
/// d['piles']['hand'][0]['upgrade'] = 0; d['piles']['hand'][2]['upgrade'] = 0
/// d['piles']['hand'][3]['upgrade'] = 1; d['piles']['draw'][1]['upgrade'] = 1
/// print(projector.differential_digest(d))
/// ```
///
/// That the object rule is the game's is measured, not argued: on the eleven
/// corpus captures holding Stone Cracker that have an encounter, the `.mcr`'s
/// first checksum (`After player turn start`, the game's own ordered Hand and
/// Draw with each card's upgrade level) equals Rust's opening on all eight
/// Rust opens, and differs from the oracle's on five of eleven, each time
/// only in which equal copy carries an upgrade (#2954). The walk file records
/// the ids.
#[test]
fn stone_cracker_upgrades_the_chosen_copy_not_the_first_equal_one() {
    let case = with_relic("RELIC.STONE_CRACKER");
    let built = pre_hook(&case).expect("the pre-hook opening builds");
    // v0.113.0 (#4181): the child-Rng shuffle takes two Strikes, at pile
    // positions 7 and 1. Neither is the first equal copy (0), so this is
    // still the divergence witness.
    assert_eq!(built.stone_cracker_upgraded, vec![7, 1]);
    let opening = open(&case).expect("the starter deck opens");
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "7cc4e9ad6d20c2f10f35a480002e99d53199d6139986cbee31306195b5dafcf1"
    );
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        "f8397d7a3241408e73c5928da519ea68cacafc299d2c6e1281d69a3ed171e7ed",
        "the oracle's first-equal-copy document"
    );
    // v0.113.0 (#4181): the line above is now vacuous (any v0.113.0 document
    // differs from a v0.111.0 one), so the same rule is restated on this
    // build. `pile[pile.index(chosen)]` over the two chosen Strikes upgrades
    // the first two equal copies, positions 0 and 1; Rust's document is not
    // that one.
    let mut first_equal = python_view(&opening.document);
    {
        let hand = first_equal.piles.get_mut("hand").expect("a hand");
        hand[0].upgrade = 1;
        hand[1].upgrade = 1;
    }
    first_equal.piles.get_mut("draw").expect("a draw pile")[2].upgrade = 0;
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        first_equal.differential_digest(),
        "the first-equal-copy rule on this build"
    );
    let levels = |pile: &str| -> Vec<i64> {
        upgrades(&opening.document, pile)
            .into_iter()
            .map(|(_, upgrade)| upgrade)
            .collect()
    };
    assert_eq!(levels("hand"), vec![0, 1, 0, 0, 0]);
    assert_eq!(levels("draw"), vec![0, 0, 1, 0, 0]);
    // v0.113.0 (#4181): one parent draw, was 9 (`n - 1`).
    assert_eq!(
        sel_counter(&opening.document),
        crate::rng::SHUFFLE_PARENT_DRAWS
    );
}

/// #4317: `StoneCracker/<AfterRoomEntered>d__4::MoveNext` (v0.113.1 RVA
/// `0x371028`, IL_0087 `StableShuffle<CardModel>`) sorts its upgradable pool
/// by v0.113.1 `CardModel::CompareTo` (`0x84298`), so an enchanted Strike
/// sorts after a plain Strike and a higher-growth Scythe sorts after a
/// lower-growth Scythe before `UnstableShuffle`.
#[test]
fn stone_cracker_sorts_by_v113_enchantment_and_growth_keys() {
    use crate::entry::deck::DeckEntry;

    // Construct a 3-card pool where every copy is Strike L0, with enchanted
    // copies ahead of the plain copy in post-opening-shuffle pile order.
    let mut entry = entry_facts(&with_relic("RELIC.STONE_CRACKER"));
    entry.deck_entering = vec![
        DeckEntry {
            id: "CARD.STRIKE_IRONCLAD".to_string(),
            upgrade_level: 0,
            props: None,
            enchantment: Some("ENCHANTMENT.SHARP".to_string()),
            enchant_amount: Some(2),
        },
        DeckEntry {
            id: "CARD.STRIKE_IRONCLAD".to_string(),
            upgrade_level: 0,
            props: None,
            enchantment: Some("ENCHANTMENT.VIGOROUS".to_string()),
            enchant_amount: Some(1),
        },
        DeckEntry {
            id: "CARD.STRIKE_IRONCLAD".to_string(),
            upgrade_level: 0,
            props: None,
            enchantment: None,
            enchant_amount: None,
        },
    ];
    let pile = vec![0usize, 1, 2];
    let seed = crate::rng::Xoshiro256StarStar::from_seed(7);
    let mut sel = seed;
    let chosen = super::stone_cracker_upgrades(&entry, &pile, &mut sel).unwrap();
    // Sorted by (id, upgrade, enchantment): [2 (None), 0 (SHARP), 1 (VIGOROUS)].
    let mut expected = vec![2usize, 0, 1];
    let mut probe = seed;
    probe.shuffle(&mut expected).unwrap();
    expected.truncate(2);
    assert_eq!(chosen, expected);

    // Growth tie-break on The Scythe: IncreasedDamage 0 sorts before 5, then 10.
    let scythe = |growth: i64| DeckEntry {
        id: "CARD.THE_SCYTHE".to_string(),
        upgrade_level: 0,
        props: Some(
            serde_json::json!({
                "ints": [
                    {"name": "CurrentDamage", "value": 13 + growth},
                    {"name": "IncreasedDamage", "value": growth}
                ]
            })
            .as_object()
            .unwrap()
            .clone(),
        ),
        enchantment: None,
        enchant_amount: None,
    };
    entry.deck_entering = vec![scythe(10), scythe(0), scythe(5)];
    let seed = crate::rng::Xoshiro256StarStar::from_seed(13);
    let mut sel = seed;
    let chosen = super::stone_cracker_upgrades(&entry, &pile, &mut sel).unwrap();
    // Sorted by growth: [1 (0), 2 (5), 0 (10)].
    let mut expected = vec![1usize, 2, 0];
    let mut probe = seed;
    probe.shuffle(&mut expected).unwrap();
    expected.truncate(2);
    assert_eq!(chosen, expected);
}

/// A pile card whose upgrade ladder the crate lacks refuses by name: its
/// `IsUpgradable` decides the pool's length and so the stream's advance.
/// Reached by editing the parsed entry, since the save parser only admits
/// known ids and in-domain levels.
#[test]
fn stone_cracker_over_an_unknown_ladder_refuses_by_name() {
    for (id, upgrade) in [
        ("CARD.NOT_A_CARD", 0),
        ("CARD.BASH", -1),
        ("CARD.BASH", 256),
    ] {
        let mut entry = entry_facts(&with_relic("RELIC.STONE_CRACKER"));
        entry.deck_entering[0].id = id.to_string();
        entry.deck_entering[0].upgrade_level = upgrade;
        let refusal = build_pre_hook(&entry).expect_err("an unknown ladder refuses");
        assert_eq!(
            refusal.class(),
            "stone_cracker_upgrade_ladder_unknown",
            "{id}+{upgrade}"
        );
    }
}

// ---------------------------------------------------------------------------
// Boundary representability on Python-rooted fights, and Slumbering Beetle
// (#2827, #2848)
// ---------------------------------------------------------------------------
//
// Digests printed by the oracle with the recipe above `empty_belt_case`, with
// the per-test mutation named in each doc comment.

/// A broke player's `gold` and a Strike-less deck's `ps_strikes` are both
/// their declared `FieldDefault::Int(0)`, and are elided like every other
/// default (#2827). Before this the opening wrote the `0`s and the boundary
/// refused the document as `NonCanonicalDefault` — ten and six corpus fights.
///
/// Mutations: `save['players'][0]['gold'] = 0`; and
/// `save['players'][0]['deck'] = [c for c in deck if 'STRIKE' not in c['id']]`.
#[test]
fn zero_gold_and_zero_strikes_are_elided_like_the_oracle() {
    let mut broke = empty_belt_case();
    broke["save"]["players"][0]["gold"] = Value::from(0);
    let opening = open(&broke).expect("a broke player opens");
    assert_eq!(opening.document.player.get("gold"), None);
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "e0e91f0c8ee99e0a224ae5246f4233e1a8bed02a7196c620829397beade85db1"
    );

    let mut strikeless = empty_belt_case();
    strikeless["save"]["players"][0]["deck"]
        .as_array_mut()
        .expect("the save's deck is an array")
        .retain(|card| !card["id"].as_str().unwrap_or("").contains("STRIKE"));
    let opening = open(&strikeless).expect("a Strike-less deck opens");
    assert_eq!(opening.document.player.get("ps_strikes"), None);
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "87a7be1785f8912922cece8bfecc070c84238ff618b136f3ed07ad825651dfb3"
    );

    // The control keeps both non-zero values on the wire.
    let control = open(&empty_belt_case()).expect("the control opens");
    assert_eq!(control.document.player.get("gold"), Some(&Value::from(99)));
    assert_eq!(
        control.document.player.get("ps_strikes"),
        Some(&Value::from(5))
    );
}

/// A saved Joss Paper's `CardsExhausted` reaches the opening (#2827).
///
/// The oracle's gate is frozen Python `start_combat`, deleted #2827; the IL for the `0..=4`
/// domain and the entry `EtherealCount` of `0` is on
/// `super::seeded_counters`. Before the seed an owner reached the boundary
/// with the `-1` "not owned" default and refused as "Batch 9 relic ownership
/// and mutable state disagree" — two corpus fights.
///
/// Mutation: append `{'floor_added_to_deck': 1, 'id': 'RELIC.JOSS_PAPER'}`,
/// with `'props': {'ints': [{'name': N, 'value': V}]}` where named. An
/// absent `props` is both properties at their `SaveIfNotTypeDefault` zero.
#[test]
fn a_saved_joss_paper_counter_is_seeded_like_the_oracle() {
    let joss = |props: Option<(&str, i64)>| {
        let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.JOSS_PAPER"});
        if let Some((name, value)) = props {
            row["props"] = serde_json::json!({"ints": [{"name": name, "value": value}]});
        }
        row
    };
    for (label, props, exhausted, digest) in [
        (
            "zeros omitted",
            None,
            0,
            "ef05ddbf0df4f8c10dda43a769d3a2d9c955b9c8545524414db55b13ade6a26d",
        ),
        (
            "three exhausted",
            Some(("CardsExhausted", 3)),
            3,
            "a64151552383374fd6e65c3648e63c4331795a18f70fd2b6ca53e148a3670f8a",
        ),
        (
            "four exhausted",
            Some(("CardsExhausted", 4)),
            4,
            "6d00b56a8eeab36844c89a5e0b6cc35338b72f19bb4abbff2b89b728879b4c35",
        ),
    ] {
        let mut case = empty_belt_case();
        relic(&mut case, joss(props));
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{label} opens: {refusal}"));
        assert_eq!(
            opening.document.player.get("joss_paper_cards_exhausted"),
            Some(&Value::from(exhausted)),
            "{label}"
        );
        assert_eq!(
            opening.document.player.get("joss_paper_ethereal_count"),
            None,
            "{label}: the entry EtherealCount is the elided 0"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{label}"
        );
    }
    // The oracle refuses all three: `JOSS_PAPER requires exact saved
    // CardsExhausted 0..4 and entry EtherealCount 0`.
    for props in [
        ("CardsExhausted", 5),
        ("CardsExhausted", -1),
        ("EtherealCount", 1),
    ] {
        let mut case = empty_belt_case();
        relic(&mut case, joss(Some(props)));
        let refusal = open(&case).expect_err("an inexact Joss Paper counter refuses");
        assert_eq!(refusal.class(), "relic_counter_not_exact", "{props:?}");
        assert!(refusal.to_string().contains("JOSS_PAPER"), "{refusal}");
    }
}

/// A saved Iron Club `CardsPlayed` opens as its residue modulo the native
/// `Cards` 4 (#3228).
///
/// The IL is on `super::IRON_CLUB_CARDS`: the saved counter is a lifetime
/// count native never resets, and the draw fires at `CardsPlayed % 4 == 0`.
/// The seed read modulo 3 before, so the corpus values 35, 87 and 147 opened
/// as 2, 0 and 0 instead of 3, 3 and 3 and the first card play's draw was
/// missed (HCJ8F13QA6B3 nodes 38 and 45). The rows below separate the two
/// moduli everywhere they disagree.
///
/// Mutation: append `{'floor_added_to_deck': 1, 'id': 'RELIC.IRON_CLUB',
/// 'props': {'ints': [{'name': 'CardsPlayed', 'value': V}]}}`.
#[test]
fn a_saved_iron_club_counter_opens_modulo_its_native_cards() {
    let iron_club = |saved: i64| {
        serde_json::json!({
            "floor_added_to_deck": 1,
            "id": "RELIC.IRON_CLUB",
            "props": {"ints": [{"name": "CardsPlayed", "value": saved}]},
        })
    };
    for (saved, seeded) in [
        (0_i64, 0_i64),
        (3, 3),
        (4, 0),
        (5, 1),
        (35, 3),
        (87, 3),
        (147, 3),
    ] {
        let mut case = empty_belt_case();
        relic(&mut case, iron_club(saved));
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{saved} opens: {refusal}"));
        assert_eq!(
            opening.document.player.get("iron_club_cards"),
            Some(&Value::from(seeded)),
            "saved CardsPlayed {saved}"
        );
        assert_eq!(seeded, saved.rem_euclid(super::IRON_CLUB_CARDS));
    }
    // A negative saved count is not one native can write; it refuses.
    let mut case = empty_belt_case();
    relic(&mut case, iron_club(-1));
    let refusal = open(&case).expect_err("a negative Iron Club counter refuses");
    assert_eq!(refusal.class(), "relic_counter_not_exact");
}

/// `SLUMBERING_BEETLE_NORMAL` opens through `build_slumbering_beetle_normal`
/// and its `override = "SNORE"` text field (#2848).
///
/// Mutation: `encounter_id = 'ENCOUNTER.SLUMBERING_BEETLE_NORMAL'`, and for
/// the second case also `save['ascension'] = 1`, below the A8 gate on the HP
/// bands and on `PlatingAmount`.
///
/// The documents differ from the oracle's at exactly one field, and that is
/// Python's error, not Rust's: the beetle's round-one `block`. Monster
/// `PlatingPower` grants its Amount as Block at the player side's round-one
/// start on v0.111.0, which Rust models and frozen Python does not (#2809;
/// the same class as the Frog Knight, Sewer Clam and Lagavulin Matriarch rows
/// of the opening census). So the witness is two-part: with that one field
/// removed the digest IS the oracle's, and the field itself equals the
/// Plating Amount.
#[test]
fn a_slumbering_beetle_opens_with_its_snore_state_like_the_oracle() {
    for (ascension, plating, oracle_digest) in [
        (
            None,
            18,
            "3f889eb6acca1a8a8427fd59d6122d9532de53e576090237962de3c53ab5fbdc",
        ),
        (
            Some(1),
            15,
            "c11ea95773fc46fe3c144c4cfcdeb88f84835d91fcd134835a7f1c001f29d55b",
        ),
    ] {
        let mut case = empty_belt_case();
        case["encounter_id"] = Value::from("ENCOUNTER.SLUMBERING_BEETLE_NORMAL");
        if let Some(ascension) = ascension {
            case["save"]["ascension"] = Value::from(ascension);
        }
        let opening = open(&case)
            .unwrap_or_else(|refusal| panic!("the beetle opens at {ascension:?}: {refusal}"));
        let document = &opening.document;
        assert_eq!(
            monster_field(document, "kind"),
            vec![
                Value::from("BOWLBUG_ROCK"),
                Value::from("BOWLBUG_SILK"),
                Value::from("SLUMBERING_BEETLE")
            ]
        );
        let beetle = &document.monsters[2];
        assert_eq!(beetle.get("override"), Some(&Value::from("SNORE")));
        assert_eq!(beetle.get("mplating"), Some(&Value::from(plating)));
        assert_eq!(beetle.get("slumber"), Some(&Value::from(3)));
        // #2809: Rust's round-one Plating Block, absent from the oracle's.
        assert_eq!(beetle.get("block"), Some(&Value::from(plating)));
        let mut without_block = python_view(document);
        without_block.monsters[2].remove("block");
        assert_eq!(
            without_block.differential_digest(),
            oracle_digest,
            "{ascension:?}: everything but #2809's Block is the oracle's"
        );
    }
}

/// `AEONGLASS_BOSS` opens with its Withering Presence seeded and with
/// whichever `exact_piles` the deck rule gives, like the oracle (#2957).
///
/// Mutation: `encounter_id = 'ENCOUNTER.AEONGLASS_BOSS'`,
/// `node_type = 'boss'`; the second case also sets `save['ascension'] = 1`
/// (below the A8 HP gate), and the third inserts
/// `{'floor_added_to_deck': 1, 'id': 'CARD.STRIKE_IRONCLAD', 'enchantment':
/// {'id': 'ENCHANTMENT.SHARP', 'amount': 2}}` at the head of the deck, a
/// mixed-payload Strike group the oracle's deck rule marks exact. The oracle
/// writes `withering_cards_left` 6, `after_card_played_power_order`
/// `[["withering", 0]]` and `next_after_side_turn_end_power_uid` 1 in all
/// three, and `exact_piles` only in the third. Before #2957 the first two
/// refused at the boundary's Aeonglass gate, which demanded exact piles the
/// oracle never sets at combat start.
#[test]
fn an_aeonglass_opens_with_withering_presence_like_the_oracle() {
    for (label, ascension, sharp_strike, exact_piles, hp, digest) in [
        (
            "A10",
            None,
            false,
            None,
            535,
            "ce9cfb900203814dd6ea3cd53b918502087088bd22aa73dce8833344bd706f29",
        ),
        (
            "A1",
            Some(1),
            false,
            None,
            512,
            "9648c26be3590fedeaed41dc38782eb5e85af70f47946c1c5ab1f8d09de81084",
        ),
        (
            "exact deck",
            None,
            true,
            Some(true),
            535,
            "176852875f57de9869691f281c19713100898ca2dce793a5c2d764e9681c8434",
        ),
    ] {
        let mut case = empty_belt_case();
        case["encounter_id"] = Value::from("ENCOUNTER.AEONGLASS_BOSS");
        case["node_type"] = Value::from("boss");
        if let Some(ascension) = ascension {
            case["save"]["ascension"] = Value::from(ascension);
        }
        if sharp_strike {
            deck_row(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD",
                    "enchantment": {"id": "ENCHANTMENT.SHARP", "amount": 2}}),
            );
        }
        let opening =
            open(&case).unwrap_or_else(|refusal| panic!("{label}: the Aeonglass opens: {refusal}"));
        let player = &opening.document.player;
        assert_eq!(
            player.get("withering_cards_left"),
            Some(&Value::from(6)),
            "{label}"
        );
        assert_eq!(
            player.get("after_card_played_power_order"),
            Some(&serde_json::json!([["withering", 0]])),
            "{label}"
        );
        assert_eq!(
            player.get("next_after_side_turn_end_power_uid"),
            Some(&Value::from(1)),
            "{label}"
        );
        assert_eq!(
            player.get("exact_piles"),
            exact_piles.map(Value::from).as_ref(),
            "{label}"
        );
        assert_eq!(
            monster_field(&opening.document, "hp"),
            vec![Value::from(hp)],
            "{label}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{label}"
        );
    }
}

/// The fixture case with a Vexing Puzzlebox, for `character`, under
/// [`owner_deck_with`]'s profile and with [`with_orb_stream`]'s stream.
fn puzzlebox_case(character: &str) -> Value {
    let mut case = with_orb_stream(owner_deck_with(character, &[]));
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.VEXING_PUZZLEBOX"}),
    );
    case
}

/// Vexing Puzzlebox draws from its OWNER's pool, and its turn-one card takes
/// the first uid past the entering deck at the Hand's tail (#2827).
///
/// Mutation: [`owner_deck_with`]`(character, [])`, then
/// `p['relics'].append({'floor_added_to_deck': 1, 'id':
/// 'RELIC.VEXING_PUZZLEBOX'})` and the `combat_orbs` stream of
/// [`with_orb_stream`]; the refusal cases then delete one stream, or remove
/// `EPOCH.NECROBINDER{2,5,7}_EPOCH` from the profile. Every digest printed by
/// the oracle with the recipe above `empty_belt_case`, starting from `case`.
///
/// * Necrobinder and Ironclad open and match byte for byte; the generated
///   card is `BONE_SHARDS` / `ASHEN_STRIKE` at uid 10, the deck being uids
///   `0..9`, so `check_card_identity_allocation`'s fresh-tail arm is what
///   admits them.
/// * Without `combat_orbs` or `combat_card_generation` the oracle refuses
///   (*"CombatOrbGeneration counter unknown"*, *"CombatCardGeneration counter
///   must be an exact non-negative integer for Vexing Puzzlebox"*), and so
///   does this opening, by stream name.
/// * A profile hiding the owner's gating epochs: the oracle roots it
///   (`5079f827…`) with the fully unlocked pool, native reads the owner's
///   unlocked pool (`VexingPuzzlebox/<AfterPlayerTurnStart>d__2::MoveNext`
///   `0x333de0` IL_005d-IL_0082), and this refuses rather than choose — a
///   narrowing.
#[test]
fn a_vexing_puzzlebox_opens_for_its_owner_like_the_oracle() {
    for (character, card, digest) in [
        // v0.113.0 (#4181): `GetDistinctForCombat` (`0x127e98`) takes its card
        // through `TakeRandom` (`0x128799` IL_0008 `UnstableShuffle`), so the
        // generated card moved with the child-Rng shuffle (Rust-derived).
        (
            "CHARACTER.NECROBINDER",
            "HIGH_FIVE",
            "68b1599aad9217d37ebce1399b8313a023c947a9b9a8cc9ba0a78e29f375553b",
        ),
        (
            "CHARACTER.IRONCLAD",
            "HEMOKINESIS",
            "9409d4c20ec91069a91fdf24d8b335610609ad1ca1bc8f4a1a2f4355c8ffb1db",
        ),
    ] {
        let opening = open(&puzzlebox_case(character))
            .unwrap_or_else(|refusal| panic!("{character}: the Puzzlebox opens: {refusal}"));
        assert_eq!(
            hand_ids_and_uids(&opening.document).last(),
            Some(&(card.to_string(), Some(10))),
            "{character}"
        );
        assert_eq!(
            opening.document.player.get("next_card_uid"),
            Some(&Value::from(11)),
            "{character}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{character}"
        );
    }

    for stream in ["combat_orbs", "combat_card_generation"] {
        let mut case = puzzlebox_case("CHARACTER.NECROBINDER");
        case["save"]["rng"]["rngs"]
            .as_object_mut()
            .expect("the save's streams are an object")
            .remove(stream);
        assert_eq!(
            open(&case).unwrap_err(),
            OpeningRefusal::CombatStreamAbsent { stream },
            "{stream}"
        );
    }

    let mut hidden = puzzlebox_case("CHARACTER.NECROBINDER");
    hidden["save"]["players"][0]["unlock_state"]["unlocked_epochs"]
        .as_array_mut()
        .expect("the profile is an array")
        .retain(|epoch| {
            !matches!(
                epoch.as_str(),
                Some(
                    "EPOCH.NECROBINDER2_EPOCH"
                        | "EPOCH.NECROBINDER5_EPOCH"
                        | "EPOCH.NECROBINDER7_EPOCH"
                )
            )
        });
    let partial = open(&hidden).expect("a recorded partial owner profile opens");
    let catalog =
        crate::boundary::HotBoundary::catalog_from_canonical(&partial.document).expect("catalog");
    let state =
        crate::boundary::HotBoundary::from_canonical(&partial.document, &catalog).expect("state");
    crate::engine::admit(&partial.document, &state, &catalog)
        .expect("partial-profile Vexing Puzzlebox admits");
    let pool = catalog.owner_generation_pool(crate::catalog::RewardPool::Necrobinder);
    assert!(
        pool.len()
            < crate::steps::neutral::owner_generation_pool(
                crate::catalog::RewardPool::Necrobinder,
                None,
            )
            .len(),
        "partial profile filters locked Necrobinder cards"
    );
    let generated_id = partial.document.piles["hand"]
        .last()
        .expect("generated card at hand tail")
        .id
        .as_str();
    assert!(
        pool.iter().any(|id| id.as_str() == generated_id),
        "generated card {generated_id} must come from the filtered pool"
    );
}

/// `check_card_identity_allocation`'s fresh-tail arm (#2827): every uid the
/// document allocated past the entering deck must be the Hand's tail, in
/// allocation order. Witnessed on the Necrobinder Puzzlebox document above
/// (uid 10 at the tail) by moving that card to the Hand's front, and by
/// claiming one more allocation than the Hand carries.
#[test]
fn a_fresh_uid_off_the_hands_tail_refuses() {
    use super::{check_card_identity_allocation, expected_identity_order};
    let case = puzzlebox_case("CHARACTER.NECROBINDER");
    let built = pre_hook(&case).expect("the pre-hook opening builds");
    let opened = open(&case).expect("the Puzzlebox opens").document;
    let expected = expected_identity_order(&built.document, None);
    assert_eq!(
        check_card_identity_allocation(&opened, &expected, 0),
        Ok(())
    );

    let mut moved = opened.clone();
    let hand = moved.piles.get_mut("hand").expect("a hand");
    let fresh = hand.pop().expect("the generated card");
    hand.insert(0, fresh);
    assert!(matches!(
        check_card_identity_allocation(&moved, &expected, 0),
        Err(OpeningRefusal::CardIdentityAllocationDiverged { detail })
            if detail.contains("not the hand's tail")
    ));

    let mut overclaimed = opened.clone();
    overclaimed
        .player
        .insert("next_card_uid".to_string(), Value::from(12));
    assert!(matches!(
        check_card_identity_allocation(&overclaimed, &expected, 0),
        Err(OpeningRefusal::CardIdentityAllocationDiverged { detail })
            if detail.contains("not the hand's tail")
    ));
}

/// The fixture case with a Crossbow, for `character`, under
/// [`owner_deck_with`]'s profile (or every declared epoch when `full`) and
/// with [`with_orb_stream`]'s stream.
fn crossbow_case(character: &str, full: bool) -> Value {
    let mut case = with_orb_stream(owner_deck_with(character, &[]));
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.CROSSBOW"}),
    );
    if full {
        case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = Value::Array(
            crate::content_tables::UNLOCK_EPOCH_UNIVERSE_V1101
                .iter()
                .map(|epoch| Value::from(format!("EPOCH.{epoch}")))
                .collect(),
        );
    }
    case
}

/// Crossbow's turn-start body draws the OWNER's unlocked Attack pool (#2827,
/// #2970), and Big Hat's turn-one body draws the OWNER's unlocked Ethereal
/// pool (#3264).
///
/// Mutation: [`crossbow_case`]'s — `owner_deck_with(character, [])`,
/// `p['relics'].append({'floor_added_to_deck': 1, 'id': 'RELIC.CROSSBOW'})`,
/// the `combat_orbs` stream of [`with_orb_stream`], and for `full` every
/// epoch of `UNLOCK_EPOCH_UNIVERSE_V1101`. Oracle output, recipe above
/// `empty_belt_case`, starting from `case`:
///
/// * Ironclad, full profile: roots `1f70a8e5…`, generating `TEAR_ASUNDER` at
///   uid 10 from the frozen `INFERNAL_BLADE_ATTACK_POOL_V109`. This opens
///   and matches byte for byte.
/// * Necrobinder (`ca2f5a61…`, `SNAP`) and Ironclad without `DEFECT7_EPOCH`
///   (`2bc1341b…`, `TEAR_ASUNDER`): the oracle roots both from the owner's
///   Attack pool, which is what native reads
///   (`Crossbow/<AfterSideTurnStart>d__2::MoveNext` `0x322340`,
///   IL_003d-IL_00c7) and what `engine::relics::crossbow_after_side_turn_start`
///   now draws. Both open and match the oracle's digest prefix (the frozen
///   record keeps eight hex digits of each), where before #2970 both refused.
/// * Full profile with no `combat_card_generation` stream, or no
///   `combat_orbs` stream: the oracle refuses (*"CombatCardGeneration counter
///   must be an exact non-negative integer for Crossbow"*, *"CombatOrbGeneration
///   counter unknown for this fight (consumers: generation-relic card
///   pools)"*), and so does this opening, by stream name
///   (`generation_relic_streams_are_recorded`). Before that gate the first
///   case OPENED, drawing from a stream the save never recorded.
/// * Big Hat, full profile: Ironclad and Silent have empty Ethereal
///   pools, so they open with or without `combat_orbs` and consume 0
///   `CombatCardGeneration` draws. Necrobinder, Regent, Defect and (since
///   v0.114.0, Mythic Form) Fool open with both streams recorded, advance
///   `CombatCardGeneration` by 1, append up to 2 Ethereal cards to Hand
///   bottom, and admit (#3264); missing `combat_orbs` or
///   `combat_card_generation` refuses by stream name.
///
/// Every opened document also loads and admits (`engine::admit`), so the
/// widened Crossbow admission provenance and closure are witnessed on the
/// same roots.
#[test]
fn crossbow_draws_the_owner_attack_pool_and_names_the_rest() {
    let admits = |opening: &Opening, label: &str| {
        let document = &opening.document;
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document)
            .unwrap_or_else(|refusal| panic!("{label}: catalog: {refusal}"));
        let state = crate::boundary::HotBoundary::from_canonical(document, &catalog)
            .unwrap_or_else(|refusal| panic!("{label}: hydrate: {refusal}"));
        crate::engine::admit(document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("{label}: admit: {refusal}"));
    };
    let opening =
        open(&crossbow_case("CHARACTER.IRONCLAD", true)).expect("a full Ironclad Crossbow opens");
    // v0.113.0 (#4181): `GetDistinctForCombat`'s `TakeRandom` runs the
    // child-Rng UnstableShuffle (`0x128799` IL_0008), so the card moved
    // (Rust-derived).
    assert_eq!(
        hand_ids_and_uids(&opening.document).last(),
        Some(&("FIGHT_ME".to_string(), Some(10)))
    );
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        "945ed23407b6be9ab1741cc113f1fcaef8eccbf65a76beeafe017b55aa150348"
    );
    admits(&opening, "full Ironclad Crossbow");

    for (character, card, digest) in [
        ("CHARACTER.NECROBINDER", "MISERY", "0e1bbb55"),
        ("CHARACTER.IRONCLAD", "FIGHT_ME", "6ae03438"),
    ] {
        let opening = open(&crossbow_case(character, false))
            .unwrap_or_else(|refusal| panic!("{character} Crossbow opens: {refusal}"));
        assert_eq!(
            hand_ids_and_uids(&opening.document)
                .last()
                .map(|(id, _)| id.as_str()),
            Some(card),
            "{character}"
        );
        let got = python_view(&opening.document).differential_digest();
        assert!(got.starts_with(digest), "{character}: {got}");
        admits(&opening, character);
    }

    for stream in ["combat_card_generation", "combat_orbs"] {
        let mut absent = crossbow_case("CHARACTER.IRONCLAD", true);
        absent["save"]["rng"]["rngs"]
            .as_object_mut()
            .expect("the save's streams are an object")
            .remove(stream);
        assert_eq!(
            open(&absent).unwrap_err(),
            OpeningRefusal::CombatStreamAbsent { stream },
            "{stream}"
        );
    }

    let big_hat = |character: &str, orbs: bool| {
        let mut case = owner_deck_with(character, &[]);
        if orbs {
            case = with_orb_stream(case);
        } else {
            case["save"]["rng"]["rngs"]
                .as_object_mut()
                .unwrap()
                .remove("combat_orbs");
        }
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.BIG_HAT"}),
        );
        case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = Value::Array(
            crate::content_tables::UNLOCK_EPOCH_UNIVERSE_V1101
                .iter()
                .map(|epoch| Value::from(format!("EPOCH.{epoch}")))
                .collect(),
        );
        case
    };
    // v0.114.0: the Fool left this group. Mythic Form L0 is now Ethereal
    // (`MythicForm::get_CanonicalKeywords` `0xf6e92`, removed again by
    // `OnUpgrade` `0xf6ee7`) and generatable in combat (its
    // `get_CanBeGeneratedInCombat` false override is gone), so the Fool's
    // Ethereal pool is `[MythicForm]`; it is checked with the non-empty pools
    // below.
    for character in ["CHARACTER.IRONCLAD", "CHARACTER.SILENT"] {
        for orbs in [true, false] {
            let opening = open(&big_hat(character, orbs)).unwrap_or_else(|refusal| {
                panic!("empty-Ethereal Big Hat opens ({character}, orbs={orbs}): {refusal}")
            });
            if character == "CHARACTER.IRONCLAD" {
                assert_eq!(
                    python_view(&opening.document).differential_digest(),
                    "25a6f63c2d8e734db054201d6c968330ecd009346277daf01339775b72896d01",
                    "{orbs}"
                );
            }
            assert_eq!(
                opening.document.rng["generation"].counter, 0,
                "{character} orbs={orbs}"
            );
            admits(&opening, &format!("{character} Big Hat"));
        }
    }
    for (character, expected_suffix_len) in [
        ("CHARACTER.NECROBINDER", 2usize),
        ("CHARACTER.REGENT", 2usize),
        ("CHARACTER.DEFECT", 1usize),
        ("CHARACTER.FOOL", 1usize),
    ] {
        let opening = open(&big_hat(character, true))
            .unwrap_or_else(|refusal| panic!("{character} Big Hat opens: {refusal}"));
        if character == "CHARACTER.FOOL" {
            assert_eq!(
                opening.document.piles["hand"]
                    .last()
                    .map(|card| card.id.as_str()),
                Some("MYTHIC_FORM")
            );
        }
        assert_eq!(
            opening.document.rng["generation"].counter, 1,
            "{character} generation counter"
        );
        let hand = &opening.document.piles["hand"];
        assert_eq!(
            hand.len(),
            5 + expected_suffix_len,
            "{character} hand length"
        );
        let pool = crate::steps::neutral::big_hat_owner_ethereal_pool(
            crate::catalog::RewardPool::from_str(super::reward_card_pool(Some(character)).unwrap())
                .unwrap(),
            None,
        );
        for card in &hand[5..] {
            let id = crate::ids::CardId::from_str(&card.id).unwrap();
            assert!(pool.contains(&id), "{character} generated {id:?}");
        }
        if character == "CHARACTER.FOOL" {
            // v0.114.0: the generated Mythic Form puts the Tarots its power
            // mints in the closure, which then meets all three legs of
            // admission's terminal AfterEnergyReset gate. The oracle view
            // (ledger stripped by `open`) refuses by that name; the opening's
            // own document, which keeps the ledger, admits.
            assert_eq!(
                admits_as_loaded(&opening.document),
                Err(
                    "entry needs argument shape at terminal star/orb AfterEnergyReset order"
                        .to_string()
                )
            );
            let ledgered = open_with_reset_ledger(&big_hat(character, true))
                .unwrap_or_else(|refusal| panic!("{character} Big Hat opens: {refusal}"));
            admits(&ledgered, &format!("{character} Big Hat"));
        } else {
            admits(&opening, &format!("{character} Big Hat"));
        }
    }
    for character in ["CHARACTER.NECROBINDER", "CHARACTER.FOOL"] {
        assert_eq!(
            open(&big_hat(character, false)).unwrap_err(),
            OpeningRefusal::CombatStreamAbsent {
                stream: "combat_orbs"
            },
            "{character}"
        );
    }
    let mut no_gen = big_hat("CHARACTER.NECROBINDER", true);
    no_gen["save"]["rng"]["rngs"]
        .as_object_mut()
        .unwrap()
        .remove("combat_card_generation");
    assert_eq!(
        open(&no_gen).unwrap_err(),
        OpeningRefusal::CombatStreamAbsent {
            stream: "combat_card_generation"
        }
    );
}

/// Crossbow's same-`AfterSideTurnStart` peers at admission (#2970).
///
/// The six peers whose bodies commute with Crossbow's (the IL is in
/// `engine::admission`'s comment above the gate) admit beside it, alone and
/// together, on a partial-profile Ironclad root: the 1KJJGR1GFZR6 shape, which
/// holds Brimstone, Happy Flower and Candelabra before its Crossbow and a
/// Lantern after it. Pael's Legion is the Necrobinder run's (WV9GZBQ50ZHH)
/// peer, and Stone Calendar, recorded before Crossbow, is KQFAZH480H1Q's
/// (#3756). Every other same-hook peer runs at its recorded place on a
/// vouched inventory (#3635) and refuses by the acquisition-order name on an
/// unvouched one (Chandelier stands for them). Brimstone beside a reachable Arsenal,
/// whether the Arsenal is a card in the deck or an Arsenal power already
/// live, admits in either vouched order and refuses by its own name on an
/// unvouched inventory (#3381).
#[test]
fn crossbow_admits_its_commuting_turn_start_peers_and_names_the_rest() {
    let admit = |case: &Value| {
        let opening = open(case).unwrap_or_else(|refusal| panic!("opens: {refusal}"));
        let document = &opening.document;
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document).unwrap();
        let state = crate::boundary::HotBoundary::from_canonical(document, &catalog).unwrap();
        crate::engine::admit(document, &state, &catalog).map_err(|refusal| {
            refusal
                .missing()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        })
    };
    let with = |character: &str, relics: &[&str], cards: &[&str]| {
        let mut case = crossbow_case(character, false);
        for id in relics {
            let mut row =
                serde_json::json!({"floor_added_to_deck": 1, "id": format!("RELIC.{id}")});
            // The flower's saved counter is run state the opening seeds.
            if *id == "HAPPY_FLOWER" {
                row["props"] = serde_json::json!({"ints": [{"name": "TurnsSeen", "value": 1}]});
            }
            relic(&mut case, row);
        }
        for id in cards {
            deck_row(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": format!("CARD.{id}")}),
            );
        }
        case
    };
    for peers in [
        &["BRIMSTONE"][..],
        &["CANDELABRA"],
        &["HAPPY_FLOWER"],
        &["LANTERN"],
        &["STONE_CALENDAR"],
        &[
            "BRIMSTONE",
            "HAPPY_FLOWER",
            "CANDELABRA",
            "LANTERN",
            "STONE_CALENDAR",
        ],
    ] {
        admit(&with("CHARACTER.IRONCLAD", peers, &[]))
            .unwrap_or_else(|missing| panic!("{peers:?}: {missing:?}"));
    }
    admit(&with("CHARACTER.NECROBINDER", &["PAELS_LEGION"], &[]))
        .unwrap_or_else(|missing| panic!("Pael's Legion: {missing:?}"));

    let order = "argument shape at Crossbow AfterSideTurnStart acquisition order";
    // The same case on an inventory that does not vouch for its order.
    let admit_unvouched = |case: &Value| {
        let mut facts = entry_facts(case);
        facts.relic_entry.dispatch_ordered = false;
        let opening = open_facts(&facts).unwrap_or_else(|refusal| panic!("opens: {refusal}"));
        let document = &opening.document;
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document).unwrap();
        let state = crate::boundary::HotBoundary::from_canonical(document, &catalog).unwrap();
        crate::engine::admit(document, &state, &catalog).map_err(|refusal| {
            refusal
                .missing()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        })
    };
    let chandelier = with("CHARACTER.IRONCLAD", &["CHANDELIER"], &[]);
    admit(&chandelier).unwrap_or_else(|missing| panic!("vouched Chandelier: {missing:?}"));
    let missing = admit_unvouched(&chandelier).expect_err("an unvouched peer still refuses");
    assert!(missing.iter().any(|item| item == order), "{missing:?}");

    // Stone Calendar (#3756): `StoneCalendar::AfterSideTurnStart` (RVA
    // `0x9be34`) writes a display status only, so the pair opens to one state
    // whichever relic the inventory records first, vouched or not, and each
    // root is admitted. A refusing peer beside it still refuses.
    let calendar = with("CHARACTER.IRONCLAD", &["STONE_CALENDAR"], &[]);
    let mut reached = Vec::new();
    for (calendar_first, vouched) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut facts = entry_facts(&calendar);
        let relics = &mut facts.relic_entry.relics_entering;
        let position = |relics: &[String], id: &str| relics.iter().position(|r| r == id).unwrap();
        let crossbow = position(relics, "RELIC.CROSSBOW");
        let stone = position(relics, "RELIC.STONE_CALENDAR");
        assert!(crossbow < stone, "the fixture appends Stone Calendar last");
        if calendar_first {
            relics.swap(crossbow, stone);
        }
        facts.relic_entry.dispatch_ordered = vouched;
        let opening = open_facts(&facts).unwrap_or_else(|refusal| {
            panic!("Stone Calendar first {calendar_first}, vouched {vouched}: {refusal}")
        });
        let document = opening.document;
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document).unwrap();
        let state = crate::boundary::HotBoundary::from_canonical(&document, &catalog).unwrap();
        crate::engine::admit(&document, &state, &catalog).unwrap_or_else(|refusal| {
            panic!("Stone Calendar first {calendar_first}, vouched {vouched}: {refusal}")
        });
        assert_eq!(
            document.piles["hand"].len(),
            6,
            "the dealt five and Crossbow's card"
        );
        reached.push(state);
    }
    for other in &reached[1..] {
        assert_eq!(&reached[0], other, "one state in every recorded order");
    }
    let missing = admit_unvouched(&with(
        "CHARACTER.IRONCLAD",
        &["STONE_CALENDAR", "CHANDELIER"],
        &[],
    ))
    .expect_err("Stone Calendar does not hide a refusing peer");
    assert!(missing.iter().any(|item| item == order), "{missing:?}");

    // Brimstone beside a reachable Arsenal (#3381): a vouched inventory
    // decides the pair's order in either direction (the walk runs the two as
    // recorded, `engine::relics::after_side_turn_start`); an unvouched one
    // refuses by the pair's name.
    let arsenal = "argument shape at Crossbow + Brimstone with Arsenal Strength order";
    // `case`'s facts with the inventory vouched or not, Crossbow and Brimstone
    // swapped when `brimstone_first`.
    let ordered = |case: &Value, brimstone_first: bool, vouched: bool| {
        let mut facts = entry_facts(case);
        let relics = &mut facts.relic_entry.relics_entering;
        let position = |relics: &[String], id: &str| relics.iter().position(|r| r == id).unwrap();
        let crossbow = position(relics, "RELIC.CROSSBOW");
        let brimstone = position(relics, "RELIC.BRIMSTONE");
        assert!(crossbow < brimstone, "the fixture appends Brimstone last");
        if brimstone_first {
            relics.swap(crossbow, brimstone);
        }
        facts.relic_entry.dispatch_ordered = vouched;
        facts
    };
    let admit_facts = |facts: &crate::entry::document::EntryDocument| {
        let opening = open_facts(facts).unwrap_or_else(|refusal| panic!("opens: {refusal}"));
        let document = &opening.document;
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document).unwrap();
        let state = crate::boundary::HotBoundary::from_canonical(document, &catalog).unwrap();
        crate::engine::admit(document, &state, &catalog).map_err(|refusal| {
            refusal
                .missing()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        })
    };
    let arsenal_deck = with("CHARACTER.REGENT", &["BRIMSTONE"], &["ARSENAL"]);
    for brimstone_first in [false, true] {
        admit_facts(&ordered(&arsenal_deck, brimstone_first, true)).unwrap_or_else(|missing| {
            panic!("vouched, Brimstone first {brimstone_first}: {missing:?}")
        });
        let missing = admit_facts(&ordered(&arsenal_deck, brimstone_first, false))
            .expect_err("an unvouched inventory beside a reachable Arsenal refuses");
        assert!(missing.iter().any(|item| item == arsenal), "{missing:?}");
    }
    // Without Brimstone the same Arsenal deck admits: the fence is the pair.
    admit(&with("CHARACTER.REGENT", &[], &["ARSENAL"]))
        .unwrap_or_else(|missing| panic!("Arsenal alone: {missing:?}"));
    // No Arsenal card, but an Arsenal power already live on the player.
    let brimstone_deck = with("CHARACTER.REGENT", &["BRIMSTONE"], &[]);
    for vouched in [true, false] {
        let opening = open_facts(&ordered(&brimstone_deck, false, vouched)).unwrap();
        let catalog =
            crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
        let mut state =
            crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
        crate::engine::admit(&opening.document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("Regent Brimstone: {refusal}"));
        state.powers.set(
            crate::ids::PowerId::Arsenal,
            crate::powers::SlotWire::Int,
            1,
        );
        assert!(
            state
                .fanouts
                .set_local_generated_power_order(&[crate::ids::PowerId::Arsenal])
        );
        let admitted = crate::engine::admit(&opening.document, &state, &catalog);
        if vouched {
            admitted.unwrap_or_else(|refusal| panic!("vouched live Arsenal: {refusal}"));
        } else {
            let refusal = admitted.expect_err("an unvouched live Arsenal refuses beside Brimstone");
            assert!(
                refusal.missing().any(|item| item.to_string() == arsenal),
                "{refusal:?}"
            );
        }
    }

    // The closure is the OWNER's pool: a Necrobinder catalog does not hold
    // the Regent Attacks a Regent owner would draw, so that state refuses.
    let opening = open(&crossbow_case("CHARACTER.NECROBINDER", false)).unwrap();
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
    let mut state =
        crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
    state.reward_card_pool = Some(crate::catalog::RewardPool::Regent);
    let refusal = crate::engine::admit(&opening.document, &state, &catalog)
        .expect_err("another owner's pool is not in the closure");
    assert!(
        refusal
            .missing()
            .any(|item| item.to_string() == "argument shape at Crossbow generation closure"),
        "{refusal:?}"
    );
}

// ---------------------------------------------------------------------------
// Toolbox, Sling of Courage, and Silent/Defect owner pools (#2827 item B)
// ---------------------------------------------------------------------------
//
// The Coach's synthetic roots reach all three. Every digest below was printed
// by the oracle with the recipe above `empty_belt_case`, on `empty_belt_case`
// with the mutation [`coach_case`] names.

/// The empty-belt fixture as `character` (when given), holding `relics` and
/// `cards` (both appended), under the fully unlocked profile (every epoch of
/// `boundary::FULLY_UNLOCKED_CARD_POOL_EPOCHS`) when `full_profile`, with a
/// recorded `combat_orbs` stream at counter 0 when `orbs`.
///
/// Mutation: `p['relics'].append({'floor_added_to_deck': 1, 'id': r})`,
/// `p['deck'].append({'floor_added_to_deck': 1, 'id': c})`,
/// `p['unlock_state']['unlocked_epochs'] = ['EPOCH.' + e for e in EPOCHS]`, and
/// `save['rng']['rngs']['combat_orbs'] = RunRngSet(seed).rngs['CombatOrbs']`'s
/// counter-0 words.
fn coach_case(
    character: Option<&str>,
    relics: &[&str],
    cards: &[&str],
    full_profile: bool,
    orbs: bool,
) -> Value {
    let mut case = empty_belt_case();
    let player = &mut case["save"]["players"][0];
    if let Some(character) = character {
        player["character_id"] = Value::from(character);
    }
    for id in relics {
        player["relics"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"floor_added_to_deck": 1, "id": id}));
    }
    for id in cards {
        player["deck"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"floor_added_to_deck": 1, "id": id}));
    }
    if full_profile {
        player["unlock_state"]["unlocked_epochs"] = Value::Array(
            crate::boundary::FULLY_UNLOCKED_CARD_POOL_EPOCHS
                .iter()
                .map(|epoch| Value::from(format!("EPOCH.{epoch}")))
                .collect(),
        );
    }
    if orbs {
        let seed = case["save"]["rng"]["seed"].as_str().unwrap().to_string();
        let words = crate::rng::run_stream_at_zero(&seed, "combat_orbs").words;
        case["save"]["rng"]["rngs"]["combat_orbs"] = serde_json::json!({
            "counter": 0, "s0": words[0], "s1": words[1], "s2": words[2], "s3": words[3]});
    }
    case
}

fn with_node_type(mut case: Value, node_type: &str) -> Value {
    case["node_type"] = Value::from(node_type);
    case
}

/// `RELIC.TOOLBOX`'s turn-1 choice opens where the oracle roots it, and the
/// pending three-card Colorless choice is the oracle's byte for byte.
///
/// The body is `engine::relics::before_hand_draw`'s turn-1 Toolbox pause; the
/// opening reaches it through `engine::deal_opening_hand`. The three owners
/// the oracle roots it for under a full profile each open to its digest.
///
/// v0.114.0: each of the three digests moved by `player.total_floor: 2` alone
/// (diffed against the v0.113.1 crate's document). Mythic Form lost its
/// `get_CanBeGeneratedInCombat` false override, so the full-profile closure
/// now reaches Mythic Form and through it The Tower, the reader of
/// `RunState.TotalFloor`, and the opening records the room's floor
/// (`entry::opening::room_total_floor`).
#[test]
fn toolbox_opens_and_matches_the_oracle() {
    for (character, digest) in [
        (
            None,
            "623421934bf96f0bb2cc547b9191a9501a056020cf605ea2f8fd0b58b27b3cec",
        ),
        (
            Some("CHARACTER.SILENT"),
            "b69a62c1b67ea97fa83da0f284c8cf133ef073de46ac0471d21c68f96c12b20d",
        ),
        (
            Some("CHARACTER.REGENT"),
            "9194dbb61769cddcccd807952cf26a33da30fdceb63be760e201a86f9ae933d3",
        ),
    ] {
        let case = coach_case(character, &["RELIC.TOOLBOX"], &[], true, true);
        let opening =
            open(&case).unwrap_or_else(|err| panic!("{character:?} Toolbox opens: {err}"));
        // Toolbox's full-profile Colorless closure reaches Voltaic for every
        // owner here.
        assert_eq!(
            without_generated_voltaic_seed(&opening.document, true).differential_digest(),
            digest,
            "{character:?}"
        );
    }

    // #3392: a turn start that parks on a SetupPlayerTurn choice took
    // native's opening checksum at that pause, and never reaches the
    // synchronous pre-AutoPre boundary: a recording opening reports nothing,
    // so the census compares the parked root itself.
    let case = coach_case(None, &["RELIC.TOOLBOX"], &[], true, true);
    let recorded = build_opening(
        &entry_facts(&case),
        &OpeningOptions {
            record_native_checkpoints: true,
            ..OpeningOptions::default()
        },
    )
    .unwrap_or_else(|err| panic!("Toolbox opens: {err}"));
    assert!(
        recorded.document.player.contains_key("pending"),
        "the opening parks"
    );
    assert_eq!(recorded.native_checkpoints, Some(Vec::new()));
}

/// #4293: a non-Fool's Shoot card dealt into the opening Hand gave it an
/// arrow slot (`CardPile::AddInternal` v0.113.1 RVA `0x135eac`), and native's
/// "After player turn start" checksum holds it (YCA3R5TSC8JD n18). The
/// recorded boundary is settled before it is observed, and the opened
/// document carries the slot too.
#[test]
fn an_opening_hand_shoot_card_gives_a_non_fool_its_slot() {
    let case = coach_case(None, &[], &["CARD.QUICK_SHOT"; 6], true, true);
    let opening = build_opening(
        &entry_facts(&case),
        &OpeningOptions {
            record_native_checkpoints: true,
            ..OpeningOptions::default()
        },
    )
    .expect("an Ironclad with Quick Shots opens");
    assert!(
        opening.document.piles["hand"]
            .iter()
            .any(|card| card.id == "QUICK_SHOT"),
        "this seed must deal a Quick Shot for the witness"
    );
    let slots = |document: &crate::canonical::CanonicalStateV2| {
        document
            .player
            .get("fool_arrows")
            .map(|arrows| arrows[0].as_array().unwrap().len())
    };
    assert_eq!(slots(&opening.document), Some(1));
    let checkpoints = opening.native_checkpoints.expect("recorded");
    let [checkpoint] = checkpoints.as_slice() else {
        panic!("one turn-one boundary: {checkpoints:?}");
    };
    assert_eq!(
        checkpoint.kind,
        crate::engine::native_checkpoint::NativeCheckpointKind::AfterPlayerTurnStart
    );
    assert_eq!(slots(checkpoint.state.as_ref().unwrap()), Some(1));
}

/// #3404, #4293: a deferring deal may park before the hand draw only on a
/// choice whose answer applies the fixup. Toolbox's turn-one choice is one
/// (#4293): the deferring deal parks on it with the Draw pile it was handed,
/// and the generic refusal is left for any other pause.
#[test]
fn a_deferring_deal_parks_on_toolbox_with_the_pile_it_was_handed() {
    let case = coach_case(None, &["RELIC.TOOLBOX"], &[], true, true);
    let built = pre_hook(&case).expect("the Toolbox pre-hook builds");
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&built.document)
        .expect("the pre-hook builds a catalog");
    for dominion in [None, Some(crate::dread::Dominion::KnowledgeDemon)] {
        let mut state = crate::boundary::HotBoundary::from_canonical(&built.document, &catalog)
            .expect("the pre-hook hydrates");
        if dominion.is_some() {
            // #4285: Toolbox's park precedes the Dominion's own choice; the
            // Toolbox resume reaches it.
            state.fanouts.set_dread(true);
            state.fanouts.set_dominion(dominion);
        }
        let draw = state.piles.get(crate::hot::PileId::Draw).clone();
        crate::engine::deal_opening_hand_deferring_turn_one_fixup(
            &mut state,
            &catalog,
            &mut Vec::new(),
        )
        .unwrap_or_else(|refusal| panic!("{dominion:?}: {refusal}"));
        assert!(crate::engine::relics::toolbox_choice_is_parked(&state));
        assert_eq!(
            state.piles.get(crate::hot::PileId::Draw),
            &draw,
            "{dominion:?}"
        );
    }
}

/// #3404, #4285: a deferring deal that parks before the hand draw on a
/// choice whose answer does not apply the fixup still refuses rather than
/// publish a pile the fixup never reached; under the Knowledge Demon
/// Dominion the same park is ahead of the Dominion's own choice and refuses
/// under the Dread name. Since #4293 Toolbox's park is admitted, so the
/// witness is a different `BeforeHandDraw` choice: Foregone Conclusion's
/// selection from Draw, driven directly on a pre-hook state (no opening
/// reaches turn one holding that power).
#[test]
fn a_deferring_deal_that_parks_on_another_choice_before_the_hand_draw_refuses() {
    let case = empty_belt_case();
    let built = pre_hook(&case).expect("the pre-hook builds");
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&built.document)
        .expect("the pre-hook builds a catalog");
    for dominion in [None, Some(crate::dread::Dominion::KnowledgeDemon)] {
        let mut state = crate::boundary::HotBoundary::from_canonical(&built.document, &catalog)
            .expect("the pre-hook hydrates");
        if dominion.is_some() {
            state.fanouts.set_dread(true);
            state.fanouts.set_dominion(dominion);
        }
        state.powers.set(
            crate::ids::PowerId::Foregone,
            crate::powers::SlotWire::Int,
            1,
        );
        assert!(
            state
                .fanouts
                .register_before_hand_draw(crate::ids::PowerId::Foregone)
        );
        let result = crate::engine::deal_opening_hand_deferring_turn_one_fixup(
            &mut state,
            &catalog,
            &mut Vec::new(),
        );
        assert!(state.pending.is_some(), "{dominion:?}: Foregone parked");
        let expected = if dominion.is_some() {
            crate::engine::EngineRefusal::DreadNotModeled(
                "Knowledge Demon Dominion behind another choice before the hand draw",
            )
        } else {
            crate::engine::EngineRefusal::MalformedArgs(
                "deferred turn-one fixup before the hand draw",
            )
        };
        assert_eq!(result, Err(expected));
    }
}

/// #4293: native takes the opening checksum at Toolbox's turn-one choice,
/// inside `Hook.BeforeHandDraw` and ahead of the turn-one fixup
/// (`<SetupPlayerTurn>d__104` v0.113.1 RVA `0x452684` IL_0177, IL_0285-
/// IL_0360), so the Innate cards are still where the shuffle left them
/// (YCA3R5TSC8JD nodes 39, 44 and 48). The opening publishes that pile, and
/// answering the choice applies the fixup: both Innate Backstabs are dealt.
#[test]
fn a_toolbox_pause_holds_the_shuffled_pile_and_the_answer_fixes_it() {
    let case = coach_case(
        None,
        &["RELIC.TOOLBOX"],
        &["CARD.BACKSTAB", "CARD.BACKSTAB"],
        true,
        true,
    );
    let built = pre_hook(&case).expect("the Toolbox pre-hook builds");
    let shuffled: Vec<String> = built.document.piles["draw"]
        .iter()
        .map(|card| card.id.clone())
        .collect();
    assert_ne!(
        &shuffled[..2],
        ["BACKSTAB", "BACKSTAB"],
        "this seed must shuffle an Innate card below the top for the witness"
    );
    let opening = open(&case).expect("Toolbox with Innate cards opens");
    assert_eq!(
        opening.document.player["pending"][1],
        serde_json::json!("TOOLBOX")
    );
    assert!(opening.document.piles.get("hand").is_none_or(Vec::is_empty));
    let parked: Vec<String> = opening.document.piles["draw"]
        .iter()
        .map(|card| card.id.clone())
        .collect();
    assert_eq!(parked, shuffled, "the parked Draw pile is the shuffled one");

    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
    let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
    let pick = crate::engine::legal_actions(&state, &catalog)
        .into_iter()
        .find(|action| matches!(action, crate::engine::Action::Select { .. }))
        .expect("Toolbox offers a pick");
    let next = crate::engine::apply_action(&state, &catalog, &pick)
        .expect("the answer resolves")
        .state;
    let hand: Vec<_> = next
        .piles
        .get(crate::hot::PileId::Hand)
        .as_slice()
        .iter()
        .map(|card| catalog.spec(card.atom).unwrap().identity.id)
        .collect();
    assert_eq!(
        hand.iter()
            .filter(|id| **id == crate::ids::CardId::Backstab)
            .count(),
        2,
        "the fixup put both Innate cards on top before the draw: {hand:?}"
    );
}

/// #4293: the two Toolbox pauses the answer cannot finish exactly refuse by
/// name. Ghost Seed keeps the build-time fixup, so its parked pile is already
/// fixed and the answer's fixup would move the two Innate cards again.
#[test]
fn a_toolbox_pause_over_a_build_time_innate_fixup_refuses() {
    let case = coach_case(
        None,
        &["RELIC.TOOLBOX", "RELIC.GHOST_SEED"],
        &["CARD.BACKSTAB", "CARD.BACKSTAB"],
        true,
        true,
    );
    let refusal = open(&case).map(|_| ()).unwrap_err().to_string();
    assert!(
        refusal.contains("Toolbox's turn-one choice over a build-time Innate fixup"),
        "{refusal}"
    );
    // A charged Tea of Discourtesy defers under the shuffled uid stamping,
    // which the parked root's deal reading cannot invert.
    let mut tea = coach_case(
        None,
        &["RELIC.TOOLBOX"],
        &["CARD.BACKSTAB", "CARD.BACKSTAB"],
        true,
        true,
    );
    relic(
        &mut tea,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "RELIC.TEA_OF_DISCOURTESY",
            "props": {"ints": [{"name": "CombatsLeft", "value": 1}]}}),
    );
    let refusal = open(&tea).map(|_| ()).unwrap_err().to_string();
    assert!(
        refusal.contains("charged Tea of Discourtesy's deferred fixup"),
        "{refusal}"
    );
}

/// #3756 witness, both orders of the pair: Pollinous Core behind Toolbox in a
/// vouched inventory opens at Toolbox's choice with the Core's counter not yet
/// advanced, and answering the choice advances it and deals the Hand
/// (`PollinousCore::BeforeHandDraw` `0x9998c` IL_001b-0026 after
/// `Toolbox/<BeforeHandDraw>d__4::MoveNext` `0x332adc`). A saved counter of 3
/// is the turn the Core grants its two cards, behind the pause like the rest.
/// Either order unvouched refuses by name.
///
/// Pollinous Core recorded first opens too (#3635): the Core has counted at
/// the pause, so a saved three is published as four, `Turns`, which the hand
/// draw reads and resets after the answer. Native, the harness on the
/// v0.111.0 DLL: `TurnsSeen` at the pause is 1 and 4 with the Core first, 0
/// and 3 with Toolbox first; after the answer 0 with seven dealt from three,
/// in both orders.
#[test]
fn pollinous_core_behind_toolbox_follows_a_vouched_inventory() {
    const TOOLBOX: &str = "RELIC.TOOLBOX";
    const CORE: &str = "RELIC.POLLINOUS_CORE";
    let case = |order: [&str; 2], seen: i64| {
        let mut case = coach_case(None, &[], &[], true, true);
        for id in order {
            let mut row = serde_json::json!({"floor_added_to_deck": 1, "id": id});
            if id == CORE {
                row["props"] = serde_json::json!({"ints": [{"name": "TurnsSeen", "value": seen}]});
            }
            relic(&mut case, row);
        }
        case
    };
    let open_in = |order: [&str; 2], seen: i64, vouched: bool| {
        let mut facts = entry_facts(&case(order, seen));
        facts.relic_entry.dispatch_ordered = vouched;
        build_opening(&facts, &OpeningOptions::default())
    };
    for (order, seen, after, dealt) in [
        ([TOOLBOX, CORE], 0, 1, 5),
        ([TOOLBOX, CORE], 3, 0, 7),
        ([CORE, TOOLBOX], 0, 1, 5),
        ([CORE, TOOLBOX], 3, 0, 7),
    ] {
        let opening = open_in(order, seen, true)
            .unwrap_or_else(|refusal| panic!("{order:?} TurnsSeen {seen} opens: {refusal}"));
        assert_eq!(generation_options(&opening.document).len(), 3);
        let at_pause = if order[0] == CORE { seen + 1 } else { seen };
        assert_eq!(
            opening.document.player.get("pollinous_core"),
            Some(&Value::from(at_pause)),
            "{order:?} TurnsSeen {seen}: the Core has run at Toolbox's pause only when recorded first"
        );
        assert_eq!(hand_size(&opening.document), 0, "TurnsSeen {seen}");
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
            .expect("the opened document builds a catalog");
        let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .expect("the opened document hydrates");
        crate::engine::admit(&opening.document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("TurnsSeen {seen} is admitted: {refusal}"));
        let pick = crate::engine::legal_actions(&state, &catalog)
            .into_iter()
            .find(|action| matches!(action, crate::engine::Action::Select { .. }))
            .expect("Toolbox offers a pick");
        let next = crate::engine::apply_action(&state, &catalog, &pick)
            .unwrap_or_else(|refusal| panic!("TurnsSeen {seen} resolves: {refusal}"))
            .state;
        assert!(next.pending.is_none());
        assert_eq!(next.pollinous_core(), after, "TurnsSeen {seen}");
        assert_eq!(
            next.piles.get(crate::hot::PileId::Hand).as_slice().len(),
            dealt + 1,
            "TurnsSeen {seen}: the deal plus Toolbox's card"
        );
    }
    let refused = OpeningRefusal::RelicCombinationRefused {
        relics: vec![TOOLBOX.to_string(), CORE.to_string()],
        reason: "Toolbox's same-BeforeHandDraw relic order is unrecorded",
    };
    for (order, vouched) in [([CORE, TOOLBOX], false), ([TOOLBOX, CORE], false)] {
        assert_eq!(
            open_in(order, 0, vouched).unwrap_err(),
            refused,
            "{order:?} vouched={vouched}"
        );
    }
    // Pendulum beside them refuses on an unvouched inventory.
    let mut pendulum = coach_case(None, &[TOOLBOX, "RELIC.PENDULUM"], &[], true, true);
    relic(
        &mut pendulum,
        serde_json::json!({"floor_added_to_deck": 1, "id": CORE}),
    );
    let mut facts = entry_facts(&pendulum);
    facts.relic_entry.dispatch_ordered = false;
    assert_eq!(
        build_opening(&facts, &OpeningOptions::default()).unwrap_err(),
        OpeningRefusal::RelicCombinationRefused {
            relics: vec![
                TOOLBOX.to_string(),
                "RELIC.PENDULUM".to_string(),
                CORE.to_string()
            ],
            reason: "Toolbox's same-BeforeHandDraw relic order is unrecorded",
        }
    );
}

/// #3635: Toolbox beside each turn-one `BeforeHandDraw` card writer, in both
/// recorded orders of a vouched inventory.
///
/// The opening publishes Toolbox's choice with exactly the relics recorded
/// ahead of it run: a writer ahead has its cards in the piles (and passes the
/// uid check as the walk's prefix), one behind has added nothing yet. The
/// answer then adds Toolbox's card and runs the writer behind it, so the Hand
/// holds the two in recorded order. Native, the harness on the v0.111.0 DLL
/// with the game's selector pending: the same split at the pause for Ninja
/// Scroll, Radiant Pearl, Funerary Mask, Blessed Antler and Jeweled Mask on
/// either side, and the same Hand after the first option is picked
/// (`engine::relics`' `toolbox_pauses_the_before_hand_draw_walk_where_the_game_does`
/// asserts the game's piles).
#[test]
fn toolbox_opens_beside_its_before_hand_draw_peers_as_recorded() {
    use crate::hot::PileId;
    use crate::ids::CardId;
    const TOOLBOX: &str = "RELIC.TOOLBOX";
    for (peer, id, count, into_hand) in [
        ("RELIC.NINJA_SCROLL", CardId::Shiv, 3, true),
        ("RELIC.RADIANT_PEARL", CardId::Luminesce, 1, true),
        ("RELIC.FUNERARY_MASK", CardId::Soul, 3, false),
        ("RELIC.BLESSED_ANTLER", CardId::Dazed, 3, false),
    ] {
        for peer_first in [true, false] {
            let ids = if peer_first {
                [peer, TOOLBOX]
            } else {
                [TOOLBOX, peer]
            };
            let what = format!("{ids:?}");
            let mut facts = entry_facts(&coach_case(None, &ids, &[], true, true));
            facts.relic_entry.dispatch_ordered = true;
            let opening = open_facts(&facts).unwrap_or_else(|refusal| panic!("{what}: {refusal}"));
            assert_eq!(generation_options(&opening.document).len(), 3, "{what}");
            let catalog =
                crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
            let state =
                crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
            crate::engine::admit(&opening.document, &state, &catalog)
                .unwrap_or_else(|refusal| panic!("{what} is admitted: {refusal}"));
            let added = |state: &crate::hot::HotState, pile: PileId| {
                state
                    .piles
                    .get(pile)
                    .as_slice()
                    .iter()
                    .filter(|card| catalog.spec(card.atom).unwrap().identity.id == id)
                    .count()
            };
            let at_pause = added(&state, PileId::Hand) + added(&state, PileId::Draw);
            assert_eq!(at_pause, if peer_first { count } else { 0 }, "{what}");
            let pick = crate::engine::legal_actions(&state, &catalog)
                .into_iter()
                .find(|action| matches!(action, crate::engine::Action::Select { .. }))
                .expect("Toolbox offers a pick");
            let next = crate::engine::apply_action(&state, &catalog, &pick)
                .unwrap_or_else(|refusal| panic!("{what} resolves: {refusal}"))
                .state;
            assert!(next.pending.is_none(), "{what}");
            assert_eq!(
                added(&next, PileId::Hand) + added(&next, PileId::Draw),
                count,
                "{what}"
            );
            if into_hand {
                let hand = next.piles.get(PileId::Hand).as_slice();
                let first = hand
                    .iter()
                    .position(|card| catalog.spec(card.atom).unwrap().identity.id == id)
                    .unwrap();
                // Toolbox's card is the one Hand card ahead of the writer's
                // when Toolbox is recorded first, and directly behind them
                // otherwise.
                assert_eq!(first, usize::from(!peer_first), "{what}");
                let toolbox_card = if peer_first { hand[count] } else { hand[0] };
                assert_ne!(
                    catalog.spec(toolbox_card.atom).unwrap().identity.id,
                    id,
                    "{what}"
                );
                assert!(
                    toolbox_card.uid >= state.next_card_uid,
                    "{what}: Toolbox's card is minted on the answer"
                );
            }
            // Unvouched, the pair refuses by name.
            facts.relic_entry.dispatch_ordered = false;
            assert!(
                matches!(
                    open_facts(&facts),
                    Err(OpeningRefusal::RelicCombinationRefused { .. })
                ),
                "{what} unvouched"
            );
        }
    }
}

/// #3635: `pre_deal_walk` lists the opening's pre-deal writers in the order
/// the engine runs them, and the uid check holds a document to that order.
#[test]
fn the_pre_deal_walk_follows_the_recorded_order_and_the_uid_check_holds_it() {
    use super::{PreDealSegment, PreDealWalk, check_card_identity_allocation, pre_deal_walk};
    let owned = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    let hand = |count, id| PreDealSegment::Hand {
        count,
        id: Some(id),
    };
    let draw = |id| PreDealSegment::Draw { count: 3, id };
    // Recorded order, cut at Toolbox: its choice is where the opening stops.
    let recorded = owned(&[
        "RELIC.RADIANT_PEARL",
        "RELIC.PENDULUM",
        "RELIC.BLESSED_ANTLER",
        "RELIC.JEWELED_MASK",
        "RELIC.NINJA_SCROLL",
        "RELIC.TOOLBOX",
        "RELIC.FUNERARY_MASK",
    ]);
    let walk = pre_deal_walk(&recorded, true, false);
    assert_eq!(
        walk.segments,
        [
            hand(1, "LUMINESCE"),
            draw("DAZED"),
            PreDealSegment::DeckPower,
            hand(3, "SHIV")
        ]
    );
    assert_eq!(walk.jeweled_mask_hand_index(), Some(1));
    assert_eq!(
        PreDealWalk {
            deck_head: 2,
            ..walk
        }
        .jeweled_mask_hand_index(),
        Some(3)
    );
    // Unvouched: the fixed sequence, where Toolbox comes first.
    assert_eq!(pre_deal_walk(&recorded, false, false).segments, []);
    let no_toolbox = owned(&["RELIC.RADIANT_PEARL", "RELIC.FUNERARY_MASK"]);
    assert_eq!(
        pre_deal_walk(&no_toolbox, false, false).segments,
        [draw("SOUL"), hand(1, "LUMINESCE")]
    );
    assert_eq!(
        pre_deal_walk(&no_toolbox, true, false).segments,
        [hand(1, "LUMINESCE"), draw("SOUL")]
    );
    assert_eq!(
        pre_deal_walk(&no_toolbox, true, false).jeweled_mask_hand_index(),
        None
    );
    assert!(pre_deal_walk(&owned(&["RELIC.WHISPERING_EARRING"]), true, false).whispering_earring);
    // A charged Tea of Discourtesy runs in `BeforeCombatStart`, strictly before
    // `BeforeHandDraw` peers such as Ninja Scroll.
    let tea = owned(&["RELIC.TEA_OF_DISCOURTESY", "RELIC.NINJA_SCROLL"]);
    assert_eq!(
        pre_deal_walk(&tea, true, true).segments,
        [
            PreDealSegment::Draw {
                count: 2,
                id: "DAZED"
            },
            hand(3, "SHIV"),
        ]
    );
    assert_eq!(pre_deal_walk(&tea, true, false).segments, [hand(3, "SHIV")]);

    // The check, on the document a vouched Scroll-then-Pearl save opens to:
    // it holds under its own walk and refuses under the other order, where
    // the first uid past the deck would be the Luminesce's.
    let case = with_relics("RELIC.NINJA_SCROLL", "RELIC.RADIANT_PEARL");
    let opening = open(&case).expect("the vouched pair opens");
    let deck = opening.document.piles["hand"].len() + opening.document.piles["draw"].len() - 4;
    let expected: Vec<Option<u64>> = opening.document.piles["hand"][4..]
        .iter()
        .chain(&opening.document.piles["draw"])
        .map(|card| card.uid)
        .collect();
    assert_eq!(expected.len(), deck);
    let scroll_first = owned(&["RELIC.NINJA_SCROLL", "RELIC.RADIANT_PEARL"]);
    let pearl_first = owned(&["RELIC.RADIANT_PEARL", "RELIC.NINJA_SCROLL"]);
    check_card_identity_allocation(
        &opening.document,
        &expected,
        pre_deal_walk(&scroll_first, true, false),
    )
    .expect("the document's own walk");
    let refusal = check_card_identity_allocation(
        &opening.document,
        &expected,
        pre_deal_walk(&pearl_first, true, false),
    )
    .unwrap_err();
    assert_eq!(refusal.class(), "card_identity_allocation_diverged");
    assert!(refusal.to_string().contains("should head it"), "{refusal}");
    // An allocator short of the walk refuses too.
    let mut short = opening.document.clone();
    short
        .player
        .insert("next_card_uid".to_string(), Value::from(deck as u64 + 3));
    assert!(
        check_card_identity_allocation(
            &short,
            &expected,
            pre_deal_walk(&scroll_first, true, false)
        )
        .is_err()
    );
}

/// Toolbox's gates refuse by name.
///
/// Oracle messages: *"Toolbox requires the explicitly fully-unlocked owner
/// card pool"* with no profile (the oracle also refused a partial one; #3325
/// admits it, see [`toolbox_offers_the_recorded_colorless_pool_for_every_owner`]); *"TOOLBOX with
/// same-BeforeHandDraw relic peers ['PENDULUM']"* (the oracle refused
/// `['POLLINOUS_CORE']` too; #3756 admits it on its recorded order);
/// *"CombatOrbGeneration counter unknown for this fight (consumers:
/// generation-relic card pools)"* with no `combat_orbs` stream.
#[test]
fn toolbox_refuses_where_the_oracle_does() {
    {
        let refusal = open(&coach_case(None, &["RELIC.TOOLBOX"], &[], false, true))
            .expect_err("no profile refuses");
        assert_eq!(refusal.class(), "generation_pool_partial_unlock");
    }
    // Every same-hook peer is walked in the recorded order of a vouched
    // inventory (#3635, `toolbox_opens_beside_its_before_hand_draw_peers_as_recorded`);
    // an unvouched one refuses each of them.
    let peer = "RELIC.PENDULUM";
    let mut unvouched = entry_facts(&coach_case(None, &["RELIC.TOOLBOX", peer], &[], true, true));
    unvouched.relic_entry.dispatch_ordered = false;
    assert_eq!(
        open_facts(&unvouched).unwrap_err(),
        OpeningRefusal::RelicCombinationRefused {
            relics: vec!["RELIC.TOOLBOX".to_string(), peer.to_string()],
            reason: "Toolbox's same-BeforeHandDraw relic order is unrecorded",
        }
    );
    assert_eq!(
        open(&coach_case(None, &["RELIC.TOOLBOX"], &[], true, false)).unwrap_err(),
        OpeningRefusal::CombatStreamAbsent {
            stream: "combat_orbs"
        }
    );
    // No recorded owner: the oracle's "requires a recorded owner
    // CharacterCardPool".
    let mut ownerless = coach_case(None, &["RELIC.TOOLBOX"], &[], true, true);
    ownerless["save"]["players"][0]
        .as_object_mut()
        .unwrap()
        .remove("character_id");
    assert_eq!(
        open(&ownerless).unwrap_err().class(),
        "generation_pool_unmodeled"
    );
}

/// Toolbox's three options are character-blind and follow the recorded
/// Colorless profile (#3325).
///
/// `Toolbox/<BeforeHandDraw>d__4::MoveNext` (v0.111.0 RVA `0x332adc`) loads
/// the static `CardPool<ColorlessCardPool>` (IL_005e) and the owner's
/// `UnlockState` (IL_0063-IL_0069) into `GetUnlockedCards` (IL_007e) before
/// `GetDistinctForCombat(.., 3, CombatCardGeneration)` (IL_00a8). So on one
/// seed every owner class is offered the SAME three cards, all from the
/// fully-unlocked Colorless pool; and a recorded profile hiding
/// `COLORLESS5_EPOCH` (and, since the oracle's Ironclad conjunct is gone,
/// `IRONCLAD2_EPOCH`) opens on that profile's 47-card pool.
#[test]
fn toolbox_offers_the_recorded_colorless_pool_for_every_owner() {
    use crate::steps::neutral::colorless_generation_pool;
    let full = colorless_generation_pool(None);
    let ids = |options: Vec<String>| -> Vec<crate::ids::CardId> {
        options
            .iter()
            .map(|option| crate::ids::CardId::from_str(option).unwrap())
            .collect()
    };
    let reference = ids(generation_options(
        &open(&coach_case(None, &["RELIC.TOOLBOX"], &[], true, true))
            .expect("the default owner opens")
            .document,
    ));
    assert_eq!(reference.len(), 3);
    assert!(
        reference.iter().all(|id| full.contains(id)),
        "{reference:?}"
    );
    for character in [
        "CHARACTER.IRONCLAD",
        "CHARACTER.SILENT",
        "CHARACTER.DEFECT",
        "CHARACTER.NECROBINDER",
        "CHARACTER.REGENT",
    ] {
        let opening = open(&coach_case(
            Some(character),
            &["RELIC.TOOLBOX"],
            &[],
            true,
            true,
        ))
        .unwrap_or_else(|err| panic!("{character} Toolbox opens: {err}"));
        assert_eq!(
            ids(generation_options(&opening.document)),
            reference,
            "{character}"
        );
    }

    let hidden = ["COLORLESS5_EPOCH", "IRONCLAD2_EPOCH"];
    let partial_epochs: Vec<&'static str> = crate::boundary::FULLY_UNLOCKED_CARD_POOL_EPOCHS
        .iter()
        .copied()
        .filter(|epoch| !hidden.contains(epoch))
        .collect();
    let partial_pool = colorless_generation_pool(Some(&partial_epochs));
    // v0.113.0 (#4181): +1, My Shinies joined `ColorlessCardPool::GenerateAllCards` (`0x104434` IL_0148).
    assert_eq!(partial_pool.len(), 48);
    for character in [None, Some("CHARACTER.SILENT"), Some("CHARACTER.REGENT")] {
        let mut case = coach_case(character, &["RELIC.TOOLBOX"], &[], true, true);
        case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = Value::Array(
            partial_epochs
                .iter()
                .map(|epoch| Value::from(format!("EPOCH.{epoch}")))
                .collect(),
        );
        let opening = open(&case)
            .unwrap_or_else(|err| panic!("{character:?} partial-profile Toolbox opens: {err}"));
        let options = ids(generation_options(&opening.document));
        assert_eq!(options.len(), 3);
        assert!(
            options.iter().all(|id| partial_pool.contains(id)),
            "{character:?} {options:?}"
        );
        assert_ne!(
            options, reference,
            "{character:?}: the shuffle is over 47 rows"
        );
    }
}

/// `RELIC.SLING_OF_COURAGE` applies two Strength on an elite node only, in the
/// oracle's room-entry order, and counts in the Ruined Helmet gate.
///
/// Oracle: *"RUINED_HELMET with distinct AfterRoomEntered Strength sources
/// [('RELIC.VAJRA', 1), ('RELIC.SLING_OF_COURAGE', 2)]"*; *"SLING_OF_COURAGE
/// room type provenance missing"* without a node type.
#[test]
fn sling_of_courage_opens_and_matches_the_oracle() {
    let sling = |relics: &[&str], node_type: &str| {
        with_node_type(coach_case(None, relics, &[], false, false), node_type)
    };
    for (relics, node_type, strength, digest) in [
        (
            &["RELIC.SLING_OF_COURAGE"][..],
            "elite",
            Some(2),
            "af4c2dcfc0d9fd2764060bcdc14532a39f68cbfd2718eba0b608ec20693d062b",
        ),
        (
            &["RELIC.SLING_OF_COURAGE"][..],
            "monster",
            None,
            "1c9425b745f0f19812a4471136f3e936dad5ec2493c84a251661ba52d387f7b1",
        ),
        (
            &["RELIC.SLING_OF_COURAGE"][..],
            "boss",
            None,
            "0f06bc8c7cfc30c1947e17e5f9127870dd998b401b9f4f8ca843b21746a2c485",
        ),
        (
            &["RELIC.SLING_OF_COURAGE", "RELIC.VAJRA"][..],
            "elite",
            Some(3),
            "090e6b775ad4e6273d1655e4c6255665fbf67ae36d1ff67beac7c35fb9023712",
        ),
        // A lone Sling doubled by Ruined Helmet: one source, so no order.
        (
            &["RELIC.SLING_OF_COURAGE", "RELIC.RUINED_HELMET"][..],
            "elite",
            Some(4),
            "f3302b5c2f37732f250a3332cb0dfc864c589c8afdea38809ba1ec6d2ac35b9a",
        ),
    ] {
        let opening = open(&sling(relics, node_type))
            .unwrap_or_else(|err| panic!("{relics:?} at {node_type} opens: {err}"));
        let hero_strength = opening
            .document
            .player
            .get("strength")
            .and_then(Value::as_i64);
        assert_eq!(hero_strength, strength, "{relics:?} at {node_type}");
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{relics:?} at {node_type}"
        );
    }
    assert_eq!(
        open(&sling(
            &[
                "RELIC.SLING_OF_COURAGE",
                "RELIC.VAJRA",
                "RELIC.RUINED_HELMET"
            ],
            "elite"
        ))
        .unwrap_err()
        .class(),
        "ruined_helmet_strength_order"
    );
    let mut untyped = empty_belt_case();
    relic(
        &mut untyped,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.SLING_OF_COURAGE"}),
    );
    let mut facts = entry_facts(&untyped);
    facts.node_type = None;
    assert_eq!(
        build_opening(&facts, &OpeningOptions::default()).unwrap_err(),
        OpeningRefusal::SlingOfCourageRoomTypeUnknown
    );
}

/// Silent and Defect owner-pool generators open and match the oracle
/// (#2827 item B), as the Necrobinder ones do: the owner pool is read at play
/// time, so the gate is the whole question and the documents are the oracle's.
/// The Splash rows record `combat_orbs`; without it the oracle refuses and the
/// opening roots, which is the pre-existing #2931 absent-stream gap every
/// owner shares.
#[test]
fn silent_and_defect_generators_open_and_match_the_oracle() {
    for (character, card, orbs, digest) in [
        (
            "CHARACTER.SILENT",
            "CARD.JACKPOT",
            false,
            "7d0aa48638514f6b0a6175df8d08a6811024de41b07d55936388074cb46813c4",
        ),
        (
            "CHARACTER.SILENT",
            "CARD.CALAMITY",
            false,
            "8573a7da503a7ed51013509342016311a6aeb8b55f1858f00a6bc4b18e52f5a6",
        ),
        (
            "CHARACTER.SILENT",
            "CARD.SPLASH",
            true,
            "ad7ac83fbddad459817c000a02ae977c7a39b0a9d06cc00983a647d9b006227f",
        ),
        (
            "CHARACTER.DEFECT",
            "CARD.DISCOVERY",
            false,
            "c89ee121b268a21b382f3e1416c1894542f656c284c79b6b8504cc0287f528ca",
        ),
        (
            "CHARACTER.DEFECT",
            "CARD.JACK_OF_ALL_TRADES",
            false,
            "81e9ec8927f310e9fb9bc81f68ee1effce2a411cd914c35ba9c7e796589b2f24",
        ),
        (
            "CHARACTER.DEFECT",
            "CARD.SPLASH",
            true,
            "56b0e50c4e82d1cb064d068e6c1123f14069401b19a86a763b2a86ac5515f80d",
        ),
    ] {
        let opening = open(&coach_case(Some(character), &[], &[card], true, orbs))
            .unwrap_or_else(|err| panic!("{character} {card} opens: {err}"));
        // Discovery draws the Defect pool, which holds Voltaic.
        assert_eq!(
            without_generated_voltaic_seed(&opening.document, card == "CARD.DISCOVERY")
                .differential_digest(),
            digest,
            "{character} {card}"
        );
    }
    // The profile gate reaches them as it reaches every owner. Since #3336 a
    // recorded partial profile opens (the oracle refused it on the Ironclad
    // epochs: "Jackpot requires the explicitly fully-unlocked owner card
    // pool"), and only an unrecorded one refuses.
    let mut partial = coach_case(
        Some("CHARACTER.SILENT"),
        &[],
        &["CARD.JACKPOT"],
        false,
        false,
    );
    partial["save"]["players"][0]["unlock_state"]["unlocked_epochs"] =
        serde_json::json!(["EPOCH.SILENT2_EPOCH"]);
    open(&partial).expect("a recorded partial profile opens (#3336)");
    let unrecorded = coach_case(
        Some("CHARACTER.SILENT"),
        &[],
        &["CARD.JACKPOT"],
        false,
        false,
    );
    assert_eq!(
        open(&unrecorded).unwrap_err().class(),
        "generation_pool_partial_unlock"
    );
}

/// `RELIC.MEAT_ON_THE_BONE` and `RELIC.POCKETWATCH` open and match the oracle
/// (#2827 item B): both window bodies are inert on turn one (the IL is cited
/// above `OPENING_WINDOW_RELIC_BODIES`). Pocketwatch beside Bag of Preparation
/// pins that turn one draws only the Bag's two extra cards.
#[test]
fn meat_on_the_bone_and_pocketwatch_open_and_match_the_oracle() {
    for (relics, hand, digest) in [
        (
            &["RELIC.MEAT_ON_THE_BONE"][..],
            5,
            "947c30d90e02cc02bdcccb8699637884e5422eda281636c84147c0dbda142a55",
        ),
        (
            &["RELIC.POCKETWATCH"][..],
            5,
            "14377e772b3c93e6deaf0d196af41407fcd1d5c493627ad21a902f12eb9940d1",
        ),
        (
            &["RELIC.POCKETWATCH", "RELIC.BAG_OF_PREPARATION"][..],
            7,
            "cd06fc39054b615506e1d844dbfb6ca3bbb6745f3f36ab351805b65277714e02",
        ),
    ] {
        let opening = open(&coach_case(None, relics, &[], false, false))
            .unwrap_or_else(|err| panic!("{relics:?} opens: {err}"));
        assert_eq!(hand_size(&opening.document), hand, "{relics:?}");
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{relics:?}"
        );
    }
}

/// An unobservable `CLONE` enchantment leaves the combat payload, as in the
/// oracle, and stays where Mystic Lighter or the Thieving Hopper can observe it
/// (#2827 item B; `retains_clone_enchantment` carries the IL).
///
/// Before this, a Clone deck opened with the enchantment on its copies and
/// `exact_piles` set, and the engine refused the document at load (*"entry
/// needs enchantment CLONE"*) where the oracle's document loads. Mutation:
/// `p['deck'].append({'floor_added_to_deck': 1, 'id': 'CARD.STRIKE_IRONCLAD',
/// 'enchantment': {'id': 'ENCHANTMENT.CLONE', 'amount': 4}})` (two Bash rows
/// for the pair case), on `empty_belt_case`, plus the relic or the encounter
/// named.
#[test]
fn a_clone_enchantment_is_kept_only_where_it_is_observable() {
    let clone_row = |id: &str| {
        serde_json::json!({"floor_added_to_deck": 1, "id": id,
                           "enchantment": {"id": "ENCHANTMENT.CLONE", "amount": 4}})
    };
    let with_rows = |rows: &[Value]| {
        let mut case = empty_belt_case();
        for row in rows {
            case["save"]["players"][0]["deck"]
                .as_array_mut()
                .unwrap()
                .push(row.clone());
        }
        case
    };
    let strike = with_rows(&[clone_row("CARD.STRIKE_IRONCLAD")]);
    let mut lighter = strike.clone();
    relic(
        &mut lighter,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.MYSTIC_LIGHTER"}),
    );
    let mut hopper = strike.clone();
    hopper["encounter_id"] = Value::from("ENCOUNTER.THIEVING_HOPPER_WEAK");
    for (name, case, kept, digest) in [
        (
            "alone",
            strike,
            false,
            "f38e6a8b69274ce713dc0485fbf240daa2651e1dfb7328aea615111ba3bc1b8d",
        ),
        (
            "two Bash",
            with_rows(&[clone_row("CARD.BASH"), clone_row("CARD.BASH")]),
            false,
            "145be30a1cf33144ef280bcba516be732d6e7aaaeb0ede5e2576e4931ae79afb",
        ),
        (
            "Mystic Lighter",
            lighter,
            true,
            "62c30402a39a919562a635990183657d96c26160b792dd913edfd4e9b2812f93",
        ),
        (
            "Thieving Hopper",
            hopper,
            true,
            "0285e3c3df458c417dfa32db2e2623c5e01da1be3b6f68caec180fb31fa92084",
        ),
    ] {
        let opening = open(&case).unwrap_or_else(|err| panic!("{name} opens: {err}"));
        let clones = opening
            .document
            .piles
            .values()
            .flatten()
            .filter(|card| {
                card.enchantment
                    .as_ref()
                    .and_then(|value| value.get(0))
                    .and_then(Value::as_str)
                    == Some("CLONE")
            })
            .count();
        assert_eq!(clones > 0, kept, "{name}");
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{name}"
        );
    }
}

/// `RELIC.UNSETTLING_LAMP` opens armed and matches the oracle (#2827 item B).
///
/// `lamp` is seeded from ownership (`PER_FIGHT_RELIC_STATE_SEEDED` carries the
/// `BeforeCombatStart` IL), and a turn-1 relic debuff does not trigger it,
/// because the doubling arms only for a card-sourced power: Bag of Marbles'
/// Vulnerable lands undoubled, before or after the lamp in inventory order.
#[test]
fn unsettling_lamp_opens_armed_and_matches_the_oracle() {
    for (relics, digest) in [
        (
            &["RELIC.UNSETTLING_LAMP"][..],
            "33dfc04964ea5aa9ce9f32e258badf90fd1138acaab75610fca638068d9bb4f3",
        ),
        (
            &["RELIC.UNSETTLING_LAMP", "RELIC.BAG_OF_MARBLES"][..],
            "52dd631e5257b71a8b14e01b80c4019fe628baadb58fc24ab32d7075bbeb90b7",
        ),
        (
            &["RELIC.BAG_OF_MARBLES", "RELIC.UNSETTLING_LAMP"][..],
            "38c1cda149afb948403db791ff9c95adb48dc2dd5ae0afec263a491df33221f5",
        ),
    ] {
        let opening = open(&coach_case(None, relics, &[], false, false))
            .unwrap_or_else(|err| panic!("{relics:?} opens: {err}"));
        assert_eq!(
            opening.document.player.get("lamp"),
            Some(&Value::Bool(true)),
            "{relics:?}"
        );
        assert_eq!(
            python_view(&opening.document).differential_digest(),
            digest,
            "{relics:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// RELIC.FENCING_MANUAL's turn-1 Forge (#3090)
// ---------------------------------------------------------------------------
//
// The Python oracle that printed the digests above was deleted (#2827 F3), so
// these witnesses assert the Forge's effects structurally against the
// untouched control, and pin the Rust document's digest only as a
// change-detector. Certification is the eval census against the game's own
// `.mcr` checksums (#1282 D1-D4), recorded on the PR.

/// Fencing Manual Forges 10 on the first turn-start walk.
///
/// `FencingManual/<AfterSideTurnStart>d__6::MoveNext` (`0x324a80`,
/// `ForgeCmd::Forge` at `IL_006c`); the body is
/// `engine::relics::fencing_manual_after_side_turn_start`. The deck holds no
/// Sovereign Blade, so the Forge generates the L0 Blade into the Hand's bottom
/// with the first uid past the entering deck and grows it by 10: the
/// control's hand plus one card whose payload says 20, and one generated-card
/// history tick. The opening's own identity-allocation check
/// (`check_card_identity_allocation`) passing is part of the witness: the
/// Blade is the single fresh uid and it is the Hand's tail.
#[test]
fn a_fencing_manual_save_forges_a_twenty_damage_blade_into_the_hand() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.FENCING_MANUAL")).expect("Fencing Manual opens");
    let control_hand = control.document.piles["hand"].clone();
    let forged_hand = opening.document.piles["hand"].clone();
    assert!(card_named(&control.document, "SOVEREIGN_BLADE").is_empty());
    assert_eq!(forged_hand.len(), control_hand.len() + 1);
    let blade = forged_hand.last().expect("the hand has a tail");
    assert_eq!(blade.id, "SOVEREIGN_BLADE");
    assert_eq!(blade.upgrade, 0);
    let deck = control.document.player["next_card_uid"].as_u64().unwrap();
    assert_eq!(blade.uid, Some(deck));
    assert_eq!(
        serde_json::to_value(blade).unwrap()["sovereign_blade"],
        serde_json::json!(["SOVEREIGN_BLADE", 20, 1])
    );
    assert_eq!(card_named(&opening.document, "SOVEREIGN_BLADE").len(), 1);
    assert_eq!(
        opening.document.player["next_card_uid"],
        Value::from(deck + 1)
    );
    assert_eq!(
        opening.document.player["owner_generated_cards_combat"],
        Value::from(1)
    );
    // Everything the deal put in Hand before the Forge is the control's.
    let ids = |cards: &[crate::canonical::CanonicalCardV2]| {
        cards
            .iter()
            .map(|card| (card.id.clone(), card.uid))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&forged_hand[..control_hand.len()]), ids(&control_hand));
    // The Forge draws no stream.
    assert_eq!(opening.document.rng, control.document.rng);
    assert_eq!(
        python_view(&opening.document).differential_digest(),
        FENCING_MANUAL_DIGEST,
        "Rust change-detector, not an oracle value"
    );
}

/// The Rust document digest for
/// [`a_fencing_manual_save_forges_a_twenty_damage_blade_into_the_hand`],
/// recorded 2026-09-25 (#3090) as a change-detector.
const FENCING_MANUAL_DIGEST: &str =
    "11e412fb34b3109401bbbebb49b3d068bd34e055163482f3dac966cf148b49a1";

/// The catalog interns the Blade only while the body can still fire (#3090,
/// `boundary.rs` beside Bellows): on the pre-deal document it is present
/// (this Ironclad deck has no Forge card of its own, so nothing else would),
/// and at turn 2, past the `TurnNumber <= 1` guard, it is not.
#[test]
fn the_catalog_interns_the_fencing_manual_blade_only_before_the_walk() {
    let blade = crate::catalog::CardIdentity {
        id: crate::ids::CardId::SovereignBlade,
        upgrade: 0,
        enchantment: None,
    };
    let control = pre_hook(&empty_belt_case()).expect("the control builds");
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&control.document)
        .expect("catalog builds");
    assert!(catalog.atom(&blade).is_none(), "control");

    let built = pre_hook(&with_relic("RELIC.FENCING_MANUAL")).expect("the pre-hook builds");
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&built.document)
        .expect("catalog builds");
    assert!(catalog.atom(&blade).is_some(), "turn 1, no Blade yet");
    assert!(catalog.is_reachable(blade));

    let mut later = built.document.clone();
    later.player.insert("turn".to_string(), Value::from(2));
    let catalog =
        crate::boundary::HotBoundary::catalog_from_canonical(&later).expect("catalog builds");
    assert!(catalog.atom(&blade).is_none(), "turn 2");

    // Past the walk the Blade is in a pile, and the gate adds nothing: the
    // post-opening document's catalog is the one its piles alone produce.
    let opened = open(&with_relic("RELIC.FENCING_MANUAL")).expect("Fencing Manual opens");
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opened.document)
        .expect("catalog builds");
    assert!(catalog.atom(&blade).is_some(), "the dealt Blade");
}

/// Every Fencing Manual same-hook arm, by direct call.
///
/// A vouched inventory passes in every order: the walk runs the hook's
/// relics as recorded (#3635). An unvouched one refuses Crossbow, Orange
/// Dough, Infused Core, and (for non-empty Ethereal owners: Necrobinder,
/// Regent, Defect) Big Hat (#3264); for Ironclad, Silent and Fool, Big Hat's
/// pool is empty so it writes nothing and commutes.
#[test]
fn every_fencing_manual_turn_start_order_arm_refuses_by_name() {
    const FM: &str = "RELIC.FENCING_MANUAL";
    const OD: &str = "RELIC.ORANGE_DOUGH";
    let check_for = |character: Option<&str>, inventory: &[&str], ordered: bool| {
        let relics: std::collections::BTreeSet<&str> = inventory.iter().copied().collect();
        super::fencing_manual_turn_start_peers_are_ordered(&relics, character, ordered)
            .err()
            .map(|refusal| match refusal {
                OpeningRefusal::RelicCombinationRefused { relics, .. } => relics,
                other => panic!("wrong refusal {other:?}"),
            })
    };
    let check = |inventory: &[&str], ordered: bool| {
        check_for(Some("CHARACTER.IRONCLAD"), inventory, ordered)
    };
    for peer in ["RELIC.CROSSBOW", "RELIC.INFUSED_CORE", OD] {
        for inventory in [[peer, FM], [FM, peer]] {
            assert_eq!(check(&inventory, true), None, "{inventory:?} vouched");
            assert_eq!(
                check(&inventory, false),
                Some(vec![FM.to_string(), peer.to_string()]),
                "{inventory:?} unvouched"
            );
        }
        assert_eq!(check(&[peer], false), None, "{peer} without Fencing Manual");
    }
    // Every observable peer is named, in table order.
    assert_eq!(
        check(&[OD, "RELIC.CROSSBOW", FM], false),
        Some(vec![
            FM.to_string(),
            "RELIC.CROSSBOW".to_string(),
            OD.to_string()
        ])
    );
    assert_eq!(check(&[OD, "RELIC.CROSSBOW", FM], true), None);
    // Same-hook peers whose writes commute with the Forge are admitted.
    for peer in [
        "RELIC.BIG_HAT",
        "RELIC.BRIMSTONE",
        "RELIC.LANTERN",
        "RELIC.BREAD",
        "RELIC.SYMBIOTIC_VIRUS",
    ] {
        for ordered in [false, true] {
            assert_eq!(check(&[FM, peer], ordered), None, "{peer}");
        }
    }
    for character in [
        Some("CHARACTER.NECROBINDER"),
        Some("CHARACTER.REGENT"),
        Some("CHARACTER.DEFECT"),
    ] {
        assert_eq!(
            check_for(character, &[FM, "RELIC.BIG_HAT"], false),
            Some(vec![FM.to_string(), "RELIC.BIG_HAT".to_string()]),
            "{character:?} unvouched"
        );
        assert_eq!(
            check_for(character, &[FM, "RELIC.BIG_HAT"], true),
            None,
            "{character:?} vouched"
        );
    }
    assert_eq!(check(&[FM], false), None);
}

/// Big Hat and Fencing Manual run in recorded `Player.Relics` order on Regent
/// (#3264, #3635): verified on native v0.113.1 (`sts2.dll` `a671e9ef…5fb`),
/// where `[BigHat, FencingManual]` puts `SOVEREIGN_BLADE` after the two
/// Ethereal cards and `[FencingManual, BigHat]` puts it ahead of them.
#[test]
fn big_hat_and_fencing_manual_follow_recorded_order_on_regent() {
    const REGENT: &str = "CHARACTER.REGENT";
    const FM: &str = "RELIC.FENCING_MANUAL";
    const HAT: &str = "RELIC.BIG_HAT";
    const BLADE: &str = "SOVEREIGN_BLADE";
    for (relics, blade_first) in [([FM, HAT], true), ([HAT, FM], false)] {
        let opening = open_owner_in_order(REGENT, &relics, true)
            .unwrap_or_else(|refusal| panic!("{relics:?} opens: {refusal}"));
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
            .expect("the opened document builds a catalog");
        let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .expect("the opened document hydrates");
        crate::engine::admit(&opening.document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("Regent {relics:?} is admitted: {refusal}"));
        let hand = &opening.document.piles["hand"];
        let tail: Vec<&str> = hand[hand.len() - 3..]
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        if blade_first {
            assert_eq!(tail[0], BLADE, "{relics:?}: {tail:?}");
            assert!(tail[1..].contains(&"DYING_STAR") && tail[1..].contains(&"VOID_FORM"));
        } else {
            assert_eq!(tail[2], BLADE, "{relics:?}: {tail:?}");
            assert!(tail[..2].contains(&"DYING_STAR") && tail[..2].contains(&"VOID_FORM"));
        }
        assert_eq!(
            open_owner_in_order(REGENT, &relics, false)
                .unwrap_err()
                .class(),
            "relic_combination_refused",
            "{relics:?} unvouched"
        );
    }
}

/// Fencing Manual's Forge on its recorded side of Crossbow's card (#3756).
///
/// `FencingManual/<AfterSideTurnStart>d__6` (RVA `0x324a80`, `ForgeCmd::Forge`
/// at IL_006c) and `Crossbow/<AfterSideTurnStart>d__2` (RVA `0x322340`,
/// `AddGeneratedCardsToCombat` at IL_0112) are awaited in `Player.Relics`
/// order, and both add a card to the Hand's bottom. So the recorded order is
/// the order of the Hand's last two cards and of their uids: the Sovereign
/// Blade then the Attack when Fencing Manual is recorded first (the
/// AUNPC3BZ101H shape), the Attack then the Blade when Crossbow is. Each
/// opened root is admitted. An unvouched inventory refuses in either order.
#[test]
fn fencing_manual_forges_on_its_recorded_side_of_crossbow() {
    const REGENT: &str = "CHARACTER.REGENT";
    const FM: &str = "RELIC.FENCING_MANUAL";
    const CROSSBOW: &str = "RELIC.CROSSBOW";
    const BLADE: &str = "SOVEREIGN_BLADE";
    for (relics, blade_first) in [([FM, CROSSBOW], true), ([CROSSBOW, FM], false)] {
        let opening = open_owner_in_order(REGENT, &relics, true)
            .unwrap_or_else(|refusal| panic!("{relics:?} opens: {refusal}"));
        let hand = &opening.document.piles["hand"];
        assert_eq!(
            hand.len(),
            7,
            "{relics:?}: the dealt five and two generated"
        );
        let tail = &hand[5..];
        assert_eq!(
            [tail[0].id == BLADE, tail[1].id == BLADE],
            [blade_first, !blade_first],
            "{relics:?}: {} then {}",
            tail[0].id,
            tail[1].id
        );
        assert!(
            tail[0].uid < tail[1].uid,
            "{relics:?}: uids in arrival order"
        );
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
            .expect("the opened document builds a catalog");
        let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .expect("the opened document hydrates");
        crate::engine::admit(&opening.document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("{relics:?} is admitted: {refusal}"));

        let refusal = open_owner_in_order(REGENT, &relics, false).unwrap_err();
        assert_eq!(
            refusal.class(),
            "relic_combination_refused",
            "{relics:?} unvouched: {refusal}"
        );
    }
}

/// Orange Dough acquired AFTER Fencing Manual refuses through the opening on
/// an unvouched inventory: the fixed order runs the Dough first. A vouched
/// inventory passes the gate (#3635: the walk Forges first, as recorded) and
/// goes on to the Dough's stream gate, which this synthetic save fails.
#[test]
fn fencing_manual_before_orange_dough_refuses_through_the_opening() {
    let mut case = with_relic("RELIC.FENCING_MANUAL");
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.ORANGE_DOUGH"}),
    );
    let vouched = open(&case).unwrap_err();
    assert_eq!(vouched.class(), "combat_stream_absent", "{vouched}");
    let refusal = open_unvouched(&case).unwrap_err();
    assert_eq!(refusal.class(), "relic_combination_refused");
    assert!(
        refusal.to_string().contains("RELIC.FENCING_MANUAL")
            && refusal.to_string().contains("RELIC.ORANGE_DOUGH"),
        "{refusal}"
    );
}

/// Orange Dough acquired BEFORE Fencing Manual passes this gate on the
/// vouched fixture save, and the opening goes on to the next ownership check:
/// the Dough's generation-stream gate (`generation_relic_streams_are_recorded`),
/// which this synthetic save, recording no `combat_orbs`, fails. The real
/// fights that pass it are measured by the eval census (PR body).
#[test]
fn orange_dough_before_fencing_manual_passes_the_order_gate() {
    let mut case = with_relic("RELIC.ORANGE_DOUGH");
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.FENCING_MANUAL"}),
    );
    assert!(entry_facts(&case).relic_entry.dispatch_ordered);
    let refusal = open(&case).unwrap_err();
    assert_eq!(refusal.class(), "combat_stream_absent", "{refusal}");
    assert!(refusal.to_string().contains("combat_orbs"), "{refusal}");
}

/// Retiring the turn-1 gate makes the Symbiotic Virus arm that names Fencing
/// Manual reachable through `open`: Symbiotic Virus + Cracked Core + Fencing
/// Manual at this Ironclad's zero base slots refuses by that arm's name.
#[test]
fn fencing_manual_with_symbiotic_virus_and_cracked_core_refuses_like_the_oracle() {
    let mut case = with_relic("RELIC.SYMBIOTIC_VIRUS");
    for peer in ["RELIC.CRACKED_CORE", "RELIC.FENCING_MANUAL"] {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": peer}),
        );
    }
    // #3635: a vouched inventory records the order and passes this gate.
    if let Err(refusal) = open(&case) {
        assert_ne!(refusal.class(), "symbiotic_virus_turn_start_order");
    }
    let refusal = open_unvouched(&case).unwrap_err();
    assert_eq!(refusal.class(), "symbiotic_virus_turn_start_order");
    assert!(
        refusal.to_string().contains("RELIC.FENCING_MANUAL")
            && refusal.to_string().contains("RELIC.CRACKED_CORE"),
        "{refusal}"
    );
}

/// Fencing Manual beside a commuting late-group peer opens with both effects.
/// Brimstone runs after the Forge in the same group and writes Strength only,
/// so the monsters are Brimstone's alone and the Blade is Fencing Manual's.
#[test]
fn fencing_manual_with_brimstone_opens_with_both_effects() {
    let mut case = with_relic("RELIC.FENCING_MANUAL");
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.BRIMSTONE"}),
    );
    let opening = open(&case).expect("Fencing Manual with Brimstone opens");
    assert_eq!(card_named(&opening.document, "SOVEREIGN_BLADE").len(), 1);
    let brimstone = open(&with_relic("RELIC.BRIMSTONE")).expect("Brimstone opens");
    assert_eq!(opening.document.monsters, brimstone.document.monsters);
}

/// #3100: `RELIC.PEN_NIB` beside every replay source the retired
/// `pen_nib_replay_semantics` gate named now opens, with the saved counter
/// seeded unchanged.
///
/// The gate refused because nobody had read whether Pen Nib's
/// BeforeCardPlayed re-fires on a replay. It does, once per generated body:
/// every source (Duplicator's Duplication, Glam, Spiral, One-Two Punch, Echo
/// Form, Sword Sage's `BaseReplayCount`) feeds the one frozen play count that
/// `OnPlayWrapper` loops over, and `engine::relics::before_card_played_hand`
/// carries the IL. The one residual, a replayable Sovereign Blade, refuses by
/// name at engine admission, which the opening does not duplicate. Each row
/// mutates [`full_profile_case`] (so the Duplicator belt is exact) by
/// appending Pen Nib with `AttacksPlayed = 3` plus the named source.
#[test]
fn pen_nib_beside_every_replay_source_opens_with_its_saved_counter() {
    fn strike_with(enchantment: &str) -> Value {
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD",
            "enchantment": {"id": enchantment, "amount": 1}})
    }
    let card = |id: &str| serde_json::json!({"floor_added_to_deck": 1, "id": id});
    for (name, deck, potions) in [
        ("control: no replay source", None, vec![]),
        ("Duplicator", None, vec![potion_row("POTION.DUPLICATOR", 0)]),
        ("Glam", Some(strike_with("ENCHANTMENT.GLAM")), vec![]),
        ("Spiral", Some(strike_with("ENCHANTMENT.SPIRAL")), vec![]),
        ("One-Two Punch", Some(card("CARD.ONE_TWO_PUNCH")), vec![]),
        ("Echo Form", Some(card("CARD.ECHO_FORM")), vec![]),
        ("Sword Sage", Some(card("CARD.SWORD_SAGE")), vec![]),
    ] {
        let mut case = full_profile_case();
        relic(
            &mut case,
            serde_json::json!({
                "floor_added_to_deck": 1, "id": "RELIC.PEN_NIB",
                "props": {"ints": [{"name": "AttacksPlayed", "value": 3}]}}),
        );
        if let Some(row) = deck {
            deck_row(&mut case, row);
        }
        case["save"]["players"][0]["potions"] = Value::Array(potions);
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        assert_eq!(
            opening.document.player.get("pen_nib"),
            Some(&Value::from(3)),
            "{name}"
        );
    }
}

// ---------------------------------------------------------------------------
// Owner-pool generators draw the RECORDED profile's pool (#2560, #2946)
// ---------------------------------------------------------------------------
//
// Every witness below is a Rust-opened root (save bytes in, canonical document
// out, `catalog_from_canonical`, `from_canonical`, `admit`) whose profile HIDES
// at least one of the owner's own gating epochs, so the recorded profile's
// pool is strictly smaller than the fully-unlocked one and a fully-unlocked
// fallback would be caught. The expected cards are computed here from the
// pre-play `CombatCardGeneration` stream with the native `Rng` port directly:
// `GetDistinctForCombat` is one complete shuffle (`CardFactory` `0x112878`),
// `GetForCombat` one `NextInt(count)` per card (`0x1162e8`).

/// The `DEFECT7_EPOCH` rows of the Defect pool (`DefectCardPool::
/// FilterThroughEpochs` `0xf1944`), which [`owner_deck_with`]'s profile hides.
const DEFECT7_ROWS: [crate::ids::CardId; 3] = [
    crate::ids::CardId::HelixDrill,
    crate::ids::CardId::Scavenge,
    crate::ids::CardId::Turbo,
];

/// Open `case`, move one copy of each of `into_hand` to the Hand's tail (the
/// shuffle decides which pile a card lands in, which is not what these
/// witnesses are about), set energy to 9, and hydrate.
fn owner_pool_root(
    case: &Value,
    into_hand: &[&str],
) -> (
    crate::canonical::CanonicalStateV2,
    crate::catalog::Catalog,
    crate::hot::HotState,
) {
    let opening = open(case).unwrap_or_else(|refusal| panic!("opens: {refusal}"));
    let mut document = opening.document.clone();
    let mut piles: Value = serde_json::to_value(&document.piles).expect("the piles serialize");
    for wanted in into_hand {
        let in_hand = piles["hand"]
            .as_array()
            .is_some_and(|hand| hand.iter().any(|card| card["id"] == *wanted));
        if in_hand {
            continue;
        }
        let mut moved = None;
        for name in ["draw", "discard"] {
            let Some(pile) = piles.get_mut(name).and_then(Value::as_array_mut) else {
                continue;
            };
            if let Some(index) = pile.iter().position(|card| card["id"] == *wanted) {
                moved = Some(pile.remove(index));
                break;
            }
        }
        piles["hand"]
            .as_array_mut()
            .expect("a hand")
            .push(moved.unwrap_or_else(|| panic!("{wanted} is in the deck")));
    }
    document.piles = serde_json::from_value(piles).expect("the piles round-trip");
    document.player.insert("energy".to_string(), Value::from(9));
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document)
        .expect("the Rust-opened root builds a catalog");
    let state = crate::boundary::HotBoundary::from_canonical(&document, &catalog)
        .expect("the Rust-opened root hydrates");
    (document, catalog, state)
}

/// `case` with the profile set to every epoch this build declares except
/// `hidden` (the `EPOCH.`-prefixed save spelling).
fn with_hidden_epochs(mut case: Value, hidden: &[&str]) -> Value {
    case["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = Value::Array(
        crate::content_tables::UNLOCK_EPOCH_UNIVERSE_V1101
            .iter()
            .filter(|epoch| !hidden.contains(epoch))
            .map(|epoch| Value::from(format!("EPOCH.{epoch}")))
            .collect(),
    );
    case
}

fn hand_card_uid(
    state: &crate::hot::HotState,
    catalog: &crate::catalog::Catalog,
    id: crate::ids::CardId,
) -> u32 {
    state
        .piles
        .get(crate::hot::PileId::Hand)
        .as_slice()
        .iter()
        .find(|card| catalog.spec(card.atom).unwrap().identity.id == id)
        .unwrap_or_else(|| panic!("{id:?} is in hand"))
        .uid
}

fn hand_card_ids(
    state: &crate::hot::HotState,
    catalog: &crate::catalog::Catalog,
) -> Vec<crate::ids::CardId> {
    state
        .piles
        .get(crate::hot::PileId::Hand)
        .as_slice()
        .iter()
        .map(|card| catalog.spec(card.atom).unwrap().identity.id)
        .collect()
}

fn generation_rng(state: &crate::hot::HotState) -> crate::rng::Xoshiro256StarStar {
    let live = state.rng.get(crate::hot::RngStream::Generation);
    crate::rng::Xoshiro256StarStar {
        words: live.words,
        counter: live.counter,
    }
}

fn play(
    state: &crate::hot::HotState,
    catalog: &crate::catalog::Catalog,
    uid: u32,
    target: Option<u8>,
) -> Result<crate::hot::HotState, crate::engine::EngineRefusal> {
    crate::engine::apply_action_into(
        state,
        catalog,
        &crate::engine::Action::Play {
            uid,
            target,
            selection: crate::engine::SelectionRef::NONE,
        },
        &mut Vec::new(),
    )
}

/// The first `count` cards of one native `GetDistinctForCombat` shuffle.
fn distinct_prefix(
    rng: &mut crate::rng::Xoshiro256StarStar,
    pool: &[crate::ids::CardId],
    count: usize,
) -> Vec<crate::ids::CardId> {
    let mut shuffled = pool.to_vec();
    rng.shuffle(&mut shuffled).expect("a bounded shuffle");
    shuffled.truncate(count);
    shuffled
}

/// `count` native `GetForCombat` samples, with replacement.
fn samples(
    rng: &mut crate::rng::Xoshiro256StarStar,
    pool: &[crate::ids::CardId],
    count: usize,
) -> Vec<crate::ids::CardId> {
    (0..count)
        .map(|_| pool[usize::try_from(rng.next_bounded(pool.len() as i32).unwrap()).unwrap()])
        .collect()
}

/// Discovery on a Defect root that hides `DEFECT7_EPOCH` (#2946).
///
/// `Discovery/<OnPlay>d__4::MoveNext` `0x399254` reads `Owner.Character.
/// CardPool` (IL_003e-IL_0043) through `GetUnlockedCards(Owner.UnlockState,
/// ..)` (IL_0063) and offers the first three of one `GetDistinctForCombat`
/// shuffle (IL_007e). The offer is that shuffle of the RECORDED profile's
/// pool, which lacks the three `DEFECT7_EPOCH` rows; the fully-unlocked
/// control (every epoch revealed) offers from the complete pool.
#[test]
fn discovery_offers_the_recorded_profile_owner_pool() {
    use crate::ids::CardId;
    for (hidden, partial) in [(&["DEFECT7_EPOCH"][..], true), (&[][..], false)] {
        let case = with_hidden_epochs(owner_deck_with("CHARACTER.DEFECT", &["DISCOVERY"]), hidden);
        let (document, catalog, state) = owner_pool_root(&case, &["DISCOVERY"]);
        assert_eq!(catalog.splash_unlock_epochs().is_some(), partial);
        assert_eq!(state.fully_unlocked_card_pool_epochs, !partial);
        assert!(!document.player.contains_key("entropy_card_pool"));
        crate::engine::admit(&document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("hidden={hidden:?}: {refusal}"));
        let pool = catalog.owner_generation_pool(crate::catalog::RewardPool::Defect);
        let full =
            crate::steps::neutral::owner_generation_pool(crate::catalog::RewardPool::Defect, None);
        let gated = DEFECT7_ROWS
            .iter()
            .filter(|id| full.contains(id))
            .collect::<Vec<_>>();
        assert!(!gated.is_empty(), "DEFECT7 gates a Discovery row");
        assert_eq!(gated.iter().all(|id| !pool.contains(id)), partial);
        assert_eq!(pool.len() < full.len(), partial);

        let expected = distinct_prefix(&mut generation_rng(&state), &pool, 3);
        let played = play(
            &state,
            &catalog,
            hand_card_uid(&state, &catalog, CardId::Discovery),
            None,
        )
        .expect("Discovery plays");
        let wire = crate::boundary::HotBoundary::to_canonical(&played, &catalog);
        assert_eq!(wire.player["pending"][0], "discovery_select");
        let offered: Vec<CardId> = wire.player["pending"][3]
            .as_array()
            .expect("the options")
            .iter()
            .map(|option| CardId::from_str(option[0].as_str().unwrap()).unwrap())
            .collect();
        assert_eq!(offered, expected, "hidden={hidden:?}");
    }
}

/// Jackpot on a Defect root that hides `DEFECT7_EPOCH` (#2946).
///
/// `Jackpot/<OnPlay>d__3::MoveNext` `0x3a80d4`: the owner pool through
/// `GetUnlockedCards(Owner.UnlockState, ..)` (IL_010b), the canonical-zero-cost
/// `Where` (IL_012f), three `GetForCombat` samples (IL_0159). `TURBO` is a
/// zero-cost `DEFECT7_EPOCH` row, so the recorded pool is one card shorter and
/// the sample indices land on different cards than a fully-unlocked draw would.
#[test]
fn jackpot_samples_the_recorded_profile_zero_cost_pool() {
    use crate::ids::CardId;
    for (hidden, partial) in [(&["DEFECT7_EPOCH"][..], true), (&[][..], false)] {
        let case = with_hidden_epochs(owner_deck_with("CHARACTER.DEFECT", &["JACKPOT"]), hidden);
        let (document, catalog, state) = owner_pool_root(&case, &["JACKPOT"]);
        crate::engine::admit(&document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("hidden={hidden:?}: {refusal}"));
        let pool = catalog.owner_zero_cost_pool(crate::catalog::RewardPool::Defect);
        let full =
            crate::steps::neutral::owner_zero_cost_pool(crate::catalog::RewardPool::Defect, None);
        assert!(full.contains(&CardId::Turbo));
        assert_eq!(!pool.contains(&CardId::Turbo), partial);
        let expected = samples(&mut generation_rng(&state), &pool, 3);
        let played = play(
            &state,
            &catalog,
            hand_card_uid(&state, &catalog, CardId::Jackpot),
            Some(0),
        )
        .expect("Jackpot plays");
        let hand = hand_card_ids(&played, &catalog);
        assert_eq!(hand[hand.len() - 3..], expected[..], "hidden={hidden:?}");
    }
}

/// Distraction and White Noise draw the owner's one-type pool under the
/// recorded profile (#2560).
///
/// Distraction (`0x399690` IL_002c-IL_0051, Skill predicate `0x399682`) and
/// White Noise (`0x3c74ac` IL_00aa-IL_00cf, Power predicate `0x3c749e`) take
/// the first card of one `GetDistinctForCombat` shuffle. Before #2560
/// Distraction was Silent-only (its frozen table was the Silent Skill list),
/// so a Defect Distraction refused whatever its profile. This profile hides
/// `DEFECT5_EPOCH` and `DEFECT7_EPOCH`: `SCAVENGE`/`TURBO` leave the Skill pool
/// and `SMOKESTACK` the Power pool.
#[test]
fn distraction_and_white_noise_draw_the_recorded_profile_owner_type_pool() {
    use crate::content_tables::CardType;
    use crate::ids::CardId;
    for (card, card_type, gated) in [
        ("DISTRACTION", CardType::Skill, CardId::Scavenge),
        ("WHITE_NOISE", CardType::Power, CardId::Smokestack),
    ] {
        for (hidden, partial) in [
            (&["DEFECT5_EPOCH", "DEFECT7_EPOCH"][..], true),
            (&[][..], false),
        ] {
            let case = with_hidden_epochs(owner_deck_with("CHARACTER.DEFECT", &[card]), hidden);
            let (document, catalog, state) = owner_pool_root(&case, &[card]);
            crate::engine::admit(&document, &state, &catalog)
                .unwrap_or_else(|refusal| panic!("{card} hidden={hidden:?}: {refusal}"));
            let pool =
                catalog.owner_type_generation_pool(crate::catalog::RewardPool::Defect, card_type);
            assert_eq!(!pool.contains(&gated), partial, "{card}");
            let expected = distinct_prefix(&mut generation_rng(&state), &pool, 1);
            let id = CardId::from_str(card).unwrap();
            let played = play(&state, &catalog, hand_card_uid(&state, &catalog, id), None)
                .unwrap_or_else(|refusal| panic!("{card} plays: {refusal:?}"));
            assert_eq!(
                hand_card_ids(&played, &catalog).last(),
                expected.first(),
                "{card} hidden={hidden:?}"
            );
        }
    }
}

/// Metamorphosis and Calamity sample the recorded profile's owner Attack pool
/// (#2560).
///
/// `Metamorphosis/<OnPlay>d__5::MoveNext` `0x3ac1e8` (owner pool IL_002c-IL_0051,
/// Attack `Where` IL_0075, `GetForCombat` IL_009f) and `CalamityPower/
/// <AfterCardPlayed>d__7::MoveNext` `0x3368bc` (owner pool IL_005a-IL_0089,
/// `GetForCombat` IL_00d2). `HELIX_DRILL` is a `DEFECT7_EPOCH` Attack, so it
/// leaves both pools on this profile.
#[test]
fn metamorphosis_and_calamity_sample_the_recorded_profile_attack_pool() {
    use crate::ids::CardId;
    // Two separate roots: one deck holding both is refused by name as
    // `Metamorphosis generation ordering`, which is not this witness.
    let case = owner_deck_with("CHARACTER.DEFECT", &["METAMORPHOSIS"]);
    let (document, catalog, state) = owner_pool_root(&case, &["METAMORPHOSIS"]);
    crate::engine::admit(&document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("Metamorphosis: {refusal}"));
    let pool = catalog.metamorphosis_attack_pool(crate::catalog::RewardPool::Defect);
    assert!(!pool.contains(&CardId::HelixDrill));
    assert!(
        crate::steps::neutral::metamorphosis_owner_attack_pool(
            crate::catalog::RewardPool::Defect,
            None
        )
        .contains(&CardId::HelixDrill)
    );
    let expected = samples(&mut generation_rng(&state), &pool, 3);
    let played = play(
        &state,
        &catalog,
        hand_card_uid(&state, &catalog, CardId::Metamorphosis),
        None,
    )
    .expect("Metamorphosis plays");
    // The results land at random Draw positions (#3243), in allocation order.
    let first_generated = state.next_card_uid;
    let mut generated: Vec<_> = played
        .piles
        .get(crate::hot::PileId::Draw)
        .as_slice()
        .iter()
        .filter(|card| card.uid >= first_generated)
        .map(|card| (card.uid, catalog.spec(card.atom).unwrap().identity.id))
        .collect();
    generated.sort_unstable_by_key(|(uid, _)| *uid);
    assert_eq!(
        generated.into_iter().map(|(_, id)| id).collect::<Vec<_>>(),
        expected
    );

    let case = owner_deck_with("CHARACTER.DEFECT", &["CALAMITY", "STRIKE_DEFECT"]);
    let (document, catalog, state) = owner_pool_root(&case, &["CALAMITY", "STRIKE_DEFECT"]);
    crate::engine::admit(&document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("Calamity: {refusal}"));
    let pool = catalog.calamity_attack_pool(crate::catalog::RewardPool::Defect);
    assert!(!pool.contains(&CardId::HelixDrill));
    assert!(
        crate::steps::neutral::calamity_owner_attack_pool(crate::catalog::RewardPool::Defect, None)
            .contains(&CardId::HelixDrill)
    );
    let armed = play(
        &state,
        &catalog,
        hand_card_uid(&state, &catalog, CardId::Calamity),
        None,
    )
    .expect("Calamity plays");
    let expected = samples(&mut generation_rng(&armed), &pool, 1);
    let struck = play(
        &armed,
        &catalog,
        hand_card_uid(&armed, &catalog, CardId::StrikeDefect),
        Some(0),
    )
    .expect("a Strike plays into Calamity");
    assert_eq!(hand_card_ids(&struck, &catalog).last(), expected.first());
}

/// The Colorless rows `COLORLESS5_EPOCH` gates (`ColorlessCardPool::
/// FilterThroughEpochs` `0xf13f4`), which the witnesses below hide.
const COLORLESS5_ROWS: [crate::ids::CardId; 3] = [
    crate::ids::CardId::Anointed,
    crate::ids::CardId::Calamity,
    crate::ids::CardId::Splash,
];

/// [`owner_pool_root`] for a Colorless generator: the named card in hand, nine
/// energy, and seven Stars so Quasar's fixed two-Star cost is payable.
fn colorless_root(
    character: &str,
    card: &str,
    hidden: &[&str],
) -> (
    crate::canonical::CanonicalStateV2,
    crate::catalog::Catalog,
    crate::hot::HotState,
) {
    let case = with_hidden_epochs(owner_deck_with(character, &[card]), hidden);
    let (mut document, _, _) = owner_pool_root(&case, &[card]);
    document.player.insert("stars".to_string(), Value::from(7));
    // The Colorless pool reaches Entropy, whose closure reaches Black Hole and
    // the Regent Star writers, so admission needs the (empty, turn-1)
    // AfterEnergyReset acquisition order as the explicit fact a real
    // checkpoint carries (#2669), or it refuses the terminal order by name.
    document.player.insert(
        "after_energy_reset_order".to_string(),
        Value::Array(Vec::new()),
    );
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document)
        .expect("the Rust-opened root builds a catalog");
    let state = crate::boundary::HotBoundary::from_canonical(&document, &catalog)
        .expect("the Rust-opened root hydrates");
    (document, catalog, state)
}

/// The five Colorless generators draw the RECORDED profile's Colorless pool
/// (the Colorless half of #2560).
///
/// Every body loads `CardPool<ColorlessCardPool>` through
/// `GetUnlockedCards(Owner.UnlockState, ..)` and hands it to one
/// `GetDistinctForCombat` shuffle: Quasar (`0x3b4e48` IL_004d, three offered
/// at IL_0068), Bundle of Joy (`0x390188` IL_003e, `Cards` = 3 at IL_0068),
/// Manifest Authority (`0x3ab860` IL_00c2, one at IL_00dd), Spectrum Shift's
/// listener (`0x345978` IL_005e, `Amount` at IL_007e) and Jack of All Trades
/// (`0x3a7ecc` IL_0046, minus itself at IL_006a, `Cards` = 1 at IL_0094). The
/// profile hides `COLORLESS5_EPOCH`, so `ANOINTED`, `CALAMITY` and `SPLASH`
/// leave the pool and every later index lands on a different card than the
/// fully-unlocked shuffle would; the control reveals every epoch and draws the
/// frozen constants. Each expected card is computed from the pre-play
/// `CombatCardGeneration` stream with the native `Rng` port. Bundle of Joy and
/// Jack also run on a Defect owner: neither body reads the owner's class, and
/// Bundle of Joy used to refuse every non-Regent owner.
#[test]
fn colorless_generators_draw_the_recorded_profile_colorless_pool() {
    use crate::ids::CardId;
    use crate::steps::neutral::{colorless_generation_pool, jack_of_all_trades_pool};
    let full = colorless_generation_pool(None);
    assert_eq!(
        full[..],
        crate::content_tables::REGENT_COLORLESS_GENERATION_POOL_V1101[..]
    );
    assert_eq!(
        jack_of_all_trades_pool(None)[..],
        crate::content_tables::JACK_OF_ALL_TRADES_POOL_V1091[..]
    );
    for (hidden, partial) in [(&["COLORLESS5_EPOCH"][..], true), (&[][..], false)] {
        for (character, card, count) in [
            ("CHARACTER.IRONCLAD", "QUASAR", 3),
            ("CHARACTER.NECROBINDER", "BUNDLE_OF_JOY", 3),
            ("CHARACTER.SILENT", "BUNDLE_OF_JOY", 3),
            ("CHARACTER.IRONCLAD", "MANIFEST_AUTHORITY", 1),
            ("CHARACTER.NECROBINDER", "JACK_OF_ALL_TRADES", 1),
            ("CHARACTER.SILENT", "JACK_OF_ALL_TRADES", 1),
        ] {
            let label = format!("{card} on {character}, hidden={hidden:?}");
            let (document, catalog, state) = colorless_root(character, card, hidden);
            assert_eq!(catalog.splash_unlock_epochs().is_some(), partial, "{label}");
            crate::engine::admit(&document, &state, &catalog)
                .unwrap_or_else(|refusal| panic!("{label}: {refusal}"));
            let id = CardId::from_str(card).unwrap();
            let pool = if id == CardId::JackOfAllTrades {
                catalog.jack_of_all_trades_pool()
            } else {
                catalog.colorless_generation_pool()
            };
            assert_eq!(
                COLORLESS5_ROWS.iter().all(|row| !pool.contains(row)),
                partial,
                "{label}"
            );
            assert_eq!(
                pool.len() + 3 * usize::from(partial),
                full.len() - usize::from(id == CardId::JackOfAllTrades),
                "{label}"
            );
            let expected = distinct_prefix(&mut generation_rng(&state), &pool, count);
            let played = play(&state, &catalog, hand_card_uid(&state, &catalog, id), None)
                .unwrap_or_else(|refusal| panic!("{label} plays: {refusal:?}"));
            if id == CardId::Quasar {
                let wire = crate::boundary::HotBoundary::to_canonical(&played, &catalog);
                assert_eq!(wire.player["pending"][0], "quasar_select", "{label}");
                let offered: Vec<CardId> = wire.player["pending"][3]
                    .as_array()
                    .expect("the options")
                    .iter()
                    .map(|option| CardId::from_str(option[0].as_str().unwrap()).unwrap())
                    .collect();
                assert_eq!(offered, expected, "{label}");
                // The pending decoder reads the same pool back.
                let reloaded = crate::boundary::HotBoundary::from_canonical(&wire, &catalog)
                    .unwrap_or_else(|refusal| panic!("{label} decodes: {refusal:?}"));
                assert_eq!(reloaded, played, "{label}");
                // `selection::quasar_candidates` accepts the recorded pool's
                // options and mints the chosen one.
                let chosen = crate::engine::apply_action_into(
                    &reloaded,
                    &catalog,
                    &crate::engine::Action::Select {
                        answer: crate::engine::SelectionAnswer::OptionIndex(1),
                    },
                    &mut Vec::new(),
                )
                .unwrap_or_else(|refusal| panic!("{label} resolves: {refusal:?}"));
                assert!(chosen.pending.is_none(), "{label}");
                assert_eq!(
                    hand_card_ids(&chosen, &catalog).last(),
                    Some(&expected[1]),
                    "{label}"
                );
            } else {
                let hand = hand_card_ids(&played, &catalog);
                assert_eq!(hand[hand.len() - count..], expected[..], "{label}");
            }
            assert_eq!(
                generation_rng(&played).counter,
                {
                    let mut rng = generation_rng(&state);
                    let mut shuffled = pool.clone();
                    rng.shuffle(&mut shuffled).unwrap();
                    rng.counter
                },
                "{label}: one complete shuffle of the recorded pool"
            );
        }
    }
}

/// Spectrum Shift's BeforeHandDraw listener draws the recorded profile's
/// Colorless pool (#2560): `SpectrumShiftPower/<BeforeHandDraw>d__4::MoveNext`
/// `0x345978` reads `GetUnlockedCards` at IL_005e and takes `Amount` of one
/// `GetDistinctForCombat` shuffle at IL_007e. The root holds Spectrum Shift, so
/// its closure interns the pool; the listener's selection is then called on
/// the admitted state directly.
#[test]
fn spectrum_shift_listener_draws_the_recorded_profile_colorless_pool() {
    for (hidden, partial) in [(&["COLORLESS5_EPOCH"][..], true), (&[][..], false)] {
        let (document, catalog, state) =
            colorless_root("CHARACTER.IRONCLAD", "SPECTRUM_SHIFT", hidden);
        crate::engine::admit(&document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("hidden={hidden:?}: {refusal}"));
        let pool = catalog.colorless_generation_pool();
        assert_eq!(
            COLORLESS5_ROWS.iter().all(|row| !pool.contains(row)),
            partial
        );
        let expected = distinct_prefix(&mut generation_rng(&state), &pool, 2);
        let mut live = state.clone();
        let selected = crate::engine::cards::select_spectrum_shift_cards(&mut live, &catalog, 2)
            .expect("the listener selects");
        assert_eq!(
            selected
                .iter()
                .map(|identity| identity.id)
                .collect::<Vec<_>>(),
            expected,
            "hidden={hidden:?}"
        );
    }
}

/// The profile the generation-potion witnesses hide: `DEFECT2_EPOCH` gates a
/// Defect Attack (`NULL`) and two Powers (`CONSUMING_SHADOW`, `LOOP`),
/// `DEFECT7_EPOCH` an Attack (`HELIX_DRILL`) and two Skills (`SCAVENGE`,
/// `TURBO`) (`DefectCardPool::FilterThroughEpochs` `0xf1944`), and
/// `COLORLESS5_EPOCH` three Colorless rows. So each of the four pools a
/// generation potion reads is strictly smaller than its fully-unlocked one.
const GENERATION_POTION_HIDDEN: [&str; 3] = ["DEFECT2_EPOCH", "DEFECT7_EPOCH", "COLORLESS5_EPOCH"];

/// A `character` root on `hidden`'s profile holding `potion` in belt slot 0.
fn generation_potion_root(
    character: &str,
    potion: &str,
    hidden: &[&str],
) -> (
    crate::canonical::CanonicalStateV2,
    crate::catalog::Catalog,
    crate::hot::HotState,
) {
    let mut case = with_hidden_epochs(owner_deck_with(character, &[]), hidden);
    // v0.113.0 (#4181): Entropic Brew draws the player's NonCombatGeneration
    // ([`with_player_rng`]).
    if potion == "ENTROPIC_BREW" {
        case = with_player_rng(case);
    }
    case["save"]["players"][0]["potions"] =
        Value::Array(vec![potion_row(&format!("POTION.{potion}"), 0)]);
    let (mut document, _, _) = owner_pool_root(&case, &[]);
    // As in `colorless_root`: the Colorless pool's closure reaches Entropy,
    // Black Hole and the Regent Star writers, so admission needs the
    // (empty, turn-1) AfterEnergyReset acquisition order a real checkpoint
    // carries (#2669).
    document.player.insert(
        "after_energy_reset_order".to_string(),
        Value::Array(Vec::new()),
    );
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document)
        .expect("the Rust-opened root builds a catalog");
    let state = crate::boundary::HotBoundary::from_canonical(&document, &catalog)
        .expect("the Rust-opened root hydrates");
    (document, catalog, state)
}

fn use_potion_zero(
    state: &crate::hot::HotState,
    catalog: &crate::catalog::Catalog,
) -> Result<crate::hot::HotState, crate::engine::EngineRefusal> {
    crate::engine::apply_action_into(
        state,
        catalog,
        &crate::engine::Action::UsePotion {
            slot: 0,
            target: None,
        },
        &mut Vec::new(),
    )
}

/// The four choose-a-card generation potions draw the RECORDED profile's pool
/// with the native Generation RNG (#3141).
///
/// `AttackPotion` / `SkillPotion` / `PowerPotion` `<OnUse>d__6::MoveNext`
/// (`0x34bdb4` / `0x3502bc` / `0x34fb58`) read `target.Player.Character.
/// CardPool` through `GetUnlockedCards(UnlockState, ..)` (IL_005b), keep one
/// `CardType` (`Where` IL_007f) and offer the first three of one
/// `GetDistinctForCombat` shuffle (IL_0095); `ColorlessPotion` (`0x34c784`)
/// does the same over `CardPool<ColorlessCardPool>` (IL_003f/IL_0055/IL_006b)
/// with no `Where`. On the partial profile every pool loses its hidden rows,
/// so the offer, the pending decoder's accepted options and the RNG advance
/// are those of the SMALLER pool; the control reveals every epoch and draws
/// the fully-unlocked pool. Expected cards come from the pre-use Generation
/// stream through the native `Rng` port.
#[test]
fn generation_potions_draw_the_recorded_profile_pool() {
    use crate::ids::{CardId, PotionId};
    for (hidden, partial) in [(&GENERATION_POTION_HIDDEN[..], true), (&[][..], false)] {
        for potion in [
            PotionId::AttackPotion,
            PotionId::SkillPotion,
            PotionId::PowerPotion,
            PotionId::ColorlessPotion,
        ] {
            let label = format!("{potion:?} hidden={hidden:?}");
            let (document, catalog, state) =
                generation_potion_root("CHARACTER.DEFECT", potion.as_str(), hidden);
            assert_eq!(catalog.splash_unlock_epochs().is_some(), partial, "{label}");
            crate::engine::admit(&document, &state, &catalog)
                .unwrap_or_else(|refusal| panic!("{label}: {refusal}"));
            let owner = Some(crate::catalog::RewardPool::Defect);
            let full = crate::engine::potions::generation_choice_pool(potion, owner, None).unwrap();
            let pool = crate::engine::potions::generation_choice_pool(
                potion,
                owner,
                catalog.splash_unlock_epochs(),
            )
            .unwrap();
            assert_eq!(
                crate::engine::potions::fight_generation_choice_pool(&state, &catalog, potion),
                Some(pool.clone()),
                "{label}"
            );
            if partial {
                assert!(pool.len() < full.len(), "{label}: the profile hides rows");
                assert!(pool.iter().all(|id| full.contains(id)), "{label}");
            } else {
                assert_eq!(pool, full, "{label}");
            }
            let expected = distinct_prefix(&mut generation_rng(&state), &pool, 3);
            let used = use_potion_zero(&state, &catalog)
                .unwrap_or_else(|refusal| panic!("{label} uses: {refusal:?}"));
            assert_eq!(
                generation_rng(&used).counter,
                {
                    let mut rng = generation_rng(&state);
                    let mut shuffled = pool.clone();
                    rng.shuffle(&mut shuffled).unwrap();
                    rng.counter
                },
                "{label}: one complete shuffle of the recorded pool"
            );
            let wire = crate::boundary::HotBoundary::to_canonical(&used, &catalog);
            assert_eq!(
                wire.player["pending"][0], "generation_potion_select",
                "{label}"
            );
            let offered: Vec<CardId> = wire.player["pending"][2]
                .as_array()
                .expect("the options")
                .iter()
                .map(|option| CardId::from_str(option[0].as_str().unwrap()).unwrap())
                .collect();
            assert_eq!(offered, expected, "{label}");
            // The pending decoder reads the same pool back.
            let reloaded = crate::boundary::HotBoundary::from_canonical(&wire, &catalog)
                .unwrap_or_else(|refusal| panic!("{label} decodes: {refusal:?}"));
            assert_eq!(reloaded, used, "{label}");
            assert!(
                crate::engine::potions::generation_pending_is_exact(&reloaded, &catalog),
                "{label}"
            );
            let chosen = crate::engine::apply_action_into(
                &reloaded,
                &catalog,
                &crate::engine::Action::Select {
                    answer: crate::engine::SelectionAnswer::OptionIndex(1),
                },
                &mut Vec::new(),
            )
            .unwrap_or_else(|refusal| panic!("{label} resolves: {refusal:?}"));
            assert!(chosen.pending.is_none(), "{label}");
            assert_eq!(
                hand_card_ids(&chosen, &catalog).last(),
                Some(&expected[1]),
                "{label}"
            );
            if partial {
                // A forged option the recorded profile hides is not an exact
                // pending screen, even though the catalog interns it (the
                // closure walk keeps the fully-unlocked superset).
                let hidden_row = full
                    .iter()
                    .copied()
                    .find(|id| !pool.contains(id))
                    .expect("a hidden row");
                let hidden_atom = catalog
                    .atom(&crate::catalog::CardIdentity {
                        id: hidden_row,
                        upgrade: 0,
                        enchantment: None,
                    })
                    .expect("the hidden row is interned");
                let options: Vec<_> = used
                    .pending
                    .as_deref()
                    .and_then(|pending| pending.generation_potion_record(&used.frames))
                    .expect("a generation screen")
                    .generation_options()
                    .collect();
                let reframed = |options: Vec<crate::catalog::CardAtom>| {
                    let mut state = used.clone();
                    state
                        .frames
                        .replace_top_potion_finish(&crate::hot::PotionFinishRecord {
                            name: potion,
                            stage: crate::frame::PotionFinishStage::Effect,
                            body_stage: crate::hot::PotionBodyStage::GenerationSelecting,
                            current_uid: None,
                            aux: 0,
                            candidates: Vec::new(),
                            generation_options: options,
                        })
                        .expect("the top frame is the potion");
                    state
                };
                // Control: the recorded options re-framed are still exact.
                assert!(
                    crate::engine::potions::generation_pending_is_exact(
                        &reframed(options.clone()),
                        &catalog
                    ),
                    "{label}"
                );
                let mut forged_options = options;
                forged_options[0] = hidden_atom;
                assert!(
                    !crate::engine::potions::generation_pending_is_exact(
                        &reframed(forged_options),
                        &catalog
                    ),
                    "{label}: {hidden_row:?} is outside the recorded pool"
                );
                // And the boundary refuses the same forged screen on the wire.
                let mut forged = wire.clone();
                forged.player.get_mut("pending").unwrap()[2][0][0] =
                    Value::from(hidden_row.as_str());
                assert!(
                    crate::boundary::HotBoundary::from_canonical(&forged, &catalog).is_err(),
                    "{label}"
                );
            }
        }
    }
}

/// Orobic Acid draws one card from each of the recorded profile's Attack,
/// Skill and Power pools (#3141).
///
/// `OrobicAcid/<OnUse>d__6::MoveNext` `0x34f050` makes the three owner-pool
/// queries in that order (`GetUnlockedCards` IL_005b / IL_00bd / IL_011f,
/// `Where` predicates `0x34f02e` Attack / `0x34f039` Skill / `0x34f044`
/// Power), each `GetDistinctForCombat(.., 1, ..)` (IL_0095 / IL_00f7 /
/// IL_0159) on the one Generation stream, and adds all three to the hand.
#[test]
fn orobic_acid_draws_the_recorded_profile_pools() {
    use crate::ids::PotionId;
    for (hidden, partial) in [(&GENERATION_POTION_HIDDEN[..], true), (&[][..], false)] {
        let label = format!("hidden={hidden:?}");
        let (document, catalog, state) =
            generation_potion_root("CHARACTER.DEFECT", "OROBIC_ACID", hidden);
        crate::engine::admit(&document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("{label}: {refusal}"));
        let mut rng = generation_rng(&state);
        let mut expected = Vec::new();
        for potion in [
            PotionId::AttackPotion,
            PotionId::SkillPotion,
            PotionId::PowerPotion,
        ] {
            let pool =
                crate::engine::potions::fight_generation_choice_pool(&state, &catalog, potion)
                    .unwrap();
            let full = crate::engine::potions::generation_choice_pool(
                potion,
                Some(crate::catalog::RewardPool::Defect),
                None,
            )
            .unwrap();
            assert_eq!(pool.len() < full.len(), partial, "{label} {potion:?}");
            expected.extend(distinct_prefix(&mut rng, &pool, 1));
        }
        let used = use_potion_zero(&state, &catalog)
            .unwrap_or_else(|refusal| panic!("{label} uses: {refusal:?}"));
        let hand = hand_card_ids(&used, &catalog);
        assert_eq!(hand[hand.len() - 3..], expected[..], "{label}");
        assert_eq!(generation_rng(&used).counter, rng.counter, "{label}");
    }
}

/// A `character` root on `hidden`'s profile holding `potion` in belt slot 0
/// with `cards` added to its deck.
fn generation_potion_root_with(
    character: &str,
    potion: &str,
    cards: &[&str],
    hidden: &[&str],
) -> (
    crate::canonical::CanonicalStateV2,
    crate::catalog::Catalog,
    crate::hot::HotState,
) {
    let mut case = with_hidden_epochs(owner_deck_with(character, cards), hidden);
    // v0.113.0 (#4181): as in [`generation_potion_root`].
    if potion == "ENTROPIC_BREW" {
        case = with_player_rng(case);
    }
    case["save"]["players"][0]["potions"] =
        Value::Array(vec![potion_row(&format!("POTION.{potion}"), 0)]);
    let (mut document, _, _) = owner_pool_root(&case, &[]);
    document.player.insert(
        "after_energy_reset_order".to_string(),
        Value::Array(Vec::new()),
    );
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document)
        .expect("the Rust-opened root builds a catalog");
    let state = crate::boundary::HotBoundary::from_canonical(&document, &catalog)
        .expect("the Rust-opened root hydrates");
    (document, catalog, state)
}

const GENERATION_POTION_CHARACTERS: [&str; 5] = [
    "CHARACTER.IRONCLAD",
    "CHARACTER.SILENT",
    "CHARACTER.DEFECT",
    "CHARACTER.NECROBINDER",
    "CHARACTER.REGENT",
];

/// Every row a generation potion can offer is an L0 atom of the root's
/// catalog, for every owner, on a partial and on the full profile.
///
/// The bodies draw `fight_generation_choice_pool` (the recorded profile's
/// `GetUnlockedCards` + `Where` + `FilterForCombat` projection; `0x3502bc`
/// IL_005b/IL_007f/IL_0095 for Skill, the siblings cited on
/// `engine::potions::generation_choice_pool`), and the boundary interns the
/// fully-unlocked superset of each, so the offer can never name an
/// un-interned identity. Orobic Acid draws all three character pools.
#[test]
fn generation_potion_closures_intern_every_recorded_pool_row() {
    use crate::ids::PotionId;
    for character in GENERATION_POTION_CHARACTERS {
        for (hidden, label_profile) in [
            (&GENERATION_POTION_HIDDEN[..], "partial"),
            (&[][..], "full"),
        ] {
            for (potion, pools) in [
                (PotionId::AttackPotion, &[PotionId::AttackPotion][..]),
                (PotionId::SkillPotion, &[PotionId::SkillPotion][..]),
                (PotionId::PowerPotion, &[PotionId::PowerPotion][..]),
                (PotionId::ColorlessPotion, &[PotionId::ColorlessPotion][..]),
                (
                    PotionId::OrobicAcid,
                    &[
                        PotionId::AttackPotion,
                        PotionId::SkillPotion,
                        PotionId::PowerPotion,
                    ][..],
                ),
            ] {
                let label = format!("{character} {potion:?} {label_profile}");
                let (_, catalog, state) =
                    generation_potion_root(character, potion.as_str(), hidden);
                for &pool_potion in pools {
                    let pool = crate::engine::potions::fight_generation_choice_pool(
                        &state,
                        &catalog,
                        pool_potion,
                    )
                    .unwrap_or_else(|| panic!("{label}: an owner"));
                    assert!(!pool.is_empty(), "{label} {pool_potion:?}");
                    for id in pool {
                        assert!(
                            catalog
                                .atom(&crate::catalog::CardIdentity {
                                    id,
                                    upgrade: 0,
                                    enchantment: None,
                                })
                                .is_some(),
                            "{label}: {pool_potion:?} row {id:?} is not interned"
                        );
                    }
                }
            }
        }
    }
}

/// Census `DXLGWV6KZ1BF` node 16: a Skill Potion drunk before White Noise
/// moves the Generation stream White Noise's seeded one-row preview was read
/// from, so the preview no longer names the card the play mints (Coolant).
///
/// Both draw the live `CombatCardGeneration` stream at use/play time
/// (`SkillPotion/<OnUse>d__6` `0x3502bc` IL_0090/IL_0095,
/// `WhiteNoise/<OnPlay>d__3` `0x3c74ac` IL_0109/IL_010e;
/// `Distraction/<OnPlay>d__5` `0x399690` IL_008b/IL_0090). Beside a reachable
/// generation potion the boundary interns the owner's COMPLETE one-type pool
/// instead of the prefix, on a partial and on the full profile; a
/// non-generation potion (the control) keeps the one-row preview. End to end,
/// Skill Potion then White Noise mints the native post-potion pick.
#[test]
fn a_generation_potion_closes_white_noise_and_distraction_completely() {
    use crate::content_tables::CardType;
    use crate::ids::CardId;
    let l0 = |id| crate::catalog::CardIdentity {
        id,
        upgrade: 0,
        enchantment: None,
    };
    for (character, card, card_type) in [
        ("CHARACTER.DEFECT", "WHITE_NOISE", CardType::Power),
        ("CHARACTER.SILENT", "DISTRACTION", CardType::Skill),
    ] {
        for hidden in [&GENERATION_POTION_HIDDEN[..], &[][..]] {
            let label = format!("{character} {card} hidden={hidden:?}");
            let missing = |potion: &str| {
                let (_, catalog, state) =
                    generation_potion_root_with(character, potion, &[card], hidden);
                let owner = state.reward_card_pool.expect("an owner");
                catalog
                    .owner_type_generation_pool(owner, card_type)
                    .into_iter()
                    .filter(|id| catalog.atom(&l0(*id)).is_none())
                    .collect::<Vec<_>>()
            };
            for potion in [
                "SKILL_POTION",
                "ATTACK_POTION",
                "COLORLESS_POTION",
                "OROBIC_ACID",
            ] {
                assert_eq!(
                    missing(potion),
                    Vec::<CardId>::new(),
                    "{label} beside {potion}"
                );
            }
            assert!(
                !missing("BLOCK_POTION").is_empty(),
                "{label}: without a generation potion the preview stays a prefix"
            );
        }
    }

    // End to end: Skill Potion (option 0), then White Noise.
    let (document, catalog, state) = generation_potion_root_with(
        "CHARACTER.DEFECT",
        "SKILL_POTION",
        &["WHITE_NOISE"],
        &GENERATION_POTION_HIDDEN,
    );
    crate::engine::admit(&document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("admits: {refusal}"));
    let used = use_potion_zero(&state, &catalog).expect("the potion resolves");
    let mut chosen = crate::engine::apply_action_into(
        &used,
        &catalog,
        &crate::engine::Action::Select {
            answer: crate::engine::SelectionAnswer::OptionIndex(0),
        },
        &mut Vec::new(),
    )
    .expect("the pick resolves");
    assert_ne!(
        generation_rng(&chosen).counter,
        generation_rng(&state).counter,
        "the potion moved the Generation stream"
    );
    let white_noise = catalog.atom(&l0(CardId::WhiteNoise)).expect("White Noise");
    let uid = crate::hot::PileId::ALL
        .into_iter()
        .find_map(|pile| {
            let cards = chosen.piles.get(pile).as_slice();
            cards
                .iter()
                .position(|card| card.atom == white_noise)
                .map(|index| (pile, index))
        })
        .map(|(pile, index)| {
            let card = chosen.piles.get_mut(pile).make_mut().remove(index);
            chosen
                .piles
                .get_mut(crate::hot::PileId::Hand)
                .make_mut()
                .push(card);
            card.uid
        })
        .expect("White Noise is in the deck");
    chosen.energy = 3;
    let owner = chosen.reward_card_pool.unwrap();
    let pool = catalog.owner_type_generation_pool(owner, CardType::Power);
    let expected = distinct_prefix(&mut generation_rng(&chosen), &pool, 1)[0];
    let played = play(&chosen, &catalog, uid, None)
        .unwrap_or_else(|refusal| panic!("White Noise plays: {refusal:?}"));
    assert_eq!(hand_card_ids(&played, &catalog).last(), Some(&expected));
}

/// The other seeded previews close completely beside a generation potion
/// too: Infernal Blade (`0x3a7164` IL_008b/IL_0090, the frozen Attack pool at
/// L0), Bundle of Joy (`0x390188` IL_0063/IL_0068, the Colorless pool at L0)
/// and Abundance (`0x3888ec` IL_0092/IL_0097, the owner's Power pool at L1).
/// Each draws the live Generation stream at play time, as every generation
/// potion does at use time. A non-generation potion (the control) keeps each
/// one-shuffle prefix. Jack of All Trades deliberately keeps its prefix (see
/// `boundary::intern_generation_preview`).
#[test]
fn a_generation_potion_closes_every_seeded_preview_completely() {
    use crate::ids::CardId;
    let abundance_defect = crate::content_tables::ABUNDANCE_POWER_POOLS_V1101
        .iter()
        .find_map(|(name, pool)| (*name == "Defect").then_some(pool.to_vec()))
        .unwrap();
    type Pool = fn(&crate::catalog::Catalog) -> Vec<CardId>;
    let cases: [(&str, &str, Pool, u8); 3] = [
        (
            "CHARACTER.IRONCLAD",
            "INFERNAL_BLADE",
            |_| crate::content_tables::INFERNAL_BLADE_ATTACK_POOL_V109.to_vec(),
            0,
        ),
        (
            "CHARACTER.DEFECT",
            "BUNDLE_OF_JOY",
            |catalog| catalog.colorless_generation_pool(),
            0,
        ),
        ("CHARACTER.DEFECT", "ABUNDANCE", |_| Vec::new(), 1),
    ];
    for (character, card, pool_of, upgrade) in cases {
        let missing = |potion: &str| {
            let (_, catalog, _) = generation_potion_root_with(character, potion, &[card], &[]);
            let pool = if card == "ABUNDANCE" {
                abundance_defect.clone()
            } else {
                pool_of(&catalog)
            };
            assert!(pool.len() > 4, "{card}: a pool larger than any prefix");
            pool.into_iter()
                .filter(|id| {
                    catalog
                        .atom(&crate::catalog::CardIdentity {
                            id: *id,
                            upgrade,
                            enchantment: None,
                        })
                        .is_none()
                })
                .collect::<Vec<_>>()
        };
        for potion in [
            "SKILL_POTION",
            "POWER_POTION",
            "COLORLESS_POTION",
            "OROBIC_ACID",
        ] {
            assert_eq!(
                missing(potion),
                Vec::<CardId>::new(),
                "{card} beside {potion}"
            );
        }
        assert!(
            !missing("BLOCK_POTION").is_empty(),
            "{card}: without a generation potion the preview stays a prefix"
        );
    }
}

/// A document that records NO profile still refuses every generation potion
/// by name, at admission and at use (#3141): the pools are profile-filtered,
/// so an unrecorded profile has no exact pool. Entropic Brew, which can
/// procure any of the four, refuses under its own name.
#[test]
fn an_unrecorded_profile_refuses_the_generation_potions_by_name() {
    for (potion, missing) in [
        ("ATTACK_POTION", "generation potion pool provenance"),
        ("SKILL_POTION", "generation potion pool provenance"),
        ("POWER_POTION", "generation potion pool provenance"),
        ("COLORLESS_POTION", "generation potion pool provenance"),
        ("OROBIC_ACID", "Orobic generation provenance"),
        ("ENTROPIC_BREW", "Entropic generation-potion provenance"),
    ] {
        let (mut document, _, _) =
            generation_potion_root("CHARACTER.DEFECT", potion, &GENERATION_POTION_HIDDEN);
        assert!(document.player.remove("splash_unlock_epochs").is_some());
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document).unwrap();
        let state = crate::boundary::HotBoundary::from_canonical(&document, &catalog).unwrap();
        assert!(catalog.splash_unlock_epochs().is_none());
        assert!(!state.fully_unlocked_card_pool_epochs);
        let refusal =
            crate::engine::admit(&document, &state, &catalog).expect_err("no recorded profile");
        let text = refusal.to_string();
        assert!(text.contains(missing), "{potion}: {text}");
        assert!(
            !text.contains("Part D potion prerequisites"),
            "{potion}: the named prerequisite replaces the bundled name: {text}"
        );
        assert!(
            use_potion_zero(&state, &catalog).is_err(),
            "{potion}: the use refuses too"
        );
    }
}

/// Entropic Brew on a partial profile now admits (#3141): its procurement
/// gate requires each generation potion it can procure to have exact pool
/// provenance, which a recorded partial profile now gives. The three corpus
/// fights this freed (`fe3c8051b05a7ded`, `f8b9e283ddd0bc9c`,
/// `f4d10c8afe9771b3`) are Ironclad, and so is this root (a Defect owner's
/// factory pool reaches a potion body outside the modeled set and refuses
/// "owner potion generation body closure", which is not this witness); the
/// profile hides `COLORLESS5_EPOCH`, so its Colorless Potion pool is filtered.
#[test]
fn entropic_brew_admits_on_a_recorded_partial_profile() {
    let (document, catalog, state) = generation_potion_root(
        "CHARACTER.IRONCLAD",
        "ENTROPIC_BREW",
        &GENERATION_POTION_HIDDEN,
    );
    assert!(catalog.splash_unlock_epochs().is_some());
    crate::engine::admit(&document, &state, &catalog).unwrap_or_else(|refusal| panic!("{refusal}"));
}

/// The opening hands its root the AfterEnergyReset ledger (#3687).
///
/// The reported fight is a fully-unlocked Silent holding Entropic Brew
/// (seanb/J8JL0SC7A2JX floor 31). Entropic Brew can procure Colorless Potion,
/// whose pool reaches Entropy, whose five-class transform closure reaches
/// Black Hole, the Regent Star writers and an energy-next-turn peer: the
/// three legs of admission's `terminal star/orb AfterEnergyReset order` gate,
/// all from the catalog, with no listener live.
///
/// The opened root admits because it records the entry's empty acquisition
/// order. The same root without the field is the pre-#3687 production root,
/// and it still refuses by name: an arbitrary checkpoint that does not say
/// its order is not an entry.
#[test]
fn the_opened_root_carries_the_after_energy_reset_ledger() {
    const ORDER: &str = "after_energy_reset_order";
    // v0.113.0 (#4181): Entropic Brew draws the player's NonCombatGeneration
    // ([`with_player_rng`]).
    let mut case = with_player_rng(owner_deck_with("CHARACTER.SILENT", &[]));
    case["save"]["players"][0]["potions"] =
        Value::Array(vec![potion_row("POTION.ENTROPIC_BREW", 0)]);
    let pre_hook = pre_hook(&case).expect("the pre-hook opening builds");
    assert_eq!(
        pre_hook.document.player.get(ORDER),
        Some(&Value::Array(Vec::new()))
    );
    let opening = open_with_reset_ledger(&case).expect("opens");
    let document = &opening.document;
    assert_eq!(document.player.get(ORDER), Some(&Value::Array(Vec::new())));
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document).unwrap();
    let state = crate::boundary::HotBoundary::from_canonical(document, &catalog).unwrap();
    assert_eq!(state.fanouts.after_energy_reset_order(), Some(&[][..]));
    assert!(state.fanouts.after_energy_reset_order_is_explicit());
    crate::engine::admit(document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("the opened root admits: {refusal}"));
    assert_eq!(
        &crate::boundary::HotBoundary::to_canonical(&state, &catalog),
        document
    );

    let mut legacy = document.clone();
    assert!(legacy.player.remove(ORDER).is_some());
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&legacy).unwrap();
    let state = crate::boundary::HotBoundary::from_canonical(&legacy, &catalog).unwrap();
    assert_eq!(state.fanouts.after_energy_reset_order(), None);
    let refusal = crate::engine::admit(&legacy, &state, &catalog).expect_err("no recorded order");
    assert!(
        refusal.contains(crate::engine::admission::MissingCapability::ArgumentShape(
            "terminal star/orb AfterEnergyReset order"
        )),
        "{refusal}"
    );
}

/// Abundance offers the recorded profile's owner-Power pool (#3285), on both
/// profiles, and a partial-profile pending screen round-trips the boundary.
///
/// `Abundance/<OnPlay>d__6::MoveNext` `0x3888ec`: `Owner.Character.CardPool`
/// through `GetUnlockedCards(Owner.UnlockState, ..)` (IL_0027-IL_0058), the
/// Power `Where` (IL_005d-IL_007c, predicate `0x3888de`), then the first three
/// of one `GetDistinctForCombat` shuffle (IL_0081-IL_0097), each upgraded
/// (`CardCmd::Upgrade` IL_00b8). This profile hides `DEFECT5_EPOCH` and
/// `DEFECT7_EPOCH`, which removes `SMOKESTACK` from the Defect Power pool, so
/// the partial root shuffles a shorter pool than the frozen
/// `ABUNDANCE_POWER_POOLS_V1101` row; the fully-unlocked control shuffles
/// exactly that row. Until #3285 the partial root refused by name
/// (`PartialUnlockProfile(ABUNDANCE)`).
///
/// The partial arm then round-trips the suspended screen:
/// `to_canonical` -> a fresh `catalog_from_canonical` + `from_canonical` (the
/// pending decoder checks each option against the recorded pool) ->
/// `to_canonical` is the identity, and the rebuilt state resolves the screen
/// to the chosen upgraded Power.
#[test]
fn abundance_offers_the_recorded_profile_owner_power_pool() {
    use crate::content_tables::CardType;
    use crate::ids::CardId;
    let frozen = crate::content_tables::ABUNDANCE_POWER_POOLS_V1101
        .iter()
        .find_map(|(name, pool)| (*name == "Defect").then_some(pool.to_vec()))
        .unwrap();
    assert!(frozen.contains(&CardId::Smokestack));
    for (hidden, partial) in [
        (&["DEFECT5_EPOCH", "DEFECT7_EPOCH"][..], true),
        (&[][..], false),
    ] {
        let case = with_hidden_epochs(owner_deck_with("CHARACTER.DEFECT", &["ABUNDANCE"]), hidden);
        let (document, catalog, state) = owner_pool_root(&case, &["ABUNDANCE"]);
        assert_eq!(catalog.splash_unlock_epochs().is_some(), partial);
        assert_eq!(state.fully_unlocked_card_pool_epochs, !partial);
        crate::engine::admit(&document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("hidden={hidden:?}: {refusal}"));
        let pool =
            catalog.owner_type_generation_pool(crate::catalog::RewardPool::Defect, CardType::Power);
        assert_eq!(!pool.contains(&CardId::Smokestack), partial);
        assert_eq!(pool == frozen, !partial, "hidden={hidden:?}");

        let expected = distinct_prefix(&mut generation_rng(&state), &pool, 3);
        let played = play(
            &state,
            &catalog,
            hand_card_uid(&state, &catalog, CardId::Abundance),
            None,
        )
        .unwrap_or_else(|refusal| panic!("Abundance plays: {refusal:?}"));
        let wire = crate::boundary::HotBoundary::to_canonical(&played, &catalog);
        assert_eq!(wire.player["pending"][0], "abundance_select");
        let offered: Vec<(CardId, i64)> = wire.player["pending"][3]
            .as_array()
            .expect("the options")
            .iter()
            .map(|option| {
                (
                    CardId::from_str(option[0].as_str().unwrap()).unwrap(),
                    option[1].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            offered,
            expected.iter().map(|id| (*id, 1)).collect::<Vec<_>>(),
            "hidden={hidden:?}"
        );
        if !partial {
            continue;
        }
        let rebuilt_catalog = crate::boundary::HotBoundary::catalog_from_canonical(&wire)
            .expect("the suspended partial-profile screen builds a catalog");
        let rebuilt = crate::boundary::HotBoundary::from_canonical(&wire, &rebuilt_catalog)
            .expect("the suspended partial-profile screen hydrates");
        assert!(rebuilt_catalog.splash_unlock_epochs().is_some());
        assert_eq!(
            crate::boundary::HotBoundary::to_canonical(&rebuilt, &rebuilt_catalog),
            wire
        );
        crate::engine::admit(&wire, &rebuilt, &rebuilt_catalog)
            .unwrap_or_else(|refusal| panic!("the suspended screen admits: {refusal}"));
        let resolved = crate::engine::apply_action_into(
            &rebuilt,
            &rebuilt_catalog,
            &crate::engine::Action::Select {
                answer: crate::engine::SelectionAnswer::OptionIndex(1),
            },
            &mut Vec::new(),
        )
        .expect("the rebuilt screen resolves");
        let generated = *resolved
            .piles
            .get(crate::hot::PileId::Hand)
            .as_slice()
            .last()
            .unwrap();
        assert_eq!(
            rebuilt_catalog.spec(generated.atom).unwrap().identity,
            crate::catalog::CardIdentity {
                id: expected[1],
                upgrade: 1,
                enchantment: None,
            }
        );
    }
}

/// A document that records NO profile still refuses every widened generator
/// by name, at admission and at the body (#2560).
///
/// Deleting `player.splash_unlock_epochs` leaves neither the fully-unlocked
/// flag nor a catalog profile, so `unlock_profile_is_recorded` is false.
#[test]
fn an_unrecorded_profile_still_refuses_the_owner_pool_generators_by_name() {
    use crate::ids::CardId;
    for (card, missing) in [
        ("DISCOVERY", "Discovery generation provenance"),
        ("JACKPOT", "jackpot generation provenance"),
        ("DISTRACTION", "distraction generation provenance"),
        ("WHITE_NOISE", "white noise generation provenance"),
        // The Colorless half of #2560: the recorded-profile Colorless pool
        // needs a recorded profile just the same.
        (
            "JACK_OF_ALL_TRADES",
            "jack of all trades generation provenance",
        ),
        ("BUNDLE_OF_JOY", "bundle of joy generation provenance"),
        (
            "MANIFEST_AUTHORITY",
            "manifest authority generation provenance",
        ),
    ] {
        let case = owner_deck_with("CHARACTER.DEFECT", &[card]);
        let (mut document, _, _) = owner_pool_root(&case, &[card]);
        assert!(document.player.remove("splash_unlock_epochs").is_some());
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document).unwrap();
        let state = crate::boundary::HotBoundary::from_canonical(&document, &catalog).unwrap();
        assert!(catalog.splash_unlock_epochs().is_none());
        assert!(!state.fully_unlocked_card_pool_epochs);
        let refusal =
            crate::engine::admit(&document, &state, &catalog).expect_err("no recorded profile");
        assert!(refusal.to_string().contains(missing), "{card}: {refusal}");
        let id = CardId::from_str(card).unwrap();
        let target = (card == "JACKPOT").then_some(0);
        assert!(
            play(
                &state,
                &catalog,
                hand_card_uid(&state, &catalog, id),
                target
            )
            .is_err(),
            "{card}: the body refuses too"
        );
    }
}

/// Vexing Puzzlebox's Necrobinder root now admits (#2946): the relic reads its
/// OWNER's pool (`VexingPuzzlebox/<AfterPlayerTurnStart>d__2::MoveNext`
/// `0x333de0` IL_005d-IL_0082), and admission checks the Necrobinder closure
/// (`boundary::vexing_puzzlebox_owner_closure_is_exact`) instead of the
/// Ironclad Stoke closure. The profile hides `DEFECT7_EPOCH`, which gates no
/// Necrobinder row.
#[test]
fn a_necrobinder_vexing_puzzlebox_root_admits_on_its_recorded_profile() {
    let (document, catalog, state) = owner_pool_root(&puzzlebox_case("CHARACTER.NECROBINDER"), &[]);
    assert!(catalog.splash_unlock_epochs().is_some());
    crate::engine::admit(&document, &state, &catalog).unwrap_or_else(|refusal| panic!("{refusal}"));
    assert!(crate::boundary::vexing_puzzlebox_owner_closure_is_exact(
        &catalog,
        crate::catalog::RewardPool::Necrobinder
    ));
}

// ---------------------------------------------------------------------------
// #3162: Jeweled Mask, Funerary Mask, Radiant Pearl, Big Mushroom, Tea of
// Discourtesy, Planisphere and Pantograph
// ---------------------------------------------------------------------------
//
// The frozen Python oracle that printed the parity digests above is deleted
// (#2827), so these witnesses pin the IL's observable effect piecewise. The
// certification witness is the eval census: every corpus capture holding one
// of these relics that now roots matches its own `.mcr` opening checkpoint
// (tabulated in the #3162 invariant walk).

/// `open` on the case's facts with the inventory NOT vouched for as dispatch
/// order (a `.run`-only root's provenance).
fn open_unvouched(case: &Value) -> Result<Opening, OpeningRefusal> {
    let mut facts = entry_facts(case);
    facts.relic_entry.dispatch_ordered = false;
    open_facts(&facts)
}

fn open_facts(entry: &crate::entry::document::EntryDocument) -> Result<Opening, OpeningRefusal> {
    build_opening(entry, &OpeningOptions::default())
}

fn pile_ids_and_uids(
    document: &crate::canonical::CanonicalStateV2,
    pile: &str,
) -> Vec<(String, Option<u64>)> {
    document.piles[pile]
        .iter()
        .map(|card| (card.id.clone(), card.uid))
        .collect()
}

/// `JeweledMask/<BeforeHandDraw>d__2::MoveNext` (`0x3272f4`) moves the one
/// deck Power from Draw to the Hand's bottom before the deal, so the Hand is
/// that Power followed by a five-card prefix draw of the rest, and the uid
/// check accepts it only through `jeweled_mask_moved_order`.
#[test]
fn a_jeweled_mask_save_lifts_its_power_to_the_hand_before_the_deal() {
    let control = open(&with_deck_front(&[deck_card("INFLAME")])).expect("the control opens");
    let mut case = with_deck_front(&[deck_card("INFLAME")]);
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.JEWELED_MASK"}),
    );
    let opening = open(&case).expect("Jeweled Mask opens");
    let hand = pile_ids_and_uids(&opening.document, "hand");
    assert_eq!(hand.len(), 6, "{hand:?}");
    assert_eq!(hand[0].0, "INFLAME", "{hand:?}");
    let control_cards: Vec<_> = pile_ids_and_uids(&control.document, "hand")
        .into_iter()
        .chain(pile_ids_and_uids(&control.document, "draw"))
        .filter(|card| card.0 != "INFLAME")
        .collect();
    let dealt: Vec<_> = hand[1..].iter().map(|card| card.0.clone()).collect();
    let prefix: Vec<_> = control_cards[..5]
        .iter()
        .map(|card| card.0.clone())
        .collect();
    assert_eq!(
        dealt, prefix,
        "the deal is a prefix of the pile without the Power"
    );
    assert_eq!(
        opening.document.rng["sel"].counter,
        control.document.rng["sel"].counter + 1,
        "one NextItem draw"
    );
}

/// #3176: the lifted Power is free on the canonical root, not only inside the
/// opening's hot state. `CardModel::SetToFreeThisTurn` (`0x7d3c9`, called at
/// `JeweledMask/<BeforeHandDraw>d__2::MoveNext` `0x3272f4` `IL_00f3`) appends
/// an Energy `ThisTurnOrPlayed` Set-0 row (`CardEnergyCost::
/// SetThisTurnOrUntilPlayed` `0x11e1d6`) and a temporary Star row; nothing
/// clears them before the turn ends or the card is played. Before the fix the
/// rows were live in the engine and absent from the emitted document, so a
/// reloaded root charged Demon Form's full 3 and the recorded line ran out of
/// Energy (the census's `NetPlayCardAction is not legal`).
#[test]
fn a_jeweled_mask_power_stays_free_through_the_canonical_root() {
    let mut case = with_deck_front(&[deck_card("DEMON_FORM")]);
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.JEWELED_MASK"}),
    );
    let opening = open(&case).expect("Jeweled Mask opens");
    let power = opening.document.piles["hand"][0].clone();
    assert_eq!(power.id, "DEMON_FORM");
    let physical = power
        .physical_state
        .as_ref()
        .expect("the free rows project as slot 7");
    // v0.113.0 (#4181): `JeweledMask/<BeforeHandDraw>d__2::MoveNext`
    // (`0x365ba8` IL_00f3) calls `CardModel::SetToFreeThisCombat` where
    // v0.111.0 called `SetToFreeThisTurn`, so the Energy row expires
    // ThisCombat (0, was ThisTurnOrPlayed 6) and the Star row is permanent.
    assert_eq!(
        physical,
        &serde_json::json!([
            "PHYSICAL_CARD_STATE",
            [[1, 0, 0, false]],
            0,
            false,
            [[0, false, false]]
        ]),
        "one Energy ThisCombat Set-0 row and one combat-long Star row"
    );
    // The round trip is the identity, and the hydrated card is still free.
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
        .expect("the root builds a catalog");
    let mut state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
        .expect("the root hydrates");
    assert_eq!(
        crate::boundary::HotBoundary::to_canonical(&state, &catalog),
        opening.document
    );
    let uid = u32::try_from(power.uid.expect("a deck uid")).expect("a small uid");
    // v0.113.0 (#4181): the Star row is the combat-long one, not a
    // this-turn-or-played row.
    assert_eq!(
        state
            .card_states
            .get(uid)
            .free_star_cost_this_turn_or_played_rows,
        0
    );
    assert!(
        state
            .card_states
            .get(uid)
            .local_cost_modifiers
            .free_star_cost_this_combat()
    );
    // Free, so it plays on zero Energy and leaves the Energy untouched.
    state.energy = 0;
    let play = crate::engine::Action::Play {
        uid,
        target: None,
        selection: crate::engine::SelectionRef::NONE,
    };
    assert!(
        crate::engine::legal_actions(&state, &catalog).contains(&play),
        "the lifted Demon Form is playable on zero Energy"
    );
    let played = crate::engine::apply_action_into(&state, &catalog, &play, &mut Vec::new())
        .expect("the free Power plays");
    assert_eq!(played.energy, 0, "it cost nothing");
    assert!(
        played.powers.value(crate::ids::PowerId::DemonForm) > 0,
        "Demon Form resolved"
    );
}

/// #3178 x #3176 cross-slice witness: a `ROYALLY_APPROVED` Attack beside a
/// Power under Jeweled Mask. The two opening moves compose without touching
/// each other. Jeweled Mask's `BeforeHandDraw` (`0x3272f4`) runs first, on
/// the shuffled pile (#3404: `SetupPlayerTurn` `0x3f6c6c` IL_0177 precedes
/// the fixup), and filters Powers only (`<>c::<BeforeHandDraw>b__2_1`
/// `0x3272e1`); `RoyallyApproved::CanEnchantCardType` `0xd6290` keeps the
/// enchantment off Powers, so it lifts Inflame out of the pile. The Innate
/// fixup (`<>c::<SetupPlayerTurn>b__102_1` `0x3f256f`) then lifts the
/// enchanted Anger to the pile front, numbered 0 by the fixed-pile stamping. The Hand is Inflame followed by a prefix deal that opens with Anger,
/// and the opening's uid check accepts that order through
/// `jeweled_mask_moved_order`.
#[test]
fn a_royally_approved_card_and_a_jeweled_mask_power_compose_at_the_opening() {
    let mut case = with_deck_front(&[
        stone_row("ANGER", 0, Some(("ROYALLY_APPROVED", 1))),
        deck_card("INFLAME"),
    ]);
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.JEWELED_MASK"}),
    );
    let opening = open(&case).expect("Jeweled Mask with a Royally Approved card opens");
    let hand = pile_ids_and_uids(&opening.document, "hand");
    assert_eq!(hand.len(), 6, "{hand:?}");
    assert_eq!(
        hand[0].0, "INFLAME",
        "the lifted Power heads the Hand: {hand:?}"
    );
    assert_eq!(
        hand[1],
        ("ANGER".to_string(), Some(0)),
        "the Innate front is dealt first and keeps uid 0"
    );
    assert_eq!(
        opening.document.player.get("innate_min_draw"),
        Some(&Value::from(1))
    );
    assert_eq!(
        opening.document.piles["hand"][1].enchantment,
        Some(serde_json::json!(["ROYALLY_APPROVED", 1]))
    );
}

/// `jeweled_mask_moved_order` is the identity unless Jeweled Mask is owned
/// and the Hand's head is a deck Power; then that uid moves to the front.
#[test]
fn the_jeweled_mask_reorder_moves_only_a_deck_power_hand_head() {
    use super::jeweled_mask_moved_order;
    let opened = open(&with_deck_front(&[deck_card("INFLAME")]))
        .expect("the control opens")
        .document;
    let expected: Vec<Option<u64>> = (0..11).map(Some).collect();
    let owned = ["RELIC.JEWELED_MASK".to_string()];
    let mut lifted = opened.clone();
    {
        let hand = lifted.piles.get_mut("hand").expect("hand");
        hand[0].id = "INFLAME".to_string();
        hand[0].upgrade = 0;
        hand[0].uid = Some(7);
    }
    assert_eq!(
        jeweled_mask_moved_order(&lifted, expected.clone(), &[]),
        expected,
        "unowned"
    );
    let mut want = expected.clone();
    let seven = want.remove(7);
    want.insert(0, seven);
    assert_eq!(
        jeweled_mask_moved_order(&lifted, expected.clone(), &owned),
        want
    );
    let mut not_power = lifted.clone();
    not_power.piles.get_mut("hand").expect("hand")[0].id = "STRIKE_IRONCLAD".to_string();
    assert_eq!(
        jeweled_mask_moved_order(&not_power, expected.clone(), &owned),
        expected,
        "a non-Power head"
    );
    let mut fresh = lifted;
    fresh.piles.get_mut("hand").expect("hand")[0].uid = Some(42);
    assert_eq!(
        jeweled_mask_moved_order(&fresh, expected.clone(), &owned),
        expected,
        "a head that is not a deck uid"
    );
}

/// `RadiantPearl/<BeforeHandDraw>d__6::MoveNext` (`0x32f10c`) generates one
/// Luminesce into Hand before the deal: it heads the Hand with the first uid
/// past the deck, and the deal follows it unchanged.
#[test]
fn a_radiant_pearl_save_heads_the_hand_with_one_fresh_luminesce() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.RADIANT_PEARL")).expect("Radiant Pearl opens");
    let hand = pile_ids_and_uids(&opening.document, "hand");
    let deck = (hand.len() - 1 + opening.document.piles["draw"].len()) as u64;
    assert_eq!(hand[0], ("LUMINESCE".to_string(), Some(deck)), "{hand:?}");
    assert_eq!(hand[1..], pile_ids_and_uids(&control.document, "hand")[..]);
    assert_eq!(
        opening.document.player.get("next_card_uid"),
        Some(&Value::from(deck + 1))
    );
}

/// `NinjaScroll/<BeforeHandDraw>d__7::MoveNext` (`0x32b770`) generates three
/// Shivs into the Hand before the turn-one deal (#3619): they head the Hand
/// with the first three uids past the deck, in creation order, and the deal
/// follows them unchanged. No stream moves, the second turn generates none,
/// and the root loads and admits. The body is
/// `engine::relics::ninja_scroll_before_hand_draw`.
#[test]
fn a_ninja_scroll_save_heads_the_hand_with_three_fresh_shivs() {
    let control = opens_and_admits(&empty_belt_case(), "the control");
    let opening = opens_and_admits(&with_relic("RELIC.NINJA_SCROLL"), "Ninja Scroll");
    let hand = pile_ids_and_uids(&opening.document, "hand");
    let deck = (hand_size(&control.document) + control.document.piles["draw"].len()) as u64;
    assert_eq!(
        hand[..3],
        [
            ("SHIV".to_string(), Some(deck)),
            ("SHIV".to_string(), Some(deck + 1)),
            ("SHIV".to_string(), Some(deck + 2)),
        ],
        "{hand:?}"
    );
    assert_eq!(hand[3..], pile_ids_and_uids(&control.document, "hand")[..]);
    assert_eq!(
        pile_ids_and_uids(&opening.document, "draw"),
        pile_ids_and_uids(&control.document, "draw")
    );
    assert_eq!(
        opening.document.player.get("next_card_uid"),
        Some(&Value::from(deck + 3))
    );
    assert_eq!(opening.document.rng, control.document.rng);
    // Turn one only: the turn end discards the Hand, and the next one is the
    // ordinary five with no new Shiv.
    assert_eq!(hand_sizes_after_end_turns(&control, 1), [(2, 5)]);
    assert_eq!(hand_sizes_after_end_turns(&opening, 1), [(2, 5)]);
}

/// Ninja Scroll beside the other turn-one `BeforeHandDraw` bodies that are
/// not Hand/Draw movers: Pendulum and Pollinous Core write only their own
/// counters, so the Scroll still opens with its three Shivs ahead of the
/// deal. Blessed Antler and Toolbox refuse beside it by their own gates.
#[test]
fn ninja_scroll_opens_beside_counter_peers_and_refuses_beside_card_movers() {
    for peer in ["RELIC.PENDULUM", "RELIC.POLLINOUS_CORE"] {
        let case = with_relics(peer, "RELIC.NINJA_SCROLL");
        match open(&case) {
            Ok(opening) => {
                let hand = pile_ids_and_uids(&opening.document, "hand");
                assert!(
                    hand[..3].iter().all(|(id, _)| id == "SHIV"),
                    "{peer}: {hand:?}"
                );
            }
            // A counter relic whose saved counter the fixture does not carry
            // refuses by that relic's own name, never by the Scroll's.
            Err(refusal) => assert!(
                !refusal.to_string().contains("RELIC.NINJA_SCROLL"),
                "{peer}: {refusal}"
            ),
        }
    }
    // On an unvouched inventory; a vouched one is walked as recorded (#3635).
    for peer in ["RELIC.BLESSED_ANTLER", "RELIC.TOOLBOX"] {
        let mut facts = entry_facts(&with_relics(peer, "RELIC.NINJA_SCROLL"));
        facts.relic_entry.dispatch_ordered = false;
        let refusal = open_facts(&facts).unwrap_err();
        let name = peer.trim_start_matches("RELIC.");
        assert!(
            refusal.to_string().contains("NINJA_SCROLL") || refusal.to_string().contains(name),
            "{peer}: {refusal}"
        );
    }
}

/// `FuneraryMask/<BeforeHandDraw>d__6::MoveNext` (`0x325000`) inserts three
/// fresh Souls at random Draw positions before the deal, with the next three
/// uids in creation order; the deal can reach them.
#[test]
fn a_funerary_mask_save_shuffles_three_souls_into_draw_before_the_deal() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.FUNERARY_MASK")).expect("Funerary Mask opens");
    let deck = (hand_size(&control.document) + control.document.piles["draw"].len()) as u64;
    let mut souls: Vec<u64> = opening
        .document
        .piles
        .values()
        .flatten()
        .filter(|card| card.id == "SOUL")
        .filter_map(|card| card.uid)
        .collect();
    souls.sort_unstable();
    assert_eq!(souls, [deck, deck + 1, deck + 2]);
    assert_eq!(hand_size(&opening.document), 5);
    assert_eq!(
        opening.document.rng["rng"].counter,
        control.document.rng["rng"].counter + 3,
        "one Shuffle-stream draw per Soul"
    );
}

/// #3404: with a turn-one Draw-order relic owned, the pre-hook pile stays in
/// shuffled order and the Innate fixup runs in the engine after the relic
/// (`CombatManager/<SetupPlayerTurn>d__102::MoveNext` `0x3f6c6c`:
/// `BeforeHandDraw` IL_0177, the fixup IL_02b8-IL_0360).
///
/// Rows: `CARD.WRITHE` beside Funerary Mask. The shuffle leaves Writhe at
/// pile position 4 (`an_innate_card_the_shuffle_left_mid_pile_...`). Its
/// pre-hook row stays there, carrying the uid the fixed pile numbers it
/// with (0): sorting the pre-hook pile by uid is exactly the relic-less
/// control's build-time-fixed pile. After the deal Writhe heads the Hand
/// with uid 0, and removing it and the three Souls leaves the deck in the
/// shuffled relative order. The census witness is RAB8SE1H26ZH n47, whose
/// opening now matches its native card piles.
#[test]
fn a_funerary_mask_inserts_its_souls_before_the_innate_fixup() {
    let control_case = with_deck_front(&[deck_card("WRITHE")]);
    let mut case = control_case.clone();
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.FUNERARY_MASK"}),
    );
    let control = pre_hook(&control_case).expect("the control pre-hook builds");
    let built = pre_hook(&case).expect("the Funerary Mask pre-hook builds");
    assert_eq!(built.pile, control.pile, "the same shuffle");
    let draw = &built.document.piles["draw"];
    // v0.113.0 (#4181): Writhe's shuffled position is 3 (child-Rng shuffle).
    assert_eq!(
        (draw[3].id.as_str(), draw[3].uid),
        ("WRITHE", Some(0)),
        "the pre-hook pile keeps the shuffled order"
    );
    let mut by_uid = draw.clone();
    by_uid.sort_by_key(|card| card.uid);
    assert_eq!(by_uid, control.document.piles["draw"]);
    assert_eq!(control.document.piles["draw"][0].id, "WRITHE");

    let opening = open(&case).expect("Funerary Mask with an Innate card opens");
    assert_eq!(
        pile_ids_and_uids(&opening.document, "hand")[0],
        ("WRITHE".to_string(), Some(0))
    );
    assert_eq!(
        opening.document.player.get("innate_min_draw"),
        Some(&Value::from(1))
    );
    let dealt_deck: Vec<Option<u64>> = opening.document.piles["hand"]
        .iter()
        .chain(&opening.document.piles["draw"])
        .filter(|card| card.id != "SOUL" && card.id != "WRITHE")
        .map(|card| card.uid)
        .collect();
    let shuffled_deck: Vec<Option<u64>> = draw
        .iter()
        .filter(|card| card.id != "WRITHE")
        .map(|card| card.uid)
        .collect();
    assert_eq!(dealt_deck, shuffled_deck);
}

/// #3404: Jeweled Mask lifts an Innate Power out of the shuffled Draw before
/// the deferred fixup, so native clamps the hand draw to the Innate cards
/// left in Draw (`SetupPlayerTurn` `0x3f6c6c` IL_038b-IL_0395), not to the
/// deck's count. With the only Innate card lifted the clamp is the plain hand
/// draw either way and the opening admits; with more Innate cards than the
/// hand draw, the two clamps differ and the opening refuses by name.
#[test]
fn a_jeweled_mask_innate_power_lift_clamps_the_deferred_draw() {
    let mut one = with_deck_front(&[stone_row("AGGRESSION", 1, None)]);
    relic(
        &mut one,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.JEWELED_MASK"}),
    );
    let opening = open(&one).expect("one lifted Innate Power opens");
    assert_eq!(opening.document.piles["hand"][0].id, "AGGRESSION");
    assert_eq!(hand_size(&opening.document), 6);
    assert_eq!(
        opening.document.player.get("innate_min_draw"),
        Some(&Value::from(1))
    );

    let mut six = with_deck_front(&stone_rows("AGGRESSION", 1, 6));
    relic(
        &mut six,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.JEWELED_MASK"}),
    );
    let refusal = open(&six).expect_err("the two clamps differ");
    assert!(
        format!("{refusal:?}").contains("deferred turn-one Innate draw clamp"),
        "{refusal:?}"
    );
}

/// #3404: which openings defer the fixup. One of the three turn-one
/// Draw-order relics, and neither of the two owners whose uid stamping has its
/// own contract (Thieving Hopper, Ghost Seed). #3756: a charged Tea defers on
/// its own, and only without the other two. #4077: a spent Tea is inert and
/// leaves the relic's answer as it was. #4293: Toolbox, whose turn-one choice
/// parks ahead of the fixup, defers like them.
#[test]
fn only_a_draw_order_relic_without_a_stamping_owner_defers_the_fixup() {
    use super::defers_turn_one_fixup;
    use std::collections::BTreeSet;
    let set = |relics: &[&'static str]| relics.iter().copied().collect::<BTreeSet<&str>>();
    for relic in [
        "RELIC.FUNERARY_MASK",
        "RELIC.BLESSED_ANTLER",
        "RELIC.JEWELED_MASK",
        "RELIC.TOOLBOX",
    ] {
        assert!(
            defers_turn_one_fixup(&set(&[relic]), false, false),
            "{relic}"
        );
        assert!(
            !defers_turn_one_fixup(&set(&[relic]), true, false),
            "{relic} hopper"
        );
        assert!(
            !defers_turn_one_fixup(&set(&[relic, "RELIC.GHOST_SEED"]), false, false),
            "{relic} Ghost Seed"
        );
        assert!(
            defers_turn_one_fixup(&set(&[relic, "RELIC.TEA_OF_DISCOURTESY"]), false, false),
            "{relic} beside a spent Tea"
        );
    }
    assert!(!defers_turn_one_fixup(
        &set(&["RELIC.RADIANT_PEARL"]),
        false,
        false
    ));
    assert!(!defers_turn_one_fixup(&set(&[]), false, false));
    // The charge is read only for an owner.
    assert!(!defers_turn_one_fixup(&set(&[]), false, true));
    let tea = "RELIC.TEA_OF_DISCOURTESY";
    assert!(defers_turn_one_fixup(&set(&[tea]), false, true));
    assert!(!defers_turn_one_fixup(&set(&[tea]), false, false));
    // Charged Tea of Discourtesy defers even with Thieving Hopper present
    // (`BeforeCombatStart` Tea Dazed precedes turn-1 Hopper steal).
    assert!(defers_turn_one_fixup(&set(&[tea]), true, true), "hopper");
    assert!(!defers_turn_one_fixup(
        &set(&[tea, "RELIC.GHOST_SEED"]),
        false,
        true
    ));
}

/// Snecko Eye and Fake Snecko Eye (#3618): the Confused their
/// `BeforeCombatStart` applies rolls every card of the first deal once, in
/// draw order, on the `CombatEnergyCosts` stream the entry seeded
/// (`ConfusedPower::AfterCardDrawn` `0xa07f4`). The rolls are recomputed here
/// from the pre-hook stream and compared card by card. Snecko Eye also draws
/// two more (`ModifyHandDraw` `0x9ba8b`); Fake Snecko Eye does not; owning
/// both is one power at amount 2, so still one roll per card. Cards left in
/// Draw carry no roll, and nothing else in the opening moves.
#[test]
fn snecko_eyes_roll_each_card_of_the_first_deal_once_in_draw_order() {
    let control = open(&empty_belt_case())
        .expect("the control opens")
        .document;
    assert!(!control.player.contains_key("confused"));
    let confused_costs = |document: &crate::canonical::CanonicalStateV2, pile: &str| {
        document.piles[pile]
            .iter()
            .map(|card| card.physical_state.as_ref().map(|state| state[1].clone()))
            .collect::<Vec<_>>()
    };
    for (relics, hand) in [
        (&["RELIC.SNECKO_EYE"][..], 7_usize),
        (&["RELIC.FAKE_SNECKO_EYE"][..], 5),
        (&["RELIC.SNECKO_EYE", "RELIC.FAKE_SNECKO_EYE"][..], 7),
        (&["RELIC.FAKE_SNECKO_EYE", "RELIC.SNECKO_EYE"][..], 7),
    ] {
        let mut case = empty_belt_case();
        for id in relics {
            relic(
                &mut case,
                serde_json::json!({"floor_added_to_deck": 1, "id": id}),
            );
        }
        let built = pre_hook(&case)
            .expect("the pre-hook opening builds")
            .document;
        let opened = open(&case)
            .unwrap_or_else(|refusal| panic!("{relics:?} opens: {refusal:?}"))
            .document;
        assert_eq!(opened.player.get("confused"), Some(&Value::Bool(true)));
        assert_eq!(hand_size(&opened), hand, "{relics:?}");

        // The deal is a prefix draw of the pre-hook pile, in order.
        let dealt: Vec<Option<u64>> = opened.piles["hand"]
            .iter()
            .chain(&opened.piles["draw"])
            .map(|card| card.uid)
            .collect();
        let pile: Vec<Option<u64>> = built.piles["draw"].iter().map(|card| card.uid).collect();
        assert_eq!(dealt, pile, "{relics:?}");

        // One `NextInt(4)` per drawn card, from the stream the entry seeded.
        // A card's cost rows are slot 1 of its `PHYSICAL_CARD_STATE`, each
        // `[kind, amount, expiration, reduce_only]`: kind 1 is `Set`,
        // expiration 0 is `ThisCombat` (`EnergyCost.SetThisCombat(roll, false)`).
        let before = &built.rng["energy_costs"];
        let mut stream = crate::rng::Xoshiro256StarStar {
            words: before.words,
            counter: before.counter,
        };
        let rolls: Vec<Option<Value>> = (0..hand)
            .map(|_| {
                let roll = stream.next_bounded(4).expect("a bound of four");
                Some(serde_json::json!([[1, roll, 0, false]]))
            })
            .collect();
        assert_eq!(confused_costs(&opened, "hand"), rolls, "{relics:?}");
        let after = &opened.rng["energy_costs"];
        assert_eq!(after.counter, before.counter + hand as u64, "{relics:?}");
        assert_eq!(after.words, stream.words, "{relics:?}");
        assert!(
            confused_costs(&opened, "draw").iter().all(Option::is_none),
            "{relics:?}: an undrawn card carries no roll"
        );

        // Nothing else moved: every other stream and the enemies are the
        // control's.
        for (name, state) in &control.rng {
            if name != "energy_costs" {
                assert_eq!(opened.rng.get(name), Some(state), "{relics:?} {name}");
            }
        }
        assert_eq!(opened.monsters, control.monsters, "{relics:?}");
    }
}

/// `BigMushroom::ModifyHandDraw` (`0x90aa8`) takes two from the turn-1 draw;
/// its `AfterRoomEntered` is a visual scale, so nothing else moves.
#[test]
fn a_big_mushroom_save_deals_three() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.BIG_MUSHROOM")).expect("Big Mushroom opens");
    assert_eq!(hand_size(&opening.document), 3);
    assert_eq!(
        pile_ids_and_uids(&opening.document, "hand")[..],
        pile_ids_and_uids(&control.document, "hand")[..3]
    );
    assert_eq!(opening.document.rng, control.document.rng);
}

/// Any two of the turn-1 `BeforeHandDraw` Draw/Hand card movers refuse by
/// name on an unvouched inventory (`refuse_unordered_hand_draw_card_peers`),
/// Ninja Scroll among them since #3619 retired its body gate.
///
/// A vouched inventory opens (#3635): the engine walks the pair as recorded.
/// The generators take the uids past the deck in that order, the Hand writers
/// head the Hand in that order, and the root is admitted. The game's own
/// piles for each pair are asserted in
/// `engine::relics`' `before_hand_draw_relics_run_in_the_recorded_order_the_game_runs`.
#[test]
fn every_pair_of_hand_draw_card_movers_follows_a_recorded_order_or_refuses() {
    let movers = [
        "RELIC.FUNERARY_MASK",
        "RELIC.JEWELED_MASK",
        "RELIC.NINJA_SCROLL",
        "RELIC.RADIANT_PEARL",
    ];
    // What each generator adds: (card id, count, into the Hand).
    let generated = |relic: &str| match relic {
        "RELIC.FUNERARY_MASK" => Some(("SOUL", 3, false)),
        "RELIC.NINJA_SCROLL" => Some(("SHIV", 3, true)),
        "RELIC.RADIANT_PEARL" => Some(("LUMINESCE", 1, true)),
        _ => None,
    };
    let control = opens_and_admits(&empty_belt_case(), "the control");
    let deck = (hand_size(&control.document) + control.document.piles["draw"].len()) as u64;
    for (index, first) in movers.iter().enumerate() {
        for second in &movers[index + 1..] {
            for order in [[*first, *second], [*second, *first]] {
                let case = with_relics(order[0], order[1]);
                // Unvouched: the gate is ownership, and names them sorted.
                let mut facts = entry_facts(&case);
                facts.relic_entry.dispatch_ordered = false;
                match open_facts(&facts) {
                    Err(OpeningRefusal::RelicCombinationRefused { relics, .. }) => {
                        assert_eq!(relics, [first.to_string(), second.to_string()]);
                    }
                    other => panic!("{first} + {second}: {:?}", other.err()),
                }
                // Vouched: opened in the recorded order.
                let opening = opens_and_admits(&case, &format!("{order:?}"));
                let hand = pile_ids_and_uids(&opening.document, "hand");
                let all: Vec<(String, Option<u64>)> = hand
                    .iter()
                    .cloned()
                    .chain(pile_ids_and_uids(&opening.document, "draw"))
                    .collect();
                let mut next = deck;
                let mut hand_head = Vec::new();
                for relic in order {
                    let Some((id, count, into_hand)) = generated(relic) else {
                        continue;
                    };
                    let uids: Vec<Option<u64>> = (next..next + count).map(Some).collect();
                    next += count;
                    let mut found: Vec<Option<u64>> = all
                        .iter()
                        .filter(|(card, uid)| card == id && uids.contains(uid))
                        .map(|(_, uid)| *uid)
                        .collect();
                    found.sort();
                    assert_eq!(found, uids, "{order:?}: {id} uids in walk order");
                    if into_hand {
                        hand_head.extend(uids.into_iter().map(|uid| (id.to_string(), uid)));
                    }
                }
                assert_eq!(
                    opening.document.player.get("next_card_uid"),
                    Some(&Value::from(next)),
                    "{order:?}"
                );
                // The Hand writers' cards, in recorded order, ahead of the
                // deal (a Jeweled Mask Power may sit among them).
                let fresh_in_hand: Vec<(String, Option<u64>)> = hand
                    .iter()
                    .filter(|(id, _)| id == "SHIV" || id == "LUMINESCE")
                    .cloned()
                    .collect();
                assert_eq!(fresh_in_hand, hand_head, "{order:?}: {hand:?}");
                let lead = hand_head.len() + usize::from(order.contains(&"RELIC.JEWELED_MASK"));
                assert!(
                    hand.iter()
                        .skip(lead)
                        .all(|(id, _)| id != "SHIV" && id != "LUMINESCE"),
                    "{order:?}: {hand:?}"
                );
            }
        }
    }
    let set = |relics: &[&'static str]| relics.iter().copied().collect();
    assert!(
        super::refuse_unordered_hand_draw_card_peers(
            &set(&["RELIC.JEWELED_MASK", "RELIC.NINJA_SCROLL"]),
            false
        )
        .is_err()
    );
    // A vouched inventory records the order the engine walks (#3635).
    assert!(
        super::refuse_unordered_hand_draw_card_peers(
            &set(&["RELIC.JEWELED_MASK", "RELIC.NINJA_SCROLL"]),
            true
        )
        .is_ok()
    );
    assert!(
        super::refuse_unordered_hand_draw_card_peers(
            &set(&[
                "RELIC.JEWELED_MASK",
                "RELIC.PENDULUM",
                "RELIC.POLLINOUS_CORE"
            ]),
            false
        )
        .is_ok()
    );
}

/// The uid check's pre-deal Hand-head arm refuses a Luminesce that is not the
/// Hand's head, or that `next_card_uid` does not account for.
#[test]
fn the_uid_check_holds_radiant_pearls_luminesce_to_the_hand_head() {
    use super::{PreDeal, check_card_identity_allocation, expected_identity_order};
    let case = with_relic("RELIC.RADIANT_PEARL");
    let built = pre_hook(&case).expect("the pre-hook opening builds");
    let opened = open(&case).expect("Radiant Pearl opens").document;
    let expected = expected_identity_order(&built.document, None);
    let head = PreDeal {
        hand_head: 1,
        ..PreDeal::default()
    };
    assert_eq!(
        check_card_identity_allocation(&opened, &expected, head),
        Ok(())
    );
    let refuses = |document: &crate::canonical::CanonicalStateV2| {
        matches!(
            check_card_identity_allocation(document, &expected, head),
            Err(OpeningRefusal::CardIdentityAllocationDiverged { .. })
        )
    };
    let mut swapped = opened.clone();
    swapped.piles.get_mut("hand").expect("hand").swap(0, 1);
    assert!(refuses(&swapped), "a Luminesce behind a dealt card refuses");
    let mut undercounted = opened.clone();
    undercounted
        .player
        .insert("next_card_uid".to_string(), Value::from(10));
    assert!(
        refuses(&undercounted),
        "next_card_uid short of the insert refuses"
    );
    assert!(
        matches!(
            check_card_identity_allocation(&opened, &expected, 0),
            Err(OpeningRefusal::CardIdentityAllocationDiverged { .. })
        ),
        "an unannounced Hand head refuses"
    );
}

/// `tea_of_discourtesy_combats_left`: a spent Tea (`CombatsLeft` 0) is inert
/// and opens with the counter projected; an absent or out-of-domain counter
/// refuses as not exact.
#[test]
fn tea_of_discourtesy_opens_spent_and_refuses_an_unknown_counter() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let spent = open(&with_relic_counter(
        "RELIC.TEA_OF_DISCOURTESY",
        "CombatsLeft",
        0,
    ))
    .expect("a spent Tea opens");
    assert_eq!(
        spent.document.player.get("tea_discourtesy_combats_left"),
        Some(&Value::from(0))
    );
    assert_eq!(spent.document.piles, control.document.piles);
    for case in [
        with_relic_counter("RELIC.TEA_OF_DISCOURTESY", "CombatsLeft", 2),
        with_relic("RELIC.TEA_OF_DISCOURTESY"),
    ] {
        assert!(matches!(
            open(&case),
            Err(OpeningRefusal::RelicCounterNotExact {
                relic: "RELIC.TEA_OF_DISCOURTESY",
                ..
            })
        ));
    }
}

fn deck_uids_in_deal_order(document: &crate::canonical::CanonicalStateV2) -> Vec<Option<u64>> {
    document.piles["hand"]
        .iter()
        .chain(&document.piles["draw"])
        .filter(|card| card.id != "DAZED")
        .map(|card| card.uid)
        .collect()
}

fn dazed_uids(document: &crate::canonical::CanonicalStateV2) -> Vec<Option<u64>> {
    let mut uids: Vec<Option<u64>> = document.piles["hand"]
        .iter()
        .chain(&document.piles["draw"])
        .filter(|card| card.id == "DAZED")
        .map(|card| card.uid)
        .collect();
    uids.sort_unstable();
    uids
}

/// A charged Tea of Discourtesy (#3756,
/// `TeaOfDiscourtesy/<BeforeCombatStart>d__16::MoveNext` `0x3324dc`): the
/// opening writes the charge, `engine::fire_before_combat_start` inserts two
/// Dazed into Draw on the next two uids and spends it, and the deal then
/// draws from that pile. The ten deck cards keep the control's order around
/// the inserts, and the `Rng` stream is two draws ahead of the control's.
#[test]
fn a_charged_tea_of_discourtesy_opens_with_two_dazed_and_spends_the_charge() {
    let control = open(&empty_belt_case())
        .expect("the control opens")
        .document;
    let case = with_relic_counter("RELIC.TEA_OF_DISCOURTESY", "CombatsLeft", 1);
    let built = pre_hook(&case).expect("the pre-hook opening builds");
    assert_eq!(
        built.document.player.get("tea_discourtesy_combats_left"),
        Some(&Value::from(1)),
        "the charge reaches the pre-hook document"
    );
    assert!(dazed_uids(&built.document).is_empty());
    let opened = open(&case).expect("a charged Tea opens").document;
    assert_eq!(
        opened.player.get("tea_discourtesy_combats_left"),
        Some(&Value::from(0)),
        "the body spends the charge"
    );
    assert_eq!(dazed_uids(&opened), [Some(10), Some(11)]);
    assert_eq!(opened.player.get("next_card_uid"), Some(&Value::from(12)));
    assert_eq!(hand_size(&opened), hand_size(&control));
    assert_eq!(
        opened.piles["hand"].len() + opened.piles["draw"].len(),
        12,
        "the deck and the two Dazed"
    );
    assert_eq!(
        deck_uids_in_deal_order(&opened),
        deck_uids_in_deal_order(&control)
    );
    assert_ne!(opened.rng, control.rng, "the two position draws");
}

/// The same charged Tea over a deck the turn-one fixup reorders (#3756): the
/// pre-hook pile stays shuffled (Writhe mid-pile on its shuffled uid 4, where
/// a spent Tea's pile has it in front), the Dazed are inserted into that
/// pile, and the engine's deferred fixup then carries Writhe to the hand's
/// head. The frozen oracle opened this save the same way: `WRITHE:4` with
/// the Dazed on uids 11 and 12 (see
/// `the_post_fixup_order_refuses_a_ghost_seed_numbering`).
///
/// The spent twin (#4108) creates nothing (`0x3324dc` `IL_001e`-`IL_0026`),
/// so it is restamped in post-fixup order like a deck with no Tea: it opens
/// `WRITHE:0` with the no-Tea case's piles, the oracle's `a55a448c…`.
#[test]
fn a_charged_tea_of_discourtesy_inserts_into_the_shuffled_pile() {
    let tea = |combats_left: i64| {
        let mut case = with_deck_front(&[deck_card("WRITHE")]);
        relic(
            &mut case,
            serde_json::json!({
                "floor_added_to_deck": 1, "id": "RELIC.TEA_OF_DISCOURTESY",
                "props": {"ints": [{"name": "CombatsLeft", "value": combats_left}]}}),
        );
        case
    };
    let first = |case: &Value| {
        let draw = &pre_hook(case)
            .expect("the pre-hook opening builds")
            .document
            .piles["draw"];
        (draw[0].id.clone(), draw[3].id.clone(), draw[3].uid)
    };
    // v0.113.0 (#4181): the child-Rng UnstableShuffle leaves Writhe (deck row
    // 0) at shuffled position 3, not v0.111.0's 4; still mid-pile.
    let (front, fourth, fourth_uid) = first(&tea(1));
    assert_ne!(front, "WRITHE", "a charged Tea's pile is still shuffled");
    assert_eq!((fourth.as_str(), fourth_uid), ("WRITHE", Some(3)));
    assert_eq!(first(&tea(0)).0, "WRITHE", "a spent Tea's pile is fixed");

    let opened = open(&tea(1))
        .expect("a charged Tea over an Innate deck opens")
        .document;
    assert_eq!(
        hand_ids_and_uids(&opened)[0],
        ("WRITHE".to_string(), Some(3))
    );
    assert_eq!(dazed_uids(&opened), [Some(11), Some(12)]);
    let mut fixed: Vec<Option<u64>> = (0..11).map(Some).collect();
    fixed.remove(3);
    fixed.insert(0, Some(3));
    assert_eq!(deck_uids_in_deal_order(&opened), fixed);
    let spent = open(&tea(0))
        .expect("a spent Tea over an Innate deck opens")
        .document;
    let without = open(&with_deck_front(&[deck_card("WRITHE")]))
        .expect("the Innate deck opens")
        .document;
    assert_eq!(
        hand_ids_and_uids(&spent)[0],
        ("WRITHE".to_string(), Some(0))
    );
    assert_eq!(
        deck_uids_in_deal_order(&spent),
        (0..11).map(Some).collect::<Vec<_>>()
    );
    assert_eq!(spent.piles, without.piles);
    assert!(
        python_view(&spent)
            .differential_digest()
            // v0.113.0 (#4181): Rust-derived; the oracle's `a55a448c…` moved only
            // by `game_build` and the child-Rng shuffle's deal.
            .starts_with("d1874033"),
        "{}",
        python_view(&spent).differential_digest()
    );
}

/// #4077: a spent Tea of Discourtesy beside Blessed Antler over a deck the
/// turn-one fixup reorders. The spent body leaves before making a card
/// (`TeaOfDiscourtesy/<BeforeCombatStart>d__16::MoveNext` `0x3324dc`
/// IL_001e-IL_0026) and `SetupPlayerTurn`'s fixup reads no relic
/// (`<SetupPlayerTurn>d__102::MoveNext` `0x3f6c6c`, after
/// `Hook::BeforeHandDraw` at IL_0177; Innate to the top at IL_0324-IL_0360),
/// so Antler draws its three insert indexes against the shuffled pile with
/// or without the spent Tea, and the Innate Writhe is carried past them.
/// Before #4077 the spent owner fixed the pile first, which put Writhe on
/// top before the inserts (run E03R0YYE035J floor 37: an Innate Aggression+
/// dealt beside two Dazed where native dealt one).
#[test]
fn a_spent_tea_of_discourtesy_beside_blessed_antler_inserts_into_the_shuffled_pile() {
    let antler = |spent_tea: bool| {
        let mut case = with_deck_front(&[deck_card("WRITHE")]);
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.BLESSED_ANTLER"}),
        );
        if spent_tea {
            relic(
                &mut case,
                serde_json::json!({
                    "floor_added_to_deck": 1, "id": "RELIC.TEA_OF_DISCOURTESY",
                    "props": {"ints": [{"name": "CombatsLeft", "value": 0}]}}),
            );
        }
        case
    };
    let pre_hook_draw = |case: &Value| {
        pre_hook(case)
            .expect("the pre-hook opening builds")
            .document
            .piles["draw"]
            .iter()
            .map(|card| (card.id.clone(), card.uid))
            .collect::<Vec<_>>()
    };
    let alone = pre_hook_draw(&antler(false));
    assert_ne!(alone[0].0, "WRITHE", "Antler alone defers the fixup");
    assert_eq!(
        pre_hook_draw(&antler(true)),
        alone,
        "a spent Tea leaves the pre-hook pile shuffled"
    );
    let opened = |spent_tea: bool| {
        open(&antler(spent_tea))
            .unwrap_or_else(|refusal| panic!("spent Tea {spent_tea}: {refusal}"))
            .document
    };
    let (without, with) = (opened(false), opened(true));
    assert_eq!(hand_ids_and_uids(&with)[0].0, "WRITHE");
    assert_eq!(with.piles, without.piles);
    assert_eq!(with.rng, without.rng);
    assert_eq!(
        with.player.get("tea_discourtesy_combats_left"),
        Some(&Value::from(0))
    );
}

/// `tea_of_discourtesy_combats_left`'s charged refusals (#3756): each relic
/// of `CHARGED_TEA_REFUSED_PEERS` and a Thieving Hopper room refuse by name
/// beside a charged Tea, and none of them beside a spent one. Called
/// directly, since several of the peers have earlier gates of their own.
#[test]
fn a_charged_tea_of_discourtesy_refuses_beside_each_unmodeled_peer() {
    use super::{CHARGED_TEA_REFUSED_PEERS, tea_of_discourtesy_combats_left};
    use std::collections::BTreeSet;
    const TEA: &str = "RELIC.TEA_OF_DISCOURTESY";
    let charged = entry_facts(&with_relic_counter(TEA, "CombatsLeft", 1));
    let spent = entry_facts(&with_relic_counter(TEA, "CombatsLeft", 0));
    let alone: BTreeSet<&str> = [TEA].into_iter().collect();
    assert_eq!(
        tea_of_discourtesy_combats_left(&charged, &alone),
        Ok(Some(1))
    );
    assert_eq!(tea_of_discourtesy_combats_left(&spent, &alone), Ok(Some(0)));
    assert_eq!(
        tea_of_discourtesy_combats_left(&charged, &BTreeSet::new()),
        Ok(None),
        "not owned"
    );
    for peer in CHARGED_TEA_REFUSED_PEERS {
        let pair: BTreeSet<&str> = [TEA, peer].into_iter().collect();
        match tea_of_discourtesy_combats_left(&charged, &pair) {
            Err(OpeningRefusal::RelicCombinationRefused { relics, .. }) => {
                let mut named = vec![TEA.to_string(), peer.to_string()];
                named.sort();
                assert_eq!(relics, named);
            }
            other => panic!("{peer} beside a charged Tea: {other:?}"),
        }
        assert_eq!(
            tea_of_discourtesy_combats_left(&spent, &pair),
            Ok(Some(0)),
            "{peer} beside a spent Tea"
        );
    }
    let hopper = |combats_left: i64| {
        let mut case = hopper_case(&[]);
        relic(
            &mut case,
            serde_json::json!({
                "floor_added_to_deck": 1, "id": TEA,
                "props": {"ints": [{"name": "CombatsLeft", "value": combats_left}]}}),
        );
        entry_facts(&case)
    };
    assert_eq!(
        tea_of_discourtesy_combats_left(&hopper(1), &alone),
        Ok(Some(1))
    );
    assert_eq!(
        tea_of_discourtesy_combats_left(&hopper(0), &alone),
        Ok(Some(0))
    );
    let with_ocarina = BTreeSet::from([TEA, "RELIC.OCARINA"]);
    assert_eq!(
        tea_of_discourtesy_combats_left(&charged, &with_ocarina),
        Ok(Some(1))
    );
}

/// `pre_deal_allocations`' Tea row (#3756): two Dazed into Draw for a charged
/// owner, and nothing for a spent one or a charge with no owner.
#[test]
fn only_a_charged_tea_of_discourtesy_announces_its_two_dazed() {
    use super::{PreDeal, pre_deal_allocations};
    let tea = ["RELIC.TEA_OF_DISCOURTESY".to_string()];
    assert_eq!(
        pre_deal_allocations(&tea, true),
        PreDeal {
            draw: 2,
            draw_id: "DAZED",
            ..PreDeal::default()
        }
    );
    assert_eq!(pre_deal_allocations(&tea, false), PreDeal::default());
    assert_eq!(pre_deal_allocations(&[], true), PreDeal::default());
}

/// `(id, uid)` of every card in `hand ++ draw`.
fn dominion_hand_and_draw(
    document: &crate::canonical::CanonicalStateV2,
) -> Vec<(String, Option<u64>)> {
    ["hand", "draw"]
        .into_iter()
        .flat_map(|pile| document.piles.get(pile).into_iter().flatten())
        .map(|card| (card.id.to_string(), card.uid))
        .collect()
}

/// #4285, `SoulFyshDominion/<AfterPlayersEnteredCombat>d__2::MoveNext`
/// (v0.113.1 RVA `0x3cf7c8` IL_0046-IL_0050): under the Soul Fysh Dominion
/// the opening holds one Beckon, on the first uid past the deck, and the
/// deck cards keep the control's uids.
#[test]
fn the_soul_fysh_dominion_opens_with_one_beckon_past_the_deck() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let deck = dominion_hand_and_draw(&control.document).len() as u64;
    let mut entry = entry_facts(&empty_belt_case());
    entry.dominion = Some(crate::dread::Dominion::SoulFysh);
    let opening = build_opening(&entry, &OpeningOptions::default())
        .unwrap_or_else(|refusal| panic!("the Soul Fysh Dominion opens: {refusal}"));
    let cards = dominion_hand_and_draw(&opening.document);
    assert_eq!(cards.len() as u64, deck + 1);
    assert_eq!(
        cards
            .iter()
            .filter(|(id, _)| id == "BECKON")
            .map(|(_, uid)| *uid)
            .collect::<Vec<_>>(),
        [Some(deck)]
    );
    let mut deck_uids: Vec<u64> = cards
        .iter()
        .filter(|(id, _)| id != "BECKON")
        .filter_map(|(_, uid)| *uid)
        .collect();
    deck_uids.sort_unstable();
    assert_eq!(deck_uids, (0..deck).collect::<Vec<_>>());
    assert_eq!(
        opening
            .document
            .player
            .get("next_card_uid")
            .and_then(Value::as_u64),
        Some(deck + 1)
    );
    assert_eq!(
        opening.document.player.get("dominion"),
        Some(&Value::from("SOUL_FYSH"))
    );
}

/// #4285: a charged Tea of Discourtesy's two Dazed are created one listener
/// ahead of the Dominion's Beckon (a relic's `BeforeCombatStart`, then the
/// Dominion's), so they take the two uids ahead of it.
#[test]
fn the_soul_fysh_beckon_follows_a_charged_teas_dazed() {
    let case = with_relic_counter("RELIC.TEA_OF_DISCOURTESY", "CombatsLeft", 1);
    let control = open(&case).expect("the charged Tea opens");
    let deck = dominion_hand_and_draw(&control.document).len() as u64 - 2;
    let mut entry = entry_facts(&case);
    entry.dominion = Some(crate::dread::Dominion::SoulFysh);
    let opening = build_opening(&entry, &OpeningOptions::default())
        .unwrap_or_else(|refusal| panic!("the Tea opens under the Dominion: {refusal}"));
    let uids_of = |name: &str| {
        let mut uids: Vec<u64> = dominion_hand_and_draw(&opening.document)
            .into_iter()
            .filter(|(id, _)| id == name)
            .filter_map(|(_, uid)| uid)
            .collect();
        uids.sort_unstable();
        uids
    };
    assert_eq!(uids_of("DAZED"), [deck, deck + 1]);
    assert_eq!(uids_of("BECKON"), [deck + 2]);
}

/// [`super::with_soul_fysh_beckon`]: the Beckon leads a walk of
/// `BeforeHandDraw` writers and follows a charged Tea's Dazed.
#[test]
fn the_soul_fysh_beckon_takes_its_place_in_the_pre_deal_walk() {
    use super::{PreDealSegment, PreDealWalk, pre_deal_walk, with_soul_fysh_beckon};
    let beckon = PreDealSegment::Draw {
        count: 1,
        id: "BECKON",
    };
    let antler = ["RELIC.BLESSED_ANTLER".to_string()];
    let walk = with_soul_fysh_beckon(pre_deal_walk(&antler, false, false), false);
    assert_eq!(
        walk.segments,
        [
            beckon,
            PreDealSegment::Draw {
                count: 3,
                id: "DAZED"
            }
        ]
    );
    let tea = ["RELIC.TEA_OF_DISCOURTESY".to_string()];
    let walk = with_soul_fysh_beckon(pre_deal_walk(&tea, false, true), true);
    assert_eq!(
        walk.segments,
        [
            PreDealSegment::Draw {
                count: 2,
                id: "DAZED"
            },
            beckon
        ]
    );
    assert_eq!(
        with_soul_fysh_beckon(PreDealWalk::default(), false).segments,
        [beckon]
    );
}

/// [`super::soul_fysh_dominion_peers_are_modeled`]: each refused peer and a
/// Thieving Hopper room refuse by their own name, and only under the Soul
/// Fysh Dominion.
#[test]
fn the_soul_fysh_dominion_refuses_each_unmodeled_peer_by_name() {
    use super::{SOUL_FYSH_DOMINION_REFUSED_PEERS, soul_fysh_dominion_peers_are_modeled};
    use crate::engine::EngineRefusal;
    let plain = entry_facts(&empty_belt_case());
    let mut dominion = plain.clone();
    dominion.dominion = Some(crate::dread::Dominion::SoulFysh);
    let mut other = plain.clone();
    other.dominion = Some(crate::dread::Dominion::KnowledgeDemon);
    assert_eq!(
        soul_fysh_dominion_peers_are_modeled(&dominion, &std::collections::BTreeSet::new()),
        Ok(())
    );
    for (peer, what) in SOUL_FYSH_DOMINION_REFUSED_PEERS {
        let owned: std::collections::BTreeSet<&str> = [peer].into_iter().collect();
        assert_eq!(
            soul_fysh_dominion_peers_are_modeled(&dominion, &owned),
            Err(OpeningRefusal::Engine(EngineRefusal::DreadNotModeled(what))),
            "{peer}"
        );
        for entry in [&plain, &other] {
            assert_eq!(soul_fysh_dominion_peers_are_modeled(entry, &owned), Ok(()));
        }
    }
    // The admitted co-ownerships.
    let admitted: std::collections::BTreeSet<&str> = [
        "RELIC.BLESSED_ANTLER",
        "RELIC.SNECKO_EYE",
        "RELIC.TEA_OF_DISCOURTESY",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        soul_fysh_dominion_peers_are_modeled(&dominion, &admitted),
        Ok(())
    );
    let mut hopper = dominion.clone();
    hopper.encounter_id = "ENCOUNTER.THIEVING_HOPPER_WEAK".to_string();
    assert_eq!(
        soul_fysh_dominion_peers_are_modeled(&hopper, &std::collections::BTreeSet::new()),
        Err(OpeningRefusal::Engine(EngineRefusal::DreadNotModeled(
            "SOUL_FYSH Beckon in a Thieving Hopper room (the build-time pile fixup)"
        )))
    );
}

/// #4285: the Knowledge Demon Dominion's choice parks ahead of the turn-one
/// pile fixup (`<SetupPlayerTurn>d__104::MoveNext` v0.113.1 RVA `0x452684`,
/// `Hook.BeforeHandDraw` at IL_0177 and the fixup at IL_0285-IL_0360; site
/// fights YPFKBTE77W8H nodes 18, 20 and 23). The parked Draw pile is the
/// shuffled one, with the Innate cards where the shuffle left them, and
/// answering the choice lifts them and deals the control's hand.
#[test]
fn the_knowledge_demon_choice_parks_ahead_of_the_turn_one_fixup() {
    let case = with_deck_front(&[deck_card("WRITHE"), deck_card("BACKSTAB")]);
    let control = open(&case).expect("the two-Innate control opens");
    let shuffled: Vec<Option<u64>> = pre_hook(&case)
        .expect("the control's pre-hook builds")
        .document
        .piles["draw"]
        .iter()
        .map(|card| card.uid)
        .collect();
    let mut entry = entry_facts(&case);
    entry.dominion = Some(crate::dread::Dominion::KnowledgeDemon);
    let opening = build_opening(&entry, &OpeningOptions::default())
        .unwrap_or_else(|refusal| panic!("the Dominion opens over Innate cards: {refusal}"));
    assert_eq!(hand_size(&opening.document), 0);
    let parked = &opening.document.piles["draw"];
    // The fixup has not run: the two Innate cards (uids 0 and 1 in the
    // fixed numbering) do not head the pile.
    assert_ne!(
        parked
            .iter()
            .take(2)
            .map(|card| card.uid)
            .collect::<Vec<_>>(),
        [Some(0), Some(1)]
    );
    // The same cards as the fixed pile, in another order.
    let mut parked_uids: Vec<Option<u64>> = parked.iter().map(|card| card.uid).collect();
    let mut fixed = shuffled.clone();
    parked_uids.sort_unstable();
    fixed.sort_unstable();
    assert_eq!(parked_uids, fixed);

    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
        .expect("the parked document builds a catalog");
    let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
        .expect("the parked document hydrates");
    let sloth = crate::engine::apply_action(
        &state,
        &catalog,
        &crate::engine::Action::Select {
            answer: crate::engine::SelectionAnswer::OptionIndex(0),
        },
    )
    .unwrap_or_else(|refusal| panic!("Sloth resolves: {refusal}"))
    .state;
    let dealt = crate::boundary::HotBoundary::try_to_canonical(&sloth, &catalog)
        .expect("the dealt state is canonical");
    assert_eq!(
        hand_ids_and_uids(&dealt),
        hand_ids_and_uids(&control.document)
    );
}

/// [`super::knowledge_demon_dominion_peers_are_modeled`]: a charged Tea of
/// Discourtesy refuses by name under the Knowledge Demon Dominion only, and
/// a spent one does not.
#[test]
fn the_knowledge_demon_dominion_refuses_a_charged_tea_by_name() {
    use super::knowledge_demon_dominion_peers_are_modeled;
    const TEA: &str = "RELIC.TEA_OF_DISCOURTESY";
    let owned: std::collections::BTreeSet<&str> = [TEA].into_iter().collect();
    let under = |case: &Value, dominion| {
        let mut entry = entry_facts(case);
        entry.dominion = dominion;
        knowledge_demon_dominion_peers_are_modeled(&entry, &owned)
    };
    let demon = Some(crate::dread::Dominion::KnowledgeDemon);
    let charged = with_relic_counter(TEA, "CombatsLeft", 1);
    assert_eq!(
        under(&charged, demon),
        Err(OpeningRefusal::Engine(
            crate::engine::EngineRefusal::DreadNotModeled(
                "KNOWLEDGE_DEMON choice beside a charged Tea of Discourtesy (the shuffled uid stamping)"
            )
        ))
    );
    assert_eq!(under(&charged, None), Ok(()));
    assert_eq!(
        under(&charged, Some(crate::dread::Dominion::SoulFysh)),
        Ok(())
    );
    assert_eq!(
        under(&with_relic_counter(TEA, "CombatsLeft", 0), demon),
        Ok(())
    );
}

/// #4285, `KnowledgeDemonDominion/<BeforeHandDraw>d__2::MoveNext` (v0.113.1
/// RVA `0x3cf3ac`): under the Knowledge Demon Dominion the opening parks at
/// the Sloth-or-Amnesia screen before the deal, with no uid allocated.
/// Choosing Sloth applies Sloth 3 and deals the hand; choosing Amnesia
/// applies Amnesia 1, deals two cards fewer and takes one energy
/// (`AmnesiaPower::ModifyHandDraw` RVA `0xa822f`, `<AfterPlayerTurnStart>
/// d__6::MoveNext` RVA `0x3750c8`).
#[test]
fn the_knowledge_demon_dominion_opens_at_its_choice_and_each_answer_deals_the_hand() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let dealt = hand_size(&control.document);
    let mut entry = entry_facts(&empty_belt_case());
    entry.dominion = Some(crate::dread::Dominion::KnowledgeDemon);
    let opening = build_opening(&entry, &OpeningOptions::default())
        .unwrap_or_else(|refusal| panic!("the Knowledge Demon Dominion opens: {refusal}"));
    assert_eq!(
        opening.document.player.get("pending"),
        Some(&serde_json::json!([
            "generation_relic_select",
            "KNOWLEDGE_DEMON_DOMINION",
            [["SLOTH", 0], ["AMNESIA", 0]]
        ]))
    );
    assert_eq!(hand_size(&opening.document), 0);
    assert_eq!(
        opening.document.player.get("next_card_uid"),
        control.document.player.get("next_card_uid"),
        "the created cards take no uid"
    );
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
        .expect("the opened document builds a catalog");
    let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
        .expect("the opened document hydrates");
    let select = |index| crate::engine::Action::Select {
        answer: crate::engine::SelectionAnswer::OptionIndex(index),
    };
    assert_eq!(
        crate::engine::legal_actions(&state, &catalog),
        [select(0), select(1)]
    );
    let sloth = crate::engine::apply_action(&state, &catalog, &select(0))
        .unwrap_or_else(|refusal| panic!("Sloth resolves: {refusal}"))
        .state;
    assert!(sloth.pending.is_none());
    assert_eq!(sloth.powers.value(crate::ids::PowerId::Sloth), 3);
    assert_eq!(
        sloth.piles.get(crate::hot::PileId::Hand).as_slice().len(),
        dealt
    );
    assert_eq!(sloth.powers.value(crate::ids::PowerId::Amnesia), 0);
    let amnesia = crate::engine::apply_action(&state, &catalog, &select(1))
        .unwrap_or_else(|refusal| panic!("Amnesia resolves: {refusal}"))
        .state;
    assert!(amnesia.pending.is_none());
    assert_eq!(amnesia.powers.value(crate::ids::PowerId::Amnesia), 1);
    assert_eq!(amnesia.powers.value(crate::ids::PowerId::Sloth), 0);
    assert_eq!(
        amnesia.piles.get(crate::hot::PileId::Hand).as_slice().len(),
        dealt - 2
    );
    assert_eq!(amnesia.energy, sloth.energy - 1);
}

/// `Planisphere/<AfterRoomEntered>d__5::MoveNext` (`0x32e318`) heals only on
/// an `unknown` map point: every other point opens exactly as the control.
/// On an `unknown` point whose fight is the act's next scheduled normal
/// encounter (the point's first room) it heals 5, clamped; any other
/// `unknown` fight, or a point the save does not name, refuses by name.
#[test]
fn planisphere_is_inert_off_the_unknown_point_and_heals_its_first_room() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let mut entry = entry_facts(&with_relic("RELIC.PLANISPHERE"));
    let max_hp = entry.max_hp_entering;
    entry.hp_entering = max_hp - 20;
    let hp = |opening: &Opening| opening.document.player.get("hp").and_then(Value::as_i64);
    for point in ["monster", "elite", "boss", "shop", "rest_site"] {
        entry.map_point_type = Some(point.to_string());
        let opening = open_facts(&entry).unwrap_or_else(|refusal| panic!("{point}: {refusal}"));
        assert_eq!(hp(&opening), Some(max_hp - 20), "{point}");
        assert_eq!(opening.document.piles, control.document.piles);
    }
    entry.map_point_type = Some("unknown".to_string());
    entry.next_normal_encounter = Some(entry.encounter_id.clone());
    let healed = open_facts(&entry).expect("a first-room ? fight opens");
    assert_eq!(hp(&healed), Some(max_hp - 15));
    assert_eq!(healed.document.piles, control.document.piles);
    entry.hp_entering = max_hp - 2;
    assert_eq!(
        hp(&open_facts(&entry).expect("opens")),
        Some(max_hp),
        "clamped"
    );
    let refused = Some(OpeningRefusal::RoomEntryHealUnmodeled {
        relic: "RELIC.PLANISPHERE",
    });
    for (point, next) in [
        (Some("unknown"), Some("ENCOUNTER.NIBBITS_WEAK")),
        (Some("unknown"), None),
        (None, None),
    ] {
        entry.map_point_type = point.map(str::to_string);
        entry.next_normal_encounter = next.map(str::to_string);
        assert_eq!(open_facts(&entry).err(), refused, "{point:?} {next:?}");
    }
    // No named point: a boss room is the boss point, so inert; any other
    // room kind could be a `?` point's, so it refuses.
    entry.map_point_type = None;
    entry.next_normal_encounter = None;
    entry.node_type = Some("boss".to_string());
    entry.hp_entering = max_hp - 20;
    assert_eq!(
        hp(&open_facts(&entry).expect("a pointless boss room opens")),
        Some(max_hp - 20)
    );
    entry.node_type = Some("elite".to_string());
    assert_eq!(open_facts(&entry).err(), refused, "a pointless elite room");
    // Unowned, a first-room `?` fight does not heal.
    let mut unowned = entry_facts(&empty_belt_case());
    unowned.hp_entering = max_hp - 20;
    unowned.map_point_type = Some("unknown".to_string());
    unowned.next_normal_encounter = Some(unowned.encounter_id.clone());
    assert_eq!(hp(&open_facts(&unowned).expect("opens")), Some(max_hp - 20));
}

/// `Pantograph/<BeforeCombatStart>d__5::MoveNext` (`0x32d694`) heals 25 in a
/// boss room, clamped to max HP, and nowhere else.
#[test]
fn pantograph_heals_twenty_five_in_a_boss_room_only() {
    let mut entry = entry_facts(&with_relic("RELIC.PANTOGRAPH"));
    let max_hp = entry.max_hp_entering;
    entry.hp_entering = max_hp - 40;
    let hp = |entry: &crate::entry::document::EntryDocument| {
        open_facts(entry)
            .expect("the opening builds")
            .document
            .player
            .get("hp")
            .and_then(Value::as_i64)
    };
    assert_eq!(
        hp(&entry),
        Some(max_hp - 40),
        "a monster room does not heal"
    );
    entry.node_type = Some("boss".to_string());
    assert_eq!(hp(&entry), Some(max_hp - 15));
    entry.hp_entering = max_hp - 10;
    assert_eq!(hp(&entry), Some(max_hp), "clamped to max HP");
    let mut unowned = entry_facts(&empty_belt_case());
    unowned.node_type = Some("boss".to_string());
    unowned.hp_entering = max_hp - 40;
    assert_eq!(hp(&unowned), Some(max_hp - 40), "unowned");
}

/// The opening document's player Strength (0 when the field is absent).
fn opening_strength(opening: &Opening) -> i64 {
    opening
        .document
        .player
        .get("strength")
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn opening_hp(opening: &Opening) -> i64 {
    opening
        .document
        .player
        .get("hp")
        .and_then(Value::as_i64)
        .expect("the opening writes HP")
}

/// #3044: `RedSkull/<AfterRoomEntered>d__11::MoveNext` (`0x32f6bc`) runs
/// `ModifyStrengthIfNecessary` on entering the combat room, so an owner at or
/// below half HP opens with a real `+3` Strength, and one above opens with
/// none.
#[test]
fn red_skull_opens_with_three_strength_at_or_below_half_hp() {
    let mut entry = entry_facts(&with_relic("RELIC.RED_SKULL"));
    let max_hp = entry.max_hp_entering;
    entry.hp_entering = max_hp / 2;
    let held = open_facts(&entry).expect("a half-HP Red Skull opens");
    assert_eq!(opening_strength(&held), 3);
    entry.hp_entering = max_hp / 2 + 1;
    let above = open_facts(&entry).expect("an above-half Red Skull opens");
    assert_eq!(opening_strength(&above), 0);
    let mut unowned = entry_facts(&empty_belt_case());
    unowned.hp_entering = max_hp / 2;
    assert_eq!(opening_strength(&open_facts(&unowned).expect("opens")), 0);
}

fn dowsing_row(rooms_entered: i64) -> Value {
    serde_json::json!({
        "floor_added_to_deck": 1, "id": "CARD.DOWSING",
        "props": {"ints": [{"name": "RoomsEntered", "value": rooms_entered}]}})
}

/// The fixture entry with `rows` at the deck's front, on a `?` point that
/// resolved straight into its scheduled monster room.
fn on_unknown_point(rows: &[Value]) -> crate::entry::document::EntryDocument {
    let mut entry = entry_facts(&with_deck_front(rows));
    entry.map_point_type = Some("unknown".to_string());
    entry.next_normal_encounter = Some(entry.encounter_id.clone());
    entry
}

fn deck_ids(entry: &crate::entry::document::EntryDocument) -> Vec<String> {
    entry
        .deck_entering
        .iter()
        .map(|card| card.id.clone())
        .collect()
}

/// `dowsing_before_room_entered` (#3791,
/// `Dowsing/<BeforeRoomEntered>d__15::MoveNext` v0.113.0 `0x3e3ec0`): a
/// Dowsing whose saved count is 3 (#4209; 4 on v0.111.0) leaves the deck on a proven `?` first room and a fresh
/// Abundance joins at the END, with nothing else of the entry touched. Every
/// other count, point and props shape takes its own arm.
#[test]
fn a_dowsing_one_room_short_becomes_an_abundance_at_the_decks_end() {
    use super::{DECK_ADD_LISTENER_RELICS, dowsing_before_room_entered};
    let due = on_unknown_point(&[dowsing_row(3)]);
    assert_eq!(due.deck_entering[0].id, "CARD.DOWSING");
    let transformed = dowsing_before_room_entered(&due)
        .expect("the proven first room transforms")
        .expect("the deck changes");
    let mut expected = deck_ids(&due);
    expected.remove(0);
    expected.push("CARD.ABUNDANCE".to_string());
    assert_eq!(deck_ids(&transformed), expected);
    assert_eq!(
        transformed.deck_entering.last(),
        Some(&crate::entry::deck::DeckEntry {
            id: "CARD.ABUNDANCE".to_string(),
            upgrade_level: 0,
            props: None,
            enchantment: None,
            enchant_amount: None,
        })
    );
    let mut rest = transformed.clone();
    rest.deck_entering = due.deck_entering.clone();
    assert_eq!(rest, due, "only the deck changed");

    // Below the threshold the deck is the saved one, at any point.
    for rooms in 0..3 {
        assert_eq!(
            dowsing_before_room_entered(&on_unknown_point(&[dowsing_row(rooms)])),
            Ok(None),
            "RoomsEntered {rooms}"
        );
    }
    // A count the game never saves, and props of another shape.
    let not_exact = |row: Value| {
        matches!(
            dowsing_before_room_entered(&on_unknown_point(&[row])),
            Err(OpeningRefusal::CardEntryPropsNotExact {
                card: "DOWSING",
                ..
            })
        )
    };
    assert!(not_exact(dowsing_row(-1)));
    assert!(not_exact(dowsing_row(4)));
    assert!(not_exact(serde_json::json!({
        "floor_added_to_deck": 1, "id": "CARD.DOWSING",
        "props": {"ints": [{"name": "Rooms", "value": 4}]}})));
    assert!(not_exact(serde_json::json!({
        "floor_added_to_deck": 1, "id": "CARD.DOWSING",
        "props": {"ints": [{"name": "RoomsEntered", "value": 4},
                           {"name": "RoomsEntered", "value": 4}]}})));
    assert!(not_exact(serde_json::json!({
        "floor_added_to_deck": 1, "id": "CARD.DOWSING", "props": {"ints": []}})));
    // A row with no counter at all is left alone (a facts root).
    assert_eq!(
        dowsing_before_room_entered(&on_unknown_point(&[deck_card("DOWSING")])),
        Ok(None)
    );

    // Any other point type leaves the deck alone.
    for point in [
        "unassigned",
        "shop",
        "treasure",
        "rest_site",
        "monster",
        "elite",
        "boss",
        "ancient",
    ] {
        let mut entry = due.clone();
        entry.map_point_type = Some(point.to_string());
        assert_eq!(dowsing_before_room_entered(&entry), Ok(None), "{point}");
    }
    // A boss room with no named point is entered from the boss point.
    let mut boss = due.clone();
    boss.map_point_type = None;
    boss.node_type = Some("boss".to_string());
    assert_eq!(dowsing_before_room_entered(&boss), Ok(None));
    // A `?` fight that is not the scheduled one, and an unnamed point.
    let refuses = |entry: &crate::entry::document::EntryDocument| {
        matches!(
            dowsing_before_room_entered(entry),
            Err(OpeningRefusal::CardRoomEntryTransformUnmodeled {
                card: "DOWSING",
                ..
            })
        )
    };
    let mut other_fight = due.clone();
    other_fight.next_normal_encounter = Some("ENCOUNTER.CHOMPERS_NORMAL".to_string());
    assert!(refuses(&other_fight));
    other_fight.next_normal_encounter = None;
    assert!(refuses(&other_fight));
    let mut unnamed = due.clone();
    unnamed.map_point_type = None;
    unnamed.node_type = Some("monster".to_string());
    assert!(refuses(&unnamed));

    // Beside a relic that answers a card joining the deck: refused when the
    // card would join, untouched when it would not.
    for listener in DECK_ADD_LISTENER_RELICS {
        let mut entry = due.clone();
        entry.relic_entry.relics_entering.push(listener.to_string());
        assert!(refuses(&entry), "{listener}");
        let mut early = on_unknown_point(&[dowsing_row(2)]);
        early.relic_entry.relics_entering.push(listener.to_string());
        assert_eq!(dowsing_before_room_entered(&early), Ok(None), "{listener}");
    }

    // Book of Five Rings counts the Abundance as a card added
    // (`BookOfFiveRings/<AfterCardChangedPiles>d__19` `0x320238`): only the
    // fifth heals, and that one refuses. Its saved count must be exact.
    let book = |cards_added: Option<i64>, rows: &[Value]| {
        let mut entry = on_unknown_point(rows);
        let relic = "RELIC.BOOK_OF_FIVE_RINGS".to_string();
        entry.relic_entry.relics_entering.push(relic.clone());
        if let Some(cards_added) = cards_added {
            entry
                .relic_entry
                .relic_counters
                .insert(relic, Value::from(cards_added));
        }
        entry
    };
    for cards_added in [0, 2, 3, 5, 8] {
        assert!(
            matches!(
                dowsing_before_room_entered(&book(Some(cards_added), &[dowsing_row(3)])),
                Ok(Some(_))
            ),
            "CardsAdded {cards_added}"
        );
    }
    for cards_added in [4, 9] {
        assert!(
            refuses(&book(Some(cards_added), &[dowsing_row(3)])),
            "CardsAdded {cards_added}"
        );
    }
    // Two cards join: the fifth is reached from three as well as from four.
    let two = [dowsing_row(3), dowsing_row(3)];
    assert!(refuses(&book(Some(3), &two)));
    assert!(refuses(&book(Some(4), &two)));
    assert!(matches!(
        dowsing_before_room_entered(&book(Some(5), &two)),
        Ok(Some(_))
    ));
    for cards_added in [None, Some(-1)] {
        assert!(matches!(
            dowsing_before_room_entered(&book(cards_added, &[dowsing_row(3)])),
            Err(OpeningRefusal::RelicCounterNotExact {
                relic: "RELIC.BOOK_OF_FIVE_RINGS",
                ..
            })
        ));
    }
    // With no card joining, the relic's counter is not read.
    assert_eq!(
        dowsing_before_room_entered(&book(None, &[dowsing_row(2)])),
        Ok(None)
    );

    // Two due rows both leave; an enchanted one leaves nothing behind; a row
    // below the threshold stays where it was.
    let mut enchanted = dowsing_row(3);
    enchanted["enchantment"] = serde_json::json!({"id": "ENCHANTMENT.SHARP", "amount": 2});
    let pair = on_unknown_point(&[dowsing_row(3), dowsing_row(2), enchanted]);
    let transformed = dowsing_before_room_entered(&pair)
        .expect("two due rows transform")
        .expect("the deck changes");
    let mut expected = deck_ids(&pair);
    expected.remove(2);
    expected.remove(0);
    expected.extend(["CARD.ABUNDANCE".to_string(), "CARD.ABUNDANCE".to_string()]);
    assert_eq!(deck_ids(&transformed), expected);
    assert_eq!(transformed.deck_entering[0].id, "CARD.DOWSING");
    assert!(
        transformed
            .deck_entering
            .iter()
            .all(|card| card.id != "CARD.ABUNDANCE" || card.enchantment.is_none())
    );
}

/// The same transform through [`build_opening`] (#3791): the opening of a
/// save holding a due Dowsing is the opening of the deck with that row gone
/// and an Abundance last, document for document, and a Dowsing one room
/// earlier still opens holding the Dowsing.
#[test]
fn a_transforming_dowsing_opens_as_the_deck_with_the_abundance_last() {
    let open_entry = |entry: &crate::entry::document::EntryDocument| {
        build_opening(entry, &OpeningOptions::default())
    };
    let count = |document: &crate::canonical::CanonicalStateV2, id: &str| {
        document
            .piles
            .values()
            .flatten()
            .filter(|card| card.id == id)
            .count()
    };
    let mut due = on_unknown_point(&[dowsing_row(3)]);
    let orb = crate::rng::optional_combat_stream_at_zero(&due.seed, "combat_orbs");
    due.streams.insert(
        "combat_orbs".to_string(),
        crate::entry::save::SerializedRng {
            counter: orb.counter,
            s0: orb.words[0],
            s1: orb.words[1],
            s2: orb.words[2],
            s3: orb.words[3],
        },
    );
    let opened = open_entry(&due)
        .expect("the transforming room opens")
        .document;
    assert_eq!(
        (count(&opened, "DOWSING"), count(&opened, "ABUNDANCE")),
        (0, 1)
    );

    let mut twin = due.clone();
    let moved = twin.deck_entering.remove(0);
    assert_eq!(moved.id, "CARD.DOWSING");
    twin.deck_entering.push(crate::entry::deck::DeckEntry {
        id: "CARD.ABUNDANCE".to_string(),
        upgrade_level: 0,
        props: None,
        enchantment: None,
        enchant_amount: None,
    });
    assert_eq!(
        opened,
        open_entry(&twin).expect("the twin deck opens").document
    );

    let early = open_entry(&on_unknown_point(&[dowsing_row(2)]))
        .expect("a Dowsing two rooms short opens")
        .document;
    assert_eq!(
        (count(&early, "DOWSING"), count(&early, "ABUNDANCE")),
        (1, 0)
    );
    // The refusal reaches the caller of `build`.
    let mut unnamed = due.clone();
    unnamed.map_point_type = None;
    assert!(matches!(
        open_entry(&unnamed),
        Err(OpeningRefusal::CardRoomEntryTransformUnmodeled {
            card: "DOWSING",
            ..
        })
    ));
}

/// Planisphere's room-entry heal and Red Skull share the acquisition-ordered
/// `AfterRoomEntered` walk, and the heal cannot re-run Red Skull (combat is
/// not yet in progress). A crossing heal is exact with Planisphere first, or
/// with Red Skull first when a turn-one Blood Vial heal re-runs it; it refuses
/// otherwise. A heal that does not cross is order-free.
#[test]
fn planisphere_and_red_skull_open_in_their_vouched_order() {
    let mut case = with_relics("RELIC.RED_SKULL", "RELIC.PLANISPHERE");
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.BLOOD_VIAL"}),
    );
    let mut entry = entry_facts(&case);
    entry.map_point_type = Some("unknown".to_string());
    entry.next_normal_encounter = Some(entry.encounter_id.clone());
    let max_hp = entry.max_hp_entering;
    // At half HP the Planisphere heal of 5 crosses the threshold.
    entry.hp_entering = max_hp / 2;
    entry.relic_entry.dispatch_ordered = true;
    let order = |first: &str, second: &str, vial: bool| {
        let mut relics = vec![first.to_string(), second.to_string()];
        if vial {
            relics.push("RELIC.BLOOD_VIAL".to_string());
        }
        relics
    };
    let refused = || {
        Some(OpeningRefusal::RelicCombinationRefused {
            relics: vec![
                "RELIC.PLANISPHERE".to_string(),
                "RELIC.RED_SKULL".to_string(),
            ],
            reason: "Planisphere's heal crosses Red Skull's threshold in an order no turn-one heal resolves",
        })
    };

    // Planisphere first: Red Skull reads the healed HP and does nothing.
    entry.relic_entry.relics_entering = order("RELIC.PLANISPHERE", "RELIC.RED_SKULL", true);
    let healed_first = open_facts(&entry).expect("Planisphere-first opens");
    assert_eq!(opening_strength(&healed_first), 0);
    assert_eq!(opening_hp(&healed_first), max_hp / 2 + 5 + 2);

    // Red Skull first: +3 at half HP, stale above it until the Blood Vial
    // heal re-runs Red Skull and removes it (the MFKRHBXBVZ7V node 21 shape).
    entry.relic_entry.relics_entering = order("RELIC.RED_SKULL", "RELIC.PLANISPHERE", true);
    let skull_first = open_facts(&entry).expect("Red Skull-first with Blood Vial opens");
    assert_eq!(opening_strength(&skull_first), 0);
    assert_eq!(opening_hp(&skull_first), max_hp / 2 + 5 + 2);

    // ... and nothing re-runs it without a turn-one heal.
    let mut no_vial = entry_facts(&with_relics("RELIC.RED_SKULL", "RELIC.PLANISPHERE"));
    no_vial.map_point_type = entry.map_point_type.clone();
    no_vial.next_normal_encounter = entry.next_normal_encounter.clone();
    no_vial.hp_entering = entry.hp_entering;
    no_vial.relic_entry.dispatch_ordered = true;
    no_vial.relic_entry.relics_entering = order("RELIC.RED_SKULL", "RELIC.PLANISPHERE", false);
    assert_eq!(open_facts(&no_vial).err(), refused());

    // An unvouched inventory names no order.
    entry.relic_entry.dispatch_ordered = false;
    assert_eq!(open_facts(&entry).err(), refused());

    // A heal that stays at or below half leaves either order the same.
    entry.hp_entering = max_hp / 2 - 10;
    let low = open_facts(&entry).expect("a non-crossing heal opens unvouched");
    assert_eq!(opening_strength(&low), 3);
}

/// Pantograph's `BeforeCombatStart` heal runs after `IsInProgress` is set
/// (`<StartCombatInternal>d__98` `0x3f71b0` IL_020f before IL_023b), so it
/// re-runs Red Skull: a heal past half HP removes the room-entry Strength.
#[test]
fn pantographs_boss_heal_removes_red_skulls_strength_past_half() {
    let mut entry = entry_facts(&with_relics("RELIC.RED_SKULL", "RELIC.PANTOGRAPH"));
    entry.node_type = Some("boss".to_string());
    let max_hp = entry.max_hp_entering;
    entry.hp_entering = max_hp / 2 - 10;
    let lifted = open_facts(&entry).expect("opens");
    assert_eq!(opening_hp(&lifted), max_hp / 2 + 15);
    assert_eq!(opening_strength(&lifted), 0);
    entry.hp_entering = max_hp / 2 - 30;
    let held = open_facts(&entry).expect("opens");
    assert_eq!(opening_hp(&held), max_hp / 2 - 5);
    assert_eq!(opening_strength(&held), 3);
}

/// Red Skull's room-entry `+3` is a room-entry Strength source like Vajra's:
/// Ruined Helmet doubles it, and a peer of a different amount refuses on the
/// unrecorded order.
#[test]
fn red_skull_is_a_ruined_helmet_room_entry_strength_source() {
    let mut entry = entry_facts(&with_relics("RELIC.RED_SKULL", "RELIC.RUINED_HELMET"));
    let max_hp = entry.max_hp_entering;
    entry.hp_entering = max_hp / 2;
    assert_eq!(opening_strength(&open_facts(&entry).expect("opens")), 6);
    entry.hp_entering = max_hp / 2 + 1;
    assert_eq!(opening_strength(&open_facts(&entry).expect("opens")), 0);

    let mut case = with_relics("RELIC.RED_SKULL", "RELIC.RUINED_HELMET");
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.VAJRA"}),
    );
    let mut vajra = entry_facts(&case);
    vajra.hp_entering = max_hp / 2;
    assert!(matches!(
        open_facts(&vajra),
        Err(OpeningRefusal::RuinedHelmetStrengthOrder { .. })
    ));
    vajra.hp_entering = max_hp / 2 + 1;
    assert_eq!(opening_strength(&open_facts(&vajra).expect("opens")), 2);
}

/// #3336: every character pool is gated by exactly that character's own
/// `2/5/7` epochs, read from the generated `CHARACTER_CARD_POOL_ROWS_V1101`
/// (the per-row `unlock_epoch` of each `<Character>CardPool::FilterThroughEpochs`).
/// For Ironclad that is the save-level `fully_unlocked_card_pool` answer's
/// three epochs, which is what lets
/// `opening::owner_card_pool_epochs_revealed` answer Ironclad with that field.
#[test]
fn owner_card_pool_gating_epochs_are_each_owners_own_three() {
    for (pool, rows) in crate::content_tables::CHARACTER_CARD_POOL_ROWS_V1101.iter() {
        let mut gates: Vec<&str> = rows.iter().filter_map(|(_, gate)| *gate).collect();
        gates.sort_unstable();
        gates.dedup();
        let expected: Vec<String> = [2, 5, 7]
            .into_iter()
            .map(|n| format!("{pool}{n}_EPOCH"))
            .collect();
        assert_eq!(gates, expected, "{pool}");
    }
}

/// #3336: `owner_card_pool_epochs_revealed` answers each owner from that
/// owner's own epochs and nobody else's.
#[test]
fn owner_card_pool_epochs_revealed_reads_only_the_owners_own_epochs() {
    use crate::entry::opening::owner_card_pool_epochs_revealed;
    for character in [
        "CHARACTER.IRONCLAD",
        "CHARACTER.SILENT",
        "CHARACTER.REGENT",
        "CHARACTER.NECROBINDER",
        "CHARACTER.DEFECT",
    ] {
        let name = character.trim_start_matches("CHARACTER.");
        let own = format!("{name}7_EPOCH");
        let other = if name == "IRONCLAD" {
            "SILENT7_EPOCH"
        } else {
            "IRONCLAD7_EPOCH"
        };
        let facts = |hidden: &[&str]| {
            entry_facts(&with_hidden_epochs(owner_deck_with(character, &[]), hidden))
        };
        assert!(owner_card_pool_epochs_revealed(
            &facts(&[]),
            Some(character)
        ));
        assert!(
            owner_card_pool_epochs_revealed(&facts(&[other, "COLORLESS5_EPOCH"]), Some(character)),
            "{character}: another pool's epoch cannot move this pool"
        );
        assert!(
            !owner_card_pool_epochs_revealed(&facts(&[own.as_str()]), Some(character)),
            "{character}: its own gating epoch hidden"
        );
        let mut unrecorded = owner_deck_with(character, &[]);
        unrecorded["save"]["players"][0]["unlock_state"]["unlocked_epochs"] = serde_json::json!([]);
        assert!(!owner_card_pool_epochs_revealed(
            &entry_facts(&unrecorded),
            Some(character)
        ));
    }
    assert!(!owner_card_pool_epochs_revealed(
        &entry_facts(&with_hidden_epochs(case(), &[])),
        None
    ));
}

/// #3336: the owner-pool and Colorless generators gate on a RECORDED profile,
/// not on the Ironclad 2/5/7 epochs the oracle tested for every owner.
///
/// Each of Discovery (`0x399254` IL_003e-IL_0063), Jackpot (`0x3a80d4`
/// IL_00e6-IL_010b), Calamity (`CalamityPower` `0x3368bc` IL_005a-IL_0089) and
/// Stoke (`0x3bef44` IL_0194-IL_01b9) reads `Owner.Character.CardPool` under
/// `Owner.UnlockState`; Jack of All Trades (`0x3a7ecc` IL_0026-IL_0046) reads
/// `CardPool<ColorlessCardPool>` under it. So for every non-Ironclad owner:
///
/// * a profile hiding `IRONCLAD7_EPOCH` and `COLORLESS5_EPOCH` now OPENS (it
///   refused `generation_pool_partial_unlock` before) and is ADMITTED, the
///   owner pool at its fully-unlocked projection (no own epoch hidden) and
///   the Colorless pool without its COLORLESS5 rows;
/// * Stoke, which the oracle's `ironclad_only` refused for any other owner
///   (`generation_pool_unmodeled`), opens and admits for each;
/// * an unrecorded profile still refuses each by name.
#[test]
fn owner_pool_generators_gate_on_a_recorded_profile_not_the_ironclad_epochs() {
    use crate::catalog::RewardPool;
    for (character, owner) in [
        ("CHARACTER.SILENT", RewardPool::Silent),
        ("CHARACTER.DEFECT", RewardPool::Defect),
        ("CHARACTER.NECROBINDER", RewardPool::Necrobinder),
        ("CHARACTER.REGENT", RewardPool::Regent),
    ] {
        for card in [
            "JACKPOT",
            "DISCOVERY",
            "CALAMITY",
            "JACK_OF_ALL_TRADES",
            "STOKE",
        ] {
            let case = with_hidden_epochs(
                owner_deck_with(character, &[card]),
                &["IRONCLAD7_EPOCH", "COLORLESS5_EPOCH"],
            );
            let opening =
                open(&case).unwrap_or_else(|refusal| panic!("{character} {card}: {refusal}"));
            let catalog =
                crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
            let state =
                crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
            let admitted = crate::engine::admit(&opening.document, &state, &catalog)
                .err()
                .map(|refusal| refusal.to_string());
            // The admission verdict is the fully revealed control's: the
            // Ironclad epoch changes nothing past the opening. On this Ironclad
            // fixture deck the Regent Jackpot / Discovery / Stoke roots refuse
            // at admission for reasons no profile moves (the Quasar closure,
            // the star/orb `AfterEnergyReset` order), exactly as their fully
            // revealed controls did before #3336; every other root admits.
            let control = open(&with_hidden_epochs(
                owner_deck_with(character, &[card]),
                &[],
            ))
            .unwrap_or_else(|refusal| panic!("{character} {card} control: {refusal}"));
            let control_catalog =
                crate::boundary::HotBoundary::catalog_from_canonical(&control.document).unwrap();
            let control_state =
                crate::boundary::HotBoundary::from_canonical(&control.document, &control_catalog)
                    .unwrap();
            let control_admitted =
                crate::engine::admit(&control.document, &control_state, &control_catalog)
                    .err()
                    .map(|refusal| refusal.to_string());
            assert_eq!(admitted, control_admitted, "{character} {card}");
            if owner != RewardPool::Regent || matches!(card, "CALAMITY" | "JACK_OF_ALL_TRADES") {
                assert_eq!(admitted, None, "{character} {card} admits");
            }
            assert_eq!(
                catalog.owner_generation_pool(owner),
                crate::steps::neutral::owner_generation_pool(owner, None),
                "{character} {card}: an Ironclad epoch cannot move the owner pool"
            );
            assert!(
                catalog.colorless_generation_pool().len()
                    < crate::steps::neutral::colorless_generation_pool(None).len(),
                "{character} {card}: the hidden Colorless epoch drops its rows"
            );

            let mut unrecorded = owner_deck_with(character, &[card]);
            unrecorded["save"]["players"][0]["unlock_state"]["unlocked_epochs"] =
                serde_json::json!([]);
            match open(&unrecorded) {
                Err(OpeningRefusal::GenerationPoolPartialUnlock { source, .. }) => {
                    assert_eq!(source, card, "{character}");
                }
                other => panic!("{character} {card}: {other:?}"),
            }
        }
    }
}

/// Infernal Blade now derives its Ironclad Attack pool through the same
/// `GetUnlockedCards(Owner.UnlockState, ..)` projection every other owner
/// uses (`InfernalBlade/<OnPlay>d__3::MoveNext` v0.114.0 RVA `0x3f6e28`), so
/// a recorded partial Ironclad profile opens, filters locked Ironclad attacks,
/// and admits (while an unrecorded profile still refuses by name).
#[test]
fn infernal_blade_alone_still_needs_the_ironclad_pool_revealed() {
    let hidden = with_hidden_epochs(
        owner_deck_with("CHARACTER.IRONCLAD", &["INFERNAL_BLADE", "DISCOVERY"]),
        &["IRONCLAD7_EPOCH"],
    );
    let partial = open(&hidden).expect("a recorded partial Ironclad profile opens Infernal Blade");
    assert_eq!(
        partial.document.player.get("entropy_card_pool"),
        None,
        "partial Ironclad profile still elides entropy_card_pool"
    );
    let partial_catalog =
        crate::boundary::HotBoundary::catalog_from_canonical(&partial.document).unwrap();
    let partial_state =
        crate::boundary::HotBoundary::from_canonical(&partial.document, &partial_catalog).unwrap();
    crate::engine::admit(&partial.document, &partial_state, &partial_catalog)
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    assert!(
        partial_catalog
            .infernal_blade_attack_pool(crate::catalog::RewardPool::Ironclad)
            .len()
            < crate::content_tables::INFERNAL_BLADE_ATTACK_POOL_V109.len(),
        "IRONCLAD7_EPOCH hidden must filter Ironclad's Infernal Blade attack pool"
    );

    let mut unrecorded = owner_deck_with("CHARACTER.IRONCLAD", &["INFERNAL_BLADE"]);
    unrecorded["save"]["players"][0]
        .as_object_mut()
        .expect("player")
        .remove("unlock_state");
    match open(&unrecorded) {
        Err(OpeningRefusal::GenerationPoolPartialUnlock { source, .. }) => {
            assert_eq!(source, "INFERNAL_BLADE");
        }
        other => panic!("{other:?}"),
    }

    let other = with_hidden_epochs(
        owner_deck_with("CHARACTER.IRONCLAD", &["INFERNAL_BLADE", "DISCOVERY"]),
        &["DEFECT7_EPOCH", "COLORLESS5_EPOCH"],
    );
    let opening = open(&other).expect("another pool's epoch cannot refuse Infernal Blade");
    assert_eq!(
        opening.document.player.get("entropy_card_pool"),
        Some(&Value::from("ironclad"))
    );
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document).unwrap();
    let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog).unwrap();
    crate::engine::admit(&opening.document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("{refusal}"));
}

/// #3336: `entropy_card_pool` is written when the OWNER's own pool is fully
/// revealed. The oracle wrote it under the Ironclad 2/5/7 epochs for a Regent
/// too; `RegentCardPool::FilterThroughEpochs` (`0xf28e0`) never reads them.
///
/// * Regent, `IRONCLAD7_EPOCH` hidden: written (the oracle omitted it).
/// * Regent, `REGENT7_EPOCH` hidden: omitted (the oracle wrote it).
/// * Ironclad: unchanged, written exactly when the Ironclad epochs are
///   revealed, whatever another pool's epoch.
/// * Silent: never written.
#[test]
fn entropy_card_pool_follows_the_owners_own_pool_epochs() {
    let entropy = |character: &str, hidden: &[&str]| {
        open(&with_hidden_epochs(owner_deck_with(character, &[]), hidden))
            .unwrap_or_else(|refusal| panic!("{character} {hidden:?}: {refusal}"))
            .document
            .player
            .get("entropy_card_pool")
            .cloned()
    };
    let regent = Some(Value::from("regent"));
    let ironclad = Some(Value::from("ironclad"));
    assert_eq!(entropy("CHARACTER.REGENT", &["IRONCLAD7_EPOCH"]), regent);
    assert_eq!(entropy("CHARACTER.REGENT", &["REGENT7_EPOCH"]), None);
    assert_eq!(entropy("CHARACTER.REGENT", &[]), regent);
    assert_eq!(entropy("CHARACTER.IRONCLAD", &["IRONCLAD7_EPOCH"]), None);
    assert_eq!(entropy("CHARACTER.IRONCLAD", &["REGENT7_EPOCH"]), ironclad);
    assert_eq!(entropy("CHARACTER.SILENT", &[]), None);
}

fn with_whispering_earring(mut case: Value) -> Value {
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.WHISPERING_EARRING"}),
    );
    case
}

fn with_deck(rows: &[Value]) -> Value {
    let mut case = empty_belt_case();
    case["save"]["players"][0]["deck"] = Value::from(rows.to_vec());
    case
}

fn root_state(
    document: &crate::canonical::CanonicalStateV2,
) -> (crate::hot::HotState, crate::catalog::Catalog) {
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(document).unwrap();
    let state = crate::boundary::HotBoundary::from_canonical(document, &catalog).unwrap();
    (state, catalog)
}

/// Whispering Earring AutoPlays the dealt hand in turn one's AutoPre phase,
/// and never again (#3414).
///
/// `WhisperingEarring/<AfterAutoPrePlayPhaseEnteredLate>d__8::MoveNext` RVA
/// `0x333fcc` leaves at IL_005a unless `TurnNumber <= 1` (IL_0047-IL_0058).
/// The opened root has played cards (the control opens with none), still
/// admits (the admission wall guards only a loop still ahead,
/// `engine::turn::whispering_earring_loop_is_ahead`), and the recorded
/// pre-AutoPre checkpoint (#3392) holds the hand unplayed. Ending turn one
/// starts turn two with nothing auto-played.
#[test]
fn whispering_earring_auto_plays_the_hand_on_turn_one_only() {
    let played = |document: &crate::canonical::CanonicalStateV2| {
        ["discard", "exhaust"]
            .into_iter()
            .filter_map(|pile| document.piles.get(pile))
            .map(Vec::len)
            .sum::<usize>()
    };
    let control = open(&empty_belt_case()).expect("the control opens");
    assert_eq!(played(&control.document), 0);

    let case = with_whispering_earring(empty_belt_case());
    let recording = OpeningOptions {
        record_native_checkpoints: true,
        ..OpeningOptions::default()
    };
    let opening = build_opening(&entry_facts(&case), &recording)
        .unwrap_or_else(|refusal| panic!("opens: {refusal}"));
    let document = &opening.document;
    assert!(played(document) > 0, "turn one's hand was AutoPlayed");
    let (state, catalog) = root_state(document);
    assert!(!crate::engine::turn::whispering_earring_loop_is_ahead(
        &state
    ));
    crate::engine::admit(document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("the post-AutoPre root admits: {refusal}"));

    let checkpoints = opening.native_checkpoints.expect("recorded");
    let before = checkpoints[0].state.as_ref().expect("projects");
    assert_eq!(played(before), 0, "the checkpoint precedes the loop");
    assert_eq!(
        before.piles["hand"].len(),
        control.document.piles["hand"].len()
    );

    let next = crate::engine::apply_action(&state, &catalog, &crate::engine::Action::EndTurn)
        .unwrap()
        .state;
    assert_eq!(next.turn, 2);
    assert!(next.pending.is_none());
    assert_eq!(next.history.manual_card_plays_finished_this_turn, 0);
    assert!(
        !next.piles.get(crate::hot::PileId::Hand).is_empty(),
        "turn two's hand is the player's"
    );
}

/// Whispering Earring plays X-cost children via `CardModel::SpendResources`
/// (`SpendEnergy` writes `CapturedXValue = energyToSpend` and spends Energy)
/// followed by `CardCmd::AutoPlay(..., skipXCapture: true)`, while still
/// refusing unmodeled child-spawning cards like Havoc by name.
#[test]
fn whispering_earring_plays_x_cost_whirlwind_and_refuses_unmodeled_child_by_name() {
    let whirlwind = with_whispering_earring(with_deck(&vec![deck_card("WHIRLWIND"); 5]));
    let opening = open(&whirlwind).expect("Whispering Earring plays X-cost Whirlwind");
    let (state, _) = root_state(&opening.document);
    assert!(state.pending.is_none());
    assert_eq!(state.energy, 0, "first Whirlwind spends all opening Energy");
    assert!(
        state.card_states.captured_x_rows().any(|(_, x)| x == 4),
        "first Whirlwind captures all 4 opening Energy (3 base + 1 Whispering Earring): {:?}",
        state.card_states.captured_x_rows().collect::<Vec<_>>()
    );

    let havoc = with_whispering_earring(with_deck(&vec![deck_card("HAVOC"); 5]));
    let refusal = open(&havoc).unwrap_err().to_string();
    assert!(
        refusal.contains("Whispering Earring playable child"),
        "{refusal}"
    );
}

/// A selecting child resolves inline under the Earring's pushed
/// `VakuuCardSelector` (#3414, `engine::selection::VakuuSelectorScope`):
/// Glimmer's Hand put-back and Cosmic Indifference's Discard pick. Each deck
/// opens with the selecting card played and nothing pending, where it would
/// otherwise have refused as a suspending AutoPlay child.
#[test]
fn whispering_earring_resolves_glimmer_and_cosmic_indifference_selections() {
    for selecting in ["GLIMMER", "COSMIC_INDIFFERENCE"] {
        let mut deck = vec![deck_card("STRIKE_IRONCLAD"); 8];
        deck.insert(0, deck_card(selecting));
        let case = with_whispering_earring(with_deck(&deck));
        let opening = open(&case).unwrap_or_else(|refusal| panic!("{selecting}: {refusal}"));
        let document = &opening.document;
        let (state, _) = root_state(document);
        assert!(state.pending.is_none(), "{selecting}");
        assert!(
            document.piles["discard"]
                .iter()
                .any(|card| card.id == selecting),
            "{selecting} was AutoPlayed"
        );
    }
}

/// The admission wall over the Earring's children guards only a loop still
/// ahead (#3414). The same root with a reachable child-spawning card (Havoc)
/// admits past turn one's AutoPre, and refuses by name when set back into it.
#[test]
fn whispering_earring_admission_wall_guards_only_a_loop_still_ahead() {
    let opening = open(&with_whispering_earring(empty_belt_case())).expect("opens");
    let mut document = opening.document;
    let next = document.player["next_card_uid"].as_u64().unwrap();
    document
        .piles
        .get_mut("draw")
        .unwrap()
        .push(crate::canonical::CanonicalCardV2 {
            id: "BEAT_DOWN".to_string(),
            upgrade: 0,
            uid: Some(next),
            pick: false,
            enchantment: None,
            local_keywords: Vec::new(),
            transient_keywords: Vec::new(),
            enchantment_state: None,
            sovereign_blade: None,
            physical_state: None,
            extra: Vec::new(),
        });
    document
        .player
        .insert("next_card_uid".to_string(), Value::from(next + 1));
    let (mut state, catalog) = root_state(&document);
    crate::engine::admit(&document, &state, &catalog)
        .unwrap_or_else(|refusal| panic!("the loop is behind: {refusal}"));

    state.player_phase = crate::engine::turn::PHASE_AUTO_PRE;
    let refusal = crate::engine::admit(&document, &state, &catalog).unwrap_err();
    assert!(
        refusal.missing().any(|missing| missing
            == crate::engine::admission::MissingCapability::ArgumentShape(
                "Whispering Earring bounded live Hand loop"
            )),
        "{refusal}"
    );
}

/// The uid-allocation check's Whispering Earring branch (#3414) admits the
/// opened root and still refuses what the loop cannot produce: a fresh uid
/// carried twice in the hand, and a dealt uid carried twice.
///
/// Fresh uids out of allocation order are NOT refused (#3756): a child can
/// move a generated card after later ones were created (Summon Forth returns
/// an earlier Sovereign Blade to the Hand's end), and the site fight that
/// does exactly that certifies against the game's checksums. A pre-deal Hand
/// card (Radiant Pearl's Luminesce) is a live Hand card the loop may play, so
/// under the earring it need not head the Hand or be in it.
#[test]
fn whispering_earring_allocation_check_refuses_what_the_loop_cannot_produce() {
    use super::{PreDeal, check_card_identity_allocation, expected_identity_order};
    let case = with_whispering_earring(empty_belt_case());
    let built = pre_hook(&case).expect("the pre-hook builds");
    let expected = expected_identity_order(&built.document, None);
    let earring = PreDeal {
        whispering_earring: true,
        ..PreDeal::default()
    };
    let opened = open(&case).expect("opens").document;
    assert_eq!(
        check_card_identity_allocation(&opened, &expected, earring),
        Ok(())
    );

    let mut unordered = opened.clone();
    let next = unordered.player["next_card_uid"].as_u64().unwrap();
    let template = unordered.piles["draw"][0].clone();
    for uid in [next + 1, next] {
        let mut fresh = template.clone();
        fresh.uid = Some(uid);
        unordered.piles.get_mut("hand").unwrap().push(fresh);
    }
    unordered
        .player
        .insert("next_card_uid".to_string(), Value::from(next + 2));
    assert_eq!(
        check_card_identity_allocation(&unordered, &expected, earring),
        Ok(()),
        "fresh uids may sit in any order after the loop"
    );

    let mut fresh_twice = unordered.clone();
    let repeated = fresh_twice.piles["hand"].last().unwrap().clone();
    fresh_twice.piles.get_mut("hand").unwrap().push(repeated);
    assert!(matches!(
        check_card_identity_allocation(&fresh_twice, &expected, earring),
        Err(OpeningRefusal::CardIdentityAllocationDiverged { detail })
            if detail.contains("appears twice in the hand")
    ));

    // One pre-deal Hand card: its uid is the first past the deck. Under the
    // earring it may sit anywhere in the Hand, or have been played out of it.
    let head = PreDeal {
        whispering_earring: true,
        hand_head: 1,
        ..PreDeal::default()
    };
    let deck = expected.len() as u64;
    let mut pearl = opened.clone();
    let shift = |document: &mut crate::canonical::CanonicalStateV2| {
        // Renumber the loop's own allocations past the pre-deal card's uid.
        for pile in document.piles.values_mut() {
            for card in pile.iter_mut() {
                if let Some(uid) = card.uid.filter(|uid| *uid >= deck) {
                    card.uid = Some(uid + 1);
                }
            }
        }
        let next = document.player["next_card_uid"].as_u64().unwrap();
        document
            .player
            .insert("next_card_uid".to_string(), Value::from(next + 1));
    };
    shift(&mut pearl);
    assert_eq!(
        check_card_identity_allocation(&pearl, &expected, head),
        Ok(()),
        "the pre-deal Hand card was played out of the Hand"
    );
    let mut pearl_in_hand = pearl.clone();
    let mut luminesce = template.clone();
    luminesce.uid = Some(deck);
    pearl_in_hand.piles.get_mut("hand").unwrap().push(luminesce);
    assert_eq!(
        check_card_identity_allocation(&pearl_in_hand, &expected, head),
        Ok(()),
        "the pre-deal Hand card sits behind the dealt cards"
    );
    // The allocator must still have passed it.
    let mut unallocated = opened.clone();
    unallocated
        .player
        .insert("next_card_uid".to_string(), Value::from(deck));
    for pile in unallocated.piles.values_mut() {
        pile.retain(|card| card.uid.is_none_or(|uid| uid < deck));
    }
    assert!(matches!(
        check_card_identity_allocation(&unallocated, &expected, head),
        Err(OpeningRefusal::CardIdentityAllocationDiverged { detail })
            if detail.contains("but next_card_uid is")
    ));

    let mut twice = opened.clone();
    let dealt = twice.piles["draw"][0].clone();
    twice.piles.get_mut("draw").unwrap().push(dealt);
    assert!(matches!(
        check_card_identity_allocation(&twice, &expected, earring),
        Err(OpeningRefusal::CardIdentityAllocationDiverged { detail })
            if detail.contains("twice")
    ));
}

// ---------------------------------------------------------------------------
// Ring of the Drake (#2758)
// ---------------------------------------------------------------------------
//
// Left `OPENING_WINDOW_RELIC_BODIES` on 2026-10-02. No frozen-oracle digest
// exists for it (the Python simulator was deleted before this retirement) and
// the capture corpus holds no fight that owns it, so these witnesses assert
// the opened document and the engine's next three hand draws directly against
// the IL.

/// The player turn and Hand size the engine reaches on each of the next
/// `turns` player turns, ending the turn from the opened document each time.
fn hand_sizes_after_end_turns(opening: &Opening, turns: usize) -> Vec<(i64, usize)> {
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
        .expect("the opened document builds its catalog");
    let mut state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
        .expect("the opened document decodes");
    let mut dealt = Vec::new();
    for _ in 0..turns {
        state = crate::engine::apply_action(&state, &catalog, &crate::engine::Action::EndTurn)
            .expect("the turn ends and the next hand is dealt")
            .state;
        let document = crate::boundary::HotBoundary::try_to_canonical(&state, &catalog)
            .expect("the next turn projects");
        dealt.push((i64::from(state.turn), hand_size(&document)));
    }
    dealt
}

/// `RingOfTheDrake::ModifyHandDraw` (v0.111.0 RVA `0x9a6d0`) adds
/// `DynamicVars.Cards` (`CardsVar(2)`, `get_CanonicalVars` `0x9a6a6`
/// `IL_0009`-`IL_000a`) unless `TurnNumber > DynamicVars["Turns"]` (`3`,
/// `IL_0012`-`IL_0018`; the compare is `op_GreaterThan` at `IL_0041`). It
/// declares no other hook and no saved property, so the ten-card starter deck
/// deals seven on turns one to three and five on turn four.
///
/// The deal is the control's, two cards longer: same shuffle, same RNG
/// position, and the two extra cards are the next two the control would draw.
#[test]
fn a_ring_of_the_drake_save_draws_two_extra_cards_on_turns_one_to_three() {
    let control = open(&empty_belt_case()).expect("the control opens");
    let opening = open(&with_relic("RELIC.RING_OF_THE_DRAKE")).expect("Ring of the Drake opens");
    assert_eq!(hand_size(&control.document), 5);
    assert_eq!(hand_size(&opening.document), 7);
    assert_eq!(
        pile_ids_and_uids(&opening.document, "hand")[..5],
        pile_ids_and_uids(&control.document, "hand")[..]
    );
    // One prefix deal of the same shuffled order: the ring's two extra cards
    // and its draw pile are, together, the control's draw pile.
    let mut ring_cards = pile_ids_and_uids(&opening.document, "hand")[5..].to_vec();
    ring_cards.extend(pile_ids_and_uids(&opening.document, "draw"));
    ring_cards.sort();
    let mut control_cards = pile_ids_and_uids(&control.document, "draw");
    control_cards.sort();
    assert_eq!(ring_cards, control_cards);
    assert_eq!(opening.document.rng, control.document.rng);
    assert_eq!(
        opening.document.player.get("ring_of_the_drake"),
        Some(&Value::from(true))
    );
    assert_ne!(
        python_view(&opening.document).differential_digest(),
        EMPTY_BELT_DIGEST
    );

    assert_eq!(
        hand_sizes_after_end_turns(&opening, 3),
        [(2, 7), (3, 7), (4, 5)],
        "+2 while TurnNumber <= 3, then the base five"
    );
    assert_eq!(
        hand_sizes_after_end_turns(&control, 3),
        [(2, 5), (3, 5), (4, 5)]
    );
    admits_as_loaded(&opening.document).expect("the Ring of the Drake root admits");
}

/// Ring of the Drake beside the other `ModifyHandDraw` rows the opening
/// admits: each listener returns `draw ± its own CanonicalVar`, so they sum
/// in any order. A fold that made one row exclusive (the #2755 guarded-arm
/// shape) fails every line here.
#[test]
fn ring_of_the_drake_sums_with_every_other_hand_draw_row() {
    // (peer, turn-1 Hand, then turns two to four)
    for (peer, first, later) in [
        // Big Mushroom: -2 on turn one only.
        ("RELIC.BIG_MUSHROOM", 5, [7, 7, 5]),
        // The two bag relics: +2 on turn one only.
        ("RELIC.BAG_OF_PREPARATION", 9, [7, 7, 5]),
        ("RELIC.RING_OF_THE_SNAKE", 9, [7, 7, 5]),
    ] {
        for case in [
            with_relics("RELIC.RING_OF_THE_DRAKE", peer),
            with_relics(peer, "RELIC.RING_OF_THE_DRAKE"),
        ] {
            let opening = open(&case).unwrap_or_else(|err| panic!("{peer} opens: {err}"));
            assert_eq!(hand_size(&opening.document), first, "{peer}");
            let dealt: Vec<usize> = hand_sizes_after_end_turns(&opening, 3)
                .into_iter()
                .map(|(_, hand)| hand)
                .collect();
            assert_eq!(dealt, later, "{peer}");
        }
    }
}

/// Every relic still in the body gate refuses by its own name beside Ring of
/// the Drake, in either save order: retiring the ring opens none of them.
#[test]
fn ring_of_the_drake_beside_a_still_gated_relic_refuses_by_the_peers_name() {
    for peer in super::OPENING_WINDOW_RELIC_BODIES {
        for case in [
            with_relics("RELIC.RING_OF_THE_DRAKE", peer),
            with_relics(peer, "RELIC.RING_OF_THE_DRAKE"),
        ] {
            match open(&case) {
                Err(OpeningRefusal::RoomEntryRelicNotModeled { relic }) => {
                    assert_eq!(relic, peer);
                }
                other => panic!("{peer}: {:?}", other.err()),
            }
        }
    }
    assert!(!super::OPENING_WINDOW_RELIC_BODIES.contains(&"RELIC.RING_OF_THE_DRAKE"));
}

// ---------------------------------------------------------------------------
// Fur Coat (#2526)
// ---------------------------------------------------------------------------
//
// The entry now proves whether the current room is one of Fur Coat's marks
// (`entry::relics::fur_coat_membership`). An unmarked room passes the body
// gate, because both of the relic's combat hooks leave before any write; a
// marked room opens with the combat-start body (#3634); an unprovable one
// still refuses. The fixture save stands on
// the monster point `(3, 1)` of act 0, the only point its saved map holds. No
// capture in the corpus owns the relic, so these witnesses assert the opened
// document against the control's.

fn with_fur_coat(act: i64, set: bool, cols: &[i64], rows: &[i64]) -> Value {
    let mut case = empty_belt_case();
    relic(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1, "id": "RELIC.FUR_COAT",
            "props": {
                "ints": [{"name": "FurCoatActIndex", "value": act}],
                "int_arrays": [{"name": "FurCoatCoordCols", "value": cols},
                               {"name": "FurCoatCoordRows", "value": rows}],
                "bools": [{"name": "FurCoatCoordsSet", "value": set}]}}),
    );
    case
}

fn refuses_fur_coat(case: &Value) {
    match open(case) {
        Err(OpeningRefusal::RoomEntryRelicNotModeled { relic }) => {
            assert_eq!(relic, "RELIC.FUR_COAT");
        }
        other => panic!("expected the Fur Coat refusal, got {:?}", other.err()),
    }
}

/// `FurCoat/<BeforeCombatStart>d__26::MoveNext` (v0.111.0 RVA `0x325360`)
/// leaves at `IL_0047` when `GetMarkedCoords` does not hold the current map
/// point, before its `SetCurrentHp` loop (`IL_00c0`-`IL_00c7`), so an
/// unmarked room's opening is the control's with one more relic in the
/// inventory: same roster HP, same piles, same RNG, and the engine's
/// `fur_coat_active` flag left clear so the mid-fight half stays off too.
#[test]
fn a_fur_coat_save_in_an_unmarked_room_opens_as_the_fight_without_it() {
    let control = open(&empty_belt_case()).expect("the control opens");
    for case in [
        // Its own act, marks kept by `AddMarkedRooms`, none of them here.
        with_fur_coat(0, true, &[], &[]),
        // Another act's marks: no act test in the reader, and none match.
        with_fur_coat(2, true, &[1, 3, 0], &[3, 9, 1]),
        // Never marked, outside the act that would mark it.
        with_fur_coat(-1, false, &[], &[]),
    ] {
        assert_eq!(entry_facts(&case).relic_entry.fur_coat_active, Some(false));
        let opening = open(&case).expect("an unmarked Fur Coat room opens");
        let document = &opening.document;
        assert!(!document.monsters.is_empty());
        assert_eq!(document.monsters, control.document.monsters);
        assert_eq!(document.piles, control.document.piles);
        assert_eq!(document.rng, control.document.rng);
        assert_eq!(document.continuations, control.document.continuations);
        assert_ne!(
            document.player.get("fur_coat_active"),
            Some(&Value::from(true))
        );
        assert_ne!(document.differential_digest(), EMPTY_BELT_DIGEST);
        admits_as_loaded(document).expect("the unmarked Fur Coat root admits");
    }
}

/// A marked room opens with every enemy at 1 HP (#3634). The reader has no
/// act test, so another act's mark on this coordinate is a marked room too.
///
/// `FurCoat/<BeforeCombatStart>d__26::MoveNext` (`0x325360`), cited on
/// `engine::monsters::fur_coat_before_combat_start`. The opened document is
/// the same save's in an unmarked room but for each enemy's `hp` and the
/// `fur_coat_active` flag: max HP, the piles and every RNG stream are
/// untouched, so the roster's HP roll is the unmarked one. The root loads and
/// admits.
#[test]
fn a_fur_coat_save_in_a_marked_room_opens_with_every_enemy_at_one_hp() {
    let unmarked = open(&with_fur_coat(0, true, &[], &[])).expect("the unmarked room opens");
    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        value["player"]
            .as_object_mut()
            .unwrap()
            .remove("fur_coat_active");
        for monster in value["monsters"].as_array_mut().unwrap() {
            monster.as_object_mut().unwrap().remove("hp");
        }
        value
    };
    for case in [
        with_fur_coat(0, true, &[3], &[1]),
        with_fur_coat(2, true, &[6, 3], &[11, 1]),
    ] {
        assert_eq!(entry_facts(&case).relic_entry.fur_coat_active, Some(true));
        let opening = open(&case).expect("a marked Fur Coat room opens");
        let document = &opening.document;
        assert_eq!(
            document.player.get("fur_coat_active"),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            monster_field(document, "hp"),
            vec![Value::from(1); document.monsters.len()]
        );
        assert_eq!(
            monster_field(document, "max_hp"),
            monster_field(&unmarked.document, "max_hp")
        );
        assert!(
            monster_field(&unmarked.document, "hp")
                .iter()
                .all(|hp| hp.as_i64().is_some_and(|hp| hp > 1)),
            "the unmarked roster is at its rolled HP"
        );
        assert_eq!(strip(document), strip(&unmarked.document));
        admits_as_loaded(document).expect("the marked Fur Coat root admits");
    }
}

/// The one marked room that still refuses: Red Skull's latch left stale by
/// Planisphere's crossing heal, which Fur Coat's HP writes would settle at
/// `BeforeCombatStart` (`RedSkull/<AfterCurrentHpChanged>d__13` `0x32f5ec`
/// has no creature test). Every other Red Skull case, an unmarked room and a
/// non-owner pass.
#[test]
fn a_marked_fur_coat_room_refuses_beside_a_stale_red_skull_latch() {
    use super::RedSkullRoomEntry;
    let marked = entry_facts(&with_fur_coat(0, true, &[3], &[1]));
    let unmarked = entry_facts(&with_fur_coat(0, true, &[], &[]));
    let owned: std::collections::BTreeSet<&str> = ["RELIC.FUR_COAT"].into_iter().collect();
    let none = std::collections::BTreeSet::new();
    let check =
        |entry, relics, case| super::fur_coat_red_skull_recheck_is_inert(entry, relics, case);

    let refusal = check(&marked, &owned, RedSkullRoomEntry::BeforeCrossingHeal).unwrap_err();
    assert_eq!(refusal.class(), "relic_combination_refused");
    assert!(
        refusal.to_string().contains("RELIC.FUR_COAT")
            && refusal.to_string().contains("RELIC.RED_SKULL"),
        "{refusal}"
    );
    for case in [RedSkullRoomEntry::Inert, RedSkullRoomEntry::Lifts] {
        assert!(check(&marked, &owned, case).is_ok(), "{case:?}");
    }
    assert!(check(&unmarked, &owned, RedSkullRoomEntry::BeforeCrossingHeal).is_ok());
    assert!(check(&marked, &none, RedSkullRoomEntry::BeforeCrossingHeal).is_ok());
}

/// Unprovable membership is never read as "unmarked".
#[test]
fn a_fur_coat_save_with_unprovable_membership_refuses() {
    let mut partial = with_fur_coat(2, true, &[1], &[3]);
    partial["save"]["players"][0]["relics"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap()["props"]
        .as_object_mut()
        .unwrap()
        .remove("ints");
    let mut off_map = with_fur_coat(2, true, &[1], &[3]);
    off_map["save"]["visited_map_coords"] =
        serde_json::json!([{"col": 3, "row": 0}, {"col": 5, "row": 1}]);
    for case in [
        // No saved properties at all.
        with_relic("RELIC.FUR_COAT"),
        partial,
        // Its own act with no marks set, or with a mark that is not one of
        // this map's combat points: a rebuilt map re-rolls both.
        with_fur_coat(0, false, &[], &[]),
        with_fur_coat(0, true, &[1], &[3]),
        with_fur_coat(0, true, &[3, 1], &[1, 3]),
        // Unequal coordinate arrays.
        with_fur_coat(2, true, &[1, 3], &[3]),
        // A current coordinate the saved map does not hold.
        off_map,
    ] {
        assert_eq!(entry_facts(&case).relic_entry.fur_coat_active, None);
        refuses_fur_coat(&case);
    }
}

// ---------------------------------------------------------------------------
// Booming Conch in an elite room (#3759)
// ---------------------------------------------------------------------------
//
// The engine bodies existed and read `booming_conch_elite`; the opening never
// wrote it. No frozen-oracle digest exists (the Python simulator is deleted),
// so these assert the opened document against the same save without the
// relic, and the `.mcr` census certifies the elite fights that own it.

/// An elite root with Booming Conch opens two cards and one Energy up, on
/// turn one only.
///
/// `BoomingConch::ModifyHandDraw` (`0x913a4`) and
/// `BoomingConch/<AfterSideTurnStart>d__7` (`0x32048c`), cited on
/// `super::booming_conch_elite`. The deal is the control's, two cards longer:
/// same shuffle, same RNG position, and the two extra cards are the next two
/// the control would draw. Everything else in the document is the control's
/// but the flag, the ownership mirrors and the draw counters. The second
/// turn deals the ordinary five, and the root loads and admits.
#[test]
fn an_elite_booming_conch_root_opens_two_cards_and_one_energy_up() {
    let elite = |ids: &[&str]| with_node_type(with_relics_named(ids), "elite");
    let control = opens_and_admits(&elite(&[]), "the elite control");
    let opening = opens_and_admits(&elite(&["RELIC.BOOMING_CONCH"]), "elite Booming Conch");

    assert_eq!(
        opening.document.player.get("booming_conch_elite"),
        Some(&Value::Bool(true))
    );
    assert_eq!(control.document.player.get("booming_conch_elite"), None);
    assert_eq!(hand_size(&control.document), 5);
    assert_eq!(hand_size(&opening.document), 7);
    assert_eq!(opened_energy(&opening), opened_energy(&control) + 1);

    let cards = |opening: &Opening, pile: &str| pile_ids_and_uids(&opening.document, pile);
    assert_eq!(cards(&opening, "hand")[..5], cards(&control, "hand")[..]);
    let dealt_then_draw = |opening: &Opening| {
        let mut all = cards(opening, "hand");
        all.extend(cards(opening, "draw"));
        all
    };
    assert_eq!(dealt_then_draw(&opening), dealt_then_draw(&control));
    assert_eq!(opening.document.rng, control.document.rng);

    // Turn one only: the next hand is the ordinary five.
    assert_eq!(hand_sizes_after_end_turns(&opening, 1), [(2, 5)]);
    assert_eq!(hand_sizes_after_end_turns(&control, 1), [(2, 5)]);
}

/// Outside an elite room the relic does nothing, and without a node type the
/// opening refuses rather than guess the room.
///
/// `RoomType == 2` (Elite) is the test in both hooks (`0x913a4`
/// `IL_002c`-`IL_0049`, `0x32048c` `IL_0055`-`IL_0077`), so a monster or boss
/// root with the relic is the control's document plus the ownership mirrors.
#[test]
fn booming_conch_is_inert_outside_an_elite_room_and_refuses_an_unknown_one() {
    let strip = |document: &crate::canonical::CanonicalStateV2| {
        let mut value = serde_json::to_value(document).unwrap();
        let player = value["player"].as_object_mut().unwrap();
        player.remove("booming_conch");
        player.remove("relics_entering");
        value
    };
    for node_type in ["monster", "boss"] {
        let control = opens_and_admits(
            &with_node_type(with_relics_named(&[]), node_type),
            node_type,
        );
        let opening = opens_and_admits(
            &with_node_type(with_relics_named(&["RELIC.BOOMING_CONCH"]), node_type),
            node_type,
        );
        assert_eq!(
            opening.document.player.get("booming_conch_elite"),
            None,
            "{node_type}"
        );
        assert_eq!(hand_size(&opening.document), 5, "{node_type}");
        assert_eq!(
            strip(&opening.document),
            strip(&control.document),
            "{node_type}"
        );
    }

    let mut unknown = entry_facts(&with_relics_named(&["RELIC.BOOMING_CONCH"]));
    unknown.node_type = None;
    assert_eq!(
        open_facts(&unknown).unwrap_err(),
        OpeningRefusal::BoomingConchRoomTypeUnknown
    );
    // Without the relic an unknown room is not this gate's business.
    let mut unowned = entry_facts(&with_relics_named(&[]));
    unowned.node_type = None;
    assert!(!matches!(
        open_facts(&unowned),
        Err(OpeningRefusal::BoomingConchRoomTypeUnknown)
    ));
}

/// The Conch's two cards join the other `ModifyHandDraw` rows and its Energy
/// the other turn-one gains: beside Bag of Preparation and Lantern an elite
/// root deals nine and holds two Energy over the control.
#[test]
fn elite_booming_conch_sums_with_the_other_turn_one_draw_and_energy_rows() {
    let elite = |ids: &[&str]| with_node_type(with_relics_named(ids), "elite");
    let control = opens_and_admits(&elite(&[]), "the elite control");
    let opening = opens_and_admits(
        &elite(&[
            "RELIC.BAG_OF_PREPARATION",
            "RELIC.LANTERN",
            "RELIC.BOOMING_CONCH",
        ]),
        "Conch + Bag + Lantern",
    );
    assert_eq!(hand_size(&opening.document), 9);
    assert_eq!(opened_energy(&opening), opened_energy(&control) + 2);
}

/// The opened root's Energy; the document elides the default.
fn opened_energy(opening: &Opening) -> i64 {
    opening
        .document
        .player
        .get("energy")
        .and_then(Value::as_i64)
        .unwrap_or(3)
}

/// The fixture case holding `ids` in that inventory order.
fn with_relics_named(ids: &[&str]) -> Value {
    let mut case = empty_belt_case();
    for id in ids {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    case
}

// --- #3817: an Imbued Discovery parks its choice inside AutoPre -----------

/// An Ironclad under the full profile whose deck holds one `IMBUED` card,
/// `id` at `upgrade`, and the named relics.
///
/// Mutation: [`owner_deck_with`]'s, then the card row inserted at the deck
/// front with `'enchantment': {'id': 'ENCHANTMENT.IMBUED', 'amount': 1}`
/// (and `current_upgrade_level` when nonzero), and one `p['relics'].append`
/// per relic.
fn imbued_case(id: &str, upgrade: i64, relics: &[&str]) -> Value {
    let mut case = with_orb_stream(owner_deck_with("CHARACTER.IRONCLAD", &[]));
    let mut row = serde_json::json!({
        "floor_added_to_deck": 1, "id": format!("CARD.{id}"),
        "enchantment": {"id": "ENCHANTMENT.IMBUED", "amount": 1}});
    if upgrade != 0 {
        row["current_upgrade_level"] = Value::from(upgrade);
    }
    deck_row(&mut case, row);
    for id in relics {
        relic(
            &mut case,
            serde_json::json!({"floor_added_to_deck": 1, "id": id}),
        );
    }
    case
}

fn pile_ids(document: &crate::canonical::CanonicalStateV2, pile: &str) -> Vec<String> {
    document
        .piles
        .get(pile)
        .into_iter()
        .flatten()
        .map(|card| card.id.clone())
        .collect()
}

/// Which loader refuses `document`: the catalog, hydration or admission.
fn refusing_loader(document: &crate::canonical::CanonicalStateV2) -> Option<&'static str> {
    let Ok(catalog) = crate::boundary::HotBoundary::catalog_from_canonical(document) else {
        return Some("catalog");
    };
    let Ok(state) = crate::boundary::HotBoundary::from_canonical(document, &catalog) else {
        return Some("hydration");
    };
    crate::engine::admit(document, &state, &catalog)
        .is_err()
        .then_some("admission")
}

/// An `IMBUED` Discovery's turn-one AutoPlay parks its three-card choice
/// inside the opening's AutoPre phase, and the answer finishes the phase
/// (#3817; `engine::play::autoplay_imbued_turn_one` carries the IL).
///
/// The root is the parked state: the Discovery in Play, the three options
/// drawn off the generation stream, the Imbued phase record under the
/// CardPlay. Native's opening checksum precedes it, and the recorded
/// `AfterPlayerTurnStart` state shows the Discovery still at the Draw bottom
/// with the stream untouched. Each of the four answers (three cards and the
/// skip) leaves an ordinary turn-one state: no frame, the ordinary-actions
/// phase, the chosen card in the Hand, and Discovery in its result pile
/// (Exhaust unupgraded, Discard upgraded: `Discovery::OnUpgrade` RVA
/// `0xddc67` removes the keyword).
#[test]
fn an_imbued_discovery_parks_its_choice_inside_auto_pre_and_resumes() {
    use crate::boundary::HotBoundary;
    let recording = OpeningOptions {
        record_native_checkpoints: true,
        ..OpeningOptions::default()
    };
    for (upgrade, result_pile) in [(0, "exhaust"), (1, "discard")] {
        let case = imbued_case("DISCOVERY", upgrade, &[]);
        let opening = build_opening(&entry_facts(&case), &recording)
            .unwrap_or_else(|refusal| panic!("+{upgrade} opens: {refusal}"));
        let document = &opening.document;
        let pending = &document.player["pending"];
        assert_eq!(pending[0], Value::from("discovery_select"));
        let options: Vec<String> = pending[3]
            .as_array()
            .expect("the options are an array")
            .iter()
            .map(|option| option[0].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(options.len(), 3);
        let frames: Vec<&str> = document
            .continuations
            .iter()
            .map(|frame| frame.frame_type.as_str())
            .collect();
        assert_eq!(frames, ["PhaseFrame", "CardPlayFrame"]);
        assert_eq!(
            document.continuations[0].fields["snapshot"],
            serde_json::json!([["enchantment", "IMBUED"]])
        );
        assert_eq!(
            document.continuations[0].fields["locals"][0],
            document.continuations[1].fields["uid"]
        );
        assert_eq!(pile_ids(document, "play"), ["DISCOVERY"]);

        // Native's opening checksum: before AutoPre.
        let checkpoints = opening.native_checkpoints.as_ref().expect("recorded");
        assert_eq!(checkpoints.len(), 1);
        let before = checkpoints[0].state.as_ref().expect("projects");
        assert!(!before.player.contains_key("pending"));
        assert!(before.continuations.is_empty());
        assert_eq!(pile_ids(before, "draw").last().unwrap(), "DISCOVERY");
        assert_eq!(before.piles["hand"], document.piles["hand"]);
        assert_ne!(before.rng["generation"], document.rng["generation"]);

        let catalog = HotBoundary::catalog_from_canonical(document).unwrap();
        let state = HotBoundary::from_canonical(document, &catalog).unwrap();
        crate::engine::admit(document, &state, &catalog)
            .unwrap_or_else(|refusal| panic!("the parked root admits: {refusal}"));
        assert_eq!(
            &HotBoundary::try_to_canonical(&state, &catalog).unwrap(),
            document,
            "the parked root round-trips"
        );
        assert!(crate::engine::play::imbued_identity_is_inert(
            catalog
                .spec(state.piles.get(crate::hot::PileId::Play).as_slice()[0].atom)
                .unwrap(),
            &state
        ));
        let actions = crate::engine::legal_actions(&state, &catalog);
        assert_eq!(actions.len(), 4, "three cards and the skip: {actions:?}");
        let hand = document.piles["hand"].len();
        for (index, action) in actions.iter().enumerate() {
            let next = crate::engine::apply_action(&state, &catalog, action)
                .unwrap_or_else(|refusal| panic!("answer {index} resumes: {refusal}"))
                .state;
            assert!(next.pending.is_none() && next.frames.is_empty());
            assert_eq!(
                next.player_phase,
                crate::engine::admission::PHASE_ORDINARY_ACTIONS
            );
            let after = HotBoundary::try_to_canonical(&next, &catalog).unwrap();
            assert_eq!(pile_ids(&after, result_pile), ["DISCOVERY"]);
            assert!(pile_ids(&after, "play").is_empty());
            assert_eq!(after.rng["generation"], document.rng["generation"]);
            let hand_after = pile_ids(&after, "hand");
            if index < 3 {
                assert_eq!(hand_after.len(), hand + 1);
                assert_eq!(hand_after.last().unwrap(), &options[index]);
            } else {
                assert_eq!(hand_after.len(), hand, "the skip adds nothing");
            }
            crate::engine::admit(&after, &next, &catalog)
                .unwrap_or_else(|refusal| panic!("answer {index} leaves a root: {refusal}"));
        }
    }
}

#[test]
fn an_imbued_decisions_decisions_parks_and_resumes_through_serial_auto_plays() {
    use crate::boundary::HotBoundary;

    // (a) Standard Imbued Decisions, Decisions+ parks on FromHand(Skill),
    // round-trips canonically, and answering auto-plays the chosen Skill 3x.
    let case = imbued_case("DECISIONS_DECISIONS", 1, &[]);
    let opening = open_with_reset_ledger(&case).expect("Imbued Decisions+ opens");
    let document = &opening.document;
    let catalog = HotBoundary::catalog_from_canonical(document).unwrap();
    let state = HotBoundary::from_canonical(document, &catalog).unwrap();
    crate::engine::admit(document, &state, &catalog).expect("parked Decisions+ admits");
    assert_eq!(
        &HotBoundary::try_to_canonical(&state, &catalog).unwrap(),
        document,
        "parked Imbued Decisions+ round-trips"
    );
    let actions = crate::engine::legal_actions(&state, &catalog);
    assert!(!actions.is_empty());
    let next = crate::engine::apply_action(&state, &catalog, &actions[0])
        .expect("answering Imbued Decisions+ resumes through serial AutoPlay")
        .state;
    assert!(next.pending.is_none() && next.frames.is_empty());
    assert_eq!(
        next.player_phase,
        crate::engine::admission::PHASE_ORDINARY_ACTIONS
    );
    assert!(next.block >= 15, "Defend auto-played 3x grants >= 15 Block");

    // (b) Throwing Axe makes Imbued Decisions, Decisions+ play twice
    // (`plays == 2`, `play_index == 0 -> 1`).
    let axe_case = imbued_case("DECISIONS_DECISIONS", 1, &["RELIC.THROWING_AXE"]);
    let axe_opening = open_with_reset_ledger(&axe_case).expect("Throwing Axe Decisions+ opens");
    let axe_doc = &axe_opening.document;
    let axe_catalog = HotBoundary::catalog_from_canonical(axe_doc).unwrap();
    let mut axe_state = HotBoundary::from_canonical(axe_doc, &axe_catalog).unwrap();
    crate::engine::admit(axe_doc, &axe_state, &axe_catalog).expect("axe Decisions+ admits");
    for step in 0..4 {
        if axe_state.pending.is_none() {
            break;
        }
        let actions = crate::engine::legal_actions(&axe_state, &axe_catalog);
        assert!(!actions.is_empty(), "axe step {step} has legal actions");
        axe_state = crate::engine::apply_action(&axe_state, &axe_catalog, &actions[0])
            .unwrap_or_else(|e| panic!("axe step {step} failed: {e}"))
            .state;
        let round = HotBoundary::try_to_canonical(&axe_state, &axe_catalog).unwrap();
        let reloaded = HotBoundary::from_canonical(&round, &axe_catalog).unwrap();
        crate::engine::admit(&round, &reloaded, &axe_catalog)
            .unwrap_or_else(|e| panic!("axe step {step} reload failed: {e}"));
    }
    assert!(axe_state.pending.is_none() && axe_state.frames.is_empty());
    assert_eq!(
        axe_state.player_phase,
        crate::engine::admission::PHASE_ORDINARY_ACTIONS
    );
    assert!(
        axe_state.block >= 30,
        "Throwing Axe replays Decisions+ twice"
    );

    // (c) Single Skill in hand auto-resolves Decisions, Decisions synchronously
    // inside AutoPre without parking, using the pre-pushed CardPlay parent.
    let mut single_skill = with_orb_stream(owner_deck_with("CHARACTER.IRONCLAD", &[]));
    single_skill["save"]["players"][0]["deck"] = serde_json::json!([
        {"floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD"},
        {"floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD"},
        {"floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD"},
        {"floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD"},
        {"floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD"},
        {"floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD"},
        {"floor_added_to_deck": 1, "id": "CARD.STRIKE_IRONCLAD"},
        {"floor_added_to_deck": 1, "id": "CARD.DEFEND_IRONCLAD"},
        {
            "floor_added_to_deck": 1,
            "id": "CARD.DECISIONS_DECISIONS",
            "current_upgrade_level": 1,
            "enchantment": {"id": "ENCHANTMENT.IMBUED", "amount": 1}
        }
    ]);
    let single_opening =
        open_with_reset_ledger(&single_skill).expect("single-Skill Imbued Decisions+ opens");
    let single_doc = &single_opening.document;
    let single_catalog = HotBoundary::catalog_from_canonical(single_doc).unwrap();
    let single_state = HotBoundary::from_canonical(single_doc, &single_catalog).unwrap();
    crate::engine::admit(single_doc, &single_state, &single_catalog)
        .expect("single-Skill Imbued Decisions+ admits");
    assert!(single_state.pending.is_none() && single_state.frames.is_empty());
    assert_eq!(single_state.block, 15, "sole Defend auto-played 3x");
}

#[test]
fn two_imbued_decisions_decisions_cards_advance_through_the_multi_listener_phase() {
    use crate::boundary::HotBoundary;

    let mut case = imbued_case("DECISIONS_DECISIONS", 1, &[]);
    deck_row(
        &mut case,
        serde_json::json!({
            "floor_added_to_deck": 1,
            "id": "CARD.DECISIONS_DECISIONS",
            "current_upgrade_level": 1,
            "enchantment": {"id": "ENCHANTMENT.IMBUED", "amount": 1}
        }),
    );
    let opening = open_with_reset_ledger(&case).expect("two Imbued Decisions+ open");
    let first_doc = &opening.document;
    assert_eq!(first_doc.continuations[0].fields["cursor"], Value::from(1));
    assert_eq!(
        first_doc.continuations[0].fields["locals"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let catalog = HotBoundary::catalog_from_canonical(first_doc).unwrap();
    let first_state = HotBoundary::from_canonical(first_doc, &catalog).unwrap();
    crate::engine::admit(first_doc, &first_state, &catalog).expect("first listener admits");
    assert_eq!(
        &HotBoundary::try_to_canonical(&first_state, &catalog).unwrap(),
        first_doc
    );
    let actions_1 = crate::engine::legal_actions(&first_state, &catalog);
    let second_state = crate::engine::apply_action(&first_state, &catalog, &actions_1[0])
        .expect("first listener advances to second listener")
        .state;
    assert!(second_state.pending.is_some());
    let second_doc = HotBoundary::try_to_canonical(&second_state, &catalog).unwrap();
    assert_eq!(second_doc.continuations[0].fields["cursor"], Value::from(2));
    let second_reloaded = HotBoundary::from_canonical(&second_doc, &catalog).unwrap();
    crate::engine::admit(&second_doc, &second_reloaded, &catalog).expect("second listener admits");
    let actions_2 = crate::engine::legal_actions(&second_reloaded, &catalog);
    let done_state = crate::engine::apply_action(&second_reloaded, &catalog, &actions_2[0])
        .expect("second listener finishes AutoPre")
        .state;
    assert!(done_state.pending.is_none() && done_state.frames.is_empty());
    assert_eq!(
        done_state.player_phase,
        crate::engine::admission::PHASE_ORDINARY_ACTIONS
    );
    let done_doc = HotBoundary::try_to_canonical(&done_state, &catalog).unwrap();
    assert_eq!(
        pile_ids(&done_doc, "exhaust")
            .iter()
            .filter(|id| id.as_str() == "DECISIONS_DECISIONS")
            .count(),
        2
    );
}

/// The parked Imbued root is one exact shape (#3817): every forged variant
/// of it is refused at load or admission
/// (`engine::play::imbued_auto_pre_stack_is_exact`).
#[test]
fn a_forged_imbued_auto_pre_root_is_refused() {
    let opening = open_with_reset_ledger(&imbued_case("DISCOVERY", 1, &[])).expect("opens");
    let document = opening.document;
    assert_eq!(refusing_loader(&document), None, "the control is admitted");
    let forge = |edit: &dyn Fn(&mut crate::canonical::CanonicalStateV2)| {
        let mut forged = document.clone();
        edit(&mut forged);
        refusing_loader(&forged).is_some()
    };
    // An option repeated, and one from outside the owner's pool.
    assert!(forge(&|forged| {
        let first = forged.player["pending"][3][0].clone();
        forged.player.get_mut("pending").unwrap()[3][1] = first;
    }));
    assert!(forge(&|forged| {
        forged.player.get_mut("pending").unwrap()[3][0] = serde_json::json!(["DAZED", 0]);
    }));
    assert!(forge(&|forged| {
        forged.player.get_mut("pending").unwrap()[3][0][1] = Value::from(1);
    }));
    // The phase record naming another card, and the stack without it.
    assert!(forge(&|forged| {
        forged.continuations[0]
            .fields
            .insert("locals".to_owned(), serde_json::json!([0]));
    }));
    assert!(forge(&|forged| {
        forged.continuations.remove(0);
    }));
    assert!(forge(&|forged| {
        forged.continuations[0].fields.insert(
            "snapshot".to_owned(),
            serde_json::json!([["power", "mayhem"]]),
        );
    }));
    // Something spent on the AutoPlay, and a later turn.
    assert!(forge(&|forged| {
        forged.continuations[1]
            .fields
            .insert("spent".to_owned(), Value::from(1));
    }));
    assert!(forge(&|forged| {
        forged.player.insert("turn".to_owned(), Value::from(2));
    }));
    // A second Imbued card.
    assert!(forge(&|forged| {
        let enchantment = forged.piles["play"][0].enchantment.clone();
        forged.piles.get_mut("hand").unwrap()[0].enchantment = enchantment;
    }));

    // The grammar itself, on the hydrated root: each fact it reads, moved.
    use crate::hot::PileId;
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&document).unwrap();
    let root = crate::boundary::HotBoundary::from_canonical(&document, &catalog).unwrap();
    let exact = |state: &crate::hot::HotState| {
        crate::engine::play::imbued_auto_pre_stack_is_exact(state, &catalog).is_ok()
    };
    assert!(exact(&root));
    let tamper = |edit: &dyn Fn(&mut crate::hot::HotState)| {
        let mut state = root.clone();
        edit(&mut state);
        exact(&state)
    };
    let with_play = |state: &mut crate::hot::HotState,
                     edit: &dyn Fn(&mut crate::hot::CardPlayRecord)| {
        let Some(crate::frame::Frame::CardPlay { record }) = state.frames.top() else {
            panic!("the CardPlay is on top");
        };
        let mut play = state.frames.card_play(record).unwrap().to_owned();
        edit(&mut play);
        state.frames.replace_top_card_play(&play).unwrap();
    };
    assert!(!tamper(&|state| state.turn = 2));
    assert!(!tamper(&|state| {
        state.player_phase = crate::engine::admission::PHASE_ORDINARY_ACTIONS;
    }));
    assert!(!tamper(&|state| state.history.over = true));
    assert!(!tamper(&|state| {
        let card = state.piles.get_mut(PileId::Play).make_mut().remove(0);
        state.piles.get_mut(PileId::Discard).make_mut().push(card);
    }));
    assert!(!tamper(&|state| {
        let atom = state.piles.get(PileId::Play).as_slice()[0].atom;
        state.piles.get_mut(PileId::Hand).make_mut()[0].atom = atom;
    }));
    assert!(!tamper(&|state| with_play(state, &|play| play.spent = 1)));
    assert!(!tamper(&|state| with_play(state, &|play| play.plays = 2)));
    assert!(!tamper(&|state| with_play(state, &|play| play
        .force_exhaust =
        true)));
    assert!(!tamper(&|state| {
        with_play(state, &|play| {
            play.source = crate::hot::CardPlaySource::Manual;
            // A manual record cannot carry an AutoPlay's EnergyValue
            // (#3756); drop it so the forged record still encodes.
            play.energy_value = None;
        });
    }));
    assert!(!tamper(&|state| {
        with_play(state, &|play| {
            play.selection_cards[1] = play.selection_cards[0]
        });
    }));
    assert!(!tamper(&|state| with_play(state, &|play| {
        play.selection_cards.pop();
    })));
    assert!(!tamper(&|state| {
        let imbued = state.piles.get(PileId::Play).as_slice()[0].atom;
        with_play(state, &|play| play.selection_cards[0].atom = imbued);
    }));
    assert!(!tamper(&|state| {
        with_play(state, &|play| {
            play.result_route = crate::hot::CardResultRoute::DrawTop;
        });
    }));
    assert!(!tamper(&|state| {
        let extra = state.piles.get_mut(PileId::Hand).make_mut().remove(0);
        state.piles.get_mut(PileId::Play).make_mut().push(extra);
    }));
    assert!(!tamper(&|state| {
        let play = state.frames.pop_top_card_play().unwrap();
        let uid = state.frames.pop_top_auto_pre_imbued_phase().unwrap();
        state.frames.push_auto_pre_imbued_phase(uid + 1).unwrap();
        let record = state.frames.push_card_play(&play).unwrap();
        state.pending = Some(std::sync::Arc::new(crate::hot::PendingSelection {
            frame_uid: play.uid,
            frame_record: record,
        }));
    }));
    // With nothing pending the two-frame and one-frame stacks are the
    // execution-only shapes of the same turn-one AutoPre, and nothing else.
    let mut answered = root.clone();
    with_play(&mut answered, &|play| {
        play.pending_choice = false;
        play.selection_kind = None;
        play.selection_cards.clear();
    });
    answered.pending = None;
    assert!(exact(&answered));
    answered.frames.pop_top_card_play().unwrap();
    assert!(exact(&answered));
    answered.turn = 2;
    assert!(!exact(&answered));
}

/// The shapes beside a parking Imbued body that refuse by name (#3817), and
/// the entry gate that plays nothing.
#[test]
fn an_imbued_choice_refuses_its_unmodeled_neighbours_by_name() {
    use crate::boundary::HotBoundary;
    use crate::engine::play::{
        IMBUED_CHILD, IMBUED_CHOICE_AFTER_SETUP_PAUSE, IMBUED_CHOICE_BESIDE_EARRING,
        autoplay_imbued_turn_one,
    };
    // Whispering Earring's Late pass would run inside the same hook action.
    let refusal =
        open_with_reset_ledger(&imbued_case("DISCOVERY", 1, &["RELIC.WHISPERING_EARRING"]))
            .unwrap_err();
    assert!(
        refusal.to_string().contains(IMBUED_CHOICE_BESIDE_EARRING),
        "{refusal}"
    );
    // #3848 item 1: an unprompted setup pause (Toasty Mittens on a one-card
    // deck whose Hand after draw has only 1 non-Imbued card, so FromHand
    // resolves without a prompt) still signaled a native hook action pause
    // before AutoPre, so Imbued Discovery refuses with
    // IMBUED_CHOICE_AFTER_SETUP_PAUSE.
    let mut mittens = imbued_case("DISCOVERY", 1, &["RELIC.TOASTY_MITTENS"]);
    mittens["save"]["players"][0]["deck"] = serde_json::json!([
        {"floor_added_to_deck": 1, "id": "CARD.DISCOVERY", "current_upgrade_level": 1, "enchantment": {"id": "ENCHANTMENT.IMBUED", "amount": 1}},
    ]);
    let refusal = open_with_reset_ledger(&mittens).unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains(IMBUED_CHOICE_AFTER_SETUP_PAUSE),
        "{refusal}"
    );
    // #3848 item 2: Defect with unupgraded Imbued Discovery+0 opens, parks,
    // round-trips, admits (without refusing `unsupported orb queue state`),
    // and resumes cleanly.
    let mut defect_disc0 = with_orb_stream(owner_deck_with("CHARACTER.DEFECT", &[]));
    deck_row(
        &mut defect_disc0,
        serde_json::json!({
            "floor_added_to_deck": 1,
            "id": "CARD.DISCOVERY",
            "enchantment": {"id": "ENCHANTMENT.IMBUED", "amount": 1},
        }),
    );
    let defect_opening = open_with_reset_ledger(&defect_disc0).expect("Defect Discovery+0 opens");
    let defect_catalog = HotBoundary::catalog_from_canonical(&defect_opening.document).unwrap();
    let defect_state =
        HotBoundary::from_canonical(&defect_opening.document, &defect_catalog).unwrap();
    crate::engine::admit(&defect_opening.document, &defect_state, &defect_catalog)
        .expect("Defect Discovery+0 parked root admits");
    let defect_actions = crate::engine::legal_actions(&defect_state, &defect_catalog);
    assert_eq!(defect_actions.len(), 4);
    for action in &defect_actions {
        let next = crate::engine::apply_action_into(
            &defect_state,
            &defect_catalog,
            action,
            &mut Vec::new(),
        )
        .expect("every Defect Discovery+0 answer resumes");
        assert!(next.pending.is_none() && next.frames.is_empty());
    }
    // Another selecting Skill keeps the old name.
    let refusal = open_with_reset_ledger(&imbued_case("BURNING_PACT", 0, &[])).unwrap_err();
    assert!(refusal.to_string().contains(IMBUED_CHILD), "{refusal}");

    // The state at native's opening checksum, where the listener has yet to
    // run, driven directly.
    let recording = OpeningOptions {
        record_native_checkpoints: true,
        ..OpeningOptions::default()
    };
    let opening =
        build_opening(&entry_facts(&imbued_case("DISCOVERY", 1, &[])), &recording).expect("opens");
    let before = opening.native_checkpoints.unwrap().remove(0).state.unwrap();
    let catalog = HotBoundary::catalog_from_canonical(&before).unwrap();
    let ahead = HotBoundary::from_canonical(&before, &catalog).unwrap();

    // Reached from a resumed turn start, the choice would re-pause a hook
    // action that is already running.
    let mut resumed = ahead.clone();
    assert_eq!(
        autoplay_imbued_turn_one(&mut resumed, &catalog, false, &mut Vec::new()),
        Err(crate::engine::EngineRefusal::MalformedArgs(
            IMBUED_CHOICE_AFTER_SETUP_PAUSE
        ))
    );
    // `CardCmd.AutoPlay`'s entry gate: a dead owner plays nothing.
    let mut dead = ahead.clone();
    dead.hp = 0;
    let untouched = dead.clone();
    autoplay_imbued_turn_one(&mut dead, &catalog, true, &mut Vec::new()).expect("returns");
    assert!(dead == untouched, "nothing moved");
    // And the synchronous walk parks.
    let mut parked = ahead;
    parked.player_phase = crate::engine::turn::PHASE_AUTO_PRE;
    autoplay_imbued_turn_one(&mut parked, &catalog, true, &mut Vec::new()).expect("parks");
    assert!(parked.pending.is_some());
    assert_eq!(parked.frames.len(), 2);
    assert_eq!(
        HotBoundary::try_to_canonical(&parked, &catalog)
            .unwrap()
            .player["pending"],
        opening.document.player["pending"]
    );
}

// ---------------------------------------------------------------------------
// An opening whose own turn-one relics end the combat (#3889)
// ---------------------------------------------------------------------------

/// The Toadpoles opening holding `relics` in that vouched order with the
/// owner at `hp`, every created monster lowered to 5 HP between the pre-hook
/// half and the fire points (`super::open_from_pre_hook`).
fn open_with_enemies_at_five(relics: &[&str], hp: i64) -> Result<Opening, OpeningRefusal> {
    let mut case = coach_case(None, relics, &[], false, false);
    case["save"]["players"][0]["current_hp"] = Value::from(hp);
    let mut facts = entry_facts(&case);
    facts.relic_entry.dispatch_ordered = true;
    let mut pre_hook = build_pre_hook(&facts)?;
    for monster in &mut pre_hook.document.monsters {
        monster.insert("hp".to_string(), Value::from(5));
    }
    super::open_from_pre_hook(&facts, &pre_hook, &OpeningOptions::default())
        .map(|(opening, _)| opening)
}

/// #3889: what the opening and admission do with a fight its own turn-one
/// relics finish.
///
/// Royal Poison fires on turn one only, so "won, then the owner dead" arises
/// while the root is being built. The opening does not refuse it: it builds
/// the document the game's state is (`over`, the owner at 0 HP with its hooks
/// deactivated, every enemy dead). Admission then refuses that document as a
/// combat that has already ended, exactly as it refuses an opening the Popper
/// won with the owner alive and an opening Royal Poison lost on a live
/// combat. No over opening is published as a root to search, and the
/// won-then-dead document reads as the loss it is (`over` with `hp` 0).
///
/// The roster is lowered by hand: no registered roster is small enough for
/// turn-one relic damage to end the combat (the largest all-enemy total is
/// Festive Popper 9 + Mercury Hourglass 3 + Mr Struggles 1).
#[test]
fn an_opening_its_own_relics_end_is_built_and_refused_as_already_over() {
    const POPPER: &str = "RELIC.FESTIVE_POPPER";
    const ROYAL_POISON: &str = "RELIC.ROYAL_POISON";
    // (relics, owner HP in, owner HP out, owner dead, enemies' HP out)
    let rows: [(&[&str], i64, i32, bool, i64); 5] = [
        // Won, the owner alive.
        (&[POPPER], 68, 68, false, -4),
        // Won, then the owner dead: the loss.
        (&[POPPER, ROYAL_POISON], 4, 0, true, -4),
        // Won, the owner left at 1.
        (&[POPPER, ROYAL_POISON], 5, 1, false, -4),
        // Controls on a live combat: the owner dies first and its Popper
        // never fires.
        (&[ROYAL_POISON, POPPER], 4, 0, true, 5),
        (&[ROYAL_POISON], 4, 0, true, 5),
    ];
    for (relics, hp, hp_after, dead, enemy_hp) in rows {
        let opening = open_with_enemies_at_five(relics, hp)
            .unwrap_or_else(|refusal| panic!("{relics:?} at {hp} opens: {refusal}"));
        assert_eq!(
            monster_hps(&opening.document),
            vec![Value::from(enemy_hp), Value::from(enemy_hp)],
            "{relics:?} at {hp}"
        );
        let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
            .expect("the over opening builds a catalog");
        let state = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
            .expect("the over opening loads");
        assert!(state.history.over, "{relics:?} at {hp}");
        assert_eq!(state.hp, hp_after, "{relics:?} at {hp}");
        assert_eq!(
            state.fanouts.player_hooks_deactivated(),
            dead,
            "{relics:?} at {hp}"
        );
        assert!(state.pending.is_none(), "{relics:?} at {hp}");
        let refusal = crate::engine::admit(&opening.document, &state, &catalog)
            .expect_err("an over opening is not a root");
        assert!(
            refusal.contains(crate::engine::admission::MissingCapability::AlreadyOver),
            "{relics:?} at {hp}: {refusal}"
        );
        assert!(
            !refusal
                .missing()
                .any(|item| item.to_string() == "actual player death hook state"),
            "{relics:?} at {hp}: {refusal}"
        );
    }
}

/// #4203: on v0.113.0 Ringing Triangle is a real `RetainHandPower` 1 applied
/// on room entry (`RingingTriangle/<AfterRoomEntered>d__4` `0x36eb18`
/// IL_002f-IL_0057), not a turn-one flush projection. The opening carries the
/// power, turn 1's hand is retained, and the power's own side-end tick
/// (`RetainHandPower/<AfterSideTurnEnd>d__5` `0x385178` IL_0033) leaves
/// nothing for turn 2. A second turn-one Retain Hand source (Equilibrium,
/// Salvo, Stable Serum, ...) stacks onto it to 2, so turn 2 retains too,
/// where the old projection flushed.
#[test]
fn ringing_triangle_opens_with_a_stacking_retain_hand_power() {
    use crate::ids::PowerId;
    let mut case = empty_belt_case();
    relic(
        &mut case,
        serde_json::json!({"floor_added_to_deck": 1, "id": "RELIC.RINGING_TRIANGLE"}),
    );
    let opening = open(&case).unwrap_or_else(|refusal| panic!("opens: {refusal}"));
    assert_eq!(
        opening.document.player.get("retain_hand"),
        Some(&Value::from(1))
    );
    let catalog = crate::boundary::HotBoundary::catalog_from_canonical(&opening.document)
        .expect("the opened document builds its catalog");
    let opened = crate::boundary::HotBoundary::from_canonical(&opening.document, &catalog)
        .expect("the opened document decodes");
    let hand = |state: &crate::hot::HotState| -> Vec<u32> {
        state
            .piles
            .get(crate::hot::PileId::Hand)
            .as_slice()
            .iter()
            .map(|card| card.uid)
            .collect()
    };
    let end_turn = |state: &crate::hot::HotState| {
        crate::engine::apply_action(state, &catalog, &crate::engine::Action::EndTurn)
            .expect("the turn ends")
            .state
    };
    let turn_one = hand(&opened);
    assert_eq!(turn_one.len(), 5);

    // The relic alone: turn 1 retains, turn 2 flushes.
    let second = end_turn(&opened);
    assert_eq!(second.turn, 2);
    assert_eq!(second.powers.value(PowerId::RetainHand), 0);
    assert!(turn_one.iter().all(|uid| hand(&second).contains(uid)));
    assert_eq!(hand(&second).len(), 10);
    // Flushed, so turn 3 is a fresh five drawn from the reshuffled discard.
    let third = end_turn(&second);
    assert_eq!(hand(&third).len(), 5);

    // A second turn-one source stacks to 2 through the same scalar write a
    // `PowerCmd.Apply<RetainHandPower>` takes, so turn 2 retains as well.
    let mut stacked = opened.clone();
    crate::engine::turn::prepare_after_side_turn_end_scalar_write(
        &mut stacked,
        PowerId::RetainHand,
        1,
        2,
    )
    .unwrap();
    stacked
        .powers
        .set(PowerId::RetainHand, crate::powers::SlotWire::Int, 2);
    let second = end_turn(&stacked);
    assert_eq!(second.powers.value(PowerId::RetainHand), 1);
    let turn_two = hand(&second);
    assert!(turn_one.iter().all(|uid| turn_two.contains(uid)));
    assert_eq!(turn_two.len(), 10);
    let third = end_turn(&second);
    assert_eq!(third.powers.value(PowerId::RetainHand), 0);
    assert_eq!(hand(&third), turn_two);
}

/// #4285: the Aeonglass Dominion's turn-one Wither enters the shuffled pile,
/// so the engine runs the fixup after it, except for the two owners that
/// keep the build-time fixup.
#[test]
fn the_aeonglass_dominion_defers_the_turn_one_fixup() {
    use super::aeonglass_dominion_defers_turn_one_fixup;
    use crate::dread::Dominion;
    use std::collections::BTreeSet;
    let none = BTreeSet::new();
    let ghost_seed: BTreeSet<&str> = ["RELIC.GHOST_SEED"].into_iter().collect();
    assert!(aeonglass_dominion_defers_turn_one_fixup(
        Some(Dominion::Aeonglass),
        &none,
        false
    ));
    assert!(!aeonglass_dominion_defers_turn_one_fixup(
        Some(Dominion::Aeonglass),
        &none,
        true
    ));
    assert!(!aeonglass_dominion_defers_turn_one_fixup(
        Some(Dominion::Aeonglass),
        &ghost_seed,
        false
    ));
    for other in [None, Some(Dominion::Kin), Some(Dominion::Insatiable)] {
        assert!(
            !aeonglass_dominion_defers_turn_one_fixup(other, &none, false),
            "{other:?}"
        );
    }
}

/// #4285: the Wither takes the first uid past the deck, ahead of every
/// relic row, and follows a charged Tea of Discourtesy's Dazed.
#[test]
fn the_aeonglass_dominion_wither_heads_the_pre_deal_walk() {
    use super::{PreDealSegment, aeonglass_dominion_pre_deal, pre_deal_walk};
    use crate::dread::Dominion;
    let wither = PreDealSegment::Draw {
        count: 1,
        id: "WITHER",
    };
    let relics = vec!["RELIC.NINJA_SCROLL".to_string()];
    let plain = pre_deal_walk(&relics, true, false);

    let mut walk = plain.clone();
    aeonglass_dominion_pre_deal(&mut walk, Some(Dominion::Aeonglass), false);
    assert_eq!(walk.segments.len(), plain.segments.len() + 1);
    assert_eq!(walk.segments[0], wither);
    assert_eq!(walk.segments[1..], plain.segments[..]);

    let tea = vec!["RELIC.TEA_OF_DISCOURTESY".to_string()];
    let charged = pre_deal_walk(&tea, true, true);
    let mut walk = charged.clone();
    aeonglass_dominion_pre_deal(&mut walk, Some(Dominion::Aeonglass), true);
    assert_eq!(walk.segments.last(), Some(&wither));
    assert_eq!(
        walk.segments[..charged.segments.len()],
        charged.segments[..]
    );

    for other in [None, Some(Dominion::Queen)] {
        let mut walk = plain.clone();
        aeonglass_dominion_pre_deal(&mut walk, other, false);
        assert_eq!(walk, plain, "{other:?}");
    }
}

/// #3891: Akabeko's turn-1 Vigor (+8) is no longer pre-seeded ahead of the
/// turn-1 walk; `pre_hook_document` leaves `vigor` unset and `build_opening`
/// applies it through `AfterSideTurnStart`.
#[test]
fn issue3891_akabeko_opens_vigor_through_after_side_turn_start_not_pre_hook() {
    let case = with_relic("RELIC.AKABEKO");
    let pre = build_pre_hook(&entry_facts(&case)).expect("the Akabeko pre-hook builds");
    assert_eq!(pre.document.player.get("vigor"), None);

    let opening = open(&case).expect("the Akabeko case opens");
    assert_eq!(opening.document.player.get("vigor"), Some(&Value::from(8)));
}

/// #2931: every remaining `CombatCardGeneration` and `CombatOrbGeneration`
/// consumer family refuses by `CombatStreamAbsent` when its stream is omitted
/// from the save rather than silently drawing from a counter-0 derived stream,
/// while a plain fight with no consumer still opens.
#[test]
fn issue2931_remaining_combat_stream_absent_gates_refuse_every_consumer_family() {
    let strip_stream = |case: &mut Value, stream: &str| {
        case["save"]["rng"]["rngs"]
            .as_object_mut()
            .expect("the save's streams are an object")
            .remove(stream);
    };

    // Control: a plain Ironclad fight with neither optional stream still opens.
    let mut plain = full_profile_case();
    strip_stream(&mut plain, "combat_card_generation");
    strip_stream(&mut plain, "combat_orbs");
    open(&plain).expect("a plain fight without generation/orb consumers opens");

    // 1. Direct random-orb cards (`CHAOS`, `TRASH_TO_TREASURE`) require `combat_orbs`.
    for card in ["CHAOS", "TRASH_TO_TREASURE"] {
        let mut case = owner_deck_with("CHARACTER.DEFECT", &[card]);
        strip_stream(&mut case, "combat_orbs");
        assert_eq!(
            open(&case).unwrap_err(),
            OpeningRefusal::CombatStreamAbsent {
                stream: "combat_orbs"
            },
            "{card}"
        );
    }

    // 2. Owner Power pools, Metamorphosis, Splash, Spectrum Shift require both
    // `combat_card_generation` and `combat_orbs`.
    for card in [
        "ABUNDANCE",
        "WHITE_NOISE",
        "METAMORPHOSIS",
        "SPLASH",
        "SPECTRUM_SHIFT",
    ] {
        for stream in ["combat_card_generation", "combat_orbs"] {
            let mut case = owner_deck_with("CHARACTER.IRONCLAD", &[card]);
            strip_stream(&mut case, stream);
            assert_eq!(
                open(&case).unwrap_err(),
                OpeningRefusal::CombatStreamAbsent { stream },
                "{card} missing {stream}"
            );
        }
    }

    // 3. Regent transitive pools (`DISCOVERY`, `JACK_OF_ALL_TRADES`,
    // `BUNDLE_OF_JOY`, `ENTROPY`) require both streams for Regent, while an
    // Ironclad `DISCOVERY` requires `combat_card_generation` only.
    for card in [
        "DISCOVERY",
        "JACK_OF_ALL_TRADES",
        "BUNDLE_OF_JOY",
        "ENTROPY",
    ] {
        for stream in ["combat_card_generation", "combat_orbs"] {
            let mut case = owner_deck_with("CHARACTER.REGENT", &[card]);
            strip_stream(&mut case, stream);
            assert_eq!(
                open(&case).unwrap_err(),
                OpeningRefusal::CombatStreamAbsent { stream },
                "Regent {card} missing {stream}"
            );
        }
    }
    let mut ironclad_discovery = owner_deck_with("CHARACTER.IRONCLAD", &["DISCOVERY"]);
    strip_stream(&mut ironclad_discovery, "combat_card_generation");
    assert_eq!(
        open(&ironclad_discovery).unwrap_err(),
        OpeningRefusal::CombatStreamAbsent {
            stream: "combat_card_generation"
        }
    );

    // 4. `DISTRACTION` and `BLOT_OUT_THE_SKY` require `combat_card_generation`.
    for (character, card) in [
        ("CHARACTER.SILENT", "DISTRACTION"),
        ("CHARACTER.FOOL", "BLOT_OUT_THE_SKY"),
    ] {
        let mut case = owner_deck_with(character, &[card]);
        strip_stream(&mut case, "combat_card_generation");
        assert_eq!(
            open(&case).unwrap_err(),
            OpeningRefusal::CombatStreamAbsent {
                stream: "combat_card_generation"
            },
            "{card}"
        );
    }

    // 5. Generation potions require both streams.
    for potion in ["POTION.ATTACK_POTION", "POTION.OROBIC_ACID"] {
        for stream in ["combat_card_generation", "combat_orbs"] {
            let mut case = owner_deck_with("CHARACTER.IRONCLAD", &[]);
            case["save"]["players"][0]["potions"] = Value::Array(vec![potion_row(potion, 0)]);
            strip_stream(&mut case, stream);
            assert_eq!(
                open(&case).unwrap_err(),
                OpeningRefusal::CombatStreamAbsent { stream },
                "{potion} missing {stream}"
            );
        }
    }

    // 6. Random-potion sources (`ALCHEMIZE`, `RELIC.DELICATE_FROND`,
    // `ENTROPIC_BREW`) require `combat_orbs`.
    let mut alchemize = owner_deck_with("CHARACTER.SILENT", &["ALCHEMIZE"]);
    strip_stream(&mut alchemize, "combat_orbs");
    assert_eq!(
        open(&alchemize).unwrap_err(),
        OpeningRefusal::CombatStreamAbsent {
            stream: "combat_orbs"
        }
    );
    let mut frond = frond_case(vec![]);
    strip_stream(&mut frond, "combat_orbs");
    assert_eq!(
        open(&frond).unwrap_err(),
        OpeningRefusal::CombatStreamAbsent {
            stream: "combat_orbs"
        }
    );
    let mut entropic = with_player_rng(owner_deck_with("CHARACTER.SILENT", &[]));
    entropic["save"]["players"][0]["potions"] =
        Value::Array(vec![potion_row("POTION.ENTROPIC_BREW", 0)]);
    strip_stream(&mut entropic, "combat_orbs");
    assert_eq!(
        open(&entropic).unwrap_err(),
        OpeningRefusal::CombatStreamAbsent {
            stream: "combat_orbs"
        }
    );

    // 7. Thieving Hopper encounter requires `combat_card_generation`.
    let mut hopper = full_profile_case();
    hopper["encounter_id"] = Value::from("ENCOUNTER.THIEVING_HOPPER_WEAK");
    strip_stream(&mut hopper, "combat_card_generation");
    assert_eq!(
        open(&hopper).unwrap_err(),
        OpeningRefusal::CombatStreamAbsent {
            stream: "combat_card_generation"
        }
    );
}

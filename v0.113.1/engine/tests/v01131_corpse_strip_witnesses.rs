//! What a player death removes from the corpse (#4513), read back from the
//! recordings.
//!
//! `tests/native/v01131_corpse_strip/*.native.json` were recorded on the
//! archived v0.113.1 `sts2.dll` (SHA-256 `a671e9ef…5cb5fb`) with the headless
//! harness and `tests/native/probe.py`. The README beside them says how. The
//! engine side is `damage::corpse_strip_tests`, and the IL record is on
//! `damage::strip_dead_player_powers_at_action_end`.
use serde_json::{Value, json};

fn recording(name: &str) -> Value {
    let path = format!(
        "{}/tests/native/v01131_corpse_strip/{name}.native.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let recorded: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(recorded["build"], "v0.113.1");
    assert_eq!(
        recorded["dll_sha256"],
        "a671e9efb86a7b80405133105665867b053c787670d475b4347cf5ccc15cb5fb"
    );
    recorded
}

/// `(label, hp, powers, over)` of every snapshot.
fn snaps(name: &str) -> Vec<(String, i64, Value, bool)> {
    let recorded = recording(name);
    recorded["runs"][0]["trace"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let snap = &entry["snap"];
            (
                entry["label"].as_str().unwrap().to_owned(),
                snap["hp"].as_i64().unwrap(),
                snap["powers"].clone(),
                snap["over"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn root_and_last(name: &str) -> [(i64, Value, bool); 2] {
    let all = snaps(name);
    let root = all.iter().find(|snap| snap.0 == "root").unwrap();
    let last = all.last().unwrap();
    [
        (root.1, root.2.clone(), root.3),
        (last.1, last.2.clone(), last.3),
    ]
}

/// Without Illusion's veto a death removes every power: buffs, debuffs and
/// Ritual, killed by the enemy turn.
#[test]
fn without_a_veto_the_corpse_has_no_power() {
    let [root, last] = root_and_last("v01131_corpse_strip_mixed");
    assert_eq!(
        root,
        (
            45,
            json!([
                ["DexterityPower", 2],
                ["FlexPotionPower", 3],
                ["FrailPower", 3],
                ["RitualPower", 2],
                ["StrengthPower", 8],
                ["VigorPower", 4],
                ["VulnerablePower", 3],
                ["WeakPower", 3]
            ]),
            false
        )
    );
    assert_eq!(last, (0, json!([]), true));
}

/// The temporary powers go too, killed inside the player's own turn
/// (Bloodletting at 2 HP), while Flex and Speed are still live.
#[test]
fn without_a_veto_the_temporary_powers_go_too() {
    let [root, last] = root_and_last("v01131_corpse_strip_temporary");
    assert_eq!(
        root,
        (
            2,
            json!([
                ["DexterityPower", 2],
                ["FlexPotionPower", 3],
                ["SpeedPotionPower", 2],
                ["StrengthPower", 8],
                ["WeakPower", 3]
            ]),
            false
        )
    );
    assert_eq!(last, (0, json!([]), true));
}

/// With the Parafright's Illusion on the roster the debuffs go and the
/// buffs stay. Flex has ended with the player's turn, and Ritual has added
/// its 2 (Strength 5 + 2).
#[test]
fn with_illusions_veto_the_buffs_stay_and_the_debuffs_go() {
    let [root, last] = root_and_last("v01131_corpse_strip_illusion");
    assert_eq!(root.0, 5);
    assert_eq!(
        last,
        (
            0,
            json!([
                ["DexterityPower", 2],
                ["RitualPower", 2],
                ["StrengthPower", 7],
                ["VigorPower", 4]
            ]),
            true
        )
    );
}

/// The engine end to end: an `EndTurn` whose turn-start walk kills the
/// player (`fixtures/ea6_reset_owner_*.json`, #2669) leaves the corpse these
/// recordings show. Without the Parafright every power goes. With it the
/// buffs stay and Weak goes. Both corpses read back through the boundary.
#[test]
fn an_action_that_kills_the_player_leaves_the_native_corpse() {
    use sts_sim::{boundary::HotBoundary, canonical::CanonicalStateV2, engine};
    for (fixture, veto) in [
        (
            include_str!("../fixtures/ea6_reset_owner_death.json"),
            false,
        ),
        (
            include_str!("../fixtures/ea6_reset_owner_illusion.json"),
            true,
        ),
    ] {
        let mut doc: CanonicalStateV2 = serde_json::from_str(fixture).unwrap();
        for (name, amount) in [("strength", 5), ("dexterity", 2), ("player_weak", 3)] {
            doc.player.insert(name.into(), json!(amount));
        }
        let catalog = HotBoundary::catalog_from_canonical(&doc).unwrap();
        let state = HotBoundary::from_canonical(&doc, &catalog).unwrap();
        engine::admit(&doc, &state, &catalog).unwrap();
        let next = engine::apply_action(&state, &catalog, &engine::Action::EndTurn)
            .unwrap()
            .state;
        assert!(next.history.over && next.hp == 0, "veto {veto}");
        let wire = HotBoundary::try_to_canonical(&next, &catalog).unwrap();
        let field = |name: &str| wire.player.get(name).cloned();
        let kept = |amount: i64| veto.then(|| json!(amount));
        assert_eq!(field("strength"), kept(5), "veto {veto}");
        assert_eq!(field("dexterity"), kept(2), "veto {veto}");
        assert_eq!(field("player_weak"), None, "veto {veto}");
        assert_eq!(field("lightning_rod"), kept(2), "veto {veto}");
        let rebuilt = HotBoundary::catalog_from_canonical(&wire).unwrap();
        let back = HotBoundary::from_canonical(&wire, &rebuilt).unwrap();
        assert_eq!(
            HotBoundary::try_to_canonical(&back, &rebuilt).unwrap(),
            wire
        );
    }
}

/// With the veto the temporary powers stay, with the Strength and Dexterity
/// they hold, and Weak goes.
#[test]
fn with_illusions_veto_the_temporary_powers_stay() {
    let [root, last] = root_and_last("v01131_corpse_strip_illusion_temporary");
    assert_eq!(root.0, 2);
    assert_eq!(
        last,
        (
            0,
            json!([
                ["DexterityPower", 2],
                ["FlexPotionPower", 3],
                ["SpeedPotionPower", 2],
                ["StrengthPower", 8]
            ]),
            true
        )
    );
}

/// Snecko Eye's Confused goes with the player (#4514). It is Type 2 and no
/// `ITemporaryPower`, so the death removes it with or without the
/// Parafright's Illusion on the roster, while Illusion's veto keeps the
/// Strength beside it. A Lizard Tail revive is no death, and the revived
/// player keeps Confused.
#[test]
fn a_dead_snecko_owner_loses_confused_and_a_revived_one_keeps_it() {
    let confused = || json!(["ConfusedPower", 1]);
    let [root, last] = root_and_last("v01131_snecko_corpse");
    assert_eq!(root, (2, json!([confused()]), false));
    assert_eq!(last, (0, json!([]), true));

    let recorded = recording("v01131_snecko_corpse_illusion");
    let root_snap = &recorded["runs"][0]["trace"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["label"] == "root")
        .unwrap()["snap"];
    assert!(
        root_snap["creatures"]
            .as_array()
            .unwrap()
            .iter()
            .any(|creature| creature["name"] == "PARAFRIGHT")
    );
    let [root, last] = root_and_last("v01131_snecko_corpse_illusion");
    assert_eq!(root, (2, json!([confused(), ["StrengthPower", 5]]), false));
    assert_eq!(last, (0, json!([["StrengthPower", 5]]), true));

    let [root, last] = root_and_last("v01131_snecko_lizard_revive");
    assert_eq!(root, (2, json!([confused()]), false));
    assert_eq!(last, (40, json!([confused()]), false));
}

/// The engine end to end (#4514): the `EndTurn` deaths above, with Snecko
/// Eye owned. The wire's `confused` is gone from both corpses, as the
/// recordings show, while the veto keeps Strength. Each corpse reads back
/// through the boundary.
#[test]
fn a_snecko_owner_killed_by_an_action_projects_no_confused() {
    use sts_sim::{
        boundary::{HotBoundary, relic_derived_player_scalars},
        canonical::CanonicalStateV2,
        engine,
    };
    for (fixture, veto) in [
        (
            include_str!("../fixtures/ea6_reset_owner_death.json"),
            false,
        ),
        (
            include_str!("../fixtures/ea6_reset_owner_illusion.json"),
            true,
        ),
    ] {
        let mut doc: CanonicalStateV2 = serde_json::from_str(fixture).unwrap();
        doc.player
            .get_mut("relics_entering")
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(json!("RELIC.SNECKO_EYE"));
        doc.player.insert("strength".into(), json!(5));
        let catalog = HotBoundary::catalog_from_canonical(&doc).unwrap();
        doc.player.extend(relic_derived_player_scalars(&catalog));
        assert_eq!(doc.player.get("confused"), Some(&json!(true)));
        let state = HotBoundary::from_canonical(&doc, &catalog).unwrap();
        engine::admit(&doc, &state, &catalog).unwrap();
        let next = engine::apply_action(&state, &catalog, &engine::Action::EndTurn)
            .unwrap()
            .state;
        assert!(next.history.over && next.hp == 0, "veto {veto}");
        let wire = HotBoundary::try_to_canonical(&next, &catalog).unwrap();
        assert_eq!(wire.player.get("confused"), None, "veto {veto}");
        assert_eq!(
            wire.player.get("strength").cloned(),
            veto.then(|| json!(5)),
            "veto {veto}"
        );
        let rebuilt = HotBoundary::catalog_from_canonical(&wire).unwrap();
        let back = HotBoundary::from_canonical(&wire, &rebuilt).unwrap();
        assert_eq!(
            HotBoundary::try_to_canonical(&back, &rebuilt).unwrap(),
            wire
        );
    }
}

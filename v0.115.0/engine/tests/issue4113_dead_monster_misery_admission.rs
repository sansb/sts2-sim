//! #4113 — a dead monster's unordered debuffs no longer refuse
//! "Misery power acquisition order" mid-fight.
//!
//! Both death cleanups reset a dying monster's acquisition ledger but keep
//! its `weak`/`vuln` scalars, so the engine projects such a corpse with two
//! debuffs and no `misery_debuff_order`. Admission validated every monster's
//! `Misery` snapshot whenever `Misery` was reachable, so re-admitting the
//! engine's own projection refused, although a dead monster is never
//! `Misery`'s source or recipient (`damage::misery_can_ever_read`).
//!
//! The fixture is the canonical document a harness search refused: a
//! synthetic Regent run (seed `T2Regent`, floor 7, Slithering Strangler) on
//! turn 2, after the Snapping Jaxfruit died carrying Weak 1 and Vulnerable 1.
//! `Misery` reaches the catalog through the run's generation pools, not the
//! deck.

use serde_json::json;
use sts_sim::boundary::HotBoundary;
use sts_sim::canonical::CanonicalStateV2;
use sts_sim::engine::{self, AdmissionRefusal, MissingCapability};
use sts_sim::search::{SearchParams, search_document};

const ENTRY: &str = include_str!("../fixtures/issue4113_dead_jaxfruit_beside_strangler.json");

fn entry() -> CanonicalStateV2 {
    let mut document: CanonicalStateV2 = serde_json::from_str(ENTRY).unwrap();
    // v0.114.0: a generatable Mythic Form makes The Tower reachable, which
    // reads `RunState.TotalFloor`; this harness document predates the field.
    // It is floor 7 (module doc), which a v0.114.0 opening would record.
    document
        .player
        .entry("total_floor".to_owned())
        .or_insert(json!(7));
    document
}

fn admit(document: &CanonicalStateV2) -> Result<(), AdmissionRefusal> {
    let catalog = HotBoundary::catalog_from_canonical(document).unwrap();
    let state = HotBoundary::from_canonical(document, &catalog).unwrap();
    engine::admit(document, &state, &catalog)
}

#[test]
fn the_refused_harness_state_admits_and_searches() {
    let document = entry();
    assert_eq!(document.monsters[0]["kind"], json!("SNAPPING_JAXFRUIT"));
    assert_eq!(document.monsters[0]["hp"], json!(-1));
    assert_eq!(document.monsters[0]["weak"], json!(1));
    assert_eq!(document.monsters[0]["vuln"], json!(1));
    assert!(!document.monsters[0].contains_key("misery_debuff_order"));
    assert_eq!(admit(&document), Ok(()));

    let mut params = SearchParams::new("uct", 3, 600.0);
    params.max_playouts = 200;
    let report = search_document(&document, &params).unwrap();
    assert!(
        report["best"].is_object(),
        "the search must reach an ended line: {report}"
    );
}

/// The gate is live in this very catalog: stand the Jaxfruit back up with
/// the same unordered pair and the root refuses under the #3311 label.
#[test]
fn the_same_residue_on_a_live_monster_still_refuses() {
    let mut document = entry();
    document.monsters[0].insert("hp".to_owned(), json!(10));
    let refusal = admit(&document).unwrap_err();
    assert!(
        refusal.contains(MissingCapability::ArgumentShape(
            "Misery power acquisition order"
        )),
        "{refusal:?}"
    );
}

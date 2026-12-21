//! The search's cancel epoch (#4077): CuckChair pre-searches the next fight
//! while the player is on the map and stops those searches the moment a room
//! is entered, so the fight's own search never queues behind them.

use std::path::PathBuf;
use std::time::{Duration, Instant};
use sts_sim::{
    canonical::CanonicalStateV2,
    search::{SearchParams, cancel_searches, search_document, search_epoch},
};

fn fixture(id: &str) -> CanonicalStateV2 {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../v0.111.0/eval/fights")
        .join(id)
        .join("entry.canonical.json");
    let mut document: CanonicalStateV2 =
        serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("parses");
    // v0.113.0 (#4181): a v0.111.0 capture, restamped to this crate's build.
    // The search runs from it as a root; it certifies nothing here.
    document.game_build = Some("v0.115.0".to_owned());
    document
}

/// A search that names the current epoch stops at the next cancel, long
/// before its budget, and says so; one that names none runs on, and its
/// report carries no `cancelled` key.
#[test]
fn a_cancel_stops_only_the_searches_that_named_the_epoch() {
    let document = fixture("fabfce8e9cef1e2e");
    let mut cancellable = SearchParams::new("uct", 1, 600.0);
    cancellable.cancel_epoch = Some(search_epoch());
    let canceller = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(200));
        cancel_searches();
    });
    let started = Instant::now();
    let report = search_document(&document, &cancellable).expect("searches");
    canceller.join().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the cancel stopped the search"
    );
    assert_eq!(report["cancelled"], true);
    assert!(report["playouts"].as_u64().unwrap() > 0);
    assert!(
        report["best"].is_object(),
        "a cancelled search still answers its best line"
    );

    // A stale epoch is already cancelled: the search stops before any playout.
    let mut stale = SearchParams::new("uct", 1, 600.0);
    stale.cancel_epoch = Some(search_epoch().wrapping_sub(1));
    let report = search_document(&document, &stale).expect("searches");
    assert_eq!(report["cancelled"], true);
    assert_eq!(report["playouts"], 0);

    // No epoch: a cancel in the middle changes nothing.
    let mut plain = SearchParams::new("uct", 1, 600.0);
    plain.max_playouts = 2_000;
    let canceller = std::thread::spawn(|| {
        for _ in 0..20 {
            cancel_searches();
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    let report = search_document(&document, &plain).expect("searches");
    canceller.join().unwrap();
    assert!(report.get("cancelled").is_none());
    assert_eq!(report["playouts"], 2_000);
}

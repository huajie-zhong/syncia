//! What `cargo test` and cargo-mutants run: every kept counterexample, then a small search.
use verify::{cases, explore::{explore, Theme}, guide::{search, How}, hunt::hunt};
#[test] fn kept_counterexamples() { assert!(cases::replay("cases")) }
#[test] fn random_runs() { let stop = std::sync::atomic::AtomicBool::new(false); if let Some((_, e, why)) = hunt("", 5, 60_000, 12, &stop).1 { panic!("{why}: {e:?}") } }
#[test] fn every_order() { for (t, d) in [(Theme::Restore, 6), (Theme::Records, 3), (Theme::Race, 3), (Theme::Power, 2)] { if let Some((e, why)) = explore("", t, d, 300_000).2 { panic!("{why}: {e:?}") } } }
#[test] fn guided() { let start = cases::all("cases"); for (h, seed) in [(How::Snapshot, 1), (How::Feedback, 2)] { if let Some((e, why)) = search(h, "", seed, std::time::Duration::from_secs(60), 12, &start, 25_000).2 { panic!("{why}: {e:?}") } } }

//! What `cargo test` and cargo-mutants run: every kept counterexample, then a small search.
use verify::{cases, events::Event::*, sim::*, explore::{explore, Theme}, guide::{search, How}, hunt::hunt, sweep::sweep};
#[test] fn kept_counterexamples() { assert!(cases::replay("cases")) }
#[test] fn random_runs() { let stop = std::sync::atomic::AtomicBool::new(false); if let Some((_, e, why)) = hunt("", 5, 60_000, 12, &stop).1 { panic!("{why}: {e:?}") } }
/// The same with one change per batch, so that a round has many.
#[test] fn narrow_batches() { let stop = std::sync::atomic::AtomicBool::new(false); if let Some((_, e, why)) = hunt("narrow", 6, 60_000, 12, &stop).1 { panic!("{why}: {e:?}") } }
#[test] fn asked_before_deleting() { let stop = std::sync::atomic::AtomicBool::new(false); if let Some((_, e, why)) = hunt("spare", 6, 60_000, 12, &stop).1 { panic!("{why}: {e:?}") } }
/// Where every deletion counts as many, each waits for a person, on whichever laptop it happened.
#[test] fn a_large_deletion_waits() { for l in 0..2 { let mut w = World::new("spare"); for e in [Save(l, 0, Act::Delete), Sync([None; 2]), Sync([None; 2])] { w.apply(e) } assert!(w.wrong.is_none() && w.cards()[0] && w.d[1 - l].live(0) != 0, "laptop {l}: {:?}", w.wrong) } }
/// For a change of the code that all the others let through (`changed` in the workflow): the same searches, twenty times as long.
#[test] #[ignore] fn long() {
    let stop = std::sync::atomic::AtomicBool::new(false);
    let found: Vec<_> = std::thread::scope(|s| [("", 11), ("", 12), ("narrow", 13), ("spare", 14)].map(|(bug, seed)| { let stop = &stop; s.spawn(move || hunt(bug, seed * 1_000_000_000, 1_500_000, 14, stop).1) }).into_iter().filter_map(|h| h.join().unwrap()).collect());
    if let Some((_, e, why)) = found.first() { panic!("{why}: {e:?}") }
}
#[test] fn every_order() { for (t, d) in [(Theme::Restore, 6), (Theme::Records, 3), (Theme::Race, 3), (Theme::Power, 2)] { if let Some((e, why)) = explore("", t, d, 300_000).2 { panic!("{why}: {e:?}") } } }
/// From cases that never change, so that a new one does not send it elsewhere: the long run on GitHub starts from all.
#[test] fn guided() { let start = cases::first("cases"); for (h, seed) in [(How::Snapshot, 1), (How::Feedback, 2)] { if let Some((e, why)) = search(h, "", seed, std::time::Duration::from_secs(60), 12, &start, 25_000).2 { panic!("{why}: {e:?}") } } }
/// Every single fault at every step, in every situation.
#[test] fn every_fault() { let r: Vec<_> = std::thread::scope(|s| (0..4).map(|i| s.spawn(move || sweep("", &[], i, 4).1)).collect::<Vec<_>>().into_iter().filter_map(|h| h.join().unwrap()).collect()); if let Some((e, why)) = r.first() { panic!("{why}: {e:?}") } }
/// A power cut alone, without anybody saving meanwhile, is repaired without a question, at every operation: also when the new file is damaged, as long as that can be seen.
#[test] fn a_cut_alone_asks_nothing() {
    let mut bad = vec![]; let mut n = 0;
    for act in [Act::New, Act::Delete] { for l in 0..2 { for files in if l == 0 { vec![1, 4] } else { vec![0, 1, 2, 3, 4, 5] } { for db in 0..4 { for torn in [false, true] { 'cut: for k in 0..70 {
        if torn && l == 0 { continue }      // the sender's own save was damaged before it was flushed: that must be asked
        let mut w = World::new(""); if torn { w.apply(Power(l, 1, 1, true)); w.apply(Sync([None; 2])) }      // the damage of the second cut can be seen
        for e in [Save(0, 0, act), Sync([Some((k, Fault::Power { l, files, db, torn })), None]), Sync([None; 2]), Sync([None; 2])].into_iter().enumerate() { w.apply(e.1); if e.0 == 1 && l == 0 && w.d[1].packs().is_empty() && text(w.d[0].row(0).here()) != w.d[0].live(0) { continue 'cut } }      // the power also took the record that Syncia had read this change, so it is doubted by design
        n += 1; if w.wrong.is_some() || w.cards() != [false; PATHS] || w.d[0].live(0) != w.d[1].live(0) || (act == Act::Delete) != (w.d[0].live(0) == 0) { bad.push(format!("{act:?} l{l} files {files} db {db} torn {torn} @{k}: {:?}", w.wrong)) }
    } } } } } }
    assert!(bad.is_empty(), "{} of {n}: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
}
/// The same if the power goes a second time, while recovery runs. It may only ask if the damaged file had just been taken out: that looks like a deletion.
#[test] fn a_second_cut_asks_nothing() {
    let mut bad = vec![]; let mut n = 0;
    for torn in [false, true] { for act in [Act::New, Act::Delete] { for k in 8..36 { for (files, db) in [(1, 1), (3, 1), (2, 2), (1, 0)] { for k2 in 0..36 { for again in [0, 1, 3, 4, 5] {
        let mut may = false; let mut w = World::new(""); if torn { w.apply(Power(1, 1, 1, true)); w.apply(Sync([None; 2])) }
        for e in [Save(0, 0, act), Sync([Some((k, Fault::Power { l: 1, files, db, torn })), None]), Sync([Some((k2, Fault::Power { l: 1, files: again, db: 1, torn: false })), None]), Sync([None; 2]), Sync([None; 2])].into_iter().enumerate() { w.apply(e.1); if e.0 == 2 { may = torn && w.d[1].live(0) == 0 } }
        n += 1; if w.wrong.is_some() || !(may && w.cards()[0]) && (w.cards() != [false; PATHS] || w.d[0].live(0) != w.d[1].live(0) || (act == Act::Delete) != (w.d[0].live(0) == 0)) { bad.push(format!("{act:?} torn {torn} files {files} db {db} @{k}, then files {again} @{k2}: {:?}", w.wrong)) }
    } } } } } }
    assert!(bad.is_empty(), "{} of {n}: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
}
/// Nothing is lost and nothing comes back in a world that may do anything but break the list; and each entry is needed.
#[test] fn hostile() {
    use verify::hostile::*; let mut n = 0;
    if let Some(f) = every("", "", 1, 0, 1, &mut n).or_else(|| some("", "", 1, 300_000, &mut n)) { panic!("{}: story {}, {:?}", f.why, f.story, f.choices) }
    // The other ones need more than two accidents at once: `verify hostile <name>` finds them in 20 s.
    for off in ["no-replace", "flushed-twice", "records-whole", "absent", "changed", "read-true", "damage", "crash-known", "message-true"] { assert!(every(off, "", 1, 0, 1, &mut n).or_else(|| some(off, "", 3, 200_000, &mut n)).is_some(), "{off} is not needed?") }
}

//! A second opinion: the same protocol searched by Proptest, whose runs look different from hunt.rs. `cargo run --release --example second -- <mistake|correct> [runs]`
use proptest::{prelude::*, test_runner::{Config, RngAlgorithm, TestRng, TestRunner}};
use std::time::Instant;
use verify::{events::{run, Event}, sim::*};
fn event() -> impl Strategy<Value = Event> {
    let act = || prop_oneof![Just(Act::New), Just(Act::First), Just(Act::Delete)]; let (l, p) = (|| 0..2usize, || 0..PATHS);
    let fault = move || (0..100u32, prop_oneof![Just(Fault::Cut), (l(), 0..4u8, 0..4u8, any::<bool>()).prop_map(|(l, files, db, torn)| Fault::Power { l, files, db, torn }), (l(), p(), act()).prop_map(|(l, p, act)| Fault::Save { l, p, act })]);
    prop_oneof![4 => (l(), p(), act()).prop_map(|(l, p, a)| Event::Save(l, p, a)), 4 => Just(Event::Sync([None; 2])), 2 => (fault(), proptest::option::of(fault())).prop_map(|(a, b)| Event::Sync([Some(a), b])), 1 => (l(), 0..8usize).prop_map(|(l, n)| Event::Restore(l, n)), 1 => l().prop_map(Event::LoseDb), 1 => l().prop_map(Event::Prune), 1 => (p(), l()).prop_map(|(p, l)| Event::Choose(p, l))]
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); let bug: &'static str = match a[1].as_str() { "correct" => "", m => Box::leak(m.to_string().into_boxed_str()) }; let n = a.get(2).map_or(1_000_000, |x| x.parse().unwrap()); let t = Instant::now();
    let mut r = TestRunner::new_with_rng(Config { cases: n, max_shrink_iters: 20_000, failure_persistence: None, ..Config::default() }, if a.len() > 3 { TestRng::from_seed(RngAlgorithm::ChaCha, &{ let mut s = [0; 32]; s[..8].copy_from_slice(&a[3].parse::<u64>().unwrap().to_le_bytes()); s }) } else { TestRng::deterministic_rng(RngAlgorithm::ChaCha) }); let count = std::cell::Cell::new(0);
    let x = r.run(&proptest::collection::vec(event(), 1..12), |e| { count.set(count.get() + 1); match run(bug, &e) { None => Ok(()), Some(w) => Err(TestCaseError::fail(w)) } });
    println!("{:14} proptest: {} runs, {:.1} s: {}", a[1], count.get(), t.elapsed().as_secs_f32(), x.as_ref().map_or_else(|e| format!("found, {e}").replace('\n', " "), |_| "nothing".into())); std::process::exit(x.is_err() as i32)
}

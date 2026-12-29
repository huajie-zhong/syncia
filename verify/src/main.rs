//! verify quick | deep [seconds] | mutants | hunt <mistake|correct> [seed] [runs] | explore <mistake|correct> [theme|each] [depth] [states] | replay <file|events> [mistake] | record <mistake> <seed>
use std::{fs, time::Instant};
use verify::{cases::{self, known}, events::Event, explore, hunt, mutations, sim::World};
fn text(e: &[Event], sep: &str) -> String { e.iter().map(|e| e.to_string()).collect::<Vec<_>>().join(sep) }
fn keep(e: &[Event], why: &str, bug: &str) -> String { let name = if bug.is_empty() { "correct" } else { bug }; let mut n = 1; let f = loop { let f = format!("cases/{name}-{n}.txt"); if !std::path::Path::new(&f).exists() { break f } n += 1 }; fs::write(&f, format!("# mistake: {name}\n# {why}\n{}\n", text(e, "\n"))).unwrap(); f }
/// One seed range per thread. Prints and keeps what it finds.
fn random(bug: &'static str, seed: u64, runs: u64, threads: u64) -> bool {
    let t = Instant::now(); let stop = &std::sync::atomic::AtomicBool::new(false); let r: Vec<_> = std::thread::scope(|s| (0..threads).map(|i| s.spawn(move || hunt::hunt(bug, seed + i * runs / threads, runs / threads, 12, stop))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
    let name = if bug.is_empty() { "correct" } else { bug };
    match r.into_iter().filter_map(|(n, r)| r.map(|r| (n, r))).min_by_key(|x| x.0) { None => { println!("{name:16} random: nothing in {runs} runs, {:.1} s", t.elapsed().as_secs_f32()); false }
        Some((n, (e, s, why))) => { println!("{name:16} random: found in run {n} of a thread, {:.2} s, {} events made {}: {why}\n                 {}", t.elapsed().as_secs_f32(), e.len(), s.len(), text(&s, ", ")); if bug.is_empty() { println!("                 kept as {}", keep(&s, &why, bug)) } true } }
}
fn every(bug: &'static str, only: &str, depth: Option<usize>, most: usize) -> bool {
    let mut found = false; for t in explore::THEMES { if only != "each" && only != t.0 { continue }
        let s = Instant::now(); let (n, d, r) = explore::explore(bug, t.1, depth.unwrap_or(t.2), most); let name = if bug.is_empty() { "correct" } else { bug };
        match r { None => println!("{name:16} every order, {:12} nothing up to {d} events, {n} states, {:.1} s", t.0, s.elapsed().as_secs_f32()), Some((e, why)) => { found = true; println!("{name:16} every order, {:12} found, {} events, {n} states, {:.1} s: {why}\n                 {}", t.0, e.len(), s.elapsed().as_secs_f32(), text(&e, ", ")); if bug.is_empty() { println!("                 kept as {}", keep(&e, &why, bug)) } else { return true } } } }
    found
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); let num = |i: usize| a.get(i).and_then(|x| x.parse::<u64>().ok()); let threads = std::thread::available_parallelism().map_or(4, |n| n.get()) as u64;
    let ok = match a.get(1).map_or("", |s| s.as_str()) {
        "quick" => cases::replay("cases") & !random("", 1, 1_000_000, threads) & !every("", "race", None, 1_000_000) & !every("", "restore", Some(7), 1_000_000),
        "deep" => { let end = num(2).unwrap_or(600); let t = Instant::now(); let mut ok = cases::replay("cases") & !every("", "each", None, 3_000_000); let mut seed = num(3).unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()) << 24; println!("first seed {seed}"); while ok && t.elapsed().as_secs() < end { ok &= !random("", seed, 4_000_000, threads); seed += 4_000_000 } ok }
        "mutants" => { let mut left = vec![]; for (m, what) in mutations::ALL { if !(random(m, 1, num(2).unwrap_or(1_500_000), threads) || every(m, "each", None, 1_500_000)) { left.push((m, what)) } } println!("{} of {} mistakes found. Not found: {left:?}", mutations::ALL.len() - left.len(), mutations::ALL.len()); left.iter().all(|m| mutations::SURVIVE.iter().any(|x| x.0 == *m.0)) }
        "hunt" => !random(known(&a[2]), num(3).unwrap_or(1), num(4).unwrap_or(1_000_000), threads),
        "explore" => !every(known(&a[2]), a.get(3).map_or("each", |s| s), num(4).map(|n| n as usize), num(5).unwrap_or(2_000_000) as usize),
        "record" => { let bug = known(&a[2]); let (_, r) = hunt::hunt(bug, num(3).unwrap_or(1), num(4).unwrap_or(3_000_000), 12, &std::sync::atomic::AtomicBool::new(false)); if let Some((_, e, why)) = r { println!("{}", keep(&e, &why, bug)) } true }
        "replay" => { let text = fs::read_to_string(&a[2]).unwrap_or_else(|_| a[2].replace(", ", "\n")); let mut w = World::new(known(a.get(3).map_or("correct", |s| s)));
            for l in text.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) { w.apply(l.parse().unwrap()); println!("{l:44} files {:?} cards {:?} {}", [0, 1].map(|l| [0, 1].map(|p| w.d[l].live(p))), w.cards(), w.wrong.clone().unwrap_or_default()) }
            for l in 0..2 { println!("{l}: {:?}", w.d[l].db()) } println!("{}", w.oracle.show()); let r = w.finish(); println!("end: {r:?}"); r.is_none() }
        _ => { println!("quick | deep [seconds] [seed] | mutants [runs] | hunt <mistake|correct> [seed] [runs] | explore <mistake|correct> [theme|each] [depth] [states] | replay <file|events> [mistake] | record <mistake> [seed]"); false }
    };
    std::process::exit(!ok as i32)
}

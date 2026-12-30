//! verify quick | deep [seconds] | mutants | hunt <mistake|correct> [seed] [runs] | explore <mistake|correct> [theme|each] [depth] [states] | replay <file|events> [mistake] | record <mistake> <seed>
use std::{fs, time::Instant};
use verify::{cases::{self, known}, events::Event, explore, hunt, guide, pairs, sweep, follow, mutations, sim::World};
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
/// Every earlier state of one laptop with every earlier state of the other.
fn pairs(bug: &'static str, seed: u64, secs: u64, threads: u64) -> bool {
    let t = Instant::now(); let stop = &std::sync::atomic::AtomicBool::new(false); let end = std::time::Duration::from_secs(secs); let r: Vec<_> = std::thread::scope(|s| (0..threads).map(|i| s.spawn(move || pairs::search(bug, (seed << 32) + (i << 28), 12, end, stop))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
    let name = if bug.is_empty() { "correct" } else { bug }; let (n, p) = r.iter().fold((0, 0), |a, x| (a.0 + x.0, a.1 + x.1)); let s = t.elapsed().as_secs_f32();
    match r.into_iter().find_map(|x| x.2) { None => { println!("{name:16} every pair of earlier states: nothing in {n} runs, {p} pairs, {s:.1} s"); false }
        Some((e, why)) => { println!("{name:16} every pair of earlier states: found, {n} runs, {p} pairs, {s:.1} s, {} events: {why}\n                 {}", e.len(), text(&e, ", ")); if bug.is_empty() { println!("                 kept as {}", keep(&e, &why, bug)) } true } }
}
/// Every single fault at every step, with each continuation.
fn sweeps(bug: &'static str, threads: u64) -> Option<Vec<Event>> {
    let t = Instant::now(); let mut n = 0; for after in sweep::afters() { let r: Vec<_> = std::thread::scope(|s| { let after = &after; (0..threads as usize).map(|i| s.spawn(move || sweep::sweep(bug, after, i, threads as usize))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect() });
        n += r.iter().map(|x| x.0).sum::<u64>(); if let Some((e, why)) = r.into_iter().find_map(|x| x.1) { let (e, why) = hunt::small(bug, &e, &why); println!("{bug:14} sweep: {:.1} s, {} events: {why}\n               {}", t.elapsed().as_secs_f32(), e.len(), text(&e, ", ")); return Some(e) } }
    println!("{bug:14} sweep: nothing in {n} runs, {:.1} s", t.elapsed().as_secs_f32()); None
}
/// Both guided searches on one mistake until one of them finds it.
fn find(bug: &'static str, secs: u64, threads: u64, save: bool) -> Option<Vec<Event>> {
    let t = Instant::now(); let start = &cases::all("cases"); let mut round = 0; while t.elapsed().as_secs() < secs { round += 1; let step = std::time::Duration::from_millis(if round < 4 { 300 } else { 5000 });
        let r: Vec<_> = std::thread::scope(|s| (0..threads).map(|i| s.spawn(move || guide::search(if i % 2 == 0 { guide::How::Snapshot } else { guide::How::Feedback }, bug, round * 100 + i, step, 12, if round % 2 == 0 { start } else { &[] }, u64::MAX).2)).collect::<Vec<_>>().into_iter().filter_map(|h| h.join().unwrap()).collect());
        if let Some((e, why)) = r.into_iter().next() { let (e, why) = hunt::small(bug, &e, &why); println!("{bug:14} found, {:.1} s, {} events: {why}\n               {}", t.elapsed().as_secs_f32(), e.len(), text(&e, ", ")); if save { println!("{}", keep(&e, &why, bug)) } return Some(e) } }
    println!("{bug:14} not found in {secs} s"); None
}
/// The same mistakes for every search, one thread each, equal time. `list`: tuning, heldout, or names with commas.
fn bench(list: &str, secs: u64, seeds: u64, threads: u64) -> bool {
    let bugs: Vec<&'static str> = match list { "tuning" => mutations::ALL.iter().step_by(3).map(|m| m.0).collect(), "heldout" => mutations::ALL.iter().enumerate().filter(|x| x.0 % 3 != 0).map(|m| m.1.0).collect(), l => l.split(',').map(known).collect() };
    let jobs: Vec<_> = bugs.iter().flat_map(|&b| (0..seeds).flat_map(move |s| guide::HOWS.map(|h| (b, s, h.1)))).collect(); let next = std::sync::atomic::AtomicUsize::new(0); let done = std::sync::Mutex::new(vec![]); let end = std::time::Duration::from_secs(secs);
    std::thread::scope(|s| for _ in 0..threads { s.spawn(|| loop { let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed); let Some(&(b, seed, h)) = jobs.get(i) else { break }; let (_, t, r) = guide::search(h, b, 1000 + seed, end, 12, &[], u64::MAX); done.lock().unwrap().push((b, h, r.map(|_| t.as_secs_f32()))) }); });
    let done = done.into_inner().unwrap(); println!("{:14} {}", "", guide::HOWS.map(|h| format!("{:>16}", h.0)).join("")); let mut all = [0; 4]; let mut par = [0f32; 4];
    for b in &bugs { let row: Vec<String> = guide::HOWS.iter().enumerate().map(|(i, h)| { let mut t: Vec<f32> = done.iter().filter(|d| d.0 == *b && d.1 == h.1).map(|d| d.2.unwrap_or(f32::INFINITY)).collect(); t.sort_by(f32::total_cmp); let n = t.iter().filter(|x| x.is_finite()).count(); all[i] += n; par[i] += t.iter().map(|x| x.min(secs as f32)).sum::<f32>(); let m = t[t.len() / 2]; format!("{:>16}", format!("{n}/{} {}", t.len(), if m.is_finite() { format!("{m:.2} s") } else { "-".into() })) }).collect(); println!("{b:14} {}", row.join("")) }
    println!("{:14} {}", "found", all.map(|n| format!("{:>16}", format!("{n}/{}", bugs.len() as u64 * seeds))).join("")); println!("{:14} {}", "time used", par.map(|t| format!("{:>16}", format!("{t:.0} s"))).join("")); true
}
fn main() {
    let a: Vec<String> = std::env::args().collect(); let num = |i: usize| a.get(i).and_then(|x| x.parse::<u64>().ok()); let threads = std::thread::available_parallelism().map_or(4, |n| n.get()) as u64;
    let ok = match a.get(1).map_or("", |s| s.as_str()) {
        "quick" => cases::replay("cases") & !random("", 1, 1_000_000, threads) & !every("", "race", None, 1_000_000) & !every("", "restore", Some(7), 1_000_000),
        "deep" => { let end = num(2).unwrap_or(600); let t = Instant::now(); let mut ok = cases::replay("cases") & !every("", "each", None, 3_000_000); let mut seed = num(3).unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()) << 24; println!("first seed {seed}"); while ok && t.elapsed().as_secs() < end { ok &= !random("", seed, 4_000_000, threads); seed += 4_000_000 } ok }
        "mutants" => { let (mut left, secs) = (vec![], num(2).unwrap_or(20)); for (m, _) in mutations::ALL { if find(m, secs, threads, false).is_none() { left.push(*m) } } println!("{} of {} mistakes found. Not found: {left:?}", mutations::ALL.len() - left.len(), mutations::ALL.len()); left.iter().all(|m| mutations::SURVIVE.iter().any(|x| x.0 == *m)) }
        "refit" => { for f in &a[2..] { let s = fs::read_to_string(f).unwrap(); let bug = known(s.lines().next().unwrap().trim_start_matches("# mistake: ").trim()); let e: Vec<Event> = s.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| l.parse().unwrap()).collect(); let t = Instant::now();
            let r: Vec<_> = std::thread::scope(|s| { let e = &e; (0..threads as usize).map(|i| s.spawn(move || cases::refit(bug, e, i, threads as usize))).collect::<Vec<_>>().into_iter().filter_map(|h| h.join().unwrap()).collect() });
            match r.first() { Some(e) => { let why = verify::events::run(bug, e).unwrap(); let (e, why) = hunt::small(bug, e, &why); fs::write(f, format!("# mistake: {bug}\n# {why}\n{}\n", text(&e, "\n"))).unwrap(); println!("{f}: {} ({:.1} s)", text(&e, ", "), t.elapsed().as_secs_f32()) } None => println!("{f}: not again ({:.1} s)", t.elapsed().as_secs_f32()) } } true }
        "sweep" => { let mut ok = true; for m in a.get(2).map_or("correct", |s| s).split(',') { let bug = known(m); if sweeps(bug, threads).is_some() { ok = bug != "" } else if bug != "" { ok = false } } ok }
        // Every different step of the core, for tla/steps.py: follow <mistake|correct> [seed] [runs]
        "follow" => { let bug = known(a.get(2).map_or("correct", |s| s)); let (seed, runs) = (num(3).unwrap_or(1), num(4).unwrap_or(1_000_000)); let after = &sweep::afters();
            let all: Vec<_> = std::thread::scope(|s| (0..threads).map(|i| s.spawn(move || { let one = |e: &[Event]| { follow::follow(bug, &follow::proved(e)) };
                for e in &cases::all("cases") { one(e) } if runs > 0 { for a in after.iter().skip(seed as usize % 3).step_by(3) { sweep::each(a, i as usize, threads as usize, &mut |e| one(e)) } }
                for n in (i..runs).step_by(threads as usize) { one(&hunt::random(&mut hunt::Rng::new(seed + n), 12)) } follow::take() })).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
            let mut lines = std::collections::BTreeMap::new(); let mut n = 0; for (l, k) in all { n += k; for (l, e) in l { let old = lines.entry(l).or_insert_with(|| e.clone()); if e.len() < old.len() { *old = e } } }
            eprintln!("{n} steps, {} different", lines.len()); for (l, e) in lines { println!("{l} # {e}") } true }
        // hostile <guarantees that are not trusted, with +, or -> [mistake] [choices, all of them] [random runs] [seed]
        "hostile" => { let off: &'static str = Box::leak(a[2].clone().into_boxed_str()); let bug = known(a.get(3).map_or("correct", |s| s)); let (most, runs, seed) = (num(4).unwrap_or(2) as usize, num(5).unwrap_or(1_000_000), num(6).unwrap_or(1)); let t = Instant::now();
            if let Some(s) = a.get(7) { let c: Vec<(u32, u32)> = a[8..].iter().map(|x| { let (a, b) = x.split_once(':').unwrap(); (a.parse().unwrap(), b.parse().unwrap()) }).collect(); verify::hostile::show(off, bug, s, c); return }
            let r: Vec<_> = std::thread::scope(|s| (0..threads).map(|i| s.spawn(move || { let mut n = 0; let r = verify::hostile::every(off, bug, most, i as usize, threads as usize, &mut n).or_else(|| verify::hostile::some(off, bug, seed * 1000 + i, runs / threads, &mut n)); (n, r) })).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
            println!("not trusted: {off}; mistake: {}; {} runs, {:.1} s", if bug.is_empty() { "none" } else { bug }, r.iter().map(|x| x.0).sum::<u64>(), t.elapsed().as_secs_f32()); let f = r.into_iter().filter_map(|x| x.1).min_by_key(|f| f.choices.len());
            if let Some(f) = &f { println!("  {}\n  story {}: {}\n  again: {}", f.why, f.story, f.choices.iter().map(|c| c.2.as_str()).collect::<Vec<_>>().join(", "), f.choices.iter().map(|c| format!("{}:{}", c.0, c.1)).collect::<Vec<_>>().join(" ")) } f.is_none() }
        "find" => { for m in a[2].split(',') { find(known(m), num(3).unwrap_or(20), threads, true); } true }
        "hunt" => !random(known(&a[2]), num(3).unwrap_or(1), num(4).unwrap_or(1_000_000), threads),
        "explore" => !every(known(&a[2]), a.get(3).map_or("each", |s| s), num(4).map(|n| n as usize), num(5).unwrap_or(2_000_000) as usize),
        "effective" => { for (name, aim) in [("swarm", false), ("aimed", true)] { println!("{name:8} {:26} {:>9} {:>9} {:>9}", "", "planned", "happened", "changed"); for (k, n) in guide::effective(aim, 1, num(2).unwrap_or(200_000), 12) { println!("{:8} {k:26} {:9} {:8.0}% {:8.0}%", "", n[0], 100.0 * n[1] as f64 / n[0].max(1) as f64, 100.0 * n[2] as f64 / n[0].max(1) as f64) } } true }
        "bench" => bench(&a[2], num(3).unwrap_or(10), num(4).unwrap_or(5), threads),
        // closed <what may happen> [mistake] [states, at most] [events in each round, at most]
        "closed" => { let t = Instant::now(); let mut may = verify::closed::kind(&a[2]); may.each = num(5).unwrap_or(1) as u8; may.follow = std::env::var("STEPS").is_ok(); may.gap = std::env::var("GAP").map_or(0, |s| s.parse().unwrap()); if let Ok(s) = std::env::var("SAVES") { may.save = [s.contains('0'), s.contains('1')] } may.others = std::env::var("OTHERS").is_ok(); may.forget = std::env::var("FORGET").is_ok(); if let Ok(s) = std::env::var("OPEN") { may.open = [s.contains('0'), s.contains('1')] } let side = |s: &str| std::env::var(s).ok().map(|s| s.parse().unwrap()); (may.old, may.lose) = (side("OLD"), side("LOSE")); may.answer = std::env::var("NOANSWER").is_err(); let (r, states, tried) = verify::closed::close(known(a.get(3).map_or("correct", |s| s)), may, num(4).unwrap_or(1_000_000_000) as usize, threads as usize);
            let how = format!("{states} states, {tried} steps, {:.1} s", t.elapsed().as_secs_f32()); match r { Ok(true) => { println!("nothing new comes any more: {how}"); true } Ok(false) => { println!("not finished: {how}"); false } Err(f) => { println!("{}: {how}", f.why); for s in f.steps { println!("  {s}") } false } } }
        // any <same|other|answers|starts|lands> [mistake]: every step of the core from any records that there can be, whatever faults led there
        "any" => { let t = Instant::now(); let (n, tried, lines, bad) = verify::closed::any::part(&a[2], known(a.get(3).map_or("correct", |s| s)), threads as usize); for l in &lines { println!("{l}") }
            println!("{n} cases, {tried} steps, {} different, {:.1} s", lines.len(), t.elapsed().as_secs_f32()); if let Some(b) = &bad { println!("{b}") } bad.is_none() }
        "guided" => { let end = num(3).unwrap_or(60); let seed = num(4).unwrap_or(1); let how = guide::HOWS.iter().find(|h| h.0 == a[2]).expect("swarm, aimed, feedback or snapshot").1; let start = &if num(5) == Some(0) { vec![] } else { cases::all("cases") }; let t = Instant::now();
            let r: Vec<_> = std::thread::scope(|s| (0..threads).map(|i| s.spawn(move || guide::search(how, "", seed * 100 + i, std::time::Duration::from_secs(end), 12, start, u64::MAX))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect()); println!("{} runs, {:.0} s", r.iter().map(|x| x.0).sum::<u64>(), t.elapsed().as_secs_f32());
            for (_, d, x) in &r { if let Some((e, why)) = x { let (s, why) = hunt::small("", e, why); println!("{:.1} s, {} events made {}: {why}\n                 {}\n                 kept as {}", d.as_secs_f32(), e.len(), s.len(), text(&s, ", "), keep(&s, &why, "")) } } r.iter().all(|x| x.2.is_none()) }
        "pairs" => { let mut ok = true; for m in a.get(2).map_or("correct", |s| s).split(',') { let bug = known(m); ok &= pairs(bug, num(4).unwrap_or(1), num(3).unwrap_or(60), threads) != bug.is_empty() } ok }
        "record" => { let bug = known(&a[2]); let (_, r) = hunt::hunt(bug, num(3).unwrap_or(1), num(4).unwrap_or(3_000_000), 12, &std::sync::atomic::AtomicBool::new(false)); if let Some((_, e, why)) = r { println!("{}", keep(&e, &why, bug)) } true }
        "replay" => { let text = fs::read_to_string(&a[2]).unwrap_or_else(|_| a[2].replace(", ", "\n")); let mut w = World::new(known(a.get(3).map_or("correct", |s| s))); w.trace = std::env::var("TRACE").is_ok();
            for l in text.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) { w.apply(l.parse().unwrap()); println!("{l:44} files {:?} cards {:?} {}", [0, 1].map(|l| [0, 1].map(|p| w.d[l].live(p))), w.cards(), w.wrong.clone().unwrap_or_default()) }
            for l in 0..2 { println!("{l}: {:?}", w.d[l].db()) } println!("{}", w.oracle.show()); let r = w.finish(); println!("end: {r:?}"); r.is_none() }
        _ => { println!("quick | deep [seconds] [seed] | mutants [runs] | hunt <mistake|correct> [seed] [runs] | explore <mistake|correct> [theme|each] [depth] [states] | replay <file|events> [mistake] | record <mistake> [seed]"); false }
    };
    std::process::exit(!ok as i32)
}

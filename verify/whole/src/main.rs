//! `whole random SECONDS [SEED]`: random cases on all processors; what it finds goes to the folder for temporary files.
//! `whole find SECONDS`: until the first one.
//! `whole cases`: all kept ones. `whole case FILE`: one, step by step; with TALK=1 also the messages, with CALLS=1 every call.
mod judge;
mod program;
mod search;
mod world;
use std::{collections::BTreeMap, sync::{atomic::{AtomicU64, Ordering}, Mutex}, time::{Duration, Instant}};
#[global_allocator] static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::panic::set_hook(Box::new(|p| if std::env::var("CALLS").is_ok() || p.location().is_none_or(|l| !l.file().contains("local/src")) { println!("{p}") }));
    let bad = match args.iter().map(|s| s.as_str()).collect::<Vec<_>>()[..] {
        ["find", seconds] => random(seconds.parse().unwrap(), 7, 1),
        ["random", seconds] => random(seconds.parse().unwrap(), 0, u32::MAX),
        ["random", seconds, seed] => random(seconds.parse().unwrap(), seed.parse().unwrap(), u32::MAX),
        ["cases"] => {
            let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/cases");
            let (mut n, mut bad) = (0, 0);
            for f in std::fs::read_dir(dir).unwrap() { let f = f.unwrap().path(); n += 1; if let Err(e) = search::attempt(&read(&f)) { println!("{}: {e}", f.display()); bad += 1 } }
            println!("{n} kept cases, {bad} go wrong");
            (bad > 0) as i32
        }
        ["case", file] => { let case = read(file.as_ref()); println!("{:?}", case.windows.map(|w| if w { "Windows" } else { "Linux" })); match world::run(&case, true) { Ok(o) => { println!("ok: {} calls, {} s", o.calls, o.seconds); 0 } Err(e) => { println!("{e}"); 1 } } }
        _ => { println!("random SECONDS [SEED] | cases | case FILE"); 2 }
    };
    std::process::exit(bad)
}
fn read(at: &std::path::Path) -> world::Case { ron::from_str(Box::leak(std::fs::read_to_string(at).unwrap().into_boxed_str())).unwrap() }
/// Stops after `most` findings.
fn random(seconds: u64, first: u64, most: u32) -> i32 {
    let (next, start, found) = (AtomicU64::new(first << 32), Instant::now(), Mutex::new(BTreeMap::<String, u32>::new()));
    std::thread::scope(|s| for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) { s.spawn(|| while start.elapsed() < Duration::from_secs(seconds) && found.lock().unwrap().values().sum::<u32>() < most {
        let seed = next.fetch_add(1, Ordering::Relaxed);
        let case = search::random(seed);
        let Err(e) = search::attempt(&case) else { continue };
        let kind = search::kind(&e).to_string();
        let n = { let mut f = found.lock().unwrap(); let n = f.entry(kind.clone()).or_default(); *n += 1; *n };
        if n > 2 { continue }
        let (case, e) = search::small(case, &e);
        let name = std::env::temp_dir().join(format!("whole-{first}-{kind}-{n}.ron")).display().to_string();
        std::fs::write(&name, ron::to_string(&case).unwrap()).unwrap();
        println!("{name}: {e}\n  {:?}", case.windows);
        for (n, op) in &case.steps { println!("  {} {op:?}", if *n == u32::MAX { "quiet".into() } else { n.to_string() }) }
    }); });
    let found = found.into_inner().unwrap();
    println!("{} cases, {found:?}", next.load(Ordering::Relaxed) - (first << 32));
    !found.is_empty() as i32
}

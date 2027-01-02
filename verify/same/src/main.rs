//! The same random steps on the file system of this computer and on the simulated one. Every answer must be the same:
//! the error, the content, the name of an open file, and all that is in the folder afterwards. A difference is a
//! mistake in the simulator. On Linux: `same SECONDS [SEED]`.
use std::{path::{Path, PathBuf}, time::{Duration, Instant}};

#[derive(Clone, Debug)]
enum Step {
    Open { slot: usize, name: &'static str, access: u32, share: u32, kind: usize },
    Close(usize),
    Write(usize, u8),
    Read(usize),
    Len(usize, u64),
    NameOf(usize),
    /// Takes the place of a file that is there, or not.
    Rename(&'static str, &'static str, bool),
    Remove(&'static str),
    RemoveDir(&'static str),
    CreateDir(&'static str),
    Lease(usize),
}
const NAMES: &[&str] = &["a", "b", "A", "d", "d/a", "d/b", "d/e", "d/e/a", "c.TXT"];

struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ z >> 31) % n as u64) as usize
    }
}
fn steps(seed: u64, n: usize) -> Vec<Step> {
    let mut d = Dice(seed);
    (0..n).map(|_| {
        let (slot, name, to) = (d.roll(3), NAMES[d.roll(NAMES.len())], NAMES[d.roll(NAMES.len())]);
        match d.roll(20) {
            0..=4 => Step::Open { slot, name, access: d.roll(8) as u32, share: [7, 7, 3, 1, 0, 5][d.roll(6)], kind: d.roll(4) },
            5..=6 => Step::Close(slot),
            7..=8 => Step::Write(slot, b'a' + d.roll(26) as u8),
            9 => Step::Read(slot),
            10 => Step::Len(slot, d.roll(6) as u64),
            11 => Step::NameOf(slot),
            12..=13 => Step::Rename(name, to, false),
            14..=15 => Step::Rename(name, to, true),
            16 => Step::Remove(name),
            17 => Step::RemoveDir(name),
            18 => Step::CreateDir(name),
            _ => Step::Lease(slot),
        }
    }).collect()
}
fn error(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(n) => format!("error {n}"),
        None => format!("error {:?}", e.kind()),
    }
}
fn told<T>(r: std::io::Result<T>, show: impl FnOnce(T) -> String) -> String {
    r.map_or_else(|e| error(&e), show)
}

/// What is written the same on both systems. Built once for each of them, real and simulated.
macro_rules! system { ($name:ident, $fs:path, $calls:ident, $watch:path) => { mod $name {
    use super::{$calls::*, *};
    use $fs as fs;
    use std::io::{Read, Write};

    /// All that is in the folder.
    fn list(top: &Path, at: &Path, out: &mut Vec<String>) {
        let Ok(all) = fs::read_dir(at) else { return };
        let mut all: Vec<PathBuf> = all.map(|e| e.unwrap().path()).collect();
        all.sort();
        for p in all {
            let name = p.to_string_lossy().replace('\\', "/")[top.to_string_lossy().len() + 1..].to_string();
            match fs::symlink_metadata(&p) {
                Ok(m) if m.is_dir() => { out.push(format!("{name}/")); list(top, &p, out) }
                Ok(m) => out.push(format!("{name} {} {}", m.len(), told(fs::read(&p), |b| format!("{:?}", String::from_utf8_lossy(&b))))),
                Err(e) => out.push(format!("{name} {}", error(&e))),
            }
        }
    }
    /// `before` is called with the number of each step.
    pub fn run(top: &Path, steps: &[Step], before: impl Fn(usize)) -> Vec<String> {
        let mut slots: [Option<fs::File>; 3] = [None, None, None];
        let mut log = vec![];
        let watch = <$watch>::new(top, || ()).ok().unwrap();
        for (i, step) in steps.iter().enumerate() {
            before(i);
            let mut answer = match *step {
                Step::Open { slot, name, access, share, kind } => { slots[slot] = None; told(open(&top.join(name), access, share, kind), |f| { slots[slot] = Some(f); "open".into() }) }
                Step::Close(s) => { slots[s] = None; "closed".into() }
                Step::Write(s, c) => slots[s].as_ref().map_or("-".into(), |mut f| told(f.write(&[c, c]), |n| n.to_string())),
                Step::Read(s) => slots[s].as_ref().map_or("-".into(), |mut f| { let mut b = [0; 100]; told(f.read(&mut b), |n| format!("{:?}", String::from_utf8_lossy(&b[..n]))) }),
                Step::Len(s, n) => slots[s].as_ref().map_or("-".into(), |f| told(f.set_len(n), |_| "set".into())),
                Step::NameOf(s) => slots[s].as_ref().map_or("-".into(), |f| name_of(f, top)),
                Step::Rename(a, b, true) => told(fs::rename(top.join(a), top.join(b)), |_| "moved".into()),
                Step::Rename(a, b, false) => told(rename_new(&top.join(a), &top.join(b)), |_| "moved".into()),
                Step::Remove(a) => told(fs::remove_file(top.join(a)), |_| "removed".into()),
                Step::RemoveDir(a) => told(fs::remove_dir(top.join(a)), |_| "removed".into()),
                Step::CreateDir(a) => told(fs::create_dir(top.join(a)), |_| "made".into()),
                Step::Lease(s) => slots[s].as_ref().map_or("-".into(), lease),
            };
            // What Syncia's watcher hears of it.
            let marks = watch.take();
            let mut all = vec![];
            list(top, top, &mut all);
            answer += &format!("   {}\t{}", all.join(", "), marks.names.iter().map(|(n, moved)| format!("{}{}", String::from_utf8_lossy(n), if *moved { "*" } else { "" })).collect::<Vec<_>>().join(" "));
            log.push(answer)
        }
        log
    }
} } }
#[cfg(unix)]
macro_rules! linux_calls { ($name:ident, $fs:path, $rustix:path, $lease:path) => { mod $name {
    use super::*;
    use $fs as fs;
    use $rustix as rustix;
    use rustix::{fd::{AsRawFd, OwnedFd}, fs::{renameat_with, Mode, OFlags, RenameFlags}};
    pub fn open(at: &Path, access: u32, _: u32, kind: usize) -> std::io::Result<fs::File> {
        let mut o = fs::OpenOptions::new();
        o.read(access & 2 == 0 || access & 1 != 0).write(access & 2 != 0);
        if access & 2 != 0 { match kind { 1 => { o.create(true); } 2 => { o.create_new(true); } 3 => { o.truncate(true); } _ => {} } }
        o.open(at)
    }
    pub fn name_of(_: &fs::File, _: &Path) -> String { "-".into() }
    pub fn rename_new(a: &Path, b: &Path) -> std::io::Result<()> {
        let dir = |p: &Path| -> std::io::Result<OwnedFd> { Ok(rustix::fs::open(p.parent().unwrap(), OFlags::DIRECTORY, Mode::empty())?) };
        Ok(renameat_with(&dir(a)?, a.file_name().unwrap().to_str().unwrap(), &dir(b)?, b.file_name().unwrap().to_str().unwrap(), RenameFlags::NOREPLACE)?)
    }
    pub fn lease(f: &fs::File) -> String {
// Given back at once, or this program would wait for itself.
        let set = |lease: i32| $lease(f.as_raw_fd(), libc::F_SETLEASE, lease);
        if set(libc::F_RDLCK as i32) < 0 { return error(&std::io::Error::last_os_error()) }
        set(libc::F_UNLCK as i32);
        "leased".into()
    }
} } }
macro_rules! windows_calls { ($name:ident, $fs:path, $windows:path, $system:path) => { mod $name {
    use super::*;
    use $fs as fs;
    use $system::*;
    use $windows as windows_sys;
    use windows_sys::Win32::Storage::FileSystem::*;
    pub fn open(at: &Path, access: u32, share: u32, kind: usize) -> std::io::Result<fs::File> {
        let bit = |i: u32, x: u32| if access & i != 0 { x } else { 0 };
        let mut o = fs::OpenOptions::new();
        let new = kind == 1 && access & 2 != 0;
        o.write(new).create(new).access_mode(FILE_READ_ATTRIBUTES | SYNCHRONIZE | bit(1, FILE_READ_DATA) | bit(2, FILE_WRITE_DATA) | bit(4, DELETE)).share_mode(share);
        o.custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
        o.open(at)
    }
    pub fn name_of(f: &fs::File, top: &Path) -> String {
        let mut b = vec![0u16; 2000];
        let n = unsafe { GetFinalPathNameByHandleW(f.as_raw_handle(), b.as_mut_ptr(), 2000, 0) };
        if n == 0 { return error(&std::io::Error::last_os_error()) }
        let name = String::from_utf16_lossy(&b[..n as usize]);
        if name.contains(r"$Extend\$Deleted") { return "deleted".into() }
        name.replace(&top.to_string_lossy()[..], "").replace('\\', "/")
    }
    pub fn rename_new(a: &Path, b: &Path) -> std::io::Result<()> {
        let w = |p: &Path| p.to_string_lossy().replace('/', "\\").encode_utf16().chain([0]).collect::<Vec<u16>>();
        if unsafe { MoveFileExW(w(a).as_ptr(), w(b).as_ptr(), 0) } == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    }
    pub fn lease(_: &fs::File) -> String { "-".into() }
} } }
#[cfg(unix)]
fn real_lease(file: i32, what: i32, lease: i32) -> i32 { unsafe { libc::fcntl(file, what, lease) } }
#[cfg(unix)]
linux_calls!(real_calls, std::fs, ::rustix, super::real_lease);
#[cfg(unix)]
linux_calls!(sim_linux_calls, sim_os::fs, sim_os::rustix, sim_os::set_lease);
#[cfg(unix)]
windows_calls!(sim_windows_calls, sim_os::fs, sim_os::windows_sys, sim_os::system);
#[cfg(windows)]
mod system { pub use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle}; }
#[cfg(windows)]
windows_calls!(real_calls, std::fs, ::windows_sys, super::system);
system!(real, std::fs, real_calls, syncia_local::Watch);
#[cfg(unix)]
system!(sim_linux, sim_os::fs, sim_linux_calls, sim_local_linux::Watch);
#[cfg(unix)]
system!(sim_windows, sim_os::fs, sim_windows_calls, sim_local_windows::Watch);

const LONG: usize = 25;
fn on_real(steps: &[Step]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    real::run(&std::fs::canonicalize(dir.path()).unwrap(), steps, |_| ())
}
#[cfg(unix)]
/// `told`: before which step the system gets around to telling of what was written to a file that is still open.
fn on_sim(windows: bool, steps: &[Step], told: &[(usize, String)]) -> Vec<String> {
    sim_os::kernel::start(&[windows], 1);
    let r = sim_os::kernel::on(0, || {
        let top = PathBuf::from(if windows { r"\\?\C:\same" } else { "/same" });
        sim_os::fs::create_dir_all(&top).unwrap();
        let before = |i| for (_, name) in told.iter().filter(|t| t.0 == i) {
            sim_os::kernel::computer(0, |c, _| if let Ok(id) = c.find(sim_os::kernel::TOP, format!("same/{name}").as_bytes(), false) { c.catch_up_on(id) })
        };
        if windows { sim_windows::run(&top, steps, before) } else { sim_linux::run(&top, steps, before) }
    });
    sim_os::kernel::stop();
    r
}
/// The seed, how many steps, and what the real system answered to each.
fn record(seed: u64, n: usize) -> String { format!("{seed} {n}\n{}\n", on_real(&steps(seed, n)).join("\n")) }

#[cfg(windows)]
fn main() {
    // `same SECONDS SEED FILE`: writes down what Windows does. `same check FILE` on Linux compares it with the simulator.
    let args: Vec<String> = std::env::args().collect();
    let (seconds, first): (u64, u64) = (args[1].parse().unwrap(), args[2].parse().unwrap());
    let (start, mut n, mut out) = (Instant::now(), 0, String::new());
    while start.elapsed() < Duration::from_secs(seconds) { out += &record(first * 1_000_000 + n, LONG); n += 1 }
    std::fs::write(&args[3], out).unwrap();
    println!("{n} times {LONG} steps");
}
#[cfg(unix)]
/// The first step whose answers differ, or after which the simulated watcher heard more than the real one.
fn differs(steps: &[Step], real: &[String], sim: &[String]) -> Option<usize> {
    // Windows tells of a write when the handle is closed (simulated), or before that when another one asks how long the file is, and
    // then not again. Syncia hears of it after the last write either way, and tries again as long as it cannot read the file.
    let before = |i: usize, c: &str| matches!(steps[i], Step::Close(_)) && (0..i).rev().take_while(|&j| j + 1 == i || matches!(steps[j + 1], Step::Len(..) | Step::Close(_))).any(|j| real[j].split_once('\t').is_some_and(|r| r.1.split(' ').any(|h| h == c)));
    let more = |i: usize, real: &str, sim: &str| {
        let Some((real, heard)) = real.split_once('\t') else { return real != sim.split('\t').next().unwrap() };
        let (sim, claimed) = sim.split_once('\t').unwrap();
        // A file moved below itself, which Syncia never tries: Windows says one or the other.
        let real = if sim.starts_with("error 87 ") { real.replacen("error 3 ", "error 87 ", 1) } else { real.to_string() };
        let heard: Vec<&str> = heard.split(' ').collect();
        real != sim || claimed.split(' ').any(|c| !c.is_empty() && !heard.contains(&c) && !heard.contains(&&format!("{c}*")[..]) && !before(i, c))
    };
    (0..real.len()).find(|&i| more(i, &real[i], &sim[i]))
}
#[cfg(unix)]
#[derive(Default)]
struct Kinds(std::collections::BTreeMap<String, (usize, String)>);
#[cfg(unix)]
impl Kinds {
    /// Counts one kind once, with its shortest example.
    fn add(&mut self, steps: &[Step], real: &[String], sim: &[String]) {
        let i = steps.len() - 1;
        let word = |s: &str| s.split("   ").next().unwrap().to_string();
        let name = format!("{:?}", steps[i]);
        let kind = format!("{}: {} / {}", name.split([' ', '(']).next().unwrap(), word(&real[i]), word(&sim[i]));
        let text: Vec<String> = (0..=i).map(|k| format!("  {:?}\n      real {}{}", steps[k], real[k], if k == i { format!("\n      sim  {}", sim[k]) } else { String::new() })).collect();
        let k = self.0.entry(kind).or_insert((usize::MAX, String::new()));
        if steps.len() < k.0 { *k = (steps.len(), text.join("\n")) }
    }
    fn end(self, n: usize) -> ! {
        for (kind, (_, text)) in &self.0 { println!("{kind}\n{text}") }
        println!("{n} times, {} kinds of differences", self.0.len());
        std::process::exit(!self.0.is_empty() as i32)
    }
}
#[cfg(unix)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut kinds = Kinds::default();
    let mut n = 0;
    if args.first().is_some_and(|a| a == "check") {
        let mut more = std::collections::BTreeMap::<String, String>::new();
        let text = std::fs::read_to_string(&args[1]).unwrap();
        let mut lines = text.lines();
        while let Some(head) = lines.next() {
            let (seed, long) = head.split_once(' ').unwrap();
            let mut steps = steps(seed.parse().unwrap(), long.parse().unwrap());
            let real: Vec<String> = lines.by_ref().take(steps.len()).map(String::from).collect();
            // Windows tells of what is written to an open file whenever it likes. Told early, it is not told again when the file is closed.
            let mut told = vec![];
            let sim = loop {
                let sim = on_sim(true, &steps, &told);
                let early = (0..steps.len()).find_map(|i| {
                    let (_, heard) = real[i].split_once('\t')?;
                    let (_, claimed) = sim[i].split_once('\t')?;
                    heard.split(' ').filter(|h| !h.is_empty() && !h.ends_with('*') && !claimed.split(' ').any(|s| s.trim_end_matches('*') == *h)).map(|h| (i, h.to_string())).find(|t| !told.contains(t))
                });
                match early {
                    Some(early) => told.push(early),
                    None => break sim,
                }
            };
            n += 1;
            // Good to know, and no mistake.
            for i in 0..steps.len() {
                let Some((_, heard)) = real[i].split_once('\t') else { break };
                let missed: Vec<&str> = heard.split(' ').filter(|h| !h.is_empty() && !sim[i].split_once('\t').unwrap().1.split(' ').any(|s| s == *h || format!("{s}*") == *h)).collect();
                if !missed.is_empty() {
                    let step = format!("{:?}", steps[i]);
                    let kind = format!("{} {}", step.split([' ', '(']).next().unwrap(), if missed.iter().all(|m| !m.ends_with('*')) { "written" } else { "came or went" });
                    let before = if i > 0 { &real[i - 1] } else { "" };
                    more.entry(kind).or_insert(format!("before: {before}\n  {step}\n  real {}\n  sim  {}", real[i], sim[i]));
                }
            }
            if let Some(i) = differs(&steps, &real, &sim) { steps.truncate(i + 1); kinds.add(&steps, &real, &sim) }
        }
        for (kind, text) in more { println!("More was heard, {kind}:\n  {text}") }
        kinds.end(n)
    }
    let num = |i: usize, or: u64| args.get(i).map_or(or, |a| a.parse().unwrap());
    if args.get(2).is_some() { std::fs::write(&args[2], record(num(1, 1), LONG)).unwrap() }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(num(0, 10)) {
        let mut all = steps(num(1, 1) * 1_000_000 + n as u64, LONG);
        n += 1;
        let differ = |s: &[Step]| differs(s, &on_real(s), &on_sim(false, s, &[]));
        let Some(i) = differ(&all) else { continue };
        all.truncate(i + 1);
        // As few steps as possible.
        let mut i = 0;
        while i + 1 < all.len() { let mut fewer = all.clone(); fewer.remove(i); if differ(&fewer) == Some(fewer.len() - 1) { all = fewer } else { i += 1 } }
        kinds.add(&all, &on_real(&all), &on_sim(false, &all, &[]))
    }
    kinds.end(n)
}

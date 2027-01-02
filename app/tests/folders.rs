//! Two `Folder`s on real folders, with a clock that only the test moves, and a connection that breaks.
use std::{collections::{BTreeMap, BTreeSet, VecDeque}, fs, path::{Path as File, PathBuf}, time::Duration};
use syncia::folder::*;
use syncia_core::{Keep, Side};
use syncia_local::{Options, Place};

struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(0x5851F42D4C957F2D).wrapping_add(0x14057B7EF767814F);
        (self.0 >> 33) % n
    }
}
struct World {
    _dir: tempfile::TempDir,
    roots: [PathBuf; 2],
    folders: [Folder; 2],
    now: Time,
    link: u32,
    up: bool,
    wire: VecDeque<(usize, Vec<u8>)>,
    sent: usize,
    /// What the real folder of a trial says about the file `0/0`: as if Syncia had missed a change.
    lie: Option<Option<syncia_core::Version>>,
}
fn folder(root: &File, l: usize, large: u64) -> Folder {
    let options = Options { packs: 1 << 20, large, patience: Duration::from_millis(100), pads: 2, log: 1 << 16, coarse: std::env::var("COARSE").is_ok(), ..Options::default() };
    Folder::new(root.into(), root.with_extension("side"), [Side::Leader, Side::Follower][l], options, || Box::new(|| ()))
}
impl World {
    fn new(large: u64) -> Self {
        Self::with(large, [None; 2])
    }
    fn with(large: u64, trial: [Option<Trial>; 2]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["valeria", "aria"].map(|n| dir.path().join(n));
        for r in &roots {
            fs::create_dir(r).unwrap();
            Place::open(r, &r.with_extension("side"), Options { packs: 1 << 20, ..Options::default() }).unwrap().pair(syncia_core::Id(1)).unwrap()
        }
        let folders = [0, 1].map(|l| folder(&roots[l], l, large).trial(trial[l]));
        World { _dir: dir, roots, folders, now: Time::ZERO, link: 0, up: false, wire: VecDeque::new(), sent: 0, lie: None }
    }
    fn step(&mut self, l: usize, event: Event) {
        for mut talk in self.folders[l].step(self.now, event) {
            if let Talk::Files(_, files, _) = &mut talk {
                for (path, what) in files.iter_mut().filter(|f| self.lie.is_some() && f.0.bytes() == b"0/0") {
                    *what = self.lie.unwrap_or_else(|| panic!("{path:?}"))
                }
            }
            if self.up {
                self.sent += 1;
                self.wire.push_back((1 - l, postcard::to_stdvec(&talk).unwrap()))
            }
        }
    }
    fn connect(&mut self, up: bool) {
        self.wire.clear();
        (self.up, self.link) = (up, self.link + 1);
        for l in 0..2 {
            self.step(l, if up { Event::Up(self.link) } else { Event::Down })
        }
    }
    /// Delivers at most `n` messages.
    fn deliver(&mut self, n: u64) {
        for _ in 0..n {
            let Some((to, bytes)) = self.wire.pop_front() else { return };
            self.step(to, Event::Peer(postcard::from_bytes(&bytes).unwrap()))
        }
    }
    fn wait(&mut self, time: Time) {
        let end = self.now + time;
        let (mut turns, mut last) = (0, self.now);
        loop {
            turns = if self.now == last { turns + 1 } else { 0 };
            last = self.now;
            let say = |f: &Folder| format!("{:?} {:?} {:?} next {:?}", f.state(), f.error, f.questions(), f.next());
            assert!(turns < 20_000, "it does not end at {:?}: {} and {}", self.now, say(&self.folders[0]), say(&self.folders[1]));
            self.deliver(u64::MAX);
            let Some((at, l)) = (0..2).filter_map(|l| Some((self.folders[l].next()?, l))).min().filter(|x| x.0 <= end) else { break };
            self.now = self.now.max(at);
            // Linux allows 128 watches at a time for each person, and frees one some time after its folder is closed.
            if self.folders[l].error.is_some() {
                std::thread::sleep(Duration::from_millis(20))
            }
            self.step(l, Event::Tick)
        }
        self.now = end
    }
    fn save(&mut self, l: usize, path: &str, text: &str) {
        let at = self.roots[l].join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
        self.step(l, Event::Changed)
    }
    /// What no test can do with a file is done with the records: they say that they have seen it like this.
    #[cfg(unix)]
    fn silent(&mut self, l: usize, path: &str, text: &str) {
        use std::os::unix::fs::MetadataExt;
        let at = self.roots[l].join(path);
        fs::write(&at, text).unwrap();
        let m = at.metadata().unwrap();
        let time = |s: i64, n: i64| s * 1_000_000_000 + n;
        let n = self.records(l).execute("UPDATE files SET size = ?, modified = ?, changed = ?, file = ? WHERE path = ?", rusqlite::params![m.len() as i64, time(m.mtime(), m.mtime_nsec()), time(m.ctime(), m.ctime_nsec()), m.ino() as i64, path.as_bytes()]);
        assert_eq!(n.unwrap(), 1)
    }
    #[cfg(unix)]
    fn records(&self, l: usize) -> rusqlite::Connection {
        rusqlite::Connection::open(self.roots[l].with_extension("side").join("records.db")).unwrap()
    }
    /// The last comparison was a week ago.
    #[cfg(unix)]
    fn week(&self) {
        let mut report = self.folders[0].last_report().unwrap();
        report.time -= 7 * 86_400;
        self.records(0).execute("UPDATE meta SET value = ? WHERE name = 'trial'", [postcard::to_stdvec(&report).unwrap()]).unwrap();
    }
    fn files(&self, l: usize) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let mut left = vec![self.roots[l].clone()];
        while let Some(dir) = left.pop() {
            for e in fs::read_dir(dir).unwrap() {
                let at = e.unwrap().path();
                if at.is_dir() {
                    left.push(at)
                } else {
                    out.insert(at.strip_prefix(&self.roots[l]).unwrap().to_str().unwrap().replace('\\', "/"), String::from_utf8_lossy(&fs::read(&at).unwrap()).into());
                }
            }
        }
        out
    }
    fn answer(&mut self, l: usize, keep: Keep) {
        let all = self.folders[l].questions().into_iter().filter(|q| !q.answered).collect();
        self.step(l, Event::Answer(all, keep))
    }
}

#[test]
fn a_day() {
    let mut w = World::new(1 << 20);
    w.wait(Duration::from_secs(1));
    w.connect(true);
    w.save(0, "a/one", "1");
    w.save(1, "two", "2");
    assert!(!w.folders[0].done());
    w.wait(Duration::from_secs(1));
    assert_eq!(w.files(0).len(), 1, "not before it is quiet");
    w.wait(Duration::from_secs(4));
    assert_eq!(w.files(0), w.files(1));
    assert_eq!(w.files(0).len(), 2);
    assert!(w.folders[0].done() && w.folders[1].done());

    // Nothing is said and nothing is due while nothing happens.
    w.wait(Duration::from_secs(120));
    w.sent = 0;
    let from = w.now;
    w.wait(Duration::from_secs(3600));
    assert_eq!(w.sent, 0);
    assert!(w.folders.iter().all(|f| f.next().unwrap() > from + Duration::from_secs(3600)));

    // Apart, both change the same.
    w.connect(false);
    w.save(0, "two", "mine");
    w.save(1, "two", "yours");
    // Until the connection is back, no file is looked at.
    assert!(w.folders.iter().all(|f| f.next().unwrap() > w.now + Duration::from_secs(600)));
    w.wait(Duration::from_secs(60));
    assert!(!w.folders[0].done());
    w.connect(true);
    w.wait(Duration::from_secs(5));
    assert_eq!(w.folders[1].questions().len(), 1);
    assert!(!w.folders[0].done());
    // An answer to something that changed since does not count.
    let old = w.folders[1].questions().remove(0);
    w.save(1, "two", "yours again");
    w.step(1, Event::Answer(vec![old], Keep::Mine));
    w.wait(Duration::from_secs(5));
    assert_eq!(w.files(0)["two"], "mine");
    w.answer(1, Keep::Mine);
    w.wait(Duration::from_secs(5));
    assert_eq!(w.files(0)["two"], "yours again");
    assert!(w.folders[0].done() && w.folders[1].done())
}

/// A person looks at a question, and sees what the other laptop has.
#[test]
fn both_versions() {
    let mut w = World::new(1 << 20);
    w.connect(true);
    w.save(0, "a", "old");
    w.wait(Duration::from_secs(5));
    w.connect(false);
    w.save(0, "a", "mine");
    w.save(1, "a", "yours");
    w.connect(true);
    w.wait(Duration::from_secs(5));
    let q = w.folders[0].questions().remove(0);
    let (here, there) = (q.here.unwrap(), q.there.unwrap());
    let show = |w: &mut World| w.step(0, Event::Show(q.path.clone(), there));
    let text = |s: Option<syncia_local::Saved>| s.map(|s| (s.size, String::from_utf8(s.bytes.unwrap()).unwrap()));
    assert_eq!(text(w.folders[0].saved(&q.path, here)), Some((4, "mine".into())));
    assert_eq!(w.folders[0].saved(&q.path, there), None);
    show(&mut w);
    assert_eq!(w.folders[0].shown(&q.path, there), None, "no answer yet");
    w.deliver(2);
    let seen = w.folders[0].shown(&q.path, there).unwrap().unwrap();
    let saved = fs::metadata(w.roots[1].join("a")).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    assert_eq!(seen.time as u64, saved);
    assert_eq!(text(Some(seen)), Some((5, "yours".into())));
    // The other laptop disappears before it answers, and nobody waits.
    show(&mut w);
    w.connect(false);
    assert_eq!(w.folders[0].shown(&q.path, there), Some(None));
    show(&mut w);
    assert_eq!(w.folders[0].shown(&q.path, there), Some(None));
    w.connect(true);
    w.wait(Duration::from_secs(5));
    // It has something else by now, and says so.
    show(&mut w);
    fs::write(w.roots[1].join("a"), "yours, but later").unwrap();
    w.deliver(2);
    assert_eq!(w.folders[0].shown(&q.path, there), Some(None));
    // Nothing is told about a file without a question.
    w.step(1, Event::Changed);
    w.wait(Duration::from_secs(5));
    w.answer(0, Keep::Mine);
    w.wait(Duration::from_secs(5));
    assert_eq!(w.files(1)["a"], "mine");
    w.step(0, Event::Show(q.path.clone(), here));
    w.deliver(2);
    assert_eq!(w.folders[0].shown(&q.path, here), Some(None));
    assert!(w.folders[0].done() && w.folders[1].done());
    // What was saved last.
    let old = std::time::SystemTime::now() - Duration::from_secs(100);
    for (name, age) in [("B/New.txt", 1), ("d/older", 2), ("c", 3)] {
        w.save(0, name, "text");
        fs::File::options().write(true).open(w.roots[0].join(name)).unwrap().set_modified(old - Duration::from_secs(age)).unwrap()
    }
    w.wait(Duration::from_secs(5));
    let recent = |l: usize, find: &str, most| w.folders[l].recent(find, most).iter().map(|(r, _)| String::from_utf8_lossy(r.path.bytes()).into_owned()).collect::<Vec<_>>();
    assert_eq!(recent(0, "", 9), ["a", "B/New.txt", "d/older", "c"]);
    assert_eq!(recent(0, "", 2), ["a", "B/New.txt"]);
    assert_eq!(recent(0, "new", 9), ["B/New.txt"]);
    assert_eq!(recent(1, "", 9).len(), 4);
    assert!(recent(0, "", 0).is_empty())
}

/// Everything at random: saves, cut connections, programs that end, time that passes.
#[test]
fn wild() {
    many(false)
}
/// And at any time a person changes `.synciaignore`, on either laptop.
#[test]
fn wild_lists() {
    many(true)
}
fn many(lists: bool) {
    let seeds = std::env::var("SEEDS").map_or(24, |s| s.parse().unwrap());
    let first: u64 = std::env::var("FIRST").map_or(0, |s| s.parse().unwrap());
    std::thread::scope(|s| {
        for t in 0..4 {
            s.spawn(move || (first + t..first + seeds).step_by(4).for_each(|seed| one(seed, lists)));
        }
    })
}
fn texts(top: &File) -> Vec<String> {
    let mut out = vec![];
    for e in fs::read_dir(top).into_iter().flatten() {
        let at = e.unwrap().path();
        if at.is_dir() { out.extend(texts(&at)) } else { out.push(String::from_utf8_lossy(&fs::read(at).unwrap()).into()) }
    }
    out
}
const LISTS: [(&str, &[&str]); 6] = [("", &[]), ("/a\n", &["a"]), ("/a\nb\n", &["a", "b/c", "b/d"]), ("c\n", &["b/c"]), ("!/b/c\nb\n/e/*/g\n", &["b/d", "e/f/g"]), ("*\n", &["a", "b/c", "b/d", "e/f/g"])];
fn one(seed: u64, lists: bool) {
    let mut dice = Dice(seed * 7919 + 3);
    let large = if seed % 2 == 0 { 6 } else { 1 << 20 };
    let mut w = World::new(large);
    // What was saved, until a person saves or deletes on top of it.
    let mut saved: BTreeSet<String> = BTreeSet::new();
    for i in 0..80 {
        let l = dice.roll(2) as usize;
        if lists && dice.roll(8) == 0 {
            w.save(l, ".synciaignore", LISTS[dice.roll(6) as usize].0)
        }
        let path = ["a", "b/c", "b/d", "e/f/g"][dice.roll(4) as usize];
        match dice.roll(12) {
            0..3 => {
                w.files(l).get(path).map(|old| saved.remove(old));
                w.save(l, path, &format!("{seed}.{i}"));
                saved.insert(format!("{seed}.{i}"));
            }
            3 => {
                w.files(l).get(path).map(|old| saved.remove(old));
                let _ = fs::remove_file(w.roots[l].join(path));
                w.step(l, Event::Changed)
            }
            4 => w.connect(dice.roll(4) > 0),
            5 => {
                // This program ends and starts again. The connection goes with it, or, as when only the folder failed, not.
                w.folders[l] = folder(&w.roots[l], l, large);
                w.connect(true)
            }
            6 => w.answer(l, if dice.roll(2) == 0 { Keep::Mine } else { Keep::Theirs }),
            7 => w.step(l, Event::Now),
            8 => w.deliver(dice.roll(12)),
            9 => w.folders[l].questions().into_iter().for_each(|q| q.there.into_iter().for_each(|h| w.step(l, Event::Show(q.path.clone(), h)))),
            10 => w.step(l, Event::Seen),
            _ => w.wait(Duration::from_millis(dice.roll(9000))),
        }
    }
    w.connect(true);
    for _ in 0..4 {
        w.wait(Duration::from_secs(40));
        w.answer(0, Keep::Mine)
    }
    w.wait(Duration::from_secs(40));
    for f in w.folders.iter().filter(|_| std::env::var("SHOW").is_ok()) {
        println!("{seed}: {:?} {:?} {:?} questions {:?} next {:?} now {:?}", f.state(), f.done(), f.error, f.questions(), f.next(), w.now)
    }
    let mut all: Vec<BTreeMap<String, String>> = (0..2).map(|l| w.files(l)).collect();
    let list = all[0].get(".synciaignore").cloned().unwrap_or_default();
    let ignored = LISTS.iter().find(|x| x.0 == list).unwrap().1;
    let there: BTreeSet<String> = (0..2).flat_map(|l| [w.roots[l].clone(), w.roots[l].with_extension("side").join("history"), w.roots[l].with_extension("side").join("work")]).flat_map(|r| texts(&r)).collect();
    assert!(saved.is_subset(&there), "seed {seed}: lost {:?}", saved.difference(&there));
    for files in &mut all {
        files.retain(|p, _| !ignored.contains(&&p[..]))
    }
    let states: Vec<_> = w.folders.iter().map(|f| (f.state(), f.error.clone(), f.questions(), f.next())).collect();
    assert_eq!(all[0], all[1], "seed {seed}, {list:?}, {states:?} now {:?}", w.now);
    for f in &w.folders {
        assert!(f.done(), "seed {seed}: {:?}, {:?}, {:?}, {:?}", f.state(), f.theirs, f.questions(), f.error)
    }
}

/// `.synciaignore`: files that it names stay as they are on both laptops, and come together again when it does not.
#[test]
fn own_list() {
    let mut w = World::new(1 << 20);
    let quiet = |w: &mut World| w.wait(Duration::from_secs(20));
    w.connect(true);
    for name in ["data/1", "data/2", "x.log", "main.rs"] {
        w.save(0, name, name)
    }
    quiet(&mut w);
    assert_eq!(w.files(1).len(), 4);
    // Ignored and removed at once: the other laptop keeps its files. What changes besides is synced without a question.
    fs::write(w.roots[0].join(".synciaignore"), "/data\n*.log\n").unwrap();
    fs::remove_dir_all(w.roots[0].join("data")).unwrap();
    w.save(0, "main.rs", "2");
    w.save(1, "data/1", "changed");
    quiet(&mut w);
    assert!(w.folders[0].done() && w.folders[1].done());
    assert_eq!(w.files(1)["data/1"], "changed");
    assert_eq!((w.files(1).len(), w.files(0).len()), (5, 3));
    assert_eq!((&w.files(1)["main.rs"][..], w.files(1).contains_key(".synciaignore")), ("2", true));
    w.save(1, "x.log", "mine");
    w.save(1, "data/3", "3");
    quiet(&mut w);
    assert!(w.folders[0].done() && w.folders[1].done());
    assert_eq!((w.files(0).len(), &w.files(0)["x.log"][..]), (3, "x.log"));
    // Not ignored any more: what one of them lacks is copied, and a file that differs is asked about.
    fs::write(w.roots[1].join(".synciaignore"), "nothing\n").unwrap();
    w.save(1, "main.rs", "3");
    quiet(&mut w);
    quiet(&mut w);
    assert_eq!((w.files(0).len(), &w.files(0)["data/1"][..], &w.files(0)["main.rs"][..]), (6, "changed", "3"));
    let questions = w.folders[0].questions();
    assert_eq!(questions.iter().map(|q| q.path.bytes()).collect::<Vec<_>>(), [b"x.log"]);
    w.answer(0, Keep::Theirs);
    quiet(&mut w);
    assert_eq!(w.files(0), w.files(1));
    assert!(w.folders[0].done() && w.folders[1].done())
}

/// The folder is on another drive, which is taken away: while Syncia runs, or before it starts. The place where it was
/// mounted is then an empty folder. `sudo -E cargo test -p syncia --test folders drive -- --ignored`
#[cfg(target_os = "linux")]
#[test]
#[ignore = "mounts, so only as root"]
fn drive() {
    let run = |args: &[&str]| assert!(std::process::Command::new(args[0]).args(&args[1..]).status().unwrap().success(), "{args:?}");
    for restart in [false, true] {
        for early in [false, true] {
            let mut w = World::new(1 << 20);
            let top = w._dir.path().to_path_buf();
            let (drive, place) = (top.join("drive"), top.join("place"));
            fs::create_dir(&drive).unwrap();
            fs::create_dir(&place).unwrap();
            for name in ["valeria", "valeria.side"] {
                fs::rename(top.join(name), drive.join(name)).unwrap()
            }
            let text = |f: &File| f.to_str().unwrap().to_string();
            let there = || run(&["mount", "--bind", &text(&drive), &text(&place)]);
            there();
            w.roots[0] = place.join("valeria");
            w.folders[0] = folder(&w.roots[0].clone(), 0, 1 << 20);
            w.connect(true);
            for i in 0..5 {
                w.save(i % 2, &format!("d/{i}"), &format!("{i}"))
            }
            w.wait(Duration::from_secs(100));
            assert!(w.folders.iter().all(|f| f.done()));
            let all = texts(&w.roots[1]);
            assert_eq!(all.len(), 5);
            if early {
                w.save(1, "d/new", "new");
                w.deliver(3)
            }
            run(&["umount", "-l", &text(&place)]);
            if restart {
                w.folders[0] = folder(&w.roots[0].clone(), 0, 1 << 20);
                w.connect(true)
            } else {
                w.step(0, Event::Changed)
            }
            w.wait(Duration::from_secs(300));
            assert_eq!(texts(&w.roots[1]).len(), 5 + early as usize, "restart {restart}, early {early}");
            assert!(fs::read_dir(&place).unwrap().next().is_none(), "nothing is written beside the drive");
            assert!(w.folders[0].error.as_ref().unwrap().contains(" is not there") && !w.folders[0].done(), "restart {restart}, early {early}");
            there();
            w.save(1, "d/later", "later");
            w.wait(Duration::from_secs(1000));
            assert!(w.folders[0].error.is_none() && w.folders.iter().all(|f| f.done()), "{:?}", w.folders[0].error);
            assert_eq!(texts(&w.roots[0]), texts(&w.roots[1]));
            assert_eq!(texts(&w.roots[0]).len(), 6 + early as usize);
            run(&["umount", "-l", &text(&place)])
        }
    }
}

/// Everything about the files and folders that a change would change.
#[cfg(unix)]
fn exactly(root: &File) -> BTreeMap<PathBuf, Vec<i64>> {
    use std::os::unix::fs::MetadataExt;
    let mut out = BTreeMap::new();
    let mut left = vec![root.to_path_buf()];
    while let Some(at) = left.pop() {
        let m = fs::symlink_metadata(&at).unwrap();
        out.insert(at.clone(), vec![m.ino() as i64, m.size() as i64, m.mode() as i64, m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()]);
        if m.is_dir() {
            left.extend(fs::read_dir(&at).unwrap().map(|e| e.unwrap().path()))
        }
    }
    out
}
const TRIAL: [Option<Trial>; 2] = [Some(Trial::Real), Some(Trial::Copy)];

/// The copy follows the real folder, and nobody ever touches that one, whatever happens to the copy.
#[test]
#[cfg(unix)]
fn trial_only_reads() {
    for seed in 0..12 {
        let mut w = World::with(1 << 12, TRIAL);
        let mut dice = Dice(seed);
        let names = ["a", "b/c", "b/d", "e/f/g", "e/f"];
        for i in 0..80 {
            let path = names[dice.roll(5) as usize];
            // More often the real one.
            let l = (dice.roll(4) == 0) as usize;
            let at = w.roots[l].join(path);
            match dice.roll(10) {
                0..4 => {
                    if at.parent().unwrap().is_dir() || fs::create_dir_all(at.parent().unwrap()).is_ok() {
                        let _ = fs::write(&at, format!("{seed}.{i}{}", if dice.roll(6) == 0 { ".".repeat(300_000) } else { String::new() }));
                    }
                }
                4 => drop(fs::remove_file(&at)),
                5 => drop(fs::remove_dir_all(w.roots[l].join(["b", "e"][dice.roll(2) as usize]))),
                6 => w.connect(!w.up),
                7 => {
                    let keep = if dice.roll(2) == 0 { Keep::Mine } else { Keep::Theirs };
                    let before = exactly(&w.roots[0]);
                    w.answer(l, keep);
                    assert_eq!(exactly(&w.roots[0]), before)
                }
                _ => {}
            }
            let before = exactly(&w.roots[0]);
            w.step(l, Event::Changed);
            if dice.roll(3) == 0 { w.deliver(dice.roll(9)) } else { w.wait(Duration::from_secs(dice.roll(90))) }
            assert_eq!(exactly(&w.roots[0]), before, "seed {seed}, step {i}")
        }
        if !w.up {
            w.connect(true)
        }
        let before = exactly(&w.roots[0]);
        // The copy starts anew: then it has what the real one has.
        fs::remove_dir_all(w.roots[1].with_extension("side")).unwrap();
        fs::remove_dir_all(&w.roots[1]).unwrap();
        fs::create_dir(&w.roots[1]).unwrap();
        w.connect(false);
        w.folders[1] = folder(&w.roots[1], 1, 1 << 12).trial(TRIAL[1]);
        w.connect(true);
        for _ in 0..4 {
            w.wait(Duration::from_secs(400));
            w.answer(1, Keep::Theirs)
        }
        w.wait(Duration::from_secs(400));
        assert_eq!(w.files(0), w.files(1), "seed {seed}: {:?} {:?}", w.folders[1].state(), w.folders[1].denied());
        assert_eq!(exactly(&w.roots[0]), before)
    }
}

/// Once all is copied, both folders are read and compared. What differs without a reason is named on both laptops.
#[test]
fn trial_compares() {
    for wrong in 0..5 {
        let mut w = World::with(1 << 20, TRIAL);
        w.lie = [None, Some(Some(Some(syncia_core::Hash([7; 32])))), Some(Some(None)), Some(None), None][wrong];
        for i in 0..1200 {
            let at = w.roots[0].join(format!("{}/{i}", i % 7));
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, format!("{i}")).unwrap()
        }
        w.connect(true);
        while !w.wire.iter().any(|m| matches!(postcard::from_bytes(&m.1).unwrap(), Talk::AskFiles(_))) {
            if w.wire.is_empty() { w.wait(Duration::from_secs(1)) } else { w.deliver(1) }
        }
        assert_eq!(w.files(1).len(), 1200);
        if wrong == 4 {
            fs::write(w.roots[0].join("0/14"), "this comes a moment later").unwrap();
            fs::remove_file(w.roots[1].join("0/7")).unwrap() // and this is known
        }
        w.wait(Duration::from_secs(300));
        let reports = [0, 1].map(|l| w.folders[l].last_report().unwrap());
        assert_eq!(reports[0], reports[1]);
        let differ: Vec<_> = reports[0].differ.iter().map(|p| String::from_utf8_lossy(p.bytes()).into_owned()).collect();
        assert_eq!((reports[0].clean, differ), if matches!(wrong, 1 | 2) { (0, vec!["0/0".to_string()]) } else { (1, vec![]) }, "{wrong}");
        assert_eq!(reports[0].files, if matches!(wrong, 2 | 3) { 1199 } else { 1200 });
        // It is not due again, so nothing is said.
        w.lie = None;
        w.wait(Duration::from_secs(7200));
        assert_eq!(w.folders[0].last_report().as_ref(), Some(&reports[0]))
    }
}

/// A program changes a file and leaves its size and times alone, as writes through memory can. No event and no look
/// finds that. The weekly comparison does, and then it goes over like any other change.
#[test]
#[cfg(unix)]
fn a_silent_change() {
    for l in 0..2 {
        let mut w = World::new(1 << 20);
        for i in 0..40 {
            w.save(0, &format!("{}/{i}", i % 3), &format!("{i:04}"))
        }
        w.connect(true);
        w.wait(Duration::from_secs(4000));
        assert_eq!(w.files(0), w.files(1));
        w.silent(l, "1/7", "7000");
        w.wait(Duration::from_secs(100_000));
        assert_ne!(w.files(0), w.files(1), "the daily look does not find it");
        w.week();
        w.wait(Duration::from_secs(8000));
        assert_eq!(w.files(0), w.files(1), "{l}");
        assert_eq!(w.files(0)["1/7"], "7000");
        for f in &w.folders {
            assert!(f.done() && f.denied_now().is_empty() && f.questions().is_empty());
            assert_eq!(f.last_report().unwrap().differ.len(), 1)
        }
        // A difference that no reading explains is named, until somebody saves the file.
        w.week();
        w.lie = Some(Some(Some(syncia_core::Hash([7; 32]))));
        w.wait(Duration::from_secs(8000));
        w.lie = None;
        for f in &w.folders {
            assert_eq!(f.denied_now().iter().map(|d| d.0.bytes()).collect::<Vec<_>>(), [b"0/0"])
        }
        w.save(1, "0/0", "new");
        w.wait(Duration::from_secs(60));
        assert!(w.folders.iter().all(|f| f.done() && f.denied_now().is_empty()))
    }
}

fn git(at: &File, args: &[&str]) -> String {
    let out = std::process::Command::new("git").current_dir(at).args(["-c", "user.name=V", "-c", "user.email=v@example.com", "-c", "core.autocrlf=false"]).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim_end().into()
}
/// A repository with files of all sizes goes over a connection that breaks, and comes whole or not at all.
#[test]
fn a_repository() {
    let mut w = World::new(1 << 20);
    let [a, b] = [0, 1].map(|l| w.roots[l].join("p"));
    fs::create_dir(&a).unwrap();
    git(&a, &["init", "-q", "-b", "main"]);
    let mut dice = Dice(3);
    for i in 0..400 {
        let long = [10, 3000, 300_000, 1_500_000][if i % 100 == 0 { 2 + i / 100 % 2 } else { i % 2 }];
        fs::create_dir_all(a.join(format!("d{}", i % 7))).unwrap();
        fs::write(a.join(format!("d{}/{i}", i % 7)), (0..long).map(|_| b'a' + dice.roll(26) as u8).collect::<Vec<_>>()).unwrap();
        if i % 200 == 199 {
            git(&a, &["add", "."]);
            git(&a, &["commit", "-qm", "more"]);
        }
        if i == 200 {
            git(&a, &["gc", "-q"]);
        }
    }
    for _ in 0..60 {
        w.connect(true);
        for _ in 0..20 {
            w.deliver(6);
            let Some(at) = (0..2).filter_map(|l| w.folders[l].next()).min().filter(|_| w.wire.is_empty()) else { continue };
            w.now = w.now.max(at);
            (0..2).for_each(|l| w.step(l, Event::Tick))
        }
        w.connect(false);
        assert!(!b.join(".git/HEAD").exists() || git(&b, &["status", "--porcelain"]).is_empty());
        assert!(b.join(".git/HEAD").exists() || !b.join("d1").exists())
    }
    w.connect(true);
    w.wait(Duration::from_secs(120));
    assert!(w.folders[0].done() && w.folders[1].done(), "{:?} {:?}", w.folders[0].denied(), w.folders[1].denied());
    let says = |at: &File| ["log", "status", "fsck"].map(|c| git(at, &[c]));
    assert_eq!(says(&a), says(&b));
    let files = |l| { let mut f = w.files(l); f.retain(|n, _| !n.contains("/.git/")); f };
    assert!(files(0) == files(1) && files(0).len() == 400);
    // One commit costs little.
    w.sent = 0;
    fs::write(b.join("d1/1"), "new").unwrap();
    git(&b, &["commit", "-qam", "small"]);
    w.step(1, Event::Changed);
    w.wait(Duration::from_secs(20));
    assert_eq!(says(&a), says(&b));
    assert!(w.sent < 60, "{}", w.sent);
}

fn repo_on_both(w: &mut World) -> [PathBuf; 2] {
    let both = [0, 1].map(|l| w.roots[l].join("p"));
    fs::create_dir(&both[0]).unwrap();
    git(&both[0], &["init", "-q", "-b", "main"]);
    for name in ["f", "g", "h"] {
        fs::write(both[0].join(name), "1\n").unwrap()
    }
    git(&both[0], &["add", "."]);
    git(&both[0], &["commit", "-qm", "1"]);
    w.step(0, Event::Called("Aria".into()));
    w.step(1, Event::Called("Valeria".into()));
    w.connect(true);
    changed(w);
    assert!(w.folders[0].done() && w.folders[1].done());
    both
}
fn changed(w: &mut World) {
    (0..2).for_each(|l| w.step(l, Event::Changed));
    w.wait(Duration::from_secs(40))
}
fn commit(at: &File, name: &str, text: &str) {
    fs::write(at.join(name), text).unwrap();
    git(at, &["add", "."]);
    git(at, &["commit", "-qm", text.trim()]);
}
/// Both laptops worked in the same repository. A person picks one, or merges with git, and then there is nothing to pick.
#[test]
fn a_repository_with_a_question() {
    let mut w = World::new(1 << 20);
    let [a, b] = repo_on_both(&mut w);
    let apart = |w: &mut World, more: &str| {
        w.connect(false);
        commit(&a, "f", &format!("aria{more}\n"));
        commit(&b, "g", &format!("valeria{more}\n"));
        w.connect(true);
        changed(w)
    };
    let same = |w: &World| {
        assert!(w.folders[0].done() && w.folders[1].done(), "{:?} {:?} {:?}", w.folders[0].state(), w.folders[1].state(), w.folders[1].questions());
        for c in ["log", "status", "branch"] {
            assert_eq!(git(&a, &[c, "-a"][..if c == "branch" { 2 } else { 1 }]), git(&b, &[c, "-a"][..if c == "branch" { 2 } else { 1 }]))
        }
        assert_eq!(git(&a, &["fsck", "--no-dangling"]), git(&b, &["fsck", "--no-dangling"]))
    };
    apart(&mut w, "");
    let q = w.folders[0].questions();
    assert_eq!(q.iter().map(|q| String::from_utf8_lossy(q.path.bytes()).into_owned()).collect::<Vec<_>>(), ["p/.git"]);
    assert_eq!(git(&a, &["log", "-1", "--format=%s", "aria/main"]), "valeria");
    assert_eq!(git(&b, &["log", "-1", "--format=%s", "valeria/main"]), "aria");
    let text = String::from_utf8(w.folders[0].saved(&q[0].path, q[0].here.unwrap()).unwrap().bytes.unwrap()).unwrap();
    assert!(text.starts_with("Branch main\n\nCommits:\n") && text.contains(" aria\n"), "{text}");
    // Work goes on, and the question stays.
    commit(&a, "h", "more\n");
    changed(&mut w);
    assert_eq!(w.folders[1].questions().len(), 1);
    w.answer(1, Keep::Mine);
    changed(&mut w);
    same(&w);
    assert_eq!(git(&a, &["log", "-1", "--format=%s"]), "valeria");
    assert!(git(&a, &["for-each-ref", "refs/syncia"]).contains(&git(&a, &["rev-parse", "main@{1}"])));
    assert!(git(&a, &["branch", "-r"]).is_empty());

    // A merge on one of them ends it.
    apart(&mut w, " 2");
    git(&b, &["merge", "-q", "--no-edit", "valeria/main"]);
    changed(&mut w);
    same(&w);
    assert!(git(&a, &["log", "--format=%s"]).contains("aria 2"), "{}", git(&a, &["log", "--format=%s"]));

    // Not while the other one has something that is not committed.
    apart(&mut w, " 3");
    fs::write(a.join("new"), "mine").unwrap();
    git(&b, &["merge", "-q", "--no-edit", "valeria/main"]);
    changed(&mut w);
    assert_eq!(w.folders[0].questions().len(), 1);
    fs::remove_file(a.join("new")).unwrap();
    changed(&mut w);
    same(&w);

    // They went back on purpose, and we went on: nobody but a person can know.
    w.connect(false);
    git(&a, &["reset", "-q", "--hard", "HEAD~"]);
    commit(&b, "h", "on top\n");
    w.connect(true);
    changed(&mut w);
    assert_eq!(w.folders[0].questions().len(), 1);
    w.answer(0, Keep::Mine);
    changed(&mut w);
    same(&w);

    // The same for branches that nobody has open.
    for x in [&a, &b] {
        git(x, &["branch", "side"]);
    }
    changed(&mut w);
    w.connect(false);
    for (x, text) in [(&a, "sa\n"), (&b, "sb\n")] {
        git(x, &["checkout", "-q", "side"]);
        commit(x, "f", text);
        git(x, &["checkout", "-q", "main"]);
    }
    w.connect(true);
    changed(&mut w);
    assert_eq!(w.folders[0].questions().iter().map(|q| String::from_utf8_lossy(q.path.bytes()).into_owned()).collect::<Vec<_>>(), ["p/.git/refs/heads/side"]);
    let tip = git(&a, &["commit-tree", "-p", "side", "-p", "aria/side", "-m", "both", "side^{tree}"]);
    git(&a, &["branch", "-f", "side", &tip]);
    changed(&mut w);
    same(&w);
    assert_eq!(git(&b, &["rev-parse", "side"]), tip);
}

/// Somebody commits on both laptops all the time while repositories land on them. No commit is lost, and none has a change that its
/// author did not make: git may have read the old index just before a landing.
#[test]
fn a_repository_that_never_rests() {
    let mut w = World::new(1 << 20);
    let both = repo_on_both(&mut w);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let on = || !stop.load(std::sync::atomic::Ordering::Relaxed);
    let secs = std::env::var("SECONDS").map_or(5, |s| s.parse().unwrap());
    let (mut merges, mut made) = (0, vec![]);
    std::thread::scope(|s| {
        let work = |l: usize| {
            let at = both[l].clone();
            move || {
                let mut made = vec![];
                for i in 0.. {
                    if !on() {
                        break;
                    }
                    let name = format!("{}{}", ["a", "v"][l], i % 5);
                    fs::write(at.join(&name), i.to_string()).unwrap();
                    git(&at, &["add", &name]);
                    git(&at, &["status"]);
                    // Only what was added, as a person would see it.
                    if !git(&at, &["commit", "-qm", &format!("{l} {i}"), "--", &name]).contains("fatal") {
                        made.push(format!("{l} {i}"))
                    }
                    std::thread::sleep(Duration::from_millis([400, 90][(i / 20 + l) % 2]))
                }
                made
            }
        };
        let work = [s.spawn(work(0)), s.spawn(work(1))];
        let end = std::time::Instant::now() + Duration::from_secs(secs);
        while std::time::Instant::now() < end {
            (0..2).for_each(|l| w.step(l, Event::Changed));
            w.wait(Duration::from_secs(5));
            for l in 0..2 {
                if merges % 2 == l && w.folders[l].questions().iter().any(|q| q.path.bytes() == b"p/.git") {
                    git(&both[l], &["merge", "-q", "--no-edit", if l == 0 { "aria/main" } else { "valeria/main" }]);
                    merges += 1
                }
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        made = work.into_iter().map(|w| w.join().unwrap()).collect()
    });
    for _ in 0..4 {
        changed(&mut w);
        if !w.folders[1].questions().is_empty() {
            git(&both[1], &["add", "."]);
            git(&both[1], &["commit", "-qm", "rest"]);
            git(&both[0], &["add", "."]);
            git(&both[0], &["commit", "-qm", "rest"]);
            changed(&mut w);
            git(&both[1], &["merge", "-q", "--no-edit", "valeria/main"]);
        }
    }
    assert!(w.folders[0].done() && w.folders[1].done(), "{:?}", w.folders[0].questions());
    println!("{} and {} commits, {merges} merges", made[0].len(), made[1].len());
    assert!(merges > 0 && made.iter().all(|m| m.len() > 5));
    for at in &both {
        assert_eq!(git(at, &["fsck", "--no-dangling"]), "");
        let log = git(at, &["log", "--all", "--format=%s"]);
        let log: BTreeSet<&str> = log.lines().collect();
        for (l, m) in made.iter().flatten().map(|m| (m[..1].parse::<usize>().unwrap(), m)) {
            // One that git refused, because a landing had the lock, is not there anywhere.
            assert!(log.contains(&m[..]) || git(&both[l], &["log", "--all", "--reflog", "--format=%s"]).lines().all(|s| s != m), "{m} is lost")
        }
        for id in git(at, &["log", "--all", "--no-merges", "--format=%H %s"]).lines().filter(|l| l[41..].starts_with(['0', '1']) && l.len() > 42) {
            let files = git(at, &["show", "--format=", "--name-only", &id[..40]]);
            assert!(files.lines().all(|f| f.starts_with(["a", "v"][id[41..42].parse::<usize>().unwrap()])), "{id}: {files}")
        }
    }
}

//! Two `Folder`s on real folders, with a clock that only the test moves, and a connection that breaks.
use std::{collections::{BTreeMap, VecDeque}, fs, path::{Path as File, PathBuf}, time::Duration};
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
}
fn folder(root: &File, l: usize, large: u64) -> Folder {
    let options = Options { packs: 1 << 20, large, patience: Duration::from_millis(100), pads: 2, ..Options::default() };
    Folder::new(root.into(), root.with_extension("side"), [Side::Leader, Side::Follower][l], options, || Box::new(|| ()))
}
impl World {
    fn new(large: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let roots = ["valeria", "aria"].map(|n| dir.path().join(n));
        for r in &roots {
            fs::create_dir(r).unwrap();
            Place::open(r, &r.with_extension("side"), Options { packs: 1 << 20, ..Options::default() }).unwrap().pair(syncia_core::Id(1)).unwrap()
        }
        let folders = [folder(&roots[0], 0, large), folder(&roots[1], 1, large)];
        World { _dir: dir, roots, folders, now: Time::ZERO, link: 0, up: false, wire: VecDeque::new(), sent: 0 }
    }
    fn step(&mut self, l: usize, event: Event) {
        for talk in self.folders[l].step(self.now, event) {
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
        loop {
            self.deliver(u64::MAX);
            let Some((at, l)) = (0..2).filter_map(|l| Some((self.folders[l].next()?, l))).min().filter(|x| x.0 <= end) else { break };
            self.now = self.now.max(at);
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
    fn files(&self, l: usize) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let mut left = vec![self.roots[l].clone()];
        while let Some(dir) = left.pop() {
            for e in fs::read_dir(dir).unwrap() {
                let at = e.unwrap().path();
                if at.is_dir() {
                    left.push(at)
                } else {
                    out.insert(at.strip_prefix(&self.roots[l]).unwrap().to_str().unwrap().replace('\\', "/"), fs::read_to_string(&at).unwrap());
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

/// Everything at random: saves, cut connections, programs that end, time that passes.
#[test]
fn wild() {
    let seeds = std::env::var("SEEDS").map_or(24, |s| s.parse().unwrap());
    std::thread::scope(|s| {
        for t in 0..4 {
            s.spawn(move || (t..seeds).step_by(4).for_each(one));
        }
    })
}
fn one(seed: u64) {
    let mut dice = Dice(seed * 7919 + 3);
    let large = if seed % 2 == 0 { 6 } else { 1 << 20 };
    let mut w = World::new(large);
    for i in 0..80 {
        let l = dice.roll(2) as usize;
        let path = ["a", "b/c", "b/d", "e/f/g"][dice.roll(4) as usize];
        match dice.roll(10) {
            0..3 => w.save(l, path, &format!("{seed}.{i}")),
            3 => {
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
            _ => w.wait(Duration::from_millis(dice.roll(9000))),
        }
    }
    w.connect(true);
    for _ in 0..4 {
        w.wait(Duration::from_secs(40));
        w.answer(0, Keep::Mine)
    }
    w.wait(Duration::from_secs(40));
    assert_eq!(w.files(0), w.files(1), "seed {seed}");
    for f in &w.folders {
        assert!(f.done(), "seed {seed}: {:?}, {:?}, {:?}, {:?}", f.state(), f.theirs, f.questions(), f.error)
    }
}

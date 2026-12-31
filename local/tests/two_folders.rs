//! The core on real files: two folders on this machine play the two laptops. The program is ended at every single step.
//! What only a power cut does is left to the simulator and to `cut_write` and `cut_check`, which `tools/powercut` runs in a virtual machine.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::{Path as File, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use syncia_core::{At, Change, Changes, Disk, Engine, Env, Hash, Head, Id, Keep, Moved, Msg, Pack, Past, Path, Put, Res, Row, Seen, Side, Sig, Stop, Store};
use syncia_local::{Body, Options, Place, Want, BLOCK};

const SIDES: [Side; 2] = [Side::Leader, Side::Follower];

/// Ends the program after so many steps.
struct Stopping<'a> {
    place: &'a mut Place,
    left: &'a mut u32,
    crashed: bool,
}
impl Stopping<'_> {
    fn step(&mut self) -> Res<()> {
        *self.left = self.left.checked_sub(1).ok_or(Stop)?;
        Ok(())
    }
}
macro_rules! steps {
    ($($name:ident($($arg:ident: $of:ty),*) -> $out:ty;)*) => {
        $(fn $name(&mut self, $($arg: $of),*) -> Res<$out> {
            self.step()?;
            let start = Instant::now();
            let out = self.place.$name($($arg),*);
            spent(stringify!($name), start);
            out
        })*
    };
}
/// A flush can be left out on purpose, to see that the power-cut test finds it.
macro_rules! flushes {
    ($($name:ident)*) => {
        $(fn $name(&mut self) -> Res<()> {
            self.step()?;
            if MISTAKE.as_deref() == Some(stringify!($name)) {
                return Ok(());
            }
            let start = Instant::now();
            let out = self.place.$name();
            spent(stringify!($name), start);
            out
        })*
    };
}
static MISTAKE: LazyLock<Option<String>> = LazyLock::new(|| std::env::var("CUT_MISTAKE").ok());
macro_rules! asks {
    ($($name:ident($($arg:ident: $of:ty),*) -> $out:ty;)*) => {
        $(fn $name(&self, $($arg: $of),*) -> $out {
            self.place.$name($($arg),*)
        })*
    };
}
impl Disk for Stopping<'_> {
    type Body = Body;
    steps! {
        changes() -> Changes;
        stat(at: &At) -> Option<Sig>;
        look(at: &At) -> Option<Seen>;
        read(at: &At) -> Option<Body>;
        write(at: &At, body: &Body) -> ();
        ready(no: u64, paths: &[&Path]) -> ();
        ready_paths(no: u64) -> Vec<Path>;
        rename(from: &At, to: &At) -> Moved;
        remove(at: &At) -> ();
        keep(from: &At, path: Option<&Path>) -> Option<At>;
        in_use(at: &At) -> bool;
        damaged(at: &At, body: &Body) -> bool;
        leftovers() -> Vec<At>;
        add_pack(pack: Pack<Body>) -> ();
        drop_packs(no: u64) -> ();
    }
    flushes!(flush harden flush_packs);
    fn packs(&mut self) -> Vec<u64> {
        self.place.packs()
    }
    fn room(&self, puts: &[Put]) -> usize {
        self.place.room(puts)
    }
    fn pack(&mut self, no: u64) -> Option<Pack<Body>> {
        self.place.pack(no)
    }
}
impl Store for Stopping<'_> {
    asks! {
        head() -> Head;
        row(path: &Path) -> Row;
        rows() -> Vec<(Path, Row)>;
        open_rows() -> Vec<(Path, Row)>;
        had(path: &Path, hash: &Hash) -> bool;
        past() -> Vec<Past>;
        untold(again: Option<Id>) -> Vec<Past>;
        points() -> Vec<Id>;
        first_point() -> Option<Id>;
    }
    steps! {
        commit(change: Change) -> ();
    }
    flushes!(flush_records);
}
impl Env for Stopping<'_> {
    fn random(&mut self) -> Id {
        self.place.random()
    }
    fn crashed(&self) -> bool {
        self.crashed || self.place.crashed()
    }
}

/// How long each kind of step took: calls and milliseconds.
static SPENT: Mutex<BTreeMap<&str, (u32, f64)>> = Mutex::new(BTreeMap::new());
fn spent(name: &'static str, start: Instant) {
    let mut all = SPENT.lock().unwrap();
    let e = all.entry(name).or_default();
    *e = (e.0 + 1, e.1 + start.elapsed().as_secs_f64() * 1e3)
}

struct Laptop {
    root: PathBuf,
    side: PathBuf,
    on: Option<(Place, Engine)>,
    /// Treat the next start as one after a power cut that happened to take nothing.
    crashed: bool,
}
struct Pair {
    _dir: Option<tempfile::TempDir>,
    laptops: [Laptop; 2],
    session: u64,
    options: Options,
    /// Only what the system names is looked at, not every file each time.
    watched: bool,
    /// A round ends without a checkpoint, as in the seconds after it: only the batch file keeps what arrived.
    open_end: bool,
    /// Large files that a laptop lacked in the last round.
    wants: Vec<(usize, Want)>,
    /// Blocks that were sent.
    blocks: usize,
}
impl Pair {
    fn new(coarse: bool) -> Self {
        Self::inside(tempfile::tempdir().unwrap(), coarse)
    }
    fn inside(dir: tempfile::TempDir, coarse: bool) -> Self {
        let options = Options { patience: Duration::from_millis(200), packs: 1 << 20, large: if coarse { 6 } else { 1 << 20 }, pads: 2, log: 1 << 16, coarse, read_only: false };
        let pair = Self::at(dir.path(), options, true);
        Pair { _dir: Some(dir), ..pair }
    }
    fn at(dir: &File, options: Options, new: bool) -> Self {
        let laptops = ["valeria", "aria"].map(|name| {
            let (root, side) = (dir.join(name), dir.join(format!("{name}.syncia")));
            if new {
                fs::create_dir(&root).unwrap();
                Place::open(&root, &side, options).unwrap().pair(Id(1)).unwrap()
            }
            Laptop { root, side, on: None, crashed: false }
        });
        // The connections of an earlier run had lower numbers.
        Pair { _dir: None, laptops, session: if new { 0 } else { 1 << 32 }, options, watched: true, open_end: false, wants: vec![], blocks: 0 }
    }
    fn save(&self, l: usize, path: &str, text: &str) {
        let at = self.laptops[l].root.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap()
    }
    fn delete(&self, l: usize, path: &str) {
        fs::remove_file(self.laptops[l].root.join(path)).unwrap()
    }
    fn files(&self, l: usize) -> BTreeMap<String, String> {
        tree(&self.laptops[l].root)
    }
    fn text(&self, l: usize, path: &str) -> Option<String> {
        self.files(l).remove(path)
    }
    /// Everything that is still somewhere on this laptop.
    fn anywhere(&self, l: usize) -> BTreeSet<String> {
        let side = &self.laptops[l].side;
        let own = ["history", "work"].into_iter().flat_map(|d| tree(&side.join(d)).into_values());
        self.files(l).into_values().chain(own).collect()
    }
    fn cards(&self) -> Vec<(Path, Row)> {
        self.laptops.iter().flat_map(|l| &l.on).flat_map(|(place, _)| place.open_rows()).filter(|r| r.1.card.is_some()).collect()
    }

    fn end(&mut self) {
        for l in &mut self.laptops {
            l.on = None
        }
    }
    fn step<T>(&mut self, l: usize, left: &mut u32, f: impl FnOnce(&mut Engine, &mut Stopping) -> Res<T>) -> Res<T> {
        let laptop = &mut self.laptops[l];
        if laptop.on.is_none() {
            let place = Place::open(&laptop.root, &laptop.side, self.options);
            if let (Err(e), true) = (&place, std::env::var("SMALL_DISK").is_ok()) {
                println!("not opened: {e}");
                return Err(Stop);
            }
            let mut place = place.unwrap();
            let engine = Engine::start(&mut Stopping { place: &mut place, left, crashed: laptop.crashed }, SIDES[l]);
            check(&place, engine.is_err(), left);
            laptop.on = Some((place, engine?));
            if self.watched {
                laptop.on.as_mut().unwrap().0.watch(|| ()).unwrap()
            }
            laptop.crashed = false
        }
        let (place, engine) = laptop.on.as_mut().unwrap();
        let r = f(engine, &mut Stopping { place, left, crashed: false });
        check(place, r.is_err(), left);
        r
    }
    fn round(&mut self, left: &mut u32) -> Res<()> {
        self.round_only(left)?;
        self.fetch(u32::MAX);
        Ok(())
    }
    /// Both programs end after `left` steps.
    fn round_only(&mut self, left: &mut u32) -> Res<()> {
        self.session += 1;
        let session = self.session;
        let mut wire: VecDeque<(usize, Vec<u8>)> = VecDeque::new();
        let pack = |to, msgs: Vec<Msg<Body>>| msgs.into_iter().map(|m| (to, postcard::to_stdvec(&m).unwrap())).collect::<Vec<_>>();
        for l in 0..2 {
            let out = self.step(l, left, |e, env| e.begin(env, session))?;
            wire.extend(pack(1 - l, out))
        }
        while let Some((to, msg)) = wire.pop_front() {
            let mut msg = postcard::from_bytes(&msg).unwrap();
            if let Some((place, _)) = &mut self.laptops[to].on {
                self.wants.extend(place.lacking(&mut msg).unwrap().into_iter().map(|w| (to, w)))
            }
            let out = self.step(to, left, |e, env| e.receive_msg(env, session, msg))?;
            wire.extend(pack(1 - to, out))
        }
        for l in if self.open_end { 0..0 } else { 0..2 } {
            self.step(l, left, |e, env| if session % 2 == 0 { e.tidy(env) } else { e.checkpoint(env) })?
        }
        Ok(())
    }
    /// The large files, until the connection ends after `left` blocks.
    fn fetch(&mut self, mut left: u32) {
        for (l, want) in std::mem::take(&mut self.wants) {
            let [a, b] = &mut self.laptops;
            let (here, there) = if l == 0 { (a, b) } else { (b, a) };
            let (Some((here, _)), Some((there, _))) = (&mut here.on, &mut there.on) else { continue };
            let Some(sums) = there.sums(&want, 0, u32::MAX).unwrap() else { continue };
            let mut all = true;
            for i in here.missing(&want, 0, &sums).unwrap() {
                match there.block(&want, i).unwrap().filter(|_| left > 0) {
                    Some(block) => {
                        let r = here.add_block(&want, i, &block);
                        all &= r.is_ok();
                        assert!(r.is_ok() || std::env::var("SMALL_DISK").is_ok(), "{r:?}")
                    }
                    None => all = false,
                }
                left = left.saturating_sub(1);
                self.blocks += 1
            }
            if all {
                here.complete(&want).unwrap();
            }
        }
    }
    fn sync(&mut self) {
        for _ in 0..4 {
            self.round(&mut u32::MAX.clone()).unwrap()
        }
    }
    fn choose(&mut self, l: usize, path: &str, keep: Keep) {
        assert!(self.step(l, &mut u32::MAX.clone(), |e, env| e.choose(env, &Path::new(path.as_bytes()), keep)).unwrap())
    }
}
fn check(place: &Place, stopped: bool, left: &mut u32) {
    if let Some(e) = place.error() {
        if e.to_string().contains(syncia_local::REPAIR) {
            println!("REPAIR"); // for tools/powercut: the file system itself is damaged
        }
        assert!(std::env::var("SMALL_DISK").is_ok(), "{e}");
        if std::env::var("SHOW").is_ok() {
            println!("{e}")
        }
        *left = 0
    }
    assert!(!stopped || *left == 0, "stopped without a reason")
}
fn tree(top: &File) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut left = vec![top.to_path_buf()];
    while let Some(dir) = left.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten() {
            let at = e.unwrap().path();
            if at.is_symlink() {
                continue;
            }
            if at.is_dir() {
                left.push(at)
            } else {
                out.insert(at.strip_prefix(top).unwrap().to_str().unwrap().replace('\\', "/"), String::from_utf8_lossy(&fs::read(&at).unwrap()).into());
            }
        }
    }
    out
}

#[test]
fn everyday_work() {
    for coarse in [false, true] {
        let mut p = Pair::new(coarse);
        p.save(0, "notes.txt", "one");
        p.save(0, "src/deep/main.rs", "fn main() {}");
        p.save(1, "only here.txt", "aria's");
        p.sync();
        assert_eq!(p.files(0), p.files(1));
        assert_eq!(p.files(0).len(), 3);

        p.save(1, "notes.txt", "two");
        p.delete(0, "only here.txt");
        p.sync();
        assert_eq!(p.files(0), p.files(1));
        assert_eq!(p.text(0, "notes.txt").as_deref(), Some("two"));
        assert_eq!(p.files(1).len(), 2);
        assert!(p.anywhere(0).contains("one"), "old version kept");
        assert!(p.anywhere(1).contains("aria's"), "deleted file kept");

        // Both changed it: nothing moves until somebody answers.
        p.save(0, "notes.txt", "valeria's");
        p.save(1, "notes.txt", "aria's");
        p.sync();
        assert_eq!((p.text(0, "notes.txt").unwrap(), p.text(1, "notes.txt").unwrap()), ("valeria's".into(), "aria's".into()));
        assert_eq!(p.cards().len(), 2);
        p.choose(0, "notes.txt", Keep::Theirs);
        p.sync();
        assert_eq!(p.files(0), p.files(1));
        assert_eq!(p.text(0, "notes.txt").as_deref(), Some("aria's"));
        assert!(p.anywhere(0).contains("valeria's") && p.cards().is_empty());

        // Nothing is left over once it is quiet.
        p.sync();
        for l in &p.laptops {
            assert!(tree(&l.side.join("work")).is_empty() && fs::read_dir(l.side.join("work")).unwrap().next().is_none())
        }
        for l in &mut p.laptops {
            l.on.take().unwrap().0.close().unwrap()
        }
        p.sync();
        assert!(p.cards().is_empty())
    }
}

/// The program ends at every single step of a sync that brings a new file, an edit and a deletion both ways, and then
/// at every eighth step of the repair as well.
#[test]
fn ended_at_every_step() {
    let mut total = 0;
    for (crashed, large) in [(false, false), (true, false), (false, true), (true, true)] {
        for stop in 0.. {
            let mut p = Pair::new(large);
            for l in 0..2 {
                p.save(l, &format!("{l}/edit"), &format!("old {l}"));
                p.save(l, &format!("{l}/delete"), &format!("gone {l}"));
            }
            p.sync();
            for l in 0..2 {
                p.save(l, &format!("{}/edit", 1 - l), &format!("new {l}"));
                p.delete(l, &format!("{}/delete", 1 - l));
                p.save(l, &format!("{l}/more/new"), &format!("made {l}"))
            }
            let want = p.files(0).into_iter().filter(|x| !x.0.starts_with("0/")).chain(p.files(1).into_iter().filter(|x| !x.0.starts_with("1/")));
            let mut want: BTreeMap<_, _> = want.filter(|x| !x.0.ends_with("delete")).collect();
            for l in 0..2 {
                want.insert(format!("{l}/more/new"), format!("made {l}"));
            }

            // What Syncia had not read before a power cut may be what the cut left, so it would ask.
            for l in 0..2 {
                p.step(l, &mut u32::MAX.clone(), |e, env| e.notice(env)).unwrap()
            }
            if large {
                p.round(&mut u32::MAX.clone()).unwrap(); // now they are here, and the next round puts them in place
            }
            let mut left = stop;
            let ended = p.round(&mut left).is_err();
            total += 1;
            let mut again = stop * 8 % 60;
            for l in &mut p.laptops {
                l.crashed = crashed
            }
            if ended {
                p.end();
                let _ = p.round(&mut again);
                p.end();
            }
            p.sync();
            assert!(p.cards().is_empty(), "question after stop {stop}, crashed {crashed}: {:?}", p.cards());
            assert_eq!(p.files(0), want, "stop {stop}, crashed {crashed}");
            assert_eq!(p.files(1), want, "stop {stop}, crashed {crashed}");
            for l in 0..2 {
                let all = p.anywhere(l);
                assert!(all.contains(&format!("old {l}")) && all.contains(&format!("gone {l}")), "stop {stop}: {all:?}")
            }
            if !ended {
                break;
            }
        }
    }
    assert!(total > 200, "{total} runs")
}

struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(0x5851F42D4C957F2D).wrapping_add(0x14057B7EF767814F);
        (self.0 >> 33) % n
    }
}

/// Anybody does anything, the programs end at any moment. What was once on a laptop and was not overwritten or deleted
/// there by a person is still somewhere on it.
#[test]
fn nothing_is_lost() {
    let seeds = std::env::var("SEEDS").map_or(40, |s| s.parse().unwrap());
    std::thread::scope(|s| {
        for t in 0..4 {
            s.spawn(move || (t..seeds).step_by(4).for_each(wild));
        }
    })
}
fn wild(seed: u64) {
    let mut p = Pair::new(seed % 2 == 1);
    let mut dice = Dice(seed * 1_000_003 + 7);
    let mut held: [BTreeSet<String>; 2] = Default::default();
    for step in 0..60 {
        let (l, path) = (dice.roll(2) as usize, ["a", "b/c", "b/d", "e/f/g"][dice.roll(4) as usize]);
        match dice.roll(10) {
            0..4 => {
                if let Some(old) = p.text(l, path) {
                    held[l].remove(&old);
                }
                p.save(l, path, &format!("{seed}.{step}"))
            }
            4 => {
                if let Some(old) = p.text(l, path) {
                    held[l].remove(&old);
                    p.delete(l, path)
                }
            }
            5..7 => {
                let stopped = p.round(&mut (dice.roll(180) as u32)).is_err();
                if stopped {
                    p.end();
                    for x in &mut p.laptops {
                        x.crashed = dice.roll(3) == 0
                    }
                }
            }
            7 => {
                let cards = p.cards();
                if !cards.is_empty() && p.laptops.iter().all(|l| l.on.is_some()) {
                    let card = &cards[dice.roll(cards.len() as u64) as usize].0;
                    let keep = if dice.roll(2) == 0 { Keep::Mine } else { Keep::Theirs };
                    let _ = p.step(l, &mut u32::MAX.clone(), |e, env| e.choose(env, card, keep));
                }
            }
            _ => p.sync(),
        }
        for l in 0..2 {
            held[l].extend(p.files(l).into_values());
            let all = p.anywhere(l);
            if let Some(lost) = held[l].iter().find(|x| !all.contains(*x)) {
                panic!("seed {seed}, step {step}: {lost} is nowhere on laptop {l}")
            }
        }
    }
    for _ in 0..4 {
        p.sync();
        for (path, row) in p.cards() {
            if row.choice.is_none() {
                let _ = p.step(0, &mut u32::MAX.clone(), |e, env| e.choose(env, &path, Keep::Mine));
            }
        }
    }
    p.sync();
    assert!(p.cards().is_empty(), "seed {seed}: {:?}", p.cards());
    assert_eq!(p.files(0), p.files(1), "seed {seed}")
}

/// Another program saves the very file that is being replaced, at a random moment, in one of the ways programs do.
#[test]
fn saved_during_a_landing() {
    let rounds = std::env::var("ROUNDS").map_or(400, |s| s.parse().unwrap());
    std::thread::scope(|s| {
        for t in 0..3 {
            s.spawn(move || collide(t, rounds));
        }
    })
}
fn collide(kind: u64, rounds: u64) {
    use std::io::{Seek, Write};
    let mut p = Pair::new(kind == 0);
    let mut dice = Dice(kind + 1);
    let (mut asked, mut slowest) = (0, Duration::from_millis(3));
    p.save(0, "f", "start");
    p.sync();
    for i in 0..rounds {
        let mine = format!("{kind}.{i} from this program");
        p.save(0, "f", &format!("{kind}.{i} arrives"));
        let at = p.laptops[1].root.join("f");
        let wait = Duration::from_nanos(dice.roll(slowest.as_nanos() as u64));
        let began = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| {
                let early = (kind == 2).then(|| fs::File::options().write(true).open(&at).ok()).flatten();
                std::thread::sleep(wait);
                match (kind, early) {
                    (0, _) => {
                        // As most editors do.
                        let temp = at.with_extension("tmp");
                        fs::write(&temp, &mine).unwrap();
                        fs::rename(&temp, &at).unwrap()
                    }
                    (2, Some(mut file)) => {
                        file.rewind().unwrap();
                        file.write_all(mine.as_bytes()).unwrap();
                        file.set_len(mine.len() as u64).unwrap()
                    }
                    _ => fs::write(&at, &mine).unwrap(),
                }
            });
            p.round(&mut u32::MAX.clone()).unwrap();
            slowest = (slowest * 7 + began.elapsed()) / 8 // without the time that the other program sleeps
        });
        assert!(p.anywhere(1).contains(&mine), "kind {kind}, round {i}: the save is gone; there is {:?}", p.anywhere(1));
        p.sync();
        assert!(p.anywhere(1).contains(&mine), "kind {kind}, round {i}: the save is gone after a while");
        let cards = p.cards();
        if cards.is_empty() {
            assert_eq!(p.files(0), p.files(1));
            assert_eq!(p.text(1, "f"), Some(mine), "kind {kind}, round {i}: replaced, and nobody was told")
        } else {
            asked += 1;
            for (path, _) in cards {
                let _ = p.step(1, &mut u32::MAX.clone(), |e, env| e.choose(env, &path, Keep::Mine));
            }
            p.sync();
            p.sync();
            assert_eq!(p.files(0), p.files(1), "{:?}", p.cards())
        }
        for l in 0..2 {
            let _ = fs::remove_dir_all(p.laptops[l].side.join("history"));
        }
    }
    println!("kind {kind}: {rounds} landings, {asked} questions, a sync takes {slowest:?}")
}

/// A file that nobody may read or move is neither lost nor deleted on the other laptop, and the rest goes on.
#[test]
fn locked_files() {
    let mut p = Pair::new(false);
    for name in ["theirs changes", "mine changes", "new", "free"] {
        if name != "new" {
            p.save(1, name, "old");
        }
    }
    p.sync();
    p.save(1, "new", "made");
    p.save(1, "mine changes", "edited");
    p.save(0, "theirs changes", "arrives");
    p.save(0, "free", "arrives");
    let locked: Vec<_> = ["theirs changes", "mine changes", "new"].iter().map(|name| Locked::new(&p.laptops[1].root.join(name))).collect();
    if locked.iter().any(|l| l.is_none()) {
        return; // root may read everything
    }
    p.sync();
    assert_eq!(p.text(0, "mine changes").as_deref(), Some("old"), "not deleted");
    assert_eq!(p.text(0, "new"), None);
    assert_eq!(p.laptops[1].on.as_ref().unwrap().0.denied().len(), 3);
    drop(locked);
    assert_eq!(p.text(1, "theirs changes").as_deref(), Some("old"));
    assert_eq!(p.text(1, "free").as_deref(), Some("arrives"));
    p.sync();
    assert_eq!(p.files(0), p.files(1));
    assert_eq!(p.files(0).into_values().collect::<Vec<_>>(), ["arrives", "edited", "made", "arrives"]);
    assert!(p.cards().is_empty() && p.laptops[1].on.as_ref().unwrap().0.denied().len() == 0)
}
#[cfg(unix)]
struct Locked(PathBuf);
#[cfg(unix)]
impl Locked {
    fn new(at: &File) -> Option<Self> {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(at, fs::Permissions::from_mode(0)).unwrap();
        let locked = Locked(at.into());
        fs::read(at).is_err().then_some(locked)
    }
}
#[cfg(unix)]
impl Drop for Locked {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&self.0, fs::Permissions::from_mode(0o644)).unwrap()
    }
}
#[cfg(windows)]
struct Locked(#[allow(dead_code)] fs::File);
#[cfg(windows)]
impl Locked {
    fn new(at: &File) -> Option<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        Some(Locked(fs::File::options().read(true).share_mode(0).open(at).unwrap()))
    }
}

#[cfg(unix)]
#[test]
fn rights_and_links() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    for large in [false, true] {
        let mut p = Pair::new(large);
        let at = |p: &Pair, l: usize, name: &str| p.laptops[l].root.join(name);
        let mode = |p: &Pair, l: usize, name: &str| fs::metadata(at(p, l, name)).unwrap().permissions().mode() & 0o777;
        let set = |p: &Pair, l: usize, name: &str, mode: u32| fs::set_permissions(at(p, l, name), fs::Permissions::from_mode(mode)).unwrap();
        p.save(0, "run.sh", "echo hello");
        set(&p, 0, "run.sh", 0o755);
        p.save(1, "secret", "a long password");
        set(&p, 1, "secret", 0o600);
        fs::create_dir(at(&p, 0, "d")).unwrap();
        symlink("../run.sh", at(&p, 0, "d/link")).unwrap();
        symlink("nowhere", at(&p, 1, "broken")).unwrap();
        symlink("d", at(&p, 0, "folder")).unwrap();
        p.sync();
        assert_eq!(mode(&p, 1, "run.sh"), 0o755);
        assert_eq!(fs::read_link(at(&p, 1, "d/link")).unwrap(), File::new("../run.sh"));
        assert_eq!(fs::read_link(at(&p, 0, "broken")).unwrap(), File::new("nowhere"));
        assert_eq!(fs::read_link(at(&p, 1, "folder")).unwrap(), File::new("d"));
        // Only the rights change, and the other rights of a file stay as they are on each laptop.
        set(&p, 1, "run.sh", 0o644);
        set(&p, 0, "secret", 0o600);
        p.save(1, "secret", "another long password");
        fs::remove_file(at(&p, 0, "d/link")).unwrap();
        fs::write(at(&p, 0, "d/link"), "a file now, and a longer one").unwrap();
        p.sync();
        assert_eq!(mode(&p, 0, "run.sh"), 0o644);
        assert_eq!((mode(&p, 0, "secret"), mode(&p, 1, "secret")), (0o600, 0o600));
        assert_eq!(p.text(0, "secret").as_deref(), Some("another long password"));
        assert!(fs::symlink_metadata(at(&p, 1, "d/link")).unwrap().is_file());
        assert!(p.cards().is_empty())
    }
}

/// Like `mklink /J`, which needs no rights, or a link on Linux.
fn link(at: &File, to: &File) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, at).unwrap();
    #[cfg(windows)]
    {
        let names = [at, to].map(|p| p.to_str().unwrap().replace('/', "\\"));
        let out = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args(names).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr))
    }
}
/// A folder is moved to another place, and a link is left where it was. Its files are not deleted, wherever it leads.
#[test]
fn moved_behind_a_link() {
    behind_a_link(true)
}
#[test]
fn moved_behind_a_link_unwatched() {
    behind_a_link(false)
}
fn behind_a_link(watched: bool) {
    let mut p = Pair::new(false);
    p.watched = watched;
    for i in 0..5 {
        p.save(0, &format!("d/in/{i}"), &format!("text {i}"))
    }
    p.save(0, "d/out", "beside it");
    p.sync();
    let all = p.files(1);
    let at = p.laptops[0].root.join("d/in");
    let other = p.laptops[0].root.with_file_name("another drive");
    fs::rename(&at, &other).unwrap();
    link(&at, &other);
    p.sync();
    assert_eq!(p.files(1), all, "the link leads to the files, watched {watched}");
    // That drive is not there now.
    fs::rename(&other, other.with_extension("gone")).unwrap();
    println!("behind a link that leads nowhere: {:?}, {:?}", fs::File::open(at.join("1")).err(), fs::read_dir(&at).err());
    p.save(1, "d/in/2", "changed on the other laptop");
    p.save(0, "d/out", "this one still works");
    p.sync();
    let kept = |p: &Pair| p.files(1).into_iter().filter(|f| f.0.starts_with("d/in")).count();
    assert_eq!((kept(&p), p.text(1, "d/out").as_deref()), (5, Some("this one still works")), "the link leads nowhere, watched {watched}");
    fs::rename(other.with_extension("gone"), &other).unwrap();
    // The person takes the files back.
    fs::remove_dir(&at).or_else(|_| fs::remove_file(&at)).unwrap();
    fs::rename(&other, &at).unwrap();
    p.sync();
    assert_eq!(p.files(0), p.files(1));
    assert_eq!((p.files(1).len(), p.text(0, "d/in/2").as_deref()), (6, Some("changed on the other laptop")));
    assert!(p.cards().is_empty(), "{:?}", p.cards())
 }

/// Whole folders come, go and move, and only events say so.
#[test]
fn moved_folders() {
    let mut p = Pair::new(false);
    let number = |name, or| std::env::var(name).map_or(or, |s| s.parse().unwrap());
    let (mut dice, rounds) = (Dice(number("SEED", 5)), number("ROUNDS", 150));
    let mut n = 0;
    p.sync();
    for i in 0..rounds {
        let l = dice.roll(2) as usize;
        let mut done = vec![];
        for _ in 0..1 + dice.roll(4) {
            let root = p.laptops[l].root.clone();
            let mut folder = || root.join(["a", "b", "a/c", "b/c", "a/c/d"][dice.roll(5) as usize]);
            let (one, two) = (folder(), folder());
            match dice.roll(5) {
                0..3 => {
                    n += 1;
                    fs::create_dir_all(&one).unwrap();
                    fs::write(one.join(format!("{}", n % 7)), n.to_string()).unwrap();
                    done.push(format!("{n} into {}", one.display()))
                }
                3 => {
                    let _ = fs::create_dir_all(two.parent().unwrap());
                    let r = fs::rename(&one, &two);
                    done.push(format!("{} to {}: {r:?}", one.display(), two.display()))
                }
                _ => {
                    let r = fs::remove_dir_all(&one);
                    done.push(format!("{} removed: {r:?}", one.display()))
                }
            }
        }
        for _ in 0..2 {
            p.round(&mut u32::MAX.clone()).unwrap()
        }
        assert!(p.cards().is_empty(), "round {i}: {:?}", p.cards());
        if p.files(0) != p.files(1) {
            let was = [p.files(0), p.files(1)];
            p.sync();
            panic!("round {i} on laptop {l}: {done:#?}\n{was:#?}\nthe same after more rounds: {}", p.files(0) == p.files(1))
        }
    }
}

/// More than one batch can hold goes in several, in the same round, and the space for batches does not grow.
/// A folder that is gone, replaced or not mounted: nothing is deleted on the other laptop, and nothing is written there.
#[test]
fn folder_gone() {
    for watched in [false, true] {
        let mut p = Pair::new(false);
        p.watched = watched;
        for i in 0..20 {
            p.save(0, &format!("d/{i}"), &format!("{i}"))
        }
        p.sync();
        let all = p.files(1);
        let (root, side, gone) = (p.laptops[0].root.clone(), p.laptops[0].side.clone(), p.laptops[0].root.with_extension("gone"));
        if cfg!(windows) {
            fs::remove_dir_all(&root).unwrap() // it cannot be renamed while it is watched
        } else {
            fs::rename(&root, &gone).unwrap()
        }
        let (place, _) = p.laptops[0].on.as_mut().unwrap();
        assert!(place.changes().is_err() && place.error().unwrap().to_string().contains("is not there"));
        p.end();
        fs::create_dir(&root).unwrap();
        let e = Place::open(&root, &side, p.options).err().unwrap().to_string();
        assert!(e.contains("not the folder that was synced before"), "{e}");
        // Only when a person says so. Then the files come back, or Syncia asks: it cannot know if they were deleted.
        Place::adopt(&root, &side, p.options).unwrap().pair(Id(1)).unwrap();
        p.save(0, "d/1", "new");
        p.sync();
        assert_eq!(p.files(1), all);
        for (path, _) in p.cards() {
            p.choose(0, std::str::from_utf8(path.bytes()).unwrap(), Keep::Theirs)
        }
        p.sync();
        assert_eq!((p.files(0), p.files(1)), (all.clone(), all))
    }
}

/// A folder that cannot be read: its files are not deleted, and all others are synced.
#[test]
fn unreadable_folder() {
    #[cfg(unix)]
    let shut = |at: &File, how: &str| {
        use std::os::unix::fs::PermissionsExt;
        let mode = if how.is_empty() { 0o755 } else { u32::from_str_radix(how, 8).unwrap() };
        fs::set_permissions(at, fs::Permissions::from_mode(mode)).unwrap()
    };
    #[cfg(windows)]
    let shut = |at: &File, how: &str| {
        let args = if how.is_empty() { vec!["/remove:d", "*S-1-1-0"] } else { vec!["/deny", "*S-1-1-0:(RD,X)"] };
        assert!(std::process::Command::new("icacls").arg(at).args(args).output().unwrap().status.success())
    };
    let ways = if cfg!(windows) { vec!["deny"] } else { vec!["000", "600", "300"] };
    for watched in [false, true] {
        let mut p = Pair::new(false);
        p.watched = watched;
        for name in ["d/1", "d/e/2", "f"] {
            p.save(0, name, name)
        }
        p.sync();
        let dir = p.laptops[0].root.join("d");
        for (i, how) in ways.iter().enumerate() {
            p.save(0, &format!("d/e/new{i}"), how);
            shut(&dir, how);
            if fs::read_dir(&dir).is_ok_and(|mut d| d.all(|e| e.is_ok_and(|e| e.metadata().is_ok()))) {
                println!("not tested: this user may read everything");
                return shut(&dir, "");
            }
            p.end();
            p.save(0, "f", how);
            p.sync();
            assert_eq!((p.files(1).len(), p.cards().len()), (3 + i, 0), "{how}");
            assert_eq!(p.text(1, "f").unwrap(), *how);
            // As soon as it can be read, it is synced again, and watched.
            shut(&dir, "");
            p.sync();
            assert_eq!(p.files(1).len(), 4 + i, "{how}");
            p.save(0, "d/e/2", how);
            p.sync();
            assert_eq!(p.files(0), p.files(1), "{how}")
        }
    }
}

/// The system drops events when there are too many. Then everything is looked at.
#[test]
fn events_dropped() {
    let mut p = Pair::new(false);
    p.save(0, "first", "x");
    p.sync();
    for i in 0..9000 {
        p.save(0, &format!("d{}/{i}", i % 50), "1")
    }
    p.save(0, "last", "y");
    let _ = fs::remove_file(p.laptops[0].root.join("d1/1"));
    p.sync();
    assert_eq!(p.files(1).len(), 9001);
    assert_eq!(p.files(0), p.files(1));
    // Folders that were made meanwhile are watched too.
    p.save(0, "d7/7", "2");
    p.sync();
    assert_eq!(p.text(1, "d7/7").unwrap(), "2")
}

/// More than half of the files are gone at once: a person decides, once.
#[test]
fn most_files_deleted() {
    for keep in [Keep::Mine, Keep::Theirs] {
        for restart in [false, true] {
            let mut p = Pair::new(false);
            for i in 0..300 {
                p.save(0, &format!("d/{i}"), &format!("{i}"))
            }
            p.sync();
            let all = p.files(1);
            for i in 0..90 {
                p.delete(0, &format!("d/{i}"))
            }
            p.sync();
            assert_eq!(p.files(1).len(), 210); // not so many
            if restart {
                p.end()
            }
            for i in 90..250 {
                p.delete(0, &format!("d/{i}"))
            }
            p.sync();
            assert_eq!((p.files(0).len(), p.files(1).len()), (50, 210));
            let cards: BTreeSet<Path> = p.cards().into_iter().map(|c| c.0).collect();
            assert_eq!(cards.len(), 160);
            let answers: Vec<_> = cards.into_iter().map(|c| (c, keep)).collect();
            assert!(p.step(0, &mut u32::MAX.clone(), |e, env| e.choose_all(env, &answers)).unwrap());
            p.sync();
            assert!(p.cards().is_empty());
            let left = if keep == Keep::Mine { 50 } else { 210 };
            assert_eq!((p.files(0).len(), p.files(1).len()), (left, left));
            assert!(p.files(0).iter().all(|(path, text)| all[path] == *text))
        }
    }
}

/// A small folder that becomes quite empty: a question too, but not if anything is left, or if there was next to nothing.
#[test]
fn everything_deleted() {
    for (files, left, asked) in [(60, 0, true), (10, 0, true), (60, 1, false), (9, 0, false)] {
        let mut p = Pair::new(false);
        for i in 0..files {
            p.save(0, &format!("d/{i}"), &format!("{i}"))
        }
        p.sync();
        for i in left..files {
            p.delete(0, &format!("d/{i}"))
        }
        p.sync();
        assert_eq!((p.files(1).len(), p.cards().len() / 2), if asked { (files, files) } else { (left, 0) }, "{files} files, {left} left")
    }
}

/// A folder gets another case. On Windows the old name stays on the other laptop as long as `node_modules` is in it.
#[test]
fn another_case() {
    let mut p = Pair::new(false);
    p.save(0, "Work/a", "1");
    p.sync();
    p.save(1, "Work/node_modules/x", "2");
    let at = &p.laptops[0].root;
    fs::rename(at.join("Work"), at.join("work")).unwrap();
    for _ in 0..3 {
        p.sync()
    }
    let mine = |l: usize| p.files(l).into_keys().filter(|n| !n.contains("node_modules")).collect::<Vec<_>>();
    assert_eq!((mine(0), mine(1), p.cards().len()), (vec!["work/a".into()], vec!["work/a".into()], 0))
}

#[test]
fn many_batches() {
    let mut p = Pair::new(false);
    for i in 0..60 {
        p.save(i % 2, &format!("{i}"), &format!("{i}{}", "x".repeat(100_000)))
    }
    p.round(&mut u32::MAX.clone()).unwrap();
    assert_eq!(p.files(0).len(), 60);
    assert_eq!(p.files(0), p.files(1));
    assert_eq!(fs::metadata(p.laptops[0].side.join("packs")).unwrap().len(), p.options.packs)
}

/// Only the blocks that differ travel, also after a lost connection, and nothing else waits for them.
#[test]
fn large_files() {
    let mut p = Pair::new(false);
    let mut data: Vec<u8> = (0..5_000_000u32).flat_map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
    let all = data.len().div_ceil(BLOCK);
    let save = |p: &Pair, l: usize, name: &str, data: &[u8]| fs::write(p.laptops[l].root.join(name), data).unwrap();
    let same = |p: &Pair, name: &str, data: &[u8]| (0..2).all(|l| fs::read(p.laptops[l].root.join(name)).is_ok_and(|x| x == data));
    let once = |p: &mut Pair, left: u32| {
        // Without `fetch` at its end.
        p.wants.clear();
        let wants = {
            p.round_only(&mut u32::MAX.clone()).unwrap();
            p.wants.len()
        };
        p.fetch(left);
        wants
    };
    save(&p, 0, "data", &data);
    save(&p, 0, "small", b"text");
    assert_eq!(once(&mut p, 30), 1);
    assert!(same(&p, "small", b"text"), "does not wait");
    once(&mut p, u32::MAX);
    assert!((all..all + 30).contains(&(p.blocks - (all - 30))), "{} blocks sent for {all}", p.blocks);
    p.sync();
    assert!(same(&p, "data", &data));

    p.blocks = 0;
    data[7_000_000] ^= 1;
    data.extend([5; 1000]);
    save(&p, 1, "data", &data);
    p.sync();
    assert!(same(&p, "data", &data));
    assert_eq!(p.blocks, 2);

    // Moved, and copied: nothing is sent.
    p.blocks = 0;
    fs::create_dir(p.laptops[1].root.join("d")).unwrap();
    fs::rename(p.laptops[1].root.join("data"), p.laptops[1].root.join("d/moved")).unwrap();
    p.sync();
    assert!(same(&p, "d/moved", &data) && !p.laptops[0].root.join("data").exists());
    save(&p, 0, "data", &data);
    fs::remove_file(p.laptops[0].root.join("d/moved")).unwrap();
    p.sync();
    assert!(same(&p, "data", &data) && p.files(1).len() == 2);
    assert_eq!(p.blocks, 0);

    // Changed on both.
    let mine = [&data[..], b"mine"].concat();
    save(&p, 0, "data", &mine);
    data[0] ^= 1;
    save(&p, 1, "data", &data);
    p.sync();
    assert_eq!((p.cards().len(), p.blocks), (2, 0));
    p.choose(0, "data", Keep::Theirs);
    p.sync();
    p.sync();
    assert!(same(&p, "data", &data) && p.cards().is_empty());
    let kept = fs::read_dir(p.laptops[0].side.join("history")).unwrap().next().unwrap().unwrap().path();
    assert!(fs::read_dir(kept).unwrap().any(|f| fs::read(f.unwrap().path()).unwrap() == mine));
    assert_eq!(fs::read_dir(p.laptops[0].side.join("large")).unwrap().count(), 0)
}

/// The disk fills up at any moment. `SMALL_DISK=<folder on a disk with some 50 MB, used for nothing else>`
#[test]
#[ignore = "needs a small disk"]
fn full_disk() {
    use std::io::Write;
    let disk = PathBuf::from(std::env::var("SMALL_DISK").unwrap());
    let ballast = disk.join("ballast");
    let _ = fs::remove_file(&ballast);
    let mut dice = Dice(std::env::var("SEEDS").map_or(1, |s| s.parse().unwrap()));
    let mut stopped = 0;
    for run in 0..60 {
        let mut p = Pair::inside(tempfile::tempdir_in(&disk).unwrap(), run % 2 == 1);
        let mut held: [BTreeSet<String>; 2] = Default::default();
        for step in 0..12 {
            for l in 0..2 {
                for _ in 0..3 {
                    let path = ["a", "b/c", "b/d", "e/f/g"][dice.roll(4) as usize];
                    if let Some(old) = p.text(l, path) {
                        held[l].remove(&old);
                    }
                    p.save(l, path, &format!("{run}.{step}.{l}{}", ".".repeat(dice.roll(60_000) as usize)));
                }
                held[l].extend(p.files(l).into_values())
            }
            // Everything but a little.
            let mut file = fs::File::create(&ballast).unwrap();
            while file.write_all(&[1; 4096]).is_ok() {}
            let _ = file.sync_all();
            let full = file.metadata().unwrap().len();
            file.set_len(full.saturating_sub(dice.roll(600_000))).unwrap();
            for _ in 0..2 {
                if p.round(&mut u32::MAX.clone()).is_err() {
                    stopped += 1;
                    p.end()
                }
            }
            drop(file);
            fs::remove_file(&ballast).unwrap();
            for _ in 0..3 {
                p.sync();
                for (path, row) in p.cards() {
                    if row.choice.is_none() {
                        let _ = p.step(0, &mut u32::MAX.clone(), |e, env| e.choose(env, &path, Keep::Mine));
                    }
                }
            }
            assert!(p.cards().is_empty(), "run {run}, step {step}: {:?}", p.cards());
            assert_eq!(p.files(0), p.files(1), "run {run}, step {step}");
            for l in 0..2 {
                let all = p.anywhere(l);
                assert!(held[l].iter().all(|x| all.contains(x)), "run {run}, step {step}: lost on {l}")
            }
        }
    }
    println!("stopped {stopped} times");
    assert!(stopped > 0)
}

/// `cargo test --release -p syncia-local --test two_folders speed -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn speed() {
    let n: usize = std::env::var("FILES").map_or(20_000, |s| s.parse().unwrap());
    let mut p = Pair::new(false);
    for l in &p.laptops {
        fs::remove_dir_all(&l.side).unwrap();
        Place::open(&l.root, &l.side, Options::default()).unwrap().pair(Id(1)).unwrap() // space for larger batches
    }
    p.options = Options::default();
    let text = "x".repeat(6000);
    for i in 0..n {
        p.save(0, &format!("{}/{}/{i}", i % 40, i % 7), &format!("{i}{text}"))
    }
    let mut time = |what: &str, f: &mut dyn FnMut(&mut Pair)| {
        SPENT.lock().unwrap().clear();
        let (began, cpu) = (Instant::now(), cpu());
        f(&mut p);
        println!("{what:34} {:8.1} ms, {:7.1} ms CPU", began.elapsed().as_secs_f64() * 1e3, (self::cpu() - cpu).as_secs_f64() * 1e3);
        for (name, (calls, ms)) in SPENT.lock().unwrap().iter().filter(|x| x.1 .1 > 5.0) {
            println!("    {name:14} {calls:8} calls {ms:8.1} ms")
        }
    };
    let round = &mut |p: &mut Pair| p.round(&mut u32::MAX.clone()).unwrap();
    time(&format!("{n} new files"), round);
    time("next round", round);
    time("nothing new", round);
    time("one edit", &mut |p| {
        p.save(0, "1/1/1", "edited");
        p.round(&mut u32::MAX.clone()).unwrap()
    });
    time("nothing new", round);
}
#[cfg(windows)]
fn cpu() -> Duration {
    Duration::ZERO
}
#[cfg(unix)]
fn cpu() -> Duration {
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let ticks: u64 = stat.rsplit(") ").next().unwrap().split(' ').skip(11).take(2).map(|x| x.parse::<u64>().unwrap()).sum();
    Duration::from_millis(ticks * 10)
}

/// What the files of the power-cut test hold: its short name, and a length that depends on it.
fn full(name: &str) -> String {
    let n = Dice(name.bytes().fold(7, |a, b| a * 31 + b as u64)).roll(8);
    let len = [0, 0, 60, 900, 9_000, 40_000, 200_000, 700_000][n as usize];
    name.to_owned() + &" ".repeat(len) + "."
}
fn name(text: &str) -> Option<String> {
    let n = text.split([' ', '.']).next()?;
    (full(n) == text).then(|| n.into())
}
type Names = BTreeMap<String, String>;
fn names(files: BTreeMap<String, String>) -> Names {
    files.into_iter().map(|(p, t)| (p, name(&t).unwrap_or("damaged".into()))).collect()
}
/// What a power cut may not take from now on: the versions on each laptop, and the files that are done on both.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Safe {
    held: [BTreeSet<String>; 2],
    done: Names,
}
fn cut_dir() -> (PathBuf, Options) {
    let options = Options { large: 1 << 19, ..Options::default() };
    (std::env::var("CUT_DIR").unwrap().into(), options)
}

/// Work on a disk of which every write is recorded. After each step it says what must survive.
#[test]
#[ignore = "part of tools/powercut"]
fn cut_write() {
    use std::io::{BufRead, BufReader, Write};
    let (dir, options) = cut_dir();
    let var = |n| std::env::var(n).unwrap();
    let (seed, steps): (u64, u64) = (var("CUT_SEED").parse().unwrap(), var("CUT_STEPS").parse().unwrap());
    let mut host = BufReader::new(std::net::TcpStream::connect(var("CUT_HOST")).unwrap());
    let mut say = |what: &str| {
        host.get_mut().write_all(format!("{what}\n").as_bytes()).unwrap();
        host.read_line(&mut String::new()).unwrap();
    };
    let mut p = Pair::at(&dir, options, true);
    let mut dice = Dice(seed * 7_919 + 3);
    let mut safe = Safe::default();
    let mut loose: BTreeSet<String> = BTreeSet::new();
    say("ready");
    let mut said = 0;
    let mut safe_now = |say: &mut dyn FnMut(&str), safe: &Safe| {
        said += 1;
        say(&format!("applied {said} {}", serde_json::to_string(safe).unwrap()))
    };
    for step in 1..=steps {
        let (l, path) = (dice.roll(2) as usize, ["a", "b/c", "b/d", "e/f/g", "h", "i/j"][dice.roll(6) as usize]);
        let whole = match dice.roll(12) {
            n @ 0..6 => {
                let old = p.files(l).remove(path).and_then(|t| name(&t));
                if n == 5 && old.is_none() {
                    continue;
                }
                safe.held[l].remove(&old.unwrap_or_default());
                safe.done.remove(path);
                safe_now(&mut say, &safe);
                if n == 5 {
                    p.delete(l, path);
                    continue;
                }
                let new = format!("{step}");
                p.save(l, path, &full(&new));
                if n < 4 {
                    fs::File::options().write(true).open(p.laptops[l].root.join(path)).unwrap().sync_all().unwrap();
                    safe.held[l].insert(new);
                } else {
                    loose.insert(new); // most programs do not flush what they save
                }
                false
            }
            6..9 => {
                p.open_end = dice.roll(3) > 0;
                let whole = p.round(&mut (dice.roll(200) as u32)).is_ok();
                if !whole {
                    p.end()
                }
                whole
            }
            9 => {
                let cards = p.cards();
                if !cards.is_empty() && p.laptops.iter().all(|l| l.on.is_some()) {
                    let card = &cards[dice.roll(cards.len() as u64) as usize].0;
                    let keep = if dice.roll(2) == 0 { Keep::Mine } else { Keep::Theirs };
                    let _ = p.step(l, &mut u32::MAX.clone(), |e, env| e.choose(env, card, keep));
                }
                false
            }
            _ => {
                p.open_end = dice.roll(2) > 0;
                p.sync();
                true
            }
        };
        if whole {
            let now = [0, 1].map(|l| names(p.files(l)));
            for l in 0..2 {
                safe.held[l].extend(now[l].values().filter(|n| !loose.contains(*n)).cloned())
            }
            if now[0] == now[1] && p.cards().is_empty() {
                safe.done = now[0].iter().filter(|x| !loose.contains(x.1)).map(|(a, b)| (a.clone(), b.clone())).collect()
            }
        }
        safe_now(&mut say, &safe)
    }
    say("end")
}

/// The same disk as it was at a moment of a power cut.
#[test]
#[ignore = "part of tools/powercut"]
fn cut_check() {
    let (dir, options) = cut_dir();
    let step: u64 = std::env::var("CUT_ACKED").unwrap().parse().unwrap();
    let all: Vec<(String, u64)> = serde_json::from_slice(&fs::read(std::env::var("CUT_ACKS").unwrap()).unwrap()).unwrap();
    let said = all.iter().rev().find_map(|(line, _)| line.strip_prefix(&format!("applied {step} ")).map(|x| serde_json::from_str(x).unwrap()));
    let safe: Safe = said.unwrap_or_default();
    let mut bad = vec![];
    let mut p = Pair::at(&dir, options, false);
    for l in &mut p.laptops {
        l.crashed = true
    }
    let mut lost = |p: &Pair, when: &str| {
        for l in 0..2 {
            let all: BTreeSet<_> = p.anywhere(l).iter().filter_map(|t| name(t)).collect();
            bad.extend(safe.held[l].iter().filter(|n| !all.contains(*n)).map(|n| format!("{n} is nowhere on laptop {l} {when}")))
        }
    };
    // Each by itself: it may finish a batch from its own file `packs`, but gets nothing from the other laptop.
    for l in 0..2 {
        while p.step(l, &mut u32::MAX.clone(), |_, _| Ok(())).is_err() {}
    }
    lost(&p, "after its own start");
    p.sync();
    lost(&p, "after the first sync");
    let asked = p.cards().len();
    for (path, _) in p.cards() {
        if safe.done.contains_key(std::str::from_utf8(path.bytes()).unwrap()) {
            println!("asked about {path:?}")
        }
    }
    for _ in 0..4 {
        for (path, row) in p.cards() {
            if row.choice.is_none() {
                let _ = p.step(0, &mut u32::MAX.clone(), |e, env| e.choose(env, &path, Keep::Mine));
            }
        }
        p.sync()
    }
    lost(&p, "at the end");
    let now = [0, 1].map(|l| names(p.files(l)));
    if now[0] != now[1] || !p.cards().is_empty() {
        bad.push(format!("not the same at the end: {now:?}"))
    }
    bad.extend(safe.done.iter().filter(|(path, n)| now[0].get(*path) != Some(n)).map(|(path, n)| format!("{path} was {n}, now {:?}", now[0].get(path))));
    println!("{}", serde_json::json!({ "ok": bad.is_empty(), "acked": step, "asked": asked, "held": safe.held[0].len() + safe.held[1].len(), "bad": bad }));
}

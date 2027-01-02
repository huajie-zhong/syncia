//! Syncia as it is, built for either system. What the two say to each other is encoded as on a real connection.
use sim_os::kernel;
use std::{cell::RefCell, path::Path, sync::{atomic::{AtomicBool, Ordering}, Arc}, time::Duration};
use syncia_core::{Id, Keep, Side};

pub const ROOT: &str = "home/files";
pub const BESIDE: &str = "home/files.syncia";
pub const LARGE: usize = 40;

thread_local! { /** Both laptops run on their batteries: no folder that is synced for real is compared. */ pub static BATTERY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
pub enum What { Changed, Up(u32), Down, Peer(Vec<u8>), Tick, Answer(Keep), DeleteOld(String) }
#[derive(Clone, Debug)]
pub struct State { pub done: bool, pub waits: u32, pub questions: Vec<Vec<u8>>, pub denied: Vec<Vec<u8>>, pub error: Option<String>, /** Of a trial. */ pub report: Option<Report>, /** The old versions, by day, and those of today. */ pub old: (Vec<(String, u64)>, u64) }
#[derive(Clone, PartialEq, Debug)]
pub struct Report { pub clean: u32, pub time: i64, pub differ: Vec<Vec<u8>> }
/// What the folder says: `true` if it can wait.
pub type Out = Vec<(bool, Vec<u8>)>;
trait Runs { fn why(&self) -> String; fn open(&self) -> bool; fn waiting(&self) -> bool; fn step(&mut self, now: Duration, what: What) -> Out; fn next(&self) -> Option<Duration>; fn state(&self) -> State; fn show(&self, m: &[u8]) -> String; fn close(self: Box<Self>) -> Result<(), String>; }

macro_rules! system { ($name:ident, $folder:ident, $local:ident, $top:literal) => { mod $name {
    use super::*;
    use $folder::{Event, Folder, Talk, Trial};
    pub struct One(pub Folder);
    fn options() -> $local::Options { $local::Options { patience: Duration::from_millis(200), packs: 1 << 15, large: LARGE as u64, pads: 2, log: 1 << 16, coarse: false, read_only: false } }
    pub fn first() -> Result<(), String> {
        let place = $local::Place::adopt(Path::new(&[$top, ROOT].concat()), Path::new(&[$top, BESIDE].concat()), options());
        place.and_then(|mut p| { p.pair(Id(1))?; p.close() }).map_err(|e| e.to_string())
    }
    pub fn new(me: Side, changed: Arc<AtomicBool>, trial: bool) -> One {
        let trial = trial.then_some(if me == Side::Leader { Trial::Real } else { Trial::Copy });
        One(Folder::new([$top, ROOT].concat().into(), [$top, BESIDE].concat().into(), me, options(), move || { let changed = changed.clone(); Box::new(move || changed.store(true, Ordering::Relaxed)) }).trial(trial).saves_power(|| BATTERY.get()))
    }
    impl Runs for One {
        fn open(&self) -> bool { self.0.is_open() }
        fn why(&self) -> String { format!("{:?}", self.0.denied_now()) }
        fn waiting(&self) -> bool { self.0.waiting() }
        fn step(&mut self, now: Duration, what: What) -> Out {
            let event = match what { What::Changed => Event::Changed, What::Up(n) => Event::Up(n), What::Down => Event::Down, What::Tick => Event::Tick, What::Answer(keep) => Event::Answer(self.0.questions(), keep), What::DeleteOld(day) => Event::DeleteOld(day), What::Peer(m) => Event::Peer(postcard::from_bytes::<Talk>(&m).unwrap()) };
            self.0.step(now, event).iter().map(|t| (t.bulk(), postcard::to_stdvec(t).unwrap())).collect()
        }
        fn next(&self) -> Option<Duration> { self.0.next() }
        fn state(&self) -> State { State { done: self.0.done(), waits: self.0.state().open, questions: self.0.questions().iter().map(|q| q.path.bytes().to_vec()).collect(), denied: self.0.denied().iter().map(|p| p.bytes().to_vec()).collect(), error: self.0.error.clone(), report: self.0.last_report().map(|r| Report { clean: r.clean, time: r.time, differ: r.differ.iter().map(|p| p.bytes().to_vec()).collect() }), old: (self.0.old.days.clone(), self.0.old.today) } }
        fn show(&self, m: &[u8]) -> String { format!("{:?}", postcard::from_bytes::<Talk>(m).unwrap()) }
        fn close(self: Box<Self>) -> Result<(), String> { self.0.close() }
    }
} } }
system!(linux, sim_folder_linux, sim_local_linux, "/");
system!(windows, sim_folder_windows, sim_local_windows, "C:/");

/// One running Syncia on computer `m`.
pub struct Program { m: usize, changed: Arc<AtomicBool>, runs: Box<dyn Runs>, /** It can only change in a step. */ state: RefCell<Option<State>> }
impl Program {
    /// A person connects this folder with the other laptop's.
    pub fn first(m: usize) { let w = kernel::world(|w| w.all[m].windows); kernel::on(m, || if w { windows::first() } else { linux::first() }).unwrap() }
    pub fn new(m: usize, trial: bool) -> Self {
        let changed: Arc<AtomicBool> = Arc::default();
        let side = [Side::Leader, Side::Follower][m];
        let windows = kernel::world(|w| w.all[m].windows);
        let runs: Box<dyn Runs> = if windows { Box::new(windows::new(side, changed.clone(), trial)) } else { Box::new(linux::new(side, changed.clone(), trial)) };
        Program { m, changed, runs, state: RefCell::default() }
    }
    /// What is not synced, and why.
    pub fn why(&self) -> String { kernel::on(self.m, || self.runs.why()) }
    pub fn open(&self) -> bool { self.runs.open() }
    pub fn waiting(&self) -> bool { self.runs.waiting() }
    pub fn step(&mut self, now: Duration, what: What) -> Out { self.state.take(); let runs = &mut self.runs; kernel::on(self.m, || runs.step(now, what)) }
    /// The system named a change since the last time.
    pub fn changed(&self) -> bool { self.changed.swap(false, Ordering::Relaxed) }
    pub fn next(&self) -> Option<Duration> { self.runs.next() }
    pub fn state(&self) -> State { self.state.borrow_mut().get_or_insert_with(|| kernel::on(self.m, || self.runs.state())).clone() }
    pub fn show(&self, m: &[u8]) -> String { self.runs.show(m) }
    /// It ends as it should.
    pub fn close(self) -> Result<(), String> { let (m, runs) = (self.m, self.runs); let r = kernel::on(m, || runs.close()); kernel::run_background(m); kernel::end_background(m); r }
    /// It just ends. Whatever it still tries to do has no effect.
    pub fn kill(self) { let (m, runs) = (self.m, self.runs); kernel::world(|w| w.all[m].off = true); kernel::on(m, || drop(runs)); kernel::end_background(m); kernel::world(|w| w.all[m].off = false) }
}

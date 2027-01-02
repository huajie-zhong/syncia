//! One synced folder: decides when to look, when to talk, and what to do about large files. It has no thread and no
//! clock of its own: `step` is told what happened and when, and `next` says when it wants to be called again.
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
    time::Duration,
};
use syncia_core::{Engine, Hash, Keep, Msg, Path, Res, Row, Side, Store, Version};
use syncia_local::{Body, Old, Options, Place, Recent, Report, Saved, Sum, Want};

#[path = "folder/trial.rs"]
mod trial;
pub use trial::{Trial, Which};
#[path = "folder/repos.rs"]
mod repos;
pub use repos::Repo;

/// Time since the program started.
pub type Time = Duration;

/// Saving a project is many saves, so Syncia waits until it is quiet, but not for long.
const QUIET: Time = Duration::from_secs(2);
const MOST: Time = Duration::from_secs(10);
/// A file that a program has open is tried again after this time.
const RETRY: Time = Duration::from_secs(30);
/// Every further time takes twice as long, up to this.
const PATIENT: Time = Duration::from_secs(300);
/// For files that may be open in a program: NTFS says late what is written into them.
const AGAIN: Time = Duration::from_secs(60);
/// How long after the last round what landed is made durable, and the old files go to history.
const SETTLE: Time = Duration::from_secs(3);
const TIDY: Time = Duration::from_secs(60);
/// The old versions are measured so long after the start, so that files are synced first, and then every hour.
const MEASURE: Time = Duration::from_secs(10);
const HOUR: Time = Duration::from_secs(3600);
const DAY: Time = Duration::from_secs(86_400);
/// Blocks of a large file that are asked for ahead of time: 4 MB.
const AHEAD: usize = 16;
const SUMS: u32 = 4096;

/// What the two laptops send each other about one folder.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Talk {
    /// A message of the core, and the number of the round on this connection. A higher number starts a new round.
    Round(u32, Msg<Body>),
    State(State),
    /// A person wants to know now: look at everything that changed, sync, and say how it is then.
    Look,
    /// Large files: what are the blocks from this one on?
    AskSums(Want, u32),
    /// `None`: that file is not here any more.
    Sums(Want, u32, Option<Vec<Sum>>),
    AskBlock(Want, u32),
    Block(Want, u32, Option<Vec<u8>>),
    /// A person is asked about this file: when was that version of it saved, and what is in it? An older Syncia does not
    /// know this and says nothing, so nothing may depend on the answer.
    AskVersion(Path, Hash),
    /// `None`: that is not its version any more.
    Version(Path, Hash, Option<Saved>),
    /// For a comparison: what is in the files?
    AskFiles(Which),
    /// `true`: there are more.
    Files(Which, Vec<(Path, Option<Version>)>, bool),
    /// How the last comparison ended.
    Report(Report),
    Repo(Repo),
}
/// What one laptop still has to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct State {
    /// Something changed and was not looked at yet, or a round is running.
    pub busy: bool,
    /// Changed files that the other laptop does not have, and large files on their way.
    pub open: u32,
    pub questions: u32,
}
impl Talk {
    /// File content, which may take long. Everything else goes first.
    pub fn bulk(&self) -> bool {
        matches!(self, Talk::Sums(..) | Talk::Block(..) | Talk::Version(..) | Talk::Files(..) | Talk::Repo(Repo::Objects(..) | Repo::Whole(..) | Repo::State(..)))
    }
}
impl State {
    pub fn done(&self) -> bool {
        *self == State::default()
    }
}

#[derive(Debug)]
pub enum Event {
    /// The system named a change in this folder.
    Changed,
    /// Connected. Both laptops use the same number, and never one twice.
    Up(u32),
    Down,
    Peer(Talk),
    /// This is what the other laptop is called.
    Called(String),
    /// A person looks at the list of files, which should have what was saved while the other laptop is away.
    Seen,
    /// A person wants it now.
    Now,
    /// What a person was shown, and which version they want.
    Answer(Vec<Question>, Keep),
    /// A person wants no old versions up to this day.
    DeleteOld(String),
    /// A person looks at a question, and wants to see this version, which is on the other laptop.
    Show(Path, Hash),
    Tick,
}

/// A file that waits for a person: this laptop's version, and the other one's.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Question {
    pub path: Path,
    pub here: Version,
    pub there: Version,
    /// So many versions that were in neither place when the question came up are in the history only.
    pub lost: usize,
    pub answered: bool,
}

struct Fetch {
    want: Want,
    /// The sums of the blocks from here on were not asked for yet.
    next: u32,
    missing: VecDeque<u32>,
    asked: usize,
    waits_for_sums: bool,
}

#[derive(Default)]
struct Timers {
    look: Option<Time>,
    /// The first change that was not looked at.
    since: Option<Time>,
    retry: Option<Time>,
    /// How long that waits.
    wait: Time,
    settle: Option<Time>,
    tidy: Option<Time>,
    reopen: Option<Time>,
    walk: Option<Time>,
    day: Option<Time>,
    measure: Option<Time>,
    /// Of a trial: all files are compared, or some once more.
    check: Option<Time>,
}

pub struct Folder {
    root: PathBuf,
    side: PathBuf,
    me: Side,
    options: Options,
    told: Box<dyn Fn() -> Box<dyn Fn() + Send> + Send>,
    on: Option<(Place, Engine)>,
    /// Why it is not open.
    pub error: Option<String>,
    failed: u32,
    link: Option<u32>,
    round: u32,
    running: bool,
    /// Another round is needed.
    again: bool,
    /// The open rows after the last round.
    left: Vec<(Path, Row)>,
    answers: Vec<(Vec<Question>, Keep)>,
    fetch: BTreeMap<Path, Fetch>,
    small: repos::Small,
    /// Questions about repositories: the other laptop's version, and what is in it once that was said.
    held: BTreeMap<Path, (Hash, Option<Vec<u8>>)>,
    /// What the other laptop is called.
    peer: String,
    /// The version that a person wants to see, and the answer.
    shown: Option<(Path, Hash, Option<Option<Saved>>)>,
    /// After `Event::Seen`: until then files are looked at also without the other laptop.
    seen: Time,
    /// How much space the old versions take, and up to which day a person wants them deleted.
    pub old: Old,
    delete: Option<String>,
    timers: Timers,
    said: Option<State>,
    /// What the other laptop said last on this connection.
    pub theirs: Option<State>,
    trial: Option<Trial>,
    /// Whether this is no time to read all files only to be sure.
    saves_power: fn() -> bool,
    check: Option<trial::Check>,
    /// The files of the real folder while they are compared.
    listed: Vec<Path>,
    out: Vec<Talk>,
}

impl Folder {
    /// `told` makes a function that is called from another thread whenever something changed. It should lead to
    /// `Event::Changed`.
    pub fn new(root: PathBuf, side: PathBuf, me: Side, options: Options, told: impl Fn() -> Box<dyn Fn() + Send> + Send + 'static) -> Self {
        let timers = Timers { reopen: Some(Time::ZERO), ..Timers::default() };
        Folder { root, side, me, options, told: Box::new(told), on: None, error: None, failed: 0, link: None, round: 0, running: false, again: false, left: vec![], answers: vec![], fetch: BTreeMap::new(), small: repos::Small::default(), held: BTreeMap::new(), peer: "other".into(), shown: None, seen: Time::ZERO, old: Old::default(), delete: None, timers, said: None, theirs: None, trial: None, saves_power: || false, check: None, listed: vec![], out: vec![] }
    }
    pub fn saves_power(mut self, saves: fn() -> bool) -> Self {
        self.saves_power = saves;
        self
    }
    /// When `Tick` is due.
    pub fn next(&self) -> Option<Time> {
        let t = &self.timers;
        if self.on.is_none() {
            return t.reopen // nothing else can be done, and what is due would be due for ever
        }
        if self.running {
            return [t.reopen, t.walk].into_iter().flatten().min(); // `tick` leaves the others until the round has ended
        }
        // While the other laptop is away no file is read, unless a person looks. All of it waits until it is back.
        [t.look.filter(|&at| self.link.is_some() || at < self.seen), t.retry, t.settle, t.tidy, t.reopen, t.walk, t.day, t.measure, t.check.filter(|_| self.calm())].into_iter().flatten().min()
    }
    /// Returns what to send.
    pub fn step(&mut self, now: Time, event: Event) -> Vec<Talk> {
        if self.handle(now, event).is_err() {
            self.fail(now)
        }
        if self.tick(now).is_err() {
            self.fail(now)
        }
        self.look_later(now);
        self.report();
        std::mem::take(&mut self.out)
    }
    /// Nobody says when a file is free again. That one is not may come up at any time, also in a round or while all is made durable.
    fn look_later(&mut self, now: Time) {
        let Some((place, _)) = &self.on else { return };
        if self.running || self.timers.look.is_some() {
            return;
        }
        self.timers.look = if place.unsure() { Some(now + AGAIN) } else { (!place.denied().is_empty()).then_some(now + PATIENT) }
    }
    /// Everything on disk, for the end of the program.
    pub fn close(mut self) -> Result<(), String> {
        match self.on.take() {
            Some((place, _)) => place.close().map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    fn handle(&mut self, now: Time, event: Event) -> Res<()> {
        match event {
            Event::Changed => {
                let Some((place, _)) = &mut self.on else { return Ok(()) };
                if !check(place.differs(), &mut self.error)? {
                    return Ok(());
                }
                let since = *self.timers.since.get_or_insert(now);
                self.timers.look = Some((now + QUIET).min(since + MOST))
            }
            Event::Up(link) => {
                (self.link, self.round, self.running, self.again) = (Some(link), 0, false, true);
                (self.said, self.theirs) = (None, None);
                self.stop_fetch();
                self.stop_check(now);
                if let (Some(Trial::Copy), Some(report)) = (self.trial, self.last_report()) {
                    self.out.push(Talk::Report(report))
                }
                self.shown = None;
                if self.timers.look.is_some() {
                    self.timers.look = Some(now) // what was saved while it was away
                }
            }
            Event::Down => {
                (self.link, self.running) = (None, false);
                self.theirs = None;
                self.shown = None;
                self.stop_check(now);
                self.stop_fetch()
            }
            Event::Now => {
                self.look(now);
                self.theirs = None;
                if self.link.is_some() {
                    self.out.push(Talk::Look)
                }
                if self.timers.reopen.is_some() {
                    self.timers.reopen = Some(now)
                }
            }
            Event::Called(name) => {
                // As git allows it for a remote.
                let name: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
                if !name.trim_matches('-').is_empty() {
                    self.peer = name.trim_matches('-').into()
                }
            }
            Event::Seen => self.seen = now + PATIENT,
            Event::Answer(questions, keep) => self.answers.push((questions, keep)),
            Event::DeleteOld(day) => {
                self.delete = Some(day);
                self.timers.measure = Some(now)
            }
            Event::Show(path, hash) if self.link.is_some() => {
                self.out.push(Talk::AskVersion(path.clone(), hash));
                self.shown = Some((path, hash, None))
            }
            Event::Peer(talk) if self.link.is_some() => self.hear(now, talk)?,
            Event::Show(..) | Event::Peer(_) | Event::Tick => {}
        }
        Ok(())
    }

    fn tick(&mut self, now: Time) -> Res<()> {
        let due = |t: &mut Option<Time>| t.take_if(|t| *t <= now).is_some();
        if due(&mut self.timers.reopen) {
            self.open(now)?
        }
        let Some((place, _)) = &mut self.on else { return Ok(()) };
        if due(&mut self.timers.walk) {
            place.look_at_all();
            self.timers.walk = Some(now + DAY);
            self.timers.look = Some(now)
        }
        if self.running {
            return Ok(()); // the end of the round looks at all this again
        }
        if due(&mut self.timers.day) {
            self.timers.day = Some(now + HOUR);
            check(place.count_day(), &mut self.error)?;
            self.plan_check(now)?
        }
        let Some((place, _)) = &mut self.on else { return Ok(()) };
        if due(&mut self.timers.measure) {
            self.timers.measure = Some(now + HOUR);
            if let Some(day) = self.delete.take() {
                check(place.delete_old(&day), &mut self.error)?
            }
            self.old = check(place.old_versions(), &mut self.error)?
        }
        if self.timers.check.is_some_and(|at| at <= now) && self.calm() {
            self.timers.check = None;
            self.go_on_check(now)?
        }
        let Some((place, engine)) = &mut self.on else { return Ok(()) };
        if self.link.is_some() && check(place.new_rules(&self.left), &mut self.error)? {
            engine.checkpoint(place)?;
            engine.tidy(place)?;
            check(place.take_rules(), &mut self.error)?;
            self.again = true;
            self.timers.look = Some(now)
        }
        for (questions, keep) in std::mem::take(&mut self.answers) {
            engine.notice(place)?;
            // Not if there is something else to decide by now.
            let same = |q: &Question| {
                let row = place.row(&q.path);
                row.here() == q.here && row.card == Some(q.there)
            };
            let answers: Vec<_> = questions.into_iter().filter(same).map(|q| (q.path, keep)).collect();
            self.again |= engine.choose_all(place, &answers)?
        }
        if (self.link.is_some() || self.timers.look.is_some_and(|at| at < self.seen)) && due(&mut self.timers.look) {
            self.timers.since = None;
            engine.notice(place)?;
            // What the last round left open waits for `retry`, or this would go on for as long as a file is in use.
            self.again |= !place.untold(None).is_empty() || place.open_rows() != self.left;
            // Without the other laptop they are not taken, and that is looked at again when it is back.
            if self.link.is_some() && check(place.new_rules(&self.left), &mut self.error)? {
                self.timers.look = Some(now)
            }
        }
        if due(&mut self.timers.retry) && news(place) {
            self.again = true
        }
        if self.again && self.link.is_some() {
            self.again = false;
            return self.start(self.round + 1);
        }
        if due(&mut self.timers.settle) {
            engine.checkpoint(place)?
        } else if due(&mut self.timers.tidy) {
            engine.tidy(place)?;
            syncia_local::return_memory()
        } else {
            return Ok(());
        }
        // Both also look at what changed meanwhile, and then no event tells of that any more.
        if place.open_rows() != self.left || check(place.new_rules(&self.left), &mut self.error)? {
            self.timers.look = Some(now)
        }
        Ok(())
    }

    fn open(&mut self, now: Time) -> Res<()> {
        let opened = Place::open(&self.root, &self.side, self.options).and_then(|mut place| {
            place.watch((self.told)())?;
            Ok(place)
        });
        let mut place = match opened {
            Ok(place) => place,
            Err(e) => {
                self.error = Some(syncia_local::absent(&self.root).unwrap_or(e).to_string());
                return Err(syncia_core::Stop);
            }
        };
        let engine = place.start(self.me);
        if engine.is_err() {
            self.error = why(&place, None)
        }
        self.on = Some((place, engine?));
        self.error = None;
        self.again = true;
        self.timers.settle = Some(now + SETTLE);
        self.timers.tidy = Some(now + TIDY);
        self.timers.walk = Some(now + DAY);
        self.timers.day = Some(now + HOUR);
        self.timers.measure = Some(now + if self.delete.is_some() { Time::ZERO } else { MEASURE });
        self.plan_check(now)
    }
    /// The disk is full, or broken, or the folder is gone. Whatever it was, a new start repairs what was interrupted.
    fn fail(&mut self, now: Time) {
        if let Some((place, _)) = self.on.take() {
            self.error = why(&place, self.error.take())
        }
        self.failed += 1;
        self.running = false;
        self.stop_fetch();
        self.check = None;
        self.timers = Timers { reopen: Some(now + Duration::from_secs(5 << self.failed.min(4))), ..Timers::default() }
    }

    fn start(&mut self, round: u32) -> Res<()> {
        let (Some((place, engine)), Some(link)) = (&mut self.on, self.link) else { return Ok(()) };
        (self.round, self.running) = (round, true);
        place.retry();
        let hello = engine.begin(place, session(link, round))?;
        self.out.extend(hello.into_iter().map(|m| Talk::Round(round, m)));
        Ok(())
    }
    fn look(&mut self, now: Time) {
        self.timers.look = Some(now);
        (self.again, self.said) = (true, None)
    }
    fn hear(&mut self, now: Time, talk: Talk) -> Res<()> {
        match talk {
            Talk::State(state) => {
                self.theirs = Some(state);
                // What this laptop could not take from the other one may be gone there, and no round tells.
                if let (false, 0, Some((place, _))) = (state.busy, state.open, &mut self.on) {
                    place.retry()
                }
                return Ok(());
            }
            Talk::Look => return Ok(self.look(now)),
            Talk::AskFiles(which) => return if self.answers() { self.tell_files(which) } else { Ok(()) },
            Talk::Files(which, found, more) => return self.compare_files(now, which, found, more),
            Talk::Report(report) => return self.take_report(now, report),
            // These always get an answer, or the other laptop would wait for ever.
            Talk::AskSums(want, first) => {
                let sums = self.on.as_mut().map(|(place, _)| check(place.sums(&want, first, SUMS), &mut self.error)).transpose();
                self.out.push(Talk::Sums(want, first, sums.as_ref().map_or(None, |s| s.clone().flatten())));
                return sums.map(drop);
            }
            Talk::AskBlock(want, i) => {
                let block = self.on.as_mut().map(|(place, _)| check(place.block(&want, i), &mut self.error)).transpose();
                self.out.push(Talk::Block(want, i, block.as_ref().map_or(None, |b| b.clone().flatten())));
                return block.map(drop);
            }
            Talk::AskVersion(path, hash) => {
                let saved = self.saved(&path, hash);
                return Ok(self.out.push(Talk::Version(path, hash, saved)));
            }
            Talk::Version(path, hash, saved) => {
                if let Some(shown) = self.shown.as_mut().filter(|s| (&s.0, s.1) == (&path, hash)) {
                    shown.2 = Some(saved)
                }
                return Ok(());
            }
            Talk::Repo(ask @ (Repo::AskObjects(_) | Repo::AskWhole(_) | Repo::AskState(..))) => return self.tell_repo(ask),
            _ => {}
        }
        if let Talk::Round(round, _) = &talk {
            // Only a laptop that was started again can be ahead while a round is running here.
            if *round > self.round {
                self.round = *round;
                self.start(*round)?
            }
        }
        let (Some((place, engine)), Some(link)) = (&mut self.on, self.link) else { return Ok(()) };
        match talk {
            Talk::Round(round, mut msg) if round == self.round => {
                let wants = check(place.lacking(&mut msg), &mut self.error)?;
                let asks = place.take_asks();
                let out = engine.receive_msg(place, session(link, round), msg)?;
                self.out.extend(out.into_iter().map(|m| Talk::Round(round, m)));
                if engine.idle() {
                    (self.running, self.failed) = (false, 0);
                    self.timers.settle = Some(now + SETTLE);
                    self.timers.tidy = Some(now + TIDY);
                    // One round can make another one useful. If it changed nothing, a file is in use.
                    let left = place.open_rows();
                    let news = news(place);
                    // A file with a question may have changed while the round ran, and then the other laptop shows an old version.
                    self.again |= left != self.left && (news || left.iter().any(|r| r.1.card.is_some()));
                    self.timers.wait = if left == self.left { (self.timers.wait * 2).clamp(RETRY, if self.trial.is_some() { HOUR } else { PATIENT }) } else { RETRY };
                    self.left = left;
                    self.timers.retry = news.then_some(now + self.timers.wait)
                }
                self.want(wants);
                self.ask_objects(asks);
                if !self.running {
                    self.hold()?
                }
            }
            Talk::Sums(want, first, sums) => {
                let Some(fetch) = self.fetch.get_mut(&want.path).filter(|f| f.want == want && f.waits_for_sums && f.next == first) else { return Ok(()) };
                let Some(sums) = sums else {
                    self.lost(&want.path);
                    return self.fetch(now);
                };
                fetch.waits_for_sums = false;
                fetch.next += sums.len() as u32;
                fetch.missing.extend(check(place.missing(&want, first, &sums), &mut self.error)?)
            }
            Talk::Block(want, i, bytes) => {
                let Some(fetch) = self.fetch.get_mut(&want.path).filter(|f| f.want == want) else { return Ok(()) };
                let Some(bytes) = bytes else {
                    self.lost(&want.path);
                    return self.fetch(now);
                };
                fetch.asked = fetch.asked.saturating_sub(1);
                check(place.add_block(&want, i, &bytes), &mut self.error)?
            }
            Talk::Repo(talk) => self.hear_repo(talk)?,
            _ => {} // an old round, or it had its answer above
        }
        self.fetch(now)
    }
    fn stop_fetch(&mut self) {
        self.fetch.clear();
        self.small = repos::Small::default();
        self.held.clear()
    }
    /// The other laptop does not have this file any more as it was.
    fn lost(&mut self, path: &Path) {
        self.fetch.remove(path);
        self.small.lose()
    }
    /// Asks for the next pieces of one large file at a time, and for small ones.
    fn fetch(&mut self, now: Time) -> Res<()> {
        self.fetch_large(now)?;
        if self.small.begun { self.fetch_small(now) } else { Ok(()) }
    }
    fn fetch_large(&mut self, now: Time) -> Res<()> {
        let Some((place, _)) = &mut self.on else { return Ok(()) };
        while let Some((path, fetch)) = self.fetch.iter_mut().next() {
            while fetch.asked < AHEAD {
                let Some(i) = fetch.missing.pop_front() else { break };
                fetch.asked += 1;
                self.out.push(Talk::AskBlock(fetch.want.clone(), i))
            }
            if fetch.asked > 0 || fetch.waits_for_sums {
                break;
            }
            if fetch.next < fetch.want.blocks() {
                fetch.waits_for_sums = true;
                self.out.push(Talk::AskSums(fetch.want.clone(), fetch.next));
                break;
            }
            let path = path.clone();
            if check(place.complete(&fetch.want), &mut self.error)? {
                self.again |= self.small.len() == 0 // it is offered again, and now it is here
            } else {
                self.timers.retry = Some(now + RETRY)
            }
            self.fetch.remove(&path);
        }
        Ok(())
    }

    pub fn state(&self) -> State {
        let Some((place, _)) = &self.on else { return State { busy: true, ..State::default() } };
        let rows = place.open_rows();
        let questions = rows.iter().filter(|r| r.1.card.is_some()).count() as u32;
        // Without the other laptop no round is due, however much waits for it.
        State { busy: self.running || self.again && self.link.is_some() || self.timers.since.is_some(), open: rows.len() as u32 - questions + (self.fetch.len() + self.small.len()) as u32, questions }
    }
    fn report(&mut self) {
        if self.link.is_none() || self.running {
            return;
        }
        let state = self.state();
        if self.said != Some(state) {
            self.said = Some(state);
            self.out.push(Talk::State(state))
        }
    }
    /// What a power cut had left unfinished is repaired.
    pub fn is_open(&self) -> bool {
        self.on.is_some()
    }
    pub fn linked(&self) -> bool {
        self.link.is_some()
    }
    /// An answer of the other laptop is awaited.
    pub fn waiting(&self) -> bool {
        self.running || !self.fetch.is_empty() || self.small.len() > 0
    }
    /// Both laptops have the same, as far as both know.
    pub fn done(&self) -> bool {
        self.link.is_some() && self.state().done() && self.theirs.is_some_and(|s| s.done())
    }
    pub fn questions(&self) -> Vec<Question> {
        let Some((place, _)) = &self.on else { return vec![] };
        // An answer waits until the round has ended.
        let given: BTreeSet<&Path> = self.answers.iter().flat_map(|a| &a.0).map(|q| &q.path).collect();
        let question = |(path, row): (Path, Row)| {
            let there = row.card?;
            let answered = row.choice.is_some() || given.contains(&path);
            Some(Question { path, here: row.here(), there, lost: row.lost.len(), answered })
        };
        place.open_rows().into_iter().filter_map(question).collect()
    }
    /// This laptop's version of a file with a question. That it cannot be read now is not a reason to stop.
    pub fn saved(&mut self, path: &Path, hash: Hash) -> Option<Saved> {
        let (place, _) = self.on.as_mut()?;
        if place.row(path).card.is_none() {
            return None;
        }
        place.saved(path, hash).ok().flatten()
    }
    /// The other laptop's version, which `Event::Show` asked for. `None`: it has not answered yet.
    pub fn shown(&mut self, path: &Path, hash: Hash) -> Option<Option<Saved>> {
        match &self.shown {
            Some((p, h, None)) if (p, *h) == (path, hash) => None,
            Some((p, h, _)) if (p, *h) == (path, hash) => self.shown.take()?.2,
            _ => Some(None), // the connection was lost, or a person looks at something else
        }
    }
    /// The files that were saved last, the newest first, and whether the other laptop has them like this.
    pub fn recent(&self, find: &str, most: usize) -> Vec<(Recent, bool)> {
        let Some((place, _)) = &self.on else { return vec![] };
        let open: BTreeSet<Path> = place.open_rows().into_iter().map(|r| r.0).collect();
        place.recent(find, most).unwrap_or_default().into_iter().map(|r| { let same = !open.contains(&place.item_of(&r.path)); (r, same) }).collect()
    }
    /// For a person, and why if that is known.
    pub fn denied_now(&self) -> Vec<(Path, Option<String>)> {
        let odd = self.on.iter().filter(|_| self.trial.is_none()).flat_map(|(place, _)| place.odd().unwrap_or_default());
        let odd = odd.map(|p| (p, Some("it is not the same on both laptops, and Syncia does not know why. Save it again on one of them".into())));
        self.denied().into_iter().map(|p| { let why = self.on.as_ref().and_then(|(place, _)| place.why(&p)); (p, why.map(|w| w.to_string())) }).chain(odd).collect()
    }
    pub fn has_repos(&self) -> bool {
        self.on.as_ref().is_some_and(|(place, _)| place.has_repos())
    }
    pub fn denied(&self) -> Vec<Path> {
        // What somebody changes in the copy of a trial goes nowhere.
        let copy = self.on.iter().filter(|_| self.trial == Some(Trial::Copy)).flat_map(|(place, _)| place.open_rows()).filter(|r| r.1.card.is_none()).map(|r| r.0);
        self.on.iter().flat_map(|(place, _)| place.denied()).chain(copy).collect()
    }
}

impl Fetch {
    fn new(want: &Want) -> Self {
        Fetch { want: want.clone(), next: 0, missing: VecDeque::new(), asked: 0, waits_for_sums: false }
    }
}
fn session(link: u32, round: u32) -> u64 {
    (link as u64) << 32 | round as u64
}
/// Something that the other laptop has not heard yet, and that no person must decide first.
fn news(place: &Place) -> bool {
    !place.untold(None).is_empty() || place.open_rows().iter().any(|r| r.1.card.is_none())
}
/// What to tell the person.
fn why(place: &Place, other: Option<String>) -> Option<String> {
    let error = place.error();
    place.still_there().err().or(error).map(|e| e.to_string()).or(other)
}
fn check<T>(r: Result<T, syncia_local::Error>, error: &mut Option<String>) -> Res<T> {
    r.map_err(|e| {
        *error = Some(e.to_string());
        syncia_core::Stop
    })
}

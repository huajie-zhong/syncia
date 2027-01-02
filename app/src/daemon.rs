//! The part that always runs: a thread for each folder, the connection, and the answers for the command line.
use crate::{
    compare::{self, Compared},
    config::{self, private, Config, FolderConfig, Offered},
    folder::{Event, Folder, Question, State, Time, Trial},
    hub::{Class, Line, LinkEvent, Route, Routes},
    link::{self, Link, PORT},
    log::note,
    space::{self, Space},
};
use std::{
    collections::BTreeSet,
    io::{self, BufRead, BufReader, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
        Arc, Condvar, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use syncia_core::{Keep, Store};
use syncia_local::{Old, Options, Place};

enum Do {
    Event(Event),
    /// A message for this folder.
    Talk(Vec<u8>),
    Ask(Box<dyn FnOnce(&mut Folder) + Send>),
    Stop,
}
struct Room {
    config: FolderConfig,
    to: Sender<Do>,
    thread: thread::JoinHandle<()>,
}

/// So long a person waits to see the other laptop's version. An older Syncia never answers.
const SHOWN: Duration = Duration::from_secs(8);

/// Counts what happened, for those who wait for it.
#[derive(Default)]
struct Bell(Mutex<u64>, Condvar);
impl Bell {
    fn ring(&self) {
        *lock(&self.0) += 1;
        self.1.notify_all()
    }
    /// Waits for more than `seen`, but not for ever.
    fn wait(&self, seen: u64, most: Duration) -> u64 {
        *self.1.wait_timeout_while(lock(&self.0), most, |n| *n == seen).unwrap_or_else(|e| e.into_inner()).0
    }
}
/// All that a status is made of.
struct Known {
    home: PathBuf,
    rooms: Arc<Vec<Room>>,
    current: Arc<Mutex<Option<u32>>>,
    bell: Arc<Bell>,
    /// What the other laptop is called.
    other: Arc<Mutex<Option<String>>>,
    offered: Arc<Mutex<Vec<Offered>>>,
    outdated: Arc<AtomicBool>,
    /// When both laptops had the same last, and what of that is on disk.
    same: Mutex<[Option<u64>; 2]>,
    /// How much space the old versions may take.
    limit: AtomicU64,
}

/// What the command line and the window can ask. One line of JSON each, and one line back.
#[derive(serde::Serialize, serde::Deserialize)]
pub enum Ask {
    Status,
    /// The status now, and again whenever it is another one, until one of the two ends. Empty lines mean nothing.
    Follow,
    Now,
    /// Folder, question as `Status` showed it, `true`: keep the version on this laptop.
    Answer(String, Vec<Shown>, bool),
    /// Folder and question: what is in the two versions? Waits for the other laptop, but not for long.
    Compare(String, Shown),
    /// The files that were saved last: with this in their path, at most so many, and only in this folder, if one is named.
    Recent(String, usize, Option<String>),
    /// Deletes the old versions up to this day, as `Status` showed it.
    DeleteOld(String),
    /// They may take so many bytes from now on.
    Allow(u64),
    Stop,
}
#[derive(Clone, Default, Debug, serde::Serialize, serde::Deserialize)]
pub struct Status {
    pub connected: bool,
    /// If it is not so now: when both laptops had the same files last, in seconds since 1970.
    #[serde(default)]
    pub same: Option<u64>,
    /// What the other laptop is called, if it ever said so.
    #[serde(default)]
    pub other: Option<String>,
    pub folders: Vec<FolderStatus>,
    /// The old versions take too much space, and a person has to say what to do.
    #[serde(default)]
    pub space: Option<Space>,
    /// Folders that only the other laptop has.
    #[serde(default)]
    pub offered: Vec<Offered>,
    /// The two laptops have versions of Syncia that do not understand each other.
    #[serde(default)]
    pub outdated: bool,
}
#[derive(Clone, Default, Debug, serde::Serialize, serde::Deserialize)]
pub struct FolderStatus {
    pub name: String,
    pub root: PathBuf,
    /// The other laptop has a folder with this name, and is connected.
    pub shared: bool,
    pub here: State,
    pub there: Option<State>,
    pub done: bool,
    pub error: Option<String>,
    pub questions: Vec<Shown>,
    /// Files that are locked or belong to somebody else.
    pub denied: Vec<String>,
    /// When all files of both laptops were read and compared last, in seconds since 1970.
    #[serde(default)]
    pub compared: Option<i64>,
    /// It is not synced for real.
    #[serde(default)]
    pub trial: Option<TrialStatus>,
}
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct TrialStatus {
    pub which: Trial,
    /// So many comparisons in a row found no difference. `None`: there was none yet.
    pub clean: Option<u32>,
    /// Files that differed in the last one, and Syncia did not know it.
    pub differ: Vec<String>,
    /// There are repositories in it, so it takes longer.
    #[serde(default)]
    pub git: bool,
}
impl TrialStatus {
    fn new(which: Trial, report: Option<syncia_local::Report>, git: bool) -> Self {
        let differ = report.iter().flat_map(|r| &r.differ).map(|p| String::from_utf8_lossy(p.bytes()).into()).collect();
        TrialStatus { which, clean: report.map(|r| r.clean), differ, git }
    }
}
/// A file that was saved, for people.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct File {
    pub folder: String,
    pub path: String,
    /// Seconds since 1970.
    pub time: i64,
    pub size: u64,
    /// The other laptop has it like this, as far as anybody knows.
    pub same: bool,
}
/// A question, for people. The versions are the first digits of their hash; no file is `None`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug, serde::Serialize, serde::Deserialize)]
pub struct Shown {
    pub path: String,
    pub here: Option<String>,
    pub there: Option<String>,
    /// So many more versions, which nobody saw before they were replaced, are in the history.
    #[serde(default)]
    pub lost: usize,
    pub answered: bool,
}
impl Shown {
    fn new(q: &Question) -> Self {
        let short = |v: syncia_core::Version| v.map(|h| h.0[..8].iter().map(|b| format!("{b:02x}")).collect());
        Shown { path: String::from_utf8_lossy(q.path.bytes()).into(), here: short(q.here), there: short(q.there), lost: q.lost, answered: q.answered }
    }
}

/// Runs until somebody asks it to stop. If it cannot, the file `stopped` says why.
pub fn run(home: &Path, port: Option<u16>) -> io::Result<()> {
    let why = home.join("stopped");
    let _ = std::fs::remove_file(&why);
    // One thread that is gone would leave a folder that is never synced again, and nobody would know.
    let (tell, before) = (why.clone(), std::panic::take_hook());
    std::panic::set_hook(Box::new(move |p| {
        let _ = std::fs::write(&tell, format!("a mistake in Syncia: {p}"));
        note(format!("a mistake in Syncia: {p}"));
        before(p);
        std::process::exit(101)
    }));
    run_until(home, port).inspect_err(|e| {
        note(format!("it ends: {e}"));
        drop(std::fs::write(why, e.to_string()))
    })
}
/// Why it is not running, as far as it knew.
pub fn stopped(home: &Path) -> Option<String> {
    std::fs::read_to_string(home.join("stopped")).ok()
}
fn run_until(home: &Path, port: Option<u16>) -> io::Result<()> {
    if ask::<Status>(home, &Ask::Status)?.is_some() {
        return Err(io::Error::other("Syncia is running already"));
    }
    if port.is_none() && !crate::setup::allowed()? {
        return Err(io::Error::other("first `syncia setup`"));
    }
    let config = Config::load(home)?;
    let pair = config.pair.clone().ok_or_else(|| io::Error::other("not connected with another laptop yet: `syncia pair`"))?;
    let key = pair.key()?;
    let _alone = config::alone(home)?;
    crate::log::start(home);
    note(format!("Syncia {} starts, with {} folders", env!("CARGO_PKG_VERSION"), config.folders.len()));
    let address = config::address(home);
    let start = Instant::now();
    let link: Arc<OnceLock<Link>> = Arc::default();
    let current: Arc<Mutex<Option<u32>>> = Arc::default();
    let waiting = Arc::new(AtomicUsize::new(0));
    let other = Arc::new(Mutex::new(config::other(home)));
    let offered: Arc<Mutex<Vec<Offered>>> = Arc::default();
    let outdated: Arc<AtomicBool> = Arc::default();

    let bell: Arc<Bell> = Arc::default();
    let mut rooms = vec![];
    for (ix, folder) in config.folders.iter().enumerate() {
        rooms.push(room(ix as u16, folder.clone(), pair.side(), start, link.clone(), waiting.clone(), bell.clone(), outdated.clone())?)
    }
    let rooms = Arc::new(rooms);

    let on = {
        let (rooms, link, current, home, bell, other, offered) = (rooms.clone(), link.clone(), current.clone(), Arc::new(home.to_path_buf()), bell.clone(), other.clone(), offered.clone());
        let routes = Mutex::new(Routes::new(rooms.iter().map(|r| r.config.wire()).collect(), config::name()));
        let mut at = address;
        let beside = home.clone();
        let address = Mutex::new(move |new| {
            if at != Some(new) {
                at = Some(new);
                if let Err(e) = config::save_address(&home, new) {
                    note(format!("could not remember the address: {e}"))
                }
            }
        });
        move |event: LinkEvent| {
            match event {
                LinkEvent::Up(n) => {
                    note("connected");
                    *lock(&current) = Some(n)
                }
                LinkEvent::Down => {
                    note("the connection is gone");
                    lock(&offered).clear();
                    *lock(&current) = None
                }
                LinkEvent::Address(at) => lock(&address)(at),
                LinkEvent::Message(..) => {}
            }
            if !matches!(event, LinkEvent::Message(..)) {
                bell.ring()
            }
            for route in lock(&routes).step(event) {
                let (room, what) = match route {
                    Route::Send { link: n, folder, bytes } => {
                        link.wait().send(n, Class::Ordered, folder, bytes);
                        continue;
                    }
                    Route::Name(name) => {
                        for room in rooms.iter() {
                            let _ = room.to.send(Do::Event(Event::Called(name.clone())));
                        }
                        let mut other = lock(&other);
                        if other.as_ref() != Some(&name) {
                            if let Err(e) = config::save_other(&beside, &name) {
                                note(format!("could not remember what the other laptop is called: {e}"))
                            }
                            *other = Some(name);
                            bell.ring()
                        }
                        continue;
                    }
                    Route::Alone(names) => {
                        *lock(&offered) = names.iter().filter_map(|n| Offered::new(n)).collect();
                        bell.ring();
                        continue;
                    }
                    Route::Up(room, n) => (room, Do::Event(Event::Up(n))),
                    Route::Down(room) => (room, Do::Event(Event::Down)),
                    Route::Talk(room, bytes) => (room, Do::Talk(bytes)),
                };
                let _ = rooms[room].to.send(what);
            }
        }
    };
    let config = link::Config { me: pair.side(), key, port: port.unwrap_or(PORT), known: address.into_iter().collect(), beacons: port.is_none(), outdated: outdated.clone() };
    let started = Link::start(config, on)?;
    let _ = link.set(started.clone());

    let known = Arc::new(Known { home: home.into(), rooms: rooms.clone(), current, bell, other, offered, outdated, same: Mutex::new([config::same(home); 2]), limit: AtomicU64::new(space::limit(home)) });
    control(&known)?;
    note("it was asked to stop");
    known.remember();
    drop(known);
    started.stop();
    let Ok(rooms) = Arc::try_unwrap(rooms).or_else(|rooms| {
        // The connection still holds them for a moment.
        rooms.iter().for_each(|r| drop(r.to.send(Do::Stop)));
        while rooms.iter().any(|r| !r.thread.is_finished()) {
            thread::sleep(Duration::from_millis(5))
        }
        Err::<Vec<Room>, ()>(())
    }) else {
        return Ok(());
    };
    for room in rooms {
        let _ = room.to.send(Do::Stop);
        let _ = room.thread.join();
    }
    Ok(())
}
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn room(ix: u16, config: FolderConfig, me: syncia_core::Side, start: Instant, link: Arc<OnceLock<Link>>, waiting: Arc<AtomicUsize>, bell: Arc<Bell>, outdated: Arc<AtomicBool>) -> io::Result<Room> {
    let (to, todo) = mpsc::channel();
    let told = {
        let to = to.clone();
        move || {
            let to = to.clone();
            Box::new(move || drop(to.send(Do::Event(Event::Changed)))) as Box<dyn Fn() + Send>
        }
    };
    let (root, side, trial, name) = (config.root.clone(), config.side.clone(), config.trial, config.name.clone());
    let work = move || {
        let mut folder = Folder::new(root, side, me, Options::default(), told).trial(trial).saves_power(crate::power::on_battery);
        let mut line = Line::default();
        loop {
            let now = |i: Instant| i.duration_since(start) as Time;
            let wait = folder.next().map_or(Duration::from_secs(3600), |t| t.saturating_sub(now(Instant::now())));
            let event = match todo.recv_timeout(wait) {
                Ok(Do::Event(event)) => event,
                Ok(Do::Talk(bytes)) => match postcard::from_bytes(&bytes) {
                    Ok(talk) => Event::Peer(talk),
                    Err(e) => {
                        // What is sealed arrives as it was sent, so the other Syncia means something by it.
                        outdated.store(true, Ordering::SeqCst);
                        note(format!("{name}: a message that only another version of Syncia understands: {e}"));
                        bell.ring();
                        continue;
                    }
                },
                Ok(Do::Ask(f)) => {
                    f(&mut folder);
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => Event::Tick,
                Ok(Do::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    if let Err(e) = folder.close() {
                        note(format!("{e}"))
                    }
                    return;
                }
            };
            match event {
                Event::Up(n) => line.up(Some(n)),
                Event::Down => line.up(None),
                _ => {}
            }
            let (before, compared) = (folder.error.clone(), folder.compared());
            let out = folder.step(now(Instant::now()), event);
            bell.ring();
            if let Some(error) = folder.error.as_ref().filter(|e| before.as_ref() != Some(e)) {
                note(format!("{name}: {error}"))
            } else if before.is_some() && folder.error.is_none() {
                note(format!("{name}: it goes on"))
            }
            if let Some(r) = folder.compared().filter(|r| compared.as_ref() != Some(r)) {
                note(format!("{name}: all {} files were compared, and {} differed", r.files, r.differ.len()));
                for path in r.differ.iter().take(20) {
                    note(format!("{name}: {} was not the same, and nobody had noticed", String::from_utf8_lossy(path.bytes())))
                }
            }
            let Some(link) = link.get() else { continue };
            for talk in out {
                match (line.class(talk.bulk()), postcard::to_stdvec(&talk)) {
                    (Some((n, class)), Ok(bytes)) => link.send(n, class, ix, bytes),
                    (_, Err(e)) => note(format!("{e}")),
                    (None, _) => {}
                }
            }
            if let Some(waits) = line.waits(folder.waiting()) {
                let others = if waits { waiting.fetch_add(1, Ordering::SeqCst) } else { waiting.fetch_sub(1, Ordering::SeqCst) - 1 };
                if others == 0 {
                    link.busy(waits)
                }
            }
        }
    };
    let thread = thread::Builder::new().name(config.name.clone()).spawn(work)?;
    Ok(Room { config, to, thread })
}

// ---- Command line ----

fn control(known: &Arc<Known>) -> io::Result<()> {
    let (home, rooms) = (&known.home, &known.rooms);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut secret = [0; 16];
    getrandom::fill(&mut secret).map_err(io::Error::other)?;
    let secret: String = secret.iter().map(|b| format!("{b:02x}")).collect();
    // Who can read this file is allowed to ask.
    private(&home.join("control"), format!("{} {secret}", listener.local_addr()?.port()).as_bytes())?;
    for stream in listener.incoming().flatten() {
        let answer = || -> io::Result<bool> {
            stream.set_read_timeout(Some(Duration::from_secs(2)))?;
            let mut lines = BufReader::new(&stream).lines();
            if lines.next().transpose()?.as_deref() != Some(&secret) {
                return Ok(true);
            }
            let ask: Ask = serde_json::from_str(&lines.next().transpose()?.unwrap_or_default())?;
            let on = !matches!(ask, Ask::Stop);
            let answer = match ask {
                Ask::Stop => serde_json::to_string(&())?,
                Ask::Now => {
                    rooms.iter().for_each(|r| drop(r.to.send(Do::Event(Event::Now))));
                    serde_json::to_string(&())?
                }
                Ask::DeleteOld(day) => {
                    rooms.iter().for_each(|r| drop(r.to.send(Do::Event(Event::DeleteOld(day.clone())))));
                    // Until it is done.
                    rooms.iter().for_each(|r| _ = ask_room(r, |_| ()));
                    serde_json::to_string(&())?
                }
                Ask::Allow(bytes) => {
                    space::allow(home, bytes)?;
                    known.limit.store(bytes, Ordering::SeqCst);
                    known.bell.ring();
                    serde_json::to_string(&())?
                }
                Ask::Status => serde_json::to_string(&known.status())?,
                Ask::Follow => {
                    let (known, stream) = (known.clone(), stream.try_clone()?);
                    // It ends when nobody listens any more, or with the program.
                    thread::Builder::new().name("follow".into()).spawn(move || drop(known.follow(stream)))?;
                    return Ok(true);
                }
                Ask::Compare(folder, shown) => {
                    let (known, mut stream) = (known.clone(), stream.try_clone()?);
                    thread::Builder::new().name("compare".into()).spawn(move || {
                        let answer = serde_json::to_string(&known.compare(&folder, &shown)).unwrap_or_default();
                        drop(stream.write_all((answer + "\n").as_bytes()))
                    })?;
                    return Ok(true);
                }
                Ask::Recent(find, most, only) => {
                    rooms.iter().for_each(|r| drop(r.to.send(Do::Event(Event::Seen))));
                    let find = find.to_lowercase();
                    let mut files: Vec<File> = rooms.iter().filter(|r| only.as_ref().is_none_or(|o| *o == r.config.name)).flat_map(|room| {
                        let (folder, find) = (room.config.name.clone(), find.clone());
                        let files = ask_room(room, move |f| f.recent(&find, most)).unwrap_or_default();
                        files.into_iter().map(move |(r, same)| File { folder: folder.clone(), path: String::from_utf8_lossy(r.path.bytes()).into(), time: r.time, size: r.size, same })
                    }).collect();
                    files.sort_by(|a, b| (b.time, &a.path).cmp(&(a.time, &b.path)));
                    files.truncate(most);
                    serde_json::to_string(&files)?
                }
                Ask::Answer(name, shown, mine) => {
                    let count = shown.len();
                    let shown: BTreeSet<Shown> = shown.into_iter().collect();
                    let room = rooms.iter().find(|r| r.config.name == name);
                    let questions = room.and_then(|r| ask_room(r, move |f| f.questions().into_iter().filter(|q| shown.contains(&Shown::new(q))).collect::<Vec<_>>())).unwrap_or_default();
                    let all = questions.len() == count;
                    if let (Some(room), true) = (room, all) {
                        let _ = room.to.send(Do::Event(Event::Answer(questions, if mine { Keep::Mine } else { Keep::Theirs })));
                    }
                    serde_json::to_string(&all)?
                }
            };
            (&stream).write_all((answer + "\n").as_bytes())?;
            Ok(on)
        };
        match answer() {
            Ok(false) => break,
            Ok(true) => {}
            Err(e) => note(format!("command line: {e}")),
        }
    }
    let _ = std::fs::remove_file(home.join("control"));
    Ok(())
}
fn ask_room<T: Send + 'static>(room: &Room, f: impl FnOnce(&mut Folder) -> T + Send + 'static) -> Option<T> {
    let (tell, told) = mpsc::channel();
    room.to.send(Do::Ask(Box::new(move |folder| drop(tell.send(f(folder)))))).ok()?;
    told.recv_timeout(Duration::from_secs(10)).ok()
}
fn status(rooms: &[Room]) -> Vec<(FolderStatus, Old)> {
    let folders = rooms.iter().map(|room| {
        let (name, root, trial) = (room.config.name.clone(), room.config.root.clone(), room.config.trial);
        let status = ask_room(room, move |f| (FolderStatus {
            name,
            root,
            shared: f.linked(),
            here: f.state(),
            there: f.theirs,
            done: f.done(),
            error: f.error.clone(),
            questions: f.questions().iter().map(Shown::new).collect(),
            denied: f.denied_now().into_iter().map(|(p, why)| {
                let name = crate::say::name(&String::from_utf8_lossy(p.bytes()));
                why.map_or(name.clone(), |why| format!("{name}: {why}"))
            }).collect(),
            compared: f.compared().map(|r| r.time),
            trial: trial.map(|which| TrialStatus::new(which, f.last_report(), f.has_repos())),
        }, f.old.clone()));
        // A long answer means that it is busy.
        status.unwrap_or_else(|| (FolderStatus { name: room.config.name.clone(), root: room.config.root.clone(), here: State { busy: true, ..State::default() }, trial: trial.map(|which| TrialStatus::new(which, None, false)), ..FolderStatus::default() }, Old::default()))
    });
    folders.collect()
}
impl Known {
    fn status(&self) -> Status {
        let (folders, old): (Vec<_>, Vec<_>) = status(&self.rooms).into_iter().unzip();
        let connected = lock(&self.current).is_some();
        let mut same = lock(&self.same);
        let mut live = folders.iter().filter(|f| f.trial.is_none()).peekable();
        let now = connected && live.peek().is_some() && live.all(|f| f.done && f.error.is_none());
        if now {
            same[0] = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).ok().map(|t| t.as_secs())
        }
        // Not for every save. After a power cut it may say too early a time, but never too late a one.
        let write = !now && same[0].is_some_and(|t| t >= same[1].unwrap_or(0) + 60);
        let status = Status { connected, same: same[0].filter(|_| !now), other: lock(&self.other).clone(), folders, space: space::over(&old, self.limit.load(Ordering::SeqCst)), offered: lock(&self.offered).clone(), outdated: self.outdated.load(Ordering::SeqCst) };
        drop(same);
        if write {
            self.remember()
        }
        status
    }
    fn compare(&self, folder: &str, shown: &Shown) -> Compared {
        let Some(room) = self.rooms.iter().find(|r| r.config.name == folder) else { return Compared::default() };
        let which = shown.clone();
        let asked = ask_room(room, move |f| {
            let q = f.questions().into_iter().find(|q| Shown::new(q) == which)?;
            let here = q.here.and_then(|h| f.saved(&q.path, h));
            Some((q, here))
        });
        let Some((q, here)) = asked.flatten() else { return Compared::default() };
        let Some(hash) = q.there else { return compare::compare(here, None) };
        let _ = room.to.send(Do::Event(Event::Show(q.path.clone(), hash)));
        let end = Instant::now() + SHOWN;
        let there = loop {
            let (seen, path) = (*lock(&self.bell.0), q.path.clone());
            match ask_room(room, move |f| f.shown(&path, hash)) {
                Some(Some(there)) => break there,
                _ if Instant::now() >= end => break None,
                _ => self.bell.wait(seen, end.saturating_duration_since(Instant::now())),
            };
        };
        compare::compare(here, there)
    }
    /// For the next start.
    fn remember(&self) {
        let mut same = lock(&self.same);
        if same[0] == same[1] {
            return;
        }
        match config::save_same(&self.home, same[0].unwrap_or(0)) {
            Ok(()) => same[1] = same[0],
            Err(e) => note(format!("could not remember when both were the same: {e}")),
        }
    }
    fn follow(&self, mut to: TcpStream) -> io::Result<()> {
        to.set_write_timeout(Some(Duration::from_secs(10)))?;
        let (mut seen, mut last) = (*lock(&self.bell.0), String::new());
        loop {
            let start = Instant::now();
            let new = serde_json::to_string(&self.status())?;
            // An empty line finds out whether anybody listens.
            to.write_all(if new == last { "\n".into() } else { format!("{new}\n") }.as_bytes())?;
            last = new;
            // Many open files take long to list, and to tell of them must not cost more than to sync them.
            thread::sleep(Duration::from_millis(250).max(start.elapsed() * 20));
            seen = self.bell.wait(seen, Duration::from_secs(60))
        }
    }
}
/// Calls `tell` with every new status, until it returns `false`. Returns when the program has ended, or none is running.
pub fn follow(home: &Path, mut tell: impl FnMut(Status) -> bool) -> io::Result<()> {
    let Some(stream) = say(home, &Ask::Follow)? else { return Ok(()) };
    // It writes something once a minute. If it does not, it hangs, and what it said last may not be true any more.
    stream.set_read_timeout(Some(Duration::from_secs(150)))?;
    for line in BufReader::new(stream).lines() {
        let line = match line {
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => break, // on Windows a program that ends says it like this
            line => line?,
        };
        if !line.is_empty() && !tell(serde_json::from_str(&line)?) {
            break;
        }
    }
    Ok(())
}
fn say(home: &Path, ask: &Ask) -> io::Result<Option<TcpStream>> {
    let Ok(at) = std::fs::read_to_string(home.join("control")) else { return Ok(None) };
    let (port, secret) = at.split_once(' ').ok_or_else(|| io::Error::other("the file `control` is damaged"))?;
    let port = port.parse().map_err(io::Error::other)?;
    let Ok(mut stream) = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2)) else { return Ok(None) };
    stream.write_all(format!("{secret}\n{}\n", serde_json::to_string(ask)?).as_bytes())?;
    Ok(Some(stream))
}
/// Asks the running program. `None`: none is running.
pub fn ask<T: serde::de::DeserializeOwned>(home: &Path, ask: &Ask) -> io::Result<Option<T>> {
    let Some(stream) = say(home, ask)? else { return Ok(None) };
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(Some(serde_json::from_str(&line)?))
}

/// Makes the folder that Syncia needs beside a synced one, and checks that this can work. Only here do the two copies
/// get their first common checkpoint: if records are lost later, nothing may look like new.
pub fn prepare(config: &FolderConfig, key: &link::Key) -> io::Result<()> {
    std::fs::create_dir_all(&config.root)?;
    syncia_local::fits(&config.root).map_err(io::Error::other)?;
    let mut place = Place::adopt(&config.root, &config.side, Options::default()).map_err(io::Error::other)?;
    if place.head().point.is_none() {
        place.pair(config.first(key)).map_err(io::Error::other)?
    }
    place.close().map_err(io::Error::other)
}

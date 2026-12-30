//! The part that always runs: a thread for each folder, the connection, and the answers for the command line.
use crate::{
    config::{self, private, Config, FolderConfig},
    folder::{Event, Folder, Question, State, Time},
    hub::{Class, Line, LinkEvent, Route, Routes},
    link::{self, Link, PORT},
};
use std::{
    collections::BTreeSet,
    io::{self, BufRead, BufReader, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path as File, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use syncia_core::{Keep, Store};
use syncia_local::{Options, Place};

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

/// What the command line can ask. One line of JSON each, and one line back.
#[derive(serde::Serialize, serde::Deserialize)]
pub enum Ask {
    Status,
    Now,
    /// Folder, question as `Status` showed it, `true`: keep the version on this laptop.
    Answer(String, Vec<Shown>, bool),
    Stop,
}
#[derive(Default, Debug, serde::Serialize, serde::Deserialize)]
pub struct Status {
    pub connected: bool,
    pub folders: Vec<FolderStatus>,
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
pub fn run(home: &File, port: Option<u16>) -> io::Result<()> {
    let why = home.join("stopped");
    let _ = std::fs::remove_file(&why);
    // One thread that is gone would leave a folder that is never synced again, and nobody would know.
    let (tell, before) = (why.clone(), std::panic::take_hook());
    std::panic::set_hook(Box::new(move |p| {
        let _ = std::fs::write(&tell, format!("a mistake in Syncia: {p}"));
        before(p);
        std::process::exit(101)
    }));
    run_until(home, port).inspect_err(|e| drop(std::fs::write(why, e.to_string())))
}
/// Why it is not running, as far as it knew.
pub fn stopped(home: &File) -> Option<String> {
    std::fs::read_to_string(home.join("stopped")).ok()
}
fn run_until(home: &File, port: Option<u16>) -> io::Result<()> {
    if ask::<Status>(home, &Ask::Status)?.is_some() {
        return Err(io::Error::other("Syncia is running already"));
    }
    if port.is_none() && !crate::setup::allowed()? {
        return Err(io::Error::other("first `syncia setup`"));
    }
    let config = Config::load(home)?;
    let pair = config.pair.clone().ok_or_else(|| io::Error::other("not connected with another laptop yet: `syncia pair`"))?;
    let _alone = config::alone(home)?;
    let address = config::address(home);
    let start = Instant::now();
    let link: Arc<OnceLock<Link>> = Arc::default();
    let current: Arc<Mutex<Option<u32>>> = Arc::default();
    let waiting = Arc::new(AtomicUsize::new(0));

    let mut rooms = vec![];
    for (ix, folder) in config.folders.iter().enumerate() {
        rooms.push(room(ix as u16, folder.clone(), pair.side(), start, link.clone(), waiting.clone())?)
    }
    let rooms = Arc::new(rooms);

    let on = {
        let (rooms, link, current, home) = (rooms.clone(), link.clone(), current.clone(), home.to_path_buf());
        let routes = Mutex::new(Routes::new(rooms.iter().map(|r| r.config.name.clone()).collect()));
        let mut at = address;
        let address = Mutex::new(move |new| {
            if at != Some(new) {
                at = Some(new);
                if let Err(e) = config::save_address(&home, new) {
                    eprintln!("could not remember the address: {e}")
                }
            }
        });
        move |event: LinkEvent| {
            match event {
                LinkEvent::Up(n) => *lock(&current) = Some(n),
                LinkEvent::Down => *lock(&current) = None,
                LinkEvent::Address(at) => lock(&address)(at),
                LinkEvent::Message(..) => {}
            }
            for route in lock(&routes).step(event) {
                let (room, what) = match route {
                    Route::Send { link: n, folder, bytes } => {
                        link.wait().send(n, Class::Ordered, folder, bytes);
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
    let config = link::Config { me: pair.side(), key: pair.key, port: port.unwrap_or(PORT), known: address.into_iter().collect(), beacons: port.is_none() };
    let started = Link::start(config, on)?;
    let _ = link.set(started.clone());

    control(home, &rooms, &current)?;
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

fn room(ix: u16, config: FolderConfig, me: syncia_core::Side, start: Instant, link: Arc<OnceLock<Link>>, waiting: Arc<AtomicUsize>) -> io::Result<Room> {
    let (to, todo) = mpsc::channel();
    let told = {
        let to = to.clone();
        move || {
            let to = to.clone();
            Box::new(move || drop(to.send(Do::Event(Event::Changed)))) as Box<dyn Fn() + Send>
        }
    };
    let (root, side) = (config.root.clone(), config.side.clone());
    let work = move || {
        let mut folder = Folder::new(root, side, me, Options::default(), told);
        let mut line = Line::default();
        loop {
            let now = |i: Instant| i.duration_since(start) as Time;
            let wait = folder.next().map_or(Duration::from_secs(3600), |t| t.saturating_sub(now(Instant::now())));
            let event = match todo.recv_timeout(wait) {
                Ok(Do::Event(event)) => event,
                Ok(Do::Talk(bytes)) => match postcard::from_bytes(&bytes) {
                    Ok(talk) => Event::Peer(talk),
                    Err(e) => {
                        eprintln!("a message that makes no sense: {e}");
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
                        eprintln!("{e}")
                    }
                    return;
                }
            };
            match event {
                Event::Up(n) => line.up(Some(n)),
                Event::Down => line.up(None),
                _ => {}
            }
            let before = folder.error.clone();
            let out = folder.step(now(Instant::now()), event);
            if let Some(error) = folder.error.as_ref().filter(|e| before.as_ref() != Some(e)) {
                eprintln!("{error}")
            }
            let Some(link) = link.get() else { continue };
            for talk in out {
                match (line.class(talk.bulk()), postcard::to_stdvec(&talk)) {
                    (Some((n, class)), Ok(bytes)) => link.send(n, class, ix, bytes),
                    (_, Err(e)) => eprintln!("{e}"),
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

fn control(home: &File, rooms: &Arc<Vec<Room>>, current: &Arc<Mutex<Option<u32>>>) -> io::Result<()> {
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
                Ask::Status => serde_json::to_string(&status(rooms, lock(current).is_some()))?,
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
            Err(e) => eprintln!("command line: {e}"),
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
fn status(rooms: &[Room], connected: bool) -> Status {
    let folders = rooms.iter().map(|room| {
        let (name, root) = (room.config.name.clone(), room.config.root.clone());
        let status = ask_room(room, move |f| FolderStatus {
            name,
            root,
            shared: f.linked(),
            here: f.state(),
            there: f.theirs,
            done: f.done(),
            error: f.error.clone(),
            questions: f.questions().iter().map(Shown::new).collect(),
            denied: f.denied().iter().map(|p| String::from_utf8_lossy(p.bytes()).into()).collect(),
        });
        // A long answer means that it is busy.
        status.unwrap_or_else(|| FolderStatus { name: room.config.name.clone(), root: room.config.root.clone(), here: State { busy: true, ..State::default() }, ..FolderStatus::default() })
    });
    Status { connected, folders: folders.collect() }
}
/// Asks the running program. `None`: none is running.
pub fn ask<T: serde::de::DeserializeOwned>(home: &File, ask: &Ask) -> io::Result<Option<T>> {
    let Ok(at) = std::fs::read_to_string(home.join("control")) else { return Ok(None) };
    let (port, secret) = at.split_once(' ').ok_or_else(|| io::Error::other("the file `control` is damaged"))?;
    let port = port.parse().map_err(io::Error::other)?;
    let Ok(mut stream) = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2)) else { return Ok(None) };
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    stream.write_all(format!("{secret}\n{}\n", serde_json::to_string(ask)?).as_bytes())?;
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

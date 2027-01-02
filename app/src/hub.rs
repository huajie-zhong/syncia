//! Decides about the connection to the other laptop: when to look for it, which connection counts, when one is dead.
//! It has no thread, no socket and no clock, so `verify/whole` can run it with every kind of bad luck.
//!
//! Both laptops look for each other, because a firewall may let only one direction through. So there can be two
//! connections for a moment. The leader decides: it numbers the one that counts, and only then may anything be sent.
use std::{collections::BTreeMap, net::SocketAddr, time::Duration};
use syncia_core::Side;

/// Since the program started.
pub type Time = Duration;

/// Silence before a ping, while something is on its way and otherwise, and the time for its answer.
const SILENT_BUSY: Time = Duration::from_secs(2);
const SILENT: Time = Duration::from_secs(30);
const ANSWER: Time = Duration::from_secs(4);
/// Who receives says so this often. On a slow network a ping waits behind the bytes that are on their way already.
const RECEIVING: Time = Duration::from_secs(1);
/// When to look for the other laptop after something happened, in seconds. After that, once a minute.
const TRIES: [u64; 12] = [0, 1, 2, 5, 10, 15, 20, 30, 45, 60, 80, 100];
/// This laptop slept if a timer is so late.
const SLEPT: Time = Duration::from_secs(5);

/// What goes first when several things wait. Within one class nothing overtakes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Control,
    Ordered,
    Bulk,
}
#[derive(Debug)]
pub enum LinkEvent {
    Up(u32),
    Down,
    /// Folder and message.
    Message(u16, Vec<u8>),
    /// The other laptop was reached at this address.
    Address(SocketAddr),
}
/// What happened.
pub enum In<C> {
    /// A connection on which both have proved that they know the key. `peer`: where the other laptop listens. `dialled`:
    /// the address, if it was this one that dialled.
    Proved { conn: C, peer: SocketAddr, dialled: Option<SocketAddr> },
    Failed(SocketAddr),
    /// Some bytes came on this connection.
    Heard(u64),
    Message { conn: u64, class: Class, folder: u16, bytes: Vec<u8> },
    Closed(u64),
    /// The other laptop listens at `at`. `answer`: it has heard from this one. `back`: for the answer.
    Beacon { at: SocketAddr, answer: bool, back: SocketAddr },
    /// Something happened that makes it likely that the other laptop can be reached now.
    Poke,
    Send { link: u32, class: Class, folder: u16, bytes: Vec<u8> },
    Busy(bool),
}
/// A connection. It ends when it is dropped.
pub trait Conn {
    /// From now on it reports with this number. `false`: it cannot.
    fn start(&mut self, id: u64) -> bool;
    fn push(&self, class: Class, folder: u16, bytes: Vec<u8>);
    /// Nothing waits to be sent.
    fn empty(&self) -> bool;
}
pub trait Net {
    type Conn: Conn;
    /// Ask everybody nearby.
    fn ask(&mut self);
    fn answer(&mut self, to: SocketAddr);
    /// Later there is `Proved` or `Failed`. `false`: there is not.
    fn dial(&mut self, at: SocketAddr) -> bool;
    fn tell(&mut self, event: LinkEvent);
}

struct Open<C> {
    conn: C,
    peer: SocketAddr,
    /// When the last byte came.
    heard: Time,
    ping: Option<Time>,
    /// When this laptop said last that it receives something.
    told: Time,
}
pub struct Hub<N: Net> {
    pub net: N,
    me: Side,
    conns: BTreeMap<u64, Open<N::Conn>>,
    next_id: u64,
    /// The one that counts, and its number.
    current: Option<(u64, u32)>,
    link: u32,
    /// Addresses, and whether somebody dials there right now.
    seen: BTreeMap<SocketAddr, bool>,
    /// Since when, and the next entry of `TRIES`.
    tries: Option<(Time, usize)>,
    busy: bool,
    /// The last beacon that was acted on.
    answered: Option<Time>,
}

/// Control messages.
const PING: u8 = 0;
const PONG: u8 = 1;
const USE: u8 = 2;

impl<N: Net> Hub<N> {
    /// `link`: the numbers of connections start here, best at random.
    pub fn new(net: N, me: Side, known: &[SocketAddr], link: u32, now: Time) -> Self {
        let seen = known.iter().map(|a| (*a, false)).collect();
        Hub { net, me, conns: BTreeMap::new(), next_id: 0, current: None, link, seen, tries: Some((now, 0)), busy: false, answered: None }
    }
    /// When it wants to be called again, even if nothing happens.
    pub fn next(&self) -> Option<Time> {
        let current = self.current.and_then(|c| self.conns.get(&c.0));
        let link = current.map(|c| match c.ping {
            Some(at) => at + ANSWER,
            None => c.heard + self.silent(),
        });
        let look = self.tries.map(|(since, n)| since + Duration::from_secs(TRIES.get(n).copied().unwrap_or_else(|| (n - TRIES.len() + 3) as u64 * 60)));
        [link, look].into_iter().flatten().min()
    }
    pub fn step(&mut self, now: Time, event: Option<In<N::Conn>>) {
        if self.next().is_some_and(|due| due + SLEPT < now) {
            self.look(now)
        }
        if let Some(event) = event {
            self.handle(now, event)
        }
        self.tick(now)
    }
    fn silent(&self) -> Time {
        if self.busy {
            SILENT_BUSY
        } else {
            SILENT
        }
    }
    fn tick(&mut self, now: Time) {
        let silent = self.silent();
        if let Some((id, open)) = self.current.and_then(|c| Some((c.0, self.conns.get_mut(&c.0)?))) {
            match open.ping {
                Some(at) if at + ANSWER <= now => self.closed(now, id),
                None if open.heard + silent <= now => open.ping(now),
                _ => {}
            }
        }
        if let Some((since, n)) = self.tries {
            if self.current.is_some() {
                self.tries = None
            } else if self.next().is_some_and(|t| t <= now) {
                self.tries = Some((since, n + 1));
                self.net.ask();
                for at in self.seen.keys().copied().collect::<Vec<_>>() {
                    self.dial(at)
                }
            }
        }
    }
    fn look(&mut self, now: Time) {
        match self.current.and_then(|c| self.conns.get_mut(&c.0)) {
            None => self.tries = Some((now, 0)),
            Some(open) if open.ping.is_none() => open.ping(now),
            _ => {}
        }
    }
    fn dial(&mut self, at: SocketAddr) {
        if !std::mem::replace(self.seen.entry(at).or_default(), true) && !self.net.dial(at) {
            self.seen.insert(at, false);
        }
    }

    fn handle(&mut self, now: Time, event: In<N::Conn>) {
        match event {
            In::Proved { conn, peer, dialled } => {
                if let Some(at) = dialled {
                    self.seen.insert(at, false);
                }
                self.proved(now, conn, peer)
            }
            In::Failed(at) => {
                self.seen.insert(at, false);
            }
            In::Heard(id) => {
                self.heard(now, id);
                self.receiving(now, id)
            }
            In::Message { conn, class, folder, bytes } => {
                self.heard(now, conn);
                if class == Class::Control {
                    self.control(conn, &bytes)
                } else if self.current.is_some_and(|c| c.0 == conn) {
                    self.receiving(now, conn);
                    self.net.tell(LinkEvent::Message(folder, bytes))
                }
            }
            In::Closed(id) => self.closed(now, id),
            In::Beacon { at, answer, back } => {
                // Whoever sends beacons has no connection, so if there is one here, it is dead.
                if self.answered.is_some_and(|t| now < t + Duration::from_secs(2)) {
                    return;
                }
                self.answered = Some(now);
                if !answer {
                    self.net.answer(back)
                }
                self.dial(at)
            }
            In::Poke => self.look(now),
            In::Send { link, class, folder, bytes } => {
                if let Some(open) = self.current.filter(|c| c.1 == link).and_then(|c| self.conns.get(&c.0)) {
                    open.conn.push(class, folder, bytes)
                }
            }
            In::Busy(busy) => self.busy = busy,
        }
    }
    fn heard(&mut self, now: Time, id: u64) {
        if let Some(open) = self.conns.get_mut(&id) {
            open.heard = now;
            open.ping = None
        }
    }
    fn receiving(&mut self, now: Time, id: u64) {
        if let Some(open) = self.conns.get_mut(&id).filter(|o| o.told + RECEIVING <= now) {
            open.told = now;
            open.conn.push(Class::Control, 0, vec![PONG])
        }
    }
    fn proved(&mut self, now: Time, mut conn: N::Conn, peer: SocketAddr) {
        let id = self.next_id;
        self.next_id += 1;
        if self.me == Side::Leader {
            // A newcomer wins only if the old connection does not answer. Silence alone says nothing: often there is nothing to say.
            // If it is dead, it is closed soon, and both dial again.
            if let Some(old) = self.current.and_then(|c| self.conns.get_mut(&c.0)) {
                match old.ping {
                    Some(at) if at + SILENT_BUSY <= now && (old.conn.empty() || old.heard + ANSWER <= now) => {}
                    Some(_) => return,
                    None => return old.ping(now),
                }
            }
        }
        if !conn.start(id) {
            return;
        }
        self.conns.insert(id, Open { conn, peer, heard: now, ping: None, told: now });
        if self.me == Side::Leader {
            self.link += 1;
            self.conns[&id].conn.push(Class::Control, 0, [&[USE][..], &self.link.to_le_bytes()].concat());
            self.take(id, self.link)
        }
    }
    fn control(&mut self, id: u64, bytes: &[u8]) {
        match *bytes {
            [PING] => {
                if let Some(open) = self.conns.get(&id) {
                    open.conn.push(Class::Control, 0, vec![PONG])
                }
            }
            [USE, a, b, c, d] if self.me == Side::Follower => self.take(id, u32::from_le_bytes([a, b, c, d])),
            _ => {}
        }
    }
    fn take(&mut self, id: u64, link: u32) {
        if self.current.is_some() {
            self.net.tell(LinkEvent::Down)
        }
        self.conns.retain(|i, _| *i == id);
        self.current = Some((id, link));
        self.tries = None;
        if let Some(open) = self.conns.get(&id) {
            self.net.tell(LinkEvent::Address(open.peer))
        }
        self.net.tell(LinkEvent::Up(link))
    }
    fn closed(&mut self, now: Time, id: u64) {
        self.conns.remove(&id);
        if self.current.is_some_and(|c| c.0 == id) {
            self.current = None;
            self.net.tell(LinkEvent::Down);
            self.look(now)
        }
    }
}
impl<C: Conn> Open<C> {
    fn ping(&mut self, now: Time) {
        self.ping = Some(now);
        self.conn.push(Class::Control, 0, vec![PING])
    }
}

/// Messages about the connection itself, not about a folder.
const NAMES: u16 = u16::MAX;
/// What people call the laptop. An older Syncia has no folder with this number, and does not listen.
const NAME: u16 = u16::MAX - 1;

/// What a folder that goes with this one is called. The real folder of a trial goes only with the copy, and never with one
/// that is synced for real.
fn partner(name: &str) -> String {
    match name.split_once('\n') {
        Some((name, "real")) => format!("{name}\ncopy"),
        Some((name, _)) => format!("{name}\nreal"),
        None => name.into(),
    }
}
/// Which folder of this laptop is which one of the other: they have the same name.
pub struct Routes {
    me: String,
    names: Vec<String>,
    current: Option<u32>,
    numbers: BTreeMap<u16, usize>,
}
pub enum Route {
    /// For the other laptop.
    Send { link: u32, folder: u16, bytes: Vec<u8> },
    /// What the other laptop is called.
    Name(String),
    /// The folders of the other laptop that have none here that goes with them, as in `FolderConfig::wire`.
    Alone(Vec<String>),
    Up(usize, u32),
    Down(usize),
    /// A message for this folder.
    Talk(usize, Vec<u8>),
}
impl Routes {
    pub fn new(names: Vec<String>, me: String) -> Self {
        Routes { me, names, current: None, numbers: BTreeMap::new() }
    }
    pub fn step(&mut self, event: LinkEvent) -> Vec<Route> {
        match event {
            LinkEvent::Up(link) => {
                self.current = Some(link);
                self.numbers.clear();
                vec![
                    Route::Send { link, folder: NAME, bytes: self.me.clone().into() },
                    Route::Send { link, folder: NAMES, bytes: postcard::to_stdvec(&self.names).unwrap_or_default() },
                ]
            }
            LinkEvent::Down => {
                self.current = None;
                (0..self.names.len()).map(Route::Down).collect()
            }
            LinkEvent::Address(_) => vec![],
            LinkEvent::Message(NAME, bytes) => {
                let name: String = String::from_utf8_lossy(&bytes).chars().filter(|c| !c.is_control()).take(40).collect();
                let name = name.trim();
                (!name.is_empty()).then(|| Route::Name(name.into())).into_iter().collect()
            }
            LinkEvent::Message(NAMES, bytes) => {
                let (Ok(theirs), Some(link)) = (postcard::from_bytes::<Vec<String>>(&bytes), self.current) else { return vec![] };
                self.numbers = theirs.iter().enumerate().filter_map(|(there, name)| Some((there as u16, self.names.iter().position(|n| *n == partner(name))?))).collect();
                let alone = theirs.into_iter().filter(|name| !self.names.contains(&partner(name))).collect();
                self.numbers.values().map(|here| Route::Up(*here, link)).chain([Route::Alone(alone)]).collect()
            }
            LinkEvent::Message(there, bytes) => self.numbers.get(&there).map(|here| Route::Talk(*here, bytes)).into_iter().collect(),
        }
    }
}

/// The end of one folder: it speaks on the connection that it knows of, which may be gone by now.
#[derive(Default)]
pub struct Line {
    link: Option<u32>,
    waits: bool,
}
impl Line {
    pub fn up(&mut self, link: Option<u32>) {
        self.link = link
    }
    /// The connection, and how urgent.
    pub fn class(&self, bulk: bool) -> Option<(u32, Class)> {
        Some((self.link?, if bulk { Class::Bulk } else { Class::Ordered }))
    }
    /// `Some`: this folder begins or ends to wait for an answer.
    pub fn waits(&mut self, waits: bool) -> Option<bool> {
        (self.link.is_some() && std::mem::replace(&mut self.waits, waits) != waits).then_some(waits)
    }
}

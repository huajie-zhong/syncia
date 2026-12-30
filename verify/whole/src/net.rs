//! The network between the laptops, and the two ends of each connection. What to do with them is decided by the real `Hub`.
use crate::hub::{Class, Conn, Hub, In, Line, LinkEvent, Net, Route, Routes};
use std::{cell::RefCell, collections::VecDeque, net::SocketAddr, rc::Rc, time::Duration};
use syncia_core::Side;

type Message = (Class, u16, Vec<u8>);
const MS: Duration = Duration::from_millis(1);
const S: Duration = Duration::from_secs(1);
/// So many messages are with the system already, where nothing overtakes any more.
const TAKEN: usize = 3;

/// One direction of a connection.
#[derive(Default)]
struct Way {
    waiting: [VecDeque<Message>; 3],
    taken: VecDeque<Message>,
    /// When the first of `taken` began, and how often its parts were heard of.
    first: Option<(Duration, u32)>,
    /// The sender has closed it. What is taken still arrives.
    end: bool,
    ended: bool,
}
/// What becomes of the bytes: `Told`: the other computer says that it knows nothing of this connection.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lost { No, Told, Silent }
struct Pair {
    ids: [Option<u64>; 2],
    /// Which end the program still has.
    open: [bool; 2],
    lost: [Lost; 2],
    ways: [Way; 2],
}
#[derive(Default)]
pub struct Wires {
    pairs: Vec<Pair>,
    /// What has happened for each hub, with the time when it hears of it.
    news: [Vec<(Duration, In<End>)>; 2],
    /// What the hub tells the folder.
    told: [VecDeque<LinkEvent>; 2],
    /// Nothing gets through.
    pub down: bool,
    /// Every message takes long.
    pub slow: bool,
    /// Broadcasts do not arrive.
    pub mute: bool,
    /// The firewall of this laptop lets nobody in.
    pub wall: [bool; 2],
    address: [u8; 2],
    /// Whether the computer is awake, and whether Syncia runs there.
    pub awake: [bool; 2],
    pub runs: [bool; 2],
    now: Duration,
}
type Shared = Rc<RefCell<Wires>>;
fn port(l: usize) -> u16 { 100 + l as u16 }
impl Wires {
    fn at(&self, l: usize) -> SocketAddr { SocketAddr::from(([10, 0, l as u8, self.address[l]], port(l))) }
    fn reach(&self) -> bool { !self.down && self.awake[0] && self.awake[1] }
    fn news(&mut self, l: usize, wait: Duration, what: In<End>) { if self.runs[l] { self.news[l].push((self.now + wait, what)) } }
    /// The computer breaks off all connections, and says so to its programs.
    pub fn reset(&mut self) { for i in 0..self.pairs.len() { for l in 0..2 { self.pairs[i].lost = [Lost::Silent; 2]; self.closed(i, l) } } }
    fn closed(&mut self, i: usize, l: usize) { if let (true, Some(id)) = (self.pairs[i].open[l], self.pairs[i].ids[l]) { self.news(l, Duration::ZERO, In::Closed(id)) } }
    /// Another address: what was open leads nowhere, and nobody is told.
    pub fn moved(&mut self, l: usize) { self.address[l] += 1; for p in &mut self.pairs { p.lost = [Lost::Silent; 2] } }
    /// The computer stops at once.
    pub fn dead(&mut self, l: usize) { for p in &mut self.pairs { p.open[l] = false; if p.lost[1 - l] == Lost::No { p.lost[1 - l] = Lost::Told } p.ways[l] = Way::default() } }
    /// Moves everything on. `true`: something with content.
    fn flow(&mut self) -> bool {
        let mut some = false;
        for i in 0..self.pairs.len() { for l in 0..2 {
            let reach = self.reach();
            let slow = if self.slow { 10 * S } else { Duration::ZERO };
            let now = self.now;
            let p = &mut self.pairs[i];
            let way = &mut p.ways[l];
            // The urgent ones first. A long one is cut into parts, so a later one of another class can still arrive before it.
            while way.taken.len() < TAKEN {
                let Some(m) = way.waiting.iter_mut().find_map(|w| w.pop_front()) else { break };
                let mut at = way.taken.len();
                while at > 1 && (way.taken[at - 1].0 as usize) > m.0 as usize && sim_os::kernel::random() % 2 == 0 { at -= 1 }
                way.taken.insert(at, m)
            }
            if !reach { way.first = None; continue }
            if p.lost[l] != Lost::No {
                // Whoever speaks into nothing is told so, if the other computer runs.
                let spoke = !way.taken.is_empty();
                way.taken.clear();
                if spoke && p.lost[l] == Lost::Told { self.closed(i, l) }
                continue
            }
            if !p.open[1 - l] { way.taken.clear(); continue }
            let Some(id) = p.ids[1 - l] else { continue };
            let Some(m) = way.taken.front() else { if way.end && !std::mem::replace(&mut way.ended, true) { self.closed(i, 1 - l); some = true } continue };
            let (since, parts) = *way.first.get_or_insert((now, 0));
            let cost = if m.0 == Class::Control { slow / 100 } else { slow };
            if now < since + cost {
                if since + S * (parts + 1) / 2 <= now { way.first = Some((since, parts + 1)); self.news[1 - l].push((now, In::Heard(id))) }
                continue
            }
            way.first = None;
            let (class, folder, bytes) = way.taken.pop_front().unwrap();
            some |= class != Class::Control;
            self.news[1 - l].push((now, In::Message { conn: id, class, folder, bytes }))
        } }
        some
    }
    fn next(&self) -> Option<Duration> {
        let news = (0..2).filter(|&l| self.awake[l]).flat_map(|l| self.news[l].iter().map(|n| n.0));
        let parts = self.pairs.iter().flat_map(|p| &p.ways).filter(|_| self.reach()).filter_map(|w| { let (since, n) = w.first?; let cost = if w.taken.front()?.0 == Class::Control { S / 10 } else { 10 * S }; Some((since + S * (n + 1) / 2).min(since + cost)) });
        // Something that was only just said.
        let fresh = self.reach() && self.pairs.iter().any(|p| (0..2).any(|l| { let w = &p.ways[l]; w.first.is_none() && (!w.taken.is_empty() || w.waiting.iter().any(|x| !x.is_empty())) && (p.lost[l] != Lost::No || !p.open[1 - l] || p.ids[1 - l].is_some()) }));
        news.chain(parts).chain(fresh.then_some(self.now)).min()
    }
}
/// The end that laptop `l` has.
pub struct End { l: usize, i: usize, wires: Shared }
impl Conn for End {
    fn start(&mut self, id: u64) -> bool { self.wires.borrow_mut().pairs[self.i].ids[self.l] = Some(id); true }
    fn push(&self, class: Class, folder: u16, bytes: Vec<u8>) { self.wires.borrow_mut().pairs[self.i].ways[self.l].waiting[class as usize].push_back((class, folder, bytes)) }
    fn empty(&self) -> bool { self.wires.borrow().pairs[self.i].ways[self.l].waiting.iter().all(|w| w.is_empty()) }
}
impl Drop for End {
    fn drop(&mut self) {
        let mut w = self.wires.borrow_mut();
        let p = &mut w.pairs[self.i];
        if !p.open[self.l] { return }
        p.open[self.l] = false;
        p.ways[self.l].waiting = Default::default();
        p.ways[self.l].end = true;
        if let Some(id) = p.ids[self.l] { w.news(self.l, Duration::ZERO, In::Closed(id)) }
    }
}
/// The network as laptop `l` sees it.
pub struct Here { l: usize, wires: Shared }
impl Net for Here {
    type Conn = End;
    fn ask(&mut self) {
        let mut w = self.wires.borrow_mut();
        let (l, at) = (self.l, w.at(self.l));
        if w.reach() && !w.mute && !w.wall[1 - l] { w.news(1 - l, MS, In::Beacon { at, answer: false, back: at }) }
    }
    /// A firewall lets an answer in.
    fn answer(&mut self, to: SocketAddr) {
        let mut w = self.wires.borrow_mut();
        let (l, at) = (self.l, w.at(self.l));
        if w.reach() && to == w.at(1 - l) { w.news(1 - l, MS, In::Beacon { at, answer: true, back: at }) }
    }
    fn dial(&mut self, at: SocketAddr) -> bool {
        let mut w = self.wires.borrow_mut();
        let (l, there) = (self.l, 1 - self.l);
        if !w.reach() || w.wall[there] || at != w.at(there) { w.news(l, 4 * S, In::Failed(at)); return true }
        if !w.runs[there] { w.news(l, MS, In::Failed(at)); return true }
        let i = w.pairs.len();
        w.pairs.push(Pair { ids: [None; 2], open: [true; 2], lost: [Lost::No; 2], ways: Default::default() });
        // Either of them can be the first to know.
        let (a, b) = if sim_os::kernel::random() % 2 == 0 { (MS, 3 * MS) } else { (3 * MS, MS) };
        let (here, peer) = (w.at(l), at);
        w.news(l, a, In::Proved { conn: End { l, i, wires: self.wires.clone() }, peer, dialled: Some(at) });
        w.news(there, b, In::Proved { conn: End { l: there, i, wires: self.wires.clone() }, peer: here, dialled: None });
        true
    }
    fn tell(&mut self, event: LinkEvent) { self.wires.borrow_mut().told[self.l].push_back(event) }
}

/// The connection's part of one running Syncia.
struct One { hub: Hub<Here>, routes: Routes, line: Line }
pub struct Network { pub wires: Shared, on: [Option<One>; 2], known: [Option<SocketAddr>; 2], pub trace: bool }
/// What one folder hears of the other laptop.
pub enum News { Up(u32), Down, Peer(Vec<u8>) }
/// The folder has another number on each laptop.
const FOLDER: &str = "files";
fn names(l: usize) -> Vec<String> { [&["other", FOLDER][..], &[FOLDER, "more", "other"]][l].iter().map(|s| s.to_string()).collect() }

impl Network {
    pub fn new(trace: bool) -> Self {
        let wires = Wires { awake: [true; 2], address: [1; 2], ..Wires::default() };
        // The one that was paired by typing the address of the other.
        let known = [None, Some(wires.at(0))];
        Network { wires: Rc::new(RefCell::new(wires)), on: [None, None], known, trace }
    }
    pub fn start(&mut self, l: usize, now: Duration) {
        self.wires.borrow_mut().runs[l] = true;
        let known: Vec<_> = self.known[l].into_iter().collect();
        let hub = Hub::new(Here { l, wires: self.wires.clone() }, [Side::Leader, Side::Follower][l], &known, sim_os::kernel::random() as u32 >> 1, now);
        self.on[l] = Some(One { hub, routes: Routes::new(names(l), format!("laptop {l}")), line: Line::default() })
    }
    /// The program ends. `dead`: the computer too, and nobody is told.
    pub fn stop(&mut self, l: usize, dead: bool) {
        let old = { let mut w = self.wires.borrow_mut(); if dead { w.dead(l) } w.runs[l] = false; w.told[l].clear(); std::mem::take(&mut w.news[l]) };
        drop(old);
        self.on[l] = None
    }
    /// What the folder says, and whether it waits for an answer.
    pub fn say(&mut self, l: usize, now: Duration, out: Vec<(bool, Vec<u8>)>, waits: bool) {
        let Some(o) = &mut self.on[l] else { return };
        let folder = names(l).iter().position(|n| n == FOLDER).unwrap() as u16;
        for (bulk, bytes) in out { if let Some((link, class)) = o.line.class(bulk) { o.hub.step(now, Some(In::Send { link, class, folder, bytes })) } }
        if let Some(w) = o.line.waits(waits) { o.hub.step(now, Some(In::Busy(w))) }
    }
    /// Time goes on. `true`: something happened that is not only the connection's own business.
    pub fn flow(&mut self, real: Duration, now: [Duration; 2]) -> bool {
        let some = { let mut w = self.wires.borrow_mut(); w.now = real; w.flow() };
        for l in 0..2 {
            loop {
                let news = { let mut w = self.wires.borrow_mut(); if !w.awake[l] { break } let i = w.news[l].iter().enumerate().filter(|n| n.1 .0 <= real).min_by_key(|n| n.1 .0).map(|n| n.0); i.map(|i| w.news[l].remove(i).1) };
                let (Some(news), Some(o)) = (news, &mut self.on[l]) else { break };
                if self.trace { println!("      {real:?} net {l}: {}", show(&news)) }
                o.hub.step(now[l], Some(news));
            }
            if !self.wires.borrow().awake[l] { continue }
            if let Some(o) = &mut self.on[l] { if o.hub.next().is_some_and(|t| t <= now[l]) { o.hub.step(now[l], None) } }
        }
        some
    }
    /// The next thing for the folder of `l`.
    pub fn news(&mut self, l: usize, now: Duration) -> Option<News> {
        loop {
            let event = self.wires.borrow_mut().told[l].pop_front()?;
            if let LinkEvent::Address(at) = event { self.known[l] = Some(at) }
            if self.trace { println!("      hub {l} says {}", match &event { LinkEvent::Message(f, b) => format!("message for {f}, {} bytes", b.len()), e => format!("{e:?}") }) }
            let o = self.on[l].as_mut()?;
            let mut out = None;
            for route in o.routes.step(event) {
                let mine = |f: usize| names(l)[f] == FOLDER;
                match route {
                    Route::Send { link, folder, bytes } => o.hub.step(now, Some(In::Send { link, class: Class::Ordered, folder, bytes })),
                    Route::Up(f, n) if mine(f) => { o.line.up(Some(n)); out = Some(News::Up(n)) }
                    Route::Down(f) if mine(f) => { o.line.up(None); out = Some(News::Down) }
                    Route::Talk(f, bytes) if mine(f) => out = Some(News::Peer(bytes)),
                    _ => {}
                }
            }
            if out.is_some() { return out }
        }
    }
    /// When something is due: here in real time, and for each laptop by its own clock.
    pub fn next(&self) -> (Option<Duration>, [Option<Duration>; 2]) {
        (self.wires.borrow().next(), [0, 1].map(|l| self.on[l].as_ref().and_then(|o| o.hub.next())))
    }
}
fn show(e: &In<End>) -> String { match e { In::Proved { dialled, .. } => format!("connected, dialled {dialled:?}"), In::Failed(at) => format!("{at} does not answer"), In::Heard(i) => format!("heard on {i}"), In::Message { conn, class, folder, bytes } => format!("{class:?} on {conn} for {folder}: {} bytes", bytes.len()), In::Closed(i) => format!("{i} closed"), In::Beacon { answer, .. } => format!("beacon, answer: {answer}"), _ => "?".into() } }

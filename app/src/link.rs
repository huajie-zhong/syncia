//! The connection to the other laptop: one encrypted TCP connection, found by a small broadcast or by its last address.
//!
//! Both laptops look for each other, because a firewall may let only one direction through. So there can be two
//! connections for a moment. The leader decides: it numbers the one that counts, and only then may anything be sent.
use crate::folder::Time;
use lz4_flex::block::{compress_into, decompress_into, get_maximum_output_size};
use snow::{Builder, HandshakeState, StatelessTransportState};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};
use syncia_core::Side;

pub const PORT: u16 = 47653;
/// Both laptops must speak the same version. Only these bytes and their place never change.
const MAGIC: [u8; 6] = *b"synci\x01";
const NOISE: &str = "Noise_NNpsk0_25519_AESGCM_BLAKE2b";
/// The largest message of Noise, and what fits in it.
const SEALED: usize = 65_535;
const FRAME: usize = SEALED - 16;
/// Before the bytes of a frame: class, flags, folder.
const HEAD: usize = 4;
const LAST: u8 = 1;
const PACKED: u8 = 2;
/// Strangers get this long, and at most so many at a time.
const PROOF: Duration = Duration::from_secs(10);
const STRANGERS: usize = 4;
const LONGEST: usize = 1 << 30;
/// Silence before a ping, while something is on its way and otherwise, and the time for its answer.
const SILENT_BUSY: Time = Duration::from_secs(2);
const SILENT: Time = Duration::from_secs(30);
const ANSWER: Time = Duration::from_secs(4);
/// When to look for the other laptop after something happened, in seconds. After that, once a minute.
const TRIES: [u64; 12] = [0, 1, 2, 5, 10, 15, 20, 30, 45, 60, 80, 100];

pub type Key = [u8; 32];

#[derive(Clone)]
pub struct Config {
    pub me: Side,
    pub key: Key,
    /// 0: any that is free.
    pub port: u16,
    /// Where the other laptop was last, or what a person typed.
    pub known: Vec<SocketAddr>,
    /// Look for it with broadcasts.
    pub beacons: bool,
}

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

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Messages that wait to be sent, cut into frames, the most urgent first.
#[derive(Default)]
struct Queue {
    waiting: Mutex<Waiting>,
    more: Condvar,
}
#[derive(Default)]
struct Waiting {
    messages: [VecDeque<(u16, Arc<[u8]>, usize)>; 3],
    closed: bool,
}
impl Queue {
    fn push(&self, class: Class, folder: u16, bytes: Vec<u8>) {
        lock(&self.waiting).messages[class as usize].push_back((folder, bytes.into(), 0));
        self.more.notify_one()
    }
    fn close(&self) {
        lock(&self.waiting).closed = true;
        self.more.notify_one()
    }
    fn empty(&self) -> bool {
        lock(&self.waiting).messages.iter().all(|m| m.is_empty())
    }
    /// The next frame, not compressed yet.
    fn next(&self) -> Option<Vec<u8>> {
        let mut waiting = lock(&self.waiting);
        loop {
            if waiting.closed {
                return None;
            }
            if let Some(class) = waiting.messages.iter().position(|m| !m.is_empty()) {
                let (folder, bytes, at) = waiting.messages[class].front_mut().unwrap();
                let end = bytes.len().min(*at + FRAME - HEAD);
                let last = end == bytes.len();
                let mut frame = Vec::with_capacity(HEAD + end - *at);
                frame.extend([class as u8, if last { LAST } else { 0 }]);
                frame.extend(folder.to_le_bytes());
                frame.extend(&bytes[*at..end]);
                *at = end;
                if last {
                    waiting.messages[class].pop_front();
                }
                return Some(frame);
            }
            waiting = self.more.wait(waiting).unwrap_or_else(|e| e.into_inner())
        }
    }
}

/// A connection on which both have proved that they know the key.
struct Conn {
    id: u64,
    stream: TcpStream,
    queue: Arc<Queue>,
    peer: SocketAddr,
    /// Time of the last byte that came.
    heard: Instant,
    ping: Option<Instant>,
}
impl Drop for Conn {
    fn drop(&mut self) {
        self.queue.close();
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

enum Inner {
    /// The address is the one that was dialled.
    Proved(Proved, Option<SocketAddr>),
    Failed(SocketAddr),
    /// Some bytes came on this connection.
    Heard(u64),
    Message { conn: u64, class: u8, folder: u16, bytes: Vec<u8> },
    Closed(u64),
    Beacon { from: IpAddr, port: u16, answer: bool, back: SocketAddr },
    /// Something happened that makes it likely that the other laptop can be reached now.
    Poke,
    Send { link: u32, class: Class, folder: u16, bytes: Vec<u8> },
    Busy(bool),
    Stop,
}

/// Handle for the program. The work is done by a thread.
#[derive(Clone)]
pub struct Link {
    to: Sender<Inner>,
    pub port: u16,
}
impl Link {
    pub fn start(config: Config, on: impl Fn(LinkEvent) + Send + 'static) -> io::Result<Link> {
        let any = |port| SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
        let listener = TcpListener::bind(any(config.port)).or_else(|_| TcpListener::bind(any(0)))?;
        let port = listener.local_addr()?.port();
        let (to, events) = mpsc::channel();
        let strangers = Arc::new(AtomicUsize::new(0));
        {
            let (to, config) = (to.clone(), config.clone());
            thread::Builder::new().name("accept".into()).spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else {
                        thread::sleep(Duration::from_millis(200));
                        continue;
                    };
                    if strangers.fetch_add(1, Ordering::SeqCst) >= STRANGERS {
                        strangers.fetch_sub(1, Ordering::SeqCst);
                        continue;
                    }
                    let (to, config, strangers) = (to.clone(), config.clone(), strangers.clone());
                    let _ = thread::Builder::new().name("proof".into()).spawn(move || {
                        let proved = prove(stream, &config, port, false);
                        strangers.fetch_sub(1, Ordering::SeqCst);
                        if let Ok(proved) = proved {
                            let _ = to.send(Inner::Proved(proved, None));
                        }
                    });
                }
            })?
        };
        let udp = if config.beacons { listen_beacons(&config, to.clone())? } else { None };
        let hub = Hub {
            seen: config.known.iter().map(|a| (*a, false)).collect(),
            config,
            port,
            to: to.clone(),
            on: Box::new(on),
            conns: BTreeMap::new(),
            next_id: 0,
            current: None,
            link: random_u32(),
            tries: Some((Instant::now(), 0)),
            busy: false,
            udp,
            answered: None,
        };
        thread::Builder::new().name("link".into()).spawn(move || hub.run(events))?;
        Ok(Link { to, port })
    }
    /// Is lost without a word if the connection `link` is not the current one any more.
    pub fn send(&self, link: u32, class: Class, folder: u16, bytes: Vec<u8>) {
        let _ = self.to.send(Inner::Send { link, class, folder, bytes });
    }
    pub fn poke(&self) {
        let _ = self.to.send(Inner::Poke);
    }
    /// Whether an answer of the other laptop is awaited: then a dead connection is noticed sooner.
    pub fn busy(&self, busy: bool) {
        let _ = self.to.send(Inner::Busy(busy));
    }
    pub fn stop(&self) {
        let _ = self.to.send(Inner::Stop);
    }
}

fn random_u32() -> u32 {
    let mut b = [0; 4];
    let _ = getrandom::fill(&mut b);
    u32::from_le_bytes(b) >> 1
}

// ---- Proof and encryption ----

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}
/// Both prove that they know the key, and agree on new keys for this connection alone.
///
/// Also returns the address on which the other laptop listens.
fn prove(mut stream: TcpStream, config: &Config, port: u16, dialled: bool) -> io::Result<Proved> {
    let start = Instant::now();
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(PROOF))?;
    let side = |me: Side| (me == Side::Leader) as u8;
    let mut hello = MAGIC.to_vec();
    hello.push(side(config.me));
    hello.extend(port.to_le_bytes());
    stream.write_all(&hello)?;
    let mut theirs = [0; 9];
    read_until(&mut stream, &mut theirs, start + PROOF)?;
    if theirs[..6] != MAGIC || theirs[6] == side(config.me) {
        return Err(bad("another version, or not the other laptop"));
    }
    // Who listens and who dials, and which laptop is which, belong to what is proved: nothing can be sent back.
    let sides = if dialled { [hello[6], theirs[6]] } else { [theirs[6], hello[6]] };
    let prologue = [&MAGIC[..], &sides[..]].concat();
    let noise = handshake(&mut stream, &prologue, &config.key, dialled, start + PROOF)?;
    let peer = SocketAddr::new(stream.peer_addr()?.ip(), u16::from_le_bytes([theirs[7], theirs[8]]));
    Ok(Proved { peer, stream, noise: Box::new(noise) })
}
struct Proved {
    stream: TcpStream,
    noise: Box<StatelessTransportState>,
    peer: SocketAddr,
}
pub(crate) fn handshake(stream: &mut TcpStream, prologue: &[u8], key: &Key, first: bool, end: Instant) -> io::Result<StatelessTransportState> {
    let noise = |e: snow::Error| bad(&e.to_string());
    let builder = Builder::new(NOISE.parse().map_err(noise)?).prologue(prologue).map_err(noise)?.psk(0, key).map_err(noise)?;
    let mut state: HandshakeState = if first { builder.build_initiator() } else { builder.build_responder() }.map_err(noise)?;
    let mut buffer = [0; 256];
    let mut turn = first;
    while !state.is_handshake_finished() {
        if turn {
            let n = state.write_message(&[], &mut buffer).map_err(noise)?;
            stream.write_all(&[n as u8])?;
            stream.write_all(&buffer[..n])?
        } else {
            let mut n = [0];
            read_until(stream, &mut n, end)?;
            let mut message = vec![0; n[0] as usize];
            read_until(stream, &mut message, end)?;
            state.read_message(&message, &mut buffer).map_err(noise)?;
        }
        turn = !turn
    }
    stream.set_read_timeout(None)?;
    state.into_stateless_transport_mode().map_err(noise)
}
pub(crate) fn read_until(stream: &mut TcpStream, mut bytes: &mut [u8], end: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(bytes)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => bytes = &mut bytes[n..],
        }
    }
    Ok(())
}

fn write_all(mut stream: TcpStream, noise: &StatelessTransportState, queue: &Queue) -> io::Result<()> {
    let mut sealed = vec![0; 2 + SEALED];
    let mut small = vec![0; get_maximum_output_size(FRAME)];
    let mut nonce = 0;
    while let Some(mut frame) = queue.next() {
        // Source code becomes less than half; what does not become smaller stays as it is.
        if let (true, Ok(n)) = (frame.len() > 200, compress_into(&frame[HEAD..], &mut small)) {
            if n < frame.len() / 10 * 9 {
                frame[1] |= PACKED;
                frame.truncate(HEAD);
                frame.extend(&small[..n])
            }
        }
        let n = noise.write_message(nonce, &frame, &mut sealed[2..]).map_err(|e| bad(&e.to_string()))?;
        nonce += 1;
        sealed[..2].copy_from_slice(&(n as u16).to_le_bytes());
        stream.write_all(&sealed[..2 + n])?
    }
    Ok(())
}
fn read_all(stream: TcpStream, noise: &StatelessTransportState, id: u64, to: &Sender<Inner>) -> io::Result<()> {
    let mut stream = io::BufReader::with_capacity(256 << 10, stream);
    let (mut sealed, mut frame, mut plain) = (vec![0; SEALED], vec![0; SEALED], vec![0; FRAME]);
    let mut parts: [Vec<u8>; 3] = Default::default();
    let mut nonce = 0;
    let mut told = Instant::now();
    loop {
        let mut n = [0; 2];
        stream.read_exact(&mut n)?;
        let n = u16::from_le_bytes(n) as usize;
        stream.read_exact(&mut sealed[..n])?;
        let n = noise.read_message(nonce, &sealed[..n], &mut frame).map_err(|e| bad(&e.to_string()))?;
        nonce += 1;
        let [class @ 0..=2, flags, a, b, ref bytes @ ..] = frame[..n] else { return Err(bad("frame")) };
        let bytes = if flags & PACKED != 0 {
            let n = decompress_into(bytes, &mut plain).map_err(|e| bad(&e.to_string()))?;
            &plain[..n]
        } else {
            bytes
        };
        let part = &mut parts[class as usize];
        if part.len() + bytes.len() > LONGEST {
            return Err(bad("message too long"));
        }
        part.extend(bytes);
        let event = if flags & LAST != 0 {
            Inner::Message { conn: id, class, folder: u16::from_le_bytes([a, b]), bytes: std::mem::take(part) }
        } else if told.elapsed() > Duration::from_millis(500) {
            Inner::Heard(id)
        } else {
            continue;
        };
        told = Instant::now();
        if to.send(event).is_err() {
            return Ok(());
        }
    }
}

// ---- Finding ----

const BEACON: usize = 40;
fn beacon(config: &Config, port: u16, answer: bool) -> [u8; BEACON] {
    let mut b = [0; BEACON];
    b[..4].copy_from_slice(b"SYN1");
    let _ = getrandom::fill(&mut b[4..20]);
    b[20..22].copy_from_slice(&port.to_le_bytes());
    b[22] = (config.me == Side::Leader) as u8;
    b[23] = answer as u8;
    let mac = beacon_mac(&config.key, &b[..24]);
    b[24..].copy_from_slice(&mac);
    b
}
fn beacon_mac(key: &Key, bytes: &[u8]) -> [u8; 16] {
    let key = blake3::derive_key("syncia 2026 beacon", key);
    blake3::keyed_hash(&key, bytes).as_bytes()[..16].try_into().unwrap()
}
/// `None` if the port is taken: then this laptop is found by dialling only.
fn listen_beacons(config: &Config, to: Sender<Inner>) -> io::Result<Option<UdpSocket>> {
    let Ok(udp) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)) else { return Ok(None) };
    udp.set_broadcast(true)?;
    let (listen, config) = (udp.try_clone()?, config.clone());
    thread::Builder::new().name("beacons".into()).spawn(move || loop {
        let mut b = [0; BEACON + 1];
        let Ok((n, back)) = listen.recv_from(&mut b) else {
            thread::sleep(Duration::from_millis(500)); // Windows says here that an earlier one did not arrive
            continue;
        };
        let good = n == BEACON && b[..4] == *b"SYN1" && blake3::Hash::from_slice(&[&b[24..40], &[0; 16]].concat()).unwrap() == blake3::Hash::from_slice(&[&beacon_mac(&config.key, &b[..24])[..], &[0; 16]].concat()).unwrap();
        if !good || b[22] == (config.me == Side::Leader) as u8 {
            continue;
        }
        let event = Inner::Beacon { from: back.ip(), port: u16::from_le_bytes([b[20], b[21]]), answer: b[23] == 1, back };
        if to.send(event).is_err() {
            return;
        }
    })?;
    Ok(Some(udp))
}

// ---- The thread that decides ----

struct Hub {
    config: Config,
    port: u16,
    to: Sender<Inner>,
    on: Box<dyn Fn(LinkEvent) + Send>,
    conns: BTreeMap<u64, Conn>,
    next_id: u64,
    /// The one that counts, and its number.
    current: Option<(u64, u32)>,
    link: u32,
    /// Addresses, and whether somebody dials there right now.
    seen: BTreeMap<SocketAddr, bool>,
    /// Since when, and the next entry of `TRIES`.
    tries: Option<(Instant, usize)>,
    busy: bool,
    udp: Option<UdpSocket>,
    /// The last beacon that was acted on.
    answered: Option<Instant>,
}

/// Control messages.
const PING: u8 = 0;
const PONG: u8 = 1;
const USE: u8 = 2;

impl Hub {
    fn run(mut self, events: Receiver<Inner>) {
        loop {
            let due = self.due();
            let wait = due.map_or(Duration::from_secs(3600), |d| d.saturating_duration_since(Instant::now()));
            let event = events.recv_timeout(wait);
            // This laptop slept if a timer is much too late.
            if due.is_some_and(|d| d.elapsed() > Duration::from_secs(5)) {
                self.look()
            }
            match event {
                Ok(Inner::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(event) => self.handle(event),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.tick()
        }
    }
    fn due(&self) -> Option<Instant> {
        let (current, tries) = (self.current.and_then(|c| self.conns.get(&c.0)), self.tries);
        let link = current.map(|c| match c.ping {
            Some(at) => at + ANSWER,
            None => c.heard + if self.busy { SILENT_BUSY } else { SILENT },
        });
        let look = tries.map(|(since, n)| since + Duration::from_secs(TRIES.get(n).copied().unwrap_or((n - TRIES.len() + 3) as u64 * 60)));
        [link, look].into_iter().flatten().min()
    }
    fn tick(&mut self) {
        let now = Instant::now();
        if let Some(conn) = self.current.and_then(|c| self.conns.get_mut(&c.0)) {
            let silent = if self.busy { SILENT_BUSY } else { SILENT };
            match conn.ping {
                Some(at) if at + ANSWER <= now => {
                    let id = conn.id;
                    self.closed(id)
                }
                None if conn.heard + silent <= now => {
                    conn.ping = Some(now);
                    conn.queue.push(Class::Control, 0, vec![PING])
                }
                _ => {}
            }
        }
        if let Some((since, n)) = self.tries {
            if self.current.is_some() {
                self.tries = None
            } else if self.due().is_some_and(|d| d <= now) {
                self.tries = Some((since, n + 1));
                self.send_beacons();
                for at in self.seen.keys().copied().collect::<Vec<_>>() {
                    self.dial(at)
                }
            }
        }
    }
    fn look(&mut self) {
        if self.current.is_none() {
            self.tries = Some((Instant::now(), 0))
        } else if let Some(conn) = self.current.and_then(|c| self.conns.get_mut(&c.0)).filter(|c| c.ping.is_none()) {
            conn.ping = Some(Instant::now());
            conn.queue.push(Class::Control, 0, vec![PING])
        }
    }
    fn send_beacons(&self) {
        let Some(udp) = &self.udp else { return };
        for at in if_addrs::get_if_addrs().unwrap_or_default() {
            if let (false, if_addrs::IfAddr::V4(v4)) = (at.is_loopback(), &at.addr) {
                if let Some(all) = v4.broadcast {
                    let _ = udp.send_to(&beacon(&self.config, self.port, false), (all, PORT));
                }
            }
        }
    }
    fn dial(&mut self, at: SocketAddr) {
        if std::mem::replace(self.seen.entry(at).or_default(), true) {
            return;
        }
        let (to, config, port) = (self.to.clone(), self.config.clone(), self.port);
        let dial = move || {
            let done = TcpStream::connect_timeout(&at, Duration::from_secs(4)).and_then(|stream| prove(stream, &config, port, true));
            let _ = to.send(match done {
                Ok(proved) => Inner::Proved(proved, Some(at)),
                Err(_) => Inner::Failed(at),
            });
        };
        if thread::Builder::new().name("dial".into()).spawn(dial).is_err() {
            self.seen.insert(at, false);
        }
    }

    fn handle(&mut self, event: Inner) {
        match event {
            Inner::Proved(proved, dialled) => {
                if let Some(at) = dialled {
                    self.seen.insert(at, false);
                }
                let _ = self.proved(proved);
            }
            Inner::Failed(at) => {
                self.seen.insert(at, false);
            }
            Inner::Heard(id) => self.heard(id),
            Inner::Message { conn, class, folder, bytes } => {
                self.heard(conn);
                if class == Class::Control as u8 {
                    self.control(conn, &bytes)
                } else if self.current.is_some_and(|c| c.0 == conn) {
                    (self.on)(LinkEvent::Message(folder, bytes))
                }
            }
            Inner::Closed(id) => self.closed(id),
            Inner::Beacon { from, port, answer, back } => {
                // Whoever sends beacons has no connection, so if there is one here, it is dead.
                if self.answered.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                    return;
                }
                self.answered = Some(Instant::now());
                if let (false, Some(udp)) = (answer, &self.udp) {
                    let _ = udp.send_to(&beacon(&self.config, self.port, true), back);
                }
                self.dial(SocketAddr::new(from, port))
            }
            Inner::Poke => self.look(),
            Inner::Send { link, class, folder, bytes } => {
                if let Some(conn) = self.current.filter(|c| c.1 == link).and_then(|c| self.conns.get(&c.0)) {
                    conn.queue.push(class, folder, bytes)
                }
            }
            Inner::Busy(busy) => self.busy = busy,
            Inner::Stop => {}
        }
    }
    fn heard(&mut self, id: u64) {
        if let Some(conn) = self.conns.get_mut(&id) {
            conn.heard = Instant::now();
            conn.ping = None
        }
    }
    fn proved(&mut self, Proved { stream, noise, peer }: Proved) -> io::Result<()> {
        let id = self.next_id;
        self.next_id += 1;
        let (noise, queue) = (Arc::new(noise), Arc::new(Queue::default()));
        {
            let (stream, noise, queue, to) = (stream.try_clone()?, noise.clone(), queue.clone(), self.to.clone());
            thread::Builder::new().name("send".into()).spawn(move || {
                let _ = write_all(stream, &noise, &queue);
                let _ = to.send(Inner::Closed(id));
            })?;
        }
        {
            let (stream, to) = (stream.try_clone()?, self.to.clone());
            thread::Builder::new().name("receive".into()).spawn(move || {
                let _ = read_all(stream, &noise, id, &to);
                let _ = to.send(Inner::Closed(id));
            })?;
        }
        let conn = Conn { id, stream, queue, peer, heard: Instant::now(), ping: None };
        if self.config.me == Side::Leader {
            // A newcomer wins only if the old connection has been silent, which a working one never is for long.
            if let Some(old) = self.current.and_then(|c| self.conns.get(&c.0)) {
                if old.heard.elapsed() < SILENT_BUSY || !old.queue.empty() && old.heard.elapsed() < ANSWER {
                    return Ok(()); // drops and closes it
                }
            }
            self.link += 1;
            conn.queue.push(Class::Control, 0, [&[USE][..], &self.link.to_le_bytes()].concat());
            self.conns.insert(id, conn);
            self.take(id, self.link)
        } else {
            self.conns.insert(id, conn);
        }
        Ok(())
    }
    fn control(&mut self, id: u64, bytes: &[u8]) {
        match *bytes {
            [PING] => {
                if let Some(conn) = self.conns.get(&id) {
                    conn.queue.push(Class::Control, 0, vec![PONG])
                }
            }
            [USE, a, b, c, d] if self.config.me == Side::Follower => self.take(id, u32::from_le_bytes([a, b, c, d])),
            _ => {}
        }
    }
    fn take(&mut self, id: u64, link: u32) {
        if self.current.is_some() {
            (self.on)(LinkEvent::Down)
        }
        self.conns.retain(|i, _| *i == id);
        self.current = Some((id, link));
        self.tries = None;
        if let Some(conn) = self.conns.get(&id) {
            (self.on)(LinkEvent::Address(conn.peer))
        }
        (self.on)(LinkEvent::Up(link))
    }
    fn closed(&mut self, id: u64) {
        self.conns.remove(&id);
        if self.current.is_some_and(|c| c.0 == id) {
            self.current = None;
            (self.on)(LinkEvent::Down);
            self.look()
        }
    }
}

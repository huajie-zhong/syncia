//! The connection to the other laptop: one encrypted TCP connection, found by a small broadcast or by its last address.
//! Threads and sockets; what to do is decided in `hub`.
use crate::hub::{self, Hub, In, Net};
pub use crate::hub::{Class, LinkEvent};
use lz4_flex::block::{compress_into, decompress_into, get_maximum_output_size};
use snow::{Builder, HandshakeState, StatelessTransportState};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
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

enum Inner {
    In(In<Conn>),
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
                            let _ = to.send(proved.event(&to, None));
                        }
                    });
                }
            })?
        };
        let udp = if config.beacons { listen_beacons(&config, to.clone())? } else { None };
        let real = Real { config: config.clone(), port, to: to.clone(), on: Box::new(on), udp };
        let start = Instant::now();
        let mut hub = Hub::new(real, config.me, &config.known, random_u32(), Duration::ZERO);
        let run = move || loop {
            let wait = hub.next().map_or(Duration::from_secs(3600), |t| t.saturating_sub(start.elapsed()));
            let event = match events.recv_timeout(wait) {
                Ok(Inner::In(event)) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Ok(Inner::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            };
            hub.step(start.elapsed(), event)
        };
        thread::Builder::new().name("link".into()).spawn(run)?;
        Ok(Link { to, port })
    }
    /// Is lost without a word if the connection `link` is not the current one any more.
    pub fn send(&self, link: u32, class: Class, folder: u16, bytes: Vec<u8>) {
        let _ = self.to.send(Inner::In(In::Send { link, class, folder, bytes }));
    }
    pub fn poke(&self) {
        let _ = self.to.send(Inner::In(In::Poke));
    }
    /// Whether an answer of the other laptop is awaited: then a dead connection is noticed sooner.
    pub fn busy(&self, busy: bool) {
        let _ = self.to.send(Inner::In(In::Busy(busy)));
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
impl Proved {
    fn event(self, to: &Sender<Inner>, dialled: Option<SocketAddr>) -> Inner {
        let conn = Conn { stream: self.stream, noise: self.noise.into(), queue: Arc::default(), to: to.clone() };
        Inner::In(In::Proved { conn, peer: self.peer, dialled })
    }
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
        let [class, flags, a, b, ref bytes @ ..] = frame[..n] else { return Err(bad("frame")) };
        let class = match class {
            0 => Class::Control,
            1 => Class::Ordered,
            2 => Class::Bulk,
            _ => return Err(bad("frame")),
        };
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
            In::Message { conn: id, class, folder: u16::from_le_bytes([a, b]), bytes: std::mem::take(part) }
        } else if told.elapsed() > Duration::from_millis(500) {
            In::Heard(id)
        } else {
            continue;
        };
        told = Instant::now();
        if to.send(Inner::In(event)).is_err() {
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
        let event = Inner::In(In::Beacon { at: SocketAddr::new(back.ip(), u16::from_le_bytes([b[20], b[21]])), answer: b[23] == 1, back });
        if to.send(event).is_err() {
            return;
        }
    })?;
    Ok(Some(udp))
}

// ---- For the hub ----

struct Conn {
    stream: TcpStream,
    noise: Arc<StatelessTransportState>,
    queue: Arc<Queue>,
    to: Sender<Inner>,
}
impl Conn {
    fn thread(&self, name: &str, id: u64, work: impl FnOnce(TcpStream, &Conn) + Send + 'static) -> io::Result<()> {
        let mine = Conn { stream: self.stream.try_clone()?, noise: self.noise.clone(), queue: self.queue.clone(), to: self.to.clone() };
        let work = move || {
            if let Ok(stream) = mine.stream.try_clone() {
                work(stream, &mine)
            }
            let _ = mine.to.send(Inner::In(In::Closed(id)));
        };
        thread::Builder::new().name(name.into()).spawn(work).map(drop)
    }
}
impl hub::Conn for Conn {
    fn start(&mut self, id: u64) -> bool {
        let send = self.thread("send", id, |stream, c| drop(write_all(stream, &c.noise, &c.queue)));
        let receive = self.thread("receive", id, move |stream, c| drop(read_all(stream, &c.noise, id, &c.to)));
        send.and(receive).is_ok()
    }
    fn push(&self, class: Class, folder: u16, bytes: Vec<u8>) {
        self.queue.push(class, folder, bytes)
    }
    fn empty(&self) -> bool {
        self.queue.empty()
    }
}
/// Also at the end of one of its threads: then the other one ends too.
impl Drop for Conn {
    fn drop(&mut self) {
        self.queue.close();
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

struct Real {
    config: Config,
    port: u16,
    to: Sender<Inner>,
    on: Box<dyn Fn(LinkEvent) + Send>,
    udp: Option<UdpSocket>,
}
impl Net for Real {
    type Conn = Conn;
    fn ask(&mut self) {
        let Some(udp) = &self.udp else { return };
        for at in if_addrs::get_if_addrs().unwrap_or_default() {
            if let (false, if_addrs::IfAddr::V4(v4)) = (at.is_loopback(), &at.addr) {
                if let Some(all) = v4.broadcast {
                    let _ = udp.send_to(&beacon(&self.config, self.port, false), (all, PORT));
                }
            }
        }
    }
    fn answer(&mut self, to: SocketAddr) {
        if let Some(udp) = &self.udp {
            let _ = udp.send_to(&beacon(&self.config, self.port, true), to);
        }
    }
    fn dial(&mut self, at: SocketAddr) -> bool {
        let (to, config, port) = (self.to.clone(), self.config.clone(), self.port);
        let dial = move || {
            let done = TcpStream::connect_timeout(&at, Duration::from_secs(4)).and_then(|stream| prove(stream, &config, port, true));
            let _ = to.send(match done {
                Ok(proved) => proved.event(&to, Some(at)),
                Err(_) => Inner::In(In::Failed(at)),
            });
        };
        thread::Builder::new().name("dial".into()).spawn(dial).is_ok()
    }
    fn tell(&mut self, event: LinkEvent) {
        (self.on)(event)
    }
}

//! Connecting two laptops for the first time. One shows a short code, a person types it on the other, and both then
//! have the same long key.
//!
//! The code is short, so nobody may be able to test codes without being seen. That is what SPAKE2 is for: from what is
//! sent, neither who listens in nor who pretends to be the other laptop learns more than whether one single code was
//! right. So a stranger has as many tries as `TRIES`, and no computer makes that more.
use crate::link::{handshake, read_until, Key, PORT};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::{
    io::{self, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    time::{Duration, Instant},
};

/// 32 characters, without those that look alike.
const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const VALID: Duration = Duration::from_secs(300);
const TRIES: u32 = 5;
/// The last byte is another one on Linux: Windows does not know which files may be executed, has no links, and takes `a`
/// and `A` for the same file. Syncia in Ubuntu is for the Syncia in the other laptop's Ubuntu.
const HELLO: &[u8; 5] = if cfg!(windows) { b"SYNQ\x01" } else { b"SYNQ\x02" };
/// The code without the code: 33 bytes that each sends.
const MASKED: usize = 33;
/// What each says about itself, after the code was right: the pair it belonged to, and whether it has folders.
#[derive(Clone, Copy, Default)]
pub struct Before {
    pub id: Option<[u8; 16]>,
    pub folders: bool,
}
const BEFORE: usize = 18;
impl Before {
    fn bytes(&self) -> [u8; BEFORE] {
        let mut b = [0; BEFORE];
        b[..16].copy_from_slice(&self.id.unwrap_or_default());
        (b[16], b[17]) = (self.id.is_some() as u8, self.folders as u8);
        b
    }
    /// `true`: these two were connected before. Both laptops find the same.
    fn met(&self, theirs: &[u8]) -> io::Result<bool> {
        let same = self.id.is_some() && self.bytes()[..17] == theirs[..17];
        if !same && (self.folders || theirs[17] != 0) {
            return Err(error("these two were not connected before, and one of them still has folders from another connection. First remove those there: `syncia remove`"));
        }
        Ok(same)
    }
}
pub struct Paired {
    pub key: Key,
    pub at: IpAddr,
    /// These two laptops were connected before.
    pub again: bool,
}

fn error(what: &str) -> io::Error {
    io::Error::other(what)
}
pub struct Shown {
    code: [u8; 8],
    listener: TcpListener,
    udp: UdpSocket,
}
/// The laptop that shows the code.
impl Shown {
    pub fn new(port: u16) -> io::Result<Self> {
        let mut code = [0; 8];
        getrandom::fill(&mut code).map_err(io::Error::other)?;
        code = code.map(|b| LETTERS[b as usize % 32]);
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?;
        listener.set_nonblocking(true)?;
        let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        udp.set_broadcast(true)?;
        Ok(Shown { code, listener, udp })
    }
    /// As a person reads it: `K7QF-2M9P`.
    pub fn code(&self) -> String {
        let text = String::from_utf8_lossy(&self.code);
        format!("{}-{}", &text[..4], &text[4..])
    }
    pub fn port(&self) -> io::Result<u16> {
        Ok(self.listener.local_addr()?.port())
    }
    /// Waits until the other laptop has the key too. Returns its address.
    pub fn wait(self, before: Before) -> io::Result<Paired> {
        let end = Instant::now() + VALID;
        let here = [&HELLO[..], &self.port()?.to_le_bytes()].concat();
        let mut told = None;
        let mut tries = 0;
        while Instant::now() < end && tries < TRIES {
            if told.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(1)) {
                told = Some(Instant::now());
                for at in if_addrs::get_if_addrs().unwrap_or_default() {
                    if let (false, if_addrs::IfAddr::V4(if_addrs::Ifv4Addr { broadcast: Some(all), .. })) = (at.is_loopback(), at.addr) {
                        let _ = self.udp.send_to(&here, (all, PORT));
                    }
                }
            }
            let (mut stream, from) = match self.listener.accept() {
                Ok(x) => x,
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
            };
            let mut give = || {
                stream.set_nonblocking(false)?;
                let (secret, masked) = mask(&self.code, true); // a new one each time
                stream.write_all(&[&HELLO[..], &masked].concat())?;
                let end = Instant::now() + Duration::from_secs(5);
                let (mut hello, mut theirs) = ([0; 5], [0; MASKED]);
                read_until(&mut stream, &mut hello, end)?;
                if hello != *HELLO {
                    return Err(error("not Syncia"));
                }
                read_until(&mut stream, &mut theirs, end)?;
                tries += 1; // from here on a code is tried
                let noise = handshake(&mut stream, HELLO, &unmask(secret, &theirs)?, false, end)?;
                let mut long = [0; 32];
                getrandom::fill(&mut long).map_err(io::Error::other)?;
                let mut sealed = [0; 100];
                let n = noise.write_message(0, &[&long[..], &before.bytes()].concat(), &mut sealed).map_err(io::Error::other)?;
                stream.write_all(&sealed[..n])?;
                let mut reply = [0; BEFORE + 16];
                read_until(&mut stream, &mut reply, end)?;
                noise.read_message(0, &reply, &mut sealed).map_err(io::Error::other)?;
                Ok((long, sealed))
            };
            if let Ok((key, theirs)) = give() {
                return Ok(Paired { key, at: from.ip(), again: before.met(&theirs[..BEFORE])? });
            }
        }
        Err(error(if tries >= TRIES { "the code was wrong too often" } else { "nobody typed the code within five minutes" }))
    }
}
fn mask(code: &[u8], shows: bool) -> (Spake2<Ed25519Group>, Vec<u8>) {
    let (shown, typed) = (Identity::new(b"syncia shows"), Identity::new(b"syncia types"));
    let start = if shows { Spake2::start_a } else { Spake2::start_b };
    start(&Password::new(code), &shown, &typed)
}
/// The same key on both, if both had the same code. Only the handshake that follows finds out.
fn unmask(secret: Spake2<Ed25519Group>, theirs: &[u8]) -> io::Result<Key> {
    let key = secret.finish(theirs).map_err(|e| error(&e.to_string()))?;
    Ok(blake3::derive_key("syncia 2027 pairing", &key))
}

/// The laptop on which the code is typed. `at`: if the other one cannot be found by itself.
pub fn join(code: &str, at: Option<SocketAddr>, before: Before) -> io::Result<Paired> {
    let code: Vec<u8> = code.bytes().filter(|b| b.is_ascii_alphanumeric()).map(|b| b.to_ascii_uppercase()).collect();
    if code.len() != 8 || code.iter().any(|b| !LETTERS.contains(b)) {
        return Err(error("that is not a code: it has 8 letters and digits, and no 0, 1, I or O"));
    }
    let at = match at {
        Some(at) => at,
        None => find()?,
    };
    let mut stream = TcpStream::connect_timeout(&at, Duration::from_secs(5))?;
    let end = Instant::now() + Duration::from_secs(10);
    let (secret, masked) = mask(&code, false);
    stream.write_all(&[&HELLO[..], &masked].concat())?;
    let (mut hello, mut theirs) = ([0; 5], [0; MASKED]);
    read_until(&mut stream, &mut hello, end)?;
    if hello[..5] != *HELLO {
        return Err(error(if hello[..4] == HELLO[..4] { "one is Windows and one is Linux: connect Windows with Windows, and Ubuntu with Ubuntu" } else { "the other laptop has another version of Syncia" }));
    }
    read_until(&mut stream, &mut theirs, end)?;
    let noise = handshake(&mut stream, HELLO, &unmask(secret, &theirs)?, true, end).map_err(|_| error("the code is wrong, or not valid any more"))?;
    let (mut sealed, mut long) = ([0; 32 + BEFORE + 16], [0; 32 + BEFORE + 16]);
    read_until(&mut stream, &mut sealed, end)?;
    noise.read_message(0, &sealed, &mut long).map_err(io::Error::other)?;
    let mut reply = [0; 100];
    let n = noise.write_message(0, &before.bytes(), &mut reply).map_err(io::Error::other)?;
    stream.write_all(&reply[..n])?;
    Ok(Paired { key: long[..32].try_into().unwrap(), at: at.ip(), again: before.met(&long[32..32 + BEFORE])? })
}
fn find() -> io::Result<SocketAddr> {
    let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT))?;
    let end = Instant::now() + Duration::from_secs(15);
    while let Some(left) = end.checked_duration_since(Instant::now()).filter(|l| !l.is_zero()) {
        udp.set_read_timeout(Some(left))?;
        let mut b = [0; 8];
        match udp.recv_from(&mut b) {
            Ok((7, from)) if b[..5] == *HELLO => return Ok(SocketAddr::new(from.ip(), u16::from_le_bytes([b[5], b[6]]))),
            _ => {}
        }
    }
    Err(error("the other laptop was not found. Is it in the same Wi-Fi, and does it show the code? If so, type its address too"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_code() {
        let shown = Shown::new(0).unwrap();
        let at = SocketAddr::from(([127, 0, 0, 1], shown.port().unwrap()));
        let code = shown.code();
        assert_eq!(code.len(), 9);
        let there = std::thread::spawn(move || shown.wait(Before::default()));
        let wrong = if code.starts_with('2') { "3" } else { "2" }.to_owned() + &code[1..];
        assert!(join(&wrong, Some(at), Before::default()).err().unwrap().to_string().contains("wrong"));
        assert!(join("K7QF", Some(at), Before::default()).is_err());
        let one = join(&code.to_lowercase().replace('-', " "), Some(at), Before::default()).unwrap();
        assert_eq!(there.join().unwrap().unwrap().key, one.key)
    }
    /// A stranger answers the laptop on which the code is typed, and then has all the time in the world. If it was the
    /// right code that it tried, it knows that; about every other code it must know nothing.
    #[test]
    fn a_stranger_has_one_try() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = listener.local_addr().unwrap();
        for tried in [&b"K7QF2M9P"[..], b"K7QF2M9Q"] {
            let there = std::thread::spawn(move || join("K7QF-2M9P", Some(at), Before::default()).is_err());
            let mut stream = listener.accept().unwrap().0;
            let (secret, masked) = mask(tried, true);
            stream.write_all(&[&HELLO[..], &masked].concat()).unwrap();
            let end = Instant::now() + Duration::from_secs(5);
            let mut all = [0; 5 + MASKED + 1];
            read_until(&mut stream, &mut all, end).unwrap();
            let mut message = vec![0; all[5 + MASKED] as usize];
            read_until(&mut stream, &mut message, end).unwrap();
            drop(stream);
            assert!(there.join().unwrap());
            let fits = |key: &Key| snow::Builder::new("Noise_NNpsk0_25519_AESGCM_BLAKE2b".parse().unwrap()).prologue(HELLO).unwrap().psk(0, key).unwrap().build_responder().unwrap().read_message(&message, &mut [0; 256]).is_ok();
            assert_eq!(fits(&unmask(secret, &all[5..5 + MASKED]).unwrap()), tried == b"K7QF2M9P");
            // What it sent belongs to the code that it tried. With another one the same bytes are worth nothing.
            let (other, _) = mask(b"K7QF2M9P", true);
            assert!(!fits(&unmask(other, &all[5..5 + MASKED]).unwrap()))
        }
    }
    /// Only two laptops that were connected before keep their folders.
    #[test]
    fn again() {
        let [none, one, two] = [None, Some([1; 16]), Some([2; 16])];
        for (a, b, fine) in [((one, true), (one, true), Some(true)), ((one, false), (one, true), Some(true)), ((none, false), (two, false), Some(false)), ((one, true), (two, false), None), ((none, false), (two, true), None)] {
            let [a, b] = [a, b].map(|(id, folders)| Before { id, folders });
            let shown = Shown::new(0).unwrap();
            let at = SocketAddr::from(([127, 0, 0, 1], shown.port().unwrap()));
            let code = shown.code();
            let there = std::thread::spawn(move || shown.wait(a));
            let here = join(&code, Some(at), b);
            assert_eq!([here.ok().map(|p| p.again), there.join().unwrap().ok().map(|p| p.again)], [fine; 2])
        }
    }
    #[test]
    fn not_too_often() {
        let shown = Shown::new(0).unwrap();
        let at = SocketAddr::from(([127, 0, 0, 1], shown.port().unwrap()));
        let there = std::thread::spawn(move || shown.wait(Before::default()));
        for _ in 0..TRIES {
            assert!(join("2222-2222", Some(at), Before::default()).is_err())
        }
        assert!(there.join().unwrap().is_err())
    }
}

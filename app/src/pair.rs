//! Connecting two laptops for the first time. One shows a short code, a person types it on the other, and both then
//! have the same long key. Whoever listens in would have to find the code within the few minutes it is valid.
use crate::link::{handshake, read_until, Key, PORT};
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
const HELLO: &[u8; 5] = if cfg!(windows) { b"SYNP\x01" } else { b"SYNP\x02" };
const DONE: &[u8] = b"paired";

fn error(what: &str) -> io::Error {
    io::Error::other(what)
}
pub struct Shown {
    code: [u8; 8],
    salt: [u8; 16],
    listener: TcpListener,
    udp: UdpSocket,
}
/// The laptop that shows the code.
impl Shown {
    pub fn new(port: u16) -> io::Result<Self> {
        let (mut code, mut salt) = ([0; 8], [0; 16]);
        getrandom::fill(&mut code).and_then(|_| getrandom::fill(&mut salt)).map_err(io::Error::other)?;
        code = code.map(|b| LETTERS[b as usize % 32]);
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?;
        listener.set_nonblocking(true)?;
        let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        udp.set_broadcast(true)?;
        Ok(Shown { code, salt, listener, udp })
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
    pub fn wait(self) -> io::Result<(Key, IpAddr)> {
        let end = Instant::now() + VALID;
        let key = stretch(&self.code, &self.salt)?;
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
                stream.write_all(&[&HELLO[..], &self.salt].concat())?;
                let end = Instant::now() + Duration::from_secs(5);
                let mut hello = [0; 5];
                read_until(&mut stream, &mut hello, end)?;
                if hello != *HELLO {
                    return Err(error("not Syncia"));
                }
                tries += 1; // from here on a code is tried
                let noise = handshake(&mut stream, HELLO, &key, false, end)?;
                let mut long = [0; 32];
                getrandom::fill(&mut long).map_err(io::Error::other)?;
                let mut sealed = [0; 100];
                let n = noise.write_message(0, &long, &mut sealed).map_err(io::Error::other)?;
                stream.write_all(&sealed[..n])?;
                let mut reply = vec![0; DONE.len() + 16];
                read_until(&mut stream, &mut reply, end)?;
                noise.read_message(0, &reply, &mut sealed).map_err(io::Error::other)?;
                Ok(long)
            };
            if let Ok(key) = give() {
                return Ok((key, from.ip()));
            }
        }
        Err(error(if tries >= TRIES { "the code was wrong too often" } else { "nobody typed the code within five minutes" }))
    }
}
fn stretch(code: &[u8], salt: &[u8]) -> io::Result<Key> {
    let params = argon2::Params::new(64 << 10, 3, 1, Some(32)).map_err(|e| error(&e.to_string()))?;
    let mut key = [0; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params).hash_password_into(code, salt, &mut key).map_err(|e| error(&e.to_string()))?;
    Ok(key)
}

/// The laptop on which the code is typed. `at`: if the other one cannot be found by itself.
pub fn join(code: &str, at: Option<SocketAddr>) -> io::Result<(Key, IpAddr)> {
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
    stream.write_all(HELLO)?;
    let mut hello = [0; 21];
    read_until(&mut stream, &mut hello, end)?;
    if hello[..5] != *HELLO {
        return Err(error(if hello[..4] == HELLO[..4] { "one is Windows and one is Linux: connect Windows with Windows, and Ubuntu with Ubuntu" } else { "the other laptop has another version of Syncia" }));
    }
    let key = stretch(&code, &hello[5..])?;
    let noise = handshake(&mut stream, HELLO, &key, true, end).map_err(|_| error("the code is wrong, or not valid any more"))?;
    let (mut sealed, mut long) = ([0; 48], [0; 48]);
    read_until(&mut stream, &mut sealed, end)?;
    noise.read_message(0, &sealed, &mut long).map_err(io::Error::other)?;
    let mut reply = [0; 100];
    let n = noise.write_message(0, DONE, &mut reply).map_err(io::Error::other)?;
    stream.write_all(&reply[..n])?;
    Ok((long[..32].try_into().unwrap(), at.ip()))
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
        let there = std::thread::spawn(move || shown.wait());
        let wrong = if code.starts_with('2') { "3" } else { "2" }.to_owned() + &code[1..];
        assert!(join(&wrong, Some(at)).unwrap_err().to_string().contains("wrong"));
        assert!(join("K7QF", Some(at)).is_err());
        let (key, _) = join(&code.to_lowercase().replace('-', " "), Some(at)).unwrap();
        assert_eq!(there.join().unwrap().unwrap().0, key)
    }
    #[test]
    fn not_too_often() {
        let shown = Shown::new(0).unwrap();
        let at = SocketAddr::from(([127, 0, 0, 1], shown.port().unwrap()));
        let there = std::thread::spawn(move || shown.wait());
        for _ in 0..TRIES {
            assert!(join("2222-2222", Some(at)).is_err())
        }
        assert!(there.join().unwrap().is_err())
    }
}

//! Files and folders by name, without ever following a link out of the synced folder. The same for each system.
use crate::Result;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{fmt, io, sync::Arc};
use syncia_core::{Hash, Sig};

#[cfg(unix)]
mod linux;
#[cfg(unix)]
pub use linux::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// How a rename ended. It never replaces a file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Renamed {
    /// The file right before and right after.
    Yes(Sig, Option<Sig>),
    /// The target exists, the source does not, or this system cannot have such a name.
    No,
    /// Another program does not let go of it. Never on Linux.
    #[cfg_attr(unix, allow(dead_code))]
    Busy,
}

/// Names come from the other laptop too. One that leads elsewhere, or that this system would take for something else,
/// counts as a name that no file has.
fn usable(path: &[u8]) -> bool {
    path.split(|&b| b == b'/').all(|name| !matches!(name, b"" | b"." | b"..") && !name.contains(&0) && possible(name))
}
fn split(path: &[u8]) -> (&[u8], &[u8]) {
    match path.iter().rposition(|&b| b == b'/') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => (&[], path),
    }
}

/// The content of a file: in memory, or for a large file only what it is. Then the content is on its way (`large.rs`).
#[derive(Clone, PartialEq, Eq)]
pub struct Body {
    hash: Hash,
    len: u64,
    bytes: Option<Arc<[u8]>>,
}
impl Body {
    pub fn new(bytes: Vec<u8>) -> Self {
        Body { hash: Hash(*blake3::hash(&bytes).as_bytes()), len: bytes.len() as u64, bytes: Some(bytes.into()) }
    }
    pub fn large(hash: Hash, len: u64) -> Self {
        Body { hash, len, bytes: None }
    }
    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// `None` for a large file.
    pub fn bytes(&self) -> Option<&[u8]> {
        self.bytes.as_deref()
    }
}
impl syncia_core::Body for Body {
    fn hash(&self) -> Hash {
        self.hash
    }
}
impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}, {} bytes", self.hash, self.len)
    }
}
#[derive(Serialize, Deserialize)]
enum Coded<T> {
    Small(T),
    Large(Hash, u64),
}
/// Written at once and not byte by byte.
struct Bytes<T>(T);
impl Serialize for Bytes<&[u8]> {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_bytes(self.0)
    }
}
impl<'de> Deserialize<'de> for Bytes<Vec<u8>> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Bytes<Vec<u8>>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("the bytes of a file")
            }
            fn visit_bytes<E>(self, bytes: &[u8]) -> std::result::Result<Self::Value, E> {
                Ok(Bytes(bytes.to_vec()))
            }
        }
        d.deserialize_bytes(Visitor)
    }
}
impl Serialize for Body {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self.bytes() {
            Some(bytes) => Coded::Small(Bytes(bytes)),
            None => Coded::Large(self.hash, self.len),
        }
        .serialize(s)
    }
}
impl<'de> Deserialize<'de> for Body {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(match Coded::<Bytes<Vec<u8>>>::deserialize(d)? {
            Coded::Small(bytes) => Body::new(bytes.0),
            Coded::Large(hash, len) => Body::large(hash, len),
        })
    }
}

impl Open {
    /// Up to `most` bytes, fewer only at the end of the file.
    pub fn part(&self, at: u64, most: usize) -> io::Result<Vec<u8>> {
        let mut bytes = vec![0; most];
        let mut done = 0;
        while done < most {
            match self.some(&mut bytes[done..], at + done as u64)? {
                0 => break,
                n => done += n,
            }
        }
        bytes.truncate(done);
        Ok(bytes)
    }
    pub fn read(&self) -> Result<Vec<u8>> {
        let mut bytes = self.part(0, self.sig()?.size as usize + 1)?;
        loop {
            match self.part(bytes.len() as u64, 1 << 16)? {
                more if more.is_empty() => return Ok(bytes),
                more => bytes.extend(more),
            }
        }
    }
    /// Files over `large` are not kept in memory. `None` as soon as `go_on` says no.
    pub fn body(&self, large: u64, go_on: impl Fn() -> bool) -> Result<Option<Body>> {
        if self.sig()?.size <= large {
            let body = Body::new(self.read()?);
            return Ok(go_on().then_some(body));
        }
        let (mut sum, mut len) = (blake3::Hasher::new(), 0);
        loop {
            let part = self.part(len, 1 << 20)?;
            if !go_on() {
                return Ok(None);
            }
            sum.update(&part);
            len += part.len() as u64;
            if part.len() < 1 << 20 {
                return Ok(Some(Body::large(Hash(*sum.finalize().as_bytes()), len)));
            }
        }
    }
}

//! Files and folders by name, without ever following a link out of the synced folder. The same for each system.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{fmt, sync::Arc};
use syncia_core::Hash;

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
    Yes,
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

/// A whole file in memory. Its hash is always computed here, never taken from outside.
#[derive(Clone)]
pub struct Body {
    bytes: Arc<[u8]>,
    hash: Hash,
}
impl Body {
    pub fn new(bytes: Vec<u8>) -> Self {
        let hash = Hash(*blake3::hash(&bytes).as_bytes());
        Body { bytes: bytes.into(), hash }
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
impl syncia_core::Body for Body {
    fn hash(&self) -> Hash {
        self.hash
    }
}
impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}, {} bytes", self.hash, self.bytes.len())
    }
}
impl Serialize for Body {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_bytes(&self.bytes)
    }
}
impl<'de> Deserialize<'de> for Body {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Bytes;
        impl serde::de::Visitor<'_> for Bytes {
            type Value = Body;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("the bytes of a file")
            }
            fn visit_bytes<E>(self, bytes: &[u8]) -> std::result::Result<Body, E> {
                Ok(Body::new(bytes.to_vec()))
            }
        }
        d.deserialize_bytes(Bytes)
    }
}

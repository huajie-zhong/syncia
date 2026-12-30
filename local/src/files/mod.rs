//! Files and folders by name, without ever following a link out of the synced folder. The same for each system.
use crate::Result;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{collections::BTreeSet, fmt, io, sync::Arc};
use syncia_core::{Hash, Sig};
#[cfg(verus_keep_ghost)]
use {paths::*, proof::*, vstd::prelude::*};

#[cfg(all(unix, not(feature = "ntfs")))]
mod linux;
#[cfg(all(unix, not(feature = "ntfs")))]
pub use linux::*;
#[cfg(any(windows, feature = "ntfs"))]
mod windows;
#[cfg(any(windows, feature = "ntfs"))]
pub use windows::*;

/// What the proofs say about names. Only there when they are checked: `verify/proof/verus.sh`.
#[cfg(verus_keep_ghost)]
#[path = "../../../verify/proof/paths.rs"]
mod paths;

/// How a rename ended. It never replaces a file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Renamed {
    /// The file right before and right after.
    Yes(Sig, Option<Sig>),
    /// The target exists, the source does not, or this system cannot have such a name.
    No,
    /// Another program does not let go of it. Never on Linux.
    #[cfg_attr(all(unix, not(feature = "ntfs")), allow(dead_code))]
    Busy,
}

/// Names come from the other laptop too. One that leads elsewhere, or that this system would take for something else,
/// counts as a name that no file has.
#[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures r == !refused(path@)))]
fn usable(path: &[u8]) -> bool {
    path.split(|&b| b == b'/').all(|name| !matches!(name, b"" | b"." | b"..") && !name.contains(&0) && possible(name))
}
/// The folder and the name in it.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures halves(path@, r.0@, r.1@)))]
fn split(path: &[u8]) -> (&[u8], &[u8]) {
    let mut i = path.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= path@.len(), forall|k: int| i <= k < path@.len() ==> path@[k] != 47, decreases i))]
    while i > 0 {
        i -= 1;
        if path[i] == b'/' {
            #[cfg(verus_keep_ghost)]
            proof! { halved(path@, i as int); }
            return (&path[..i], &path[i + 1..]);
        }
    }
    (&path[..0], path)
}

/// A set of names.
#[derive(Default)]
struct Names(BTreeSet<Vec<u8>>);
impl Names {
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(ensures names(*final(self)) == names(*old(self)).insert(name@)))]
    fn add(&mut self, name: &[u8]) {
        self.0.insert(name.to_vec());
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(ensures names(*final(self)) == names(*old(self)).remove(name@)))]
    fn drop(&mut self, name: &[u8]) {
        self.0.remove(name);
    }
    /// All of them. Then it is empty.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(all => ensures taken(*old(self), *final(self), all)))]
    fn take(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.0).into_iter().collect()
    }
}

/// Everything written, moved or removed in both folders since the last time, and what `also` named.
#[cfg_attr(verus_keep_ghost, verus_spec(r =>
    requires listed(old(root)), listed(old(side)),
    ensures r is Ok ==> listed(final(root)) && listed(final(side)) && flushed(old(root), final(root)) && flushed(old(side), final(side))))]
pub fn flush(root: &mut Tree, side: &mut Tree) -> Result<()> {
    root.flush()?;
    side.flush()?;
    side.flush_disk(root)
}
/// Only Syncia's own folder, and so that not even NTFS loses it.
#[cfg_attr(verus_keep_ghost, verus_spec(r =>
    requires listed(old(side)),
    ensures r is Ok ==> listed(final(side)) && flushed(old(side), final(side))))]
pub fn flush_hard(side: &mut Tree, pads: u32) -> Result<()> {
    side.flush()?;
    side.harden(pads)
}

/// What belongs to a file besides its bytes. Windows knows only the first.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Kind {
    File,
    /// May be executed.
    Program,
    /// The bytes are the path it leads to.
    Link,
}
impl Kind {
    /// The version of a file with this content.
    pub fn version(self, content: blake3::Hash) -> Hash {
        Hash(match self {
            Kind::File => *content.as_bytes(),
            kind => *blake3::hash(&[content.as_bytes(), &[kind as u8][..]].concat()).as_bytes(),
        })
    }
}

/// The content of a file: in memory, or for a large file only what it is. Then the content is on its way (`large.rs`).
#[derive(Clone, PartialEq, Eq)]
pub struct Body {
    kind: Kind,
    hash: Hash,
    len: u64,
    bytes: Option<Arc<[u8]>>,
}
impl Body {
    pub fn new(kind: Kind, bytes: Vec<u8>) -> Self {
        Body { kind, hash: kind.version(blake3::hash(&bytes)), len: bytes.len() as u64, bytes: Some(bytes.into()) }
    }
    pub fn large(kind: Kind, hash: Hash, len: u64) -> Self {
        Body { kind, hash, len, bytes: None }
    }
    pub fn kind(&self) -> Kind {
        self.kind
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
    Small(Kind, T),
    Large(Kind, Hash, u64),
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
            Some(bytes) => Coded::Small(self.kind, Bytes(bytes)),
            None => Coded::Large(self.kind, self.hash, self.len),
        }
        .serialize(s)
    }
}
impl<'de> Deserialize<'de> for Body {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(match Coded::<Bytes<Vec<u8>>>::deserialize(d)? {
            Coded::Small(kind, bytes) => Body::new(kind, bytes.0),
            Coded::Large(kind, hash, len) => Body::large(kind, hash, len),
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
        let kind = self.kind()?;
        if self.sig()?.size <= large || kind == Kind::Link {
            let body = Body::new(kind, self.read()?);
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
                return Ok(Some(Body::large(kind, kind.version(sum.finalize()), len)));
            }
        }
    }
}

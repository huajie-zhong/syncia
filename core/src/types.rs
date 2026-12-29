use std::{fmt, sync::Arc};

/// Below the synced folder, '/' between names. Raw bytes, because Linux allows any.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Path(Arc<[u8]>);
impl Path {
    pub fn new(bytes: &[u8]) -> Self {
        Path(bytes.into())
    }
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}
impl fmt::Debug for Path {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", String::from_utf8_lossy(&self.0))
    }
}

/// BLAKE3 of a content.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Hash(pub [u8; 32]);
impl fmt::Debug for Hash {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:02x}{:02x}", self.0[0], self.0[1])
    }
}

/// What a path holds. `None`: no file.
pub type Version = Option<Hash>;

/// Random, never used twice. Names a batch, and the checkpoint that both laptops have once it is done.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Id(pub u128);

/// What the file system says about a file without opening it. Any ordinary write changes it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Sig {
    pub size: u64,
    pub modified: i64,
    pub changed: i64,
    pub file: u64,
}

/// A file as it was last read. Without a signature it is read again the next time anybody looks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Seen {
    pub sig: Option<Sig>,
    pub hash: Hash,
}

/// The laptop that leads a round, and the other one. Fixed by the device numbers.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Side {
    Leader,
    Follower,
}
impl Side {
    pub fn other(self) -> Side {
        match self {
            Side::Leader => Side::Follower,
            Side::Follower => Side::Leader,
        }
    }
}

/// The step could not be done and the engine must not go on: the program is ending, or the disk failed. What is on
/// disk now is what `Engine::start` finds next time.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Stop;
pub type Res<T> = Result<T, Stop>;

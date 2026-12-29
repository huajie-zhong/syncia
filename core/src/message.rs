//! What the two laptops say to each other. A round:
//!
//! ```text
//! both      Hello               the last checkpoint, and the batch that was never answered
//! either    Answer              if the other laptop had done that batch, and only its answer was lost
//! follower  Status              what differs from the last agreement; every row if the checkpoints differ
//! leader    Offer -> Answer     notes: what is the same, what must be asked, what was decided
//! leader    Offer -> Answer     its own changes
//! leader    Turn
//! follower  Offer -> Answer     its own changes
//! follower  Done
//! ```
use crate::{record::*, types::*};

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Msg<B> {
    Hello(Hello),
    Status(Status),
    Offer(Batch<B>),
    Answer(Answer),
    Turn,
    Done,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Hello {
    pub point: Option<Id>,
    pub open: Option<Open>,
    /// Paths whose rows may not be the counterpart of the other laptop's: with a question or a doubt.
    pub odd: Vec<Path>,
}
/// A batch without an answer.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Open {
    pub id: Id,
    pub whole: bool,
    pub puts: Vec<(Path, Version)>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Status {
    /// Only open rows and those that the leader named if the records fit together, otherwise all.
    pub lines: Vec<(Path, Line)>,
    /// All past versions and checkpoints, only if the records do not fit together.
    pub memory: Option<Memory>,
    /// Something here needs a checkpoint, even if no file differs.
    pub news: bool,
}

/// What a laptop remembers of versions that are gone.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Memory {
    pub past: Vec<(Path, Hash)>,
    pub points: Points,
}
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Points {
    All(Vec<Id>),
    /// Nothing before this one is remembered any more.
    From(Option<Id>),
}

/// An offer with everything that is needed to carry it out.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Batch<B> {
    pub offer: Offer,
    pub items: Vec<Item<B>>,
    pub memory: Memory,
}
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Item<B> {
    pub path: Path,
    pub base: Version,
    pub new: Option<B>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Answer {
    pub id: Id,
    /// What is missing here was not received, and is offered again.
    pub got: Vec<(Path, Got)>,
    pub memory: Memory,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Got {
    /// In place now, and after any crash.
    Landed,
    /// The other laptop had changed the file itself. This is its version.
    Changed(Version),
    /// A program has the file open.
    Later,
}

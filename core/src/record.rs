//! What a laptop remembers, and how a batch changes it.
use crate::{env::Store, planted::planted, types::*};
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Row {
    /// The file as last read.
    pub seen: Option<Seen>,
    /// What both laptops last had in common. `None`: not known.
    pub agreed: Option<Version>,
    /// A question is open: this is the other laptop's version. Neither file moves until it is answered.
    pub card: Option<Version>,
    /// A power cut may have set this file back or damaged it, so it is not an edit.
    pub doubt: bool,
    /// Versions that a power cut may have taken from both laptops. A question names them.
    pub lost: Vec<Hash>,
    /// A person decided against the version that is still here.
    pub loses: bool,
    /// The answer to the question, not carried out yet. Goes when the question changes.
    pub choice: Option<Keep>,
}
/// A person's answer to a question.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Keep {
    Mine,
    Theirs,
}
impl Default for Row {
    fn default() -> Self {
        Row { seen: None, agreed: Some(None), card: None, doubt: false, lost: vec![], loses: false, choice: None }
    }
}
impl Row {
    pub fn here(&self) -> Version {
        self.seen.map(|s| s.hash)
    }
    pub fn changed(&self) -> bool {
        self.agreed != Some(self.here())
    }
    /// Something is left to do, or to ask.
    pub fn open(&self) -> bool {
        self.changed() || self.odd()
    }
    /// The other laptop may not know this row.
    pub fn odd(&self) -> bool {
        self.card.is_some() || self.doubt || !self.lost.is_empty()
    }
    pub fn lose(&mut self, hash: Hash) {
        if !self.lost.contains(&hash) {
            self.lost.push(hash)
        }
    }
    pub fn line(&self) -> Line {
        Line { here: self.here(), agreed: self.agreed, card: self.card, doubt: self.doubt, lost: self.lost.clone(), loses: self.loses, choice: self.choice }
    }
}
/// A row as the other laptop sees it.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Line {
    pub here: Version,
    pub agreed: Option<Version>,
    pub card: Option<Version>,
    pub doubt: bool,
    pub lost: Vec<Hash>,
    pub loses: bool,
    pub choice: Option<Keep>,
}
impl Line {
    pub fn changed(&self) -> bool {
        self.agreed != Some(self.here)
    }
}

/// A version that a path once had and lost. `told`: the batch that carried this to the other laptop; it only counts
/// if that batch became a checkpoint.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Past {
    pub path: Path,
    pub hash: Hash,
    pub told: Option<Id>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Head {
    /// The last checkpoint.
    pub point: Option<Id>,
    /// Sent, and no answer yet.
    pub offer: Option<Offer>,
    /// Batches up to this number are finished on disk.
    pub released: u64,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Offer {
    pub id: Id,
    /// The records did not fit together before it.
    pub whole: bool,
    pub notes: Vec<Note>,
    pub puts: Vec<Put>,
}
/// What both laptops write into their records.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Note {
    /// Both have this.
    Same { path: Path, version: Version },
    /// The versions differ, and a person must be asked.
    Ask { path: Path, leader: Version, follower: Version, lost: Vec<Hash>, forget: bool },
    /// A person was asked: the version of `keep` stays, and `against` is the other one.
    Decided { path: Path, keep: Side, against: Version },
}
impl Note {
    pub(crate) fn path(&self) -> &Path {
        let (Note::Same { path, .. } | Note::Ask { path, .. } | Note::Decided { path, .. }) = self;
        path
    }
}
/// A change made on one laptop only.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Put {
    pub path: Path,
    pub base: Version,
    pub new: Version,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum LogOp {
    Had(Past),
    /// Everything that the other laptop may not know is told in this batch; with `true` all there is.
    Tell(Id, bool),
    Pass(Id),
    /// Only the checkpoints that both have passed.
    KeepPoints(Vec<Id>),
    /// Forget what was before this checkpoint, if it is known here. `None`: all.
    From(Option<Id>),
    /// Every past version and every checkpoint in the list.
    Forget,
}

/// One commit.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Change {
    pub rows: BTreeMap<Path, Row>,
    pub log: Vec<LogOp>,
    pub head: Head,
}

/// A commit in the making.
pub(crate) struct Draft {
    pub change: Change,
    empty: bool,
}
impl Draft {
    pub fn new(store: &impl Store) -> Self {
        Draft { change: Change { head: store.head(), ..Change::default() }, empty: true }
    }
    pub fn is_empty(&self) -> bool {
        self.empty
    }
    pub fn head(&mut self) -> &mut Head {
        self.empty = false;
        &mut self.change.head
    }
    pub fn row(&self, store: &impl Store, path: &Path) -> Row {
        self.change.rows.get(path).cloned().unwrap_or_else(|| store.row(path))
    }
    pub fn put(&mut self, path: &Path, row: Row) {
        self.empty = false;
        self.change.rows.insert(path.clone(), row);
    }
    pub fn log(&mut self, op: LogOp) {
        self.empty = false;
        self.change.log.push(op)
    }
    pub fn had(&self, store: &impl Store, path: &Path, hash: &Hash) -> bool {
        store.had(path, hash) || self.change.log.iter().any(|op| matches!(op, LogOp::Had(p) if p.path == *path && p.hash == *hash))
    }
    pub fn lost_version(&mut self, store: &impl Store, path: &Path, hash: Hash, told: Option<Id>) {
        if !self.had(store, path, &hash) {
            self.log(LogOp::Had(Past { path: path.clone(), hash, told }))
        }
    }

    /// The file is now like this.
    pub fn saw(&mut self, store: &impl Store, path: &Path, now: Option<Seen>) {
        let mut row = self.row(store, path);
        if row.seen == now {
            return;
        }
        // A file that was never sent leaves a trace when it goes, or a restored disk would bring it back.
        if let (Some(was), None) = (row.seen, now) {
            if row.agreed != Some(Some(was.hash)) && !planted("local") {
                self.lost_version(store, path, was.hash, None)
            }
        }
        if row.seen.map(|s| s.hash) != now.map(|s| s.hash) && !planted("outdated") {
            row.choice = None // the answer was about the version before
        }
        row.seen = now;
        self.put(path, row);
    }

    fn agree(&mut self, store: &impl Store, path: &Path, version: Option<Version>, told: Option<Id>) -> Row {
        let mut row = self.row(store, path);
        if let Some(Some(old)) = row.agreed {
            if version != Some(Some(old)) {
                self.lost_version(store, path, old, told.filter(|_| row.card.is_none()))
            }
        }
        row.agreed = version;
        row.loses = false;
        row.choice = None;
        row.lost.retain(|&h| Some(Some(h)) != version);
        row
    }

    /// Both laptops call this with the same batch, each for its own side.
    pub fn record(&mut self, store: &impl Store, me: Side, offer: &Offer, results: &[(Path, Version, Got)]) {
        // Only if the records fitted together did both replace the same version, and not if there was a question: a power
        // cut may have taken the record of one of them.
        let told = (!offer.whole).then_some(offer.id);
        for note in &offer.notes {
            match note {
                Note::Same { path, version } => {
                    let mut row = self.agree(store, path, Some(*version), told);
                    row.card = None;
                    row.doubt = false;
                    self.put(path, row)
                }
                Note::Ask { path, leader, follower, lost, forget } => {
                    let mut row = if *forget { self.agree(store, path, None, told) } else { self.row(store, path) };
                    row.card = Some(if me == Side::Leader { *follower } else { *leader });
                    row.doubt = false;
                    row.choice = None;
                    for &hash in lost {
                        row.lose(hash)
                    }
                    self.put(path, row)
                }
                Note::Decided { path, keep, against } => {
                    let mut row = self.agree(store, path, Some(*against), told);
                    row.loses = *keep != me && !planted("decided");
                    row.card = None;
                    row.doubt = false;
                    row.lost.clear();
                    self.put(path, row)
                }
            }
        }
        for (path, new, got) in results {
            match got {
                Got::Landed => {
                    let row = self.agree(store, path, Some(*new), told);
                    self.put(path, row)
                }
                Got::Changed(theirs) => {
                    let mut row = self.row(store, path);
                    if row.card != Some(*theirs) {
                        row.choice = None
                    }
                    row.card = Some(*theirs);
                    self.put(path, row)
                }
                Got::Later => {}
            }
        }
        self.log(LogOp::Pass(offer.id));
        self.head().point = Some(offer.id);
        self.head().offer = None;
    }
}

use crate::message::Got;

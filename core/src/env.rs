//! Everything the core needs from outside.
use crate::{record::*, types::*, message::Memory};

/// The content of a file. The core moves it and compares its hash, and never looks inside.
pub trait Body: Clone {
    fn hash(&self) -> Hash;
}

/// A place on this laptop's disk. All on one volume, so that every move is a rename.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum At {
    /// The person's file.
    Live(Path),
    /// A new file of batch `.0`, item `.1`, prepared beside the synced folder.
    New(u64, u32),
    /// The old file that this item replaced.
    Old(u64, u32),
    /// Exists once all new files of the batch are prepared: from then on files may have moved. Holds the paths.
    Ready(u64),
    /// History.
    Kept(u64),
}

/// One batch as it arrived, on disk as a whole or not at all.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Pack<B> {
    /// Counts up on this laptop.
    pub no: u64,
    pub id: Id,
    /// This laptop's last checkpoint before the batch.
    pub after: Option<Id>,
    pub items: Vec<PackItem<B>>,
    /// What the other laptop remembers. Whoever records the batch has learned it, also after a power cut.
    pub memory: Memory,
}
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PackItem<B> {
    pub path: Path,
    pub base: Version,
    /// `None`: delete.
    pub new: Option<B>,
    /// This laptop had changed the file itself, so it is not touched.
    pub refused: bool,
}
impl<B: Body> PackItem<B> {
    pub fn version(&self) -> Version {
        self.new.as_ref().map(|b| b.hash())
    }
}

/// How a rename ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Moved {
    /// The signature the file had *while* it was moved. `None` if a write may have come in between.
    Done(Option<Sig>),
    /// The target exists, or the source does not.
    No,
    /// Another program has the file open.
    Busy,
}

pub enum Changes {
    /// Every file there is: after a start, and whenever events may have been lost.
    All(Vec<Path>),
    /// The paths that events named since the last call. A path may have changed more than once, or back.
    Some(Vec<Path>),
}

/// The file system. A file of the person that cannot be read now looks as it did when the core last saw it, never as if
/// it were deleted. Nothing is durable before `flush`, and on NTFS not even then: see `harden`.
pub trait Disk {
    type Body: Body;
    /// First waits until every change made before this call has been reported.
    fn changes(&mut self) -> Res<Changes>;
    fn stat(&mut self, at: &At) -> Res<Option<Sig>>;
    /// Signature and hash of one state of the file that really existed.
    fn look(&mut self, at: &At) -> Res<Option<Seen>>;
    fn read(&mut self, at: &At) -> Res<Option<Self::Body>>;
    fn write(&mut self, at: &At, body: &Self::Body) -> Res<()>;
    /// Makes `At::Ready(no)`. The paths are beside the old files, so that these can be told apart even without records.
    fn ready(&mut self, no: u64, paths: &[&Path]) -> Res<()>;
    /// Empty if there is no such file, or if a power cut damaged it.
    fn ready_paths(&mut self, no: u64) -> Res<Vec<Path>>;
    /// Never replaces a file.
    fn rename(&mut self, from: &At, to: &At) -> Res<Moved>;
    fn remove(&mut self, at: &At) -> Res<()>;
    /// Moves a file to a free place in history.
    fn keep(&mut self, from: &At, path: Option<&Path>) -> Res<Option<At>>;
    /// A program has it open for writing, or mapped.
    fn in_use(&mut self, at: &At) -> Res<bool>;
    /// The file is what a power cut left of `body`: parts of it, and nothing else.
    fn damaged(&mut self, at: &At, body: &Self::Body) -> Res<bool>;
    /// `New`, `Old` and `Ready` of all batches.
    fn leftovers(&mut self) -> Res<Vec<At>>;
    /// Everything written, moved or removed so far, except records and packs. Also what an earlier run did for a batch that
    /// is not finished.
    fn flush(&mut self) -> Res<()>;
    /// NTFS can lose what was flushed only once. After this, files and records flushed before it are safe from that.
    fn harden(&mut self) -> Res<()>;

    /// How many of these go into one batch.
    fn room(&self, puts: &[Put]) -> usize {
        puts.len()
    }

    /// The numbers of the batches that are still on disk as a whole.
    fn packs(&mut self) -> Vec<u64>;
    fn pack(&mut self, no: u64) -> Option<Pack<Self::Body>>;
    fn add_pack(&mut self, pack: Pack<Self::Body>) -> Res<()>;
    fn flush_packs(&mut self) -> Res<()>;
    /// The space of batches up to `no` may be used again.
    fn drop_packs(&mut self, no: u64) -> Res<()>;
}

/// The database. A commit is seen as a whole or not at all, also after a power cut, and never before an earlier one.
pub trait Store {
    fn head(&self) -> Head;
    /// The default row for a path that is not there.
    fn row(&self, path: &Path) -> Row;
    fn rows(&self) -> Vec<(Path, Row)>;
    /// The rows with something to do: `Row::open`.
    fn open_rows(&self) -> Vec<(Path, Row)>;
    /// This path once had this content, here or on the other laptop.
    fn had(&self, path: &Path, hash: &Hash) -> bool;
    fn past(&self) -> Vec<Past>;
    /// What the other laptop may not know yet, and what it was told in batch `again`.
    fn untold(&self, again: Option<Id>) -> Vec<Past>;
    /// The checkpoints passed, oldest first.
    fn points(&self) -> Vec<Id>;
    fn first_point(&self) -> Option<Id> {
        self.points().first().copied()
    }
    fn commit(&mut self, change: Change) -> Res<()>;
    fn flush_records(&mut self) -> Res<()>;
}

/// For the log, and for the judge in the simulator.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event<'a> {
    /// The file that arrived was already here.
    Same(&'a Path),
}

pub trait Env: Disk + Store {
    fn random(&mut self) -> Id;
    /// The system went down without a clean stop since the last run. `false` if only this program ended.
    fn crashed(&self) -> bool;
    /// So many files gone at once, if they are half of all, need a person's word before the other laptop deletes them.
    fn many(&self) -> usize {
        100
    }
    /// The same if nothing at all is left. One project of several is deleted every day, but hardly ever everything.
    fn few(&self) -> usize {
        10
    }
    fn event(&mut self, _: Event) {}
}

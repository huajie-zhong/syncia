//! The core of Syncia: what to send, what to accept, how to put it on disk, how to recover.
//!
//! It has no threads, no clock and no direct access to files or network. Everything outside comes through [`Env`]
//! and [`Msg`], and every call to [`Env`] is one step at which the simulator in `verify/` can cut the power, break the
//! link or let another program save. The app and the simulator run this same code.
//!
//! The rules are those of `design/spec/consistency.md`. The four that explain most of the code:
//! 1. A version lands only on the version it was made from. Otherwise nothing moves and a person is asked.
//! 2. Both laptops store the same random number (a *checkpoint*) with everything they agree on. If the last numbers
//!    differ, the records do not fit together, and files are compared instead of changes sent.
//! 3. A batch is on disk as a whole before the first file moves, and there is at most one unfinished batch.
//! 4. After a power cut only what is certain is finished; everything else is doubted, never sent as an edit.

mod decide;
mod engine;
mod env;
mod land;
mod memdb;
mod message;
#[cfg(feature = "planted")]
pub mod names;
mod planted;
mod recover;
mod record;
mod types;

pub use engine::Engine;
pub use env::{At, Body, Changes, Disk, Env, Event, Moved, Pack, PackItem, Store};
pub use memdb::MemDb;
pub use message::{Answer, Batch, Got, Hello, Item, Memory, Msg, Open, Points, Status};
pub use planted::set as plant;
pub use record::{Change, Head, Keep, Line, LogOp, Note, Offer, Past, Put, Row};
pub use types::{Hash, Id, Path, Res, Seen, Side, Sig, Stop, Version};

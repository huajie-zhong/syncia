//! What the core needs from this laptop: files, batches and records. The simulator in `verify/` says what each of
//! these must promise; here they are made of real files.
//!
//! ```text
//! <root>/...                      the synced folder
//! <side>/work/<no>/<i>.new        a new file, prepared
//! <side>/work/<no>/<i>.old        the file that it replaced
//! <side>/work/<no>/ready          the paths of the batch; exists once all new files do
//! <side>/large/<path>.part       a large file, on its way
//! <side>/large/<path>-<content>  the same, complete
//! <side>/history/<date>/...       older versions
//! <side>/packs                    batches as they arrived
//! <side>/records.db               the database
//! <side>/records.broken           an earlier one that turned out to be broken
//! ```
//! `<side>` must be on the same file system as `<root>`, because every move is a rename.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod files;
#[allow(dead_code)]
mod git;
mod history;
mod ignore;
mod large;
mod look;
#[cfg(not(feature = "sim"))]
mod os;
#[cfg(not(feature = "sim"))]
mod fits;
mod packs;
mod place;
mod records;
mod trial;
mod watch;

pub use files::{Body, Kind};
pub use git::{fetch::ObjectFiles, held::Held};
pub use history::Old;
#[cfg(not(feature = "sim"))]
pub use fits::fits;
pub use large::{Sum, Want, BLOCK};
pub use look::{Recent, Saved, TEXT};
pub use place::{absent, Options, Place};
pub use records::Records;
pub use trial::Report;
#[doc(hidden)] // for `verify/same`
pub use watch::Watch;

use std::fmt;
#[cfg(feature = "sim")]
use sim_os as os;

/// Windows, or a simulated one.
const WINDOWS: bool = cfg!(any(windows, feature = "ntfs"));

/// What went wrong with the disk or the database. The core only learns that it must stop.
#[derive(Debug)]
#[cfg_attr(verus_keep_ghost, vstd::prelude::verus_verify)]
pub struct Error {
    what: String,
    /// Only this file cannot be used now, because it is locked or belongs to somebody else. Not a reason to stop.
    one_file: bool,
    /// Its name now leads somewhere else: a link, another disk, a file that OneDrive keeps elsewhere. That is not gone.
    elsewhere: bool,
}
impl Error {
    fn new(what: impl fmt::Display) -> Self {
        Error { what: what.to_string(), one_file: false, elsewhere: false }
    }
    fn elsewhere() -> Self {
        Error { one_file: true, elsewhere: true, ..Error::new("this name leads somewhere else") }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.what)
    }
}
impl std::error::Error for Error {}
/// What a person is told if a power cut damaged NTFS itself. Until then this folder is not touched.
pub const REPAIR: &str = "Windows has to repair this disk first, with `chkdsk /f`";
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        // ERROR_FILE_CORRUPT and ERROR_DISK_CORRUPT.
        if WINDOWS && matches!(e.raw_os_error(), Some(1392 | 1393)) {
            return Error::new(format!("{e}. {REPAIR}"));
        }
        Error { one_file: files::only_this(&e), ..Error::new(e) }
    }
}
#[cfg(unix)]
impl From<rustix::io::Errno> for Error {
    fn from(e: rustix::io::Errno) -> Self {
        std::io::Error::from(e).into()
    }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::new(format!("database: {e}"))
    }
}
impl From<postcard::Error> for Error {
    fn from(e: postcard::Error) -> Self {
        Error::new(format!("encoding: {e}"))
    }
}
type Result<T> = std::result::Result<T, Error>;

/// After many files, memory that is free again goes back to the system. Only the usual Linux library keeps it otherwise.
pub fn return_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: may be called at any time.
    unsafe {
        libc::malloc_trim(0);
    }
}

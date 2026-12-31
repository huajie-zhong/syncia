//! Two simulated computers for the real code of `local/`: the parts of `std`, `rustix`, `windows-sys` and SQLite's own
//! file access that it uses, on files that exist only in memory. One thread, no real clock, and a hook before every
//! call, where anything may happen.
pub mod kernel;
mod posix;
mod sqlite;
mod standard;
mod win;
use std::sync::LazyLock;

/// What to print. Looked up once: that took a sixth of the time.
pub static CALLS: LazyLock<bool> = LazyLock::new(|| std::env::var("CALLS").is_ok());
pub static TALK: LazyLock<bool> = LazyLock::new(|| std::env::var("TALK").is_ok());
pub static SYNCS: LazyLock<bool> = LazyLock::new(|| std::env::var("SYNCS").is_ok());

pub use sqlite::database;
pub use standard::{fs, thread, time};

/// The calls of Linux.
pub mod rustix {
    pub mod io { pub use rustix::io::{Errno, Result}; pub fn write(_: &crate::standard::OwnedFd, _: &[u8]) -> Result<usize> { crate::kernel::wake(crate::kernel::me()); Ok(8) } }
    pub mod fd { pub use crate::standard::{AsFd, AsRawFd, OwnedFd}; }
    pub mod event { pub use crate::posix::{eventfd, poll, PollFd}; pub use rustix::event::{EventfdFlags, PollFlags}; }
    pub mod fs { pub use crate::posix::*; pub use rustix::fs::{AtFlags, FileType, Mode, OFlags, RenameFlags, StatxFlags, Timespec, Timestamps, UTIME_NOW}; }
}
pub use posix::set_lease;

/// The calls of Windows.
#[allow(non_snake_case)]
pub mod windows_sys {
    pub mod Wdk { pub mod Storage { pub mod FileSystem { pub use crate::win::NtFlushBuffersFileEx; } } }
    pub mod Win32 {
        pub use windows_sys::Win32::Foundation;
        pub mod Storage { pub mod FileSystem { pub use crate::win::{GetFileInformationByHandleEx, GetFinalPathNameByHandleW, MoveFileExW, ReadDirectoryChangesW}; pub use windows_sys::Win32::Storage::FileSystem::*; } }
        pub mod System {
            pub mod Threading { pub use crate::win::{CreateEventW, ResetEvent, SetEvent, WaitForSingleObject}; pub use windows_sys::Win32::System::Threading::INFINITE; }
            pub mod IO { pub use crate::win::{CancelIoEx, GetOverlappedResult}; pub use windows_sys::Win32::System::IO::{IO_STATUS_BLOCK, OVERLAPPED}; }
        }
    }
}
/// What only `std` on that system has.
pub mod system { pub use crate::{posix::FileExt, win::{AsRawHandle, FromRawHandle, OpenOptionsExt, OsStrExt, OsStringExt, OwnedHandle, WindowsFileExt}}; }

/// The number of this start of the system.
pub fn boot() -> std::io::Result<Vec<u8>> { kernel::call("boot", |c, _| Ok(c.boots.to_le_bytes().to_vec())) }
pub fn random(bytes: &mut [u8]) -> std::io::Result<()> { for b in bytes { *b = kernel::random() as u8 } Ok(()) }
/// The other thread of the program: `turn` after every `wait`, until it says no.
pub fn background(_wait: impl FnMut() + 'static, turn: impl FnMut() -> bool + 'static) -> std::io::Result<()> { kernel::background(turn); Ok(()) }
/// The commands of git that run now.
pub fn git_commands(_: &std::path::Path) -> Vec<u32> { kernel::call("git_commands", |c, _| Ok(c.commands.clone())).unwrap_or_default() }

//! Everything that `local/` asks of the system. The simulator in `verify/os` has the same names, so that all other code
//! here runs on it as it is.
pub use std::{fs, thread, time};

#[cfg(unix)]
pub use rustix;
#[cfg(windows)]
pub use windows_sys;
/// What only this system's `std` has.
pub mod system {
    #[cfg(unix)]
    pub use std::os::unix::fs::FileExt;
    #[cfg(windows)]
    pub use std::os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{FileExt as WindowsFileExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    };
}

/// Another number after every start of the system.
#[cfg(unix)]
pub fn boot() -> std::io::Result<Vec<u8>> {
    fs::read("/proc/sys/kernel/random/boot_id")
}
/// Another number after every start of the system: the counter that Windows shows to every program (KUSER_SHARED_DATA).
#[cfg(windows)]
pub fn boot() -> std::io::Result<Vec<u8>> {
    // SAFETY: this page is mapped at the same address in every process, readable, and the field is there since Windows 10.
    let boot = unsafe { std::ptr::read_volatile(0x7FFE_02C4 as *const u32) };
    Ok(boot.to_le_bytes().to_vec())
}
/// F_SETLEASE and F_GETLEASE.
#[cfg(unix)]
pub fn set_lease(file: i32, what: i32, lease: i32) -> i32 {
    // SAFETY: only changes or tells the lease of a file that is open.
    unsafe { libc::fcntl(file, what, lease) }
}
/// The commands of git that run in this folder now.
#[cfg(target_os = "linux")]
pub fn git_commands(dir: &std::path::Path) -> Vec<u32> {
    let of = |entry: std::io::Result<fs::DirEntry>| {
        let entry = entry.ok()?;
        let id = entry.file_name().to_str()?.parse().ok()?;
        let git = fs::read(entry.path().join("comm")).ok()?.starts_with(b"git");
        (git && fs::read_link(entry.path().join("cwd")).is_ok_and(|at| at.starts_with(dir))).then_some(id)
    };
    fs::read_dir("/proc").into_iter().flatten().filter_map(of).collect()
}
#[cfg(all(unix, not(target_os = "linux")))]
pub fn git_commands(_: &std::path::Path) -> Vec<u32> {
    vec![]
}
/// The commands of git that run now. Windows does not tell in which folder.
#[cfg(windows)]
pub fn git_commands(_: &std::path::Path) -> Vec<u32> {
    use windows_sys::Win32::{Foundation::{CloseHandle, INVALID_HANDLE_VALUE}, System::Diagnostics::ToolHelp::*};
    let mut out = vec![];
    // SAFETY: the list is only read, into a structure that says how large it is.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut one: PROCESSENTRY32W = std::mem::zeroed();
        one.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(all, &mut one);
        while more != 0 {
            if one.szExeFile.starts_with(&"git.exe\0".encode_utf16().collect::<Vec<_>>()) {
                out.push(one.th32ProcessID)
            }
            more = Process32NextW(all, &mut one)
        }
        CloseHandle(all);
    }
    out
}
pub fn random(bytes: &mut [u8]) -> Result<(), getrandom::Error> {
    getrandom::fill(bytes)
}
pub fn database(at: &std::path::Path) -> rusqlite::Result<rusqlite::Connection> {
    rusqlite::Connection::open(at)
}
/// A thread that calls `turn` after every `wait`, until it says no.
pub fn background(wait: impl Fn() + Send + 'static, mut turn: impl FnMut() -> bool + Send + 'static) -> std::io::Result<()> {
    let go_on = move || {
        wait();
        turn()
    };
    let mut go_on = go_on;
    thread::Builder::new().name("watch".into()).spawn(move || while go_on() {})?;
    Ok(())
}

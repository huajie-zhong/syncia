//! The few system calls the benchmark needs, on Linux and Windows.
use std::{fs::File, io, path::Path, sync::mpsc::Sender};
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)] pub struct Sig { pub size: u64, pub mtime: i64, pub ctime: i64, pub id: u64 }

#[cfg(unix)] mod os {
    use super::*; use std::{collections::HashMap, ffi::CString, os::{fd::AsRawFd, unix::{ffi::OsStrExt, fs::MetadataExt}}};
    fn c(p: &Path) -> CString { CString::new(p.as_os_str().as_bytes()).unwrap() }
    pub fn sig(p: &Path) -> Option<Sig> { let m = std::fs::metadata(p).ok()?; Some(Sig { size: m.size(), mtime: m.mtime() * 1_000_000_000 + m.mtime_nsec(), ctime: m.ctime() * 1_000_000_000 + m.ctime_nsec(), id: m.ino() }) }
    pub fn read(p: &Path) -> io::Result<File> { File::open(p) }
    pub fn alone(p: &Path) -> Option<File> { let f = File::open(p).ok()?; if unsafe { libc::fcntl(f.as_raw_fd(), libc::F_SETLEASE, libc::F_RDLCK) } == 0 { Some(f) } else { None } }
    pub fn rename(a: &Path, b: &Path) -> io::Result<()> { let (a, b) = (c(a), c(b)); if unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) } }
    pub fn thread_cpu() -> f64 { let mut t: libc::timespec = unsafe { std::mem::zeroed() }; unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) }; t.tv_sec as f64 + t.tv_nsec as f64 / 1e9 }
    pub fn git_running() -> usize { std::fs::read_dir("/proc").map(|d| d.flatten().filter(|e| e.file_name().as_bytes()[0].is_ascii_digit() && std::fs::read_to_string(e.path().join("comm")).map_or(false, |s| s.trim() == "git")).count()).unwrap_or(0) }
    pub fn watch(root: &Path, tx: Sender<String>) {
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) }; let mut names: HashMap<i32, String> = HashMap::new(); let mut todo = vec![String::new()];
        while let Some(d) = todo.pop() {
            let w = unsafe { libc::inotify_add_watch(fd, c(&root.join(&d)).as_ptr(), libc::IN_CREATE | libc::IN_CLOSE_WRITE | libc::IN_MODIFY | libc::IN_DELETE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM) }; assert!(w >= 0); names.insert(w, d.clone());
            for e in std::fs::read_dir(root.join(&d)).unwrap().flatten() { if e.file_type().unwrap().is_dir() { let n = if d.is_empty() { e.file_name().to_string_lossy().to_string() } else { format!("{d}/{}", e.file_name().to_string_lossy()) }; if n != ".git/objects" { todo.push(n) } } }
        }
        std::thread::spawn(move || { let mut b = vec![0u8; 1 << 20]; loop {
            let n = unsafe { libc::read(fd, b.as_mut_ptr() as *mut _, b.len()) }; if n <= 0 { return } let mut at = 0usize;
            while at < n as usize { let e = unsafe { std::ptr::read_unaligned(b.as_ptr().add(at) as *const libc::inotify_event) }; let s = &b[at + 16..at + 16 + e.len as usize]; at += 16 + e.len as usize;
                let s = String::from_utf8_lossy(s.split(|x| *x == 0).next().unwrap()).to_string(); let d = names.get(&e.wd).cloned().unwrap_or_default(); if tx.send(if d.is_empty() { s } else { format!("{d}/{s}") }).is_err() { return } }
            super::EVENT_CPU.store((thread_cpu() * 1e6) as u64, std::sync::atomic::Ordering::Relaxed); } });
    }
}
#[cfg(windows)] mod os {
    use super::*; use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle}; use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*, System::{Diagnostics::ToolHelp::*, Threading::*}};
    fn w(p: &Path) -> Vec<u16> { p.as_os_str().encode_wide().map(|c| if c == 47 { 92 } else { c }).chain([0]).collect() }
    pub fn sig(p: &Path) -> Option<Sig> {
        let f = std::fs::OpenOptions::new().access_mode(0x80).share_mode(7).open(p).ok()?; let h = f.as_raw_handle() as HANDLE;
        unsafe { let mut b: FILE_BASIC_INFO = std::mem::zeroed(); let mut s: FILE_STANDARD_INFO = std::mem::zeroed(); let mut i: FILE_ID_INFO = std::mem::zeroed();
            if GetFileInformationByHandleEx(h, FileBasicInfo, &mut b as *mut _ as _, 40) == 0 || GetFileInformationByHandleEx(h, FileStandardInfo, &mut s as *mut _ as _, 24) == 0 || GetFileInformationByHandleEx(h, FileIdInfo, &mut i as *mut _ as _, 24) == 0 { return None }
            Some(Sig { size: s.EndOfFile as u64, mtime: b.LastWriteTime * 100, ctime: b.ChangeTime * 100, id: u64::from_le_bytes(i.FileId.Identifier[..8].try_into().unwrap()) }) }
    }
    pub fn read(p: &Path) -> io::Result<File> { std::fs::OpenOptions::new().read(true).share_mode(7).open(p) }
    pub fn alone(p: &Path) -> Option<File> { std::fs::OpenOptions::new().read(true).share_mode(5).open(p).ok() }
    pub fn rename(a: &Path, b: &Path) -> io::Result<()> { for k in 0.. { if unsafe { MoveFileExW(w(a).as_ptr(), w(b).as_ptr(), 0) } != 0 { return Ok(()) } let e = io::Error::last_os_error(); if k > 200 || !matches!(e.raw_os_error(), Some(5 | 32)) { return Err(e) } std::thread::sleep(std::time::Duration::from_millis(5)) } unreachable!() }
    pub fn thread_cpu() -> f64 { unsafe { let (mut a, mut b, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed(); GetThreadTimes(GetCurrentThread(), &mut a, &mut b, &mut k, &mut u); let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 1e7; f(k) + f(u) } }
    pub fn git_running() -> usize { unsafe { let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0); let mut e: PROCESSENTRY32W = std::mem::zeroed(); e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32; let mut n = 0; let mut ok = Process32FirstW(h, &mut e);
        while ok != 0 { let s = String::from_utf16_lossy(&e.szExeFile); if s.split('\0').next() == Some("git.exe") { n += 1 } ok = Process32NextW(h, &mut e) } CloseHandle(h); n } }
    pub fn watch(root: &Path, tx: Sender<String>) {
        let f = std::fs::OpenOptions::new().access_mode(FILE_LIST_DIRECTORY).share_mode(7).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(root).unwrap(); let (ready, go) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let mut b = vec![0u32; 1 << 18]; let mut first = Some(ready); loop {
            let mut n = 0u32; if let Some(r) = first.take() { r.send(()).unwrap() }
            if unsafe { ReadDirectoryChangesW(f.as_raw_handle() as HANDLE, b.as_mut_ptr() as _, (b.len() * 4) as u32, 1, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES, &mut n, std::ptr::null_mut(), None) } == 0 || n == 0 { eprintln!("events lost"); continue }
            let mut p = b.as_ptr() as *const u8; loop { let (next, len) = unsafe { (*(p as *const u32), *(p.add(8) as *const u32) as usize / 2) }; let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.add(12) as *const u16, len) }).replace('\\', "/"); if tx.send(s).is_err() { return } if next == 0 { break } p = unsafe { p.add(next as usize) } }
            super::EVENT_CPU.store((thread_cpu() * 1e6) as u64, std::sync::atomic::Ordering::Relaxed); } });
        go.recv().unwrap(); std::thread::sleep(std::time::Duration::from_millis(300));
    }
}
pub static EVENT_CPU: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub use os::*;

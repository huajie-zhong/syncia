//! The calls of `rustix` that `local/` makes on Linux.
use crate::{kernel::{self, call, handle, me, Code, How, Reports, Res, What, READ, WRITE}, standard::{fs::File, plain, AsFd, OwnedFd}};
use rustix::{fs::{AtFlags, FileType, Mode, OFlags, RenameFlags, StatxFlags, Timestamps}, io::{Errno, Result}};
use std::{ffi::CString, io, os::unix::ffi::OsStrExt, path::Path};

fn errno<T>(r: io::Result<T>) -> Result<T> { r.map_err(|e| Errno::from_io_error(&e).unwrap()) }
/// Names come as bytes or as text.
pub trait Name { fn bytes(&self) -> &[u8]; }
impl Name for [u8] { fn bytes(&self) -> &[u8] { self } }
impl Name for str { fn bytes(&self) -> &[u8] { self.as_bytes() } }
impl<T: Name + ?Sized> Name for &T { fn bytes(&self) -> &[u8] { (**self).bytes() } }

fn enter(c: &mut kernel::Computer, id: u32, from: u64, name: &[u8], flags: OFlags, mode: Mode, now: i64) -> Res<()> {
    let nofollow = flags.contains(OFlags::NOFOLLOW);
    let node = match c.find(from, name, !nofollow) {
        Err(Code::NoEntry) if flags.contains(OFlags::CREATE) => c.add(from, name, What::File(0), mode.as_raw_mode() & 0o755, now)?,
        Ok(_) if flags.contains(OFlags::EXCL) => return Err(Code::Exists),
        r => r?,
    };
    let path = flags.contains(OFlags::PATH);
    match c.node(node).what {
        What::Dir(_) => {}
        _ if flags.contains(OFlags::DIRECTORY) => return Err(Code::NotDir),
        What::Link(_) if !path => return Err(Code::Loop),
        _ => {}
    }
    let access = if path { 0 } else if flags.contains(OFlags::RDWR) { READ | WRITE } else if flags.contains(OFlags::WRONLY) { WRITE } else { READ };
    c.open(id, node, access, 7, path)?;
    if flags.contains(OFlags::TRUNC) && c.node(node).len > 0 { c.set_len(id, 0, now)? }
    Ok(())
}
pub fn open(at: &Path, flags: OFlags, mode: Mode) -> Result<OwnedFd> { let p = plain(at); errno(OwnedFd::open("open", |c, id, now| enter(c, id, 1, &p, flags, mode, now))) }
fn dir(c: &kernel::Computer, h: u32) -> Res<u64> { let n = c.open.get(&h).ok_or(Code::Broken)?.node; c.dir(n)?; Ok(n) }
pub fn openat(at: impl AsFd, name: impl Name, flags: OFlags, mode: Mode) -> Result<OwnedFd> { errno(OwnedFd::open("open", |c, id, now| { let d = dir(c, at.number())?; enter(c, id, d, name.bytes(), flags, mode, now) })) }
pub fn mkdirat(at: impl AsFd, name: impl Name, mode: Mode) -> Result<()> { errno(call("mkdir", |c, now| { let d = dir(c, at.number())?; c.add(d, name.bytes(), What::Dir(Default::default()), mode.as_raw_mode() & 0o755, now).map(drop) })) }
pub fn symlinkat(to: impl Name, at: impl AsFd, name: impl Name) -> Result<()> { errno(call("symlink", |c, now| { let d = dir(c, at.number())?; c.add(d, name.bytes(), What::Link(to.bytes().to_vec()), 0o777, now).map(drop) })) }
pub fn unlinkat(at: impl AsFd, name: impl Name, flags: AtFlags) -> Result<()> { errno(call("unlink", |c, now| { let d = dir(c, at.number())?; c.remove(d, name.bytes(), flags.contains(AtFlags::REMOVEDIR), now) })) }
pub fn renameat(a: impl AsFd, from: impl Name, b: impl AsFd, to: impl Name) -> Result<()> { errno(call("rename", |c, now| { let (a, b) = (dir(c, a.number())?, dir(c, b.number())?); c.rename((a, from.bytes()), (b, to.bytes()), true, now) })) }
pub fn renameat_with(a: impl AsFd, from: impl Name, b: impl AsFd, to: impl Name, flags: RenameFlags) -> Result<()> { errno(call("rename", |c, now| { let (a, b) = (dir(c, a.number())?, dir(c, b.number())?); if *crate::SYNCS { println!("        rename {:?}/{} to {:?}/{}", c.path(a).map(|p| String::from_utf8_lossy(&p).into_owned()), String::from_utf8_lossy(from.bytes()), c.path(b).map(|p| String::from_utf8_lossy(&p).into_owned()), String::from_utf8_lossy(to.bytes())) } c.rename((a, from.bytes()), (b, to.bytes()), !flags.contains(RenameFlags::NOREPLACE), now) })) }
pub fn readlinkat(at: impl AsFd, _: &str, _: Vec<u8>) -> Result<CString> { errno(call("readlink", |c, _| match &c.node(c.open.get(&at.number()).ok_or(Code::Broken)?.node).what { What::Link(to) => Ok(CString::new(to.clone()).unwrap()), _ => Err(Code::NoEntry) })) }

#[derive(Clone, Copy, Debug)]
pub struct Stat { pub st_size: i64, pub st_mtime: i64, pub st_mtime_nsec: i64, pub st_ctime: i64, pub st_ctime_nsec: i64, pub st_ino: u64, pub st_mode: u32, pub st_dev: u64 }
pub struct Statx { pub stx_ino: u64, pub stx_btime: Btime }
pub struct Btime { pub tv_sec: i64, pub tv_nsec: u32 }
const S: i64 = 1_000_000_000;
fn stat(c: &kernel::Computer, id: u64) -> Stat {
    let n = c.node(id);
    let kind = match n.what { What::File(_) => 0o100_000, What::Dir(_) => 0o040_000, What::Link(_) => 0o120_000 };
    Stat { st_size: n.len as i64, st_mtime: n.modified / S, st_mtime_nsec: n.modified % S, st_ctime: n.changed / S, st_ctime_nsec: n.changed % S, st_ino: id, st_mode: kind | n.mode, st_dev: n.device as u64 }
}
pub fn fstat(at: impl AsFd) -> Result<Stat> { errno(call("stat", |c, _| Ok(stat(c, c.open.get(&at.number()).ok_or(Code::Broken)?.node)))) }
pub fn statat(at: impl AsFd, name: impl Name, _: AtFlags) -> Result<Stat> { errno(call("stat", |c, _| { let d = dir(c, at.number())?; Ok(stat(c, c.find(d, name.bytes(), false)?)) })) }
pub fn statx(at: impl AsFd, _: &str, _: AtFlags, _: StatxFlags) -> Result<Statx> { errno(call("stat", |c, _| { let id = c.open.get(&at.number()).ok_or(Code::Broken)?.node; let b = c.node(id).born; Ok(Statx { stx_ino: id, stx_btime: Btime { tv_sec: b / S, tv_nsec: (b % S) as u32 } }) })) }
pub fn fchmod(at: impl AsFd, mode: Mode) -> Result<()> { errno(call("chmod", |c, now| { let n = c.open.get(&at.number()).ok_or(Code::Broken)?.node; c.rights(n, mode.as_raw_mode(), now) })) }
pub fn fsync(at: impl AsFd) -> Result<()> { errno(call("sync", |c, now| { let n = c.open.get(&at.number()).ok_or(Code::Broken)?.node; if *crate::SYNCS { println!("        sync {:?}", c.path(n).map(|p| String::from_utf8_lossy(&p).into_owned())) } c.flush(n, true, now); Ok(()) })) }
pub fn syncfs(_: impl AsFd) -> Result<()> { errno(call("sync", |c, _| { c.flush_all(); Ok(()) })) }
pub fn futimens(at: impl AsFd, _: &Timestamps) -> Result<()> { errno(call("touch", |c, now| { let n = c.open.get(&at.number()).ok_or(Code::Broken)?.node; c.touch(n, now); Ok(()) })) }

pub struct Dir(std::vec::IntoIter<DirEntry>);
pub struct DirEntry { name: CString, kind: FileType }
impl DirEntry { pub fn file_name(&self) -> &std::ffi::CStr { &self.name } pub fn file_type(&self) -> FileType { self.kind } }
impl Dir {
    pub fn read_from(at: impl AsFd) -> Result<Dir> {
        // rustix opens `.` again, which needs the right to enter it.
        errno(call("list", |c, _| {
            let d = dir(c, at.number())?;
            let n = c.node(d);
            if (if n.mine { n.mode >> 6 } else { n.mode }) & 1 == 0 { return Err(Code::Access) }
            let all = crate::standard::fs::list(c, d)?;
            Ok(Dir(all.into_iter().map(|(name, n)| DirEntry { name: CString::new(name).unwrap(), kind: FileType::from_raw_mode(stat(c, n).st_mode) }).collect::<Vec<_>>().into_iter()))
        }))
    }
}
impl Iterator for Dir { type Item = Result<DirEntry>; fn next(&mut self) -> Option<Self::Item> { self.0.next().map(Ok) } }

pub trait FileExt { fn read_at(&self, bytes: &mut [u8], at: u64) -> io::Result<usize>; fn read_exact_at(&self, bytes: &mut [u8], at: u64) -> io::Result<()>; fn write_all_at(&self, bytes: &[u8], at: u64) -> io::Result<()>; }
impl FileExt for File {
    fn read_at(&self, bytes: &mut [u8], at: u64) -> io::Result<usize> { self.read_from(bytes, at) }
    fn read_exact_at(&self, bytes: &mut [u8], at: u64) -> io::Result<()> { if self.read_from(bytes, at)? == bytes.len() { Ok(()) } else { Err(io::ErrorKind::UnexpectedEof.into()) } }
    fn write_all_at(&self, bytes: &[u8], at: u64) -> io::Result<()> { self.write_to(bytes, at) }
}

/// F_SETLEASE and F_GETLEASE.
pub fn set_lease(fd: i32, what: i32, lease: i32) -> i32 {
    let id = fd as u32;
    let r = if what == libc::F_GETLEASE {
        Ok(kernel::computer(me(), |c, _| { c.noted(); if c.open.get(&id).is_some_and(|h| h.lease == Some(true)) { libc::F_RDLCK } else { libc::F_UNLCK } }))
    } else if lease == libc::F_UNLCK {
        kernel::computer(me(), |c, _| { let _ = c.lease(id, false); });
        Ok(0)
    } else {
        call("lease", |c, _| c.lease(id, true)).map(|_| 0)
    };
    r.unwrap_or_else(|e| { set_error(&e); -1 })
}
pub(crate) fn set_error(e: &io::Error) {
    // SAFETY: the number belongs to this thread.
    unsafe { *libc::__errno_location() = e.raw_os_error().unwrap_or(0) }
}

pub struct PollFd;
impl PollFd { pub fn new<T: AsFd>(_: &T, _: rustix::event::PollFlags) -> Self { PollFd } }
pub fn poll(_: &mut [PollFd], _: Option<&rustix::fs::Timespec>) -> Result<usize> { unreachable!("nothing waits here") }
pub fn eventfd(_: u32, _: rustix::event::EventfdFlags) -> Result<OwnedFd> { let id = handle(); kernel::computer(me(), |c, _| c.open.insert(id, nothing())); Ok(OwnedFd { m: me(), id }) }
/// An open thing that is no file.
fn nothing() -> kernel::Opened { kernel::Opened { node: kernel::TOP, access: 0, share: 7, lease: None, locked: false, pos: 0, path_only: true, person: false, late: false } }

pub mod inotify {
    use super::*;
    pub use rustix::fs::inotify::{CreateFlags, ReadFlags, WatchFlags};
    pub fn init(_: CreateFlags) -> Result<OwnedFd> { let id = handle(); errno(call("inotify", |c, _| { c.reports.insert(id, Reports::default()); c.open.insert(id, nothing()); Ok(()) }))?; Ok(OwnedFd { m: me(), id }) }
    pub fn add_watch(at: &OwnedFd, path: &Path, _: WatchFlags) -> Result<i32> { let path = path.as_os_str().as_bytes().to_vec(); errno(call("watch", |c, _| { let n = c.find(1, &path, false)?; c.watch(at.id, n) })) }
    pub fn remove_watch(at: &OwnedFd, id: i32) -> Result<()> { errno(call("unwatch", |c, _| { c.reports.get_mut(&at.id).ok_or(Code::Broken)?.dirs.retain(|_, x| *x != id); Ok(()) })) }
    /// The clone of a handle shares its queue: the number of the first one is kept in `whose`.
    pub struct Reader<'a> { at: OwnedFd, whose: u32, _buffer: std::marker::PhantomData<&'a ()> }
    impl<'a> Reader<'a> {
        pub fn new(at: OwnedFd, _: &'a mut [std::mem::MaybeUninit<u8>]) -> Self { let m = at.m; Reader { whose: kernel::computer(m, |c, _| c.reports.keys().copied().filter(|&k| k < at.id).max().unwrap_or(0)), at, _buffer: std::marker::PhantomData } }
        #[allow(clippy::should_implement_trait)]
        pub fn next(&mut self) -> Result<Event> {
            kernel::computer(self.at.m, |c, _| {
                if c.off { return Err(Errno::IO) }
                c.noted();
                let r = c.reports.get_mut(&self.whose).ok_or(Errno::IO)?;
                if !r.queue.is_empty() {
                    let r = r.queue.remove(0);
                    let mut flags = match r.how { How::Created => ReadFlags::CREATE, How::Deleted => ReadFlags::DELETE, How::Left => ReadFlags::MOVED_FROM, How::Came => ReadFlags::MOVED_TO, How::Written => ReadFlags::MODIFY, How::Closed => ReadFlags::CLOSE_WRITE, How::Rights => ReadFlags::ATTRIB, How::Itself => ReadFlags::MOVE_SELF };
                    if r.folder { flags |= ReadFlags::ISDIR }
                    return Ok(Event { id: r.dir, name: Some(CString::new(r.name).unwrap()), flags });
                }
                if std::mem::take(&mut r.lost) { return Ok(Event { id: -1, name: None, flags: ReadFlags::QUEUE_OVERFLOW }) }
                Err(Errno::AGAIN)
            })
        }
    }
    pub struct Event { id: i32, name: Option<CString>, flags: ReadFlags }
    impl Event { pub fn events(&self) -> ReadFlags { self.flags } pub fn wd(&self) -> i32 { self.id } pub fn file_name(&self) -> Option<&std::ffi::CStr> { self.name.as_deref() } }
}

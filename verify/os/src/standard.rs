//! `std::fs`, `std::time` and `std::thread` as far as `local/` uses them.
use crate::kernel::{self, call, handle, me, names, world, Code, Computer, Res, What, DELETE, READ, WRITE};
use std::io;

/// An open file. Closed when it is dropped.
#[derive(Debug)]
pub struct OwnedFd { pub(crate) m: usize, pub(crate) id: u32 }
impl Drop for OwnedFd { fn drop(&mut self) { kernel::computer(self.m, |c, _| c.close(self.id)) } }
impl OwnedFd {
    pub(crate) fn open(name: &'static str, f: impl FnOnce(&mut Computer, u32, i64) -> Res<()>) -> io::Result<Self> { let id = handle(); call(name, |c, now| f(c, id, now))?; Ok(OwnedFd { m: me(), id }) }
    pub fn try_clone(&self) -> io::Result<Self> { let id = handle(); call("clone", |c, _| { let h = c.open.get(&self.id).ok_or(Code::Broken)?.clone(); c.open.insert(id, h); Ok(()) })?; Ok(OwnedFd { m: self.m, id }) }
}
pub trait AsFd { fn number(&self) -> u32; }
impl AsFd for OwnedFd { fn number(&self) -> u32 { self.id } }
impl AsFd for fs::File { fn number(&self) -> u32 { self.0.id } }
impl<T: AsFd> AsFd for &T { fn number(&self) -> u32 { (**self).number() } }
pub trait AsRawFd { fn as_raw_fd(&self) -> i32; }
impl<T: AsFd> AsRawFd for T { fn as_raw_fd(&self) -> i32 { self.number() as i32 } }

/// From the top, with `/`.
pub(crate) fn plain(at: &std::path::Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = at.as_os_str().as_bytes();
    if !world(|w| w.all[me()].windows) { return bytes.to_vec() }
    let at: Vec<u8> = bytes.iter().map(|&b| if b == b'\\' { b'/' } else { b }).collect();
    let at = at.strip_prefix(b"//?/").unwrap_or(&at);
    at.strip_prefix(b"C:").unwrap_or(at).to_vec()
}
pub(crate) fn shown(path: &[u8], windows: bool) -> std::path::PathBuf {
    let text = String::from_utf8_lossy(path).into_owned();
    if windows { format!("C:{}", text.replace('/', "\\")).into() } else { use std::os::unix::ffi::OsStringExt; std::ffi::OsString::from_vec(path.to_vec()).into() }
}
/// The folder that holds it, and its name there.
pub(crate) fn place(c: &Computer, path: &[u8]) -> Res<(u64, Vec<u8>)> {
    let all: Vec<&[u8]> = names(path).collect();
    let (name, dir) = all.split_last().ok_or(Code::Invalid)?;
    Ok((c.find(kernel::TOP, &dir.join(&b'/'), true).map_err(|e| if c.windows && e == Code::NoEntry { Code::NoPath } else { e })?, name.to_vec()))
}

pub mod time {
    pub use std::time::Duration;
    use super::world;
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
    pub struct Instant(i64);
    impl Instant { pub fn now() -> Self { Instant(world(|w| w.now - w.all[crate::kernel::me()].slept)) } pub fn elapsed(&self) -> Duration { Self::now() - *self } }
    impl std::ops::Sub for Instant { type Output = Duration; fn sub(self, x: Instant) -> Duration { Duration::from_nanos((self.0 - x.0).max(0) as u64) } }
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
    pub struct SystemTime(pub(crate) i64);
    pub const UNIX_EPOCH: SystemTime = SystemTime(0);
    impl std::ops::Add<Duration> for SystemTime { type Output = Self; fn add(self, x: Duration) -> Self { SystemTime(self.0 + x.as_nanos() as i64) } }
    impl SystemTime {
        pub fn now() -> Self { SystemTime(world(|w| { let c = &w.all[crate::kernel::me()]; c.asked.set(c.asked.get() + 1); w.now + c.wrong })) }
        pub fn duration_since(&self, x: SystemTime) -> Result<Duration, &'static str> { u64::try_from(self.0 - x.0).map(Duration::from_nanos).map_err(|_| "earlier") }
        pub fn elapsed(&self) -> Result<Duration, &'static str> { Self::now().duration_since(*self) }
    }
}
pub mod thread { pub fn sleep(time: std::time::Duration) { crate::kernel::pause(time) } }

pub mod fs {
    use super::{call, place, plain, shown, time::SystemTime, Code, Computer, OwnedFd, Res, What, DELETE, READ, WRITE};
    use std::{io, path::{Path, PathBuf}};

    #[derive(Debug)]
    pub struct File(pub(crate) OwnedFd);
    impl From<OwnedFd> for File { fn from(x: OwnedFd) -> Self { File(x) } }
    #[derive(Clone, Copy, Debug)]
    pub struct OpenOptions { pub(crate) access: u8, pub(crate) share: u8, create: bool, new: bool, truncate: bool, pub(crate) link: bool, pub(crate) dirs: bool }
    impl Default for OpenOptions { fn default() -> Self { Self::new() } }
    impl OpenOptions {
        pub fn new() -> Self { OpenOptions { access: 0, share: READ | WRITE | DELETE, create: false, new: false, truncate: false, link: false, dirs: false } }
        pub fn read(&mut self, x: bool) -> &mut Self { if x { self.access |= READ } self }
        pub fn write(&mut self, x: bool) -> &mut Self { if x { self.access |= WRITE } self }
        pub fn create(&mut self, x: bool) -> &mut Self { self.create = x; self }
        pub fn create_new(&mut self, x: bool) -> &mut Self { self.new = x; self }
        pub fn truncate(&mut self, x: bool) -> &mut Self { self.truncate = x; self }
        pub fn open(&self, at: impl AsRef<Path>) -> io::Result<File> {
            let path = plain(at.as_ref());
            OwnedFd::open(if self.create || self.new { "create" } else { "open" }, |c, id, now| {
                let node = match c.find(1, &path, !self.link) {
                    Ok(_) if self.new => return Err(Code::Exists),
                    Err(Code::NoEntry) if self.create || self.new => { let (dir, name) = place(c, &path)?; c.add(dir, &name, What::File(0), 0o644, now)? }
                    r => r?,
                };
                if c.windows && !self.dirs && matches!(c.node(node).what, What::Dir(_)) { return Err(Code::Access) }
                c.open(id, node, self.access, self.share, self.access == 0)?;
                if self.truncate { c.set_len(id, 0, now)? }
                Ok(())
            }).map(File)
        }
    }
    impl File {
        pub fn options() -> OpenOptions { OpenOptions::new() }
        pub fn open(at: impl AsRef<Path>) -> io::Result<File> { OpenOptions::new().read(true).open(at) }
        pub fn create(at: impl AsRef<Path>) -> io::Result<File> { OpenOptions::new().write(true).create(true).truncate(true).open(at) }
        pub fn create_new(at: impl AsRef<Path>) -> io::Result<File> { OpenOptions::new().read(true).write(true).create_new(true).open(at) }
        fn flush(&self, name: &'static str) -> io::Result<()> { call(name, |c, now| { if *crate::SYNCS { println!("        sync {:?}", c.path(c.open[&self.0.id].node).map(|p| String::from_utf8_lossy(&p).into_owned())) } let n = c.open.get(&self.0.id).ok_or(Code::Broken)?.node; c.flush(n, true, now); Ok(()) }) }
        pub fn sync_all(&self) -> io::Result<()> { self.flush("sync") }
        pub fn sync_data(&self) -> io::Result<()> { self.flush("sync") }
        pub fn set_len(&self, n: u64) -> io::Result<()> { call("set_len", |c, now| c.set_len(self.0.id, n, now)) }
        pub fn try_lock(&self) -> io::Result<()> { call("lock", |c, _| c.lock(self.0.id)) }
        pub fn metadata(&self) -> io::Result<Metadata> { call("metadata", |c, _| { let n = c.open.get(&self.0.id).ok_or(Code::Broken)?.node; Ok(meta(c, n)) }) }
        pub(crate) fn read_from(&self, bytes: &mut [u8], at: u64) -> io::Result<usize> {
            call("read", |c, _| {
                let h = c.open.get(&self.0.id).ok_or(Code::Broken)?;
                if h.path_only || h.access & READ == 0 { return Err(Code::Handle) }
                if matches!(c.node(h.node).what, What::Dir(_)) { return Err(Code::Folder) }
                let all = c.bytes(h.node);
                let from = (at as usize).min(all.len());
                let n = bytes.len().min(all.len() - from);
                bytes[..n].copy_from_slice(&all[from..from + n]);
                Ok(n)
            })
        }
        pub(crate) fn write_to(&self, bytes: &[u8], at: u64) -> io::Result<()> { call("write", |c, now| { if *crate::SYNCS { println!("        write {} at {at} {:?}", bytes.len(), c.open.get(&self.0.id).and_then(|h| c.path(h.node)).map(|p| String::from_utf8_lossy(&p).into_owned())) } c.write_at(self.0.id, at, bytes, now) }) }
        fn pos(&self, n: impl FnOnce(u64) -> u64) -> u64 { super::kernel::computer(self.0.m, |c, _| c.open.get_mut(&self.0.id).map_or(0, |h| { let was = h.pos; h.pos = n(was); was })) }
    }
    impl io::Read for &File { fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> { let n = self.read_from(bytes, self.pos(|p| p))?; self.pos(|p| p + n as u64); Ok(n) } }
    impl io::Write for &File { fn write(&mut self, bytes: &[u8]) -> io::Result<usize> { self.write_to(bytes, self.pos(|p| p))?; self.pos(|p| p + bytes.len() as u64); Ok(bytes.len()) } fn flush(&mut self) -> io::Result<()> { Ok(()) } }
    impl io::Read for File { fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> { (&*self).read(bytes) } }
    impl io::Write for File { fn write(&mut self, bytes: &[u8]) -> io::Result<usize> { (&*self).write(bytes) } fn flush(&mut self) -> io::Result<()> { Ok(()) } }
    impl io::Seek for File { fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> { let io::SeekFrom::Start(n) = to else { unimplemented!() }; self.pos(|_| n); Ok(n) } }

    #[derive(Clone, Copy, Debug)]
    pub struct FileType(char);
    impl FileType { pub fn is_dir(&self) -> bool { self.0 == 'd' } pub fn is_file(&self) -> bool { self.0 == 'f' } pub fn is_symlink(&self) -> bool { self.0 == 'l' } }
    #[derive(Clone, Copy, Debug)]
    pub struct Metadata { len: u64, kind: FileType, modified: i64 }
    impl Metadata {
        pub fn is_symlink(&self) -> bool { self.kind.is_symlink() }
        #[allow(clippy::len_without_is_empty)]
        pub fn len(&self) -> u64 { self.len }
        pub fn is_dir(&self) -> bool { self.kind.is_dir() }
        pub fn modified(&self) -> io::Result<SystemTime> { Ok(SystemTime(self.modified)) }
    }
    fn kind(c: &Computer, n: u64) -> FileType { FileType(match c.node(n).what { What::Dir(_) => 'd', What::File(_) => 'f', What::Link(_) => 'l' }) }
    fn meta(c: &Computer, n: u64) -> Metadata { let x = c.node(n); Metadata { len: x.len, kind: kind(c, n), modified: if c.windows { x.modified * 100 } else { x.modified } } }
    pub fn symlink_metadata(at: impl AsRef<Path>) -> io::Result<Metadata> { let path = plain(at.as_ref()); call("stat", |c, _| c.find(1, &path, false).map(|n| meta(c, n))) }
    pub fn exists(at: impl AsRef<Path>) -> io::Result<bool> { let path = plain(at.as_ref()); call("stat", |c, _| match c.find(1, &path, true) { Ok(_) => Ok(true), Err(Code::NoEntry | Code::NoPath | Code::NotDir) => Ok(false), Err(e) => Err(e) }) }
    pub fn canonicalize(at: impl AsRef<Path>) -> io::Result<PathBuf> { let path = plain(at.as_ref()); call("canonicalize", |c, _| { let n = c.find(1, &path, true)?; Ok(shown(&c.path(n).ok_or(Code::NoEntry)?, c.windows)) }) }
    pub fn create_dir(at: impl AsRef<Path>) -> io::Result<()> { let path = plain(at.as_ref()); call("mkdir", |c, now| { let (dir, name) = place(c, &path)?; c.add(dir, &name, What::Dir(Default::default()), 0o755, now).map(drop) }) }
    pub fn create_dir_all(at: impl AsRef<Path>) -> io::Result<()> {
        let at = at.as_ref();
        if symlink_metadata(at).is_ok_and(|m| m.is_dir()) { return Ok(()) }
        if let Some(up) = at.parent().filter(|p| p != &at) { create_dir_all(up)? }
        match create_dir(at) { Err(_) if symlink_metadata(at).is_ok_and(|m| m.is_dir()) => Ok(()), r => r }
    }
    pub fn remove_dir(at: impl AsRef<Path>) -> io::Result<()> { let path = plain(at.as_ref()); call("rmdir", |c, now| { let (dir, name) = place(c, &path)?; c.remove(dir, &name, true, now) }) }
    pub fn remove_file(at: impl AsRef<Path>) -> io::Result<()> { let path = plain(at.as_ref()); call("unlink", |c, now| { let (dir, name) = place(c, &path)?; c.remove(dir, &name, false, now) }) }
    pub fn rename(a: impl AsRef<Path>, b: impl AsRef<Path>) -> io::Result<()> { let (a, b) = (plain(a.as_ref()), plain(b.as_ref())); call("rename", |c, now| { c.rename_paths(&a, &b, true, now) }) }
    pub fn write(at: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> { File::create(at)?.write_to(bytes.as_ref(), 0) }
    pub fn read(at: impl AsRef<Path>) -> io::Result<Vec<u8>> { let file = File::open(at)?; let mut all = vec![]; io::Read::read_to_end(&mut &file, &mut all)?; Ok(all) }
    pub fn remove_dir_all(at: impl AsRef<Path>) -> io::Result<()> { let at = at.as_ref(); for e in read_dir(at)? { let e = e?; if e.kind.is_dir() { remove_dir_all(e.path())? } else { remove_file(e.path())? } } remove_dir(at) }

    pub struct DirEntry { at: PathBuf, name: Vec<u8>, kind: FileType, meta: Metadata }
    impl DirEntry {
        pub fn file_name(&self) -> std::ffi::OsString { use std::os::unix::ffi::OsStringExt; std::ffi::OsString::from_vec(self.name.clone()) }
        pub fn path(&self) -> PathBuf { self.at.join(self.file_name()) }
        pub fn file_type(&self) -> io::Result<FileType> { Ok(self.kind) }
        pub fn metadata(&self) -> io::Result<Metadata> { Ok(self.meta) }
    }
    pub fn read_dir(at: impl AsRef<Path>) -> io::Result<std::vec::IntoIter<io::Result<DirEntry>>> {
        let path = plain(at.as_ref());
        call("list", |c, _| {
            let n = c.find(1, &path, true)?;
            c.may_open(n, crate::kernel::READ)?;
            let all = list(c, n)?.into_iter().map(|(name, n)| Ok(DirEntry { at: at.as_ref().into(), name, kind: kind(c, n), meta: meta(c, n) })).collect::<Vec<_>>();
            Ok(all.into_iter())
        })
    }
    pub(crate) fn list(c: &Computer, n: u64) -> Res<Vec<(Vec<u8>, u64)>> {
        let x = c.node(n);
        let all = c.dir(n)?.iter().map(|(a, b)| (a.clone(), *b)).collect();
        if (if x.mine { x.mode >> 6 } else { x.mode }) & 4 == 0 { return Err(Code::Access) }
        Ok(all)
    }
}

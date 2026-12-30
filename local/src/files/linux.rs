//! Linux: every folder on the way is opened by itself and must not be a link.
use super::{split, usable, Kind, Renamed};
use crate::{ignore::ignored, os::{self, fs::File, rustix::{
    fd::{AsRawFd, OwnedFd},
    fs::*,
    io::Errno,
}}, Error, Result};
use std::{collections::BTreeSet, path::PathBuf};
use syncia_core::Sig;

pub fn possible(_: &[u8]) -> bool {
    true
}
/// Another one after every start of the system.
pub fn boot() -> Result<Vec<u8>> {
    Ok(os::boot()?)
}
pub fn flush_dir(at: &std::path::Path) -> Result<()> {
    Ok(File::open(at)?.sync_all()?)
}

/// The file belongs to somebody else.
pub fn only_this(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::EACCES | libc::EPERM))
}
/// `None` instead of an error if there is no such file, or if something else has its name.
fn found<T>(r: rustix::io::Result<T>) -> Result<Option<T>> {
    match r {
        Ok(x) => Ok(Some(x)),
        Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub fn sig(s: &Stat) -> Sig {
    let time = |s: i64, ns: i64| s.saturating_mul(1_000_000_000).saturating_add(ns);
    Sig { size: s.st_size as u64, modified: time(s.st_mtime, s.st_mtime_nsec as i64), changed: time(s.st_ctime, s.st_ctime_nsec as i64), file: s.st_ino }
}
fn regular(s: &Stat) -> bool {
    matches!(FileType::from_raw_mode(s.st_mode), FileType::RegularFile | FileType::Symlink)
}

/// A link that leads out of the synced folder. Within it the files are synced where they are.
/// `above`: the folder that the link is in.
fn leaves(dir: &OwnedFd, name: &[u8], above: &[u8]) -> Result<bool> {
    let to = match openat(dir, name, OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty()) {
        Ok(link) if FileType::from_raw_mode(fstat(&link)?.st_mode) == FileType::Symlink => readlinkat(&link, "", vec![])?.into_bytes(),
        Ok(_) | Err(Errno::NOENT) => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let mut deep = above.split(|&b| b == b'/').filter(|n| !n.is_empty()).count() as i32;
    let mut out = to.starts_with(b"/");
    for name in to.split(|&b| b == b'/') {
        deep += match name { b"" | b"." => 0, b".." => -1, _ => 1 };
        out |= deep < 0
    }
    Ok(out)
}

/// A folder that everything below it is reached from, one name at a time.
pub struct Tree {
    top: OwnedFd,
    device: u64,
    /// Written, and folders that got or lost a name, since the last flush.
    files: BTreeSet<Vec<u8>>,
    dirs: BTreeSet<Vec<u8>>,
    /// Folders that `list` could not look into.
    pub unread: BTreeSet<Vec<u8>>,
}
const DIR: OFlags = OFlags::DIRECTORY.union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

impl Tree {
    pub fn open(at: &std::path::Path) -> Result<Self> {
        let top = open(at, OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        Ok(Tree { device: fstat(&top)?.st_dev, top, files: BTreeSet::new(), dirs: BTreeSet::new(), unread: BTreeSet::new() })
    }
    /// Two names that differ only in case are two files here.
    pub fn twin(&self, _: &[u8]) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
        Ok(None)
    }
    pub fn recase(&mut self, _: &[u8], _: &[u8]) -> Result<bool> {
        Ok(false)
    }
    /// The next `flush` includes this file, and its name.
    pub fn also(&mut self, path: &[u8]) {
        self.files.insert(path.to_vec());
        let mut at = path;
        while !at.is_empty() {
            at = split(at).0;
            self.dirs.insert(at.to_vec());
        }
    }
    /// Of this folder and no later one, even if that gets its number.
    pub fn id(&self) -> Result<Vec<u8>> {
        let s = statx(&self.top, "", AtFlags::EMPTY_PATH, StatxFlags::INO | StatxFlags::BTIME)?;
        Ok([s.stx_ino.to_le_bytes(), s.stx_btime.tv_sec.to_le_bytes(), (s.stx_btime.tv_nsec as u64).to_le_bytes()].concat())
    }
    pub fn device(&self) -> Result<u64> {
        Ok(fstat(&self.top)?.st_dev)
    }
    /// `make`: missing folders are made. `None`: there is no such folder, or a file has the name of one. An error if the
    /// name is a link that leads out of this tree, or if another disk is there: what was in it is not gone.
    fn dir(&mut self, path: &[u8], make: bool) -> Result<Option<OwnedFd>> {
        if !path.is_empty() && !usable(path) {
            return Ok(None);
        }
        let mut dir = self.top.try_clone()?;
        let mut done = 0;
        for name in path.split(|&b| b == b'/').filter(|n| !n.is_empty()) {
            let next = match openat(&dir, name, DIR, Mode::empty()) {
                Err(Errno::NOENT) if make => {
                    match mkdirat(&dir, name, Mode::from_raw_mode(0o777)) {
                        Ok(()) => drop(self.dirs.insert(path[..done].to_vec())),
                        Err(Errno::EXIST) => {}
                        Err(e) => return Err(e.into()),
                    }
                    openat(&dir, name, DIR, Mode::empty())
                }
                other => other,
            };
            match found(next)? {
                Some(next) => dir = next,
                None if leaves(&dir, name, &path[..done])? => return Err(Error::elsewhere()),
                None => return Ok(None),
            }
            if fstat(&dir)?.st_dev != self.device {
                return Err(Error::elsewhere());
            }
            done += name.len() + (done > 0) as usize
        }
        Ok(Some(dir))
    }
    pub fn is_folder(&mut self, path: &[u8]) -> Result<bool> {
        Ok(self.dir(path, false)?.is_some())
    }
    pub fn stat(&mut self, path: &[u8]) -> Result<Option<Sig>> {
        if !usable(path) {
            return Ok(None);
        }
        let (dir, name) = split(path);
        let Some(dir) = self.dir(dir, false)? else { return Ok(None) };
        Ok(found(statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW))?.filter(regular).map(|s| sig(&s)))
    }
    pub fn read(&mut self, path: &[u8]) -> Result<Option<Open>> {
        if !usable(path) {
            return Ok(None);
        }
        let (dir, name) = split(path);
        let Some(dir) = self.dir(dir, false)? else { return Ok(None) };
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let (file, link) = match openat(&dir, name, flags, Mode::empty()) {
            // The link itself, not what it leads to.
            Err(Errno::LOOP) => match found(openat(&dir, name, OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty()))? {
                Some(file) => match found(readlinkat(&file, "", vec![]))? {
                    Some(to) => (file, Some(to.into_bytes())),
                    None => return self.read(path), // a file has replaced it meanwhile
                },
                None => return Ok(None),
            },
            other => match found(other)? {
                Some(file) => (file, None),
                None => return Ok(None),
            },
        };
        Ok(regular(&fstat(&file)?).then_some(Open { file: file.into(), link }))
    }
    pub fn holds(path: &[u8], _: Kind) -> bool {
        usable(path)
    }
    /// The access rights.
    pub fn mode(&mut self, path: &[u8]) -> Result<Option<u32>> {
        // Without opening it, because that may be forbidden.
        let (dir, name) = split(path);
        let Some(dir) = self.dir(dir, false)? else { return Ok(None) };
        let file = found(statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW))?.filter(|s| FileType::from_raw_mode(s.st_mode) == FileType::RegularFile);
        Ok(file.map(|s| s.st_mode & 0o7777))
    }
    /// `mode`: the rights of the file that this one replaces.
    pub fn set_kind(&mut self, path: &[u8], kind: Kind, mode: Option<u32>) -> Result<()> {
        let Some(file) = self.read(path)?.filter(|f| f.link.is_none()) else { return Ok(()) };
        let now = fstat(&file.file)?.st_mode & 0o7777;
        let base = mode.unwrap_or(now) & !0o111;
        // Whoever may read a program may run it.
        let new = if kind == Kind::Program { base | (base & 0o444) >> 2 } else { base };
        if new != now {
            fchmod(&file.file, Mode::from_raw_mode(new))?
        }
        Ok(())
    }
    /// A new file, in the place of any that is there. Only for Syncia's own names.
    pub fn write(&mut self, path: &[u8], bytes: &[u8], kind: Kind) -> Result<()> {
        use std::io::Write;
        let (folder, name) = split(path);
        let Some(dir) = self.dir(folder, true)? else { return Err(Errno::NOTDIR.into()) };
        if kind == Kind::Link {
            found(unlinkat(&dir, name, AtFlags::empty()))?;
            symlinkat(bytes, &dir, name)?;
            self.dirs.insert(folder.to_vec());
            return Ok(());
        }
        let mode = if kind == Kind::Program { 0o777 } else { 0o666 };
        // Not removed first: if it ends in between, a damaged new file would look like one that has left its slot.
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut file: File = openat(&dir, name, flags, Mode::from_raw_mode(mode))?.into();
        file.write_all(bytes)?;
        self.files.insert(path.to_vec());
        self.dirs.insert(folder.to_vec());
        Ok(())
    }
    pub fn remove(&mut self, path: &[u8]) -> Result<()> {
        let (folder, name) = split(path);
        let Some(dir) = self.dir(folder, false)? else { return Ok(()) };
        found(unlinkat(&dir, name, AtFlags::empty()))?;
        self.files.remove(path);
        self.dirs.insert(folder.to_vec());
        Ok(())
    }
    /// In the place of any file that is there. Only for Syncia's own names.
    pub fn replace(&mut self, path: &[u8], bytes: &[u8]) -> Result<()> {
        let new = [path, b".new"].concat();
        self.write(&new, bytes, Kind::File)?;
        let (folder, name) = split(path);
        if let Some(dir) = self.dir(folder, false)? {
            renameat(&dir, split(&new).1, &dir, name)?
        }
        self.files.remove(&new);
        self.files.insert(path.to_vec());
        Ok(())
    }
    /// Only if the folder is empty.
    pub fn remove_dir(&mut self, path: &[u8]) -> Result<()> {
        let (folder, name) = split(path);
        let Some(dir) = self.dir(folder, false)? else { return Ok(()) };
        match unlinkat(&dir, name, AtFlags::REMOVEDIR) {
            Ok(()) => {
                self.dirs.remove(path);
                self.dirs.insert(folder.to_vec());
                Ok(())
            }
            // A file or a link can have its name by now.
            Err(Errno::NOTEMPTY | Errno::EXIST | Errno::NOENT | Errno::NOTDIR) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    /// Into another tree, or within this one.
    pub fn rename(&mut self, from: &[u8], other: Option<&mut Tree>, to: &[u8]) -> Result<Renamed> {
        if !usable(from) || !usable(to) {
            return Ok(Renamed::No);
        }
        let ((from_dir, from_name), (to_dir, to_name)) = (split(from), split(to));
        let Some(a) = self.dir(from_dir, false)? else { return Ok(Renamed::No) };
        let stat = |dir: &OwnedFd, name: &[u8]| -> Result<Option<(Sig, u32)>> { Ok(found(statat(dir, name, AtFlags::SYMLINK_NOFOLLOW))?.filter(regular).map(|s| (sig(&s), s.st_mode))) };
        // Before any folder is made for it.
        let Some((before, mode)) = stat(&a, from_name)? else { return Ok(Renamed::No) };
        let into = |tree: &mut Tree| -> Result<Renamed> {
            let Some(b) = tree.dir(to_dir, true)? else { return Ok(Renamed::No) };
            match renameat_with(&a, from_name, &b, to_name, RenameFlags::NOREPLACE) {
                Ok(()) => tree.dirs.insert(to_dir.to_vec()),
                Err(Errno::EXIST | Errno::NOENT) => return Ok(Renamed::No),
                Err(e) => return Err(e.into()),
            };
            // It has moved, whatever became of it since. If somebody just made it a program, or no program, only that shows it.
            Ok(Renamed::Yes(before, stat(&b, to_name).unwrap_or(None).filter(|s| s.1 == mode).map(|s| s.0)))
        };
        let within = other.is_none();
        let mut other = other;
        let moved = match &mut other {
            Some(tree) => into(tree)?,
            None => into(self)?,
        };
        if matches!(moved, Renamed::Yes(..)) {
            self.dirs.insert(from_dir.to_vec());
            // Also one that an earlier run wrote and nobody flushed: that is not known here.
            self.files.remove(from);
            let tree = if within { self } else { other.unwrap() };
            tree.files.insert(to.to_vec());
        }
        Ok(moved)
    }

    /// Everything written, moved or removed since the last time.
    pub fn flush(&mut self) -> Result<()> {
        let (files, dirs) = (std::mem::take(&mut self.files), std::mem::take(&mut self.dirs));
        if files.len() + dirs.len() > 64 {
            return Ok(syncfs(&self.top)?);
        }
        match self.flush_these(&files, &dirs) {
            // One of them cannot be opened now, but the whole disk can be flushed without that.
            Err(e) if e.one_file => Ok(syncfs(&self.top)?),
            r => r,
        }
    }
    fn flush_these(&mut self, files: &BTreeSet<Vec<u8>>, dirs: &BTreeSet<Vec<u8>>) -> Result<()> {
        for path in files {
            if let Some(file) = self.read(path)?.filter(|f| f.link.is_none()) {
                fsync(&file.file)?
            }
        }
        for path in dirs {
            if let Some(dir) = self.dir(path, false)? {
                fsync(&dir)?
            }
        }
        Ok(())
    }

    /// `flush` did it.
    pub fn flush_disk(&mut self) -> Result<()> {
        Ok(())
    }
    /// ext4 keeps what was flushed once (measured, `tools/powercut`).
    pub fn harden(&mut self, _: u32) -> Result<()> {
        Ok(())
    }

    /// Every ordinary file below `path` that is not ignored, in no order. Folders that `skip` names are left out.
    pub fn list(&mut self, path: &[u8], skip: impl Fn(&[u8]) -> bool) -> Result<Vec<Vec<u8>>> {
        let mut out = vec![];
        let mut left = vec![path.to_vec()];
        while let Some(at) = left.pop() {
            let dir = match self.dir(&at, false) {
                Ok(Some(dir)) => dir,
                Ok(None) => continue,
                Err(e) if e.elsewhere && at == path => continue,
                Err(e) if e.one_file => {
                    self.unread.insert(at); // also another disk, so that somebody knows that it is not synced
                    continue;
                }
                Err(e) => return Err(e),
            };
            let entries = match Dir::read_from(&dir) {
                // It can be listed, but not entered.
                Err(Errno::ACCESS | Errno::PERM) => {
                    self.unread.insert(at);
                    continue;
                }
                entries => entries?,
            };
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name().to_bytes();
                if name == b"." || name == b".." || ignored(name) {
                    continue;
                }
                let full = if at.is_empty() { name.to_vec() } else { [&at[..], b"/", name].concat() };
                let kind = match entry.file_type() {
                    FileType::Unknown => found(statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW))?.map_or(FileType::Unknown, |s| FileType::from_raw_mode(s.st_mode)),
                    kind => kind,
                };
                match kind {
                    FileType::Directory if skip(&full) => {}
                    FileType::Directory => left.push(full),
                    FileType::RegularFile | FileType::Symlink => out.push(full),
                    _ => {} // devices and the like
                }
            }
        }
        Ok(out)
    }
}

/// A file as it was when it was opened, whatever its name is now.
pub struct Open {
    file: File,
    /// Where it leads, if it is a link.
    link: Option<Vec<u8>>,
}
pub enum Lease<'a> {
    /// Until this is dropped, whoever opens the file for writing has to wait, at most 45 s.
    Held(Held<'a>),
    /// A program has it open for writing, or mapped.
    Refused,
    /// A link, or the file belongs to somebody else, or the file system has no leases.
    Unknown,
}
pub struct Held<'a>(&'a Open);
impl Open {
    pub fn sig(&self) -> Result<Sig> {
        Ok(sig(&fstat(&self.file)?))
    }
    pub fn kind(&self) -> Result<Kind> {
        Ok(match self.link {
            Some(_) => Kind::Link,
            None if fstat(&self.file)?.st_mode & 0o100 != 0 => Kind::Program,
            None => Kind::File,
        })
    }
    pub fn some(&self, bytes: &mut [u8], at: u64) -> std::io::Result<usize> {
        use os::system::FileExt;
        match &self.link {
            Some(to) => {
                let rest = to.get(at as usize..).unwrap_or_default();
                let n = rest.len().min(bytes.len());
                bytes[..n].copy_from_slice(&rest[..n]);
                Ok(n)
            }
            None => self.file.read_at(bytes, at),
        }
    }
    pub fn lease(&self) -> Result<Lease<'_>> {
        if self.link.is_some() {
            return Ok(Lease::Unknown); // cannot be written into
        }
        match self.set(libc::F_RDLCK) {
            Ok(()) => Ok(Lease::Held(Held(self))),
            Err(e) => match e.raw_os_error() {
                Some(libc::EAGAIN) => Ok(Lease::Refused),
                Some(libc::EACCES | libc::EPERM | libc::EINVAL | libc::EOPNOTSUPP) => Ok(Lease::Unknown),
                _ => Err(e.into()),
            },
        }
    }
    fn set(&self, lease: i32) -> std::io::Result<()> {
        match os::set_lease(self.file.as_raw_fd(), libc::F_SETLEASE, lease) {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        }
    }
}
impl Held<'_> {
    /// Nobody is waiting to write, so nobody can have written.
    pub fn undisturbed(&self) -> bool {
        os::set_lease(self.0.file.as_raw_fd(), libc::F_GETLEASE, 0) == libc::F_RDLCK
    }
}
impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self.0.set(libc::F_UNLCK);
    }
}
/// When a program wants to write to a file with a lease, whoever holds it gets a signal, which would end the program.
pub fn prepare_program() {
    // SAFETY: no handler is run.
    unsafe { libc::signal(libc::SIGIO, libc::SIG_IGN) };
}

/// The file system's own time: that of a file which was changed just now.
pub struct Clock {
    file: File,
    last: std::cell::Cell<i64>,
}
impl Clock {
    /// Two minutes. By then the system has written a file to the disk by itself.
    pub const LONG: i64 = 120_000_000_000;
    pub fn new(at: &std::path::Path) -> Result<Self> {
        Ok(Clock { file: File::create(at)?, last: 0.into() })
    }
    pub fn now(&self) -> Result<i64> {
        let now = Timespec { tv_sec: 0, tv_nsec: UTIME_NOW };
        futimens(&self.file, &Timestamps { last_access: now, last_modification: now })?;
        self.last.set(sig(&fstat(&self.file)?).changed);
        Ok(self.last.get())
    }
    /// A file that is changed from now on gets another time than this. Asks the file system only if the last answer does
    /// not say so already. A time far in the future comes from an archive, or the clock was wrong.
    pub fn apart(&self, time: i64) -> Result<bool> {
        Ok(time < self.last.get() || {
            let now = self.now()?;
            time < now || time > now + Self::LONG
        })
    }
    /// Two changes never get the same time, if somebody looked in between: Linux 6.13 and later.
    pub fn fine(&self) -> Result<bool> {
        let mut last = 0;
        for _ in 0..20 {
            let now = self.now()?;
            if now <= last {
                return Ok(false);
            }
            last = now
        }
        Ok(true)
    }
}

pub fn absolute(at: &std::path::Path) -> Result<PathBuf> {
    Ok(os::fs::canonicalize(at)?)
}

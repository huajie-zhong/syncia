//! Files and folders by name, without ever following a link out of the synced folder.
use crate::Result;
use rustix::{
    fd::{AsFd, OwnedFd},
    fs::*,
    io::Errno,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{collections::BTreeSet, fmt, os::fd::AsRawFd, path::PathBuf, sync::Arc};
use syncia_core::{Hash, Sig};

/// A whole file in memory. Its hash is always computed here, never taken from outside.
#[derive(Clone)]
pub struct Body {
    bytes: Arc<[u8]>,
    hash: Hash,
}
impl Body {
    pub fn new(bytes: Vec<u8>) -> Self {
        let hash = Hash(*blake3::hash(&bytes).as_bytes());
        Body { bytes: bytes.into(), hash }
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
impl syncia_core::Body for Body {
    fn hash(&self) -> Hash {
        self.hash
    }
}
impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}, {} bytes", self.hash, self.bytes.len())
    }
}
impl Serialize for Body {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_bytes(&self.bytes)
    }
}
impl<'de> Deserialize<'de> for Body {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Bytes;
        impl serde::de::Visitor<'_> for Bytes {
            type Value = Body;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("the bytes of a file")
            }
            fn visit_bytes<E>(self, bytes: &[u8]) -> std::result::Result<Body, E> {
                Ok(Body::new(bytes.to_vec()))
            }
        }
        d.deserialize_bytes(Bytes)
    }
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
    FileType::from_raw_mode(s.st_mode) == FileType::RegularFile
}

/// A folder that everything below it is reached from, one name at a time.
pub struct Tree {
    top: OwnedFd,
    /// Written, and folders that got or lost a name, since the last flush.
    files: BTreeSet<Vec<u8>>,
    dirs: BTreeSet<Vec<u8>>,
}
const DIR: OFlags = OFlags::DIRECTORY.union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

fn split(path: &[u8]) -> (&[u8], &[u8]) {
    match path.iter().rposition(|&b| b == b'/') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => (&[], path),
    }
}

impl Tree {
    pub fn open(at: &std::path::Path) -> Result<Self> {
        Ok(Tree { top: open(at, OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?, files: BTreeSet::new(), dirs: BTreeSet::new() })
    }
    pub fn device(&self) -> Result<u64> {
        Ok(fstat(&self.top)?.st_dev)
    }
    /// `make`: missing folders are made. `None`: there is no such folder, or a file has the name of one.
    fn dir(&mut self, path: &[u8], make: bool) -> Result<Option<OwnedFd>> {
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
                None => return Ok(None),
            }
            done += name.len() + (done > 0) as usize
        }
        Ok(Some(dir))
    }
    pub fn stat(&mut self, path: &[u8]) -> Result<Option<Sig>> {
        let (dir, name) = split(path);
        let Some(dir) = self.dir(dir, false)? else { return Ok(None) };
        Ok(found(statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW))?.filter(regular).map(|s| sig(&s)))
    }
    pub fn read(&mut self, path: &[u8]) -> Result<Option<Open>> {
        let (dir, name) = split(path);
        let Some(dir) = self.dir(dir, false)? else { return Ok(None) };
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let Some(file) = found(openat(&dir, name, flags, Mode::empty()))? else { return Ok(None) };
        Ok(regular(&fstat(&file)?).then_some(Open(file.into())))
    }
    /// A new file, in the place of any that is there. Only for Syncia's own names.
    pub fn write(&mut self, path: &[u8], bytes: &[u8]) -> Result<()> {
        use std::io::Write;
        let (folder, name) = split(path);
        let Some(dir) = self.dir(folder, true)? else { return Err(Errno::NOTDIR.into()) };
        found(unlinkat(&dir, name, AtFlags::empty()))?;
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let mut file: std::fs::File = openat(&dir, name, flags, Mode::from_raw_mode(0o666))?.into();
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
        self.write(&new, bytes)?;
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
            Err(Errno::NOTEMPTY | Errno::EXIST | Errno::NOENT) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    /// Into another tree, or within this one. `false`: the target exists, or the source does not.
    pub fn rename(&mut self, from: &[u8], other: Option<&mut Tree>, to: &[u8]) -> Result<bool> {
        let ((from_dir, from_name), (to_dir, to_name)) = (split(from), split(to));
        let Some(a) = self.dir(from_dir, false)? else { return Ok(false) };
        if !found(statat(&a, from_name, AtFlags::SYMLINK_NOFOLLOW))?.is_some_and(|s| regular(&s)) {
            return Ok(false); // before any folder is made for it
        }
        let into = |tree: &mut Tree| -> Result<bool> {
            let Some(b) = tree.dir(to_dir, true)? else { return Ok(false) };
            match renameat_with(&a, from_name, &b, to_name, RenameFlags::NOREPLACE) {
                Ok(()) => tree.dirs.insert(to_dir.to_vec()),
                Err(Errno::EXIST | Errno::NOENT) => return Ok(false),
                Err(e) => return Err(e.into()),
            };
            Ok(true)
        };
        let within = other.is_none();
        let mut other = other;
        let moved = match &mut other {
            Some(tree) => into(tree)?,
            None => into(self)?,
        };
        if moved {
            self.dirs.insert(from_dir.to_vec());
            if self.files.remove(from) {
                let tree = if within { self } else { other.unwrap() };
                tree.files.insert(to.to_vec());
            }
        }
        Ok(moved)
    }

    /// Everything written, moved or removed since the last time.
    pub fn flush(&mut self) -> Result<()> {
        let (files, dirs) = (std::mem::take(&mut self.files), std::mem::take(&mut self.dirs));
        if files.len() + dirs.len() > 64 {
            return Ok(syncfs(&self.top)?);
        }
        for path in &files {
            if let Some(file) = self.read(path)? {
                fsync(&file.0)?
            }
        }
        for path in &dirs {
            if let Some(dir) = self.dir(path, false)? {
                fsync(&dir)?
            }
        }
        Ok(())
    }

    /// Every ordinary file below `path`, in no order.
    pub fn list(&mut self, path: &[u8]) -> Result<Vec<Vec<u8>>> {
        let mut out = vec![];
        let mut left = vec![path.to_vec()];
        while let Some(path) = left.pop() {
            let Some(dir) = self.dir(&path, false)? else { continue };
            for entry in Dir::read_from(&dir)? {
                let entry = entry?;
                let name = entry.file_name().to_bytes();
                if name == b"." || name == b".." {
                    continue;
                }
                let full = if path.is_empty() { name.to_vec() } else { [&path[..], b"/", name].concat() };
                let kind = match entry.file_type() {
                    FileType::Unknown => found(statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW))?.map_or(FileType::Unknown, |s| FileType::from_raw_mode(s.st_mode)),
                    kind => kind,
                };
                match kind {
                    FileType::Directory => left.push(full),
                    FileType::RegularFile => out.push(full),
                    _ => {} // links and devices: not yet
                }
            }
        }
        Ok(out)
    }
}

/// A file as it was when it was opened, whatever its name is now.
pub struct Open(std::fs::File);
pub enum Lease<'a> {
    /// Until this is dropped, whoever opens the file for writing has to wait, at most 45 s.
    Held(Held<'a>),
    /// A program has it open for writing, or mapped.
    Refused,
    /// The file belongs to somebody else, or the file system has no leases.
    Unknown,
}
pub struct Held<'a>(&'a Open);
impl Open {
    pub fn sig(&self) -> Result<Sig> {
        Ok(sig(&fstat(self.0.as_fd())?))
    }
    pub fn read(&self) -> Result<Vec<u8>> {
        use std::os::unix::fs::FileExt;
        let mut bytes = vec![0; self.sig()?.size as usize + 1];
        let mut done = 0;
        loop {
            match self.0.read_at(&mut bytes[done..], done as u64)? {
                0 => break,
                n => done += n,
            }
            if done == bytes.len() {
                bytes.resize(done * 2, 0)
            }
        }
        bytes.truncate(done);
        Ok(bytes)
    }
    pub fn lease(&self) -> Result<Lease<'_>> {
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
        // SAFETY: only changes the lease of a file that is open.
        match unsafe { libc::fcntl(self.0.as_raw_fd(), libc::F_SETLEASE, lease) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        }
    }
}
impl Held<'_> {
    /// Nobody is waiting to write, so nobody can have written.
    pub fn undisturbed(&self) -> bool {
        // SAFETY: only asks.
        unsafe { libc::fcntl(self.0 .0.as_raw_fd(), libc::F_GETLEASE) == libc::F_RDLCK }
    }
}
impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self.0.set(libc::F_UNLCK);
    }
}
/// A program that wants to write sends this signal to whoever holds the lease; by default it ends the program.
pub fn ignore_lease_signal() {
    // SAFETY: no handler is run.
    unsafe { libc::signal(libc::SIGIO, libc::SIG_IGN) };
}

/// The file system's own time: that of a file which was changed just now.
pub struct Clock(std::fs::File);
impl Clock {
    pub fn new(at: &std::path::Path) -> Result<Self> {
        Ok(Clock(std::fs::File::create(at)?))
    }
    pub fn now(&self) -> Result<i64> {
        let now = Timespec { tv_sec: 0, tv_nsec: UTIME_NOW };
        futimens(&self.0, &Timestamps { last_access: now, last_modification: now })?;
        Ok(sig(&fstat(&self.0)?).changed)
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
    Ok(std::fs::canonicalize(at)?)
}

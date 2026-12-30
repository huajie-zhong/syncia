//! Linux: every folder on the way is opened by itself and must not be a link.
use super::{split, usable, Kind, Renamed};
use crate::{ignore::ignored, os::{self, fs::File, rustix::{
    fd::{AsRawFd, OwnedFd},
    fs::*,
    io::Errno,
}}, Error, Result};
use std::{collections::BTreeSet, path::PathBuf};
use syncia_core::Sig;
#[cfg(verus_keep_ghost)]
use {proof::*, vstd::prelude::*};

/// What the proof says and believes. Only there when it is checked: `verify/proof/check.sh`.
#[cfg(verus_keep_ghost)]
#[path = "../../../verify/proof/files.rs"]
pub(super) mod proof;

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

fn no_folder() -> Error {
    Errno::NOTDIR.into()
}
fn new_name(path: &[u8]) -> Vec<u8> {
    [path, b".new"].concat()
}
/// Right after a rename. It has moved, whatever became of it since. If somebody just made it a program, or no program, only
/// `mode` shows it.
fn after(dir: &OwnedFd, name: &[u8], mode: u32) -> Option<Sig> {
    look(dir, name).unwrap_or(None).filter(|x| x.1 == mode).map(|x| x.0)
}
fn device(dir: &OwnedFd) -> Result<u64> {
    Ok(fstat(dir)?.st_dev)
}
/// An ordinary file or a link, and its access rights.
fn look(dir: &OwnedFd, name: &[u8]) -> Result<Option<(Sig, u32)>> {
    Ok(found(statat(dir, name, AtFlags::SYMLINK_NOFOLLOW))?.filter(regular).map(|s| (sig(&s), s.st_mode)))
}
/// Where the name that starts there ends.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires start <= path@.len(),
    ensures start <= end <= path@.len(), end == path@.len() || path@[end as int] == 47, forall|i: int| start <= i < end ==> path@[i] != 47))]
fn end_of_name(path: &[u8], start: usize) -> usize {
    let mut end = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= end <= path@.len(), forall|i: int| start <= i < end ==> path@[i] != 47,
        decreases path@.len() - end))]
    while end < path.len() && path[end] != b'/' {
        end += 1
    }
    end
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

/// A folder, and every call that changes something below it. What is said here about these calls is all that the proof
/// (`verify/proof/files.rs`) believes about the disk.
struct Disk(OwnedFd);
enum Entered {
    Folder(OwnedFd),
    Missing,
    /// A file or a link has its name.
    Other,
}
const DIR: OFlags = OFlags::DIRECTORY.union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

impl Disk {
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures r matches Ok(d) ==> at(d) == here()))]
    fn top(&self) -> Result<OwnedFd> {
        Ok(self.0.try_clone()?)
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures entered(self, dir, name, r)))]
    fn enter(&self, dir: &OwnedFd, name: &[u8]) -> Result<Entered> {
        match openat(dir, name, DIR, Mode::empty()) {
            Ok(dir) => Ok(Entered::Folder(dir)),
            Err(Errno::NOENT) => Ok(Entered::Missing),
            Err(Errno::NOTDIR | Errno::LOOP) => Ok(Entered::Other),
            Err(e) => Err(e.into()),
        }
    }
    /// `false`: something has that name already.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures made(old(self), final(self), dir, r)))]
    fn make_dir(&mut self, dir: &OwnedFd, name: &[u8]) -> Result<bool> {
        match mkdirat(dir, name, Mode::from_raw_mode(0o777)) {
            Ok(()) => Ok(true),
            Err(Errno::EXIST) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    /// In the place of any file that is there. After an error it may be there in part.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures wrote(old(self), final(self), dir, name)))]
    fn write(&mut self, dir: &OwnedFd, name: &[u8], bytes: &[u8], mode: u32) -> Result<()> {
        use std::io::Write;
        // Not removed first: if it ends in between, a damaged new file would look like one that has left its slot.
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut file: File = openat(dir, name, flags, Mode::from_raw_mode(mode))?.into();
        Ok(file.write_all(bytes)?)
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures linked(old(self), final(self), dir, name)))]
    fn link(&mut self, dir: &OwnedFd, name: &[u8], to: &[u8]) -> Result<()> {
        Ok(symlinkat(to, dir, name)?)
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures removed(old(self), final(self), dir, name, r is Ok)))]
    fn unlink(&mut self, dir: &OwnedFd, name: &[u8]) -> Result<()> {
        found(unlinkat(dir, name, AtFlags::empty())).map(drop)
    }
    /// `false`: it is not empty, or no folder.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures removed_dir(old(self), final(self), dir, name, r)))]
    fn unlink_dir(&mut self, dir: &OwnedFd, name: &[u8]) -> Result<bool> {
        match unlinkat(dir, name, AtFlags::REMOVEDIR) {
            Ok(()) => Ok(true),
            // A file or a link can have its name by now.
            Err(Errno::NOTEMPTY | Errno::EXIST | Errno::NOENT | Errno::NOTDIR) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    /// `false`: the target exists, or the source does not.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures renamed(old(self), final(self), old(self), final(self), dir, name, to_dir, to_name, true, r)))]
    fn rename(&mut self, dir: &OwnedFd, name: &[u8], to_dir: &OwnedFd, to_name: &[u8]) -> Result<bool> {
        rename(dir, name, to_dir, to_name)
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures renamed(old(self), final(self), old(other), final(other), dir, name, to_dir, to_name, false, r)))]
    fn rename_into(&mut self, other: &mut Disk, dir: &OwnedFd, name: &[u8], to_dir: &OwnedFd, to_name: &[u8]) -> Result<bool> {
        let _ = other;
        rename(dir, name, to_dir, to_name)
    }
    /// Over any file that is there.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures replaced(old(self), final(self), dir, name, to, r is Ok)))]
    fn replace(&mut self, dir: &OwnedFd, name: &[u8], to: &[u8]) -> Result<()> {
        Ok(renameat(dir, name, dir, to)?)
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures changed(old(self), final(self), file)))]
    fn set_mode(&mut self, file: &Open, mode: u32) -> Result<()> {
        Ok(fchmod(&file.file, Mode::from_raw_mode(mode))?)
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures flushed_file(old(self), final(self), file, r is Ok)))]
    fn flush_file(&mut self, file: &Open) -> Result<()> {
        Ok(fsync(&file.file)?)
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures flushed_dir(old(self), final(self), dir, r is Ok)))]
    fn flush_dir(&mut self, dir: &OwnedFd) -> Result<()> {
        Ok(fsync(dir)?)
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures flushed_all(old(self), final(self), r is Ok)))]
    fn flush_all(&mut self) -> Result<()> {
        Ok(syncfs(&self.0)?)
    }
}
fn rename(dir: &OwnedFd, name: &[u8], to_dir: &OwnedFd, to_name: &[u8]) -> Result<bool> {
    match renameat_with(dir, name, to_dir, to_name, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(true),
        Err(Errno::EXIST | Errno::NOENT) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// A set of names.
#[derive(Default)]
struct Names(BTreeSet<Vec<u8>>);
impl Names {
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(ensures names(*final(self)) == names(*old(self)).insert(name@)))]
    fn add(&mut self, name: &[u8]) {
        self.0.insert(name.to_vec());
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(ensures names(*final(self)) == names(*old(self)).remove(name@)))]
    fn drop(&mut self, name: &[u8]) {
        self.0.remove(name);
    }
    /// All of them. Then it is empty.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(all => ensures taken(*old(self), *final(self), all)))]
    fn take(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.0).into_iter().collect()
    }
}

/// A folder that everything below it is reached from, one name at a time.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Tree {
    disk: Disk,
    device: u64,
    /// Written, and folders that got or lost a name, since the last flush.
    files: Names,
    dirs: Names,
    /// Folders that `list` could not look into.
    pub unread: BTreeSet<Vec<u8>>,
}

impl Tree {
    pub fn open(at: &std::path::Path) -> Result<Self> {
        let top = open(at, OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        Ok(Tree { device: fstat(&top)?.st_dev, disk: Disk(top), files: Names::default(), dirs: Names::default(), unread: BTreeSet::new() })
    }
    /// Two names that differ only in case are two files here.
    pub fn twin(&self, _: &[u8]) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
        Ok(None)
    }
    pub fn recase(&mut self, _: &[u8], _: &[u8]) -> Result<bool> {
        Ok(false)
    }
    /// The next `flush` includes this file, and its name.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        requires listed(old(self)),
        ensures listed(final(self)), also_listed(old(self), final(self), path@)))]
    pub fn also(&mut self, path: &[u8]) {
        self.files.add(path);
        let mut end = path.len();
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant end <= path@.len(), listed(self), self.disk == old(self).disk, names(self.files) == names(old(self).files).insert(path@),
                forall|d: Seq<u8>| names(old(self).dirs).contains(d) ==> names(self.dirs).contains(d),
                forall|k: int| end <= k <= path@.len() && above(#[trigger] path@.take(k), path@) ==> names(self.dirs).contains(path@.take(k)),
            decreases end))]
        while end > 0 {
            end -= 1;
            if end == 0 || path[end] == b'/' {
                self.dirs.add(&path[..end])
            }
        }
    }
    /// Of this folder and no later one, even if that gets its number.
    pub fn id(&self) -> Result<Vec<u8>> {
        let s = statx(&self.disk.0, "", AtFlags::EMPTY_PATH, StatxFlags::INO | StatxFlags::BTIME)?;
        Ok([s.stx_ino.to_le_bytes(), s.stx_btime.tv_sec.to_le_bytes(), (s.stx_btime.tv_nsec as u64).to_le_bytes()].concat())
    }
    pub fn device(&self) -> Result<u64> {
        Ok(fstat(&self.disk.0)?.st_dev)
    }
    /// `make`: missing folders are made. `None`: there is no such folder, or a file has the name of one. An error if the
    /// name is a link that leads out of this tree, or if another disk is there: what was in it is not gone.
    #[cfg_attr(verus_keep_ghost, verus_spec(r =>
        requires make ==> listed(old(self)),
        ensures make ==> listed(final(self)), names(final(self).files) == names(old(self).files), names(old(self).dirs).subset_of(names(final(self).dirs)),
            below(final(self).disk).loose == below(old(self).disk).loose, below(final(self).disk).used == below(old(self).disk).used,
            !make ==> *final(self) == *old(self),
            r matches Ok(Some(d)) ==> at(d) == path@ && (path@.len() == 0 || !refused(path@)),
            r matches Ok(None) ==> !make ==> !below(final(self).disk).moved.contains(path@) || path@.len() > 0 && refused(path@)))]
    fn dir(&mut self, path: &[u8], make: bool) -> Result<Option<OwnedFd>> {
        if !path.is_empty() && !usable(path) {
            return Ok(None);
        }
        let mut dir = self.disk.top()?;
        let mut done = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant done <= path@.len(), path@.len() == 0 || !refused(path@), done == 0 || done == path@.len() || path@[done as int] == 47,
                at(dir) == path@.take(done as int), make ==> listed(self), !make ==> *self == *old(self),
                names(self.files) == names(old(self).files), names(old(self).dirs).subset_of(names(self.dirs)),
                below(self.disk).loose == below(old(self).disk).loose, below(self.disk).used == below(old(self).disk).used,
            decreases path@.len() - done))]
        while done < path.len() {
            #[cfg(verus_keep_ghost)]
            proof! { good(path@); }
            let start = if done == 0 { 0 } else { done + 1 };
            let end = end_of_name(path, start);
            let name = &path[start..end];
            #[cfg(verus_keep_ghost)]
            proof! { step(path@, done as int, start as int, end as int); }
            let next = match self.disk.enter(&dir, name)? {
                Entered::Missing if make => {
                    if self.disk.make_dir(&dir, name)? {
                        self.dirs.add(&path[..done])
                    }
                    self.disk.enter(&dir, name)?
                }
                next => next,
            };
            match next {
                Entered::Folder(next) => dir = next,
                _ if leaves(&dir, name, &path[..done])? => return Err(Error::elsewhere()),
                _ => return Ok(None),
            }
            if device(&dir)? != self.device {
                return Err(Error::elsewhere());
            }
            done = end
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
        Ok(look(&dir, name)?.map(|x| x.0))
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures read_as(old(self), final(self), path@, r)))]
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
    #[cfg_attr(verus_keep_ghost, verus_spec(requires listed(old(self)), ensures listed(final(self))))]
    pub fn set_kind(&mut self, path: &[u8], kind: Kind, mode: Option<u32>) -> Result<()> {
        let Some(file) = self.read(path)? else { return Ok(()) };
        if file.is_link() {
            return Ok(());
        }
        let now = file.mode()?;
        let base = mode.unwrap_or(now) & !0o111;
        // Whoever may read a program may run it.
        let new = if kind == Kind::Program { base | (base & 0o444) >> 2 } else { base };
        if new != now {
            self.files.add(path);
            self.disk.set_mode(&file, new)?
        }
        Ok(())
    }
    /// A new file, in the place of any that is there. Only for Syncia's own names.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => requires listed(old(self)), ensures listed(final(self)), r is Ok ==> !refused(path@)))]
    pub fn write(&mut self, path: &[u8], bytes: &[u8], kind: Kind) -> Result<()> {
        if !usable(path) {
            return Err(no_folder());
        }
        let (folder, name) = split(path);
        let Some(dir) = self.dir(folder, true)? else { return Err(no_folder()) };
        self.dirs.add(folder);
        if matches!(kind, Kind::Link) {
            self.disk.unlink(&dir, name)?;
            return self.disk.link(&dir, name, bytes);
        }
        self.files.add(path);
        self.disk.write(&dir, name, bytes, if matches!(kind, Kind::Program) { 0o777 } else { 0o666 })
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(requires listed(old(self)), ensures listed(final(self))))]
    pub fn remove(&mut self, path: &[u8]) -> Result<()> {
        if !usable(path) {
            return Ok(());
        }
        let (folder, name) = split(path);
        let Some(dir) = self.dir(folder, false)? else { return Ok(()) };
        self.dirs.add(folder);
        self.disk.unlink(&dir, name)?;
        self.files.drop(path);
        Ok(())
    }
    /// In the place of any file that is there. Only for Syncia's own names.
    #[cfg_attr(verus_keep_ghost, verus_spec(requires listed(old(self)), ensures listed(final(self))))]
    pub fn replace(&mut self, path: &[u8], bytes: &[u8]) -> Result<()> {
        let new = new_name(path);
        self.write(&new, bytes, Kind::File)?;
        if !usable(path) {
            return Err(no_folder());
        }
        let ((folder, name), (_new_folder, new_name)) = (split(path), split(&new));
        #[cfg(verus_keep_ghost)]
        proof! { same_folder(path@, folder@, name@, new@, _new_folder@, new_name@); }
        if let Some(dir) = self.dir(folder, false)? {
            self.files.add(path);
            self.dirs.add(folder);
            self.disk.replace(&dir, new_name, name)?;
            self.files.drop(&new)
        }
        Ok(())
    }
    /// Only if the folder is empty.
    #[cfg_attr(verus_keep_ghost, verus_spec(requires listed(old(self)), ensures listed(final(self))))]
    pub fn remove_dir(&mut self, path: &[u8]) -> Result<()> {
        if !usable(path) {
            return Ok(());
        }
        let (folder, name) = split(path);
        let Some(dir) = self.dir(folder, false)? else { return Ok(()) };
        if self.disk.unlink_dir(&dir, name)? {
            self.dirs.drop(path);
            self.dirs.add(folder)
        }
        Ok(())
    }
    /// Into another tree, or within this one.
    #[cfg_attr(verus_keep_ghost, verus_spec(r =>
        requires listed(old(self)), other matches Some(tree) ==> listed(tree),
        ensures listed(final(self)), other matches Some(tree) ==> listed(final(tree))))]
    pub fn rename(&mut self, from: &[u8], other: Option<&mut Tree>, to: &[u8]) -> Result<Renamed> {
        if !usable(from) || !usable(to) {
            return Ok(Renamed::No);
        }
        let ((from_dir, from_name), (to_dir, to_name)) = (split(from), split(to));
        let Some(a) = self.dir(from_dir, false)? else { return Ok(Renamed::No) };
        // Before any folder is made for it.
        let Some((before, mode)) = look(&a, from_name)? else { return Ok(Renamed::No) };
        let b = match other {
            None => {
                let Some(b) = self.dir(to_dir, true)? else { return Ok(Renamed::No) };
                if !self.disk.rename(&a, from_name, &b, to_name)? {
                    return Ok(Renamed::No);
                }
                self.files.drop(from);
                // Also one that an earlier run wrote and nobody flushed: that is not known here.
                self.files.add(to);
                self.dirs.add(to_dir);
                b
            }
            Some(tree) => {
                let Some(b) = tree.dir(to_dir, true)? else { return Ok(Renamed::No) };
                if !self.disk.rename_into(&mut tree.disk, &a, from_name, &b, to_name)? {
                    return Ok(Renamed::No);
                }
                self.files.drop(from);
                tree.files.add(to);
                tree.dirs.add(to_dir);
                b
            }
        };
        self.dirs.add(from_dir);
        Ok(Renamed::Yes(before, after(&b, to_name, mode)))
    }

    /// Everything written, moved or removed since the last time.
    #[cfg_attr(verus_keep_ghost, verus_spec(r =>
        requires listed(old(self)),
        ensures r is Ok ==> listed(final(self)) && flushed(old(self), final(self))))]
    pub fn flush(&mut self) -> Result<()> {
        let (files, dirs) = (self.files.take(), self.dirs.take());
        if files.len() > 64 || dirs.len() > 64 - files.len() {
            return self.disk.flush_all();
        }
        match self.flush_these(&files, &dirs) {
            // One of them cannot be opened now, but the whole disk can be flushed without that.
            Err(e) if e.one_file => self.disk.flush_all(),
            r => r,
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(r =>
        requires listed_in(old(self).disk, set_of(files@), set_of(dirs@)), names(old(self).files).is_empty(), names(old(self).dirs).is_empty(),
        ensures only_flushed(old(self).disk, final(self).disk), names(final(self).files).is_empty(), names(final(self).dirs).is_empty(),
            r is Ok ==> safe(final(self).disk, set_of(files@), set_of(dirs@))))]
    fn flush_these(&mut self, files: &Vec<Vec<u8>>, dirs: &Vec<Vec<u8>>) -> Result<()> {
        #[cfg_attr(verus_keep_ghost, verus_spec(iter => invariant
            names(self.files).is_empty(), names(self.dirs).is_empty(), only_flushed(old(self).disk, self.disk),
            forall|i: int| 0 <= i < iter.index() ==> !below(self.disk).loose.contains(#[trigger] files@[i]@) || refused(files@[i]@)))]
        for path in files {
            if let Some(file) = self.read(path)? {
                if !file.is_link() {
                    self.disk.flush_file(&file)?
                }
            }
        }
        #[cfg_attr(verus_keep_ghost, verus_spec(iter => invariant
            names(self.files).is_empty(), names(self.dirs).is_empty(), only_flushed(old(self).disk, self.disk),
            forall|i: int| 0 <= i < files@.len() ==> !below(self.disk).loose.contains(#[trigger] files@[i]@) || refused(files@[i]@),
            forall|i: int| 0 <= i < iter.index() ==> !below(self.disk).moved.contains(#[trigger] dirs@[i]@) || dirs@[i]@.len() > 0 && refused(dirs@[i]@)))]
        for path in dirs {
            if let Some(dir) = self.dir(path, false)? {
                self.disk.flush_dir(&dir)?
            }
        }
        #[cfg(verus_keep_ghost)]
        proof! { in_list(files@); in_list(dirs@); }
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
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures r == is_link(*self)))]
    fn is_link(&self) -> bool {
        self.link.is_some()
    }
    fn mode(&self) -> Result<u32> {
        Ok(fstat(&self.file)?.st_mode & 0o7777)
    }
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

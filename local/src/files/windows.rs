//! Windows: every file is opened, and its full name then says whether that is the file that was meant. This finds
//! links, short names (`PROGRA~1`) and names that differ only in case.
use super::{split, usable, Kind, Names, Renamed};
use crate::{
    ignore::ignored,
    os::{
        self,
        fs::{self, File, OpenOptions},
        system::*,
        thread,
        time::{Duration, Instant},
        windows_sys::{
            Wdk::Storage::FileSystem::NtFlushBuffersFileEx,
            Win32::{Foundation::*, Storage::FileSystem::*, System::IO::IO_STATUS_BLOCK},
        },
    },
    Error, Result,
};
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
};
use syncia_core::Sig;
#[cfg(verus_keep_ghost)]
use {super::paths::*, proof::*, vstd::prelude::*};

/// What the proof says and believes. Only there when it is checked: `verify/proof/verus.sh`.
#[cfg(verus_keep_ghost)]
#[path = "../../../verify/proof/windows.rs"]
pub(super) mod proof;

/// Write the file's data and its part of the journal, but do not empty the disk's own cache (ntifs.h).
const FLUSH_FLAGS_NO_SYNC: u32 = 2;
const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
/// How long a scanner or an indexer may hold a file before that counts as in use.
const PATIENCE: Duration = Duration::from_millis(400);

/// Windows would refuse these, or take them for something else.
pub fn possible(name: &[u8]) -> bool {
    let Ok(name) = std::str::from_utf8(name) else { return false };
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(stem.chars().skip(3).collect::<Vec<_>>()[..], ['0'..='9' | '¹' | '²' | '³']);
    !device && !name.ends_with(['.', ' ']) && !name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
}
/// Another one after every start of the system.
pub fn boot() -> Result<Vec<u8>> {
    Ok(os::boot()?)
}
/// NTFS keeps the names in its journal, which is flushed with any file.
pub fn flush_dir(_: &Path) -> Result<()> {
    Ok(())
}
pub fn prepare_program() {}
/// With the prefix `\\?\`, so that long names work.
pub fn absolute(at: &Path) -> Result<PathBuf> {
    Ok(fs::canonicalize(at)?)
}

fn code(e: &io::Error) -> u32 {
    e.raw_os_error().unwrap_or(0) as u32
}
fn missing(e: &io::Error) -> bool {
    matches!(code(e), ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_DIRECTORY | ERROR_INVALID_NAME)
}
/// Somebody has it open or owns it, or it is just being deleted.
pub fn only_this(e: &io::Error) -> bool {
    // The last two: a link that cannot be followed.
    matches!(code(e), ERROR_CANT_ACCESS_FILE | ERROR_CANT_RESOLVE_FILENAME | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_ACCESS_DENIED | ERROR_DELETE_PENDING | ERROR_USER_MAPPED_FILE)
}
trait Held {
    fn held(&self) -> bool;
}
impl Held for io::Error {
    fn held(&self) -> bool {
        only_this(self)
    }
}
impl Held for Error {
    fn held(&self) -> bool {
        self.one_file && !self.elsewhere
    }
}
/// Tries again for a while if somebody holds the file.
fn patiently<T, E: Held>(patience: Duration, mut f: impl FnMut() -> std::result::Result<T, E>) -> std::result::Result<T, E> {
    let start = Instant::now();
    loop {
        match f() {
            Err(e) if e.held() && start.elapsed() < patience => thread::sleep(Duration::from_millis(3)),
            other => return other,
        }
    }
}
fn done(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
fn info<T>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> io::Result<T> {
    // SAFETY: T is the structure that belongs to the class, and any bytes are valid for it.
    unsafe {
        let mut out: T = std::mem::zeroed();
        done(GetFileInformationByHandleEx(file.as_raw_handle(), class, &mut out as *mut T as _, size_of::<T>() as u32))?;
        Ok(out)
    }
}
fn sig(file: &File) -> io::Result<Sig> {
    let times: FILE_BASIC_INFO = info(file, FileBasicInfo)?;
    let size: FILE_STANDARD_INFO = info(file, FileStandardInfo)?;
    let id: FILE_ID_INFO = info(file, FileIdInfo)?;
    let id = u64::from_le_bytes(id.FileId.Identifier[..8].try_into().unwrap());
    Ok(Sig { size: size.EndOfFile as u64, modified: times.LastWriteTime, changed: times.ChangeTime, file: id })
}
/// Its name now, without links in it.
fn name_of(file: &File) -> io::Result<Vec<u16>> {
    let mut name = vec![0; 600];
    loop {
        // SAFETY: the length is that of the buffer.
        let n = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), name.as_mut_ptr(), name.len() as u32, FILE_NAME_NORMALIZED | VOLUME_NAME_DOS) } as usize;
        match n {
            0 => return Err(io::Error::last_os_error()),
            n if n < name.len() => {
                name.truncate(n);
                return Ok(name);
            }
            n => name.resize(n + 1, 0),
        }
    }
}
fn wide(at: &Path) -> Vec<u16> {
    at.as_os_str().encode_wide().collect()
}

/// A folder, and every call that changes something below it. What is said here about these calls is all that the proof
/// (`verify/proof/windows.rs`) believes about the disk. The paths are usable.
struct Disk {
    top: PathBuf,
    handle: File,
}
impl Disk {
    /// Only for a usable path.
    fn full(&self, path: &[u8]) -> PathBuf {
        let mut at = self.top.clone();
        if !path.is_empty() {
            at.push(String::from_utf8_lossy(path).replace('/', "\\"))
        }
        at
    }
    /// A file, or a folder with `true`. `None`: there is nothing with exactly this name. An error if the name, or that of
    /// a folder above it, leads somewhere else: what was there is not gone.
    fn entry(&self, path: &[u8], access: u32, share: u32) -> Result<Option<(File, bool)>> {
        if !usable(path) {
            return Ok(None);
        }
        let at = self.full(path);
        let small = |name: &[u16]| String::from_utf16_lossy(name).to_lowercase();
        for _ in 0..3 {
            let file = OpenOptions::new().access_mode(access).share_mode(share).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(&at);
            match file.and_then(|file| Ok((name_of(&file)?, info::<FILE_ATTRIBUTE_TAG_INFO>(&file, FileAttributeTagInfo)?.FileAttributes, file))) {
                Ok((_, kind, _)) if kind & FILE_ATTRIBUTE_REPARSE_POINT != 0 => return Err(Error::elsewhere()), // also what OneDrive keeps
                Ok((name, kind, file)) if name == wide(&at) => return Ok(Some((file, kind & FILE_ATTRIBUTE_DIRECTORY != 0))),
                Ok((name, ..)) if path.contains(&b'~') || small(&name) == small(&wide(&at)) => return Ok(None), // a short name, or another case
                Ok(_) => {} // a link on the way, or it was replaced or moved right after it was opened
                Err(e) if missing(&e) => {
                    let above = split(path).0;
                    if !above.is_empty() {
                        self.entry(above, FILE_READ_ATTRIBUTES, SHARE_ALL)?; // only the error counts
                    }
                    return Ok(None);
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(Error::elsewhere())
    }
    fn file(&self, path: &[u8], access: u32, share: u32) -> Result<Option<File>> {
        Ok(self.entry(path, access, share)?.filter(|x| !x.1).map(|x| x.0))
    }
    /// Makes the folders that are missing. `false`: something else has the name of one.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures named(old(self), final(self))))]
    fn make(&mut self, path: &[u8]) -> Result<bool> {
        if path.is_empty() {
            return Ok(true);
        }
        if !usable(path) {
            return Ok(false);
        }
        let at = self.full(path);
        let folder = |at: &Path| fs::symlink_metadata(at).map(|m| m.is_dir());
        if !matches!(folder(&at), Ok(true)) {
            if !self.make(split(path).0)? {
                return Ok(false);
            }
            match patiently(PATIENCE, || fs::create_dir(&at)) {
                Err(e) if code(&e) != ERROR_ALREADY_EXISTS => return Err(e.into()),
                _ => {}
            }
        }
        Ok(self.entry(path, FILE_READ_ATTRIBUTES, SHARE_ALL)?.is_some_and(|x| x.1)) // it may just be deleted
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures wrote(old(self), final(self), path@)))]
    fn write(&mut self, path: &[u8], bytes: &[u8]) -> Result<()> {
        use io::Write;
        let at = self.full(path);
        // Not removed first: if it ends in between, a damaged new file would look like one that has left its slot.
        let mut file = patiently(PATIENCE, || File::create(&at))?;
        Ok(file.write_all(bytes)?)
    }
    /// Over any file that is there.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures replaced(old(self), final(self), from@, to@, r is Ok)))]
    fn replace(&mut self, from: &[u8], to: &[u8]) -> Result<()> {
        let (a, b) = (self.full(from), self.full(to));
        Ok(patiently(PATIENCE, || fs::rename(&a, &b))?)
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures removed(old(self), final(self), path@, r is Ok)))]
    fn unlink(&mut self, path: &[u8]) -> Result<()> {
        let at = self.full(path);
        match patiently(PATIENCE * 5, || fs::remove_file(&at)) {
            Err(e) if !missing(&e) => Err(e.into()),
            _ => Ok(()),
        }
    }
    /// If somebody looks into it just now, or it is not empty, it stays.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures named(old(self), final(self))))]
    fn unlink_dir(&mut self, path: &[u8]) -> Result<()> {
        match fs::remove_dir(self.full(path)) {
            Err(e) if !missing(&e) && !only_this(&e) && code(&e) != ERROR_DIR_NOT_EMPTY => Err(e.into()),
            _ => Ok(()),
        }
    }
    /// `false`: it is no folder, or not now.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures recased(old(self), final(self), from@, to@, r)))]
    fn recase(&mut self, from: &[u8], to: &[u8]) -> bool {
        let (a, b) = (self.full(from), self.full(to));
        fs::symlink_metadata(&a).is_ok_and(|m| m.is_dir()) && move_to(&wide(&a), &wide(&b)).is_ok()
    }
    /// `false`: the target exists, or the source does not.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures renamed(old(self), final(self), old(self), final(self), from@, to@, true, r)))]
    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<bool> {
        rename(&self.full(from), &self.full(to))
    }
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures renamed(old(self), final(self), old(other), final(other), from@, to@, false, r)))]
    fn rename_into(&mut self, other: &mut Disk, from: &[u8], to: &[u8]) -> Result<bool> {
        rename(&self.full(from), &other.full(to))
    }
    /// `None`: there is no such file. An error about this file alone: a program has it open and allows no writing, or
    /// nobody may write into it.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures opened(old(self), final(self), path@, r)))]
    fn open_to_flush(&mut self, path: &[u8]) -> Result<Option<File>> {
        self.file(path, FILE_WRITE_DATA | FILE_READ_ATTRIBUTES, SHARE_ALL)
    }
    /// It is still in the disk's own cache.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures flushed_file(old(self), final(self), file, r is Ok)))]
    fn flush_file(&mut self, file: &File) -> Result<()> {
        let mut status: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
        // SAFETY: the handle is open, and there are no parameters for this flag.
        let r = unsafe { NtFlushBuffersFileEx(file.as_raw_handle(), FLUSH_FLAGS_NO_SYNC, std::ptr::null(), 0, &mut status) };
        if r < 0 { Err(Error::new(format!("flushing failed: {r:#x}"))) } else { Ok(()) }
    }
    /// The disk's cache, and the journal with every name on this disk.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures emptied(old(self), final(self), r is Ok)))]
    fn empty_cache(&mut self) -> Result<()> {
        use io::Write;
        let mut file = File::create(self.full(b"flushed"))?;
        file.write_all(b"x")?;
        Ok(file.sync_all()?)
    }
    /// The same for another folder on this disk.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures emptied(old(self), final(self), r is Ok), emptied(old(other), final(other), r is Ok)))]
    fn empty_cache_of(&mut self, other: &mut Disk) -> Result<()> {
        let _ = other;
        self.empty_cache()
    }
    /// Fills a page of the journal with the names of a file that nobody needs.
    #[cfg_attr(verus_keep_ghost, verus_verify(external_body), verus_spec(r => ensures named(old(self), final(self))))]
    fn pad(&mut self, pads: u32) -> Result<()> {
        let mut from = self.full(b"pad.0");
        fs::write(&from, b"x")?;
        for i in 1..=pads {
            let to = self.full(format!("pad.{i}").as_bytes());
            patiently(PATIENCE * 5, || fs::rename(&from, &to))?;
            from = to
        }
        Ok(())
    }
}
fn rename(from: &Path, to: &Path) -> Result<bool> {
    let (from, to) = (wide(from), wide(to));
    match patiently(PATIENCE, || move_to(&from, &to)) {
        Ok(()) => Ok(true),
        Err(e) if matches!(code(&e), ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS) || missing(&e) => Ok(false),
        // A file has the name of the folder by now.
        Err(e) if code(&e) == ERROR_INVALID_PARAMETER => Err(Error { one_file: true, ..e.into() }),
        Err(e) => Err(e.into()),
    }
}
fn no_folder() -> Error {
    Error::new("a file has the name of a folder")
}
/// No branch can have a name with two dots.
fn new_name(path: &[u8]) -> Vec<u8> {
    [path, b"..new"].concat()
}
fn busy(e: Error) -> Result<Renamed> {
    if e.one_file { Ok(Renamed::Busy) } else { Err(e) }
}

/// A folder that everything below it is reached from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Tree {
    disk: Disk,
    /// Written or moved since the last flush.
    files: Names,
    /// Folders that `list` could not look into.
    pub unread: BTreeSet<Vec<u8>>,
}

impl Tree {
    pub fn open(at: &Path) -> Result<Self> {
        let handle = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).share_mode(SHARE_ALL).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(at)?;
        let top = PathBuf::from(<std::ffi::OsString as OsStringExt>::from_wide(&name_of(&handle)?));
        Ok(Tree { disk: Disk { top, handle }, files: Names::default(), unread: BTreeSet::new() })
    }
    /// The next `flush` includes this file.
    #[cfg_attr(verus_keep_ghost, verus_spec(requires listed(old(self)), ensures listed(final(self)), also_listed(old(self), final(self), path@)))]
    pub fn also(&mut self, path: &[u8]) {
        self.files.add(path);
    }
    /// Of this folder on this disk, and no later one: NTFS counts how often a number was used.
    pub fn id(&self) -> Result<Vec<u8>> {
        let id: FILE_ID_INFO = info(&self.disk.handle, FileIdInfo)?;
        Ok([&id.VolumeSerialNumber.to_le_bytes()[..], &id.FileId.Identifier].concat())
    }
    pub fn device(&self) -> Result<u64> {
        let id: FILE_ID_INFO = info(&self.disk.handle, FileIdInfo)?;
        Ok(id.VolumeSerialNumber)
    }

    /// A file or folder is in the way because its name differs only in case: its name, and how it would have to be.
    pub fn twin(&self, path: &[u8]) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
        let mut top = path;
        while !top.is_empty() {
            let at = self.disk.full(top);
            let file = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).share_mode(SHARE_ALL).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(&at);
            let name = match file.and_then(|f| name_of(&f)) {
                Err(e) if missing(&e) => {
                    top = split(top).0;
                    continue;
                }
                name => String::from_utf16_lossy(&name?),
            };
            let below = String::from_utf16_lossy(&wide(&self.disk.top)).len() + 1;
            let Some(there) = name.get(below..).map(|n| n.replace('\\', "/")) else { return Ok(None) };
            let wanted = String::from_utf8_lossy(top);
            let mut end = (0, 0);
            for (a, b) in there.split('/').zip(wanted.split('/')) {
                end = (end.0 + a.len(), end.1 + b.len());
                if a != b {
                    let same = a.to_lowercase() == b.to_lowercase();
                    return Ok(same.then(|| (there[..end.0].into(), wanted[..end.1].into())));
                }
                end = (end.0 + 1, end.1 + 1)
            }
            return Ok(None);
        }
        Ok(None)
    }
    /// Only the case of a folder's name changes. `false`: it is no folder, or not now.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => requires listed(old(self)), ensures r is Ok ==> listed(final(self))))]
    pub fn recase(&mut self, from: &[u8], to: &[u8]) -> Result<bool> {
        if !usable(to) {
            return Ok(false);
        }
        self.flush()?; // it goes by the names that the files had
        #[cfg(verus_keep_ghost)]
        proof_decl! { let ghost before = self.disk; }
        let done = self.disk.recase(from, to);
        #[cfg(verus_keep_ghost)]
        proof! { if done { recased_well(before, self.disk, from@, to@) } }
        Ok(done)
    }
    pub fn is_folder(&mut self, path: &[u8]) -> Result<bool> {
        Ok(self.disk.entry(path, FILE_READ_ATTRIBUTES, SHARE_ALL)?.is_some_and(|e| e.1))
    }
    pub fn stat(&mut self, path: &[u8]) -> Result<Option<Sig>> {
        self.before(path)
    }
    pub fn read(&mut self, path: &[u8]) -> Result<Option<Open>> {
        let file = patiently(PATIENCE, || self.disk.file(path, GENERIC_READ, SHARE_ALL))?;
        Ok(file.map(|file| Open { file, at: self.disk.full(path) }))
    }
    /// Links need rights that most people on Windows do not have.
    pub fn holds(path: &[u8], kind: Kind) -> bool {
        usable(path) && kind != Kind::Link
    }
    /// A new file, in the place of any that is there. Only for Syncia's own names.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => requires listed(old(self)), ensures listed(final(self)), r is Ok ==> !refused(path@)))]
    pub fn write(&mut self, path: &[u8], bytes: &[u8], _: Kind) -> Result<()> {
        if !usable(path) || !self.disk.make(split(path).0)? {
            return Err(no_folder());
        }
        self.files.add(path);
        self.disk.write(path, bytes)
    }
    /// In the place of any file that is there. Only for Syncia's own names.
    #[cfg_attr(verus_keep_ghost, verus_spec(requires listed(old(self)), ensures listed(final(self))))]
    pub fn replace(&mut self, path: &[u8], bytes: &[u8]) -> Result<()> {
        let new = new_name(path);
        self.write(&new, bytes, Kind::File)?;
        if !usable(path) {
            return Err(no_folder());
        }
        self.files.add(path);
        self.disk.replace(&new, path)?;
        self.files.drop(&new);
        Ok(())
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(requires listed(old(self)), ensures listed(final(self))))]
    pub fn remove(&mut self, path: &[u8]) -> Result<()> {
        if !usable(path) {
            return Ok(());
        }
        self.disk.unlink(path)?;
        self.files.drop(path);
        Ok(())
    }
    pub fn set_kind(&mut self, _: &[u8], _: Kind, _: Option<u32>) -> Result<()> {
        Ok(())
    }
    pub fn mode(&mut self, _: &[u8]) -> Result<Option<u32>> {
        Ok(None)
    }
    /// Only if the folder is empty.
    #[cfg_attr(verus_keep_ghost, verus_spec(requires listed(old(self)), ensures listed(final(self))))]
    pub fn remove_dir(&mut self, path: &[u8]) -> Result<()> {
        self.disk.unlink_dir(path)
    }
    /// Into another tree, or within this one. It goes by the name, so a file that somebody moves away in this moment is
    /// not fetched back.
    #[cfg_attr(verus_keep_ghost, verus_spec(r =>
        requires listed(old(self)), other matches Some(tree) ==> listed(tree),
        ensures listed(final(self)), other matches Some(tree) ==> listed(final(tree))))]
    pub fn rename(&mut self, from: &[u8], other: Option<&mut Tree>, to: &[u8]) -> Result<Renamed> {
        let before = match self.before(from) {
            Ok(Some(sig)) => sig,
            Ok(None) => return Ok(Renamed::No),
            Err(e) => return busy(e),
        };
        if !usable(to) {
            return Ok(Renamed::No);
        }
        // It has moved, whatever became of it since.
        let after = match other {
            None => {
                if !self.disk.make(split(to).0)? {
                    return self.no(to);
                }
                match self.disk.rename(from, to) {
                    Ok(true) => {}
                    Ok(false) => return self.no(to),
                    Err(e) => return busy(e),
                }
                self.files.drop(from);
                self.files.add(to);
                self.after(to)
            }
            Some(tree) => {
                if !tree.disk.make(split(to).0)? {
                    return tree.no(to);
                }
                match self.disk.rename_into(&mut tree.disk, from, to) {
                    Ok(true) => {}
                    Ok(false) => return tree.no(to),
                    Err(e) => return busy(e),
                }
                self.files.drop(from);
                tree.files.add(to);
                tree.after(to)
            }
        };
        Ok(Renamed::Yes(before, after))
    }
    fn before(&self, path: &[u8]) -> Result<Option<Sig>> {
        let file = patiently(PATIENCE, || self.disk.file(path, FILE_READ_ATTRIBUTES, SHARE_ALL))?;
        Ok(file.map(|f| sig(&f)).transpose()?)
    }
    fn after(&self, path: &[u8]) -> Option<Sig> {
        self.before(path).unwrap_or(None)
    }
    /// Another case is in the way: until that name is gone, which is often only a moment.
    fn no(&self, to: &[u8]) -> Result<Renamed> {
        Ok(if self.twin(to)?.is_some() { Renamed::Busy } else { Renamed::No })
    }

    /// Everything written or moved since the last time. It leaves the disk's own cache with `flush_disk`.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => requires listed(old(self)), ensures r is Ok ==> listed(final(self)) && nothing_listed(final(self)) && written_out(old(self), final(self))))]
    pub fn flush(&mut self) -> Result<()> {
        let files = self.files.take();
        #[cfg_attr(verus_keep_ghost, verus_spec(iter => invariant
            names(self.files).is_empty(), only_flushed(old(self).disk, self.disk),
            forall|i: int| 0 <= i < iter.index() ==> done_with(self.disk, #[trigger] files@[i]@)))]
        for path in &files {
            match self.disk.open_to_flush(path) {
                Ok(Some(file)) => self.disk.flush_file(&file)?,
                Ok(None) => {}
                // Its name is in the journal anyway, and Windows writes what is in it by itself.
                Err(e) if e.one_file => {}
                Err(e) => return Err(e),
            }
        }
        #[cfg(verus_keep_ghost)]
        proof! { in_list(files@); }
        Ok(())
    }
    /// Also flushes the journal, and with it every name in both folders. Only in Syncia's own folder.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r is Ok ==> lasts(old(self), final(self)) && lasts(old(other), final(other))))]
    pub fn flush_disk(&mut self, other: &mut Tree) -> Result<()> {
        self.disk.empty_cache_of(&mut other.disk)
    }
    /// The newest page of the journal can be torn by a power cut although it was flushed. After this it holds nothing
    /// that matters (measured, `tools/powercut`). Only in Syncia's own folder.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r is Ok ==> lasts(old(self), final(self))))]
    pub fn harden(&mut self, pads: u32) -> Result<()> {
        self.disk.pad(pads)?;
        self.disk.empty_cache()
    }

    /// Every ordinary file below `path` that is not ignored, in no order. Folders that `skip` names are left out.
    pub fn list(&mut self, path: &[u8], skip: impl Fn(&[u8]) -> bool) -> Result<Vec<Vec<u8>>> {
        self.list_all(path, skip, ignored)
    }
    /// The same, and `not` says which names are left out.
    pub fn list_all(&mut self, path: &[u8], skip: impl Fn(&[u8]) -> bool, not: fn(&[u8]) -> bool) -> Result<Vec<Vec<u8>>> {
        let mut out = vec![];
        if !path.is_empty() {
            match self.disk.entry(path, FILE_READ_ATTRIBUTES, SHARE_ALL) {
                Ok(Some((_, true))) => {}
                Err(e) if e.held() => {
                    self.unread.insert(path.into());
                    return Ok(out);
                }
                Err(e) if !e.one_file => return Err(e),
                _ => return Ok(out), // a file, a link, or gone
            }
        }
        let mut left = vec![path.to_vec()];
        while let Some(path) = left.pop() {
            let entries = match fs::read_dir(self.disk.full(&path)) {
                Ok(entries) => entries,
                Err(e) if missing(&e) => continue,
                Err(e) if only_this(&e) => {
                    self.unread.insert(path);
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            for entry in entries {
                let entry = entry?;
                let (name, kind) = (entry.file_name(), entry.file_type()?);
                let Some(name) = name.to_str().filter(|n| possible(n.as_bytes()) && !not(n.as_bytes())) else { continue };
                let full = if path.is_empty() { name.as_bytes().to_vec() } else { [&path[..], b"/", name.as_bytes()].concat() };
                if kind.is_dir() {
                    if !skip(&full) {
                        left.push(full)
                    }
                } else if kind.is_file() {
                    out.push(full)
                }
            }
        }
        Ok(out)
    }
}

/// Refuses if the target exists.
fn move_to(from: &[u16], to: &[u16]) -> io::Result<()> {
    let end = |name: &[u16]| [name, &[0]].concat();
    // SAFETY: both names end with a zero.
    done(unsafe { MoveFileExW(end(from).as_ptr(), end(to).as_ptr(), 0) })
}

/// A file as it was when it was opened, whatever its name is now.
pub struct Open {
    file: File,
    at: PathBuf,
}
pub enum Lease {
    /// Until this is dropped, nobody can open the file for writing.
    Held(Kept),
    /// A program has it open for writing, or mapped.
    Refused,
}
pub struct Kept(#[allow(dead_code)] File);
impl Open {
    pub fn sig(&self) -> Result<Sig> {
        Ok(sig(&self.file)?)
    }
    pub fn kind(&self) -> Result<Kind> {
        Ok(Kind::File)
    }
    pub fn some(&self, bytes: &mut [u8], at: u64) -> std::io::Result<usize> {
        self.file.seek_read(bytes, at)
    }
    pub fn lease(&self) -> Result<Lease> {
        match OpenOptions::new().access_mode(GENERIC_READ).share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE).open(&self.at) {
            Ok(file) if sig(&file)?.file == self.sig()?.file => Ok(Lease::Held(Kept(file))),
            Ok(_) => Ok(Lease::Refused),
            Err(e) if only_this(&e) || missing(&e) => Ok(Lease::Refused),
            Err(e) => Err(e.into()),
        }
    }
}
impl Kept {
    pub fn undisturbed(&self) -> bool {
        true
    }
}

/// The file system's own time: that of a file which was made just now.
pub struct Clock {
    at: PathBuf,
    last: std::cell::Cell<i64>,
}
impl Clock {
    /// Two minutes. By then the system has written a file to the disk by itself.
    pub const LONG: i64 = 1_200_000_000;
    pub fn new(at: &Path) -> Result<Self> {
        Ok(Clock { at: at.into(), last: 0.into() })
    }
    pub fn now(&self) -> Result<i64> {
        patiently(PATIENCE, || fs::write(&self.at, b"x"))?;
        let file = patiently(PATIENCE, || OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).share_mode(SHARE_ALL).open(&self.at))?;
        self.last.set(sig(&file)?.changed);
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
    /// Four of ten writes on NTFS had the same time as the write before.
    pub fn fine(&self) -> Result<bool> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        for good in ["a", "a b.txt", ".git", "console", "COMPANY", "com", "com10", "nul_", "ä€😀"] {
            assert!(super::possible(good.as_bytes()), "{good}")
        }
        for bad in ["a:b", "a\\b", "x.", "x ", "NUL", "nul.txt", "Com1", "lpt9.log", "a?", "a\u{1}", "CON .txt"] {
            assert!(!super::possible(bad.as_bytes()), "{bad}")
        }
    }
}

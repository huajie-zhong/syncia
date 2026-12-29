//! Windows: every file is opened, and its full name then says whether that is the file that was meant. This finds
//! links, short names (`PROGRA~1`) and names that differ only in case.
use super::{split, usable, Kind, Renamed};
use crate::{ignore::ignored, Error, Result};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use syncia_core::Sig;
use windows_sys::{
    Wdk::Storage::FileSystem::NtFlushBuffersFileEx,
    Win32::{Foundation::*, Storage::FileSystem::*, System::IO::IO_STATUS_BLOCK},
};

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
/// Another one after every start of the system: the counter that Windows shows to every program (KUSER_SHARED_DATA).
pub fn boot() -> Result<Vec<u8>> {
    // SAFETY: this page is mapped at the same address in every process, readable, and the field is there since Windows 10.
    let boot = unsafe { std::ptr::read_volatile(0x7FFE_02C4 as *const u32) };
    Ok(boot.to_le_bytes().to_vec())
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
    matches!(code(e), ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_DIRECTORY | ERROR_INVALID_NAME | ERROR_CANT_ACCESS_FILE)
}
/// Somebody has it open or owns it, or it is just being deleted.
pub fn only_this(e: &io::Error) -> bool {
    matches!(code(e), ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_ACCESS_DENIED | ERROR_DELETE_PENDING | ERROR_USER_MAPPED_FILE)
}
/// Tries again for a while if somebody holds the file.
fn patiently<T>(patience: Duration, mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let start = Instant::now();
    loop {
        match f() {
            Err(e) if only_this(&e) && start.elapsed() < patience => std::thread::sleep(Duration::from_millis(3)),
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
fn regular(file: &File) -> io::Result<bool> {
    let tag: FILE_ATTRIBUTE_TAG_INFO = info(file, FileAttributeTagInfo)?;
    // Files that OneDrive keeps elsewhere have a tag too, and are not ordinary either.
    Ok(tag.FileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) == 0)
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

/// A folder that everything below it is reached from.
pub struct Tree {
    top: PathBuf,
    handle: File,
    /// Written or moved since the last flush.
    files: BTreeSet<Vec<u8>>,
    /// Folders that `list` could not look into.
    pub unread: BTreeSet<Vec<u8>>,
}

impl Tree {
    pub fn open(at: &Path) -> Result<Self> {
        let handle = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).share_mode(SHARE_ALL).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(at)?;
        let top = PathBuf::from(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&name_of(&handle)?));
        Ok(Tree { top, handle, files: BTreeSet::new(), unread: BTreeSet::new() })
    }
    /// Of this folder and no later one: NTFS counts how often a number was used.
    pub fn id(&self) -> Result<Vec<u8>> {
        let id: FILE_ID_INFO = info(&self.handle, FileIdInfo)?;
        Ok(id.FileId.Identifier.to_vec())
    }
    pub fn device(&self) -> Result<u64> {
        let id: FILE_ID_INFO = info(&self.handle, FileIdInfo)?;
        Ok(id.VolumeSerialNumber)
    }
    /// Only for a usable path.
    fn full(&self, path: &[u8]) -> PathBuf {
        let mut at = self.top.clone();
        if !path.is_empty() {
            at.push(String::from_utf8_lossy(path).replace('/', "\\"))
        }
        at
    }
    /// `None`: there is no ordinary file with exactly this name.
    fn file(&self, path: &[u8], access: u32, share: u32) -> io::Result<Option<File>> {
        if !usable(path) {
            return Ok(None);
        }
        let at = self.full(path);
        match OpenOptions::new().access_mode(access).share_mode(share).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(&at) {
            Ok(file) => Ok((regular(&file)? && name_of(&file)? == wide(&at)).then_some(file)),
            Err(e) if missing(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Makes the folders that are missing. `false`: something else has the name of one.
    fn make(&self, path: &[u8]) -> Result<bool> {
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
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
                _ => {}
            }
        }
        if !folder(&at)? {
            return Ok(false);
        }
        let dir = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).share_mode(SHARE_ALL).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(&at)?;
        Ok(name_of(&dir)? == wide(&at))
    }

    pub fn stat(&mut self, path: &[u8]) -> Result<Option<Sig>> {
        let file = patiently(PATIENCE, || self.file(path, FILE_READ_ATTRIBUTES, SHARE_ALL))?;
        Ok(file.map(|f| sig(&f)).transpose()?)
    }
    pub fn read(&mut self, path: &[u8]) -> Result<Option<Open>> {
        let file = patiently(PATIENCE, || self.file(path, GENERIC_READ, SHARE_ALL))?;
        Ok(file.map(|file| Open { file, at: self.full(path) }))
    }
    /// Links need rights that most people on Windows do not have.
    pub fn holds(path: &[u8], kind: Kind) -> bool {
        usable(path) && kind != Kind::Link
    }
    /// A new file, in the place of any that is there. Only for Syncia's own names.
    pub fn write(&mut self, path: &[u8], bytes: &[u8], _: Kind) -> Result<()> {
        use io::Write;
        if !self.make(split(path).0)? {
            return Err(Error::new("a file has the name of a folder"));
        }
        self.remove(path)?;
        let at = self.full(path);
        let mut file = patiently(PATIENCE, || File::create_new(&at))?;
        file.write_all(bytes)?;
        self.files.insert(path.to_vec());
        Ok(())
    }
    /// In the place of any file that is there. Only for Syncia's own names.
    pub fn replace(&mut self, path: &[u8], bytes: &[u8]) -> Result<()> {
        let new = [path, b".new"].concat();
        self.write(&new, bytes, Kind::File)?;
        let (a, b) = (self.full(&new), self.full(path));
        patiently(PATIENCE, || fs::rename(&a, &b))?;
        self.files.remove(&new);
        self.files.insert(path.to_vec());
        Ok(())
    }
    pub fn remove(&mut self, path: &[u8]) -> Result<()> {
        if !usable(path) {
            return Ok(());
        }
        let at = self.full(path);
        match patiently(PATIENCE * 5, || fs::remove_file(&at)) {
            Err(e) if !missing(&e) => return Err(e.into()),
            _ => {}
        }
        self.files.remove(path);
        Ok(())
    }
    pub fn set_kind(&mut self, _: &[u8], _: Kind, _: Option<u32>) -> Result<()> {
        Ok(())
    }
    pub fn mode(&mut self, _: &[u8]) -> Result<Option<u32>> {
        Ok(None)
    }
    /// Only if the folder is empty. If somebody looks into it just now, it stays.
    pub fn remove_dir(&mut self, path: &[u8]) -> Result<()> {
        let at = self.full(path);
        match fs::remove_dir(&at) {
            Err(e) if !missing(&e) && !only_this(&e) && code(&e) != ERROR_DIR_NOT_EMPTY => Err(e.into()),
            _ => Ok(()),
        }
    }
    /// Into another tree, or within this one.
    pub fn rename(&mut self, from: &[u8], other: Option<&mut Tree>, to: &[u8]) -> Result<Renamed> {
        let busy = |e: io::Error| if only_this(&e) { Ok(Renamed::Busy) } else { Err(e.into()) };
        // From here on it is this file, whatever happens to the name.
        let file = match patiently(PATIENCE, || self.file(from, DELETE | FILE_READ_ATTRIBUTES, SHARE_ALL)) {
            Ok(Some(file)) => file,
            Ok(None) => return Ok(Renamed::No),
            Err(e) => return busy(e),
        };
        let before = sig(&file)?;
        let within = other.is_none();
        let mut other = other;
        {
            let tree = match &other {
                Some(tree) => &**tree,
                None => &*self,
            };
            if !usable(to) || !tree.make(split(to).0)? {
                return Ok(Renamed::No);
            }
            let target = wide(&tree.full(to));
            match patiently(PATIENCE, || move_to(&file, &target)) {
                Ok(()) => {}
                Err(e) if matches!(code(&e), ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS) || missing(&e) => return Ok(Renamed::No),
                Err(e) => return busy(e),
            }
        }
        self.files.remove(from);
        let tree = if within { self } else { other.as_mut().unwrap() };
        tree.files.insert(to.to_vec());
        Ok(Renamed::Yes(before, Some(sig(&file)?)))
    }

    /// Everything written or moved since the last time. It leaves the disk's own cache with `flush_disk`.
    pub fn flush(&mut self) -> Result<()> {
        for path in std::mem::take(&mut self.files) {
            // A program may have it open and allow no writing. Its name is in the journal anyway.
            let file = match self.file(&path, FILE_WRITE_DATA | FILE_READ_ATTRIBUTES, SHARE_ALL) {
                Ok(Some(file)) => file,
                Ok(None) => continue,
                Err(e) if only_this(&e) => continue,
                Err(e) => return Err(e.into()),
            };
            let mut status: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
            // SAFETY: the handle is open, and there are no parameters for this flag.
            let r = unsafe { NtFlushBuffersFileEx(file.as_raw_handle(), FLUSH_FLAGS_NO_SYNC, std::ptr::null(), 0, &mut status) };
            if r < 0 {
                return Err(Error::new(format!("flushing failed: {r:#x}")));
            }
        }
        Ok(())
    }
    /// Also flushes the journal, and with it every name. Only in Syncia's own folder.
    pub fn flush_disk(&mut self) -> Result<()> {
        use io::Write;
        let mut file = File::create(self.full(b"flushed"))?;
        file.write_all(b"x")?;
        Ok(file.sync_all()?)
    }
    /// The newest page of the journal can be torn by a power cut although it was flushed. After this it holds nothing
    /// that matters (measured, `tools/powercut`). Only in Syncia's own folder.
    pub fn harden(&mut self, pads: u32) -> Result<()> {
        let mut from = self.full(b"pad.0");
        fs::write(&from, b"x")?;
        for i in 1..=pads {
            let to = self.full(format!("pad.{i}").as_bytes());
            patiently(PATIENCE * 5, || fs::rename(&from, &to))?;
            from = to
        }
        self.flush_disk()
    }

    /// Every ordinary file below `path` that is not ignored, in no order. Folders that `skip` names are left out.
    pub fn list(&mut self, path: &[u8], skip: impl Fn(&[u8]) -> bool) -> Result<Vec<Vec<u8>>> {
        let mut out = vec![];
        let mut left = vec![path.to_vec()];
        while let Some(path) = left.pop() {
            let entries = match fs::read_dir(self.full(&path)) {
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
                let Some(name) = name.to_str().filter(|n| possible(n.as_bytes()) && !ignored(n.as_bytes())) else { continue };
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
fn move_to(file: &File, target: &[u16]) -> io::Result<()> {
    let bytes = target.len() * 2;
    let size = std::mem::offset_of!(FILE_RENAME_INFO, FileName) + bytes + 2;
    let mut buffer = vec![0u64; size.div_ceil(8)];
    let info = buffer.as_mut_ptr() as *mut FILE_RENAME_INFO;
    // SAFETY: the buffer is large enough for the structure and the name, and aligned for both.
    unsafe {
        (*info).FileNameLength = bytes as u32;
        let name = &raw mut (*info).FileName as *mut u16;
        std::ptr::copy_nonoverlapping(target.as_ptr(), name, target.len());
        done(SetFileInformationByHandle(file.as_raw_handle(), FileRenameInfo, info as _, size as u32))
    }
}

/// A file as it was when it was opened, whatever its name is now.
pub struct Open {
    file: File,
    at: PathBuf,
}
pub enum Lease {
    /// Until this is dropped, nobody can open the file for writing.
    Held(Held),
    /// A program has it open for writing, or mapped.
    Refused,
}
pub struct Held(#[allow(dead_code)] File);
impl Open {
    pub fn sig(&self) -> Result<Sig> {
        Ok(sig(&self.file)?)
    }
    pub fn kind(&self) -> Result<Kind> {
        Ok(Kind::File)
    }
    pub fn some(&self, bytes: &mut [u8], at: u64) -> std::io::Result<usize> {
        use std::os::windows::fs::FileExt;
        self.file.seek_read(bytes, at)
    }
    pub fn lease(&self) -> Result<Lease> {
        match OpenOptions::new().access_mode(GENERIC_READ).share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE).open(&self.at) {
            Ok(file) if sig(&file)?.file == self.sig()?.file => Ok(Lease::Held(Held(file))),
            Ok(_) => Ok(Lease::Refused),
            Err(e) if only_this(&e) || missing(&e) => Ok(Lease::Refused),
            Err(e) => Err(e.into()),
        }
    }
}
impl Held {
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
    pub fn new(at: &Path) -> Result<Self> {
        Ok(Clock { at: at.into(), last: 0.into() })
    }
    pub fn now(&self) -> Result<i64> {
        patiently(PATIENCE, || fs::write(&self.at, b"x"))?;
        let file = patiently(PATIENCE, || OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES).share_mode(SHARE_ALL).open(&self.at))?;
        self.last.set(sig(&file)?.changed);
        Ok(self.last.get())
    }
    /// It is later than `time`. Asks the file system only if the last answer does not say so already.
    pub fn after(&self, time: i64) -> Result<bool> {
        Ok(time < self.last.get() || time < self.now()?)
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

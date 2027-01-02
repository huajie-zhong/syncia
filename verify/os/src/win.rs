//! The calls of `windows-sys`, and of `std` on Windows, that `local/` makes there.
#![allow(non_snake_case)]
use crate::{kernel::{self, call, handle, me, Answer, Code, How, Report, Reports, What, DELETE, READ, WRITE}, posix::set_error, standard::{fs::{File, OpenOptions}, OwnedFd}};
use std::{ffi::{c_void, OsStr, OsString}, io};
use windows_sys::Win32::{Foundation::{ERROR_IO_INCOMPLETE, ERROR_NOTIFY_ENUM_DIR, ERROR_OPERATION_ABORTED, GENERIC_READ, HANDLE, NTSTATUS}, Storage::FileSystem as fs, System::IO::{IO_STATUS_BLOCK, OVERLAPPED}, };
use windows_sys::core::BOOL;

pub trait AsRawHandle { fn as_raw_handle(&self) -> HANDLE; }
impl AsRawHandle for File { fn as_raw_handle(&self) -> HANDLE { self.0.id as usize as HANDLE } }
impl AsRawHandle for OwnedHandle { fn as_raw_handle(&self) -> HANDLE { self.0.id as usize as HANDLE } }
pub trait FromRawHandle {
    /// # Safety
    /// None is needed.
    unsafe fn from_raw_handle(h: HANDLE) -> Self;
}
pub struct OwnedHandle(OwnedFd);
impl FromRawHandle for OwnedHandle { unsafe fn from_raw_handle(h: HANDLE) -> Self { OwnedHandle(OwnedFd { m: me(), id: id(h) }) } }
impl OwnedHandle { pub fn try_clone(&self) -> io::Result<Self> { Ok(OwnedHandle(OwnedFd { m: self.0.m, id: handle() })) } }
fn id(h: HANDLE) -> u32 { h as usize as u32 }

pub trait OpenOptionsExt { fn access_mode(&mut self, x: u32) -> &mut Self; fn share_mode(&mut self, x: u32) -> &mut Self; fn custom_flags(&mut self, x: u32) -> &mut Self; }
impl OpenOptionsExt for OpenOptions {
    fn access_mode(&mut self, x: u32) -> &mut Self {
        self.access = if x & (GENERIC_READ | fs::FILE_READ_DATA) != 0 { READ } else { 0 } | if x & fs::FILE_WRITE_DATA != 0 { WRITE } else { 0 } | if x & fs::DELETE != 0 { DELETE } else { 0 };
        self
    }
    fn share_mode(&mut self, x: u32) -> &mut Self { self.share = x as u8; self }
    fn custom_flags(&mut self, x: u32) -> &mut Self { (self.link, self.dirs) = (x & fs::FILE_FLAG_OPEN_REPARSE_POINT != 0, x & fs::FILE_FLAG_BACKUP_SEMANTICS != 0); self }
}
pub trait WindowsFileExt { fn seek_read(&self, bytes: &mut [u8], at: u64) -> io::Result<usize>; fn seek_write(&self, bytes: &[u8], at: u64) -> io::Result<usize>; }
impl WindowsFileExt for File {
    fn seek_read(&self, bytes: &mut [u8], at: u64) -> io::Result<usize> { self.read_from(bytes, at) }
    fn seek_write(&self, bytes: &[u8], at: u64) -> io::Result<usize> { self.write_to(bytes, at).map(|_| bytes.len()) }
}
pub trait OsStrExt { fn encode_wide(&self) -> std::vec::IntoIter<u16>; }
impl OsStrExt for OsStr { fn encode_wide(&self) -> std::vec::IntoIter<u16> { self.to_string_lossy().replace('/', "\\").encode_utf16().collect::<Vec<_>>().into_iter() } }
pub trait OsStringExt { fn from_wide(x: &[u16]) -> Self; }
impl OsStringExt for OsString { fn from_wide(x: &[u16]) -> Self { String::from_utf16_lossy(x).into() } }

fn ok(r: io::Result<()>) -> BOOL { match r { Ok(()) => 1, Err(e) => { set_error(&e); 0 } } }

/// # Safety
/// As on Windows: `out` is the structure of this class.
pub unsafe fn GetFileInformationByHandleEx(h: HANDLE, class: fs::FILE_INFO_BY_HANDLE_CLASS, out: *mut c_void, _: u32) -> BOOL {
    ok(call("info", |c, _| {
        let node = c.open.get(&id(h)).ok_or(Code::Broken)?.node;
        let n = c.node(node);
        match class {
            fs::FileBasicInfo => { let out = &mut *(out as *mut fs::FILE_BASIC_INFO); (out.LastWriteTime, out.ChangeTime) = (n.modified, n.changed) }
            fs::FileStandardInfo => (*(out as *mut fs::FILE_STANDARD_INFO)).EndOfFile = n.len as i64,
            fs::FileIdInfo => { let out = &mut *(out as *mut fs::FILE_ID_INFO); out.VolumeSerialNumber = n.device as u64; out.FileId.Identifier[..8].copy_from_slice(&node.to_le_bytes()) }
            _ => (*(out as *mut fs::FILE_ATTRIBUTE_TAG_INFO)).FileAttributes = match n.what { _ if n.away => fs::FILE_ATTRIBUTE_REPARSE_POINT, What::File(_) => 0x20, What::Dir(_) => fs::FILE_ATTRIBUTE_DIRECTORY, What::Link(_) => fs::FILE_ATTRIBUTE_REPARSE_POINT },
        }
        Ok(())
    }))
}
/// # Safety
/// The buffer has `len` units.
pub unsafe fn GetFinalPathNameByHandleW(h: HANDLE, out: *mut u16, len: u32, _: u32) -> u32 {
    let name = call("name", |c, _| { let n = c.open.get(&id(h)).ok_or(Code::Broken)?.node; Ok(c.path(n).unwrap_or_else(|| format!("/$Extend/$Deleted/{n:X}").into())) });
    match name {
        Err(e) => { set_error(&e); 0 }
        Ok(name) => {
            let units: Vec<u16> = std::path::Path::new(&format!(r"\\?\{}", crate::standard::shown(&name, true).display())).as_os_str().encode_wide().collect();
            if units.len() as u32 >= len { return units.len() as u32 + 1 }
            std::ptr::copy_nonoverlapping(units.as_ptr(), out, units.len());
            units.len() as u32
        }
    }
}
/// # Safety
/// Both names end with a zero.
pub unsafe fn MoveFileExW(from: *const u16, to: *const u16, _: u32) -> BOOL {
    let read = |at: *const u16| { let mut n = 0; while *at.add(n) != 0 { n += 1 } crate::standard::plain(std::path::Path::new(&String::from_utf16_lossy(std::slice::from_raw_parts(at, n)))) };
    let (from, to) = (read(from), read(to));
    ok(call("rename", |c, now| { if *crate::SYNCS { println!("        rename {:?} to {:?}", String::from_utf8_lossy(&from), String::from_utf8_lossy(&to)) } c.rename_paths(&from, &to, false, now) }))
}
/// # Safety
/// None is needed.
pub unsafe fn NtFlushBuffersFileEx(h: HANDLE, _: u32, _: *const c_void, _: u32, _: *mut IO_STATUS_BLOCK) -> NTSTATUS {
    if call("sync", |c, now| { let n = c.open.get(&id(h)).ok_or(Code::Broken)?.node; if *crate::SYNCS { println!("        sync {:?}", c.path(n).map(|p| String::from_utf8_lossy(&p).into_owned())) } c.flush(n, false, now); Ok(()) }).is_ok() { 0 } else { -1 }
}

/// # Safety
/// The buffer stays until the request has ended.
#[allow(clippy::too_many_arguments)]
pub unsafe fn ReadDirectoryChangesW(h: HANDLE, buffer: *mut c_void, bytes: u32, _: BOOL, _: u32, _: *mut u32, _: *mut OVERLAPPED, _: Option<unsafe extern "system" fn()>) -> BOOL {
    ok(call("watch", |c, _| {
        c.noted();
        let node = c.open.get(&id(h)).ok_or(Code::Broken)?.node;
        if c.path(node).is_none() { return Err(Code::Access) }
        let r = c.reports.entry(id(h)).or_insert_with(|| Reports { dirs: [(node, 0)].into(), ..Reports::default() });
        r.buffer = (buffer as usize, bytes as usize);
        // What is there already is answered at once.
        r.answer = if r.lost || !r.queue.is_empty() { Answer::Seen(std::mem::take(&mut r.queue)) } else { Answer::Open };
        Ok(())
    }))
}
/// # Safety
/// None is needed.
pub unsafe fn CancelIoEx(h: HANDLE, _: *const OVERLAPPED) -> BOOL {
    kernel::computer(me(), |c, _| if let (_, Some(r)) = (c.noted(), c.reports.get_mut(&id(h))) {
        r.answer = match std::mem::replace(&mut r.answer, Answer::Gone) { Answer::Open => Answer::Gone, Answer::Late(x) | Answer::Seen(x) => Answer::Seen(x), Answer::Gone => Answer::Gone }
    });
    1
}
/// # Safety
/// None is needed.
pub unsafe fn GetOverlappedResult(h: HANDLE, _: *const OVERLAPPED, n: *mut u32, _: BOOL) -> BOOL {
    let r = kernel::computer(me(), |c, _| {
        if c.off { return Err(5) }
        c.noted();
        let Some(r) = c.reports.get_mut(&id(h)) else { return Err(5) };
        // The folder itself is gone.
        match &r.answer {
            Answer::Open | Answer::Late(_) => Err(ERROR_IO_INCOMPLETE),
            Answer::Gone => Err(ERROR_OPERATION_ABORTED),
            Answer::Seen(all) => {
                if std::mem::take(&mut r.lost) { return Err(ERROR_NOTIFY_ENUM_DIR) }
                let words = encode(all);
                if words.len() * 4 > r.buffer.1 { return Err(ERROR_NOTIFY_ENUM_DIR) }
                // SAFETY: the program keeps the buffer until the request has ended.
                unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), r.buffer.0 as *mut u32, words.len()) }
                Ok(words.len() as u32 * 4)
            }
        }
    });
    match r { Ok(len) => { *n = len; 1 } Err(e) => { set_error(&io::Error::from_raw_os_error(e as i32)); 0 } }
}
/// FILE_NOTIFY_INFORMATION, one after the other.
fn encode(all: &[Report]) -> Vec<u32> {
    let mut out = vec![];
    for (i, r) in all.iter().enumerate() {
        let units: Vec<u16> = String::from_utf8_lossy(&r.name).replace('/', "\\").encode_utf16().collect();
        let words = 3 + units.len().div_ceil(2);
        let action = match r.how { How::Created => 1, How::Deleted => 2, How::Left => 4, How::Came => 5, _ => 3 };
        out.extend([if i + 1 < all.len() { words as u32 * 4 } else { 0 }, action, units.len() as u32 * 2]);
        out.extend(units.chunks(2).map(|c| c[0] as u32 | (c.get(1).copied().unwrap_or(0) as u32) << 16))
    }
    out
}

/// # Safety
/// None is needed.
pub unsafe fn CreateEventW(_: *const c_void, _: BOOL, _: BOOL, _: *const u16) -> HANDLE { handle() as usize as HANDLE }
/// # Safety
/// None is needed.
pub unsafe fn ResetEvent(_: HANDLE) -> BOOL { 1 }
pub unsafe fn SetEvent(_: HANDLE) -> BOOL { kernel::wake(me()); 1 }
/// # Safety
/// None is needed.
pub unsafe fn WaitForSingleObject(_: HANDLE, _: u32) -> u32 { unreachable!("nothing waits here") }

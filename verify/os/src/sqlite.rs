//! SQLite itself, with files of the simulated computer.
use crate::{kernel, standard::{fs::File, plain}};
use rusqlite::{ffi::*, Connection, OpenFlags};
use std::{ffi::{c_char, c_int, c_void, CStr}, path::Path, sync::Once};

pub fn database(at: &Path) -> rusqlite::Result<Connection> {
    static ONCE: Once = Once::new();
    // Without its count of the memory in use, which all threads would wait for. SAFETY: before any other use; the structure stays for ever.
    ONCE.call_once(|| unsafe { assert_eq!(sqlite3_config(SQLITE_CONFIG_MEMSTATUS, 0 as c_int), SQLITE_OK); sqlite3_vfs_register(Box::into_raw(Box::new(vfs())), 0); });
    Connection::open_with_flags_and_vfs(at, OpenFlags::default(), c"sim")
}
#[repr(C)]
struct Open { base: sqlite3_file, file: *mut File, shared: *mut Vec<Box<[u64]>> }

fn vfs() -> sqlite3_vfs {
    // SAFETY: SQLite takes a missing function as such.
    let mut v: sqlite3_vfs = unsafe { std::mem::zeroed() };
    (v.iVersion, v.szOsFile, v.mxPathname, v.zName) = (2, size_of::<Open>() as c_int, 1024, c"sim".as_ptr());
    v.xOpen = Some(open);
    v.xDelete = Some(delete);
    v.xAccess = Some(access);
    v.xFullPathname = Some(full);
    v.xRandomness = Some(randomness);
    v.xSleep = Some(sleep);
    v.xCurrentTimeInt64 = Some(time);
    v.xGetLastError = Some(last);
    v
}
static METHODS: sqlite3_io_methods = sqlite3_io_methods {
    iVersion: 2, xClose: Some(close), xRead: Some(read), xWrite: Some(write), xTruncate: Some(truncate), xSync: Some(sync), xFileSize: Some(size),
    xLock: Some(lock), xUnlock: Some(lock), xCheckReservedLock: Some(reserved), xFileControl: Some(control), xSectorSize: Some(sector), xDeviceCharacteristics: Some(traits),
    xShmMap: Some(map), xShmLock: Some(map_lock), xShmBarrier: Some(barrier), xShmUnmap: Some(unmap), xFetch: None, xUnfetch: None,
};
unsafe fn name(at: *const c_char) -> std::path::PathBuf { use std::os::unix::ffi::OsStrExt; Path::new(std::ffi::OsStr::from_bytes(CStr::from_ptr(at).to_bytes())).into() }
unsafe fn file<'a>(f: *mut sqlite3_file) -> &'a File { &*(*(f as *mut Open)).file }
fn code(r: std::io::Result<()>, or: c_int) -> c_int { match r { Ok(()) => SQLITE_OK, Err(e) if matches!(e.raw_os_error(), Some(28 | 112)) => SQLITE_FULL, Err(_) => or } }

unsafe extern "C" fn open(_: *mut sqlite3_vfs, at: *const c_char, f: *mut sqlite3_file, flags: c_int, out: *mut c_int) -> c_int {
    let f = f as *mut Open;
    (*f).base.pMethods = std::ptr::null();
    let mut o = File::options();
    o.share = 3; // on Windows nobody can delete it while it is open
    match o.read(true).write(flags & SQLITE_OPEN_READWRITE != 0).create(flags & SQLITE_OPEN_CREATE != 0).open(name(at)) {
        Err(_) => SQLITE_CANTOPEN,
        Ok(file) => {
            (*f).file = Box::into_raw(Box::new(file));
            (*f).shared = std::ptr::null_mut();
            (*f).base.pMethods = &METHODS;
            if !out.is_null() { *out = flags }
            SQLITE_OK
        }
    }
}
unsafe extern "C" fn delete(_: *mut sqlite3_vfs, at: *const c_char, _: c_int) -> c_int { match crate::fs::remove_file(name(at)) { Err(e) if e.raw_os_error() == Some(2) => SQLITE_IOERR_DELETE_NOENT, r => code(r, SQLITE_IOERR_DELETE) } }
unsafe extern "C" fn access(_: *mut sqlite3_vfs, at: *const c_char, _: c_int, out: *mut c_int) -> c_int { let path = plain(&name(at)); *out = kernel::computer(kernel::me(), |c, _| c.find(1, &path, true).is_ok()) as c_int; SQLITE_OK }
unsafe extern "C" fn full(_: *mut sqlite3_vfs, at: *const c_char, n: c_int, out: *mut c_char) -> c_int { let bytes = CStr::from_ptr(at).to_bytes_with_nul(); if bytes.len() > n as usize { return SQLITE_CANTOPEN } std::ptr::copy_nonoverlapping(bytes.as_ptr() as *const c_char, out, bytes.len()); SQLITE_OK }
unsafe extern "C" fn randomness(_: *mut sqlite3_vfs, n: c_int, out: *mut c_char) -> c_int { for i in 0..n as usize { *out.add(i) = kernel::random() as c_char } n }
unsafe extern "C" fn sleep(_: *mut sqlite3_vfs, us: c_int) -> c_int { kernel::pause(std::time::Duration::from_micros(us as u64)); us }
unsafe extern "C" fn time(_: *mut sqlite3_vfs, out: *mut sqlite3_int64) -> c_int { *out = 210_866_760_000_000 + kernel::world(|w| w.now) / 1_000_000; SQLITE_OK }
unsafe extern "C" fn last(_: *mut sqlite3_vfs, _: c_int, _: *mut c_char) -> c_int { 0 }

unsafe extern "C" fn close(f: *mut sqlite3_file) -> c_int { unmap(f, 0); drop(Box::from_raw((*(f as *mut Open)).file)); SQLITE_OK }
unsafe extern "C" fn read(f: *mut sqlite3_file, out: *mut c_void, n: c_int, at: sqlite3_int64) -> c_int {
    let out = std::slice::from_raw_parts_mut(out as *mut u8, n as usize);
    match file(f).read_from(out, at as u64) { Err(_) => SQLITE_IOERR_READ, Ok(k) if k < out.len() => { out[k..].fill(0); SQLITE_IOERR_SHORT_READ } Ok(_) => SQLITE_OK }
}
unsafe extern "C" fn write(f: *mut sqlite3_file, bytes: *const c_void, n: c_int, at: sqlite3_int64) -> c_int { code(file(f).write_to(std::slice::from_raw_parts(bytes as *const u8, n as usize), at as u64), SQLITE_IOERR_WRITE) }
unsafe extern "C" fn truncate(f: *mut sqlite3_file, n: sqlite3_int64) -> c_int { code(file(f).set_len(n as u64), SQLITE_IOERR_TRUNCATE) }
unsafe extern "C" fn sync(f: *mut sqlite3_file, _: c_int) -> c_int { code(file(f).sync_all(), SQLITE_IOERR_FSYNC) }
unsafe extern "C" fn size(f: *mut sqlite3_file, out: *mut sqlite3_int64) -> c_int { match file(f).metadata() { Ok(m) => { *out = m.len() as i64; SQLITE_OK } Err(_) => SQLITE_IOERR_FSTAT } }
unsafe extern "C" fn lock(_: *mut sqlite3_file, _: c_int) -> c_int { SQLITE_OK }
unsafe extern "C" fn reserved(_: *mut sqlite3_file, out: *mut c_int) -> c_int { *out = 0; SQLITE_OK }
unsafe extern "C" fn control(_: *mut sqlite3_file, _: c_int, _: *mut c_void) -> c_int { SQLITE_NOTFOUND }
unsafe extern "C" fn sector(_: *mut sqlite3_file) -> c_int { 4096 }
unsafe extern "C" fn traits(_: *mut sqlite3_file) -> c_int { SQLITE_IOCAP_POWERSAFE_OVERWRITE | if kernel::computer(kernel::me(), |c, _| c.windows) { SQLITE_IOCAP_UNDELETABLE_WHEN_OPEN } else { 0 } }
/// The index of the log, which real programs share. Here there is only one.
unsafe extern "C" fn map(f: *mut sqlite3_file, i: c_int, n: c_int, make: c_int, out: *mut *mut c_void) -> c_int {
    let f = f as *mut Open;
    if (*f).shared.is_null() { (*f).shared = Box::into_raw(Box::default()) }
    let all = &mut *(*f).shared;
    while all.len() <= i as usize { if make == 0 { *out = std::ptr::null_mut(); return SQLITE_OK } all.push(vec![0; n as usize / 8].into()) }
    *out = all[i as usize].as_mut_ptr() as _;
    SQLITE_OK
}
unsafe extern "C" fn map_lock(_: *mut sqlite3_file, _: c_int, _: c_int, _: c_int) -> c_int { SQLITE_OK }
unsafe extern "C" fn barrier(_: *mut sqlite3_file) {}
unsafe extern "C" fn unmap(f: *mut sqlite3_file, _: c_int) -> c_int { let f = f as *mut Open; if !(*f).shared.is_null() { drop(Box::from_raw((*f).shared)); (*f).shared = std::ptr::null_mut() } SQLITE_OK }

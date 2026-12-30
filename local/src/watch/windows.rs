use super::Marks;
use crate::{os::{fs::{File, OpenOptions}, system::*, windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{
        Threading::{CreateEventW, ResetEvent, SetEvent, WaitForSingleObject, INFINITE},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
}}, Result};
use std::{io, path::Path};

const WHAT: u32 = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES;

/// One request for the folder and everything below it. Windows writes into the buffer while nobody waits.
pub struct Source {
    root: File,
    event: OwnedHandle,
    request: Box<OVERLAPPED>,
    buffer: Box<[u32]>,
    /// The request could not be renewed.
    dead: bool,
}
// SAFETY: the raw pointers in `request` point to nothing or to what `Source` owns.
unsafe impl Send for Source {}
pub struct Waiter(OwnedHandle);
impl Waiter {
    pub fn wait(&self) {
        // SAFETY: the handle is open.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), INFINITE) };
    }
}

impl Source {
    pub fn new(root: &Path) -> Result<Self> {
        let root = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED)
            .open(root)?;
        // SAFETY: a new event without a name; `OVERLAPPED` may be all zeros.
        let (event, request) = unsafe {
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            if event.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            (OwnedHandle::from_raw_handle(event), Box::new(std::mem::zeroed()))
        };
        let mut source = Source { root, event, request, buffer: vec![0; 1 << 18].into(), dead: false };
        source.ask()?;
        Ok(source)
    }
    pub fn waiter(&self) -> Result<Waiter> {
        Ok(Waiter(self.event.try_clone()?))
    }
    pub fn wake(&self) {
        // SAFETY: the handle is open.
        unsafe { SetEvent(self.event.as_raw_handle()) };
    }
    fn ask(&mut self) -> io::Result<()> {
        self.request.hEvent = self.event.as_raw_handle();
        let bytes = size_of_val(&*self.buffer) as u32;
        // SAFETY: buffer and request stay where they are until the request has ended: see `drop`.
        let ok = unsafe { ReadDirectoryChangesW(self.root.as_raw_handle(), self.buffer.as_mut_ptr() as _, bytes, 1, WHAT, std::ptr::null_mut(), &mut *self.request, None) };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
    /// Everything that happened before this call. Windows fills in the answer to a request only when the thread that
    /// made it runs again, so a change that is over may still look like none. Taking the request back waits for that,
    /// and what comes after it is kept for the next one.
    pub fn drain_all(&mut self, marks: &mut Marks) {
        let mut n = 0;
        if !self.dead {
            // SAFETY: the request was made with this handle; it may have ended already.
            unsafe {
                CancelIoEx(self.root.as_raw_handle(), &*self.request);
                GetOverlappedResult(self.root.as_raw_handle(), &*self.request, &mut n, 1);
            }
        }
        self.drain(marks)
    }
    pub fn drain(&mut self, marks: &mut Marks) {
        while !self.dead {
            let mut n = 0;
            // SAFETY: the request was made with this handle.
            if unsafe { GetOverlappedResult(self.root.as_raw_handle(), &*self.request, &mut n, 0) } == 0 {
                match io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32 {
                    ERROR_IO_INCOMPLETE => return,
                    ERROR_OPERATION_ABORTED => {
                        self.dead = self.ask().is_err();
                        continue;
                    }
                    ERROR_NOTIFY_ENUM_DIR => n = 0,
                    _ => self.dead = true,
                }
            }
            if n == 0 {
                marks.lost = true
            } else {
                self.names((n as usize).div_ceil(4), marks)
            }
            self.dead |= self.ask().is_err()
        }
        marks.over = true
    }
    /// Each entry: where the next one starts, what happened, the length of the name in bytes, the name.
    fn names(&self, filled: usize, marks: &mut Marks) {
        let words = &self.buffer[..filled];
        let mut at = 0;
        while let Some(&[next, action, len]) = words.get(at..at + 3) {
            let units: Vec<u16> = words[at + 3..].iter().flat_map(|w| [*w as u16, (*w >> 16) as u16]).take(len as usize / 2).collect();
            if let Ok(name) = String::from_utf16(&units) {
                marks.add(name.replace('\\', "/").into_bytes(), action != FILE_ACTION_MODIFIED)
            }
            if next == 0 {
                return;
            }
            at += next as usize / 4
        }
    }
}
impl Source {
    /// After this Windows writes neither into the buffer nor into the request.
    fn end(&mut self) {
        let mut n = 0;
        // SAFETY: the request was made with this handle; it may have ended already. `wake` sets the event too, and then
        // Windows would not wait for the end of the request, but that sets it once more.
        unsafe {
            ResetEvent(self.event.as_raw_handle());
            CancelIoEx(self.root.as_raw_handle(), &*self.request);
            GetOverlappedResult(self.root.as_raw_handle(), &*self.request, &mut n, 1);
        }
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        if !self.dead {
            self.end()
        }
    }
}

/// The thread that made the request waits for its turn, and until then Windows does not end it.
#[cfg(all(test, windows))]
#[test]
fn ended_before_it_goes() {
    use std::{sync::{atomic::{AtomicBool, Ordering::SeqCst}, mpsc::channel}, thread};
    let dir = tempfile::tempdir().unwrap();
    let (done, mut early) = (AtomicBool::new(false), 0);
    let busy = || while !done.load(SeqCst) { std::hint::spin_loop() };
    let (give, take) = channel();
    thread::scope(|s| {
        for _ in 0..4 * thread::available_parallelism().unwrap().get() {
            let (give, dir, busy) = (give.clone(), dir.path(), &busy);
            s.spawn(move || {
                for _ in 0..10 {
                    give.send(Source::new(dir).unwrap()).unwrap()
                }
                busy()
            });
        }
        drop(give);
        thread::sleep(std::time::Duration::from_millis(300));
        while let Ok(mut source) = take.try_recv() {
            source.wake();
            source.end();
            // SAFETY: Windows may still write there: that is the question.
            early += (unsafe { std::ptr::read_volatile(&source.request.Internal) } == STATUS_PENDING as usize) as u32
        }
        done.store(true, SeqCst)
    });
    assert_eq!(early, 0)
}

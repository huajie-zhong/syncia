use super::Marks;
use crate::{ignore::unwatched, os::{fs, rustix::{self, 
    event::{eventfd, poll, EventfdFlags, PollFd, PollFlags},
    fd::OwnedFd,
    fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags},
    io::Errno,
}}, Error, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    mem::MaybeUninit,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

/// inotify tells of one folder each, so every folder is watched by itself.
pub struct Source {
    root: PathBuf,
    events: OwnedFd,
    wake: OwnedFd,
    dirs: BTreeMap<Vec<u8>, i32>,
    names: BTreeMap<i32, Vec<u8>>,
    /// Folders that this user may not look into for now.
    shut: BTreeSet<Vec<u8>>,
    /// More folders than the system allows to watch.
    too_many: bool,
}
pub struct Waiter(OwnedFd, OwnedFd);
impl Waiter {
    pub fn wait(&self) {
        let _ = poll(&mut [PollFd::new(&self.0, PollFlags::IN), PollFd::new(&self.1, PollFlags::IN)], None);
    }
}

impl Source {
    pub fn new(root: &Path) -> Result<Self> {
        let events = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).map_err(|e| match std::io::Error::from(e).raw_os_error() {
            Some(24) => Error::new("too many programs watch folders. More are allowed with: sudo sysctl fs.inotify.max_user_instances=1024"),
            _ => e.into(),
        })?;
        let wake = eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC)?;
        let mut source = Source { root: root.into(), events, wake, dirs: BTreeMap::new(), names: BTreeMap::new(), shut: BTreeSet::new(), too_many: false };
        source.add(vec![])?;
        Ok(source)
    }
    pub fn waiter(&self) -> Result<Waiter> {
        Ok(Waiter(self.events.try_clone()?, self.wake.try_clone()?))
    }
    pub fn wake(&self) {
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }
    /// This folder and all below it. Each is watched before it is listed, so nothing can slip in between.
    fn add(&mut self, top: Vec<u8>) -> Result<()> {
        for dir in below(&self.shut, &top) {
            self.shut.remove(&dir);
        }
        let flags = WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::MOVE | WatchFlags::MODIFY | WatchFlags::CLOSE_WRITE | WatchFlags::ATTRIB | WatchFlags::ONLYDIR | WatchFlags::DONT_FOLLOW;
        let mut left = vec![top];
        while let Some(dir) = left.pop() {
            let at = self.root.join(OsStr::from_bytes(&dir));
            let itself = if dir.is_empty() { WatchFlags::MOVE_SELF } else { WatchFlags::empty() };
            match inotify::add_watch(&self.events, &at, flags | itself) {
                Ok(id) => {
                    if let Some(old) = self.names.insert(id, dir.clone()) {
                        self.dirs.remove(&old);
                    }
                    self.dirs.insert(dir.clone(), id);
                }
                Err(Errno::ACCESS) => {
                    self.shut.insert(dir);
                    continue;
                }
                Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => continue,
                Err(Errno::NOSPC) => {
                    self.too_many = true;
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            }
            let entries = match fs::read_dir(at) {
                Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR | libc::EACCES)) => continue,
                entries => entries?,
            };
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name().into_vec();
                if entry.file_type().is_ok_and(|t| t.is_dir()) && !unwatched(&join(&dir, &name)) {
                    left.push(join(&dir, &name))
                }
            }
        }
        Ok(())
    }
    /// The same folder may be somewhere else now, under a name that is not known yet.
    fn forget(&mut self, top: &[u8]) {
        for dir in below(&self.shut, top) {
            self.shut.remove(&dir);
        }
        let in_it = [top, b"/"].concat();
        let gone: Vec<Vec<u8>> = self.dirs.range(top.to_vec()..).take_while(|d| d.0.starts_with(top)).filter(|d| d.0 == top || d.0.starts_with(&in_it)).map(|d| d.0.clone()).collect();
        for dir in gone {
            let id = self.dirs.remove(&dir).unwrap();
            self.names.remove(&id);
            let _ = inotify::remove_watch(&self.events, id); // it may be gone
        }
    }
    /// An event is there before the call that caused it returns.
    pub fn drain_all(&mut self, marks: &mut Marks) {
        self.drain(marks)
    }
    pub fn drain(&mut self, marks: &mut Marks) {
        marks.lost |= self.too_many;
        let mut buffer = [MaybeUninit::uninit(); 1 << 16];
        let events = match self.events.try_clone() {
            Ok(events) => events,
            Err(_) => return marks.over = true,
        };
        let mut reader = inotify::Reader::new(events, &mut buffer);
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => return,
                Err(_) => return marks.over = true,
            };
            let kind = event.events();
            if kind.contains(ReadFlags::QUEUE_OVERFLOW) {
                // New folders may be among the lost names, so all watches are set again.
                marks.lost = true;
                self.dirs.clear();
                self.names.clear();
                marks.over |= self.add(vec![]).is_err();
                continue;
            }
            // The synced folder itself went away. Even if it is back already, what was watched meanwhile was another one.
            if kind.contains(ReadFlags::MOVE_SELF) {
                marks.over |= self.names.get(&event.wd()).is_some_and(|dir| dir.is_empty());
                continue;
            }
            let (Some(dir), Some(name)) = (self.names.get(&event.wd()), event.file_name()) else { continue };
            let path = join(dir, name.to_bytes());
            if unwatched(&path) {
                continue;
            }
            let mut moved = kind.intersects(ReadFlags::MOVED_FROM | ReadFlags::MOVED_TO | ReadFlags::CREATE | ReadFlags::DELETE);
            if kind.contains(ReadFlags::ISDIR) {
                if kind.intersects(ReadFlags::MOVED_FROM | ReadFlags::DELETE) {
                    self.forget(&path)
                }
                // Its rights changed, so perhaps it can be read again.
                moved |= !below(&self.shut, &path).is_empty();
                if kind.contains(ReadFlags::ATTRIB) && !moved {
                    continue;
                }
                if !kind.intersects(ReadFlags::MOVED_FROM | ReadFlags::DELETE) && self.add(path.clone()).is_err() {
                    marks.over = true
                }
            }
            marks.add(path, moved)
        }
    }
}
fn join(dir: &[u8], name: &[u8]) -> Vec<u8> {
    if dir.is_empty() { name.to_vec() } else { [dir, b"/", name].concat() }
}
/// Those of them that are `top` or in it. There are hardly ever any.
fn below(dirs: &BTreeSet<Vec<u8>>, top: &[u8]) -> Vec<Vec<u8>> {
    dirs.iter().filter(|d| top.is_empty() || d.strip_prefix(top).is_some_and(|rest| rest.is_empty() || rest[0] == b'/')).cloned().collect()
}

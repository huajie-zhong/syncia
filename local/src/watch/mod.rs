//! Names that may have changed. What the system says about a change is not used: only that there was one, and where.
use crate::{ignore::ignored_path, os::{self, thread}, Result};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

#[cfg(all(unix, not(feature = "ntfs")))]
mod linux;
#[cfg(all(unix, not(feature = "ntfs")))]
use linux::Source;
#[cfg(any(windows, feature = "ntfs"))]
mod windows;
#[cfg(any(windows, feature = "ntfs"))]
use windows::Source;

#[derive(Default)]
pub struct Marks {
    /// Files or folders, there or gone.
    /// `true`: it came or went, and if it is a folder, so did all that is in it.
    pub names: BTreeMap<Vec<u8>, bool>,
    /// Some were lost, so only a look at everything helps.
    pub lost: bool,
    /// There will be no more.
    pub over: bool,
}
impl Marks {
    fn add(&mut self, name: Vec<u8>, moved: bool) {
        if !ignored_path(&name) {
            *self.names.entry(name).or_default() |= moved
        }
    }
}
struct State {
    source: Source,
    marks: Marks,
    stop: bool,
}
/// One thread that sleeps until something happens.
pub struct Watch(Arc<Mutex<State>>);

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}
impl Watch {
    /// `told` is called after a change, at most every 20 ms.
    pub fn new(root: &Path, told: impl Fn() + Send + 'static) -> Result<Self> {
        let source = Source::new(root)?;
        let waiter = source.waiter()?;
        let state = Arc::new(Mutex::new(State { source, marks: Marks::default(), stop: false }));
        let shared = state.clone();
        os::background(move || waiter.wait(), move || {
            {
                let mut state = lock(&shared);
                let State { source, marks, stop } = &mut *state;
                if *stop {
                    return false;
                }
                source.drain(marks);
                if marks.over {
                    drop(state);
                    told();
                    return false;
                }
                if marks.names.is_empty() && !marks.lost {
                    return true;
                }
            }
            told();
            thread::sleep(Duration::from_millis(20)); // many events together cost much less
            true
        })?;
        Ok(Watch(state))
    }
    /// Everything that changed before this call, since the last one.
    pub fn take(&self) -> Marks {
        let mut state = lock(&self.0);
        let State { source, marks, .. } = &mut *state;
        source.drain_all(marks);
        let over = marks.over;
        Marks { over, ..std::mem::replace(marks, Marks { over, ..Marks::default() }) }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let mut state = lock(&self.0);
        state.stop = true;
        state.source.wake()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};

    /// A change is reported by a call that comes right after it, however short the time between.
    #[test]
    fn nothing_is_missed() {
        let dir = tempfile::tempdir().unwrap();
        let root = &fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(root.join("a/b")).unwrap();
        let watch = Watch::new(root, || ()).unwrap();
        watch.take();
        let has = |name: &str| {
            let marks = watch.take();
            assert!(!marks.lost);
            assert!(marks.names.contains_key(name.as_bytes()), "{name} not in {:?}", marks.names.keys().map(|n| String::from_utf8_lossy(n)).collect::<Vec<_>>())
        };
        for i in 0..3000 {
            let name = ["a/b/x", "y", "a/z"][i % 3];
            let at = root.join(name);
            fs::write(&at, i.to_string()).unwrap();
            has(name);
            if i % 4 == 0 {
                fs::rename(&at, root.join("a/moved")).unwrap();
                has("a/moved");
                fs::remove_file(root.join("a/moved")).unwrap();
                has("a/moved")
            }
        }
        // Folders that are new, moved, or filled before anybody watches them.
        for i in 0..200 {
            let (one, two) = (format!("d{i}"), format!("a/e{i}"));
            fs::create_dir_all(root.join(&one).join("in")).unwrap();
            fs::write(root.join(&one).join("in/f"), "1").unwrap();
            has(&one);
            fs::write(root.join(&one).join("in/f"), "2").unwrap();
            has(&format!("{one}/in/f"));
            fs::rename(root.join(&one), root.join(&two)).unwrap();
            let marks = watch.take();
            assert!(marks.names.get(one.as_bytes()) == Some(&true) && marks.names.get(two.as_bytes()) == Some(&true));
            fs::write(root.join(&two).join("in/f"), "3").unwrap();
            has(&format!("{two}/in/f"));
            fs::remove_dir_all(root.join(&two)).unwrap();
            has(&two)
        }
        fs::create_dir(root.join("node_modules")).unwrap();
        fs::write(root.join("node_modules/x"), "").unwrap();
        assert!(watch.take().names.keys().all(|n| !n.starts_with(b"node")))
    }
    #[test]
    fn it_calls() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let watch = Watch::new(&fs::canonicalize(dir.path()).unwrap(), move || {
            let _ = tell.send(());
        }).unwrap();
        fs::write(dir.path().join("f"), "1").unwrap();
        told.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(watch);
        let start = Instant::now();
        while told.recv_timeout(Duration::from_secs(5)).is_ok() {}
        assert!(start.elapsed() < Duration::from_secs(4), "the thread did not end")
    }
}

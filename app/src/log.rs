//! What happened, for the day when something went wrong: `syncia.log` in Syncia's own folder. Syncia runs without a
//! console, and is started again when it fails, so without this the reason would be gone before anybody looks.
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

const NAME: &str = "syncia.log";
/// Then a new one begins. The one before stays as `syncia.old.log`.
const MOST: u64 = 1_000_000;

#[derive(Default)]
struct Log {
    at: Option<PathBuf>,
    /// The same again and again says nothing new.
    last: String,
    times: u32,
}
static LOG: Mutex<Option<Log>> = Mutex::new(None);
fn log() -> MutexGuard<'static, Option<Log>> {
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

/// From now on `note` writes there.
pub fn start(home: &Path) {
    *log() = Some(Log { at: Some(home.join(NAME)), ..Log::default() })
}
/// One line, also for whoever runs Syncia in a console. That it cannot be written is no reason to stop anything.
pub fn note(text: impl AsRef<str>) {
    let text = text.as_ref().replace(['\r', '\n'], " ");
    eprintln!("{text}");
    let mut log = log();
    let Some(Log { at: Some(at), last, times }) = &mut *log else { return };
    if *last == text {
        *times += 1;
        return;
    }
    let mut lines = String::new();
    if *times > 0 {
        lines = line(&format!("the same {times} more times"))
    }
    lines += &line(&text);
    (*last, *times) = (text, 0);
    if fs::metadata(&at).is_ok_and(|m| m.len() > MOST) {
        let _ = fs::rename(&at, at.with_extension("old.log"));
    }
    let mut options = fs::File::options();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let _ = options.open(at).and_then(|mut f| f.write_all(lines.as_bytes()));
}
fn line(text: &str) -> String {
    format!("{} {text}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"))
}
/// The newest lines, and where all of them are.
pub fn last(home: &Path, most: usize) -> (PathBuf, String) {
    let at = home.join(NAME);
    let read = |at: &Path| String::from_utf8_lossy(&fs::read(at).unwrap_or_default()).into_owned();
    let all = read(&at.with_extension("old.log")) + &read(&at);
    let lines: Vec<&str> = all.lines().collect();
    (at, lines[lines.len().saturating_sub(most)..].join("\n"))
}

#[test]
fn notes() {
    let dir = tempfile::tempdir().unwrap();
    start(dir.path());
    for text in ["one", "two\nlines", "again", "again", "again", "end"] {
        note(text)
    }
    let said = |most| last(dir.path(), most).1.lines().map(|l| l[20..].to_string()).collect::<Vec<_>>();
    assert_eq!(said(9), ["one", "two lines", "again", "the same 2 more times", "end"]);
    fs::write(dir.path().join(NAME), [vec![b'x'; MOST as usize], vec![b'\n']].concat()).unwrap();
    note("new");
    assert_eq!(fs::metadata(dir.path().join("syncia.old.log")).unwrap().len(), MOST + 1);
    assert_eq!(said(1), ["new"]);
    *log() = None
}

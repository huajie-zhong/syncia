//! Old versions: what Syncia replaced or deleted lies in `history/<day>/<path>` beside the synced folder. Restoring one
//! puts a copy in place, as if the person had saved it, and what was there goes to the old versions first.
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};
use syncia::compare::{self, Compared, Saved};

#[derive(Clone, PartialEq, Debug)]
pub struct Old {
    pub day: String,
    /// Where it was in the synced folder.
    pub path: String,
    pub at: PathBuf,
    pub size: u64,
}
/// The newest first. At most `most`, and whether there are more. `with`: only paths that contain this.
pub fn list(side: &Path, with: &str, most: usize) -> (Vec<Old>, bool) {
    let with = with.to_lowercase();
    let mut out = vec![];
    for day in sorted(&side.join("history")).into_iter().rev() {
        let Some(name) = day.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        let mut left = vec![day.clone()];
        while let Some(at) = left.pop() {
            let Ok(meta) = at.symlink_metadata() else { continue };
            if meta.is_dir() {
                left.extend(sorted(&at).into_iter().rev())
            } else if let (true, Ok(short)) = (meta.is_file(), at.strip_prefix(&day)) {
                let path = plain(&short.to_string_lossy().replace('\\', "/"));
                // What is git's own can only be used by git.
                if !path.to_lowercase().contains(&with) || format!("/{path}").contains("/.git/") || path.ends_with(".git.state") {
                    continue;
                }
                if out.len() == most {
                    return (out, true);
                }
                out.push(Old { day: name.clone(), path, at, size: meta.len() })
            }
        }
    }
    (out, false)
}
fn sorted(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    all
}
/// The newest version of each file that is not there any more.
pub fn deleted(root: &Path, side: &Path, with: &str) -> Vec<Old> {
    let mut newest = BTreeMap::<String, (Option<SystemTime>, Old)>::new();
    for old in list(side, with, usize::MAX).0 {
        // Its name may be that of a folder now, or the folder that it was in a file: `restore` says so.
        if root.join(&old.path).symlink_metadata().is_ok() {
            continue;
        }
        let time = old.at.metadata().and_then(|m| m.modified()).ok();
        match newest.get(&old.path) {
            // A later day is a later version. On one day only the time of the file tells.
            Some((t, o)) if o.day != old.day || *t >= time => {}
            _ => drop(newest.insert(old.path.clone(), (time, old))),
        }
    }
    newest.into_values().map(|x| x.1).collect()
}
/// One old version of a file, beside what is there now.
#[derive(Clone, PartialEq, Debug)]
pub struct Version {
    pub old: Old,
    /// When it was saved, in seconds since 1970.
    pub time: i64,
    /// `here` is the old version, `there` the one now.
    pub compared: Compared,
}
/// All that is known of one file, the version that was saved last first, and at most `most`.
pub fn versions(root: &Path, side: &Path, path: &str, most: usize) -> Vec<Version> {
    let now: Option<Saved> = compare::read(&root.join(path)).ok();
    let mut found = vec![];
    for day in sorted(&side.join("history")).into_iter().rev() {
        let Some(name) = day.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        let first = day.join(path);
        let Some((dir, file)) = first.parent().zip(first.file_name().map(|f| f.to_string_lossy().into_owned())) else { continue };
        for at in sorted(dir) {
            let Some(this) = at.file_name().map(|f| f.to_string_lossy().into_owned()) else { continue };
            let Some(meta) = at.symlink_metadata().ok().filter(|m| m.is_file() && (this == file || plain(&this) == file)) else { continue };
            let time = meta.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs() as i64);
            found.push((time, Old { day: name.clone(), path: path.into(), at, size: meta.len() }))
        }
    }
    found.sort_by(|a, b| (b.0, &b.1.at).cmp(&(a.0, &a.1.at)));
    found.truncate(most);
    found.into_iter().map(|(time, old)| Version { time, compared: compare::compare(compare::read(&old.at).ok(), now.clone()), old }).collect()
}
/// The second version of a file on one day is `name~2`.
fn plain(path: &str) -> String {
    match path.rsplit_once('~') {
        Some((name, n)) if !name.is_empty() && !name.ends_with('/') && n.parse::<u32>().is_ok_and(|n| n > 1) && !n.starts_with('0') => name.into(),
        _ => path.into(),
    }
}

/// What a restore did, so that it can be undone.
pub struct Done {
    pub path: String,
    to: PathBuf,
    /// Where the version is that was there before. `None`: there was no file.
    kept: Option<PathBuf>,
    now: Option<Seen>,
}
/// Everything is as it was before the restore. If the file was changed since then, that version goes to the old ones too.
pub fn undo(root: &Path, side: &Path, done: &Done) -> io::Result<()> {
    if let Some(at) = &done.kept {
        let old = Old { day: String::new(), path: done.path.clone(), at: at.clone(), size: 0 };
        return restore(root, side, &old).map(drop);
    }
    if seen(&done.to)? != done.now {
        return Err(io::Error::other(format!("{} was changed since then, so it stays", done.path)));
    }
    if done.now.is_none() {
        return Ok(());
    }
    keep(&done.to, side, &done.path)?;
    if seen(&done.to)? != done.now {
        return Err(io::Error::other(format!("{} is being changed, so it stays", done.path)));
    }
    fs::remove_file(&done.to)
}
pub fn restore(root: &Path, side: &Path, old: &Old) -> io::Result<Done> {
    // A folder that is gone or not mounted must not come back with one file in it.
    if !root.is_dir() {
        return Err(io::Error::other(format!("{} is not there", root.display())));
    }
    let to = root.join(&old.path);
    let parent = to.parent().ok_or_else(|| io::Error::other("no such place"))?;
    fs::create_dir_all(parent)?;
    // A link could lead anywhere.
    if !parent.canonicalize()?.starts_with(root.canonicalize()?) {
        return Err(io::Error::other(format!("{} leads out of the synced folder", parent.display())));
    }
    // Beside the synced folder and on the same disk, so that half a file is never synced.
    let new = side.join(format!("restore-{}", std::process::id()));
    let done = put(&old.at, &new, &to, side, &old.path);
    let _ = fs::remove_file(&new);
    let kept = done?;
    Ok(Done { path: old.path.clone(), now: seen(&to)?, to, kept })
}
fn put(old: &Path, new: &Path, to: &Path, side: &Path, path: &str) -> io::Result<Option<PathBuf>> {
    let _ = fs::remove_file(new);
    copy(old, new)?;
    for _ in 0..5 {
        let Some(before) = seen(to)? else {
            // Only if the name is still free.
            match fs::hard_link(new, to) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                r => return r.map(|_| None),
            }
        };
        if !before.2 {
            return Err(io::Error::other(format!("{} is not a file now", to.display())));
        }
        let kept = keep(to, side, path)?;
        if seen(to)? == Some(before) {
            return fs::rename(new, to).map(|_| Some(kept));
        }
    }
    Err(io::Error::other(format!("{} is being changed all the time", to.display())))
}
type Seen = (u64, Option<SystemTime>, bool);
fn seen(at: &Path) -> io::Result<Option<Seen>> {
    match at.symlink_metadata() {
        Ok(m) => Ok(Some((m.len(), m.modified().ok(), m.is_file()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
/// A copy of what is there now goes to today's old versions. It says where.
fn keep(at: &Path, side: &Path, path: &str) -> io::Result<PathBuf> {
    let day = side.join("history").join(chrono::Utc::now().format("%Y-%m-%d").to_string());
    for n in 1..10_000 {
        let to = day.join(if n == 1 { path.into() } else { format!("{path}~{n}") });
        match to.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| copy(at, &to)) {
            // The name is taken, or a file has the name of a folder that is needed.
            Err(e) if matches!(e.kind(), io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory) => {}
            Ok(()) => {
                // When a person saved it, and not when it was replaced. Without that it is still a good copy.
                let time = at.metadata().and_then(|m| m.modified());
                let _ = time.and_then(|t| fs::File::options().write(true).open(&to)?.set_modified(t));
                return Ok(to);
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free name in the old versions"))
}
/// To a free name, and on disk when it returns.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let mut a = fs::File::open(from)?;
    let mut b = fs::File::options().write(true).create_new(true).open(to)?;
    let done = io::copy(&mut a, &mut b).and_then(|_| b.sync_all());
    #[cfg(unix)]
    let done = done.and_then(|_| fs::set_permissions(to, a.metadata()?.permissions()));
    if done.is_err() {
        drop(b);
        let _ = fs::remove_file(to);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn there_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let (root, side) = (dir.path().join("a"), dir.path().join(".syncia/a"));
        let day = side.join("history/2020-01-02");
        fs::create_dir_all(day.join("d")).unwrap();
        fs::create_dir_all(side.join("history/2020-01-01")).unwrap();
        fs::create_dir_all(&root).unwrap();
        for (at, text) in [("2020-01-02/d/f", "one"), ("2020-01-02/d/f~2", "two"), ("2020-01-01/g~x", "g")] {
            fs::write(side.join("history").join(at), text).unwrap()
        }
        let (all, more) = list(&side, "", 10);
        assert_eq!(all.iter().map(|o| (o.day.as_str(), o.path.as_str())).collect::<Vec<_>>(), [("2020-01-02", "d/f"), ("2020-01-02", "d/f"), ("2020-01-01", "g~x")]);
        assert!(!more && list(&side, "", 2).1 && list(&side, "G~", 9).0.len() == 1);
        let read = || fs::read_to_string(root.join("d/f")).unwrap();
        restore(&root, &side, &all[0]).unwrap();
        assert_eq!(read(), "one");
        fs::write(root.join("d/f"), "mine").unwrap();
        restore(&root, &side, &all[1]).unwrap();
        assert_eq!(read(), "two");
        restore(&root, &side, &all[0]).unwrap();
        // Nothing that was in place is lost, and the version that was restored is still in the old ones.
        let now = list(&side, "d/f", 10).0;
        let mut texts: Vec<_> = now.iter().map(|o| fs::read_to_string(&o.at).unwrap()).collect();
        texts.sort();
        assert_eq!(texts, ["mine", "one", "two", "two"]);
        assert!(fs::read_dir(&side).unwrap().count() == 1, "only the history is left");
        fs::remove_file(root.join("d/f")).unwrap();
        fs::create_dir(root.join("d/f")).unwrap();
        assert!(restore(&root, &side, &all[0]).is_err());
        fs::remove_dir_all(&root).unwrap();
        assert!(restore(&root, &side, &all[0]).is_err() && !root.exists())
    }
    #[test]
    fn all_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let (root, side) = (dir.path().join("a"), dir.path().join(".syncia/a"));
        let write = |at: &str, text: &str, n: u64| {
            let at = side.join("history").join(at);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(&at, text).unwrap();
            fs::File::options().write(true).open(at).unwrap().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(n)).unwrap()
        };
        fs::create_dir_all(root.join("d")).unwrap();
        fs::write(root.join("d/there"), "now").unwrap();
        write("2020-01-02/d/there", "old", 1);
        write("2020-01-02/d/x", "older", 5);
        write("2020-01-02/d/x~2", "newest", 7);
        write("2020-01-01/d/x", "oldest", 9); // the day counts
        write("2020-01-01/e/y", "y", 1);
        write("2020-01-01/e/.git/z", "z", 1);
        let found = |with| deleted(&root, &side, with).into_iter().map(|o| (o.path.clone(), fs::read_to_string(o.at).unwrap())).collect::<Vec<_>>();
        assert_eq!(found(""), [("d/x".to_string(), "newest".to_string()), ("e/y".into(), "y".into())]);
        assert_eq!(found("D/").len(), 1)
    }
    #[test]
    fn versions_and_undo() {
        let dir = tempfile::tempdir().unwrap();
        let (root, side) = (dir.path().join("a"), dir.path().join(".syncia/a"));
        let time = |n: u64| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(n);
        let write = |at: &Path, text: &str, n: u64| {
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
            fs::File::options().write(true).open(at).unwrap().set_modified(time(n)).unwrap();
        };
        let (f, day) = (root.join("d/f"), side.join("history/2020-01-02/d"));
        write(&f, "same\nnow\n", 5000);
        // The second name of a day can be the older version. The other files are not versions of this one.
        write(&day.join("f"), "same\nold\nolder\n", 3000);
        write(&day.join("f~2"), "same\nnow\n", 2000);
        write(&side.join("history/2020-01-01/d/f"), "\0", 1000);
        for other in ["f2", "f~x", "g/f", "f~1"] {
            write(&day.join(other), "no", 9000)
        }
        let find = || versions(&root, &side, "d/f", 10);
        let all = find();
        assert_eq!(all.iter().map(|v| (v.time, v.compared.differ())).collect::<Vec<_>>(), [(3000, Some(2)), (2000, Some(0)), (1000, None)]);
        assert_eq!(versions(&root, &side, "d/f", 1).len(), 1);
        let read = || fs::read_to_string(&f).ok();
        let done = restore(&root, &side, &all[0].old).unwrap();
        assert_eq!(read().as_deref(), Some("same\nold\nolder\n"));
        assert_eq!(find()[0].time, 5000, "it was saved then, not when it was replaced");
        undo(&root, &side, &done).unwrap();
        assert_eq!(read().as_deref(), Some("same\nnow\n"));
        // A deleted file: undone, it is gone again, but not if somebody has worked on it.
        fs::remove_file(&f).unwrap();
        let done = restore(&root, &side, &all[0].old).unwrap();
        undo(&root, &side, &done).unwrap();
        assert_eq!(read(), None);
        let done = restore(&root, &side, &all[0].old).unwrap();
        fs::write(&f, "work").unwrap();
        assert!(undo(&root, &side, &done).is_err());
        assert_eq!(read().as_deref(), Some("work"));
    }
}

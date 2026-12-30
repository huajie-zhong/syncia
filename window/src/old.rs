//! Old versions: what Syncia replaced or deleted lies in `history/<day>/<path>` beside the synced folder. Restoring one
//! puts a copy in place, as if the person had saved it, and what was there goes to the old versions first.
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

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
                if !path.to_lowercase().contains(&with) {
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
/// The second version of a file on one day is `name~2`.
fn plain(path: &str) -> String {
    match path.rsplit_once('~') {
        Some((name, n)) if !name.is_empty() && !name.ends_with('/') && n.parse::<u32>().is_ok_and(|n| n > 1) && !n.starts_with('0') => name.into(),
        _ => path.into(),
    }
}

/// Returns where it is now.
pub fn restore(root: &Path, side: &Path, old: &Old) -> io::Result<PathBuf> {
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
    done.map(|_| to)
}
fn put(old: &Path, new: &Path, to: &Path, side: &Path, path: &str) -> io::Result<()> {
    let _ = fs::remove_file(new);
    copy(old, new)?;
    for _ in 0..5 {
        let Some(before) = seen(to)? else {
            // Only if the name is still free.
            match fs::hard_link(new, to) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                r => return r,
            }
        };
        if !before.2 {
            return Err(io::Error::other(format!("{} is not a file now", to.display())));
        }
        keep(to, side, path)?;
        if seen(to)? == Some(before) {
            return fs::rename(new, to);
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
/// A copy of what is there now goes to today's old versions.
fn keep(at: &Path, side: &Path, path: &str) -> io::Result<()> {
    let day = side.join("history").join(chrono::Utc::now().format("%Y-%m-%d").to_string());
    for n in 1..10_000 {
        let to = day.join(if n == 1 { path.into() } else { format!("{path}~{n}") });
        match to.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| copy(at, &to)) {
            // The name is taken, or a file has the name of a folder that is needed.
            Err(e) if matches!(e.kind(), io::ErrorKind::AlreadyExists | io::ErrorKind::NotADirectory) => {}
            r => return r,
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
}

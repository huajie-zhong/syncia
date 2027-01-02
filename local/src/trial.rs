//! A trial before a folder is synced for real: this laptop's folder is only read (`Options::read_only`), and the other
//! laptop has a copy. Once a day all files of both are read and compared, whatever the records say.
use crate::{ignore::LIST, os::time::{SystemTime, UNIX_EPOCH}, place::Place, Result};
use syncia_core::{Path, Store, Version};

/// The next comparison is due after so many seconds.
const AGAIN: i64 = 20 * 3600;

/// How the last comparison ended.
#[derive(Clone, PartialEq, Eq, Default, Debug, serde::Serialize, serde::Deserialize)]
pub struct Report {
    /// So many in a row found no difference, on different days.
    pub clean: u32,
    /// Seconds since 1970.
    pub time: i64,
    pub files: u64,
    /// Files that are not the same, and Syncia did not know it.
    pub differ: Vec<Path>,
}
fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Place {
    pub fn report(&self) -> Result<Option<Report>> {
        Ok(self.records.meta("trial")?.map(|b| postcard::from_bytes(&b)).transpose()?)
    }
    pub fn set_report(&self, report: &Report) -> Result<()> {
        self.records.set_meta("trial", &postcard::to_stdvec(report)?)
    }
    /// All files were compared. The report has the time and the number of good days.
    pub fn compared(&self, files: u64, differ: Vec<Path>) -> Result<Report> {
        let before = self.report()?.map_or(0, |r| r.clean);
        let report = Report { clean: if differ.is_empty() { before + 1 } else { 0 }, time: now(), files, differ };
        self.set_report(&report)?;
        Ok(report)
    }
    /// Also if somebody set the clock back.
    pub fn comparison_due(&self) -> Result<bool> {
        Ok(self.report()?.is_none_or(|r| !(0..AGAIN).contains(&(now() - r.time))))
    }
    /// There is a known reason if this file is not the same now: it waits for something, this system cannot have it, or the
    /// person's list hides it.
    pub fn may_differ(&self, path: &Path) -> bool {
        // Also a file or folder with the same name in another case, or with the name of its folder.
        let names = |p: &Path| String::from_utf8_lossy(p.bytes()).to_lowercase() + "/";
        let name = names(path);
        let near = |other: &Path| { let other = names(other); other.starts_with(&name) || name.starts_with(&other) };
        self.hidden(path.bytes()) || self.open_rows().iter().any(|(open, _)| open.bytes() == LIST || near(open)) || self.denied().iter().any(near)
    }
    /// Every file that is synced, in order. Of a folder that cannot be read now, those that are known.
    pub fn all_files(&mut self) -> Result<Vec<Path>> {
        // Every file of a repository is read again, too.
        self.forget_files();
        let mut all = self.list(b"")?;
        self.still_there()?;
        for dir in &self.root.unread {
            all.extend(self.records.below(dir)?)
        }
        all.sort();
        all.dedup();
        Ok(all)
    }
    /// What is really in these files, as far as `most` bytes go, but at least of the first one. `None`: it cannot be read now.
    pub fn contents(&mut self, paths: &[Path], mut most: u64) -> Result<Vec<Option<Version>>> {
        use syncia_core::Body as _;
        let mut out = vec![];
        for path in paths {
            if self.is_virtual(path) {
                out.push(match self.virtual_file(path.bytes()) {
                    Err(e) if e.one_file => None,
                    r => Some(r?.map(|x| x.0.hash)),
                });
                continue;
            }
            let large = self.options.large;
            let body = self.root.read(path.bytes()).and_then(|f| f.map(|f| f.body(large, || true)).transpose());
            let body = match body {
                Err(e) if e.one_file => None,
                other => Some(other?.flatten()),
            };
            let len = body.as_ref().and_then(|b| b.as_ref()).map_or(0, |b| b.len());
            out.push(body.map(|b| b.map(|b| b.hash())));
            match most.checked_sub(len) {
                Some(left) => most = left,
                None => break,
            }
        }
        self.still_there()?; // or they would all look deleted
        Ok(out)
    }
}

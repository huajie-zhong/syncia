//! How much space the old versions take, and deleting the oldest when a person wants that.
use crate::{os::fs, place::{date, Place}, Result};
use std::collections::HashMap;

/// The old versions of one folder, in bytes.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Old {
    /// By day, today not among them.
    pub days: Vec<(String, u64)>,
    pub today: u64,
}
/// A day that is over is only measured once: nothing goes there any more.
pub(crate) type Measured = HashMap<String, u64>;

impl Place {
    pub fn old_versions(&mut self) -> Result<Old> {
        let (mut out, now) = (Old::default(), date());
        let mut measured = Measured::new();
        for (name, at) in self.old_days()? {
            match self.measured.get(&name) {
                _ if name == now => out.today = bytes(&at),
                Some(&n) => drop(measured.insert(name, n)),
                None => drop(measured.insert(name, bytes(&at))),
            }
        }
        out.days = measured.iter().map(|(name, n)| (name.clone(), *n)).collect();
        out.days.sort();
        self.measured = measured;
        Ok(out)
    }
    /// A person was told how much goes, and wants it. Today's stay: more may have come since.
    pub fn delete_old(&mut self, last_day: &str) -> Result<()> {
        let now = date();
        for (name, at) in self.old_days()? {
            if *name <= *last_day && name != now {
                // What a program holds, or half of it, goes another time.
                if self.drop_tips(&name)? {
                    self.measured.remove(&name);
                    let _ = fs::remove_dir_all(at);
                }
            }
        }
        Ok(())
    }
    /// The folders of history that have a date for a name.
    fn old_days(&self) -> Result<Vec<(String, std::path::PathBuf)>> {
        let mut out = vec![];
        for entry in fs::read_dir(self.beside.join("history")).into_iter().flatten() {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type()?.is_dir() && name.len() == 10 && name.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
                out.push((name, entry.path()))
            }
        }
        Ok(out)
    }
}
/// What cannot be read counts as nothing.
fn bytes(top: &std::path::Path) -> u64 {
    let (mut n, mut left) = (0, vec![top.to_path_buf()]);
    while let Some(dir) = left.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => left.push(entry.path()),
                Ok(kind) if kind.is_file() => n += entry.metadata().map_or(0, |m| m.len()),
                _ => {}
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;

    #[test]
    fn oldest_go() {
        let dir = tempfile::tempdir().unwrap();
        let (root, side) = (dir.path().join("a"), dir.path().join("a.syncia"));
        std::fs::create_dir(&root).unwrap();
        let mut place = Place::open(&root, &side, Options::default()).unwrap();
        assert_eq!(place.old_versions().unwrap(), Old::default());
        let (first, second, today) = ("2020-01-01", "2020-01-02", date());
        let put = |day: &str, name: &str, n: usize| {
            let at = side.join("history").join(day).join(name);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, vec![0; n]).unwrap()
        };
        for (day, name, n) in [(first, "d/e/f", 5), (first, "g", 6), (second, "g", 7), (&today, "g", 8), ("mine", "g", 9)] {
            put(day, name, n)
        }
        let days = |all: &[(&str, u64)]| all.iter().map(|(d, n)| (d.to_string(), *n)).collect::<Vec<_>>();
        assert_eq!(place.old_versions().unwrap(), Old { days: days(&[(first, 11), (second, 7)]), today: 8 });
        put(&today, "h", 1);
        place.delete_old(first).unwrap();
        assert_eq!(place.old_versions().unwrap(), Old { days: days(&[(second, 7)]), today: 9 });
        // Never today's, nor what is not Syncia's.
        place.delete_old("9999").unwrap();
        assert_eq!(place.old_versions().unwrap(), Old { days: vec![], today: 9 });
        assert!(side.join("history/mine/g").exists())
    }
}

//! Two versions of one file, for the person who has to choose: when each was saved, and what is only in it.
use std::{collections::HashMap, fs, io::{self, Read}, path::Path, time::UNIX_EPOCH};
pub use syncia_local::{Saved, TEXT};

#[derive(Clone, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Compared {
    /// `None`: there is no such file, or nobody can say.
    pub here: Option<Side>,
    pub there: Option<Side>,
}
#[derive(Clone, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Side {
    /// Seconds since 1970.
    pub time: i64,
    pub size: u64,
    /// So many lines are only in this version. `None`: it is not text, or there is nothing to compare it with.
    pub lines: Option<usize>,
    /// The first of them that is not empty, without its indentation.
    pub first: Option<String>,
}

impl Compared {
    /// So many lines are not the same.
    pub fn differ(&self) -> Option<usize> {
        Some(self.here.as_ref()?.lines?.max(self.there.as_ref()?.lines?))
    }
}
/// A file on this disk.
pub fn read(at: &Path) -> io::Result<Saved> {
    let file = fs::File::open(at)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other(format!("{} is not a file", at.display())));
    }
    let time = meta.modified()?.duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs() as i64);
    let mut bytes = vec![];
    let whole = meta.len() <= TEXT && file.take(TEXT + 1).read_to_end(&mut bytes)? as u64 <= TEXT;
    Ok(Saved { time, size: meta.len(), bytes: whole.then_some(bytes) })
}
pub fn compare(here: Option<Saved>, there: Option<Saved>) -> Compared {
    let sides = [&here, &there].map(|s| s.as_ref().map(|s| Side { time: s.time, size: s.size, ..Side::default() }));
    let texts = [&here, &there].map(|s| std::str::from_utf8(s.as_ref()?.bytes.as_ref()?).ok().filter(|t| !t.contains('\0')));
    let [mut here, mut there] = sides;
    if let ([Some(a), Some(b)], Some(here), Some(there)) = (texts, &mut here, &mut there) {
        (here.lines, here.first) = only(a, b);
        (there.lines, there.first) = only(b, a)
    }
    Compared { here, there }
}
/// The lines of `a` that are not in `b`. One that only moved is in both.
fn only(a: &str, b: &str) -> (Option<usize>, Option<String>) {
    let mut there: HashMap<&str, usize> = HashMap::new();
    b.lines().for_each(|l| *there.entry(l).or_default() += 1);
    let (mut count, mut first) = (0, None);
    for line in a.lines() {
        match there.get_mut(line) {
            Some(n) if *n > 0 => *n -= 1,
            _ => {
                count += 1;
                if first.is_none() && !line.trim().is_empty() {
                    first = Some(line.trim().chars().take(80).collect())
                }
            }
        }
    }
    (Some(count), first)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn saved(text: &[u8]) -> Option<Saved> {
        Some(Saved { time: 1, size: text.len() as u64, bytes: Some(text.into()) })
    }
    #[test]
    fn versions() {
        let c = compare(saved(b"a\nretry: 8\nb\n"), saved(b"a\r\n\n  retry: 3\nb\nb"));
        let (here, there) = (c.here.unwrap(), c.there.unwrap());
        assert_eq!((here.lines, here.first.as_deref()), (Some(1), Some("retry: 8")));
        assert_eq!(compare(saved(b"a\nb"), saved(b"a\nc\nd")).differ(), Some(2));
        assert_eq!((there.lines, there.first.as_deref()), (Some(3), Some("retry: 3")));
        // Not text, too large, or not there: only what is known.
        for other in [saved(b"\0"), saved(b"\xff"), Some(Saved { time: 2, size: 1 << 30, bytes: None }), None] {
            let c = compare(saved(b"a"), other.clone());
            assert_eq!(c.here, Some(Side { time: 1, size: 1, lines: None, first: None }));
            assert_eq!(c.there.map(|s| s.size), other.map(|s| s.size))
        }
    }
}

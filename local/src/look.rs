//! What a person wants to see: the files that were saved last, and the version of a file that is here.
use crate::{place::Place, Result, WINDOWS};
use std::{cmp::Reverse, collections::BinaryHeap};
use syncia_core::{Hash, Path};

/// Text up to this size is shown.
pub const TEXT: u64 = 256 << 10;

#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Saved {
    /// Seconds since 1970.
    pub time: i64,
    pub size: u64,
    /// `None`: too large.
    pub bytes: Option<Vec<u8>>,
}
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Recent {
    pub time: i64,
    pub path: Path,
    pub size: u64,
}
/// Windows counts tenths of a microsecond since 1601, Linux nanoseconds since 1970.
fn seconds(modified: i64) -> i64 {
    if WINDOWS {
        modified.div_euclid(10_000_000) - 11_644_473_600
    } else {
        modified.div_euclid(1_000_000_000)
    }
}

impl Place {
    /// `None`: the file is not this version any more, or cannot be read now.
    pub fn saved(&mut self, path: &Path, hash: Hash) -> Result<Option<Saved>> {
        let Some(file) = self.version(path, hash)? else { return Ok(None) };
        let sig = file.sig()?;
        let bytes = if sig.size <= TEXT { Some(file.part(0, sig.size as usize)?) } else { None };
        // It may have been written to meanwhile.
        Ok((file.sig()? == sig).then_some(Saved { time: seconds(sig.modified), size: sig.size, bytes }))
    }
    /// The newest first. `find`: only those with this in their path, in lower case.
    pub fn recent(&self, find: &str, most: usize) -> Result<Vec<Recent>> {
        let mut newest: BinaryHeap<Reverse<(i64, Path, u64)>> = BinaryHeap::new();
        self.records.each_time(|modified, size, path| {
            if newest.len() >= most && newest.peek().is_none_or(|Reverse((oldest, ..))| modified <= *oldest) {
                return;
            }
            if find.is_empty() || String::from_utf8_lossy(path).to_lowercase().contains(find) {
                newest.push(Reverse((modified, Path::new(path), size)));
                if newest.len() > most {
                    newest.pop();
                }
            }
        })?;
        Ok(newest.into_sorted_vec().into_iter().map(|Reverse((modified, path, size))| Recent { time: seconds(modified), path, size }).collect())
    }
}

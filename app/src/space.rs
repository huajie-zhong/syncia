//! The limit for old versions. They stay for 30 days of use, and nothing goes earlier unless a person says so.
use std::{collections::BTreeMap, fs, io, path::Path};
use syncia_local::Old;

/// All folders of this laptop together may take so much, and a person can allow so much more.
const STEP: u64 = 5_000_000_000;

/// The old versions take more than they may.
#[derive(Clone, PartialEq, Eq, Default, Debug, serde::Serialize, serde::Deserialize)]
pub struct Space {
    pub bytes: u64,
    pub limit: u64,
    /// The limit that a person can allow now.
    pub more: u64,
    /// Without those up to this day they take less again. `None`: all are from today, and those stay.
    pub until: Option<String>,
    /// So much that frees.
    pub frees: u64,
}
pub fn over(all: &[Old], limit: u64) -> Option<Space> {
    let bytes = all.iter().map(|o| o.today + o.days.iter().map(|d| d.1).sum::<u64>()).sum();
    if bytes <= limit {
        return None;
    }
    let mut days = BTreeMap::<&String, u64>::new();
    for (day, n) in all.iter().flat_map(|o| &o.days) {
        *days.entry(day).or_default() += n
    }
    let (mut until, mut frees) = (None, 0);
    for (day, n) in days {
        // Some room, or the same question comes again tomorrow.
        if bytes - frees <= limit / 5 * 4 {
            break;
        }
        frees += n;
        until = Some(day.clone())
    }
    Some(Space { bytes, limit, more: (bytes / STEP + 1) * STEP, until, frees })
}
/// What a person allowed.
pub fn limit(home: &Path) -> u64 {
    fs::read_to_string(home.join("limit")).ok().and_then(|n| n.trim().parse().ok()).unwrap_or(STEP)
}
pub fn allow(home: &Path, bytes: u64) -> io::Result<()> {
    crate::config::private(&home.join("limit"), bytes.to_string().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oldest_first() {
        let old = |days: &[(&str, u64)], today| Old { days: days.iter().map(|(d, n)| (d.to_string(), *n)).collect(), today };
        let all = [old(&[("2026-12-01", 10), ("2026-12-03", 30)], 5), old(&[("2026-12-02", 20), ("2026-12-03", 40)], 0)];
        let says = |limit| over(&all, limit).map(|s| (s.until, s.frees));
        let until = |day: &str, frees| Some((Some(day.to_string()), frees));
        assert_eq!(over(&all, 105), None);
        assert_eq!(says(104), until("2026-12-02", 30));
        assert_eq!(says(100), until("2026-12-02", 30));
        assert_eq!(says(80), until("2026-12-03", 100));
        assert_eq!(says(1), until("2026-12-03", 100));
        let today = [old(&[], STEP + 1)];
        assert_eq!(over(&today, STEP), Some(Space { bytes: STEP + 1, limit: STEP, more: 2 * STEP, until: None, frees: 0 }));
    }
}

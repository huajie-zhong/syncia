//! What the command line and the window tell a person, so that both ask in the same way.
use crate::{daemon::{FolderStatus, Shown, Status, TrialStatus}, folder::Trial};

/// Files that only one laptop has are one question if there are several: a folder that was deleted, for example.
pub fn questions(status: &Status) -> Vec<(&str, Vec<&Shown>)> {
    let mut out = vec![];
    for f in live(status).chain(status.folders.iter().filter(|f| f.trial.is_some())) {
        let kind = |q: &Shown| if q.here.is_none() { 0 } else if q.there.is_none() { 1 } else { 2 };
        for (k, single) in [(0, 3), (1, 3), (2, 20)] {
            let all: Vec<_> = f.questions.iter().filter(|q| !q.answered && kind(q) == k).collect();
            let size = if all.len() <= single { 1 } else { all.len() };
            out.extend(all.chunks(size).map(|q| (f.name.as_str(), q.to_vec())))
        }
    }
    out
}
/// The folders that are synced for real.
pub fn live(status: &Status) -> impl Iterator<Item = &FolderStatus> {
    status.folders.iter().filter(|f| f.trial.is_none())
}
/// So many days without a difference a trial needs.
const GOOD: u32 = 2;
/// How a trial goes. The rest of the status says what is on its way.
pub fn trial(t: &TrialStatus, shared: bool) -> String {
    match (t.clean, t.differ.len(), t.which) {
        (None, _, Trial::Real) if !shared => "Trial. On the other laptop, try the same name with an empty folder".into(),
        (None, _, Trial::Copy) if !shared => "Trial. On the other laptop, try the same name with your real folder".into(),
        (None, ..) => "Trial, not compared yet".into(),
        (_, 1, _) => "Trial: 1 file differs, and Syncia did not know it".into(),
        (_, n @ 2.., _) => format!("Trial: {n} files differ, and Syncia did not know it"),
        (Some(n), ..) if n >= GOOD => format!("Trial passed: {n} days without a difference"),
        (Some(n), ..) => format!("Trial, day {n} of {GOOD}: no difference"),
    }
}
/// The path of a file, or how many there are and in which folder.
pub fn which(files: &[&Shown]) -> String {
    let [first, rest @ ..] = files else { return String::new() };
    if rest.is_empty() {
        return first.path.clone();
    }
    let mut top = first.path.rsplit_once('/').map_or("", |x| x.0);
    while !top.is_empty() && !rest.iter().all(|q| q.path.strip_prefix(top).is_some_and(|x| x.starts_with('/'))) {
        top = top.rsplit_once('/').map_or("", |x| x.0)
    }
    format!("{} files{}{top}", files.len(), if top.is_empty() { "" } else { " in " })
}
/// How things are, as `syncia status` ends. A trial says nothing about whether it is safe to switch, so it only counts if
/// there is nothing else, and then it is never 0.
pub fn code(status: &Status) -> u8 {
    if live(status).next().is_some() {
        let folders = live(status).cloned().collect();
        return all(&Status { connected: status.connected, folders, ..Status::default() });
    }
    match all(status) {
        0 if !status.folders.is_empty() => 14,
        // What was changed in the copy waits for ever.
        11 if status.folders.iter().all(|f| !f.here.busy && f.there.is_some_and(|t| !t.busy)) => 14,
        code => code,
    }
}
fn all(status: &Status) -> u8 {
    if status.folders.iter().any(|f| f.error.is_some()) {
        1
    } else if !questions(status).is_empty() {
        13
    } else if !status.connected {
        12
    } else if status.folders.iter().all(|f| f.done) {
        0
    } else {
        11
    }
}

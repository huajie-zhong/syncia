//! What the command line and the window tell a person, so that both ask in the same way.
use crate::daemon::{Shown, Status};

/// Files that only one laptop has are one question if there are several: a folder that was deleted, for example.
pub fn questions(status: &Status) -> Vec<(&str, Vec<&Shown>)> {
    let mut out = vec![];
    for f in &status.folders {
        let kind = |q: &Shown| if q.here.is_none() { 0 } else if q.there.is_none() { 1 } else { 2 };
        for (k, single) in [(0, 3), (1, 3), (2, 20)] {
            let all: Vec<_> = f.questions.iter().filter(|q| !q.answered && kind(q) == k).collect();
            let size = if all.len() <= single { 1 } else { all.len() };
            out.extend(all.chunks(size).map(|q| (f.name.as_str(), q.to_vec())))
        }
    }
    out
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
/// How things are, as `syncia status` ends.
pub fn code(status: &Status) -> u8 {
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

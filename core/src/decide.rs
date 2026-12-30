//! What to do about one path, seen from both laptops. Pure functions, run by the leader.
use crate::{planted::planted, record::*, types::*};
use std::collections::HashSet;

fn ask(path: &Path, l: &Line, f: &Line, forget: bool) -> Option<Note> {
    let lost = if planted("unshown") { vec![] } else { l.lost.iter().chain(f.lost.iter().filter(|h| !l.lost.contains(h))).copied().collect() };
    Some(Note::Ask { path: path.clone(), leader: l.here, follower: f.here, lost, forget })
}
fn same(path: &Path, version: Version) -> Option<Note> {
    Some(Note::Same { path: path.clone(), version })
}
/// Both show the question, with the versions that are there now, and the same ones that went to history.
fn asked(l: &Line, f: &Line) -> bool {
    let known = l.lost.len() == f.lost.len() && l.lost.iter().all(|h| f.lost.contains(h));
    l.card == Some(f.here) && f.card == Some(l.here) && (known || planted("unshown"))
}
/// Confirmed once, and now on neither laptop, because power cuts took it from both.
fn missed(l: &Line, f: &Line) -> bool {
    !planted("unsaid") && l.lost.iter().chain(&f.lost).any(|&h| l.here != Some(h) && f.here != Some(h))
}
/// The answer that a person gave, on either laptop or the same on both.
fn decided(path: &Path, l: &Line, f: &Line) -> Option<Note> {
    let one = |choice: Option<Keep>, me: Side| choice.map(|c| if c == Keep::Mine { me } else { me.other() });
    let keep = match (one(l.choice, Side::Leader), one(f.choice, Side::Follower)) {
        (Some(a), Some(b)) if a != b && !planted("twice") => return None,
        (a, b) => a.or(b)?,
    };
    let against = if keep == Side::Leader { f.here } else { l.here };
    Some(Note::Decided { path: path.clone(), keep, against })
}

/// The records fit together. An ordinary change on one side needs no note.
pub(crate) fn compare(path: &Path, l: &Line, f: &Line) -> Option<Note> {
    let missed = missed(l, f);
    if l.here == f.here && !missed {
        let special = [l, f].iter().any(|x| x.card.is_some() || x.doubt || x.changed());
        return if special { same(path, l.here) } else { None };
    }
    if asked(l, f) {
        let choice = decided(path, l, f);
        // Different answers on the two laptops: ask again. An answer to an older question went with that question.
        return if choice.is_none() && (l.choice.is_some() || f.choice.is_some()) { ask(path, l, f, false) } else { choice };
    }
    if missed || l.card.is_some() || f.card.is_some() || l.doubt || f.doubt || l.changed() == f.changed() {
        return ask(path, l, f, false);
    }
    None
}

/// A question about each file that one laptop is about to delete on the other. Not if a person decided that already, or if
/// the file has a new name.
pub(crate) fn missing<'a>(lines: impl Iterator<Item = (&'a Path, &'a Line, Option<&'a Line>)> + Clone, notes: &[Note]) -> Vec<Note> {
    let noted: HashSet<&Path> = notes.iter().map(Note::path).collect();
    let new: HashSet<Hash> = lines.clone().flat_map(|(_, l, f)| [Some(l), f]).flatten().filter(|x| x.changed()).filter_map(|x| x.here).collect();
    let question = |(path, l, f): (&'a Path, &'a Line, Option<&'a Line>)| {
        let was = l.agreed??; // without a note both agree on this
        let there = Line { here: Some(was), loses: false, ..l.clone() };
        let f = f.unwrap_or(&there);
        let gone = l.here.is_none() && !f.loses || f.here.is_none() && !l.loses;
        if !gone || new.contains(&was) || noted.contains(path) {
            return None;
        }
        ask(path, l, f, false)
    };
    lines.filter_map(question).collect()
}

/// For `reconcile`: who remembers this path as deleted or replaced, and whether a missing entry means anything.
pub(crate) struct Traces {
    pub leader: bool,
    pub follower: bool,
    /// Both passed a common checkpoint, so each remembers everything since then.
    pub complete: bool,
}

/// The records do not fit together: nothing counts as a change, and the files are compared (consistency.md 5).
pub(crate) fn reconcile(path: &Path, l: &Line, f: &Line, traces: Traces) -> Option<Note> {
    let ask = ask(path, l, f, true);
    if missed(l, f) {
        return ask;
    }
    if l.here == f.here {
        return same(path, l.here);
    }
    if l.here.is_some() && f.here.is_some() {
        return ask;
    }
    let any = |test: fn(&Line) -> bool| test(l) || test(f);
    if any(|x| x.card.is_some()) && !planted("cardlost") || any(|x| x.loses) || any(|x| x.doubt) && !planted("doubt") {
        return ask;
    }
    // One of them has no such file: is it new, or was it deleted there?
    let (has, lacks, listed) = if l.here.is_some() { (l, f, traces.follower) } else { (f, l, traces.leader) };
    if matches!(lacks.agreed, Some(Some(_))) && !planted("pending") {
        return ask; // deleted there since they last met
    }
    if planted("copy") || !listed && (traces.complete || planted("pruned")) {
        return same(path, None); // never seen there. "Both had nothing" makes it an ordinary new file.
    }
    if planted("autodelete") && listed {
        return same(path, has.here);
    }
    ask
}

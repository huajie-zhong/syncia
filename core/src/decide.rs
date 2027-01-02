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
        let there = Line { here: Some(was), ..l.clone() };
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
/// Whether to ask before `n` files are deleted. `all`: how many both laptops have.
pub(crate) fn too_many(n: usize, all: impl Fn() -> usize, many: usize, few: usize) -> bool {
    n >= many && n * 2 >= all() || n >= few && n == all()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn path(i: usize) -> Path {
        Path::new(format!("{i}").as_bytes())
    }
    fn line(agreed: u8, here: Option<u8>) -> Line {
        let hash = |n| Hash([n; 32]);
        Line { here: here.map(hash), agreed: Some(Some(hash(agreed))), card: None, doubt: false, lost: vec![], loses: false, choice: None }
    }
    fn asked(all: &[(Line, Option<Line>)], notes: &[Note]) -> Vec<usize> {
        let paths: Vec<Path> = (0..all.len()).map(path).collect();
        let gone = missing(paths.iter().zip(all).map(|(p, (l, f))| (p, l, f.as_ref())), notes);
        assert!(gone.iter().all(|n| matches!(n, Note::Ask { forget: false, .. })));
        gone.iter().map(|n| paths.iter().position(|p| p == n.path()).unwrap()).collect()
    }
    #[test]
    fn a_deletion_is_asked_about() {
        let (stays, gone) = (line(1, Some(1)), line(1, None));
        assert_eq!(asked(&[(gone.clone(), None), (stays.clone(), Some(gone.clone())), (stays.clone(), None), (line(1, Some(2)), None)], &[]), [0, 1]);
        // The question says what the other laptop still has.
        let shown = |l: &Line, f| missing([(&path(0), l, f)].into_iter(), &[]).pop();
        assert!(matches!(shown(&gone, None), Some(Note::Ask { leader: None, follower: Some(h), .. }) if h == Hash([1; 32])));
        assert!(matches!(shown(&stays, Some(&gone)), Some(Note::Ask { leader: Some(h), follower: None, .. }) if h == Hash([1; 32])));
        // Never agreed on.
        let new = Line { agreed: Some(None), ..line(1, None) };
        assert!(asked(&[(new, None)], &[]).is_empty());
    }
    #[test]
    fn a_new_name_is_no_deletion() {
        let new = Line { agreed: Some(None), ..line(1, Some(1)) };
        assert!(asked(&[(line(1, None), None), (new.clone(), None)], &[]).is_empty());
        assert!(asked(&[(line(1, Some(1)), Some(line(1, None))), (Line { here: None, ..new.clone() }, Some(new))], &[]).is_empty());
    }
    #[test]
    fn what_a_person_decided_is_not_asked_about() {
        let (stays, gone) = (line(1, Some(1)), line(1, None));
        let lost = Line { loses: true, ..stays.clone() };
        assert!(asked(&[(gone.clone(), Some(lost.clone())), (lost, Some(gone.clone()))], &[]).is_empty());
        assert_eq!(asked(&[(gone.clone(), None), (gone, None)], &[Note::Same { path: path(0), version: None }]), [1]);
    }
    #[test]
    fn an_answer_counts_for_the_question_that_was_shown() {
        let hash = |n| Some(Hash([n; 32]));
        let shown = |choice, here, other| Line { card: Some(hash(other)), choice, ..line(1, Some(here)) };
        let (l, f) = (shown(Some(Keep::Mine), 2, 3), shown(None, 3, 2));
        assert!(matches!(compare(&path(0), &l, &f), Some(Note::Decided { keep: Side::Leader, against, .. }) if against == hash(3)));
        assert!(matches!(compare(&path(0), &f, &l), Some(Note::Decided { keep: Side::Follower, against, .. }) if against == hash(3)));
        // No answer yet: the question stays as it is.
        assert!(compare(&path(0), &shown(None, 2, 3), &f).is_none());
        // Another answer on each laptop, or a question that one of them showed about another version.
        for f in [shown(Some(Keep::Mine), 3, 2), shown(None, 3, 4), shown(None, 4, 2)] {
            assert!(matches!(compare(&path(0), &l, &f), Some(Note::Ask { .. })));
        }
    }
    #[test]
    fn an_answer_does_not_count_if_the_question_named_other_versions() {
        let shown = |choice, here, other, lost: [u8; 2]| Line { card: Some(Some(Hash([other; 32]))), choice, lost: lost.map(|n| Hash([n; 32])).into(), ..line(1, Some(here)) };
        let l = shown(Some(Keep::Mine), 2, 3, [2, 3]);
        assert!(matches!(compare(&path(0), &l, &shown(None, 3, 2, [3, 2])), Some(Note::Decided { .. })));
        assert!(matches!(compare(&path(0), &l, &shown(None, 3, 2, [2, 4])), Some(Note::Ask { .. })));
        assert!(!super::asked(&l, &shown(None, 3, 2, [2, 4])));
    }
    #[test]
    fn both_write_down_that_they_have_the_same() {
        let same = |x: Line| matches!(compare(&path(0), &x, &line(1, Some(1))), Some(Note::Same { .. })) && matches!(compare(&path(0), &line(1, Some(1)), &x), Some(Note::Same { .. }));
        let quiet = line(1, Some(1));
        assert!(compare(&path(0), &quiet, &quiet).is_none());
        assert!(same(Line { doubt: true, ..quiet.clone() }) && same(Line { card: Some(None), ..quiet.clone() }) && same(Line { agreed: Some(None), ..quiet }));
    }
    #[test]
    fn a_version_is_missing_only_if_neither_has_it() {
        let lost = |n| Line { lost: vec![Hash([n; 32])], ..line(1, Some(1)) };
        assert!(compare(&path(0), &line(1, Some(2)), &lost(1)).is_none() && compare(&path(0), &line(1, Some(2)), &lost(2)).is_none());
        assert!(matches!(compare(&path(0), &line(1, Some(2)), &lost(3)), Some(Note::Ask { .. })));
    }
    #[test]
    fn when_to_ask() {
        let ask = |n, all| too_many(n, || all, 100, 10);
        assert!(ask(100, 200) && ask(150, 200) && ask(10, 10));
        assert!(!ask(99, 198) && !ask(100, 201) && !ask(10, 11) && !ask(9, 9) && !ask(0, 0));
    }
}

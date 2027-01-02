//! Flushing on Windows (`local/src/files/windows.rs`), proved with Verus for any number of files, runs and power cuts.
//!
//! **Proved:** once `files::flush` says that all went well, a power cut takes nothing of what this run wrote, moved or
//! removed in both folders, nor of what `also` named. The one exception: the content of a file that nobody could open for
//! writing at that moment (`held`). Its name is safe, and Windows writes the content by itself a little later.
//!
//! **Believed:** what is said here about each call to the system, that both folders are on one disk, and that nobody else
//! changes these files meanwhile. That a power cut can still tear the newest page of the journal is not said here: for
//! that there is `harden`, and the order of its calls is checked with the core (`verify/src`).
use super::{super::{paths::*, Kind, Names, Renamed}, *};
use vstd::prelude::*;

verus! {

#[verifier::external_type_specification]
#[verifier::external_body]
pub struct ExFile(File);
#[verifier::external_type_specification]
#[verifier::external_body]
pub(super) struct ExDisk(Disk);

/// What a power cut can still do to the names and files below one folder.
pub(super) ghost struct Below {
    /// Files whose content is not written out, whichever run wrote them.
    pub loose: Set<Name>,
    /// Files whose content may be in the disk's cache only.
    pub cached: Set<Name>,
    /// It can undo that some name came or went.
    pub moved: bool,
    /// The files that this run wrote or moved.
    pub used: Set<Name>,
    /// Nobody could open them when they were to be flushed, and nothing happened to them since.
    pub held: Set<Name>,
}
pub(super) uninterp spec fn below(d: Disk) -> Below;
/// The name below the top that an open file was opened by.
pub(super) uninterp spec fn file_at(file: File) -> Name;

// ---- What is believed about each call ----

pub(super) open spec fn named(a: &Disk, b: &Disk) -> bool {
    below(*b) == Below { moved: true, ..below(*a) }
}
/// Whatever the answer is: something may have been written before it failed.
pub(super) open spec fn wrote(a: &Disk, b: &Disk, p: Name) -> bool {
    let old = below(*a);
    below(*b) == Below { loose: old.loose.insert(p), used: old.used.insert(p), held: old.held.remove(p), moved: true, ..old }
}
pub(super) open spec fn removed(a: &Disk, b: &Disk, p: Name, ok: bool) -> bool {
    let old = below(*a);
    below(*b) == if ok { Below { loose: old.loose.remove(p), cached: old.cached.remove(p), moved: true, ..old } } else { Below { moved: true, ..old } }
}
/// A file takes with it whatever is not on the disk yet, also what an earlier run wrote.
pub(super) open spec fn came(x: Below, to: Name, loose: bool, cached: bool) -> Below {
    Below {
        loose: if loose { x.loose.insert(to) } else { x.loose.remove(to) },
        cached: if cached { x.cached.insert(to) } else { x.cached.remove(to) },
        used: x.used.insert(to), held: x.held.remove(to), moved: true,
    }
}
pub(super) open spec fn left(x: Below, from: Name) -> Below {
    Below { loose: x.loose.remove(from), cached: x.cached.remove(from), moved: true, ..x }
}
pub(super) open spec fn renamed(a: &Disk, b: &Disk, a2: &Disk, b2: &Disk, from: Name, to: Name, same: bool, r: crate::Result<bool>) -> bool {
    let (loose, cached) = (below(*a).loose.contains(from), below(*a).cached.contains(from));
    if r != Ok::<bool, crate::Error>(true) {
        below(*b) == below(*a) && below(*b2) == below(*a2)
    } else if same {
        from != to && below(*b) == came(left(below(*a), from), to, loose, cached)
    } else {
        below(*b) == left(below(*a), from) && below(*b2) == came(below(*a2), to, loose, cached)
    }
}
pub(super) open spec fn replaced(a: &Disk, b: &Disk, from: Name, to: Name, ok: bool) -> bool {
    let (loose, cached) = (below(*a).loose.contains(from), below(*a).cached.contains(from));
    below(*b) == if ok { came(left(below(*a), from), to, loose, cached) } else { below(*a) }
}
/// What was below `from` is below `to`, and nothing was there before.
pub(super) open spec fn went(a: Set<Name>, b: Set<Name>, from: Name, to: Name) -> bool {
    forall|p: Name| #[trigger] b.contains(p) <==> if within(p, to) { a.contains(from + p.skip(to.len() as int)) } else { a.contains(p) && !within(p, from) }
}
pub(super) open spec fn recased(a: &Disk, b: &Disk, from: Name, to: Name, ok: bool) -> bool {
    let (x, y) = (below(*a), below(*b));
    if ok {
        &&& went(x.loose, y.loose, from, to) && went(x.cached, y.cached, from, to) && went(x.used, y.used, from, to) && went(x.held, y.held, from, to)
        &&& y.moved
    } else {
        y == x
    }
}
/// Where no file is, there is nothing to lose.
pub(super) open spec fn opened(a: &Disk, b: &Disk, path: Name, r: crate::Result<Option<File>>) -> bool {
    match r {
        Ok(Some(file)) => below(*b) == below(*a) && file_at(file) == path,
        Ok(None) => below(*b) == below(*a) && (!below(*a).loose.contains(path) || refused(path)),
        Err(e) => below(*b) == if one_file(e) { Below { held: below(*a).held.insert(path), ..below(*a) } } else { below(*a) },
    }
}
pub(super) open spec fn one_file(e: crate::Error) -> bool {
    e.one_file
}
pub(super) open spec fn flushed_file(a: &Disk, b: &Disk, file: &File, ok: bool) -> bool {
    let (old, p) = (below(*a), file_at(*file));
    below(*b) == if ok { Below { loose: old.loose.remove(p), cached: old.cached.insert(p), ..old } } else { old }
}
/// The whole disk's cache and journal.
pub(super) open spec fn emptied(a: &Disk, b: &Disk, ok: bool) -> bool {
    below(*b) == if ok { Below { cached: Set::empty(), moved: false, ..below(*a) } } else { Below { moved: true, ..below(*a) } }
}
// These change nothing on the disk, and nothing depends on what they say.
pub(super) assume_specification [Tree::before] (a: &Tree, b: &[u8]) -> crate::Result<Option<Sig>>;
pub(super) assume_specification [Tree::after] (a: &Tree, b: &[u8]) -> Option<Sig>;
pub(super) assume_specification [Tree::no] (a: &Tree, b: &[u8]) -> crate::Result<Renamed>;
pub(super) assume_specification [busy] (e: crate::Error) -> crate::Result<Renamed>;
pub(super) assume_specification [no_folder] () -> crate::Error;
pub(super) assume_specification [new_name] (path: &[u8]) -> (new: Vec<u8>)
    ensures new@ == path@ + seq![46u8, 46, 110, 101, 119];

// ---- What is proved ----

/// Between any two calls, whatever this run did and a power cut could take is on the list for the next flush.
pub(super) open spec fn listed_in(d: Disk, files: Set<Name>) -> bool {
    &&& forall|p: Name| #[trigger] below(d).used.contains(p) && below(d).loose.contains(p) ==> files.contains(p) || below(d).held.contains(p)
    &&& forall|p: Name| #[trigger] below(d).used.contains(p) ==> !refused(p)
}
pub open(super) spec fn listed(t: &Tree) -> bool {
    listed_in(t.disk, names(t.files))
}
pub open(super) spec fn also_listed(a: &Tree, b: &Tree, path: Name) -> bool {
    b.disk == a.disk && names(b.files) == names(a.files).insert(path)
}
pub(super) open spec fn done_with(d: Disk, p: Name) -> bool {
    !below(d).loose.contains(p) || below(d).held.contains(p) || refused(p)
}
pub(super) open spec fn only_flushed(a: Disk, b: Disk) -> bool {
    &&& below(b).loose.subset_of(below(a).loose)
    &&& below(a).held.subset_of(below(b).held)
    &&& below(b).used == below(a).used
}
/// Not in the memory of the laptop any more.
pub open(super) spec fn written_out(a: &Tree, b: &Tree) -> bool {
    forall|p: Name| #[trigger] below(b.disk).loose.contains(p) && (names(a.files).contains(p) || below(b.disk).used.contains(p)) ==> below(b.disk).held.contains(p) || refused(p)
}
/// A power cut takes nothing that this run did, and nothing of these files.
pub open(super) spec fn flushed(a: &Tree, b: &Tree) -> bool {
    written_out(a, b) && below(b.disk).cached.is_empty() && !below(b.disk).moved
}
pub open(super) spec fn nothing_listed(t: &Tree) -> bool {
    names(t.files).is_empty()
}
/// What was written out before is safe now.
pub open spec fn lasts(a: &Tree, b: &Tree) -> bool {
    (listed(a) ==> listed(b)) && forall|t: &Tree| #[trigger] written_out(t, a) ==> flushed(t, b)
}
/// Another name for the folder above makes no name in it one that is refused.
pub(super) proof fn respelled(p: Name, from: Name, to: Name)
    requires within(p, to), !refused(to), !refused(from + p.skip(to.len() as int)),
    ensures !refused(p),
{
    let q = from + p.skip(to.len() as int);
    let by = from.len() - to.len();
    if refused(p) {
        let (i, j) = choose|i: int, j: int| #[trigger] part(p, i, j) && (i == j || bad_name(p.subrange(i, j)));
        if i <= to.len() {
            assert forall|k: int| 0 <= k < to.len() implies #[trigger] p[k] == to[k] by {}
            good(to);
            assert(j > to.len() ==> p[to.len() as int] != 47);
            assert(j <= to.len());
            assert(i == 0 || p[i - 1] == to[i - 1]);
            assert forall|k: int| i <= k < j implies to[k] != 47 by { assert(p[k] != 47); }
            assert(part(to, i, j));
            assert(to.subrange(i, j) =~= p.subrange(i, j));
        } else {
            assert forall|k: int| to.len() <= k < p.len() implies #[trigger] p[k] == q[k + by] by {}
            assert forall|k: int| i + by <= k < j + by implies q[k] != 47 by { assert(p[k - by] != 47); }
            assert(p[i - 1] == q[i - 1 + by]);
            assert(part(q, i + by, j + by));
            assert(q.subrange(i + by, j + by) =~= p.subrange(i, j));
        }
    }
}
pub(super) proof fn recased_well(a: Disk, b: Disk, from: Name, to: Name)
    requires recased(&a, &b, from, to, true), listed_in(a, Set::empty()), !refused(to),
    ensures listed_in(b, Set::empty()),
{
    assert forall|p: Name| #[trigger] below(b).used.contains(p) implies !refused(p) by {
        if within(p, to) { respelled(p, from, to) }
    }
}

} // verus!

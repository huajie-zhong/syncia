//! Flushing on Linux (`local/src/files/linux.rs`), proved with Verus for any number of files, runs and power cuts.
//!
//! **Proved:** once `Tree::flush` says that all went well, a power cut takes nothing of what this run wrote, moved or
//! removed below this folder, nor of what `also` named, whatever earlier runs had left unflushed.
//!
//! **Believed:** what is said here about each call to the system, and that nobody else changes these files meanwhile.
use super::{super::{Kind, Renamed}, *};
use vstd::prelude::*;

verus! {

#[verifier::external_type_specification]
#[verifier::external_body]
pub struct ExOwnedFd(OwnedFd);
#[verifier::external_type_specification]
#[verifier::external_body]
pub struct ExOpen(Open);
#[verifier::external_type_specification]
#[verifier::external_body]
pub(super) struct ExDisk(Disk);
#[verifier::external_type_specification]
#[verifier::external_body]
pub(super) struct ExNames(Names);
#[verifier::external_type_specification]
pub(super) struct ExEntered(Entered);
#[verifier::external_type_specification]
pub struct ExKind(Kind);
#[verifier::external_type_specification]
pub struct ExRenamed(Renamed);
#[verifier::external_type_specification]
pub struct ExSig(Sig);

pub type Name = Seq<u8>;

/// What a power cut can still do to the names and files below one folder.
pub(crate) ghost struct Below {
    /// Files whose content or access rights it can take, whichever run wrote them.
    pub loose: Set<Name>,
    /// Folders in which it can undo that a name came or went.
    pub moved: Set<Name>,
    /// The files and folders that this run did such things to.
    pub used: Set<Name>,
    pub used_dirs: Set<Name>,
}
pub(super) uninterp spec fn below(d: Disk) -> Below;
/// The name below the top that an open folder or file was opened by.
pub(super) uninterp spec fn at(dir: OwnedFd) -> Name;
pub(super) uninterp spec fn file_at(file: Open) -> Name;
pub(super) uninterp spec fn is_link(file: Open) -> bool;
pub(super) uninterp spec fn names(n: Names) -> Set<Name>;

pub(super) open spec fn here() -> Name {
    Seq::empty()
}
pub(crate) open spec fn join(dir: Name, name: Name) -> Name {
    if dir.len() == 0 { name } else { dir + seq![47u8] + name }
}
/// A folder on the way to `path`, the top included.
pub(crate) open spec fn above(dir: Name, path: Name) -> bool {
    dir.len() < path.len() && dir == path.take(dir.len() as int) && (dir.len() == 0 || path[dir.len() as int] == 47)
}
pub(crate) open spec fn within(path: Name, dir: Name) -> bool {
    path == dir || above(dir, path)
}

/// `path[i..j]` is one of the names in it.
pub open spec fn part(path: Name, i: int, j: int) -> bool {
    &&& 0 <= i <= j <= path.len() && (i == 0 || path[i - 1] == 47) && (j == path.len() || path[j] == 47)
    &&& forall|k: int| i <= k < j ==> path[k] != 47
}
/// `..`, or what else `possible` refuses.
pub uninterp spec fn bad_name(name: Name) -> bool;
/// No file or folder is ever found or made under such a path.
pub open spec fn refused(path: Name) -> bool {
    exists|i: int, j: int| #[trigger] part(path, i, j) && (i == j || bad_name(path.subrange(i, j)))
}

// ---- What is believed about each call ----

pub(super) open spec fn entered(d: &Disk, dir: &OwnedFd, name: &[u8], r: crate::Result<Entered>) -> bool {
    let to = join(at(*dir), name@);
    match r {
        Ok(Entered::Folder(next)) => at(next) == to,
        // What is not there, nobody can lose.
        Ok(_) => forall|p: Name| #[trigger] within(p, to) ==> !below(*d).moved.contains(p) && !below(*d).loose.contains(p),
        Err(_) => true,
    }
}
pub(super) open spec fn name_changed(b: Below, dir: Name) -> Below {
    Below { moved: b.moved.insert(dir), used_dirs: b.used_dirs.insert(dir), ..b }
}
pub(super) open spec fn made(a: &Disk, b: &Disk, dir: &OwnedFd, r: crate::Result<bool>) -> bool {
    below(*b) == if r == Ok::<bool, crate::Error>(true) { name_changed(below(*a), at(*dir)) } else { below(*a) }
}
/// Whatever the answer is: something may have been written before it failed.
pub(super) open spec fn wrote(a: &Disk, b: &Disk, dir: &OwnedFd, name: &[u8]) -> bool {
    let (old, p) = (name_changed(below(*a), at(*dir)), join(at(*dir), name@));
    below(*b) == Below { loose: old.loose.insert(p), used: old.used.insert(p), ..old }
}
/// The path in a link is a part of its name.
pub(super) open spec fn linked(a: &Disk, b: &Disk, dir: &OwnedFd, name: &[u8]) -> bool {
    below(*b) == name_changed(below(*a), at(*dir))
}
pub(super) open spec fn removed(a: &Disk, b: &Disk, dir: &OwnedFd, name: &[u8], ok: bool) -> bool {
    let (old, p) = (name_changed(below(*a), at(*dir)), join(at(*dir), name@));
    below(*b) == if ok { Below { loose: old.loose.remove(p), ..old } } else { old }
}
pub(super) open spec fn removed_dir(a: &Disk, b: &Disk, dir: &OwnedFd, name: &[u8], r: crate::Result<bool>) -> bool {
    let (old, p) = (name_changed(below(*a), at(*dir)), join(at(*dir), name@));
    below(*b) == if r == Ok::<bool, crate::Error>(true) { Below { moved: old.moved.remove(p), ..old } } else { below(*a) }
}
/// A file takes with it whatever is not on the disk yet, also what an earlier run wrote.
pub(super) open spec fn renamed(a: &Disk, b: &Disk, a2: &Disk, b2: &Disk, dir: &OwnedFd, name: &[u8], to_dir: &OwnedFd, to_name: &[u8], same: bool, r: crate::Result<bool>) -> bool {
    let (from, to) = (join(at(*dir), name@), join(at(*to_dir), to_name@));
    let came = |x: Below| Below { loose: if below(*a).loose.contains(from) { x.loose.insert(to) } else { x.loose.remove(to) }, used: x.used.insert(to), ..name_changed(x, at(*to_dir)) };
    let left = Below { loose: below(*a).loose.remove(from), ..name_changed(below(*a), at(*dir)) };
    if r != Ok::<bool, crate::Error>(true) {
        below(*b) == below(*a) && below(*b2) == below(*a2)
    } else if same {
        from != to && below(*b) == came(left)
    } else {
        below(*b) == left && below(*b2) == came(below(*a2))
    }
}
pub(super) open spec fn replaced(a: &Disk, b: &Disk, dir: &OwnedFd, name: &[u8], to: &[u8], ok: bool) -> bool {
    let (from, to) = (join(at(*dir), name@), join(at(*dir), to@));
    let old = name_changed(below(*a), at(*dir));
    below(*b) == if ok { Below { loose: old.loose.remove(from).insert(to), used: old.used.insert(to), ..old } } else { below(*a) }
}
pub(super) open spec fn changed(a: &Disk, b: &Disk, file: &Open) -> bool {
    below(*b) == Below { loose: below(*a).loose.insert(file_at(*file)), used: below(*a).used.insert(file_at(*file)), ..below(*a) }
}
/// `fsync` of a file: its content and access rights are on the disk.
pub(super) open spec fn flushed_file(a: &Disk, b: &Disk, file: &Open, ok: bool) -> bool {
    below(*b) == if ok { Below { loose: below(*a).loose.remove(file_at(*file)), ..below(*a) } } else { below(*a) }
}
/// `fsync` of a folder: the names in it are.
pub(super) open spec fn flushed_dir(a: &Disk, b: &Disk, dir: &OwnedFd, ok: bool) -> bool {
    below(*b) == if ok { Below { moved: below(*a).moved.remove(at(*dir)), ..below(*a) } } else { below(*a) }
}
/// `syncfs`.
pub(super) open spec fn flushed_all(a: &Disk, b: &Disk, ok: bool) -> bool {
    below(*b) == if ok { Below { loose: Set::empty(), moved: Set::empty(), ..below(*a) } } else { below(*a) }
}
/// Where no file is, there is nothing to lose.
pub(super) open spec fn opened(d: Disk, path: Name, r: crate::Result<Option<Open>>) -> bool {
    match r {
        Ok(Some(file)) => file_at(file) == path && !refused(path) && (is_link(file) ==> !below(d).loose.contains(path)),
        Ok(None) => !below(d).loose.contains(path) || refused(path),
        Err(_) => true,
    }
}
pub open(super) spec fn read_as(a: &Tree, b: &Tree, path: Name, r: crate::Result<Option<Open>>) -> bool {
    *b == *a && opened(b.disk, path, r)
}
// These change nothing on the disk, and nothing depends on what they say.
pub(super) assume_specification [leaves] (a: &OwnedFd, b: &[u8], c: &[u8]) -> crate::Result<bool>;
pub(super) assume_specification [device] (a: &OwnedFd) -> crate::Result<u64>;
pub(super) assume_specification [look] (a: &OwnedFd, b: &[u8]) -> crate::Result<Option<(Sig, u32)>>;
pub(super) assume_specification [after] (a: &OwnedFd, b: &[u8], c: u32) -> Option<Sig>;
pub(super) assume_specification [Open::mode] (a: &Open) -> crate::Result<u32>;
pub(crate) assume_specification [crate::Error::elsewhere] () -> crate::Error;
pub(super) assume_specification [no_folder] () -> crate::Error;
pub(super) assume_specification [new_name] (path: &[u8]) -> (new: Vec<u8>)
    ensures new@ == path@ + seq![46u8, 110, 101, 119];

// ---- What is proved ----

pub(super) open spec fn listed_in(d: Disk, files: Set<Name>, dirs: Set<Name>) -> bool {
    &&& forall|p: Name| #[trigger] below(d).used.contains(p) && below(d).loose.contains(p) ==> files.contains(p)
    &&& forall|p: Name| #[trigger] below(d).used.contains(p) ==> !refused(p)
    &&& forall|p: Name| #[trigger] below(d).used_dirs.contains(p) ==> !refused(p) || p.len() == 0
    &&& forall|p: Name| #[trigger] below(d).used_dirs.contains(p) && below(d).moved.contains(p) ==> dirs.contains(p)
}
/// Between any two calls, whatever this run did and a power cut could take is on the lists for the next flush.
pub open(super) spec fn listed(t: &Tree) -> bool {
    listed_in(t.disk, names(t.files), names(t.dirs))
}
pub open(super) spec fn also_listed(a: &Tree, b: &Tree, path: Name) -> bool {
    &&& b.disk == a.disk
    &&& names(b.files) == names(a.files).insert(path)
    &&& forall|d: Name| names(a.dirs).contains(d) || #[trigger] above(d, path) ==> names(b.dirs).contains(d)
}
pub open(super) spec fn flushed(a: &Tree, b: &Tree) -> bool {
    safe(b.disk, names(a.files), names(a.dirs))
}
/// A power cut takes nothing that this run did, and nothing of these.
pub(super) open spec fn safe(d: Disk, files: Set<Name>, dirs: Set<Name>) -> bool {
    &&& forall|p: Name| #[trigger] below(d).loose.contains(p) ==> !below(d).used.contains(p) && (files.contains(p) ==> refused(p))
    &&& forall|p: Name| #[trigger] below(d).moved.contains(p) ==> !below(d).used_dirs.contains(p) && (dirs.contains(p) ==> p.len() > 0 && refused(p))
}
pub(super) open spec fn only_flushed(a: Disk, b: Disk) -> bool {
    &&& below(b).loose.subset_of(below(a).loose)
    &&& below(b).moved.subset_of(below(a).moved)
    &&& below(b).used == below(a).used
    &&& below(b).used_dirs == below(a).used_dirs
}
pub(super) open spec fn set_of(list: Seq<Vec<u8>>) -> Set<Name> {
    list.map_values(|v: Vec<u8>| v@).to_set()
}
pub(super) open spec fn taken(a: Names, b: Names, all: Vec<Vec<u8>>) -> bool {
    names(b).is_empty() && set_of(all@) == names(a)
}

/// The folder and the name in it.
pub(crate) open spec fn halves(path: Name, dir: Name, name: Name) -> bool {
    &&& forall|k: int| 0 <= k < name.len() ==> name[k] != 47
    &&& name == path && dir.len() == 0 || above(dir, path) && name == path.skip(dir.len() as int + 1) || path.len() > 0 && path[0] == 47
    &&& !refused(path) ==> join(dir, name) == path && (dir.len() > 0 ==> !refused(dir))
}
pub(crate) proof fn halved(path: Name, i: int)
    requires 0 <= i < path.len(), path[i] == 47, forall|k: int| i < k < path.len() ==> path[k] != 47,
    ensures halves(path, path.take(i), path.skip(i + 1)),
{
    assert(path.take(i) + seq![47u8] + path.skip(i + 1) =~= path);
    good(path);
    if i > 0 { good_above(path, path.take(i)) }
}
pub(super) proof fn in_list(list: Seq<Vec<u8>>)
    ensures forall|p: Name| #[trigger] set_of(list).contains(p) ==> exists|i: int| 0 <= i < list.len() && #[trigger] list[i]@ == p,
{
    assert forall|p: Name| #[trigger] set_of(list).contains(p) implies exists|i: int| 0 <= i < list.len() && #[trigger] list[i]@ == p by {
        let all = list.map_values(|v: Vec<u8>| v@);
        assert(all.contains(p));
        let i = choose|i: int| 0 <= i < all.len() && all[i] == p;
        assert(list[i]@ == p);
    }
}
pub(crate) proof fn good(path: Name)
    ensures !refused(path) ==> path.len() > 0 && path[0] != 47,
{
    if path.len() == 0 || path[0] == 47 { assert(part(path, 0, 0)); }
}
pub(crate) proof fn good_above(path: Name, dir: Name)
    requires above(dir, path), dir.len() > 0,
    ensures !refused(path) ==> !refused(dir),
{
    if refused(dir) {
        let (i, j) = choose|i: int, j: int| #[trigger] part(dir, i, j) && (i == j || bad_name(dir.subrange(i, j)));
        assert forall|k: int| 0 <= k < dir.len() implies #[trigger] path[k] == dir[k] by {}
        assert(part(path, i, j));
        assert(path.subrange(i, j) =~= dir.subrange(i, j));
    }
}
/// `a/b` and `a/b.new` are in the same folder.
pub(super) proof fn same_folder(path: Name, dir: Name, name: Name, new: Name, dir2: Name, name2: Name)
    requires halves(path, dir, name), halves(new, dir2, name2), new == path + seq![46u8, 110, 101, 119], !refused(path), !refused(new),
    ensures dir == dir2,
{
    good(path);
    good(new);
    let (i, j) = (dir.len() as int, dir2.len() as int);
    if j > 0 && i < j {
        assert(new[j] == 47);
        if i == 0 { assert(name[j] == path[j]); } else { assert(name[j - i - 1] == path[j]); }
    }
    if i > 0 && j < i {
        assert(new[i] == path[i]);
        if j == 0 { assert(name2[i] == new[i]); } else { assert(name2[i - j - 1] == new[i]); }
    }
    assert(dir =~= dir2);
}
/// The names of a path, one after the other.
pub(crate) proof fn step(path: Name, done: int, start: int, end: int)
    requires
        0 <= done <= path.len(), done == 0 || path[done] == 47, start == if done == 0 { 0 } else { done + 1 }, start <= end <= path.len(),
        end == path.len() || path[end] == 47, path.len() > 0 ==> path[0] != 47,
    ensures
        join(path.take(done), path.subrange(start, end)) == path.take(end),
        within(path, path.take(end)), done > 0 && !refused(path) ==> !refused(path.take(done)),
{
    if 0 < done < path.len() { good_above(path, path.take(done)) }
    if done == path.len() { assert(path.take(done) =~= path); }
    assert(join(path.take(done), path.subrange(start, end)) =~= path.take(end));
    assert(path.take(end).take(end) =~= path.take(end));
    if end == path.len() { assert(path.take(end) =~= path); }
}

} // verus!

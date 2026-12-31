//! Flushing on Linux (`local/src/files/linux.rs`), proved with Verus for any number of files, runs and power cuts.
//!
//! **Proved:** once `Tree::flush` says that all went well, a power cut takes nothing of what this run wrote, moved or
//! removed below this folder, nor of what `also` named, whatever earlier runs had left unflushed.
//!
//! **Believed:** what is said here about each call to the system, and that nobody else changes these files meanwhile.
use super::{super::{paths::*, Kind, Names, Renamed}, *};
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
pub(super) struct ExEntered(Entered);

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
pub(super) open spec fn here() -> Name {
    Seq::empty()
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
    ensures new@ == path@ + seq![46u8, 46, 110, 101, 119];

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
} // verus!

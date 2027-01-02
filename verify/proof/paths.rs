//! What a path is: the same for the proofs of Linux (`files.rs`) and Windows (`windows.rs`).
use super::{Kind, Names, Renamed, Sig};
use vstd::prelude::*;

verus! {

#[verifier::external_type_specification]
pub struct ExKind(Kind);
#[verifier::external_type_specification]
pub struct ExRenamed(Renamed);
#[verifier::external_type_specification]
pub struct ExSig(Sig);
#[verifier::external_type_specification]
#[verifier::external_body]
pub(crate) struct ExNames(Names);

pub type Name = Seq<u8>;

pub(crate) uninterp spec fn names(n: Names) -> Set<Name>;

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

pub(crate) open spec fn set_of(list: Seq<Vec<u8>>) -> Set<Name> {
    list.map_values(|v: Vec<u8>| v@).to_set()
}
pub(crate) open spec fn taken(a: Names, b: Names, all: Vec<Vec<u8>>) -> bool {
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
pub(crate) proof fn in_list(list: Seq<Vec<u8>>)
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
/// `a/b` and `a/b..new` are in the same folder.
pub(crate) proof fn same_folder(path: Name, dir: Name, name: Name, new: Name, dir2: Name, name2: Name)
    requires halves(path, dir, name), halves(new, dir2, name2), new == path + seq![46u8, 46, 110, 101, 119], !refused(path), !refused(new),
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

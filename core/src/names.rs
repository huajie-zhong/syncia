//! Every name that a state is made of: versions, checkpoints, signatures and batch numbers. The checker in
//! `verify/src/closed.rs` gives them other names, because the core only ever compares them, and two states that differ
//! only in names are one.
use crate::{engine::*, env::*, memdb::*, message::*, record::*, types::*};
use std::collections::BTreeMap;

pub enum Name<'a> {
    Version(&'a mut Hash),
    Point(&'a mut Id),
    File(&'a mut Sig),
    Batch(&'a mut u64),
    /// Old versions that one laptop tells the other: a set.
    Past(&'a mut Vec<(Path, Hash)>),
    /// All checkpoints that one laptop tells the other.
    Points(&'a mut Vec<Id>),
    /// Files that one laptop has something to say about.
    Odd(&'a mut Vec<Path>),
    /// The last change that was sent: is it a deletion, and its path.
    Last(&'a mut Option<(bool, Path)>),
}
pub type Each<'a> = &'a mut dyn FnMut(Name);
pub trait Names {
    fn names(&mut self, f: Each);
}
impl Names for Hash {
    fn names(&mut self, f: Each) {
        f(Name::Version(self))
    }
}
impl Names for Id {
    fn names(&mut self, f: Each) {
        f(Name::Point(self))
    }
}
impl Names for Sig {
    fn names(&mut self, f: Each) {
        f(Name::File(self))
    }
}
impl<T: Names> Names for Option<T> {
    fn names(&mut self, f: Each) {
        if let Some(x) = self {
            x.names(f)
        }
    }
}
impl<T: Names> Names for Vec<T> {
    fn names(&mut self, f: Each) {
        for x in self {
            x.names(f)
        }
    }
}
impl<T: Names> Names for (Path, T) {
    fn names(&mut self, f: Each) {
        self.1.names(f)
    }
}
macro_rules! names {
    ($($t:ident $(<$g:ident>)?: $($x:ident)*;)*) => { $(impl $(<$g: Names>)? Names for $t $(<$g>)? {
        fn names(&mut self, f: Each) {
            $(self.$x.names(f);)*
        }
    })* }
}
names! {
    Seen: sig hash;
    Row: seen agreed card lost;
    Line: here agreed card lost;
    Past: hash told;
    Put: base new;
    Offer: id notes puts;
    Open: id puts;
    Status: lines memory;
    Batch<B>: offer items memory;
    Item<B>: base new;
    Answer: id got memory;
    PackItem<B>: base new;
}
impl Names for Hello {
    fn names(&mut self, f: Each) {
        self.point.names(f);
        self.open.names(f);
        f(Name::Odd(&mut self.odd))
    }
}
impl Names for Memory {
    fn names(&mut self, f: Each) {
        f(Name::Past(&mut self.past));
        self.points.names(f)
    }
}
impl Names for Note {
    fn names(&mut self, f: Each) {
        match self {
            Note::Same { version, .. } => version.names(f),
            Note::Ask { leader, follower, lost, .. } => {
                leader.names(f);
                follower.names(f);
                lost.names(f)
            }
            Note::Decided { against, .. } => against.names(f),
        }
    }
}
impl Names for Got {
    fn names(&mut self, f: Each) {
        if let Got::Changed(v) = self {
            v.names(f)
        }
    }
}
impl Names for Points {
    fn names(&mut self, f: Each) {
        match self {
            Points::All(p) => f(Name::Points(p)),
            Points::From(p) => p.names(f),
        }
    }
}
impl<B: Names> Names for Msg<B> {
    fn names(&mut self, f: Each) {
        match self {
            Msg::Hello(m) => m.names(f),
            Msg::Status(m) => m.names(f),
            Msg::Offer(m) => m.names(f),
            Msg::Answer(m) => m.names(f),
            Msg::Turn | Msg::Done => {}
        }
    }
}
impl Names for Head {
    fn names(&mut self, f: Each) {
        self.point.names(f);
        self.offer.names(f);
        f(Name::Batch(&mut self.released))
    }
}
impl Names for At {
    fn names(&mut self, f: Each) {
        if let At::New(no, _) | At::Old(no, _) | At::Ready(no) = self {
            f(Name::Batch(no))
        }
    }
}
impl<B: Names> Names for Pack<B> {
    fn names(&mut self, f: Each) {
        f(Name::Batch(&mut self.no));
        self.id.names(f);
        self.after.names(f);
        self.items.names(f);
        self.memory.names(f)
    }
}
impl Names for MemDb {
    fn names(&mut self, f: Each) {
        self.names_now(f);
        for e in &mut self.log {
            match e {
                Entry::Past(p) => p.names(f),
                Entry::Point(id) => id.names(f),
            }
        }
    }
}
impl Names for Engine {
    fn names(&mut self, f: Each) {
        match &mut self.stage {
            Stage::Hello(hello) => hello.names(f),
            Stage::Late(_, odd) => f(Name::Odd(odd)),
            Stage::Puts(last) => f(Name::Last(last)),
            _ => {}
        }
        f(Name::Batch(&mut self.sure));
        if self.taken.is_empty() {
            return;
        }
        let taken = std::mem::take(&mut self.taken);
        let rename = |(mut at, mut sig): (At, Sig)| {
            at.names(f);
            sig.names(f);
            (at, sig)
        };
        self.taken = taken.into_iter().map(rename).collect::<BTreeMap<_, _>>()
    }
}
impl Engine {
    /// The connection is gone: the next round starts from the beginning, whatever was said.
    pub fn hang_up(&mut self) {
        self.stage = Stage::Idle
    }
    /// Forgets the signatures of old files that are gone: they are never compared again.
    pub fn forget_taken(&mut self, there: impl Fn(&At) -> bool) {
        self.taken.retain(|at, _| there(at))
    }
}
impl MemDb {
    /// All but the lists of old versions and checkpoints.
    pub fn names_now(&mut self, f: Each) {
        self.head.names(f);
        for row in self.rows.values_mut() {
            row.names(f)
        }
    }
    /// Other past versions and checkpoints. Between the two, the order means nothing, and past versions are a set.
    pub fn set_log(&mut self, points: Vec<Id>, past: Vec<Past>) {
        self.log = points.into_iter().map(Entry::Point).chain(past.into_iter().map(Entry::Past)).collect()
    }
}

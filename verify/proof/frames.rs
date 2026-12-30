//! Cutting messages into frames and joining them again (`app/src/frames.rs`), proved with Verus for messages of any
//! number and length.
//!
//! **Proved:** what arrives of a class is what was sent of it, in the same order, each message whole and with its folder,
//! up to the frame that arrived last. Every frame brings it nearer to the end, and none is longer than Noise allows.
//!
//! **Believed:** frames arrive as they were sent, in order and without gaps, or the connection ends (TCP, and the number
//! that Noise mixes into the seal of each frame); what is decompressed is what was compressed (lz4_flex).
//! Messages are not longer than `LONGEST`: a longer one ends the connection.
use super::*;
use vstd::prelude::*;

verus! {

#[verifier::external_type_specification]
pub struct ExHead(Head);

pub assume_specification<T: Default>[ std::mem::take ](x: &mut T) -> (was: T)
    ensures was == *old(x), T::default.ensures((), *final(x)),
;

/// A message: its folder and its bytes.
pub type Message = (u16, Seq<u8>);

/// Only the first message is partly sent, and never wholly: then it is gone from the queue.
pub open spec fn waits(q: Seq<Sending>) -> bool {
    forall|i: int| 0 <= i < q.len() ==> (#[trigger] q[i]).at == 0 || i == 0 && q[i].at < q[i].bytes@.len()
}
pub open spec fn message(s: Sending) -> Message {
    (s.folder, s.bytes@)
}
pub open spec fn messages(q: Seq<Sending>) -> Seq<Message> {
    q.map_values(|s: Sending| message(s))
}
pub open spec fn end_of(s: Sending) -> int {
    if s.bytes@.len() - s.at <= FRAME - HEAD { s.bytes@.len() as int } else { s.at + (FRAME - HEAD) }
}
pub open spec fn read(frame: Seq<u8>) -> Option<Head> {
    if frame.len() < HEAD || frame[0] > 2 || frame[1] > 3 {
        None
    } else {
        Some(Head { class: frame[0], last: frame[1] % 2 == 1, packed: frame[1] >= 2, folder: (frame[2] + frame[3] * 256) as u16 })
    }
}
pub open spec fn body(frame: Seq<u8>) -> Seq<u8> {
    frame.skip(HEAD as int)
}
pub open spec fn cut_from(class: u8, old: Seq<Sending>, new: Seq<Sending>, frame: Option<Vec<u8>>) -> bool {
    if old.len() == 0 {
        frame is None && new == old
    } else {
        let (first, end) = (old[0], end_of(old[0]));
        &&& frame matches Some(f)
        &&& f@.len() <= FRAME
        &&& f@.len() >= HEAD
        &&& f@[1] == 0 || f@[1] == LAST
        &&& read(f@) == Some(Head { class, last: end == first.bytes@.len(), packed: false, folder: first.folder })
        &&& body(f@) == first.bytes@.subrange(first.at as int, end)
        &&& if end == first.bytes@.len() {
            new == old.skip(1)
        } else {
            &&& new.len() == old.len()
            &&& new.skip(1) == old.skip(1)
            &&& message(new[0]) == message(first)
            &&& new[0].at == end
        }
    }
}
/// Only the mark and the bytes differ.
pub open spec fn packed_as(old: Seq<u8>, small: Seq<u8>, new: Seq<u8>) -> bool {
    &&& new.len() == HEAD + small.len()
    &&& body(new) == small
    &&& read(old) matches Some(h) ==> read(new) == Some(Head { packed: true, ..h })
}
pub open spec fn joined(old: Seq<u8>, bytes: Seq<u8>, last: bool, new: Seq<u8>, done: Result<Option<Vec<u8>>, ()>) -> bool {
    &&& done is Ok ==> old.len() + bytes.len() <= LONGEST
    &&& match done {
        Err(_) => old.len() + bytes.len() > LONGEST,
        Ok(None) => !last && new == old + bytes,
        Ok(Some(m)) => last && m@ == old + bytes && new.len() == 0,
    }
}

/// One class of one connection: what was given to it, what waits, what the other laptop has joined so far, and what
/// arrived there.
pub ghost struct Line {
    pub sent: Seq<Message>,
    pub queue: Seq<Sending>,
    pub part: Seq<u8>,
    pub came: Seq<Message>,
}
pub open spec fn right(l: Line) -> bool {
    &&& waits(l.queue)
    &&& l.sent == l.came + messages(l.queue)
    &&& l.part == if l.queue.len() == 0 { Seq::empty() } else { l.queue[0].bytes@.take(l.queue[0].at as int) }
    &&& forall|i: int| 0 <= i < l.queue.len() ==> (#[trigger] l.queue[i]).bytes@.len() <= LONGEST
}
/// Bytes and messages that are still to be sent: with nothing left, all has arrived.
pub open spec fn left(q: Seq<Sending>) -> int
    decreases q.len(),
{
    if q.len() == 0 { 0 } else { q[0].bytes@.len() - q[0].at + 1 + left(q.skip(1)) }
}
pub proof fn begins()
    ensures right(Line { sent: Seq::empty(), queue: Seq::empty(), part: Seq::empty(), came: Seq::empty() }),
{
    assert(messages(Seq::empty()) =~= Seq::<Message>::empty());
}
/// Another message is given to it.
pub proof fn push(l: Line, s: Sending)
    requires right(l), s.at == 0, s.bytes@.len() <= LONGEST,
    ensures right(Line { sent: l.sent.push(message(s)), queue: l.queue.push(s), ..l }),
{
    let q = l.queue.push(s);
    assert(messages(q) =~= messages(l.queue).push(message(s)));
    assert(l.sent.push(message(s)) =~= l.came + messages(q));
    if l.queue.len() == 0 { assert(q[0].bytes@.take(0) =~= Seq::<u8>::empty()); }
    else { assert(q[0] == l.queue[0]); }
}
/// A frame is cut, sent and joined: nothing is refused, and what arrives is what was sent, in order.
pub proof fn frame(l: Line, class: u8, queue: Seq<Sending>, f: Vec<u8>, bytes: Seq<u8>, part: Seq<u8>, done: Result<Option<Vec<u8>>, ()>)
    requires
        right(l), l.queue.len() > 0, waits(queue),
        cut_from(class, l.queue, queue, Some(f)),
        bytes == body(f@),
        joined(l.part, bytes, read(f@).unwrap().last, part, done),
    ensures
        done is Ok,
        right(Line { queue, part, came: match done { Ok(Some(m)) => l.came.push((read(f@).unwrap().folder, m@)), _ => l.came }, ..l }),
        left(queue) < left(l.queue),
{
    let (first, end) = (l.queue[0], end_of(l.queue[0]));
    assert(l.part + bytes =~= first.bytes@.take(end));
    assert(messages(l.queue) =~= seq![message(first)] + messages(l.queue.skip(1)));
    if end == first.bytes@.len() {
        assert(first.bytes@.take(end) =~= first.bytes@);
        assert(l.sent =~= l.came.push(message(first)) + messages(queue));
        assert(part =~= Seq::<u8>::empty());
        if queue.len() > 0 { assert(queue[0] == l.queue[1]); assert(queue[0].bytes@.take(0) =~= Seq::<u8>::empty()); }
        assert forall|i: int| 0 <= i < queue.len() implies (#[trigger] queue[i]).bytes@.len() <= LONGEST by { assert(queue[i] == l.queue[i + 1]); }
    } else {
        assert(messages(queue) =~= seq![message(queue[0])] + messages(queue.skip(1)));
        assert forall|i: int| 0 <= i < queue.len() implies (#[trigger] queue[i]).bytes@.len() <= LONGEST by { if i > 0 { assert(queue.skip(1)[i - 1] == l.queue.skip(1)[i - 1]); } }
    }
}
/// So with nothing left to send, all of it is there.
pub proof fn all(l: Line)
    requires right(l), l.queue.len() == 0,
    ensures l.came == l.sent,
{
    assert(messages(l.queue) =~= Seq::<Message>::empty());
    assert(l.came + messages(l.queue) =~= l.came);
}

} // verus!

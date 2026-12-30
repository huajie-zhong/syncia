//! Cuts messages into frames, the most urgent first, and joins them again on the other laptop. No sockets and no
//! threads. That every message arrives as it was sent is proved: `verify/proof/frames.rs`.
#![cfg_attr(verus_keep_ghost, allow(unused_imports))]
use std::collections::VecDeque;
#[cfg(verus_keep_ghost)]
use {proof::*, vstd::prelude::*};
#[cfg(verus_keep_ghost)]
#[path = "../../verify/proof/frames.rs"]
pub mod proof;

/// Before the bytes of a frame: class, flags, folder.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HEAD: usize = 4;
/// The largest frame: a message of Noise is not longer than 65,535 bytes, and 16 of them prove the others.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FRAME: usize = 65_519;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LAST: u8 = 1;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PACKED: u8 = 2;
/// A message that is longer ends the connection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LONGEST: usize = 1 << 30;

/// What the head of a frame says.
pub struct Head {
    pub class: u8,
    pub last: bool,
    pub packed: bool,
    pub folder: u16,
}

/// A message on its way: this many of its bytes are sent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Sending {
    pub folder: u16,
    pub bytes: Vec<u8>,
    pub at: usize,
}

/// The next frame of the first message, which leaves the queue with its last frame.
#[cfg_attr(verus_keep_ghost, verus_spec(frame =>
    requires waits(old(queue)@), class < 3,
    ensures waits(final(queue)@), cut_from(class, old(queue)@, final(queue)@, frame)
))]
pub fn cut(class: u8, queue: &mut VecDeque<Sending>) -> Option<Vec<u8>> {
    let mut first = queue.pop_front()?;
    let left = first.bytes.len() - first.at;
    let (last, n) = if left <= FRAME - HEAD { (true, left) } else { (false, FRAME - HEAD) };
    let end = first.at + n;
    let mut frame = Vec::with_capacity(HEAD + n);
    frame.push(class);
    frame.push(if last { LAST } else { 0 });
    frame.push((first.folder % 256) as u8);
    frame.push((first.folder / 256) as u8);
    frame.extend_from_slice(&first.bytes[first.at..end]);
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(body(frame@) =~= first.bytes@.subrange(first.at as int, end as int));
        assert(old(queue)@.skip(1) =~= queue@);
    }
    if !last {
        first.at = end;
        queue.push_front(first);
        #[cfg(verus_keep_ghost)]
        proof! { assert(queue@.skip(1) =~= old(queue)@.skip(1)); }
    }
    Some(frame)
}

/// The same frame with its bytes compressed.
#[cfg_attr(verus_keep_ghost, verus_spec(
    requires old(frame)@.len() >= HEAD, old(frame)@[1] == 0 || old(frame)@[1] == LAST,
    ensures packed_as(old(frame)@, small@, final(frame)@)
))]
pub fn pack(frame: &mut Vec<u8>, small: &[u8]) {
    frame[1] = if frame[1] == LAST { LAST + PACKED } else { PACKED };
    frame.truncate(HEAD);
    frame.extend_from_slice(small);
    #[cfg(verus_keep_ghost)]
    proof! { assert(body(frame@) =~= small@); }
}

/// `None`: no frame of ours. Its bytes start at `HEAD`.
#[cfg_attr(verus_keep_ghost, verus_spec(head => ensures head == read(frame@)))]
pub fn open(frame: &[u8]) -> Option<Head> {
    if frame.len() < HEAD || frame[0] > 2 || frame[1] > LAST + PACKED {
        return None;
    }
    let folder = frame[2] as u16 + frame[3] as u16 * 256;
    Some(Head { class: frame[0], last: frame[1] % 2 == 1, packed: frame[1] >= PACKED, folder })
}

/// Adds the bytes of a frame to what came before of the same class. `Ok(Some)`: the message is complete.
#[cfg_attr(verus_keep_ghost, verus_spec(done => ensures joined(old(part)@, bytes@, last, final(part)@, done)))]
pub fn join(part: &mut Vec<u8>, bytes: &[u8], last: bool) -> Result<Option<Vec<u8>>, ()> {
    if part.len() > LONGEST || bytes.len() > LONGEST - part.len() {
        return Err(());
    }
    part.extend_from_slice(bytes);
    #[cfg(verus_keep_ghost)]
    proof! { assert(part@ =~= old(part)@ + bytes@); }
    if !last {
        return Ok(None);
    }
    Ok(Some(std::mem::take(part)))
}

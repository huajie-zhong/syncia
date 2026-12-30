//! Putting files in place, and the flushes that make it last.
use crate::{engine::Engine, env::*, message::*, planted::planted, record::*, types::*};
use std::collections::BTreeMap;

pub(crate) enum Swap {
    Done,
    /// Somebody saved first.
    Edited,
    /// A program has the file open.
    Busy,
}

/// The receiver's work for one item.
pub(crate) struct Slot<'a> {
    pub path: &'a Path,
    pub base: Version,
    pub new: Version,
    pub live: At,
    pub fresh: At,
    pub old: At,
}
impl<'a> Slot<'a> {
    pub fn new<B: Body>(no: u64, i: usize, item: &'a PackItem<B>) -> Self {
        let i = i as u32;
        Slot { path: &item.path, base: item.base, new: item.version(), live: At::Live(item.path.clone()), fresh: At::New(no, i), old: At::Old(no, i) }
    }
}

impl Engine {
    pub(crate) fn commit<E: Env>(&mut self, env: &mut E, draft: Draft) -> Res<()> {
        self.unflushed = true;
        self.unsure = true;
        env.commit(draft.change)
    }
    pub(crate) fn flush_records<E: Env>(&mut self, env: &mut E) -> Res<()> {
        if self.unflushed || self.lazy {
            env.flush_records()?;
            (self.unflushed, self.lazy) = (false, false)
        }
        Ok(())
    }
    fn harden<E: Env>(&mut self, env: &mut E) -> Res<()> {
        env.harden()?;
        self.sure = env.head().released;
        self.unsure = false;
        Ok(())
    }

    /// Hash of the file as it is now. Reads it only if it changed since it was last read.
    pub(crate) fn now<E: Env>(&mut self, env: &mut E, path: &Path) -> Res<Option<Seen>> {
        let live = At::Live(path.clone());
        if self.wary && !planted("wary") {
            return env.look(&live);
        }
        let sig = env.stat(&live)?;
        match env.row(path).seen {
            Some(seen) if sig.is_some() && seen.sig == sig => Ok(Some(seen)),
            _ if sig.is_none() => Ok(None),
            _ => env.look(&live),
        }
    }
    /// Brings the rows of these paths up to date.
    pub(crate) fn refresh<E: Env>(&mut self, env: &mut E, paths: &[Path]) -> Res<()> {
        let mut draft = Draft::new(env);
        for path in paths {
            let now = self.now(env, path)?;
            draft.saw(env, path, now)
        }
        if draft.is_empty() {
            return Ok(());
        }
        self.commit(env, draft)
    }

    /// Carries out a batch from the other laptop. Depends only on the batch and on this laptop's own disk, so it does
    /// not matter how much later it runs.
    pub(crate) fn receive<E: Env>(&mut self, env: &mut E, batch: Batch<E::Body>) -> Res<Answer> {
        let Batch { offer, items, memory } = batch;
        if !items.is_empty() && self.unfinished(env).is_some() && !planted("twopacks") {
            self.checkpoint(env)? // the batch before is off its pack first
        }
        let paths: Vec<Path> = items.iter().map(|i| i.path.clone()).collect();
        self.refresh(env, &paths)?;
        let mut results = vec![];
        let mut seen = vec![];
        if !items.is_empty() {
            let items: Vec<_> = items.into_iter().map(|i| self.pack_item(env, i)).collect();
            let no = self.next_no(env)?;
            if self.unflushed && !planted("order") {
                self.flush_records(env)?; // a durable pack must not follow a lost record
            }
            let pack = Pack { no, id: offer.id, after: env.head().point, items, memory: memory.clone() };
            env.add_pack(pack.clone())?;
            env.flush_packs()?;
            self.prepare(env, &pack)?;
            for (i, item) in pack.items.iter().enumerate() {
                let slot = Slot::new(no, i, item);
                let swap = if item.refused { Swap::Edited } else { self.swap(env, &slot, &mut seen)? };
                let got = match swap {
                    Swap::Done => Got::Landed,
                    Swap::Edited => Got::Changed(slot.new),
                    Swap::Busy if planted("busy") => Got::Changed(slot.new),
                    Swap::Busy => Got::Later,
                };
                results.push((item.path.clone(), slot.new, got))
            }
        }
        let later = results.iter().any(|r| r.2 == Got::Later);

        let mut draft = Draft::new(env);
        self.merge(env, &mut draft, &memory, offer.id);
        draft.record(env, self.me, &offer, &results);
        for (path, now) in seen {
            draft.saw(env, &path, now)
        }
        draft.log(LogOp::Tell(offer.id, offer.whole));
        self.commit(env, draft)?;
        if results.is_empty() || later {
            // Without a batch on disk that says the same, the records must be.
            self.flush_records(env)?;
            if !results.is_empty() {
                self.harden(env)?
            }
        }
        let open = Open { id: offer.id, whole: offer.whole, puts: results.into_iter().map(|r| (r.0, r.1)).collect() };
        Ok(self.answer(env, &open))
    }
    pub(crate) fn prepare<E: Env>(&self, env: &mut E, pack: &Pack<E::Body>) -> Res<()> {
        for (i, item) in pack.items.iter().enumerate().filter(|x| !x.1.refused) {
            if let Some(new) = &item.new {
                env.write(&At::New(pack.no, i as u32), new)?
            }
        }
        env.ready(pack.no, &pack.items.iter().map(|i| &i.path).collect::<Vec<_>>())
    }
    fn pack_item<E: Env>(&self, env: &E, item: Item<E::Body>) -> PackItem<E::Body> {
        let row = env.row(&item.path);
        let new = item.new.as_ref().map(|b| b.hash());
        let refused = !planted("nocheck") && (row.card.is_some() || row.changed() && new != row.here());
        let base = if planted("trust") { row.agreed.flatten() } else { item.base };
        PackItem { path: item.path, base, new: item.new, refused }
    }
    /// Never the number of anything that is still on disk.
    fn next_no<E: Env>(&self, env: &mut E) -> Res<u64> {
        let used = env.leftovers()?.into_iter().map(|at| number(&at)).chain(env.packs()).max().unwrap_or(0);
        Ok(used.max(env.head().released) + 1)
    }

    /// Takes the old file out, looks at what came out, puts the new one in. Nothing is ever replaced.
    pub(crate) fn swap<E: Env>(&mut self, env: &mut E, slot: &Slot, seen: &mut Vec<(Path, Option<Seen>)>) -> Res<Swap> {
        let now = self.now(env, slot.path)?;
        seen.push((slot.path.clone(), now));
        let here = now.map(|s| s.hash);
        if here == slot.new {
            env.event(Event::Same(slot.path));
            if slot.new.is_some() && !planted("spare") {
                env.remove(&slot.fresh)?
            }
            return Ok(Swap::Done);
        }
        if here != slot.base && !planted("nocheck") {
            return Ok(Swap::Edited);
        }
        if now.is_some() {
            match env.rename(&slot.live, &slot.old)? {
                Moved::Done(_) => {}
                Moved::Busy => return Ok(Swap::Busy),
                Moved::No => return self.not_done(env, slot, seen, Swap::Edited),
            }
            // Between the last look and the rename there is always a gap, so the file that came out is what counts.
            let open = env.in_use(&slot.old)?;
            let out = env.look(&slot.old)?;
            let back = if open {
                Some(Swap::Busy)
            } else if out.map(|s| s.hash) != slot.base && !planted("nocheck") {
                Some(Swap::Edited)
            } else {
                None
            };
            if let Some(why) = back {
                env.rename(&slot.old, &slot.live)?;
                return self.not_done(env, slot, seen, why);
            }
            if let Some(sig) = out.and_then(|s| s.sig) {
                self.taken.insert(slot.old.clone(), sig);
            }
        }
        seen.push((slot.path.clone(), None));
        if let Some(hash) = slot.new {
            match env.rename(&slot.fresh, &slot.live)? {
                Moved::Done(_) if planted("sig") => {
                    let sig = env.stat(&slot.live)?;
                    seen.push((slot.path.clone(), Some(Seen { sig, hash })))
                }
                Moved::Done(sig) => seen.push((slot.path.clone(), Some(Seen { sig, hash }))),
                // Nothing can be put into this folder now. If all is as it was before, the other laptop tries again later.
                Moved::Busy => {
                    if now.is_some() {
                        env.rename(&slot.old, &slot.live)?;
                    }
                    self.not_done(env, slot, seen, Swap::Busy)?;
                    let here = seen.last().and_then(|s| s.1).map(|s| s.hash);
                    return Ok(if here == slot.base { Swap::Busy } else { Swap::Edited });
                }
                // Somebody created the file in the gap. The new one stays where it is: that is how recovery sees it.
                _ => return self.not_done(env, slot, seen, Swap::Edited),
            }
        }
        Ok(Swap::Done) // a file created from here on is an edit after this
    }
    fn not_done<E: Env>(&mut self, env: &mut E, slot: &Slot, seen: &mut Vec<(Path, Option<Seen>)>, why: Swap) -> Res<Swap> {
        let now = env.look(&slot.live)?;
        seen.push((slot.path.clone(), now));
        // The person deleted it too, in that moment.
        Ok(if now.is_none() && slot.new.is_none() { Swap::Done } else { why })
    }

    /// Files, then records, then once more, because NTFS can lose what was flushed only once.
    pub(crate) fn flush_all<E: Env>(&mut self, env: &mut E, draft: Option<Draft>) -> Res<()> {
        if !planted("early") {
            env.flush()?
        }
        if let Some(draft) = draft {
            self.commit(env, draft)?
        }
        self.flush_records(env)?;
        if !planted("early") {
            self.harden(env)?
        }
        Ok(())
    }
    /// Makes what landed last for good. Runs before the next batch, and some seconds after the last one.
    pub fn checkpoint<E: Env>(&mut self, env: &mut E) -> Res<()> {
        self.notice(env)?;
        let mut draft = Draft::new(env);
        if self.late_saves(env, &mut draft)? {
            self.commit(env, draft)?
        }
        match self.unfinished(env) {
            Some(no) => {
                self.flush_all(env, None)?;
                self.give_up(env, no)
            }
            None if self.unsure && !planted("sender") => self.flush_all(env, None),
            None => Ok(()),
        }
    }
    /// Some time later, when nothing is going on: the old files of the last batch go to history too.
    pub fn tidy<E: Env>(&mut self, env: &mut E) -> Res<()> {
        self.checkpoint(env)?;
        if env.leftovers()?.is_empty() {
            return Ok(());
        }
        self.flush_all(env, None)?;
        self.give_up(env, env.head().released)
    }
    /// The batch that is not finished on disk. There is never more than one.
    pub(crate) fn unfinished<E: Env>(&self, env: &mut E) -> Option<u64> {
        let released = env.head().released;
        env.packs().into_iter().filter(|&no| no > released).max()
    }
    /// The batch is on disk twice. That it is finished needs no flush: finishing it again changes nothing, as long as
    /// its old files are in their slots. So they go to history one checkpoint later, when the number is sure.
    pub(crate) fn give_up<E: Env>(&mut self, env: &mut E, no: u64) -> Res<()> {
        let sure = if planted("soon") { no } else { self.sure };
        env.drop_packs(self.sure)?;
        let packs = env.packs();
        let done = |of: u64| of <= sure || !packs.contains(&of);
        let mut leave = vec![];
        let mut stay = vec![];
        for (at, path) in self.old_files(env)? {
            if !done(number(&at)) {
                continue;
            }
            let open = !planted("claim") && env.in_use(&at)?;
            let late = match &path {
                Some(path) if !open && !planted("slot") => self.unknown(env, None, &at, path)?.is_some(),
                _ => false,
            };
            if open || late {
                stay.push(number(&at))
            } else {
                leave.push((at, path))
            }
        }
        let files = env.leftovers()?;
        let rest: Vec<At> = files.iter().cloned().filter(|at| !matches!(at, At::Old(..)) && done(number(at))).collect();
        let mut draft = Draft::new(env);
        // Without the old records only the files know which numbers were used, and a power cut can bring one back.
        let used = if planted("number") { 0 } else { files.iter().map(number).max().unwrap_or(0) };
        draft.head().released = no.max(used);
        let was = (self.unsure, self.unflushed);
        self.commit(env, draft)?;
        (self.unsure, self.unflushed) = was; // losing this only repeats work, so it waits for the next flush
        self.lazy = true;
        if planted("early") {
            env.flush_records()?;
            env.flush()?
        }
        for (at, path) in leave {
            self.taken.remove(&at);
            env.keep(&at, path.as_ref())?;
            self.moved = true
        }
        for at in rest {
            // The list of paths stays as long as an old file needs it.
            if matches!(at, At::Ready(no) if stay.contains(&no)) {
                continue;
            }
            // A new file that found no place after a power cut, and is named in a question: the other laptop may lose it too.
            if let At::New(no, i) = &at {
                let path = env.ready_paths(*no)?.get(*i as usize).cloned();
                let hash = env.look(&at)?.map(|s| s.hash);
                if path.as_ref().zip(hash).is_some_and(|(path, hash)| env.row(path).lost.contains(&hash)) {
                    env.keep(&at, path.as_ref())?;
                    continue;
                }
            }
            env.remove(&at)?
        }
        Ok(())
    }

    /// The old files of all batches, with the path they were taken from.
    fn old_files<E: Env>(&self, env: &mut E) -> Res<Vec<(At, Option<Path>)>> {
        let mut lists: BTreeMap<u64, Vec<Path>> = BTreeMap::new();
        let mut files = vec![];
        for at in env.leftovers()? {
            let At::Old(no, i) = at else { continue };
            if !lists.contains_key(&no) {
                let mut paths = env.ready_paths(no)?;
                if paths.is_empty() {
                    paths = env.pack(no).map_or(vec![], |p| p.items.into_iter().map(|i| i.path).collect())
                }
                lists.insert(no, paths);
            }
            files.push((at, lists[&no].get(i as usize).cloned()))
        }
        Ok(files)
    }
    /// The content of an old file, if Syncia never saw it: a program that had the file open while it was taken out
    /// saved into it afterwards. Every version that Syncia took out is in its list.
    pub(crate) fn unknown<E: Env>(&mut self, env: &mut E, draft: Option<&Draft>, old: &At, path: &Path) -> Res<Version> {
        if let Some(sig) = self.taken.get(old) {
            if env.stat(old)? == Some(*sig) {
                return Ok(None); // as it was when it came out
            }
        }
        let Some(hash) = env.look(old)?.map(|s| s.hash) else { return Ok(None) };
        let known = env.row(path).agreed == Some(Some(hash))
            || env.had(path, &hash)
            || draft.is_some_and(|d| d.had(env, path, &hash))
            || env.look(&At::Live(path.clone()))?.map(|s| s.hash) == Some(hash);
        Ok((!known && !self.torn(env, old, path)?).then_some(hash))
    }
    /// After a power cut, a file that a person had just saved can be there without its content: empty, or as large and as old
    /// as Syncia had seen it, but with something else in it. No version is lost with that.
    pub(crate) fn torn<E: Env>(&self, env: &mut E, old: &At, path: &Path) -> Res<bool> {
        if !env.crashed() || planted("torn") {
            return Ok(false);
        }
        let seen = env.row(path).seen;
        let Some(now) = env.look(old)? else { return Ok(false) };
        let (Some(sig), other) = (env.stat(old)?, seen.map(|s| s.hash) != Some(now.hash)) else { return Ok(false) };
        let same = |was: Sig| (was.size, was.modified, was.file) == (sig.size, sig.modified, sig.file);
        Ok(other && (sig.size == 0 || seen.and_then(|s| s.sig).is_some_and(same)))
    }
    /// Such a save is named in a question.
    pub(crate) fn late_saves<E: Env>(&mut self, env: &mut E, draft: &mut Draft) -> Res<bool> {
        if planted("slot") {
            return Ok(false);
        }
        let mut any = false;
        for (at, path) in self.old_files(env)? {
            let Some(path) = path else { continue };
            if let Some(hash) = self.unknown(env, Some(draft), &at, &path)? {
                let mut row = draft.row(env, &path);
                row.lose(hash);
                draft.put(&path, row);
                draft.lost_version(env, &path, hash, None);
                any = true
            } else if Some(number(&at)) != self.unfinished(env) && self.torn(env, &at, &path)? {
                env.keep(&at, Some(&path))?; // the next start could not tell any more
            }
        }
        Ok(any)
    }

    /// Empties the list of past versions when it has become too long. An older disk image then only leads to questions.
    /// All or nothing: a version that comes back and goes again is noted only once, so the newer part alone may lack it.
    /// Not while a power cut could bring back an old file that the list must explain, and not while an answer is
    /// awaited: the checkpoint that comes with it would make the empty list look complete.
    pub fn forget<E: Env>(&mut self, env: &mut E) -> Res<bool> {
        self.tidy(env)?;
        if env.head().offer.is_some() && !planted("openprune") || env.past().is_empty() || !env.leftovers()?.is_empty() {
            return Ok(false);
        }
        if self.moved {
            self.flush_all(env, None)?;
            self.moved = false
        }
        let mut draft = Draft::new(env);
        draft.log(LogOp::Forget);
        self.commit(env, draft)?;
        self.flush_records(env)?;
        Ok(true)
    }
}

pub(crate) fn number(at: &At) -> u64 {
    match at {
        At::New(no, _) | At::Old(no, _) | At::Ready(no) => *no,
        At::Live(_) | At::Kept(_) => 0,
    }
}

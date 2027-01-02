//! The first thing after a start, before the watcher and before any message.
//!
//! After a power cut there is at most one unfinished batch. It is finished file by file, only where the disk shows
//! exactly the steps of a swap. Everything else stays as it is, and what differs from the records is doubted. A power
//! cut may come at any step of this too.
use crate::{engine::Engine, env::*, land::*, planted::planted, record::*, types::*};
use std::collections::BTreeSet;

impl Engine {
    pub(crate) fn recover<E: Env>(&mut self, env: &mut E) -> Res<()> {
        if !planted("unflushed") {
            // If only the program ended, what it wrote is there but may not be on disk yet.
            env.flush_records()?;
            env.flush_packs()?
        }
        let crashed = env.crashed();
        let pack = self.unfinished(env).and_then(|no| env.pack(no));
        let mut draft = Draft::new(env);

        // Saves that went into an old file, before anything leaves its slot. Not noted yet means that nobody had time
        // to do anything after them.
        let mut came = vec![];
        for (i, item) in pack.iter().flat_map(|p| p.items.iter().enumerate()) {
            let old = At::Old(pack.as_ref().unwrap().no, i as u32);
            came.push(self.unknown(env, None, &old, &item.path)?.is_some())
        }
        if self.late_saves(env, &mut draft)? {
            self.commit(env, draft)?;
            self.flush_records(env)?;
            draft = Draft::new(env)
        }

        let (mut left, mut stuck) = (vec![], false);
        if let Some(pack) = &pack {
            (left, stuck) = self.finish_batch(env, &mut draft, pack, crashed, &came)?
        }
        self.walk(env, &mut draft, crashed && !planted("noask"))?;
        let mut named = vec![];
        for (path, new) in left {
            let mut row = draft.row(env, &path);
            // It is in place, but no record says that it came from the other laptop, where it may have changed since.
            row.doubt |= stuck && row.here() == new && !planted("landed");
            // The sender was told that this one is safe. If an ordinary change is here instead, that is all right.
            // Without a record of its arrival, a file that is gone again looks like one that never came.
            if row.doubt || new.is_some() && row.agreed.flatten().is_none() && row.here().is_none() && !planted("fleeting") {
                row.doubt = true;
                if let Some(hash) = new {
                    row.lose(hash);
                    named.push((path.clone(), new))
                }
                draft.put(&path, row)
            }
        }
        if let (true, Some(pack)) = (planted("forget"), &pack) {
            let mut early = Draft::new(env);
            early.head().released = pack.no;
            draft.head().released = pack.no;
            self.commit(env, early)?;
            env.flush_records()?
        }
        // Named in a question, and the other laptop may lose it too. Before the question is recorded: a file with an open
        // question is not looked at again after another power cut. Not through the slot of a new file: if the power went
        // now, the next repair would put it in place.
        let mut copied = false;
        for (i, item) in pack.iter().flat_map(|p| p.items.iter().enumerate()).filter(|_| !planted("unkept")) {
            let (no, all) = pack.as_ref().map(|p| (p.no, p.items.len())).unwrap();
            let slot = Slot::new(no, i, item);
            if let (Some(new), true) = (&item.new, named.contains(&(item.path.clone(), slot.new))) {
                if env.look(&slot.live)?.map(|s| s.hash) != slot.new && env.stat(&slot.fresh)?.is_none() {
                    let copy = At::Old(no, (2 * all + i) as u32);
                    env.write(&copy, new)?;
                    env.keep(&copy, Some(&item.path))?;
                    copied = true
                }
            }
        }
        if copied {
            self.flush_all(env, None)?
        }
        self.flush_all(env, Some(draft))?;
        // Later nobody can tell any more that the power cut damaged these.
        for (i, item) in pack.iter().flat_map(|p| p.items.iter().enumerate()) {
            let old = At::Old(pack.as_ref().unwrap().no, i as u32);
            if self.torn(env, &old, &item.path)? {
                env.keep(&old, Some(&item.path))?;
            }
        }
        match pack {
            Some(pack) => self.give_up(env, pack.no),
            None => Ok(()),
        }
    }

    /// Returns the new versions that could not be put in place. With `true` nothing was recorded, because a file was in
    /// use, and all of the batch is returned.
    fn finish_batch<E: Env>(&mut self, env: &mut E, draft: &mut Draft, pack: &Pack<E::Body>, crashed: bool, came: &[bool]) -> Res<(Vec<(Path, Version)>, bool)> {
        let recorded = env.points().contains(&pack.id);
        let mut results = vec![];
        let mut left = vec![];
        let mut stuck = false;
        let go = crashed || !recorded && !planted("stopped");
        let began = env.stat(&At::Ready(pack.no))?.is_some();
        if go && !began {
            self.prepare(env, pack)?
        }
        if go && began && env.ready_paths(pack.no)?.is_empty() && !planted("list") {
            env.ready(pack.no, &pack.items.iter().map(|i| &i.path).collect::<Vec<_>>())? // damaged by the power cut
        }
        for (i, item) in pack.items.iter().enumerate() {
            let slot = Slot::new(pack.no, i, item);
            let row = env.row(&item.path);
            // Recorded, but not as landed: it was refused, or decided since.
            let asked = (row.card.is_some() || recorded && row.agreed != Some(slot.new)) && !planted("asked");
            // It was in use and went back, and that rename may be lost.
            let waits = recorded && row.card.is_none() && row.agreed == Some(slot.base) && row.here() == slot.base && slot.base != slot.new;
            if crashed && waits && !item.refused && !planted("waits") {
                if env.look(&slot.live)?.is_none() && env.look(&slot.old)?.map(|s| s.hash) == slot.base {
                    env.rename(&slot.old, &slot.live)?;
                }
                continue;
            }
            let aside = At::Old(pack.no, (pack.items.len() + i) as u32);
            let swap = if item.refused || !go { Swap::Done } else { self.finish(env, item, &slot, &aside, began, asked, came[i])? };
            let got = match swap {
                Swap::Done if !item.refused => Got::Landed,
                Swap::Busy if !recorded && !planted("stuck") => {
                    // The sender was told that this one is safe, and may have lost it since.
                    if !planted("dropped") {
                        env.keep(&slot.fresh, Some(slot.path))?;
                    }
                    stuck = true;
                    continue;
                }
                Swap::Busy if !recorded => Got::Later,
                _ => Got::Changed(slot.new),
            };
            if let (Got::Changed(_), false, Some(hash)) = (&got, item.refused, slot.new) {
                left.push((item.path.clone(), Some(hash)))
            }
            // Somebody saved this one after the interrupted batch and then deleted it. Nothing else tells of that.
            if let (Got::Landed, false, Some(hash)) = (&got, recorded, row.here()) {
                if Some(hash) != slot.new && Some(hash) != row.agreed.flatten() {
                    draft.lost_version(env, &item.path, hash, None)
                }
            }
            results.push((item.path.clone(), slot.new, got))
        }
        // If the records are older than the batch, it cannot be written on top of them. Nor if a file could not be put in
        // place: the other laptop may have heard that it was. The files are compared then.
        if !recorded && !stuck && (env.head().point == pack.after || planted("behind")) {
            let batch = Offer { id: pack.id, whole: false, notes: vec![], puts: vec![] };
            if !planted("unlearned") {
                self.merge(env, draft, &pack.memory, pack.id)
            }
            draft.record(env, self.me, &batch, &results)
        } else if !recorded {
            left = results.into_iter().map(|(path, new, _)| (path, new)).collect()
        }
        Ok((left, stuck))
    }

    /// One file of an interrupted batch. `Edited`: the disk shows something that no swap leaves behind.
    /// `aside`: where the damaged new file goes. While it is there, this repair is not over, whatever interrupted it.
    fn finish<E: Env>(&mut self, env: &mut E, item: &PackItem<E::Body>, slot: &Slot, aside: &At, began: bool, asked: bool, came: bool) -> Res<Swap> {
        let hash = |seen: Option<Seen>| seen.map(|s| s.hash);
        let mut here = hash(env.look(&slot.live)?);
        let old = hash(env.look(&slot.old)?);
        let half = here.is_none() && env.stat(aside)?.is_some() && !planted("half");
        if here.is_none() && old.is_some() && old != slot.base && !half && !self.torn(env, &slot.old, slot.path)? && !planted("out") {
            if came {
                env.rename(&slot.old, &slot.live)?; // somebody's save came out, and the power went before it was put back
            }
            return Ok(Swap::Edited);
        }
        let fresh = env.stat(&slot.fresh)?.is_some();
        if here == slot.new && fresh && !asked && !planted("spare") {
            env.remove(&slot.fresh)?
        }
        if here == slot.new || asked {
            return Ok(Swap::Done); // a file with an open question is not touched
        }
        if let (true, false, false, Some(new)) = (began, fresh, half, &item.new) {
            // The new file had left its slot. What is here now is that file, damaged, or something that came later.
            let damaged = here.is_some() && env.damaged(&slot.live, new)?;
            if !damaged && !planted("noprep") {
                return Ok(Swap::Edited);
            }
            if damaged {
                if env.stat(aside)?.is_some() {
                    env.keep(aside, Some(slot.path))?; // from the same repair, before the power went once more
                }
                match env.rename(&slot.live, aside)? {
                    Moved::Done(_) => {}
                    Moved::Busy => return Ok(Swap::Busy),
                    Moved::No => return Ok(Swap::Edited),
                }
                if hash(env.look(aside)?) != here || env.in_use(aside)? {
                    env.rename(aside, &slot.live)?;
                    return Ok(Swap::Edited);
                }
                here = None
            }
        }
        let old = hash(env.look(&slot.old)?);
        if here.is_some() && old.is_some() {
            return Ok(Swap::Edited);
        }
        if let Some(new) = &item.new {
            if hash(env.look(&slot.fresh)?) != slot.new {
                env.write(&slot.fresh, new)? // it may be damaged too
            }
        }
        if here.is_some() {
            return self.swap(env, slot, &mut vec![]);
        }
        if old.is_none() && slot.base.is_some() && !half && !planted("missing") {
            return Ok(Swap::Edited); // deleted after the power cut
        }
        match env.rename(&slot.fresh, &slot.live)? {
            Moved::Done(_) => {
                env.keep(aside, Some(slot.path))?;
                Ok(Swap::Done)
            }
            Moved::No => Ok(Swap::Edited),
            Moved::Busy => {
                if old.is_some() {
                    env.rename(&slot.old, &slot.live)?;
                }
                Ok(if hash(env.look(&slot.live)?) == slot.base { Swap::Busy } else { Swap::Edited })
            }
        }
    }

    /// Looks at every file once. After a crash, whatever the records do not explain is doubted.
    fn walk<E: Env>(&mut self, env: &mut E, draft: &mut Draft, doubting: bool) -> Res<()> {
        let (Changes::All(files) | Changes::Some(files)) = env.changes()?;
        let mut paths: BTreeSet<Path> = files.into_iter().collect();
        paths.extend(env.rows().into_iter().map(|r| r.0));
        paths.extend(draft.change.rows.keys().cloned());
        for path in paths {
            let now = self.now(env, &path)?;
            let before = draft.row(env, &path).here();
            draft.saw(env, &path, now);
            if doubting {
                self.doubt(env, draft, &path, before)
            }
        }
        Ok(())
    }
    /// `before`: what was here when Syncia last looked before the crash.
    fn doubt<E: Env>(&mut self, env: &E, draft: &mut Draft, path: &Path, before: Version) {
        let mut row = draft.row(env, path);
        let here = row.here();
        if before == here && !row.doubt {
            return; // an ordinary change that Syncia had already read before the crash
        }
        let sent = draft.change.head.offer.as_ref().and_then(|o| {
            let put = o.puts.iter().find(|p| p.path == *path).map(|p| p.new);
            put.or_else(|| {
                o.notes.iter().find_map(|n| match n {
                    Note::Same { path: q, version } if q == path && !planted("base") => Some(*version),
                    // The other laptop may give up its version for the one that was here.
                    Note::Decided { path: q, .. } if q == path && !planted("chosen") => Some(before),
                    _ => None,
                })
            })
        });
        let should = sent.or(row.agreed);
        // "Agreed: nothing" also stands for "new, about to be copied", so it does not explain a missing file.
        let gone = here.is_none() && matches!(row.agreed, Some(Some(_))) && !planted("absent");
        if should == Some(here) && !gone && !row.doubt {
            return;
        }
        row.doubt |= should != Some(here) || gone;
        row.choice = None; // the answer was about what was here before
        // The other laptop may lack that version too, and that would not be agreement. A save that was never confirmed
        // and went with the power is not worth a question.
        let had = match here {
            None => should.flatten(),
            Some(_) if planted("setback") => None,
            Some(_) => row.agreed.flatten().filter(|&h| Some(h) != here),
        };
        if let (true, Some(hash)) = (row.lost.is_empty() && !planted("vanished"), had) {
            row.lose(hash)
        }
        draft.put(path, row)
    }
}

use crate::message::Got;

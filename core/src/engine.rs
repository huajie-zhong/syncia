//! One laptop. It answers messages one at a time; between two calls nothing is half done.
use crate::{decide::*, env::*, message::*, planted::planted, record::*, types::*};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Engine {
    pub(crate) me: Side,
    /// The connection. A message of an earlier one is ignored.
    session: u64,
    stage: Stage,
    /// Commits that a power cut could still take.
    pub(crate) unflushed: bool,
    /// Such a commit that may well be lost.
    pub(crate) lazy: bool,
    /// Commits that were not flushed twice yet.
    pub(crate) unsure: bool,
    /// Files went to history since the last flush.
    pub(crate) moved: bool,
    /// Batches up to this one are given up, whatever a power cut does.
    pub(crate) sure: u64,
    /// After a power cut a file can have lost its content and still look the same from outside.
    pub(crate) wary: bool,
    /// Old files as they were when they were taken out, so that they need not be read again.
    pub(crate) taken: BTreeMap<At, Sig>,
}

/// What this laptop waits for.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Stage {
    Idle,
    Hello(Hello),
    /// The answer to a batch of an earlier connection.
    Late(Known, Vec<Path>),
    /// Leader: the status. Follower: offers, and its turn.
    Next(Known),
    /// The answer to the notes, before the leader's own changes.
    Notes,
    /// The answer to this laptop's changes.
    Puts(Option<Last>),
}
/// The last change of a batch: is it a deletion, and its path.
type Last = (bool, Path);
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Known {
    /// Both have the same last checkpoint.
    known: bool,
    /// One of the two learned something from a late answer. It gets a checkpoint of its own, or a restored disk would
    /// seem to know it too.
    learned: bool,
}

impl Engine {
    /// After every start of the program, before anything else. Finishes or undoes what was interrupted.
    pub fn start<E: Env>(env: &mut E, me: Side) -> Res<Engine> {
        let mut engine = Engine { me, session: 0, stage: Stage::Idle, unflushed: false, lazy: false, unsure: true, moved: true, sure: 0, wary: env.crashed(), taken: BTreeMap::new() };
        engine.recover(env)?;
        engine.wary = false;
        Ok(engine)
    }
    /// The first start of all.
    pub fn new(me: Side) -> Engine {
        Engine { me, session: 0, stage: Stage::Idle, unflushed: false, lazy: false, unsure: false, moved: false, sure: 0, wary: false, taken: BTreeMap::new() }
    }
    pub fn idle(&self) -> bool {
        self.stage == Stage::Idle
    }

    /// Reads what changed since the last call.
    pub fn notice<E: Env>(&mut self, env: &mut E) -> Res<()> {
        match env.changes()? {
            Changes::Some(paths) => self.refresh(env, &paths),
            Changes::All(mut paths) => {
                paths.extend(env.rows().into_iter().map(|r| r.0));
                paths.sort();
                paths.dedup();
                self.refresh(env, &paths)
            }
        }
    }

    /// A round starts, on a new connection or on the same one.
    pub fn begin<E: Env>(&mut self, env: &mut E, session: u64) -> Res<Vec<Msg<E::Body>>> {
        (self.session, self.stage) = (session, Stage::Idle);
        if planted("twopacks") {
            self.notice(env)?
        } else {
            self.checkpoint(env)? // so there is never more than one unfinished batch, and records never overtake their files
        }
        let head = env.head();
        let open = head.offer.map(|o| Open { id: o.id, whole: o.whole, puts: o.puts.into_iter().map(|p| (p.path, p.new)).collect() });
        let odd = env.open_rows().into_iter().filter(|r| r.1.odd()).map(|r| r.0).collect();
        let hello = Hello { point: head.point, open, odd };
        self.stage = Stage::Hello(hello.clone());
        Ok(vec![Msg::Hello(hello)])
    }

    /// Returns what to send back. An unexpected message is ignored: the next round starts from what is on disk.
    pub fn receive_msg<E: Env>(&mut self, env: &mut E, session: u64, msg: Msg<E::Body>) -> Res<Vec<Msg<E::Body>>> {
        if session != self.session && !planted("session") {
            return Ok(vec![]);
        }
        match (self.stage.clone(), msg) {
            (Stage::Hello(mine), Msg::Hello(theirs)) => self.met(env, mine, theirs),
            (Stage::Late(mut known, odd), Msg::Answer(answer)) => {
                self.adopt(env, answer, true)?;
                known.learned = true;
                self.settled(env, known, odd)
            }
            (Stage::Next(known), Msg::Status(status)) if self.me == Side::Leader => self.lead(env, known, status),
            (Stage::Next(_), Msg::Offer(batch)) => Ok(vec![Msg::Answer(self.receive(env, batch)?)]),
            (_, Msg::Offer(batch)) if planted("session") => Ok(vec![Msg::Answer(self.receive(env, batch)?)]),
            (Stage::Notes, Msg::Answer(answer)) => {
                self.adopt(env, answer, false)?;
                self.puts(env, None)
            }
            (Stage::Puts(last), Msg::Answer(answer)) => {
                self.adopt(env, answer, false)?;
                self.puts(env, last)
            }
            (Stage::Next(_), Msg::Turn) if self.me == Side::Follower => self.puts(env, None),
            (Stage::Next(_), Msg::Done) if self.me == Side::Leader => {
                self.stage = Stage::Idle;
                Ok(vec![])
            }
            _ => Ok(vec![]),
        }
    }

    /// Both know both last checkpoints now, and draw the same conclusions.
    fn met<E: Env>(&mut self, env: &mut E, mine: Hello, theirs: Hello) -> Res<Vec<Msg<E::Body>>> {
        let (leader, follower) = if self.me == Side::Leader { (&mine, &theirs) } else { (&theirs, &mine) };
        // The batch reached the other laptop, only its answer was lost.
        let late = |from: &Hello, to: Option<Id>| from.open.as_ref().is_some_and(|o| Some(o.id) == to) && !planted("nodup");
        let leader_late = late(leader, follower.point);
        let follower_late = !leader_late && late(follower, leader.point);
        let known = Known {
            known: leader_late || follower_late || leader.point.is_some() && leader.point == follower.point || planted("blind"),
            learned: leader_late || follower_late,
        };
        let (mine_late, theirs_late) = if self.me == Side::Leader { (leader_late, follower_late) } else { (follower_late, leader_late) };
        if mine_late {
            self.stage = Stage::Late(known, theirs.odd);
            return Ok(vec![]);
        }
        let mut out = vec![];
        if theirs_late {
            out.push(Msg::Answer(self.answer(env, theirs.open.as_ref().unwrap())))
        }
        out.extend(self.settled(env, known, theirs.odd)?);
        Ok(out)
    }
    fn settled<E: Env>(&mut self, env: &mut E, known: Known, odd: Vec<Path>) -> Res<Vec<Msg<E::Body>>> {
        self.stage = Stage::Next(known);
        if known.known && env.head().offer.is_some() && !planted("stale") {
            // The other laptop is where it was before that offer, so the offer never arrived.
            let mut draft = Draft::new(env);
            draft.head().offer = None;
            self.commit(env, draft)?;
            self.flush_records(env)?
        }
        if self.me == Side::Leader {
            return Ok(vec![]);
        }
        let mut rows: BTreeMap<Path, Row> = if known.known { env.open_rows() } else { env.rows() }.into_iter().collect();
        for path in odd.into_iter().filter(|_| !planted("odd")) {
            let row = env.row(&path);
            rows.insert(path, row);
        }
        let lines = rows.into_iter().map(|(p, r)| (p, r.line())).collect();
        let memory = (!known.known).then(|| self.memory(env, true, None));
        Ok(vec![Msg::Status(Status { lines, memory, news: !env.untold(None).is_empty() })])
    }

    /// The leader compares both laptops.
    fn lead<E: Env>(&mut self, env: &mut E, known: Known, status: Status) -> Res<Vec<Msg<E::Body>>> {
        let theirs: BTreeMap<Path, Line> = status.lines.into_iter().collect();
        let rows = if known.known { env.open_rows() } else { env.rows() };
        let mut mine: BTreeMap<Path, Line> = rows.into_iter().map(|(p, r)| (p, r.line())).collect();
        for path in theirs.keys() {
            mine.entry(path.clone()).or_insert_with(|| env.row(path).line());
        }
        let traces = status.memory.as_ref().map(|m| Remembered::new(env, m));
        let mut notes = vec![];
        for (path, l) in &mine {
            let f = theirs.get(path);
            notes.extend(match &traces {
                None => {
                    // Not in the list: there it is as last agreed, and both agreed on the same.
                    let version = l.agreed.flatten();
                    let row = Row { agreed: Some(version), ..Row::default() };
                    compare(path, l, f.unwrap_or(&Line { here: version, ..row.line() }))
                }
                Some(t) => {
                    let none = Row::default().line();
                    let f = f.unwrap_or(&none);
                    reconcile(path, l, f, t.of(path, l.here.or(f.here)))
                }
            })
        }
        if traces.is_none() {
            let lines = mine.iter().map(|(path, l)| (path, l, theirs.get(path)));
            let gone = missing(lines, &notes);
            let all = || env.rows().iter().filter(|r| matches!(r.1.agreed, Some(Some(_)))).count();
            let n = gone.len();
            if n >= env.many() && n * 2 >= all() || n >= env.few() && n == all() {
                notes.extend(gone)
            }
        }
        // A deletion that the other laptop never heard of is told even if no file differs.
        let news = !planted("tell") && (status.news || !env.untold(None).is_empty());
        if notes.is_empty() && known.known && !news && (!known.learned || planted("quietly")) {
            return self.puts(env, None);
        }
        self.stage = Stage::Notes;
        self.offer(env, !known.known, notes, vec![])
    }

    /// This laptop's own changes, in as many batches as they need. `after`: where the last batch ended. Deletions come
    /// last, so that a moved file is never missing on the other laptop.
    fn puts<E: Env>(&mut self, env: &mut E, after: Option<Last>) -> Res<Vec<Msg<E::Body>>> {
        let put = |(path, row): (Path, Row)| Put { path, base: row.agreed.flatten(), new: row.here() };
        let place = |p: &Put| (p.new.is_none(), p.path.clone());
        let mut puts: Vec<Put> = env.open_rows().into_iter().filter(|(_, r)| r.card.is_none() && !r.doubt && r.changed()).map(put).collect();
        puts.sort_by_key(place);
        puts.retain(|p| after.as_ref().is_none_or(|last| place(p) > *last));
        if puts.is_empty() {
            return self.turn_over(env);
        }
        if !planted("twopacks") {
            self.checkpoint(env)? // what it received is on disk before it sends anything built on it
        }
        puts.truncate(env.room(&puts).max(1));
        self.stage = Stage::Puts(puts.last().map(place));
        self.offer(env, false, vec![], puts)
    }
    fn turn_over<E: Env>(&mut self, _: &mut E) -> Res<Vec<Msg<E::Body>>> {
        Ok(if self.me == Side::Leader {
            self.stage = Stage::Next(Known { known: true, learned: false });
            vec![Msg::Turn]
        } else {
            self.stage = Stage::Idle;
            vec![Msg::Done]
        })
    }

    /// The number is on disk before the batch leaves, and is never offered twice.
    fn offer<E: Env>(&mut self, env: &mut E, whole: bool, notes: Vec<Note>, puts: Vec<Put>) -> Res<Vec<Msg<E::Body>>> {
        let id = match env.head().offer {
            Some(old) if planted("reuse") => old.id,
            _ => env.random(),
        };
        let offer = Offer { id, whole, notes, puts };
        let memory = self.memory(env, whole, Some(id));
        let mut draft = Draft::new(env);
        draft.head().offer = Some(offer.clone());
        draft.log(LogOp::Tell(id, whole));
        self.commit(env, draft)?;
        self.flush_records(env)?;
        let mut items = vec![];
        for put in &offer.puts {
            let new = if put.new.is_some() { env.read(&At::Live(put.path.clone()))? } else { None };
            // Only what still is what was offered.
            if new.as_ref().map(|b| b.hash()) == put.new || new.is_some() && planted("body") {
                items.push(Item { path: put.path.clone(), base: put.base, new })
            }
        }
        Ok(vec![Msg::Offer(Batch { offer, items, memory })])
    }

    /// What became of a batch from the other laptop, from the records alone, so that it can be said again later.
    pub(crate) fn answer<E: Env>(&self, env: &E, open: &Open) -> Answer {
        let got = |(path, new): &(Path, Version)| {
            let row = env.row(path);
            let got = match row.card {
                Some(_) => Got::Changed(row.here()),
                None if row.agreed == Some(*new) => Got::Landed,
                None => Got::Later,
            };
            (path.clone(), got)
        };
        Answer { id: open.id, got: open.puts.iter().map(got).collect(), memory: self.memory(env, open.whole, Some(open.id).filter(|_| !planted("again"))) }
    }
    /// The sender records what the receiver did.
    fn adopt<E: Env>(&mut self, env: &mut E, answer: Answer, late: bool) -> Res<()> {
        let Some(offer) = env.head().offer.filter(|o| o.id == answer.id) else { return Ok(()) };
        let mut got: BTreeMap<Path, Got> = answer.got.into_iter().collect();
        let results: Vec<_> = offer.puts.iter().map(|p| (p.path.clone(), p.new, got.remove(&p.path).unwrap_or(Got::Later))).collect();
        let mut draft = Draft::new(env);
        // A doubt from a power cut since then stays, unless the comparison was about the version that is here now, and
        // no other version is missing.
        let doubts: Vec<Path> = env.open_rows().into_iter().filter(|(_, r)| r.doubt && late && !planted("unask")).map(|r| r.0).collect();
        draft.record(env, self.me, &offer, &results);
        for path in doubts {
            let mut row = draft.row(env, &path);
            if !row.lost.is_empty() || !offer.notes.iter().any(|n| matches!(n, Note::Same { path: p, version } if *p == path && *version == row.here())) {
                row.doubt = true;
                draft.put(&path, row)
            }
        }
        self.merge(env, &mut draft, &answer.memory, offer.id);
        self.commit(env, draft)
    }

    /// `whole`: everything. Otherwise what the other laptop may not know yet, and what it was told in batch `again`.
    fn memory<E: Env>(&self, env: &E, whole: bool, again: Option<Id>) -> Memory {
        let past = if whole { env.past() } else { env.untold(again) };
        let mut past: Vec<_> = past.into_iter().map(|p| (p.path, p.hash)).collect();
        // An agreed file that is gone or changed is about to be in the list. After a power cut the other laptop may
        // have agreed on something else, so it must hear of this too.
        past.extend(env.open_rows().into_iter().filter_map(|(path, r)| match r.agreed {
            Some(Some(old)) if r.here() != Some(old) && (whole || !planted("unequal")) => Some((path, old)),
            _ => None,
        }));
        let points = if whole { Points::All(env.points()) } else { Points::From(env.first_point()) };
        Memory { past, points }
    }
    /// Afterwards both remember the same: every version that either of them knew, complete since a checkpoint that both
    /// had passed.
    pub(crate) fn merge<E: Env>(&self, env: &E, draft: &mut Draft, other: &Memory, id: Id) {
        if planted("merge") {
            return;
        }
        for (path, hash) in &other.past {
            draft.lost_version(env, path, *hash, Some(id))
        }
        draft.log(match &other.points {
            Points::All(points) => LogOp::KeepPoints(points.clone()),
            Points::From(first) => LogOp::From(*first),
        })
    }

    /// A person answers a question. Carried out in the next round, on whichever laptop it was given.
    pub fn choose<E: Env>(&mut self, env: &mut E, path: &Path, keep: Keep) -> Res<bool> {
        self.choose_all(env, &[(path.clone(), keep)])
    }
    /// `false`: there is no question about any of them.
    pub fn choose_all<E: Env>(&mut self, env: &mut E, answers: &[(Path, Keep)]) -> Res<bool> {
        self.refresh(env, &answers.iter().map(|a| a.0.clone()).collect::<Vec<_>>())?;
        let mut draft = Draft::new(env);
        for (path, keep) in answers {
            let mut row = draft.row(env, path);
            if row.card.is_some() {
                row.choice = Some(*keep);
                draft.put(path, row)
            }
        }
        if draft.is_empty() {
            return Ok(false);
        }
        self.commit(env, draft)?;
        self.flush_records(env)?;
        Ok(true)
    }
}

/// What both laptops remember of paths, for `reconcile`.
struct Remembered {
    leader: HashSet<(Path, Option<Hash>)>,
    follower: HashSet<(Path, Option<Hash>)>,
    complete: bool,
}
impl Remembered {
    fn new(env: &impl Store, theirs: &Memory) -> Self {
        let points = env.points();
        let complete = matches!(&theirs.points, Points::All(p) if p.iter().any(|x| points.contains(x)));
        // The path counts, whatever its content was: the version that comes back may be one that nobody listed.
        let key = |path: Path, hash: Hash| (path, planted("content").then_some(hash));
        let leader = env.past().into_iter().map(|p| key(p.path, p.hash)).collect();
        let follower = theirs.past.iter().map(|p| key(p.0.clone(), p.1)).collect();
        Remembered { leader, follower, complete }
    }
    fn of(&self, path: &Path, version: Version) -> Traces {
        let key = (path.clone(), version.filter(|_| planted("content")));
        Traces { leader: self.leader.contains(&key), follower: self.follower.contains(&key), complete: self.complete }
    }
}

//! Every step of the core from any records that there can be.
//!
//! The rules in `proof/rules.py` are proved for any number of steps, any order of faults and any earlier state of each laptop.
//! What is left to show is that the core follows them wherever it can be. So this does not go from state to state: it starts
//! from every pair of records that the proof allows, whatever led there, and each step from there must be one of the rules
//! (`proof/compare.py`). It is the step of an induction, and there is nothing that could grow.
use super::*;

/// What the two know of each other's checkpoints.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fit { /** The same last one. */ Same, /** Another one, and one before that both have. */ Common, None, /** This one is older, as after an old disk came back: the other one has passed its last checkpoint and gone on. */ Behind(usize), /** One of them has no records any more. */ Lost(usize), Both }
const FITS: [Fit; 8] = [Fit::Same, Fit::Common, Fit::None, Fit::Behind(0), Fit::Behind(1), Fit::Lost(0), Fit::Lost(1), Fit::Both];
#[derive(Clone, Debug)]
struct Has { row: Row, past: u8 }
fn other() -> Path { others()[0].clone() }
/// Every row, with versions up to one more than `top`. They only differ in which of them are the same.
fn rows(top: u8, want: &mut dyn FnMut(&Row) -> bool, f: &mut dyn FnMut(Row, u8)) {
    let next = |top: u8| (2..=top + 1).map(move |c| (Some(hash(c)), top.max(c)));
    let with = |top: u8| [(None, top)].into_iter().chain(next(top));
    for (here, top) in with(top) { for (agreed, top) in [(None, top)].into_iter().chain(with(top).map(|x| (Some(x.0), x.1))) {
        for (card, top) in [(None, top)].into_iter().chain(with(top).map(|x| (Some(x.0), x.1))) { if !want(&Row { agreed, card, ..Row::default() }) { continue } for (lost, top) in with(top) { for doubt in [false, true] { for loses in [false, true] {
            for choice in [None, Some(Keep::Mine), Some(Keep::Theirs)] {
                // Nothing agreed is asked about (`prove.py`), and an answer needs a question.
                if card.is_none() && (agreed.is_none() || choice.is_some()) { continue }
                f(Row { seen: here.map(|h| Seen { sig: Some(super::sig(1)), hash: h }), agreed, card, doubt, lost: lost.into_iter().collect(), loses, choice }, top)
            }
        } } } }
    } }
}
fn lost(top: u8, f: &mut dyn FnMut(Row, u8)) {
    let all = |top: u8| [None].into_iter().chain((2..=top + 1).map(|c| Some(hash(c)))); let more = |top: u8, v: Version| v.map_or(top, |h| top.max(text(Some(h))));
    for here in all(top) { let top = more(top, here); for lost in all(top) { let top = more(top, lost); for doubt in [false, true] { f(Row { seen: here.map(|h| Seen { sig: Some(super::sig(1)), hash: h }), doubt, lost: lost.into_iter().collect(), ..Row::default() }, top) } } }
}
/// `prove.py`, `fits`: what is proved of two states with the same last checkpoint.
fn proved(a: &Row, b: &Row) -> bool { a.agreed == b.agreed || a.agreed.is_some() && b.agreed.is_some() && (a.card.is_some() || b.card.is_some()) }
/// What is true of every row: nothing agreed is asked about, and an answer needs a question.
fn fine(r: &Row) -> bool { r.card.is_some() || r.agreed.is_some() && r.choice.is_none() }
/// What the batch `o` from `x` left in the row of the one that received it, for as long as it is the last one there.
fn left(o: &Offer, x: &Row, agreed: Option<Version>, card: bool) -> bool {
    if let Some(p) = o.puts.iter().find(|p| p.path == path(0)) { return agreed == Some(p.new) && !card || agreed == x.agreed }
    match o.notes.iter().find(|n| matches!(n, Note::Same { path: p, .. } | Note::Ask { path: p, .. } | Note::Decided { path: p, .. } if *p == path(0))) {
        Some(Note::Same { version, .. }) => agreed == Some(*version) && !card,
        // With a question open before they may have agreed on different things, and that stays.
        Some(Note::Ask { forget, .. }) => card && if *forget { agreed.is_none() } else { agreed.is_some() == x.agreed.is_some() },
        Some(Note::Decided { against, .. }) => agreed == Some(*against) && !card,
        // Not even a row, or there would be a note.
        None => if o.whole { agreed == Some(None) && !card && x.agreed == agreed && x.card.is_none() } else { card == x.card.is_some() && (agreed == x.agreed || card && agreed.is_some() && x.agreed.is_some()) },
    }
}
/// Whether `offers` has this batch, if `r` is the row of its sender now. So nothing that the core sends is missing in that list.
fn can(o: &Offer, x: usize, r: &Row) -> bool {
    let this = path(0); let puts: Vec<_> = o.puts.iter().filter(|p| p.path == this).collect(); let notes: Vec<_> = o.notes.iter().filter(|n| matches!(n, Note::Same { path, .. } | Note::Ask { path, .. } | Note::Decided { path, .. } if *path == this)).collect();
    // Made up in `rounds`: a batch that is not looked at again.
    if puts.iter().any(|p| p.base == p.new) { return true }
    match (&puts[..], &notes[..]) {
        ([p], []) => !o.whole && r.card.is_none() && r.agreed == Some(p.base),
        ([], []) => !o.whole || x == 0 && r.card.is_none() && r.agreed == Some(None),
        ([], [n]) => x == 0 && match n { Note::Same { .. } => true, Note::Decided { .. } => !o.whole, Note::Ask { forget, .. } => *forget || !o.whole },
        _ => false,
    }
}
/// Everything that a batch can say about the file. Notes are from the leader.
fn offers(x: usize, r: &Row, top: u8) -> Vec<(Offer, u8)> {
    let mut out = vec![]; let name = |c: u8| (c > 0).then(|| hash(c)); let all = || [0].into_iter().chain(2..=top + 1); let make = |whole, notes, puts| Offer { id: Id(9), whole, notes, puts };
    if let (None, Some(base)) = (r.card, r.agreed) { for c in all() { if name(c) != base { out.push((make(false, vec![], vec![Put { path: path(0), base, new: name(c) }]), top.max(c))) } } }
    // Only about another file.
    out.push((make(false, vec![], vec![Put { path: other(), base: None, new: Some(hash(DEAD)) }]), top));
    if x == 1 { return out }
    out.push((make(false, vec![], vec![]), top)); if r.card.is_none() && r.agreed == Some(None) { out.push((make(true, vec![], vec![]), top)) }
    for c in all() {
        for whole in [false, true] { out.push((make(whole, vec![Note::Same { path: path(0), version: name(c) }], vec![]), top.max(c))) }
        for keep in SIDES { out.push((make(false, vec![Note::Decided { path: path(0), keep, against: name(c) }], vec![]), top.max(c))) }
        // Which version the leader had then makes no difference any more: only the follower wrote that down.
        for (whole, forget) in [(false, false), (false, true), (true, true)] { for lost in [vec![], r.lost.clone()] { if lost.is_empty() || !r.lost.is_empty() && !out.is_empty() { out.push((make(whole, vec![Note::Ask { path: path(0), leader: r.here(), follower: name(c), lost, forget }], vec![]), top.max(c))) } } }
    }
    out
}
impl World {
    /// What must be true before a step and after it: if it is true of all pairs here, and every step keeps it, it is always true.
    fn sound(&self) -> Result<(), String> {
        let rows = [self.row(0), self.row(1)]; let head = |l: usize| &self.l[l].db.last().unwrap().head;
        for l in 0..2 {
            if !fine(&rows[l]) { return Err(format!("a row that cannot be: {:?}", rows[l])) }
            if head(l).point.is_none() && (rows[l].agreed != Some(None) || rows[l].card.is_some()) { return Err("something is agreed without a checkpoint".into()) }
            if let Some(o) = &head(l).offer { if !can(o, l, &rows[l]) { return Err(format!("a batch that is not in `offers`: {o:?}")) } if head(1 - l).point == Some(o.id) && !left(o, &rows[l], rows[1 - l].agreed, rows[1 - l].card.is_some()) { return Err("the batch left something else".into()) } }
        }
        if head(0).point.is_some() && head(0).point == head(1).point && !proved(&rows[0], &rows[1]) { return Err("the same checkpoint, but not the same agreed".into()) }
        Ok(())
    }
    /// The offer of `x` has been received, and the answer was lost.
    fn late(may: May, fit: Fit, has: [&Has; 2], x: usize, o: &Offer, late: bool) -> World {
        let mut w = World::pair(may, fit, has); let before = follow::state(w.l[x].db.last().unwrap(), 0);
        w.l[x].db[0].head.offer = Some(o.clone()); let y = &mut w.l[1 - x].db[0]; let past: Vec<Past> = y.past().cloned().map(|mut p| { if p.told.is_some() { p.told = Some(o.id) } p }).collect();
        // Both keep the checkpoints that both have, and this one.
        let points = match fit { Fit::Same | Fit::Common | Fit::Behind(_) => vec![Id(1), o.id], _ => vec![o.id] }; y.set_log(points, past); y.head.point = Some(o.id);
        let done = Some(follow::state(y, 0)); w.before.as_mut().unwrap().sent.push(Sent { id: o.id, by: x, before, said: follow::words(o, 0), done, late }); w
    }
    fn pair(may: May, fit: Fit, has: [&Has; 2]) -> World {
        let mut w = World::new(may); w.is.clear();
        for l in 0..2 {
            let points: &[u128] = match (fit, l) { (Fit::Same, _) => &[1], (Fit::Common, 0) => &[1, 2], (Fit::Common, _) => &[1, 3], (Fit::Behind(x), _) => if x == l { &[1] } else { &[1, 2] }, (Fit::Lost(x), _) if x == l => &[], (Fit::Both, _) => &[], _ => &[l as u128 + 1] };
            let x = &mut w.l[l]; let h = has[l]; let at = points.last().map(|p| Id(*p)); let mut db = MemDb::default();
            let mut c = Change { log: points.iter().map(|p| LogOp::Pass(Id(*p))).collect(), head: syncia_core::Head { point: at, ..Default::default() }, ..Change::default() };
            if h.past > 0 { c.log.push(LogOp::Had(Past { path: path(0), hash: hash(DEAD), told: at.filter(|_| h.past == 2) })) }
            c.rows.insert(path(0), h.row.clone()); db.apply(c); x.db = vec![db];
            x.files = h.row.seen.iter().map(|s| (live(), File { c: text(Some(s.hash)), n: 1, firm: true, bad: false })).collect(); x.safe = x.files.clone();
        }
        w
    }
    /// With every content that the file of `l` can have. Only those that something has make a difference, and one that nothing has.
    fn all_live(&self, l: usize) -> Vec<World> {
        let mut w = self.clone(); w.any = false; let mut some = BTreeSet::new();
        w.clone().all_names(true, &mut |n| match n { Name::Version(h) if named(h) => drop(some.insert(text(Some(*h)))), Name::Past(x) => some.extend(x.iter().map(|x| x.1).filter(named).map(|h| text(Some(h)))), _ => {} });
        some.insert((2..=LAST).find(|c| !some.contains(c)).unwrap()); let n = w.new_write(); let mut all = vec![(0, n)]; all.extend(some.into_iter().map(|c| (c, n)));
        if let (true, Some(s)) = (self.any, w.row(l).seen) { all.push((text(Some(s.hash)), s.sig.unwrap().modified)) }
        let bad = if w.may.damage && w.l[l].log.is_empty() { 2 } else { 1 };
        all.into_iter().flat_map(|(c, n)| (0..if c == 0 { 1 } else { bad }).map(move |b| (c, n, b == 1))).map(|(c, n, bad)| { let mut w = w.clone(); let calm = w.l[l].log.is_empty() && self.any;
            w.log(l, if c > 0 { Op::Put(live(), File { c: if bad { 90 } else { c }, n, firm: calm, bad }) } else { Op::Remove(live()) }); if calm { w.l[l].log.clear(); w.l[l].safe = w.l[l].files.clone() } w }).collect()
    }
    /// The program is off: whatever the file is, it can be anything else before the start, and after a power cut.
    fn forget_live(&mut self, l: usize) {
        self.any = true; let x = &mut self.l[l]; x.files.remove(&live()); (x.event, x.all) = (false, true);
        while let Some((Op::Put(a, _) | Op::Remove(a), _)) = x.log.last() { if *a != live() { break } x.log.pop(); }
        if !x.log.iter().any(|(op, _)| matches!(op, Op::Move(a, _) if *a == live())) { x.safe.remove(&live()); }
    }
    /// The batch that is under way to `y` has one more file, before this one or after it.
    fn with_another(&mut self, y: usize, first: bool) {
        let path = others()[!first as usize].clone();
        for m in &mut self.wire[y] { if let Msg::Offer(b) = m {
            let (at, n) = if first { (0, 0) } else { (b.offer.puts.len(), b.items.len()) }; let new = Some(hash(OTHER));
            b.offer.puts.insert(at, Put { path: path.clone(), base: None, new }); b.items.insert(n, Item { path: path.clone(), base: None, new: Some(Blob(OTHER)) });
        } }
    }
    /// A copy in history of what a batch brings is kept apart from others: `took` asks for it.
    fn plain_but(mut self, y: usize) -> Self {
        let new: Vec<u8> = self.l[y].packs.iter().flat_map(|p| p.0.items.iter().filter(|i| i.path == path(0)).filter_map(|i| i.version())).map(|h| text(Some(h))).collect();
        for c in new { self.is.insert(c, Is::Owed); } let mut w = self.plain(); w.is.clear(); w
    }
    /// After a repair, also one that was interrupted: what a batch brought is not taken for a change that somebody made here, and this laptop has each version of it that a question names: the other one may lose its own in a power cut a moment later.
    fn took(&self, v: &World, y: usize) -> Result<(), String> {
        let (was, now) = (&self.l[y], &v.l[y]); let Some(row) = now.db.last().map(|d| d.row(&path(0))) else { return Ok(()) };
        if self.engine[y].is_some() { return Ok(()) } let over = v.engine[y].is_some();
        for (p, _) in &was.packs { for i in p.items.iter().filter(|i| i.path == path(0) && !i.refused) {
            let new = i.version(); let old = was.db.last().unwrap(); let has = |d: &MemDb| d.points().any(|x| x == p.id); let recorded = has(now.db.last().unwrap());
            // Given up before: whoever replaced or deleted it since then wanted that.
            let open = p.no > old.head.released || !old.row(&path(0)).lost.iter().any(|h| new == Some(*h));
            // Interrupted, and with an open question the next repair does not look at it again.
            if let Some(h) = new.filter(|h| (over || recorded && (row.card.is_some() || row.agreed != Some(new))) && open && row.lost.contains(h) && self.row(y).here() != Some(*h)) { if !now.files.values().any(|f| f.c == text(Some(h)) && !f.bad) { return Err("a question names a version that this laptop does not have".into()) } }
            // Somebody may also have saved the very same while the new file still waited, or is in history. And whoever deletes what was named wants it gone.
            let landed = self.live(y) != text(new) || !was.files.iter().any(|(a, f)| *a != live() && f.c == text(new));
            if landed && p.no > old.head.released && !has(old) && !recorded && self.row(y).here() != new && row.here() == new && row.agreed != Some(new) && row.card.is_none() && !row.doubt { return Err("what a batch brought counts as a change that was made here".into()) }
        } }
        Ok(())
    }
    fn step_calm(&mut self, s: Step) { let mut r = Run { script: vec![], at: Cell::new(0), sizes: RefCell::new(vec![]), may: May::default(), others: Cell::new(0), exits: vec![], dirty: false, calls: 0 }; self.step(&s, &mut r) }
    /// Until `x` has read the answer.
    fn first_answer(self, x: usize, tried: &mut u64) -> Result<(), String> {
        self.sound()?; let may = self.may; let mut open = vec![]; self.run(Step::Begin(0), may, "", &mut open); let mut next = vec![]; for (_, w) in open { w.run(Step::Begin(1), may, "", &mut next) }
        while let Some((_, w)) = next.pop() { *tried += 1; if let Err(why) = w.sound() { return Err(format!("{why}\n   {}", w.line())) }
            if w.l[x].db.last().unwrap().head.offer.is_none() { if w.l[x].db.last().unwrap().head.point != Some(Id(9)) { return Err("the answer was not read".into()) } continue }
            let Some(l) = [1 - x, x].into_iter().find(|l| !w.wire[*l].is_empty()) else { return Err(format!("no answer\n   {}", w.line())) }; w.run(Step::Deliver(l), may, "", &mut next) }
        Ok(())
    }
    /// All ways in which the synchronization can go on. `stale`: only until the batch that never arrived is withdrawn.
    fn whole_round(self, stale: bool, tried: &mut u64) -> Result<(), String> {
        let may = self.may; let mut open = vec![]; self.run(Step::Begin(0), may, "", &mut open); let mut next = vec![]; for (_, w) in open { w.run(Step::Begin(1), may, "", &mut next) }
        let mut n = 0;
        while let Some((_, w)) = next.pop() { n += 1; if n > 1000 { return Err("does not end".into()) } *tried += 1; if let Err(why) = w.sound() { return Err(format!("{why}\n   {}", w.line())) } if stale && w.l.iter().all(|x| x.db.last().unwrap().head.offer.is_none()) { continue } if let Some(l) = (0..2).find(|l| !w.wire[*l].is_empty()) { w.run(Step::Deliver(l), may, "", &mut next) } else if !w.over() { return Err(format!("a round does not end\n   {}", w.line())) } }
        Ok(())
    }
}
/// An answer that comes in a later connection, for every pair of records with such a batch between them. What follows it is a pair of `rounds`.
fn answers(bug: &'static str, threads: usize) -> (u64, u64, BTreeSet<String>, Option<String>) {
    let may = May { follow: true, each: 0, ..May::default() }; let count = std::env::var("COUNT").is_ok(); let full = std::env::var("FULL").is_ok(); let next = std::sync::atomic::AtomicUsize::new(0);
    let outs: Vec<_> = std::thread::scope(|s| (0..threads).map(|_| s.spawn(|| {
        syncia_core::plant(bug); let (mut pairs, mut tried, mut at, mut bad) = (0u64, 0u64, 0, None); let mut lines = BTreeSet::new(); let mut mine = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // With `gone` it had no records when it sent the batch.
        for (x, gone) in [(0, false), (1, false), (0, true)] { let first: &dyn Fn(&mut dyn FnMut(Row, u8)) = if gone { &|f| lost(1, f) } else { &|f| rows(1, &mut |_| true, f) }; first(&mut |a, top| {
            // The answer to a question goes with the question, and nothing asks for it before.
            if a.choice.is_some() { return }
            at += 1; if at - 1 != mine { return } mine = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            for (o, top) in offers(x, &a, top) { if gone && !o.whole { continue } let note = o.puts.is_empty();
                rows(top, &mut |r| left(&o, &a, r.agreed, r.card.is_some()), &mut |b, _| {
                    // What the answer says comes from what is there, what is agreed and the question (`answer`). `FULL` tries the rest too.
                    if b.choice.is_some() || !full && (b.doubt || b.loses || !b.lost.is_empty()) { return }
                    for fit in if gone { [Some(Fit::Lost(0)), None, None, None] } else if o.whole { [Some(Fit::Common), Some(Fit::None), Some(Fit::Behind(0)), Some(Fit::Behind(1))] } else { [Some(Fit::Same), None, None, None] }.into_iter().flatten() { for p in 0..2 { for q in if full { 0..3 } else { 0..2 } { for late in [false, true] {
                        if !late && a.doubt && !note { continue } pairs += 1; if count { continue }
                        let (p, q) = (Has { row: a.clone(), past: p }, Has { row: b.clone(), past: q }); let w = World::late(may, fit, if x == 0 { [&p, &q] } else { [&q, &p] }, x, &o, late);
                        if let Err(why) = w.first_answer(x, &mut tried) { bad.get_or_insert(why); }
                    } } } }
                })
            }
            lines.extend(follow::take().0.into_iter().map(|x| x.0));
        }) }
        (pairs, tried, lines, bad)
    })).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
    outs.into_iter().fold((0, 0, BTreeSet::new(), None), |mut a, b| { a.0 += b.0; a.1 += b.1; a.2.extend(b.2); a.3 = a.3.or(b.3); a })
}
/// The program starts, whatever is in the records and in the file, after a stop, a power cut or with content that was damaged.
fn starts(bug: &'static str, _: usize) -> (u64, u64, BTreeSet<String>, Option<String>) {
    let may = May { follow: true, each: 0, ..May::default() }; let (mut pairs, mut tried, mut bad) = (0, 0, None); syncia_core::plant(bug);
    for x in 0..2 { for lost_ in [false, true] { let mut one = |a: Row, top: u8| {
        let mut all = vec![(None, top)]; all.extend(offers(x, &a, top).into_iter().map(|(o, t)| (Some(o), t)));
        for (o, top) in all { for past in if lost_ { 0..2 } else { 0..3 } { for c in [0, 1].into_iter().chain(2..=top + 1) { for crashed in [false, true] { for bad_ in [false, true] {
            // 1: it is as it was last read.
            let seen = a.seen.map(|s| s.hash); if c == 1 && seen.is_none() || bad_ && (c == 0 || !crashed) { continue } pairs += 1;
            let has = Has { row: a.clone(), past }; let mut w = World::pair(may, if lost_ { Fit::Lost(x) } else { Fit::Same }, [&has, &has]); w.engine = [None, None];
            let l = &mut w.l[x]; l.db[0].head.offer = o.clone(); l.all = true; l.crashed = crashed;
            l.files = match c { 0 => Files::new(), 1 => [(live(), File { c: if bad_ { 90 } else { text(seen) }, n: 1, firm: true, bad: bad_ })].into(), c => [(live(), File { c, n: 2, firm: true, bad: bad_ })].into() }; l.safe = l.files.clone();
            let mut out = vec![]; w.run(Step::Start(x), may, "", &mut out);
            for (_, w) in out { tried += 1; if let Err(why) = w.sound() { bad.get_or_insert(format!("{why}\n   {}", w.line())); } }
        } } } } }
    }; if lost_ { lost(1, &mut one) } else { rows(1, &mut |_| true, &mut one) } } }
    (pairs, tried, follow::take().0.into_iter().map(|x| x.0).collect(), bad)
}
/// With `TRACE`: the state that each one came from first.
static FROM: std::sync::Mutex<BTreeMap<u128, (u128, String)>> = std::sync::Mutex::new(BTreeMap::new());
/// A batch with the file arrives at `y`, and anything goes wrong on `y`, in any order and any number of times: the program ends, the
/// power goes, files are damaged, somebody saves. Then all is quiet for one synchronization.
fn lands(bug: &'static str, threads: usize, elsewhere: bool) -> (u64, u64, BTreeSet<String>, Option<String>) {
    let faults = May { follow: true, each: 1, stop: [std::env::var("NOSTOP").is_err(); 2], cut: [std::env::var("NOCUT").is_err(); 2], damage: std::env::var("DAMAGE").is_ok(), save: [std::env::var("DURING").is_ok(); 2], during: std::env::var("DURING").is_ok(), others: std::env::var("AMONG").is_ok() && !elsewhere, ..May::default() };
    let calm = May { follow: true, each: 0, others: faults.others, ..May::default() }; let secs = std::env::var("SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(u64::MAX); let start = std::time::Instant::now(); let open = std::env::var("OPEN").is_ok(); let trace = std::env::var("TRACE").is_ok();
    let mut from: Vec<(usize, World)> = vec![]; syncia_core::plant(bug);
    // The batch is about another file, and nothing of this one may change.
    if elsewhere { for y in 0..2 { rows(1, &mut |_| true, &mut |b, top| { if b.doubt || b.loses || b.choice.is_some() || !b.lost.is_empty() { return } { let _ = top; let a = &b;
        let has = |r: &Row| Has { row: r.clone(), past: 0 }; let (p, q) = (has(a), has(&b)); let mut w = World::pair(calm, Fit::Same, if y == 1 { [&p, &q] } else { [&q, &p] }); let x = &mut w.l[1 - y];
        let head = x.db[0].head.clone(); x.db[0].apply(Change { rows: [(other(), Row { seen: Some(Seen { sig: Some(super::sig(1)), hash: hash(LAST) }), ..Row::default() })].into(), log: vec![], head }); x.files.insert(At::Live(other()), File { c: LAST, n: 1, firm: true, bad: false }); x.safe = x.files.clone();
        w.step_calm(Step::Begin(0)); w.step_calm(Step::Begin(1));
        for _ in 0..20 { if w.wire[y].iter().any(|m| matches!(m, Msg::Offer(b) if !b.offer.puts.is_empty())) { from.push((y, w)); break } let Some(l) = (0..2).find(|l| !w.wire[*l].is_empty()) else { break }; w.step_calm(Step::Deliver(l)) }
    } }) } }
    for y in 0..if elsewhere { 0 } else { 2 } { rows(1, &mut |r| r.agreed.is_some() && r.card.is_none(), &mut |b, top| {
        // Neither takes part in how a batch lands.
        if b.doubt || b.loses || !b.lost.is_empty() || b.seen.map(|s| s.hash) != b.agreed.flatten() { return }
        let base = b.agreed.unwrap(); for c in [0].into_iter().chain(2..=top + 1) { let new = (c > 0).then(|| hash(c)); if new == base { continue }
            // What it was when it said so to the other one: unchanged, or the same change.
            for same in [false, true] { let here = if same { new } else { base }; if b.lost.iter().any(|h| new != Some(*h) && here != Some(*h)) { continue }
                let see = |v: Version| v.map(|h| Seen { sig: Some(super::sig(1)), hash: h }); let has = |r: Row| Has { row: r, past: 0 };
                let (a, b) = (has(Row { seen: see(new), agreed: b.agreed, ..Row::default() }), has(Row { seen: see(here), ..b.clone() }));
                let mut w = World::pair(calm, Fit::Same, if y == 1 { [&a, &b] } else { [&b, &a] }); let mut n = 0;
                w.step_calm(Step::Begin(0)); w.step_calm(Step::Begin(1));
                while n < 20 { n += 1; if w.wire[y].iter().any(|m| matches!(m, Msg::Offer(b) if !b.offer.puts.is_empty())) { from.push((y, w)); break } let Some(l) = (0..2).find(|l| !w.wire[*l].is_empty()) else { break }; w.step_calm(Step::Deliver(l)) }
            }
        }
    }) }
    let mut seen: HashSet<u128> = HashSet::default(); let mut now: Vec<(usize, World)> = vec![]; let (mut tried, mut lines, mut bad) = (0, BTreeSet::new(), None);
    for (y, mut w) in from { w.may = faults; w.left = 1; w.hands = 1; w.is.clear(); let empty = { let mut w = w.clone(); for m in &mut w.wire[y] { if let Msg::Offer(b) = m { b.items.clear() } } w }; for w in [w, empty] { for first in if faults.others { vec![None, Some(true), Some(false)] } else { vec![None] } { let mut w = w.clone(); if let Some(first) = first { w.with_another(y, first) } let w = w.plain(); if seen.insert(w.key()) { now.push((y, w)) } } } }
    let mut all = now.len() as u64; eprintln!("  {all} batches");
    while !now.is_empty() && bad.is_none() && start.elapsed().as_secs() < secs {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let outs: Vec<(Vec<(usize, u128, World)>, u64, Vec<(String, String)>, Option<String>)> = std::thread::scope(|s| (0..threads).map(|_| { let (now, seen, next) = (&now, &seen, &next); s.spawn(move || {
            syncia_core::plant(bug); let (mut new, mut tried, mut bad) = (vec![], 0, None); let mut mine: HashSet<u128> = HashSet::default();
            let mut seen_in = |v: World, y: usize, new: &mut Vec<(usize, u128, World)>| { let v = v.plain_but(y); let k = v.key(); if !seen.contains(&k) && mine.insert(k) { new.push((y, k, v)) } };
            while let Some((y, w)) = now.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) { let y = *y; let (mut out, mut odd) = (vec![], None::<String>); let mut faults = faults; if w.tired > 0 { faults.stop = [false; 2] } let faults = faults;
                let hold = |v: World| -> Vec<World> { if !open || v.live(y) == 0 { return vec![v] } [None, Some(0), Some(1)].into_iter().map(|h| { let mut v = v.clone(); v.l[y].held = h.map(|h| (live(), h)); v }).collect() };
                if w.engine[y].is_none() { for v in w.all_live(y).into_iter().flat_map(hold) { let n = out.len(); v.run(Step::Start(y), faults, "", &mut out); for (_, x) in &out[n..] { if let Err(why) = v.took(x, y) { odd.get_or_insert(format!("{why}\nfrom {}\n  to {}\nthat is", v.line(), x.line())); } } } }
                else if !w.wire[y].is_empty() { for v in [w.clone()].into_iter().chain(if elsewhere { vec![] } else { w.all_live(y) }).flat_map(hold) { v.run(Step::Deliver(y), faults, "", &mut out) } }
                else {
                    for v in [w.clone()].into_iter().chain(w.all_live(y)).flat_map(hold) { v.run(Step::Begin(y), faults, "", &mut out) }
                    w.run(Step::Tidy(y), faults, "", &mut out); if faults.stop[y] { out.push(("stop".into(), w.clone().stop(y))) } let mut cuts = vec![]; if faults.cut[y] { w.clone().cut(y, faults.damage, &mut cuts) } out.extend(cuts.into_iter().map(|w| ("cut".into(), w)))
                }
                for (what, mut v) in out { tried += 1; v.l[y].held = None; if let Some(why) = odd.take() { bad.get_or_insert_with(|| { let mut t = vec![format!("{what}: {}", v.line())]; let mut k = w.key(); while let Some((p, l)) = FROM.lock().unwrap().get(&k).cloned() { t.push(l); k = p } t.reverse(); format!("{why}\n{}\n", t.join("\n")) }); } if v.engine[y].is_none() || !v.wire[1 - y].is_empty() { v.hang_up() } v.is.clear(); v.made.clear(); v.shaken = false; v.left = 1; v.hands = 1;
                    // The program does not end again before all that it did before is on the disk: the list of what a power cut can take would never end.
                    v.tired = (v.l[y].db.len() > 1 || !v.l[y].log.is_empty()) as u8 & (v.engine[y].is_none() as u8 | w.tired); if let Err(why) = v.sound() { bad.get_or_insert(format!("{why}\n   {}\n   {}", w.line(), v.line())); } 
                    // Of the versions that a question must name one is enough here: the core asks whether there is one, and adds one.
                    for d in &mut v.l[y].db { let mut r = d.row(&path(0)); if r.lost.len() > 1 { r.lost.truncate(1); let head = d.head.clone(); d.apply(Change { rows: [(path(0), r)].into(), log: vec![], head }) } }
                    if v.engine[y].is_none() { v.forget_live(y) }
                    // Without anything of a batch on the disk it is one of the pairs in `rounds` and `starts`.
                    let x = &v.l[y]; if x.packs.is_empty() && v.wire[y].is_empty() && x.held.is_none() && x.files.keys().chain(x.safe.keys()).all(|a| matches!(a, At::Live(_) | At::Kept(_))) { continue } if trace { let k = v.clone().plain_but(y).key(); let l = format!("{what}: {}", v.line()); FROM.lock().unwrap().entry(k).or_insert((w.key(), l)); } seen_in(v, y, &mut new) }
            }
            (new, tried, follow::take().0, bad)
        }) }).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
        now.clear(); for (new, t, l, b) in outs { tried += t; lines.extend(l.into_iter().map(|x| x.0)); bad = bad.or(b); for (y, k, w) in new { if seen.insert(k) { now.push((y, w)) } } }
        all += now.len() as u64; eprintln!("  {} s: {} new, {all} states, {} different steps", start.elapsed().as_secs(), now.len(), lines.len());
    }
    if !now.is_empty() { bad.get_or_insert("not finished".into()); }
    (all, tried, lines, bad)
}
/// One synchronization among any number of other files (`others`), or with an edit between any two messages. What such a thing does
/// does not depend on doubts, answers and lost versions, which `rounds` has tried with everything: they are left out here.
fn simple(bug: &'static str, threads: usize, may: May) -> (u64, u64, BTreeSet<String>, Option<String>) {
    let may = May { follow: true, ..may }; let mut all: Vec<(Fit, Row, Row)> = vec![]; let plain = |r: &Row| !r.doubt && !r.loses && r.choice.is_none() && r.lost.is_empty();
    for fit in FITS { let mut first = |a: Row, top: u8| if plain(&a) { let mut second = |b: Row, _: u8| if plain(&b) && (fit != Fit::Same || proved(&a, &b)) && (!(may.others && may.each > 0) || fit == Fit::Same && a == b) { all.push((fit, a.clone(), b)) }; if matches!(fit, Fit::Lost(1) | Fit::Both) { lost(top, &mut second) } else { rows(top, &mut |_| true, &mut second) } }; if matches!(fit, Fit::Lost(0) | Fit::Both) { lost(1, &mut first) } else { rows(1, &mut |_| true, &mut first) } }
    let next = std::sync::atomic::AtomicUsize::new(0); let all = &all; let next = &next;
    let outs: Vec<_> = std::thread::scope(|s| (0..threads).map(|_| s.spawn(move || {
        syncia_core::plant(bug); let mut seen: HashSet<u128> = HashSet::default(); let (mut tried, mut bad) = (0u64, None);
        while let Some((fit, a, b)) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let mut w = World::pair(may, *fit, [&Has { row: a.clone(), past: 0 }, &Has { row: b.clone(), past: 0 }]); w.left = may.each;
            // One of them may still wait for an answer when somebody saves.
            if may.each > 0 { for (x, r) in [a, b].into_iter().enumerate() { for o in [None].into_iter().chain(offers(x, r, [a, b].iter().flat_map(|r| [r.here(), r.agreed.flatten(), r.card.flatten()]).map(text).max().unwrap().max(1)).into_iter().map(|o| Some(o.0))) {
                let mut w = w.clone(); w.l[x].db[0].head.offer = o; if w.sound().is_err() { continue }
                let mut out = vec![]; for (_, w) in w.acts(x) { w.run(Step::Begin(x), may, "", &mut out) } for (_, w) in out { tried += 1; if let Err(why) = w.sound() { bad.get_or_insert(format!("{why}\n   {}", w.line())); } }
            } } }
            let mut new = |out: Vec<(String, World)>, now: &mut Vec<World>| for (_, mut w) in out {
                tried += 1; if let Err(why) = w.sound() { bad.get_or_insert(format!("{why}\n   {}", w.line())); }
                w.is.clear(); w.made.clear(); for l in 0..2 { w.rest(l) } let w = w.plain(); if seen.insert(w.key()) { now.push(w) }
            };
            let (mut out, mut open, mut now) = (vec![], vec![], vec![]); w.run(Step::Begin(0), may, "", &mut out); new(out, &mut open);
            for w in open { let mut out = vec![]; w.run(Step::Begin(1), may, "", &mut out); new(out, &mut now) }
            while let Some(w) = now.pop() {
                let Some(l) = (0..2).find(|l| !w.wire[*l].is_empty()) else { continue };
                let mut out = vec![]; w.runs(Step::Deliver(l), may, &mut out); out.extend(w.acts(1 - l));
                // A person answers in the middle of it. The core takes the answer whenever it comes.
                if may.answer { for x in 0..2 { let r = w.row(x); if w.engine[x].is_some() && r.card.is_some() && r.choice.is_none() { for keep in [Keep::Mine, Keep::Theirs] { w.run(Step::Answer(x, keep), may, "", &mut out) } } } }
                new(out, &mut now)
            }
        }
        (tried, follow::take().0, bad)
    })).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
    outs.into_iter().fold((all.len() as u64, 0, BTreeSet::new(), None), |mut a, b| { a.1 += b.0; a.2.extend(b.1.into_iter().map(|x| x.0)); a.3 = a.3.or(b.2); a })
}
pub fn part(name: &str, bug: &'static str, threads: usize) -> (u64, u64, BTreeSet<String>, Option<String>) {
    match name { "same" => rounds(bug, threads, true), "other" => rounds(bug, threads, false), "answers" => answers(bug, threads), "starts" => starts(bug, threads), "lands" => lands(bug, threads, false), "elsewhere" => lands(bug, threads, true), "others" => simple(bug, threads, May { others: true, ..May::default() }), "both" => simple(bug, threads, May { others: true, save: [true; 2], each: 1, ..May::default() }), "decisions" => simple(bug, threads, May { answer: true, each: 1, ..May::default() }), "edits" => simple(bug, threads, May { save: [true; 2], each: 1, ..May::default() }), _ => panic!("same, other, answers, starts, lands, elsewhere, others, both, edits or decisions") }
}
/// One synchronization of every pair: with the same last checkpoint, or with others. How many pairs, how many steps, and the different ones.
fn rounds(bug: &'static str, threads: usize, same: bool) -> (u64, u64, BTreeSet<String>, Option<String>) {
    let may = May { follow: true, each: 0, ..May::default() }; let full = std::env::var("FULL").is_ok(); let count = std::env::var("COUNT").is_ok(); let every = std::env::var("EVERY").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let outs: Vec<_> = std::thread::scope(|s| (0..threads).map(|_| s.spawn(|| {
        syncia_core::plant(bug); let (mut pairs, mut tried, mut at, mut bad) = (0u64, 0u64, 0, None); let mut lines = BTreeSet::new(); let mut mine = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        for fit in FITS { if same != (fit == Fit::Same) { continue }
            let first: &dyn Fn(&mut dyn FnMut(Row, u8)) = if matches!(fit, Fit::Lost(0) | Fit::Both) { &|f| lost(1, f) } else { &|f| rows(1, &mut |_| true, f) };
            first(&mut |a, top| {
                at += 1; if at - 1 != mine { return } mine = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed); if at % every != 0 { return }
                // Then `reconcile` looks neither at an answer nor at what was told, and it is all told again. `FULL` tries them all the same.
                let short = fit != Fit::Same && !full;
                let mut second = |b: Row, _: u8| {
                    if fit == Fit::Same && !proved(&a, &b) || short && (a.choice.is_some() || b.choice.is_some()) { return }
                    let pasts = |l: usize| match fit { Fit::Same => 0..2, Fit::Lost(x) if x == l => 0..2, Fit::Both => 0..2, _ => if short { 0..2 } else { 0..3 } };
                    for p in pasts(0) { for q in pasts(1) {
                        pairs += 1; if count { continue }
                        // One of them, or both after an old disk came back, may still have a batch that never arrived: what is in it is not looked at again.
                        for stale in 0..if p + q == 0 && a.choice.is_none() && b.choice.is_none() { 4 } else { 1 } {
                            let mut w = World::pair(may, fit, [&Has { row: a.clone(), past: p }, &Has { row: b.clone(), past: q }]);
                            for l in 0..2 { if stale >> l & 1 == 1 { w.l[l].db[0].head.offer = Some(Offer { id: Id(8 + l as u128), whole: false, notes: vec![], puts: vec![Put { path: path(0), base: None, new: None }] }) } }
                            if let Err(why) = w.whole_round(stale > 0 && same, &mut tried) { bad.get_or_insert(why); }
                        }
                    } }
                };
                if matches!(fit, Fit::Lost(1) | Fit::Both) { lost(top, &mut second) } else { rows(top, &mut |r| fit != Fit::Same || proved(&a, r), &mut second) }
                lines.extend(follow::take().0.into_iter().map(|x| x.0));
            })
        }
        (pairs, tried, lines, bad)
    })).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
    outs.into_iter().fold((0, 0, BTreeSet::new(), None), |mut a, b| { a.0 += b.0; a.1 += b.1; a.2.extend(b.2); a.3 = a.3.or(b.3); a })
}

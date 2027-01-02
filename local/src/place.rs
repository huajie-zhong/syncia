//! One laptop: the synced folder and what Syncia keeps beside it.
use crate::{
    git::{format::Oid, state::{item, join, Item, Repo}, worktrees::Link},
    ignore::{Rules, LIST},
    files::{self, absolute, boot, flush_dir, prepare_program, Body, Clock, Kind, Lease, Renamed, Tree},
    os::{self, fs, thread, time::{Instant, SystemTime, UNIX_EPOCH}},
    packs::{self, Packs},
    records::Records,
    watch::{Marks, Watch},
    Error, Result, WINDOWS,
};
use std::{cell::{Cell, RefCell}, collections::{BTreeMap, BTreeSet, HashMap}, path::Path as File, time::Duration};
use syncia_core::{At, Body as _, Change, Changes, Disk, Engine, Env, Hash, Head, Id, LogOp, Moved, Pack, Past, Path, Put, Res, Row, Seen, Side, Sig, Stop, Store};

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// How long a file that keeps changing is read again before Syncia goes on without it.
    pub patience: Duration,
    pub packs: u64,
    /// Files over this size are fetched in blocks and not kept in memory.
    pub large: u64,
    /// Renames on NTFS that move its journal past everything that matters. Fewer only in tests without power cuts.
    pub pads: u32,
    /// From this size on, the log of the database is moved into it.
    pub log: u64,
    /// Do not rely on times that differ for any two writes. Only for tests.
    pub coarse: bool,
    /// Nothing in the synced folder is ever changed, not even flushed: `trial.rs`.
    pub read_only: bool,
}
impl Default for Options {
    fn default() -> Self {
        Options { patience: Duration::from_secs(2), packs: packs::SIZE, large: 1 << 20, pads: 200, log: 4 << 20, coarse: false, read_only: false }
    }
}

pub struct Place {
    pub(crate) root: Tree,
    pub(crate) side: Tree,
    watch: Option<Watch>,
    /// The next look is at everything.
    pub(crate) all: bool,
    /// Files that differ from the records and were not looked at yet.
    pub(crate) pending: BTreeSet<Path>,
    /// The person's own list. What an earlier one ignored stays ignored until nothing else is open: `take_rules`.
    rules: Vec<Rules>,
    /// The list is another one now, so nothing is looked at until `take_rules`.
    stale: bool,
    /// Files that changed in the last minutes. Only used on Windows.
    recent: HashMap<Path, Instant>,
    /// The path of `root`, and what was there at the start.
    pub(crate) at: std::path::PathBuf,
    id: Vec<u8>,
    /// The path of `side`.
    pub(crate) beside: std::path::PathBuf,
    packs: Packs,
    pub(crate) records: Records,
    pub(crate) options: Options,
    pub(crate) crashed: bool,
    clock: Clock,
    /// The time of day when a file was last found settled.
    wall: Cell<SystemTime>,
    /// When this was opened: for each clock, and as the time of a file.
    opened: (Instant, SystemTime, i64),
    /// How far the clock was behind at most, seen from then. Somebody may set it while Syncia runs.
    behind: Cell<Duration>,
    fine: bool,
    /// Where files went in history.
    kept: HashMap<u64, Vec<u8>>,
    /// How much each earlier day of history has.
    pub(crate) measured: crate::history::Measured,
    /// Files that could not be read or moved when Syncia last tried.
    pub(crate) denied: BTreeSet<Path>,
    /// Every repository, by its folder.
    pub(crate) repos: BTreeMap<Vec<u8>, Repo>,
    /// Those of them that are worktrees.
    pub(crate) links: BTreeMap<Vec<u8>, Link>,
    /// Folders with a file `.git`: a worktree, or a submodule.
    pub(crate) splits: BTreeMap<Vec<u8>, crate::git::state::Split>,
    pub(crate) apart: BTreeSet<Vec<u8>>,
    /// Repositories of which objects are missing, and what the other laptop has of them.
    pub(crate) asks: BTreeSet<Path>,
    pub(crate) told: HashMap<Vec<u8>, crate::git::fetch::ObjectFiles>,
    /// Why the last look into a repository failed.
    pub(crate) git_errors: HashMap<Vec<u8>, String>,
    /// Changes that could not be put in place for a reason that a person should know.
    pub(crate) refused: BTreeMap<Path, String>,
    /// Is the second commit in the history of the first? That never changes.
    pub(crate) contained: HashMap<(Oid, Oid), bool>,
    /// A repository is being looked into, so nothing else begins that.
    pub(crate) gathering: bool,
    /// Something is put in place, and these locks are ours.
    pub(crate) locked: bool,
    /// Some files may belong to a repository now, or no longer.
    pub(crate) mixed: Cell<bool>,
    /// Files of the other laptop that this system cannot have.
    pub(crate) impossible: BTreeSet<Path>,
    /// Large files in the slots of their batches.
    pub(crate) brought: HashMap<Vec<u8>, crate::large::Want>,
    /// The next batch needs files that came before it.
    pub(crate) placed: bool,
    #[cfg(test)]
    pub(crate) steps: Option<u32>,
    /// Set once, and from then on nothing is done any more.
    error: RefCell<Option<Error>>,
    _alone: fs::File,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    os::random(&mut bytes).map_err(Error::new)?;
    Ok(bytes)
}

/// If the folder is not there: any call may have been the first that failed, and its own words would help nobody.
pub fn absent(root: &File) -> Option<Error> {
    let e = Tree::open(root).and_then(|t| t.id()).err()?;
    Some(Error::new(format!("{} is not there: {e}", root.display())))
}

impl Place {
    /// `side` is made if it is not there. If only the database is gone, everything else that Syncia knew goes too:
    /// without records nothing says which batches are finished.
    pub fn open(root: &File, side: &File, options: Options) -> Result<Self> {
        Self::open_as(root, side, options, false)
    }
    /// A person says that this is the folder. If it is not the one from before, what Syncia knew about that one goes.
    pub fn adopt(root: &File, side: &File, options: Options) -> Result<Self> {
        Self::open_as(root, side, options, true)
    }
    fn open_as(root: &File, side: &File, options: Options, adopt: bool) -> Result<Self> {
        prepare_program();
        // First, so that nothing is made in the place of a drive that is not there.
        if let Some(e) = absent(root) {
            return Err(e);
        }
        let root = absolute(root)?;
        fs::create_dir_all(side)?;
        let side = absolute(side)?;
        if side.starts_with(&root) || root.starts_with(&side) {
            return Err(Error::new("Syncia's own folder must be beside the synced one"));
        }
        let alone = fs::File::create(side.join("lock"))?;
        alone.try_lock().map_err(|_| Error::new("Syncia is already running for this folder"))?;
        let (at, file) = (side.join("records.db"), side.join("packs"));
        let id = Tree::open(&root)?.id()?;
        let known = Records::open(&at)?;
        let another = match &known {
            Some(records) => records.meta("root")?.is_some_and(|was| was != id),
            None => false,
        };
        if another && !adopt {
            return Err(Error::new(format!("{} is not the folder that was synced before, so nothing in it is synced or deleted. If it is the right one: `syncia remove` and `syncia add`", root.display())));
        }
        // Somebody may have deleted what Windows let go while Syncia ran. Records alone do not say what was unfinished.
        let whole = fs::exists(&file)?;
        let records = match known.filter(|_| whole && !another) {
            Some(records) => records,
            None => {
                for name in ["records.db", "records.db-wal", "records.db-shm"] {
                    match fs::remove_file(side.join(name)) {
                        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                        _ => {}
                    }
                }
                Packs::create(&file, options.packs, random()?)?;
                flush_dir(&side)?;
                Records::create(&at)?
            }
        };
        if records.meta("root")?.is_none() {
            records.set_meta("root", &id)?;
            if another {
                records.set_meta("again", &[])?
            }
        }
        let packs = Packs::open(&file)?;
        let running = records.meta("running")?;
        let crashed = match &running {
            None => {
                records.set_meta("running", &boot()?)?;
                records.flush()?;
                false
            }
            Some(was) => *was != boot()?,
        };
        crate::large::forget_old(&side)?;
        let clock = Clock::new(&side.join("clock"))?;
        let fine = !options.coarse && clock.fine()?;
        let opened = (Instant::now(), SystemTime::now(), clock.now()?);
        let (at, beside) = (root.clone(), side.clone());
        let (root, side) = (Tree::open(&root)?, Tree::open(&side)?);
        if root.id()? != id {
            return Err(Error::new(format!("{} is another folder now", at.display()))); // since a moment ago
        }
        if root.device()? != side.device()? {
            return Err(Error::new("Syncia's own folder must be on the same file system as the synced one"));
        }
        let rules: Vec<Vec<u8>> = records.meta("rules")?.map_or(Ok(vec![]), |b| postcard::from_bytes(&b))?;
        let rules = rules.into_iter().map(Rules::new).collect();
        let mut place = Place { root, side, id, rules, stale: false, watch: None, all: false, pending: BTreeSet::new(), recent: HashMap::new(), at, beside, packs, records, options, crashed, clock, wall: Cell::new(opened.1), opened, behind: Cell::new(Duration::ZERO), fine, kept: HashMap::new(), measured: HashMap::new(), denied: BTreeSet::new(), repos: BTreeMap::new(), links: BTreeMap::new(), splits: BTreeMap::new(), apart: BTreeSet::new(), asks: BTreeSet::new(), told: HashMap::new(), contained: HashMap::new(), git_errors: HashMap::new(), refused: BTreeMap::new(), gathering: false, locked: false, mixed: Cell::new(false), impossible: BTreeSet::new(), brought: HashMap::new(), placed: false, #[cfg(test)] steps: None, error: RefCell::new(None), _alone: alone };
        place.load_splits()?;
        place.finish_landings()?;
        if place.crashed {
            crate::large::forget_torn(&place.beside)?
        }
        Ok(place)
    }
    /// From now on only what changes is looked at. `told` is called after every change, from another thread.
    pub fn watch(&mut self, told: impl Fn() + Send + 'static) -> Result<()> {
        self.watch = Some(Watch::new(&self.at, told)?);
        self.all = true;
        self.touch_repos();
        Ok(())
    }
    /// This file is not synced, because the person's list says so.
    pub(crate) fn rules_hide(&self, path: &[u8]) -> bool {
        path != LIST && self.rules.iter().any(|r| r.ignored(path))
    }
    /// The same, or it belongs to a repository.
    pub(crate) fn hidden(&self, path: &[u8]) -> bool {
        self.rules_hide(path) || self.covered(path)
    }
    /// Every file that is synced by itself, and what stands for repositories.
    pub(crate) fn list(&mut self, path: &[u8]) -> Result<Vec<Path>> {
        let (rules, dirs) = (&self.rules, RefCell::new(vec![path.to_vec()]));
        let mut all = self.root.list(path, |dir| {
            let skip = rules.iter().any(|r| r.skipped(dir));
            if !skip {
                dirs.borrow_mut().push(dir.to_vec())
            }
            skip
        })?;
        self.find_repos(path, dirs.into_inner())?;
        let items = self.repo_items(path)?;
        all.extend(items);
        all.retain(|p| !self.hidden(p));
        Ok(all.iter().map(|p| Path::new(p)).collect())
    }
    /// The list as it is on disk. `None`: it cannot be read now.
    fn list_now(&mut self) -> Result<Option<Vec<u8>>> {
        match self.root.read(LIST).and_then(|f| f.map_or(Ok(vec![]), |f| f.read())) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.one_file => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// The person's list changed, or an earlier one can go: `take_rules` is needed.
    /// `left`: what was open after the last round. If the same is open now, it waits for the other laptop's list, and
    /// that one may wait for this.
    pub fn new_rules(&self, left: &[(Path, Row)]) -> Result<bool> {
        let looked = !self.all && self.pending.is_empty();
        Ok(self.stale || self.mixed()? || self.rules.len() > 1 && looked && left.iter().all(|r| r.0.bytes() != LIST) && self.records.open_rows()? == left)
    }
    /// A file with records of its own belongs to a repository now.
    fn mixed(&self) -> Result<bool> {
        let mut mixed = false;
        if self.mixed.take() {
            for (path, _) in self.records.rows()? {
                mixed = mixed || self.covered_now(path.bytes())?
            }
        }
        for dir in self.splits.keys() {
            mixed = mixed || !self.records.row(&Path::new(&crate::git::state::join(dir, b".git")))?.open()
        }
        self.mixed.set(mixed);
        Ok(mixed)
    }
    /// Only between two rounds, when nothing is unfinished on disk. Files that are ignored from now on leave the
    /// records on this laptop, and nothing happens to them. Those that no longer are count as new on both laptops. As the
    /// other one may not know the last list, everything is compared then. That waits until every change that can be synced
    /// is synced, because such a comparison cannot tell a change from an old version.
    pub fn take_rules(&mut self) -> Result<()> {
        let only_mixed = self.mixed.take() && !self.stale;
        let now = Rules::new(self.list_now()?.unwrap_or_else(|| self.rules.last().map_or(vec![], |r| r.text.clone())));
        let mut whole = false;
        let last = self.rules.last().map_or(&b""[..], |r| &r.text);
        if now.text != last {
            self.rules.retain(|old| !now.only_adds_to(old));
            self.rules.push(now)
        } else if !self.stale && !only_mixed {
            self.rules.drain(..self.rules.len() - 1);
            whole = true
        }
        (self.stale, self.all) = (false, true);
        self.touch_repos();
        let texts: Vec<&[u8]> = self.rules.iter().map(|r| &r.text[..]).collect();
        let texts = postcard::to_stdvec(&texts)?;
        let mut gone = BTreeSet::new();
        for path in self.records.all_paths()? {
            if self.rules_hide(&path) || self.covered_now(&path)? {
                gone.insert(path);
            }
        }
        let mut settled = vec![];
        for path in gone.iter().map(|p| Path::new(p)) {
            let row = self.records.row(&path)?;
            if self.together(path.bytes())? {
                continue;
            }
            if let (Some((_, Item::Ref(_))), Some(_), Some(Some(hash))) = (item(path.bytes()), row.seen, row.agreed) {
                let hash = self.moved_on(path.bytes())?.unwrap_or(hash);
                settled.push((path, Row { seen: Some(Seen { sig: None, hash }), agreed: Some(Some(hash)), ..Row::default() }))
            }
        }
        let mut both = vec![];
        for (dir, _) in &self.splits {
            if self.together(&crate::git::state::join(dir, b".git/config"))? {
                both.push(dir.clone())
            }
        }
        self.records.forget(|p| gone.contains(p), &settled, whole, &texts)?;
        for dir in both {
            self.set_split(&dir, None)?
        }
        Ok(())
    }
    /// Some files may have changed without a word so far. Worth another look in a while.
    pub fn unsure(&self) -> bool {
        !self.recent.is_empty() || !self.pending.is_empty() || !self.root.unread.is_empty() || self.denied.iter().any(|p| self.row(p).open())
    }
    /// The next round looks at every file: once a day, and after sleep.
    pub fn look_at_all(&mut self) {
        self.all = true
    }
    /// Repairs what was interrupted. Until that is done, a power cut before it still counts as one.
    pub fn start(&mut self, me: Side) -> Res<Engine> {
        let engine = Engine::start(self, me)?;
        if self.crashed {
            let r = self.note_cut();
            self.keep_error(r)?;
            self.keep_error(boot().and_then(|boot| self.records.set_meta("running", &boot)).and_then(|_| self.records.flush()))?;
            self.crashed = false
        }
        Ok(engine)
    }
    /// Only when a person connects the two folders: from then on a file that one of them lacks is new to it. Without
    /// this, as after lost records, it might as well have been deleted there.
    pub fn pair(&mut self, id: Id) -> Result<()> {
        if self.records.head()?.point.is_some() {
            return Err(Error::new("this folder is connected already"));
        }
        if self.records.meta("again")?.is_some() {
            return Ok(()); // another folder in the place of one that was synced: what it lacks may have been deleted in it
        }
        let head = Head { point: Some(id), ..self.records.head()? };
        self.records.commit(Change { log: vec![LogOp::Pass(id)], head, ..Change::default() })?;
        self.records.flush()
    }
    /// Everything is on disk, and the next start knows that no power cut came in between.
    pub fn close(mut self) -> Result<()> {
        if let Some(error) = self.error() {
            return Err(error);
        }
        self.still_there()?;
        // A power cut right after this could still damage what the person has just saved, and the next start would not look.
        // Whatever the clock says now, no such file has an earlier time than this.
        let ago = self.opened.0.elapsed().as_secs() as i64 - self.behind.get().as_secs() as i64 - 121;
        for path in self.records.after(self.opened.2 + ago * (Clock::LONG / 120))? {
            if !self.options.read_only {
                self.root.also(path.bytes())
            }
        }
        let since = self.opened.2 + ago * (Clock::LONG / 120);
        let place = &self;
        let git = self.repos.iter().flat_map(|(dir, repo)| repo.sigs().map(move |(n, sig)| (place.git_path(dir, n), sig)));
        let late: Vec<Vec<u8>> = self.covered_files().chain(git).filter(|f| f.1.changed > since && !self.options.read_only).map(|f| f.0).collect();
        late.iter().for_each(|path| self.root.also(path));
        self.flush_files()?;
        self.still_there()?; // or nothing of it was flushed
        if !self.options.read_only {
            self.save_repos()
        }
        self.packs.flush()?;
        self.records.flush()?;
        self.records.forget_meta("running")?;
        self.records.flush()
    }
    /// Why the core had to stop.
    pub fn error(&self) -> Option<Error> {
        self.error.borrow_mut().take()
    }
    /// A round begins, and the other laptop sends again whatever could not be put in place. Or it has nothing to send.
    pub fn retry(&mut self) {
        self.impossible.clear();
        self.refused.clear()
    }
    /// Files and folders that Syncia leaves alone for now, because a program locks them, they belong to somebody else, or
    /// this system cannot have them.
    pub fn denied(&self) -> Vec<Path> {
        let apart = self.apart.iter().map(|dir| Path::new(&join(dir, b".git")));
        let trouble = self.repos.iter().filter(|r| r.1.trouble.is_some()).map(|r| Path::new(&join(r.0, b".git"))).filter(|p| !self.denied.contains(p));
        self.denied.iter().chain(&self.impossible).chain(self.refused.keys()).cloned().chain(apart).chain(trouble).chain(self.root.unread.iter().map(|p| Path::new(p))).collect()
    }
    /// An answer about one file. If it is the person's, and it cannot be read now, it looks as it did last time: an
    /// error must never look like a deletion. Any other such file is as good as none.
    fn answer<T>(&mut self, at: &At, r: Result<T>, before: impl FnOnce(Option<Seen>) -> T) -> Res<T> {
        let r = match (r, at) {
            (Err(e), At::Live(path)) if e.one_file => self.records.row(path).map(|row| {
                if !e.elsewhere || row.seen.is_some() {
                    self.denied.insert(path.clone());
                }
                before(row.seen)
            }),
            (Err(e), _) if e.one_file => Ok(before(None)),
            (r, _) => r,
        };
        self.keep_error(r.map_err(|e| Error { what: format!("{at:?}: {e}"), ..e }))
    }
    fn readable<T>(&mut self, at: &At, r: &Result<T>) {
        if let (At::Live(path), Ok(_)) = (at, r) {
            self.denied.remove(path);
        }
    }
    fn keep_error<T>(&self, r: Result<T>) -> Res<T> {
        let mut error = self.error.borrow_mut();
        if error.is_some() {
            return Err(Stop);
        }
        r.map_err(|e| {
            *error = Some(e);
            Stop
        })
    }
    /// For questions that cannot fail. If one does, nothing that is decided from the answer is carried out.
    fn or_default<T: Default>(&self, r: Result<T>) -> T {
        self.keep_error(r).unwrap_or_default()
    }

    fn try_harden(&mut self) -> Result<()> {
        let pads = self.options.pads;
        if self.side.stat(b"records.db-wal")?.is_some_and(|log| log.size > self.options.log) {
            self.records.flush()?;
            self.side.harden(pads)?;
            self.records.shorten()?;
        }
        self.side.harden(pads)
    }
    fn flush_files(&mut self) -> Result<()> {
        files::flush(&mut self.root, &mut self.side)
    }
    /// The signature, if any later write would give another one.
    pub(crate) fn settled(&self, sig: Sig) -> Result<Option<Sig>> {
        // If the clock was set back, what the file system said before is worth nothing.
        let wall = SystemTime::now();
        let late = (self.opened.1 + self.opened.0.elapsed()).duration_since(wall).unwrap_or_default();
        self.behind.set(self.behind.get().max(late));
        if !self.fine && wall < self.wall.replace(wall) {
            self.clock.now()?;
        }
        Ok((self.fine || self.clock.apart(sig.modified)? && self.clock.apart(sig.changed)?).then_some(sig))
    }

    /// The tree and the name below it.
    fn find(&mut self, at: &At) -> Result<(&mut Tree, Vec<u8>)> {
        let work = |no: &u64, name: String| format!("work/{no}/{name}").into_bytes();
        Ok(match at {
            At::Live(p) => (&mut self.root, p.bytes().to_vec()),
            At::New(no, i) => (&mut self.side, work(no, format!("{i}.new"))),
            At::Old(no, i) => (&mut self.side, work(no, format!("{i}.old"))),
            At::Ready(no) => (&mut self.side, work(no, "ready".into())),
            At::Kept(n) => {
                let path = self.kept.get(n).cloned().ok_or_else(|| Error::new("not in history"))?;
                (&mut self.side, path)
            }
        })
    }

    pub(crate) fn watch_is_off(&self) -> bool {
        self.watch.is_none()
    }
    /// A folder below the synced one, for programs that want its whole name.
    pub(crate) fn path_of(&self, dir: &[u8]) -> std::path::PathBuf {
        self.at.join(String::from_utf8_lossy(dir).as_ref())
    }
    /// Only for tests: here the program ends.
    pub(crate) fn step(&mut self) -> Result<()> {
        #[cfg(test)]
        if let Some(left) = &mut self.steps {
            *left = left.checked_sub(1).ok_or_else(|| Error::new("stopped"))?
        }
        Ok(())
    }
    /// It stands for a repository, and is no file.
    pub(crate) fn is_virtual(&self, path: &Path) -> bool {
        item(path.bytes()).is_some_and(|i| i.1 != Item::File)
    }
    /// On Windows nobody can open the file for writing while Syncia reads it alone, so that is only done with files
    /// that were taken out already.
    fn alone(at: &At) -> bool {
        !WINDOWS || matches!(at, At::Old(..) | At::Kept(_))
    }
    /// A large file that is still as it was when it was read.
    fn unchanged(&mut self, at: &At) -> Result<Option<Body>> {
        let At::Live(path) = at else { return Ok(None) };
        let seen = self.records.row(path)?.seen;
        let now = self.root.stat(path.bytes())?;
        let (Some(Seen { sig: Some(sig), hash }), Some(now)) = (seen, now) else { return Ok(None) };
        if sig != now || sig.size <= self.options.large {
            return Ok(None);
        }
        let kind = self.root.read(path.bytes())?.map(|f| f.kind()).transpose()?;
        Ok(kind.filter(|k| *k != Kind::Link).map(|kind| Body::large(kind, hash, sig.size)))
    }
    /// One state of the file that really existed. The flag is false if it changed all the time.
    pub(crate) fn steady(&mut self, at: &At) -> Result<Option<(Option<Sig>, Body, bool)>> {
        let start = Instant::now();
        loop {
            let (tree, path) = self.find(at)?;
            let Some(file) = tree.read(&path)? else { return Ok(None) };
            // A file that was written just now: after some milliseconds a further write would show.
            let mut sig = file.sig()?;
            for _ in 0..20 {
                if self.settled(sig)?.is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
                sig = file.sig()?
            }
            if let (true, Lease::Held(lease)) = (Self::alone(at), file.lease()?) {
                let sig = file.sig()?;
                if let Some(body) = file.body(self.options.large, || lease.undisturbed())? {
                    return Ok(Some((self.settled(sig)?, body, true)));
                }
            }
            // It counts if nothing changed meanwhile and any change would show.
            let sure = self.settled(sig)?;
            let body = file.body(self.options.large, || true)?.unwrap();
            let (tree, path) = self.find(at)?;
            let same = tree.stat(&path)? == Some(sig);
            if same && sure.is_some() {
                return Ok(Some((sure, body, true)));
            }
            if start.elapsed() > self.options.patience {
                return Ok(Some((None, body, false)));
            }
            thread::sleep(Duration::from_millis(3))
        }
    }

    /// Takes what the system named since the last time, for a folder all files that are in it or were, and keeps what
    /// really differs from the records. Most events are about files that Syncia just put there itself.
    pub(crate) fn gather(&mut self) -> Result<()> {
        let mut marks = match &self.watch {
            Some(watch) => watch.take(),
            None => Marks { lost: true, ..Marks::default() },
        };
        // No event says that a folder can be read again.
        marks.names.extend(std::mem::take(&mut self.root.unread).into_iter().map(|name| (name, true)));
        if marks.over {
            self.still_there()?;
            return Err(Error::new("the system stopped telling about changes"));
        }
        self.all |= marks.lost;
        if marks.lost && self.watch.is_some() {
            self.touch_repos()
        }
        // Nor that one is free again.
        for path in std::mem::take(&mut self.denied) {
            if let Some(repo) = item(path.bytes()).and_then(|(dir, _)| self.repos.get_mut(dir)) {
                if repo.trouble.is_none() || repo.stale {
                    repo.stale = true;
                    self.pending.insert(path);
                } else {
                    self.denied.insert(path); // nothing changed in it
                }
                continue;
            }
            let row = self.records.row(&path)?;
            match self.root.stat(path.bytes()) {
                Ok(None) if row.seen.is_none() => {}
                Ok(None) => {
                    self.pending.insert(path);
                }
                Ok(sig) if row.seen.is_some_and(|s| s.sig == sig) => {
                    if self.root.read(path.bytes()).is_err() {
                        self.denied.insert(path);
                    }
                }
                _ => {
                    self.denied.insert(path.clone());
                    self.pending.insert(path);
                }
            }
        }
        if self.all || marks.names.contains_key(LIST) {
            let last = self.rules.last().map_or(&b""[..], |r| &r.text).to_vec();
            self.stale |= self.list_now()?.is_some_and(|now| now != last)
        }
        // A look at everything does not look into a repository in which nothing was named.
        marks.names.retain(|name, moved| !self.mark_repo(name, *moved));
        if self.all || self.stale {
            return Ok(());
        }
        let mut paths = BTreeSet::new();
        for (name, moved) in marks.names {
            let path = Path::new(&name);
            let there = match self.root.stat(&name) {
                Err(e) if !e.one_file => return Err(e),
                there => matches!(there, Ok(Some(_))),
            };
            if !there {
                // Events may use the short form of a name, which says nothing about a file that is gone.
                let short = WINDOWS && name.windows(2).any(|w| w[0] == b'~' && w[1].is_ascii_digit());
                self.all |= short && self.records.row(&path)?.seen.is_none();
                if moved {
                    paths.extend(self.list(&name)?)
                }
            }
            if moved {
                paths.extend(self.records.below(&name)?) // also if a file has the name of the folder now
            }
            paths.insert(path);
        }
        paths.retain(|p| !self.hidden(p.bytes()));
        let (items, mut paths): (BTreeSet<Path>, BTreeSet<Path>) = paths.into_iter().partition(|p| self.is_virtual(p));
        self.pending.extend(items);
        // NTFS reports what is written through an open file only some time later, but it tells whoever asks.
        let now = Instant::now();
        let mut recent = std::mem::take(&mut self.recent);
        recent.retain(|p, at| now - *at < Duration::from_secs(600) && !self.covered(p.bytes()));
        self.recent = recent;
        paths.extend(self.recent.keys().cloned());
        for path in paths {
            let seen = self.records.row(&path)?.seen;
            let same = match self.root.stat(path.bytes()) {
                Ok(Some(sig)) => seen.is_some_and(|s| s.sig == Some(sig)),
                Ok(None) => seen.is_none(),
                Err(e) if !e.one_file => return Err(e),
                Err(_) => {
                    self.recent.remove(&path); // `denied` tells when to look again
                    self.pending.insert(path);
                    continue;
                }
            };
            if !same {
                if WINDOWS {
                    self.recent.insert(path.clone(), now);
                }
                self.pending.insert(path);
            }
        }
        Ok(())
    }
    /// To be called when the program has run for an hour, and then every hour: today counts as a day of use. What went
    /// to history more than `KEPT` such days ago is deleted, so days on which the laptop is off do not count.
    pub fn count_day(&mut self) -> Result<()> {
        self.count(date())
    }
    fn count(&mut self, today: String) -> Result<()> {
        // The last day of use, then each folder of history and its age in such days. The names are not compared as
        // dates, so a clock that was wrong for a while deletes nothing.
        let known = self.records.meta("days")?.unwrap_or_default();
        let known = String::from_utf8_lossy(&known);
        let mut known = known.lines();
        if known.next() == Some(&today) {
            return Ok(());
        }
        let ages: HashMap<&str, usize> = known.filter_map(|l| l.split_once(' ')).filter_map(|(name, age)| Some((name, age.parse().ok()?))).collect();
        let mut now = today.clone();
        for entry in fs::read_dir(self.beside.join("history")).into_iter().flatten() {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|n| **n != today) else { continue };
            let age = ages.get(name).map_or(1, |age| age + 1);
            // What a program holds goes another day.
            if age <= KEPT || !entry.file_type()?.is_dir() || !self.drop_tips(name)? || fs::remove_dir_all(entry.path()).is_err() {
                now += &format!("\n{name} {age}")
            }
        }
        self.records.set_meta("days", now.as_bytes())
    }
    /// Whether there is anything to look at, after the system named something.
    pub fn differs(&mut self) -> Result<bool> {
        self.gather()?;
        self.still_there()?;
        Ok(self.all || self.stale || !self.pending.is_empty())
    }
    /// A folder that is gone, or not mounted, says nothing about its files.
    pub fn still_there(&self) -> Result<()> {
        match Tree::open(&self.at).and_then(|now| now.id()) {
            Ok(id) if id == self.id => Ok(()),
            Ok(_) => Err(Error::new(format!("{} is another folder now", self.at.display()))),
            Err(e) => Err(absent(&self.at).unwrap_or(e)),
        }
    }
    fn try_changes(&mut self) -> Result<Changes> {
        if self.watch.is_none() {
            self.touch_repos()
        }
        self.touch_unseen();
        self.mark_broken()?;
        self.gather()?;
        // The list changed, and `take_rules` comes first. After a crash everything is compared with the records in any case,
        // or what the power cut damaged would look like an edit later.
        if self.stale && !self.crashed {
            self.still_there()?;
            return Ok(Changes::Some(vec![]));
        }
        // Only a look into a repository tells which of its branches changed.
        for path in self.pending.clone() {
            if let Some((dir, Item::Checkout)) = item(path.bytes()) {
                if self.repos.contains_key(dir) {
                    self.look_into(dir).or_else(|e| if e.one_file { Ok(()) } else { Err(e) })?
                }
            }
        }
        let pending = std::mem::take(&mut self.pending);
        if std::mem::take(&mut self.all) {
            self.recent.clear();
            let mut all = self.list(b"")?;
            self.still_there()?;
            let known: Vec<Path> = self.records.rows()?.into_iter().map(|r| r.0).collect();
            if !self.note_splits(&known)?.is_empty() {
                all = self.list(b"")?
            }
            return Ok(Changes::All(all));
        }
        self.still_there()?;
        let mut pending: Vec<Path> = pending.into_iter().collect();
        let more = self.note_splits(&pending)?;
        pending.extend(more);
        pending.sort();
        pending.dedup();
        Ok(Changes::Some(pending))
    }

    fn try_rename(&mut self, from: &At, to: &At) -> Result<Moved> {
        let (a, b) = (self.find(from)?.1, self.find(to)?.1);
        if let At::New(no, i) = from {
            // The new file gets the rights of the old one.
            let old = self.find(&At::Old(*no, *i))?.1;
            if let (Some(mode), Some(kind)) = (self.side.mode(&old)?, self.side.read(&a)?.map(|f| f.kind()).transpose()?) {
                self.side.set_kind(&a, kind, Some(mode))?
            }
        }
        // A save right after the rename could have the time of the new file itself, if that is only just written.
        let sure = match self.find(from)? {
            (_, _) if !matches!(to, At::Live(_)) => true,
            (tree, path) => match tree.stat(&path)? {
                Some(sig) => self.settled(sig)?.is_some(),
                None => true,
            },
        };
        let (before, now) = match self.rename_path(from, &a, to, &b)? {
            Renamed::Yes(before, now) => (before, now),
            Renamed::No => return Ok(Moved::No),
            Renamed::Busy => {
                if let (At::New(..), At::Live(path)) = (from, to) {
                    self.impossible.insert(path.clone());
                }
                return Ok(Moved::Busy);
            }
        };
        // The rename itself changes only one of the times.
        let ours = now.filter(|n| sure && Sig { changed: before.changed, ..*n } == before);
        self.tidy(from)?;
        Ok(Moved::Done(match ours {
            Some(sig) => self.settled(sig)?,
            None => None,
        }))
    }
    /// The only way for a file into the synced folder, or out of it.
    fn rename_path(&mut self, from: &At, a: &[u8], to: &At, b: &[u8]) -> Result<Renamed> {
        if self.options.read_only && (matches!(from, At::Live(_)) || matches!(to, At::Live(_))) {
            return Ok(Renamed::Busy);
        }
        let r = match (matches!(from, At::Live(_)), matches!(to, At::Live(_))) {
            (true, true) => self.root.rename(a, None, b),
            (false, false) => self.side.rename(a, None, b),
            // Files that a person moved elsewhere, with this link to them: without it they would count as deleted.
            (true, false) if matches!(to, At::Old(..)) && self.behind(a)? => Ok(Renamed::Busy),
            (true, false) => self.root.rename(a, Some(&mut self.side), b),
            // Files that are gone from here, and that Syncia did not look for yet: behind a link it never would.
            (false, true) if matches!(from, At::New(..)) && self.behind(b)? => Ok(Renamed::Busy),
            (false, true) => {
                let mut r = self.side.rename(a, Some(&mut self.root), b);
                while matches!(r, Ok(Renamed::Busy)) && self.recase(b)? {
                    r = self.side.rename(a, Some(&mut self.root), b)
                }
                if let (At::New(..), Ok(Renamed::No)) = (from, &r) {
                    r = match self.blocked(b) {
                        Ok(true) => Ok(Renamed::Busy),
                        Ok(false) => self.side.rename(a, Some(&mut self.root), b),
                        Err(e) => Err(e),
                    }
                }
                r
            }
        };
        match r {
            Err(e) if e.one_file => Ok(Renamed::Busy),
            r => r,
        }
    }
    /// Files are known in a folder that is not a folder now.
    fn behind(&self, path: &[u8]) -> Result<bool> {
        for below in self.records.below(path)? {
            if self.records.row(&below)?.seen.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// A folder has the name of this file, or a file has the name of its folder. On the other laptop that is gone, and often
    /// the same batch removes it here: this file comes with the next one. An empty folder goes at once.
    fn blocked(&mut self, path: &[u8]) -> Result<bool> {
        for i in (0..path.len()).filter(|&i| path[i] == b'/') {
            if self.root.stat(&path[..i])?.is_some() {
                return Ok(true);
            }
        }
        self.root.remove_dir(path)?;
        self.root.is_folder(path)
    }
    /// The other laptop calls the folder `Work`, and in `work` here is nothing but `node_modules` and the like: it gets the
    /// new name.
    fn recase(&mut self, path: &[u8]) -> Result<bool> {
        let Some((is, wanted)) = self.root.twin(path)? else { return Ok(false) };
        // A folder that cannot be read is not empty.
        let before = std::mem::take(&mut self.root.unread);
        let empty = self.root.list(&is, |_| false)?.is_empty() && self.root.unread.is_empty();
        self.root.unread.extend(before);
        Ok(empty && self.root.recase(&is, &wanted)?)
    }
    /// The folder of a batch goes with its last file.
    fn tidy(&mut self, at: &At) -> Result<()> {
        match at {
            At::New(no, _) | At::Old(no, _) | At::Ready(no) => self.side.remove_dir(format!("work/{no}").as_bytes()),
            _ => Ok(()),
        }
    }
    /// A folder goes with its last file, as in git.
    pub(crate) fn leave(&mut self, path: &Path) -> Result<()> {
        if self.options.read_only {
            return Ok(());
        }
        let mut path = path.bytes();
        if self.root.stat(path)?.is_some() {
            return Ok(());
        }
        while let Some(i) = path.iter().rposition(|&b| b == b'/') {
            path = &path[..i];
            self.root.remove_dir(path)?
        }
        Ok(())
    }
    fn try_keep(&mut self, from: &At, path: Option<&Path>) -> Result<Option<At>> {
        let a = self.find(from)?.1;
        let name = path.map_or(&b"unknown"[..], |p| p.bytes());
        // The repository itself may go there too.
        let state = [name, b".state"].concat();
        let checkout = path.is_some_and(|p| item(p.bytes()).is_some_and(|i| i.1 == Item::Checkout));
        let name = if checkout { &state } else { name };
        let mut day = [b"history/", date().as_bytes(), b"/", name].concat();
        // An older version of a file that has the name of a folder now: `work` is there, so `work/a` becomes `work~a`.
        for i in day.len() - name.len()..day.len() {
            if day[i] == b'/' && self.side.stat(&day[..i])?.is_some() {
                day[i] = b'~'
            }
        }
        let n = self.kept.len() as u64;
        let to = At::Kept(n);
        for again in 1.. {
            let b = if again == 1 { day.clone() } else { [&day[..], format!("~{again}").as_bytes()].concat() };
            match self.rename_path(from, &a, &to, &b)? {
                Renamed::Yes(..) => {
                    self.kept.insert(n, b);
                    if let (At::Old(no, i), true) = (from, checkout) {
                        self.keep_replaced(*no, *i)?
                    }
                    self.tidy(from)?;
                    if let (At::Old(..), Some(path)) = (from, path) {
                        match self.leave(path) {
                            Err(e) if e.one_file => {} // an empty folder may stay where nothing can be read
                            r => r?,
                        }
                    }
                    return Ok(Some(to));
                }
                Renamed::Busy => return Ok(None), // it stays where it is
                Renamed::No => {}
            }
            let (tree, a) = self.find(from)?;
            match tree.stat(&a) {
                Ok(Some(_)) => {}
                Ok(None) => return Ok(None),
                Err(e) if e.one_file => return Ok(None),
                Err(e) => return Err(e),
            }
            if again > 10_000 {
                return Err(Error::new("no free name in history"));
            }
        }
        unreachable!()
    }
    fn try_ready(&mut self, no: u64, paths: &[&Path]) -> Result<()> {
        let list = postcard::to_stdvec(paths)?;
        let (tree, path) = self.find(&At::Ready(no))?;
        tree.replace(&path, &[blake3::hash(&list).as_bytes(), &list[..]].concat())
    }
    fn try_ready_paths(&mut self, no: u64) -> Result<Vec<Path>> {
        let (tree, path) = self.find(&At::Ready(no))?;
        let bytes = match tree.read(&path)? {
            Some(file) => file.read()?,
            None => return Ok(vec![]),
        };
        match bytes.split_at_checked(32) {
            Some((sum, list)) if sum == blake3::hash(list).as_bytes() => Ok(postcard::from_bytes(list)?),
            _ => Ok(vec![]),
        }
    }
    fn try_leftovers(&mut self) -> Result<Vec<At>> {
        let at = |path: Vec<u8>| {
            let path = String::from_utf8(path).ok()?;
            let (no, name) = path.strip_prefix("work/")?.split_once('/')?;
            let no = no.parse().ok()?;
            match name.split_once('.') {
                Some((i, "new")) => Some(At::New(no, i.parse().ok()?)),
                Some((i, "old")) => Some(At::Old(no, i.parse().ok()?)),
                _ => (name == "ready").then_some(At::Ready(no)),
            }
        };
        let all = self.side.list(b"work", |_| false)?;
        if !std::mem::take(&mut self.side.unread).is_empty() {
            return Err(Error::new("Syncia's own folder cannot be read"));
        }
        let mut all: Vec<At> = all.into_iter().filter_map(at).collect();
        all.sort();
        Ok(all)
    }
    fn try_remove(&mut self, at: &At) -> Result<()> {
        let path = self.find(at)?.1;
        if self.kept_for_later(&path)? {
            return self.tidy(at);
        }
        let tree = self.find(at)?.0;
        tree.remove(&path)?;
        if matches!(at, At::Ready(_)) {
            tree.remove(&[&path[..], b"..new"].concat())?
        }
        self.tidy(at)
    }
    /// Blocks of the new file, zeros in between, and possibly an early end: what a power cut leaves. A large file is
    /// flushed before its batch, so it is not damaged.
    fn try_damaged(&mut self, at: &At, body: &Body) -> Result<bool> {
        let (tree, path) = self.find(at)?;
        let here = match tree.read(&path).and_then(|f| f.map(|f| f.read()).transpose()) {
            Err(e) if e.one_file => None, // it counts as something else until it can be read
            r => r?,
        };
        let (Some(whole), Some(here)) = (body.bytes(), here) else { return Ok(false) };
        Ok(here.len() <= whole.len() && here.chunks(4096).zip(whole.chunks(4096)).all(|(a, b)| a.iter().all(|&x| x == 0) || a == &b[..a.len()]))
    }
}

/// So many days of use old versions stay in history.
const KEPT: usize = 30;

/// Today, UTC.
pub(crate) fn date() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // Days since 1 March of year 0; a year then ends with its leap day.
    let days = secs / 86_400 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let year = era * 400 + year + (month >= 10) as u64;
    format!("{year}-{:02}-{:02}", if month < 10 { month + 3 } else { month - 9 }, day - (153 * month + 2) / 5 + 1)
}

impl Disk for Place {
    type Body = Body;
    fn changes(&mut self) -> Res<Changes> {
        let r = self.try_changes();
        self.keep_error(r)
    }
    fn stat(&mut self, at: &At) -> Res<Option<Sig>> {
        let mut r = match at {
            At::Live(path) if self.is_virtual(path) => self.virtual_file(path.bytes()).map(|x| x.and_then(|x| x.0.sig)),
            _ => self.find(at).and_then(|(tree, path)| tree.stat(&path)),
        };
        if let (At::Live(_), Ok(None)) = (at, &r) {
            r = self.still_there().map(|_| None)
        }
        let unlike = Sig { size: 0, modified: 0, changed: 0, file: 0 };
        self.answer(at, r, |seen| seen.map(|s| s.sig.unwrap_or(unlike)))
    }
    fn look(&mut self, at: &At) -> Res<Option<Seen>> {
        let mut r = match at {
            At::Live(path) if self.is_virtual(path) => self.virtual_file(path.bytes()).map(|x| x.map(|x| x.0)),
            _ => self.steady(at).map(|x| x.map(|(sig, body, _)| Seen { sig, hash: body.hash() })),
        };
        if let (At::Live(_), Ok(None)) = (at, &r) {
            r = self.still_there().map(|_| None)
        }
        self.readable(at, &r);
        if let (true, At::Live(path), Err(e)) = (self.crashed, at, &r) {
            // Nobody can say whether the power cut damaged it, so it counts as something else until it can be read.
            if e.one_file && self.row(path).here().is_some() {
                self.denied.insert(path.clone());
                return Ok(Some(Seen { sig: None, hash: Hash([0; 32]) }));
            }
        }
        if let (At::Live(path), Ok(Some(Seen { sig: None, .. }))) = (at, &r) {
            self.pending.insert(path.clone()); // a further look is needed, even if no event says so
        }
        self.answer(at, r, |seen| seen)
    }
    fn read(&mut self, at: &At) -> Res<Option<Body>> {
        let r = match at {
            At::Live(path) if self.is_virtual(path) => self.virtual_file(path.bytes()).map(|x| x.map(|x| x.1)),
            _ => match self.unchanged(at) {
                Ok(None) => self.steady(at).map(|x| x.filter(|x| x.2).map(|x| x.1)),
                known => known,
            },
        };
        self.readable(at, &r);
        if let (At::Live(path), Ok(body)) = (at, &r) {
            // It is not what the records say, and no event may ever tell.
            if body.as_ref().map(|b| b.hash()) != self.row(path).here() {
                self.pending.insert(path.clone());
            }
        }
        self.answer(at, r, |_| None)
    }
    fn write(&mut self, at: &At, body: &Body) -> Res<()> {
        let r = self.find(at).and_then(|(tree, path)| match body.bytes() {
            Some(bytes) => tree.write(&path, bytes, body.kind()),
            None => Ok(()), // it was put there before the batch was written down: `add_pack`
        });
        self.keep_error(r)
    }
    fn ready(&mut self, no: u64, paths: &[&Path]) -> Res<()> {
        let r = self.try_ready(no, paths);
        self.keep_error(r)
    }
    fn ready_paths(&mut self, no: u64) -> Res<Vec<Path>> {
        let r = self.try_ready_paths(no);
        self.keep_error(r)
    }
    fn rename(&mut self, from: &At, to: &At) -> Res<Moved> {
        let r = match (from, to) {
            (At::Live(path), _) | (_, At::Live(path)) if self.is_virtual(path) => {
                let r = self.move_item(from, to);
                if let (At::New(..), Ok(Moved::Busy)) = (from, &r) {
                    self.impossible.insert(path.clone());
                }
                r
            }
            _ => self.try_rename(from, to),
        };
        if let (At::Live(path), Ok(Moved::Busy)) = (from, &r) {
            self.denied.insert(path.clone());
        } else {
            self.readable(from, &r)
        }
        self.keep_error(r)
    }
    fn remove(&mut self, at: &At) -> Res<()> {
        let r = self.try_remove(at);
        self.keep_error(r)
    }
    fn keep(&mut self, from: &At, path: Option<&Path>) -> Res<Option<At>> {
        let r = self.try_keep(from, path);
        self.keep_error(r)
    }
    fn in_use(&mut self, at: &At) -> Res<bool> {
        let r = self.find(at).and_then(|(tree, path)| match tree.read(&path)? {
            Some(file) => Ok(matches!(file.lease()?, Lease::Refused)),
            None => Ok(false),
        });
        self.answer(at, r, |_| true)
    }
    fn damaged(&mut self, at: &At, body: &Body) -> Res<bool> {
        let r = self.try_damaged(at, body);
        self.keep_error(r)
    }
    fn leftovers(&mut self) -> Res<Vec<At>> {
        let r = self.try_leftovers();
        self.keep_error(r)
    }
    fn flush(&mut self) -> Res<()> {
        let r = self.flush_files();
        self.keep_error(r)
    }
    fn harden(&mut self) -> Res<()> {
        let r = self.try_harden();
        self.keep_error(r)
    }

    fn room(&self, puts: &[Put]) -> usize {
        let mut left = self.packs.size() / 3;
        let size = |put: &Put| {
            let size = put.new.and(self.or_default(self.records.row(&put.path)).seen?.sig).map_or(0, |s| s.size);
            Some(200 + if size > self.options.large { 0 } else { size })
        };
        puts.iter().take(4000).take_while(|put| left.checked_sub(size(put).unwrap_or(200)).map(|n| left = n).is_some()).count()
    }

    fn packs(&mut self) -> Vec<u64> {
        self.packs.numbers()
    }
    fn pack(&mut self, no: u64) -> Option<Pack<Body>> {
        let r = self.packs.get(no).and_then(|b| b.map(|b| Ok(postcard::from_bytes::<Pack<Body>>(&b)?)).transpose());
        let pack = self.or_default(r);
        // An earlier run may have put these in place and ended before it flushed them.
        for (i, item) in pack.iter().flat_map(|p| p.items.iter().enumerate()) {
            if !self.options.read_only {
                self.root.also(item.path.bytes())
            }
            self.side.also(format!("work/{no}/{i}.old").as_bytes())
        }
        pack
    }
    fn add_pack(&mut self, pack: Pack<Body>) -> Res<()> {
        let r = self.place_large(&pack).and_then(|_| self.packs.add(pack.no, &postcard::to_stdvec(&pack)?));
        self.keep_error(r)
    }
    fn flush_packs(&mut self) -> Res<()> {
        // The content of a large file is on disk before anything counts on it, and stays there.
        let large = if std::mem::take(&mut self.placed) { files::flush_hard(&mut self.side, self.options.pads) } else { Ok(()) };
        self.keep_error(large.and_then(|_| self.packs.flush()))
    }
    fn drop_packs(&mut self, no: u64) -> Res<()> {
        self.packs.drop_until(no);
        let r = self.drop_journals(no);
        self.keep_error(r)
    }
}

impl Store for Place {
    fn head(&self) -> Head {
        self.or_default(self.records.head())
    }
    fn row(&self, path: &Path) -> Row {
        self.or_default(self.records.row(path))
    }
    fn rows(&self) -> Vec<(Path, Row)> {
        self.or_default(self.records.rows())
    }
    fn open_rows(&self) -> Vec<(Path, Row)> {
        self.or_default(self.records.open_rows())
    }
    fn had(&self, path: &Path, hash: &Hash) -> bool {
        self.or_default(self.records.had(path, hash))
    }
    fn past(&self) -> Vec<Past> {
        self.or_default(self.records.past())
    }
    fn untold(&self, again: Option<Id>) -> Vec<Past> {
        self.or_default(self.records.untold(again))
    }
    fn points(&self) -> Vec<Id> {
        self.or_default(self.records.points())
    }
    fn first_point(&self) -> Option<Id> {
        self.or_default(self.records.first_point())
    }
    fn commit(&mut self, mut change: Change) -> Res<()> {
        change.rows.retain(|path, row| {
            let over = row.card.flatten().is_some() && row.here().is_none() && self.opened_again(path);
            if over {
                *row = Row::default()
            }
            over || !self.hidden(path.bytes())
        });
        change.log.retain(|op| !matches!(op, LogOp::Had(past) if self.hidden(past.path.bytes())));
        // Nothing is written that was decided from an answer which failed.
        self.keep_error(Ok(()))?;
        // What was put in place went by the folder's name, on Windows. If that is another folder now, nothing arrived.
        let noted = change.rows.iter().try_for_each(|(path, row)| self.note_agreed(path, row));
        let r = noted.and_then(|_| self.still_there()).and_then(|_| self.records.commit(change));
        self.keep_error(r)
    }
    fn flush_records(&mut self) -> Res<()> {
        self.keep_error(self.records.flush())
    }
}

impl Env for Place {
    fn random(&mut self) -> Id {
        Id(u128::from_be_bytes(self.or_default(random())))
    }
    fn crashed(&self) -> bool {
        self.crashed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Old versions go after 30 days of use, whatever the clock says, and not before.
    #[test]
    fn history_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (root, side) = (dir.path().join("a"), dir.path().join("a.syncia"));
        std::fs::create_dir(&root).unwrap();
        let mut place = Place::open(&root, &side, Options::default()).unwrap();
        let day = |i: usize| if i == 5 { "2001-01-01".into() } else { format!("2026-{:02}-{:02}", i / 28 + 1, i % 28 + 1) };
        for i in 0..80 {
            let old = side.join("history").join(day(i)).join("d");
            std::fs::create_dir_all(&old).unwrap();
            std::fs::write(old.join("f"), "old").unwrap();
            place.count(day(i)).unwrap();
            place.count(day(i)).unwrap();
            for j in 0..=i {
                assert_eq!(side.join("history").join(day(j)).join("d/f").exists(), i - j <= KEPT, "{j} on day {i}")
            }
        }
    }
}

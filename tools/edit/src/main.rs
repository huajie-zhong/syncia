//! What does one edited file cost in a large repo, with every consistency check on?
//!
//!   edit <folder> [files] [edits]        makes two repos below <folder>, measures, removes them
//!
//! Two "laptops" in one process, joined by a loopback connection: watch, settle, snapshot (git state, barrier, read, compare
//! again, barrier), database flush, send; there: barrier, compare, pack, one flush, git locks, swap, check of the file that
//! came out, answer. `bare` leaves the checks out. Not included: Wi-Fi, encryption, deciding between checkouts.
mod sys;
use rusqlite::{params, Connection}; use std::{cell::Cell, collections::{HashMap, HashSet}, fs, io::{Read, Seek, Write}, net::{TcpListener, TcpStream}, path::{Path, PathBuf}, sync::{atomic::{AtomicBool, Ordering::Relaxed}, mpsc::{channel, Receiver}, Arc, Mutex}, thread, time::{Duration, Instant}};
use sys::{sig, Sig};
type Hash = [u8; 32];
#[derive(Default, Clone, Debug)] struct Count { opens: u64, stats: u64, read: u64, written: u64, flushes: u64, listings: u64, processes: u64, again: u64, cpu: f64, busy: f64, cuts: u64, files: u64 }
const SETTLE: Duration = Duration::from_millis(200);

struct Side { root: PathBuf, db: Connection, ev: Receiver<String>, marks: HashMap<String, Instant>, c: Count, probe: u64, checks: bool, git: Vec<(PathBuf, Option<Sig>)>, stamp: i64 }
fn hash(b: &[u8]) -> Hash { *blake3::hash(b).as_bytes() }
impl Side {
    fn new(root: &Path, checks: bool, files: &[String]) -> Side {
        let _ = fs::remove_dir_all(root.join(".syncia")); fs::create_dir_all(root.join(".syncia/work")).unwrap(); let db = Connection::open(root.join(".syncia/state.db")).unwrap();
        db.execute_batch("pragma journal_mode=wal; pragma synchronous=normal; create table if not exists file(path text primary key, size, mtime, ctime, id, hash, agreed) without rowid; delete from file").unwrap(); db.execute_batch("begin").unwrap();
        for f in files { let p = root.join(f); let h = hash(&fs::read(&p).unwrap()); let s = sig(&p).unwrap(); db.execute("insert into file values(?,?,?,?,?,?,?)", params![f, s.size as i64, s.mtime, s.ctime, s.id as i64, &h[..], &h[..]]).unwrap(); } db.execute_batch("commit").unwrap();
        let (tx, ev) = channel(); sys::watch(root, tx); let branch = fs::read_to_string(root.join(".git/HEAD")).unwrap()[5..].trim().to_string();
        let git = [".git/HEAD".into(), ".git/index".into(), format!(".git/{branch}"), ".git/packed-refs".into(), ".git/index.lock".into(), ".git/HEAD.lock".into()].iter().map(|p: &String| (root.join(p), None)).collect();
        Side { root: root.into(), db, ev, marks: HashMap::new(), c: Count::default(), probe: 0, checks, git, stamp: 0 }
    }
    fn sig(&mut self, f: &str) -> Option<Sig> { self.c.stats += 1; sig(&self.root.join(f)) }
    fn mark(&mut self, n: String) { if !(n.starts_with(".git") || n.starts_with(".syncia") || n.is_empty()) && !n.ends_with('~') && !n.starts_with("ignored") { self.marks.insert(n, Instant::now()); } }
    fn drain(&mut self) { while let Ok(n) = self.ev.try_recv() { self.mark(n) } }
    /// Creates and deletes a file; once its event is here, all earlier ones are. Its time is the file system's clock.
    fn barrier(&mut self) {
        self.probe += 1; let n = format!(".syncia/b{}", self.probe); let p = self.root.join(&n); fs::write(&p, b"x").unwrap(); self.stamp = sig(&p).unwrap().mtime; fs::remove_file(&p).unwrap(); self.c.opens += 1; self.c.stats += 1;
        loop { let e = self.ev.recv_timeout(Duration::from_secs(5)).expect("no event for the barrier"); if e == n { return } self.mark(e) }
    }
    /// Metadata of git's pointers; a file is read only if it changed. True: same as last time and nothing locked.
    fn git_state(&mut self) -> bool {
        let mut same = true; for (p, old) in &mut self.git { self.c.stats += 1; let s = sig(p); if p.extension().map_or(false, |e| e == "lock") { same &= s.is_none(); continue } if s != *old { same = false; if s.is_some() { self.c.opens += 1; self.c.read += fs::read(&*p).map_or(0, |b| b.len() as u64) } *old = s } } same
    }
    fn load(&mut self, f: &str) -> Option<(Sig, bool, Vec<u8>)> {
        let p = self.root.join(f); let s = self.sig(f)?; let mut b = vec![]; sys::read(&p).ok()?.read_to_end(&mut b).ok()?; self.c.opens += 1; self.c.read += b.len() as u64;
        let young = s.mtime.max(s.ctime) >= self.stamp; Some((s, young, b))                              // young: could change once more without a new time
    }
    /// The repo as it was at one moment: every pending file, all compared again after the last read.
    fn cut(&mut self) -> Vec<(String, Sig, Vec<u8>)> {
        let mut got: HashMap<String, (Sig, bool, Vec<u8>)> = HashMap::new(); let end = Instant::now() + Duration::from_secs(2);
        if self.checks { self.git_state(); self.barrier() } else { self.drain() }
        loop {
            for f in self.marks.drain().map(|x| x.0).collect::<Vec<_>>() { if got.contains_key(&f) { self.c.again += 1 } match self.load(&f) { Some(x) => { got.insert(f, x); } None => { got.remove(&f); } } }
            if !self.checks { break }
            self.barrier();                                                                                 // new marks and the new clock
            let names: Vec<_> = got.iter().map(|(f, x)| (f.clone(), x.0, x.1)).collect(); let mut bad = !self.marks.is_empty();
            for (f, s, young) in names { if young || self.sig(&f) != Some(s) { self.marks.insert(f, Instant::now()); bad = true } }
            if !self.git_state() { bad = true }
            if !bad { break } if Instant::now() > end { return vec![] }
        }
        got.into_iter().map(|(f, x)| (f, x.0, x.2)).collect()
    }
    fn row(&self, f: &str) -> Option<(Hash, Hash, i64, i64)> { self.db.prepare_cached("select hash, agreed, size, mtime from file where path=?").unwrap().query_row([f], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).ok() }
    fn put(&self, f: &str, s: Sig, h: &Hash, agreed: Option<&Hash>) { self.db.prepare_cached("insert into file values(?1,?2,?3,?4,?5,?6,coalesce(?7,zeroblob(32))) on conflict(path) do update set size=?2, mtime=?3, ctime=?4, id=?5, hash=?6, agreed=coalesce(?7, agreed)").unwrap().execute(params![f, s.size as i64, s.mtime, s.ctime, s.id as i64, &h[..], agreed.map(|a| &a[..])]).unwrap(); }
}
fn send(s: &mut TcpStream, b: &[u8]) { let mut m = (b.len() as u32).to_le_bytes().to_vec(); m.extend(b); s.write_all(&m).unwrap() }
fn recv(s: &mut TcpStream) -> Option<Vec<u8>> { let mut n = [0; 4]; s.read_exact(&mut n).ok()?; let mut b = vec![0; u32::from_le_bytes(n) as usize]; s.read_exact(&mut b).ok()?; Some(b) }

fn sender(mut a: Side, mut link: TcpStream, stop: Arc<AtomicBool>, landed: Arc<Mutex<HashMap<String, Vec<(Hash, Instant)>>>>) -> Count {
    a.git_state(); a.c = Count::default(); let cpu = sys::thread_cpu();
    while !stop.load(Relaxed) {
        let wait = a.marks.values().map(|t| SETTLE.saturating_sub(t.elapsed())).min().unwrap_or(SETTLE); if let Ok(n) = a.ev.recv_timeout(wait) { a.mark(n) } a.drain();
        if !a.marks.values().any(|t| t.elapsed() >= SETTLE) { continue }
        let t = Instant::now(); let cut = a.cut(); let mut m = vec![]; let mut names = vec![]; a.c.cuts += 1;
        a.db.execute_batch("pragma synchronous=full; begin").unwrap();
        for (f, s, b) in &cut { let h = hash(b); let agreed = a.row(f).map_or([0; 32], |r| r.1); a.put(f, *s, &h, None); if h == agreed { continue }
            m.extend((f.len() as u32).to_le_bytes()); m.extend(f.as_bytes()); m.extend(agreed); m.extend(h); m.extend((b.len() as u32).to_le_bytes()); m.extend(b); names.push((f.clone(), h)) }
        a.db.execute_batch("commit; pragma synchronous=normal").unwrap(); a.c.flushes += 1;                  // "offered" must survive before the Push leaves
        if names.is_empty() { a.c.busy += t.elapsed().as_secs_f64(); continue }
        send(&mut link, &m); let ans = recv(&mut link).unwrap(); let now = Instant::now(); a.db.execute_batch("begin").unwrap(); let mut l = landed.lock().unwrap();
        for ((f, h), ok) in names.iter().zip(ans) { if ok == 1 { a.db.prepare_cached("update file set agreed=? where path=?").unwrap().execute(params![&h[..], f]).unwrap(); a.c.files += 1; l.entry(f.clone()).or_default().push((*h, now)) } else { a.marks.insert(f.clone(), Instant::now()); a.c.again += 1 } }
        a.db.execute_batch("commit").unwrap(); a.c.busy += t.elapsed().as_secs_f64();
    }
    a.c.cpu = sys::thread_cpu() - cpu; a.c
}
fn receiver(mut b: Side, mut link: TcpStream) -> Count {
    let mut pack = fs::OpenOptions::new().write(true).create(true).open(b.root.join(".syncia/packs")).unwrap(); pack.write_all(&vec![0; 16 << 20]).unwrap(); pack.sync_all().unwrap(); pack.rewind().unwrap(); let mut at = 0usize; let mut no = 0; let mut displaced: Vec<PathBuf> = vec![];
    b.git_state(); b.c = Count::default(); let cpu = sys::thread_cpu(); let locks = [".git/index.lock", ".git/HEAD.lock"].map(|x| b.root.join(x));
    while let Some(m) = recv(&mut link) {
        let t = Instant::now(); b.c.cuts += 1; let mut items = vec![]; let mut i = 0; let mut ans = vec![]; no += 1;
        while i < m.len() { let u = |i: usize| u32::from_le_bytes(m[i..i + 4].try_into().unwrap()) as usize; let n = u(i); let f = String::from_utf8(m[i + 4..i + 4 + n].to_vec()).unwrap(); i += 4 + n; let base: Hash = m[i..i + 32].try_into().unwrap(); let h: Hash = m[i + 32..i + 64].try_into().unwrap(); let len = u(i + 64); i += 68; items.push((f, base, h, i..i + len)); i += len }
        if b.checks { b.barrier(); b.git_state(); }
        for x in &items { assert_eq!(hash(&m[x.3.clone()]), x.2, "damaged on the way") }
        if at + m.len() > 16 << 20 { at = 0 } pack.seek(std::io::SeekFrom::Start(at as u64)).unwrap(); pack.write_all(&m).unwrap(); pack.sync_data().unwrap(); at += (m.len() + 4095) / 4096 * 4096; b.c.written += m.len() as u64; b.c.flushes += 1;   // the one flush
        let work = b.root.join(format!(".syncia/work/{no}")); fs::create_dir(&work).unwrap();
        for (k, x) in items.iter().enumerate() { fs::write(work.join(k.to_string()), &m[x.3.clone()]).unwrap(); b.c.opens += 1; b.c.written += x.3.len() as u64 }
        if b.checks { b.c.processes += 1; let end = Instant::now() + Duration::from_secs(1); while sys::git_running() > 0 && Instant::now() < end { b.c.processes += 1; thread::sleep(Duration::from_millis(2)) }
            for l in &locks { while fs::OpenOptions::new().write(true).create_new(true).open(l).is_err() { thread::sleep(Duration::from_millis(1)) } b.c.opens += 1 } }
        b.db.execute_batch("begin").unwrap();
        for (k, (f, base, h, _)) in items.iter().enumerate() {
            let live = b.root.join(f); let (new, old) = (work.join(k.to_string()), work.join(format!("{k}.old"))); let row = b.row(f); let s = b.sig(f);
            let fits = match (&row, &s) { (Some(r), Some(s)) => r.0 == *base && r.2 == s.size as i64 && r.3 == s.mtime, (None, None) => true, _ => false }; if !fits { ans.push(0); continue }
            if s.is_some() { sys::rename(&live, &old).unwrap();
                if b.checks { let same = sys::alone(&old).map_or(false, |mut o| { let mut v = vec![]; o.read_to_end(&mut v).unwrap(); b.c.opens += 1; b.c.read += v.len() as u64; hash(&v) == *base }); if !same { sys::rename(&old, &live).unwrap(); ans.push(0); continue } } displaced.push(old) }
            else { fs::create_dir_all(live.parent().unwrap()).unwrap() }
            if sys::rename(&new, &live).is_err() { ans.push(0); continue }
            let s = b.sig(f).unwrap(); b.put(f, s, h, Some(h)); b.c.files += 1; ans.push(1) }
        b.db.execute_batch("commit").unwrap(); if b.checks { for l in &locks { fs::remove_file(l).unwrap() } }
        send(&mut link, &ans); b.c.busy += t.elapsed().as_secs_f64(); b.drain(); b.marks.clear();
    }
    for p in displaced { let _ = fs::remove_file(p); } b.c.cpu = sys::thread_cpu() - cpu; b.c
}

fn make(root: &Path, files: usize) -> Vec<String> {
    let mut names = vec![]; for i in 0..files { let f = format!("src/p{}/m{}/f{i}.rs", i % 10, i / 10 % (files / 1000).max(1)); let p = root.join(&f); if i < files.min(10_000) { fs::create_dir_all(p.parent().unwrap()).unwrap() } fs::write(&p, format!("// file {i}\n").repeat(1 + i * 7919 % 400)).unwrap(); names.push(f) }
    let _ = fs::create_dir_all(root.join("ignored")); fs::write(root.join(".gitignore"), "ignored/\n.syncia/\n").unwrap();
    for a in [&["init", "-q"][..], &["config", "core.autocrlf", "false"], &["config", "gc.auto", "0"], &["add", "."], &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "start"]] { assert!(std::process::Command::new("git").args(a).current_dir(root).status().unwrap().success()) }
    names
}
fn quant(v: &mut Vec<f64>, q: f64) -> f64 { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v[((v.len() - 1) as f64 * q) as usize] }
fn main() {
    let a: Vec<String> = std::env::args().collect(); let top = PathBuf::from(&a[1]).join("syncia-edit"); let sizes = a.get(2).map_or(50_000, |x| x.parse().unwrap()); let edits: usize = a.get(3).map_or(40, |x| x.parse().unwrap());
    for files in [1000, sizes] {
        let _ = fs::remove_dir_all(&top); let roots = [top.join("a"), top.join("b")]; for r in &roots { fs::create_dir_all(r).unwrap() } let t = Instant::now(); let names = make(&roots[0], files); make(&roots[1], files); println!("{files} files, prepared in {:.0} s", t.elapsed().as_secs_f64());
        for (load, checks) in [("quiet", false), ("quiet", true), ("agent", false), ("agent", true), ("build", true)] {
            let (x, y) = (Side::new(&roots[0], checks, &names), Side::new(&roots[1], checks, &names)); let events = sys::EVENT_CPU.load(Relaxed);
            let l = TcpListener::bind("127.0.0.1:0").unwrap(); let s = TcpStream::connect(l.local_addr().unwrap()).unwrap(); let r = l.accept().unwrap().0; s.set_nodelay(true).unwrap(); r.set_nodelay(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false)); let landed = Arc::new(Mutex::new(HashMap::new())); let q = thread::spawn(move || receiver(y, r)); let p = { let (stop, landed) = (stop.clone(), landed.clone()); thread::spawn(move || sender(x, s, stop, landed)) }; thread::sleep(Duration::from_millis(300));
            // others at work: an agent saving 5 files a second in the same repo, or a build writing 200 ignored files a second
            let end = Arc::new(AtomicBool::new(false)); let other = { let (end, root, names) = (end.clone(), roots[0].clone(), names.clone()); thread::spawn(move || { let n = Cell::new(0u64); while !end.load(Relaxed) { n.set(n.get() + 1); let k = n.get(); match load { "agent" => { put(&root.join(&names[(k as usize * 104_729) % (names.len() / 2)]), &format!("agent {k} {checks}\n").repeat(100)); thread::sleep(Duration::from_millis(200)) } "build" => { put(&root.join(format!("ignored/{}", k % 500)), &format!("object {k}\n").repeat(200)); thread::sleep(Duration::from_millis(5)) } _ => thread::sleep(Duration::from_millis(20)) } } }) };
            let mut done: Vec<(String, Hash, Instant)> = vec![]; let begin = Instant::now();
            for k in 0..edits { let f = &names[names.len() / 2 + (k * 7907) % (names.len() / 2)]; let text = format!("edit {k} {load} {checks}\n").repeat(300); put(&roots[0].join(f), &text); done.push((f.clone(), hash(text.as_bytes()), Instant::now())); thread::sleep(Duration::from_millis(400 + (k as u64 * 37) % 60)) }
            thread::sleep(Duration::from_millis(1500)); let took = begin.elapsed().as_secs_f64(); end.store(true, Relaxed); other.join().unwrap(); thread::sleep(Duration::from_millis(700)); stop.store(true, Relaxed); let x = p.join().unwrap(); let y = q.join().unwrap(); let l = landed.lock().unwrap();
            let mut wait: Vec<f64> = done.iter().filter_map(|(f, h, t)| l.get(f)?.iter().find(|z| z.0 == *h).map(|z| (z.1 - *t).as_secs_f64() * 1e3)).collect(); let lost = done.len() - wait.len();
            let equal = names.iter().collect::<HashSet<_>>().iter().filter(|f| fs::read(roots[0].join(f)).unwrap() != fs::read(roots[1].join(f)).unwrap()).count();
            println!("  {load:5} {} edits {} not arrived {lost} files different at the end {equal}\n        from saved here to confirmed there, with 200 ms quiet period: median {:.1} ms, p95 {:.1}, worst {:.1}; time in the pipeline per batch: here {:.1} ms, there {:.1} ms", if checks { "all checks," } else { "bare,      " }, done.len(), quant(&mut wait, 0.5), quant(&mut wait, 0.95), quant(&mut wait, 1.0), x.busy * 1e3 / x.cuts as f64, y.busy * 1e3 / y.cuts.max(1) as f64);
            for (n, c) in [("here ", &x), ("there", &y)] { let k = c.files.max(1) as f64; println!("        {n} per file: CPU {:.2} ms, {:.1} opens, {:.1} metadata queries, {:.1} KB read, {:.1} KB written, {:.2} flushes, {:.2} process lists | folder listings {} | read again {} | batches {} | files {}", c.cpu * 1e3 / k, c.opens as f64 / k, c.stats as f64 / k, c.read as f64 / k / 1e3, c.written as f64 / k / 1e3, c.flushes as f64 / k, c.processes as f64 / k, c.listings, c.again, c.cuts, c.files) }
            println!("        whole run {took:.0} s: {:.2}% of a core for both sides", (x.cpu + y.cpu + sys::EVENT_CPU.load(Relaxed).saturating_sub(events) as f64 / 1e6) / took * 100.0);
        }
    }
    let _ = fs::remove_dir_all(&top);
}
fn put(p: &Path, text: &str) { for _ in 0..200 { if fs::write(p, text).is_ok() { return } thread::sleep(Duration::from_millis(2)) } panic!("cannot write {p:?}") }

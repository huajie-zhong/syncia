//! Everything that the core asks of its laptop, against every answer that the system can give.
//!
//! The core is proved for a world that keeps the promises of `core/src/env.rs`. Here the code that ships in between
//! (`local/`) runs on a simulated computer: every operation, in every situation that a person, a program or a drive can
//! make of one file, with every error at every single call to the system, and with every such change right before every
//! single call. That list ends. `judge` holds the promises, and it looks at the computer itself and not at the answer.
//!
//! `calls`: the situations, and the faults if nothing else is the case. `calls both I N`: every fault in every situation, part I of N (from 0). `calls SYSTEM OPERATION SITUATION [FAULT]`: one, with every call.
use sim_os::kernel::{self, computer, Code, Computer, Verdict, What, DELETE, READ, TOP, WRITE};
use std::{cell::{Cell, RefCell}, collections::{BTreeMap, BTreeSet}, path::Path as File, rc::Rc, sync::{atomic::{AtomicUsize, Ordering}, Mutex}};
use syncia_core::{At, Body as _, Change, Changes, Disk, Hash, Id, Moved, Pack, PackItem, Path, Row, Store};
#[global_allocator] static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The file that everything is about, and others that are there too.
const FILE: &[u8] = b"d/e/b";
const FILES: [(&str, &str); 5] = [("a", "text of a"), ("d/c", "text of c"), ("d/e/b", "old text"), ("d/e/f", "text of f"), ("in/b", "text inside")];
const ROOT: &str = "/sync";
const SIDE: &str = "/sync.syncia";

/// What a call can fail with, whatever is there. Not in it: that something is missing, exists or has another kind, which
/// a system says only when it is so. That is the one thing that Syncia has to take from it.
fn errors(windows: bool) -> Vec<(&'static str, Code)> {
    use Code::*;
    let one = |name, n| (name, Other(n, n));
    if windows {
        vec![("denied", Access), ("in use", Sharing), ("broken", Broken), ("full", Full), ("handle", Other(0, 6)), ("not enough memory", TooMany), ("wrong parameter", Invalid), ("cannot be reached", Loop),
            one("a part is locked", 33), one("being deleted", 303), one("mapped", 1224), one("NTFS is damaged", 1392), one("the disk is damaged", 1393), one("write protected", 19), one("no such drive", 21),
            one("the link cannot be followed", 1921), one("the disk is gone", 1006), one("the device is gone", 433), one("OneDrive does not run", 362), one("OneDrive failed", 389), one("wrong checksum", 23), one("any other", 31)]
    } else {
        vec![("denied", Access), ("not the owner", Owner), ("broken", Broken), ("full", Full), ("in use", Sharing), ("again", Again), ("wrong parameter", Invalid),
            one("over quota", libc::EDQUOT), one("read only", libc::EROFS), one("stale", libc::ESTALE), one("too many open", libc::EMFILE), one("not enough memory", libc::ENOMEM), one("the device is gone", libc::ENODEV), one("not connected", libc::ENOTCONN), one("any other", libc::EPROTO)]
    }
}

fn id(c: &Computer, path: &str) -> Option<u64> { let mut at = TOP; for n in kernel::names(path.as_bytes()) { at = *c.dir(at).ok()?.get(n)? } Some(at) }
fn put(c: &mut Computer, now: i64, path: &str, text: &str) {
    let (dir, name) = path.rsplit_once('/').unwrap();
    let mut at = TOP;
    // Nothing, if something is in the way.
    for n in kernel::names(dir.as_bytes()) { let Ok(d) = c.dir(at) else { return }; at = match d.get(n) { Some(x) => *x, None => match c.add(at, n, What::Dir(Default::default()), 0o755, now) { Ok(x) => x, Err(_) => return } } }
    if let Ok(n) = c.add(at, name.as_bytes(), What::File(0), 0o644, now) { write(c, now, n, text) }
}
fn write(c: &mut Computer, now: i64, n: u64, text: &str) { if text.is_empty() { return } let h = 1_000_000; if c.open(h, n, WRITE, 7, false).is_ok() { let _ = c.write_at(h, 0, text.as_bytes(), now); c.close(h) } }
fn moves(c: &mut Computer, now: i64, a: &str, b: &str) { let part = |c: &Computer, p: &str| { let (d, n) = p.rsplit_once('/').unwrap(); Some((id(c, d)?, n.to_string())) }; if let (Some((a, an)), Some((b, bn))) = (part(c, a), part(c, b)) { let _ = c.rename((a, an.as_bytes()), (b, bn.as_bytes()), false, now); } }
fn delete(c: &mut Computer, now: i64, p: &str) {
    let Some(n) = id(c, p) else { return };
    let (d, name) = p.rsplit_once('/').unwrap();
    let dir = c.dir(n).ok().map(|all| all.keys().map(|k| format!("{p}/{}", String::from_utf8_lossy(k))).collect::<Vec<_>>());
    for x in dir.iter().flatten() { delete(c, now, x) }
    let d = id(c, d).unwrap();
    let _ = c.remove(d, name.as_bytes(), dir.is_some(), now);
}
fn link(c: &mut Computer, now: i64, p: &str, to: &str) { let (d, n) = p.rsplit_once('/').unwrap(); if let Some(d) = id(c, d) { let _ = c.add(d, n.as_bytes(), What::Link(to.into()), 0o777, now); } }

/// What can be the case with the file, the folders above it and the synced folder.
const SITUATIONS: &[&str] = &["nothing", "saved again", "saved by replacing it", "a new one is renamed over it", "deleted", "a folder has its name", "a link has its name", "moved within", "only its case is another", "OneDrive has its content",
    "nobody may read it", "it belongs to somebody else", "open, others may do all", "open, others may read", "open, others may nothing", "written into", "being read",
    "its folder is deleted", "its folder is moved within", "its folder is moved out", "a file has the name of its folder", "its folder's case is another", "its folder is a link to another drive", "its folder is a link that leads nowhere", "its folder is a link to an empty folder", "its folder is a link to one within", "the folder above is a link to another drive",
    "a drive appears in its folder", "nobody may enter its folder", "its folder can be entered but not listed", "its folder can be listed but not entered",
    "the synced folder is deleted", "another folder has its place", "the synced folder is moved", "the drive is not there", "the disk is full"];
fn happen(s: &str, c: &mut Computer, now: i64) {
    let (f, dir) = ("/sync/d/e/b", "/sync/d/e");
    let hold = |c: &mut Computer, access, share| if let (Some(n), false) = (id(c, f), c.open.contains_key(&2_000_000)) { if c.open(2_000_000, n, access, share, false).is_ok() { c.open.get_mut(&2_000_000).unwrap().person = true } };
    let rights = |c: &mut Computer, p, mode| if let Some(n) = id(c, p) { let _ = c.rights(n, mode, now); };
    let away = |c: &mut Computer, p: &str, to: &str| { moves(c, now, p, "/far/moved"); link(c, now, p, to) };
    match s {
        "nothing" => {}
        "saved again" => if let Some(n) = id(c, f) { write(c, now, n, "saved again") },
        "saved by replacing it" => { delete(c, now, f); if id(c, dir).is_some() { put(c, now, f, "a new file") } }
        "a new one is renamed over it" => if let Some(d) = id(c, dir) { put(c, now, "/far/new", "a new file"); let far = id(c, "/far").unwrap(); let _ = c.rename((far, b"new"), (d, b"b"), true, now); },
        "deleted" => delete(c, now, f),
        "a folder has its name" => { delete(c, now, f); if id(c, dir).is_some() { put(c, now, "/sync/d/e/b/x", "in the folder") } }
        "a link has its name" => { delete(c, now, f); link(c, now, f, "/far/x") }
        "moved within" => moves(c, now, f, "/sync/moved"),
        "only its case is another" => moves(c, now, f, "/sync/d/e/B"),
        "OneDrive has its content" => if let Some(n) = id(c, f) { c.away(n) },
        "nobody may read it" => rights(c, f, 0),
        "it belongs to somebody else" => if let Some(n) = id(c, f) { c.own(n, false, now) },
        "open, others may do all" => hold(c, READ | WRITE, 7),
        "open, others may read" => hold(c, READ | WRITE, READ),
        "open, others may nothing" => hold(c, READ, 0),
        "being read" => hold(c, READ, READ | DELETE),
        "written into" => { hold(c, READ | WRITE, 7); if c.open.contains_key(&2_000_000) { let _ = c.write_at(2_000_000, 0, b"half", now); } }
        "its folder is deleted" => delete(c, now, dir),
        "its folder is moved within" => moves(c, now, dir, "/sync/d2"),
        "its folder is moved out" => moves(c, now, dir, "/far/moved"),
        "a file has the name of its folder" => { delete(c, now, dir); if id(c, "/sync/d").is_some() { put(c, now, dir, "a file now") } }
        "its folder's case is another" => moves(c, now, dir, "/sync/d/E"),
        "its folder is a link to another drive" => away(c, dir, "/far/moved"),
        "its folder is a link that leads nowhere" => away(c, dir, "/nowhere/moved"),
        "its folder is a link to an empty folder" => away(c, dir, "/far/empty"),
        "its folder is a link to one within" => away(c, dir, "/sync/in"),
        "the folder above is a link to another drive" => away(c, "/sync/d", "/far/moved"),
        "a drive appears in its folder" => if let Some(d) = id(c, "/sync/d") { if c.dir(d).is_ok_and(|d| d.get(&b"e"[..]).is_some_and(|e| c.dir(*e).is_ok())) { c.mount(d, b"e", now); } },
        "nobody may enter its folder" => rights(c, dir, 0),
        "its folder can be entered but not listed" => rights(c, dir, 0o311),
        "its folder can be listed but not entered" => rights(c, dir, 0o444),
        "the synced folder is deleted" => delete(c, now, ROOT),
        "another folder has its place" => { moves(c, now, ROOT, "/far/moved"); let _ = c.add(TOP, b"sync", What::Dir(Default::default()), 0o755, now); }
        "the synced folder is moved" => moves(c, now, ROOT, "/far/moved"),
        "the drive is not there" => if id(c, ROOT).is_some() { c.mount(TOP, b"sync", now); },
        "the disk is full" => c.full = true,
        s => panic!("{s}?"),
    }
}

/// What is really the case with a path.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Truth {
    File(Hash),
    /// Somebody deleted it, or renamed it, or put something else in its place.
    Gone,
    /// The name leads to another place, or the folder is not this one: nobody can say that the file was deleted.
    Elsewhere,
}
fn truth(c: &Computer, top: u64, path: &[u8]) -> Truth {
    match walk(c, top, path) { Truth::Gone if id(c, ROOT) != Some(top) => Truth::Elsewhere, t => t }
}
fn walk(c: &Computer, top: u64, path: &[u8]) -> Truth {
    if !c.nodes.contains_key(&top) { return Truth::Gone }
    let all: Vec<&[u8]> = kernel::names(path).collect();
    let mut at = top;
    for (i, name) in all.iter().enumerate() {
        let Some(&next) = c.dir(at).ok().and_then(|d| d.get(*name)) else { return Truth::Gone };
        let (n, last) = (c.node(next), i + 1 == all.len());
        if n.away { return Truth::Elsewhere }
        match &n.what {
            What::File(_) if last => return Truth::File(hash(c.bytes(next))),
            What::File(_) => return Truth::Gone,
            What::Dir(_) if last => return Truth::Gone,
            What::Dir(_) if n.device != c.node(top).device => return Truth::Elsewhere,
            What::Dir(_) => {}
            What::Link(_) if c.windows => return Truth::Elsewhere,
            What::Link(to) if last => return Truth::File(sim_local_linux::Kind::Link.version_of(to)),
            // On Linux a link is a file too. Where it leads within the folder, the files are synced there.
            What::Link(to) => return if c.find(at, to, true).is_ok_and(|n| c.under(n, top)) { Truth::Gone } else { Truth::Elsewhere },
        }
        at = next
    }
    Truth::Gone
}
fn hash(text: &[u8]) -> Hash { sim_local_linux::Body::new(sim_local_linux::Kind::File, text.to_vec()).hash() }
trait Version { fn version_of(self, bytes: &[u8]) -> Hash; }
impl Version for sim_local_linux::Kind { fn version_of(self, bytes: &[u8]) -> Hash { sim_local_linux::Body::new(self, bytes.to_vec()).hash() } }
/// In what was moved out of the synced folder as a whole: as if the folder had been moved a moment later.
fn within_moved(c: &Computer, n: u64) -> bool { id(c, "/far/moved").is_some_and(|m| c.under(n, m)) }
/// Every content that is somewhere on this computer.
fn texts(c: &Computer, top: u64) -> BTreeSet<Vec<u8>> { c.nodes.iter().filter(|n| matches!(n.1.what, What::File(_)) && n.1.len < 100 && (c.path(*n.0).is_some() || c.under(*n.0, top))).map(|n| c.bytes(*n.0).to_vec()).filter(|b| !b.is_empty()).collect() }

const OPERATIONS: &[&str] = &["stat", "look", "read", "changes", "all changes", "is it in use", "take it out", "put the new one in place", "put the old one back", "keep it in history", "keep the old one in history", "prepare a new file", "write the list", "read the list", "remove what was prepared", "what is left over", "damaged", "a batch", "records", "pack", "close", "open"];

/// Calls for one operation.
const ENOUGH: usize = 5000;

#[derive(Clone, Debug)]
enum Fault { None, /** at this call, only once or from then on */ Error(usize, bool, usize), /** right before this call */ Happens(usize, &'static str) }
#[derive(Clone, Debug)]
struct Case { windows: bool, op: &'static str, first: &'static str, fault: Fault, watch: bool }
struct Ran { calls: usize, wrong: Option<String>, /** the core was told to stop */ stopped: bool }

macro_rules! system { ($name:ident, $local:ident) => { mod $name {
    use super::*;
    use $local::{Body, Kind, Options, Place};

    fn body(text: &str) -> Body { Body::new(Kind::File, text.as_bytes().to_vec()) }
    fn options() -> Options { Options { patience: std::time::Duration::from_millis(50), packs: 1 << 16, pads: 4, ..Options::default() } }
    fn open() -> $local::Place { try_open().unwrap() }
    fn try_open() -> Result<Place, $local::Error> { Place::open(File::new(ROOT), File::new(SIDE), options()) }

    pub fn run(case: &Case, talk: bool) -> Ran {
        kernel::start(&[case.windows], 1);
        kernel::hook(None);
        let r = kernel::on(0, || on(case, talk));
        kernel::hook(None);
        kernel::stop();
        r
    }
    fn on(case: &Case, talk: bool) -> Ran {
        let file = Path::new(FILE);
        let live = At::Live(file.clone());
        let (new, old, ready) = (At::New(5, 0), At::Old(5, 0), At::Ready(5));
        let top = computer(0, |c, now| {
            for (p, text) in FILES { put(c, now, &format!("{ROOT}/{p}"), text) }
            put(c, now, "/far/b", "text elsewhere");
            let far = id(c, "/far").unwrap();
            c.add(far, b"empty", What::Dir(Default::default()), 0o755, now).unwrap();
            c.settle();
            id(c, ROOT).unwrap()
        });
        let born = computer(0, |c, _| c.node(top).born);
        let folder = computer(0, |c, _| id(c, "/sync/d").unwrap());
        kernel::pause(std::time::Duration::from_secs(1));
        let mut place = open();
        // The records know all of it.
        let rows = |place: &mut Place| FILES.iter().map(|(p, _)| { let p = Path::new(p.as_bytes()); let seen = place.look(&At::Live(p.clone())).unwrap(); let agreed = Some(seen.map(|s| s.hash)); (p, Row { seen, agreed, ..Row::default() }) }).collect::<BTreeMap<_, _>>();
        let change = Change { rows: rows(&mut place), ..Change::default() };
        place.commit(change).unwrap();
        place.flush_records().unwrap();
        if case.watch { place.watch(|| ()).unwrap(); place.changes().unwrap(); }
        // What came before this operation.
        if matches!(case.op, "take it out" | "put the new one in place" | "put the old one back" | "remove what was prepared" | "what is left over" | "read the list" | "keep the old one in history" | "damaged") {
            place.write(&new, &body("new text")).unwrap();
            place.ready(5, &[&file]).unwrap();
            place.flush().unwrap()
        }
        if matches!(case.op, "put the new one in place" | "put the old one back" | "keep the old one in history") { assert!(matches!(place.rename(&live, &old).unwrap(), Moved::Done(_))) }
        if case.op == "damaged" { assert!(matches!(place.rename(&live, &old).unwrap(), Moved::Done(_))); assert!(matches!(place.rename(&new, &live).unwrap(), Moved::Done(_))) }
        if case.op == "keep the old one in history" { assert!(matches!(place.rename(&new, &live).unwrap(), Moved::Done(_))) }
        kernel::pause(std::time::Duration::from_secs(1));
        computer(0, |c, now| happen(case.first, c, now));
        kernel::run_background(0);

        let before = computer(0, |c, _| c.clone());
        let recorded = place.row(&file).here();
        let seen = Rc::new(RefCell::new(vec![truth(&before, top, FILE)]));
        let lost = Rc::new(RefCell::new(BTreeSet::new())); // by the person
        let calls = Rc::new(Cell::new(0));
        let errors = errors(case.windows);
        let (n, s, l, fault, from) = (calls.clone(), seen.clone(), lost.clone(), case.fault.clone(), Cell::new(None));
        kernel::hook(Some(Rc::new(move |_, name| {
            let k = n.get();
            n.set(k + 1);
            let mut verdict = Verdict::Go;
            if k > ENOUGH { return Verdict::Fail(Code::Broken) }
            let note = |s: &RefCell<Vec<Truth>>| { let t = computer(0, |c, _| truth(c, top, FILE)); if s.borrow().last() != Some(&t) { s.borrow_mut().push(t) } };
            note(&s);
            match &fault {
                Fault::Happens(at, what) if *at == k => computer(0, |c, now| { let was = texts(c, top); happen(what, c, now); let is = texts(c, top); if what.contains("link") || what.contains("replacing") { s.borrow_mut().push(Truth::Gone) } /* for a moment nothing had the name */ l.borrow_mut().extend(was.difference(&is).cloned()) }),
                Fault::Error(at, once, e) => {
                    if *at == k { from.set(Some(name)) }
                    if *at == k || !*once && from.get() == Some(name) { verdict = Verdict::Fail(errors[*e].1) }
                }
                _ => {}
            }
            note(&s);
            if talk { println!("  {k} {name}{}   {:?}", if matches!(verdict, Verdict::Fail(_)) { " fails" } else { "" }, s.borrow().last().unwrap()) }
            verdict
        })));

        // The operation, and what its answer means.
        let mut wrong: Option<String> = None;
        let mut bad = |text: String| if wrong.is_none() { wrong = Some(text) };
        let text = |at: &At| computer(0, |c, _| { let p = match at { At::New(n, i) => format!("{SIDE}/work/{n}/{i}.new"), At::Old(n, i) => format!("{SIDE}/work/{n}/{i}.old"), At::Live(_) => return match truth(c, top, FILE) { Truth::File(h) => Some(h), _ => None }, _ => unreachable!() }; id(c, &p).map(|n| hash(c.bytes(n))) });
        // Beside Syncia's own folder. If somebody moves the folder in the same moment, the file is in it.
        let landed = |text: &[u8]| computer(0, |c, _| { let own = id(c, SIDE).unwrap(); c.nodes.keys().any(|n| c.bytes(*n) == text && !c.under(*n, own)) });
        let mut place = Some(place);
        let p = place.as_mut().unwrap();
        let steady = matches!(case.fault, Fault::None);
        // The file is there or not, says Syncia: was it so at any moment?
        let judge = |what: Option<Hash>, denied: bool| -> Option<String> {
            let seen = seen.borrow();
            match what {
                None if seen.contains(&Truth::Gone) => None,
                None => Some(format!("says that the file is not there, but {}", if matches!(seen[0], Truth::File(_)) { "it is" } else { "nobody deleted it" })),
                Some(h) if seen.contains(&Truth::File(h)) => None,
                Some(h) if denied && Some(h) == recorded => None,
                Some(_) => Some("shows a content that the file never had".into()),
            }
        };
        let mut stopped = false;
        macro_rules! ok { ($r:expr) => { match $r { Ok(x) => Some(x), Err(_) => { stopped = true; None } } } }
        match case.op {
            "stat" => if let Some(x) = ok!(p.stat(&live)) {
                let denied = p.denied().contains(&file);
                match x { None => if let Some(e) = judge(None, denied) { bad(e) }, Some(_) if !denied && !seen.borrow().iter().any(|t| matches!(t, Truth::File(_))) => bad("says that the file is there, and it is not".into()), _ => {} }
            },
            "look" => if let Some(x) = ok!(p.look(&live)) { let denied = p.denied().contains(&file); if let Some(e) = judge(x.map(|s| s.hash), denied) { bad(e) } },
            "read" => if let Some(Some(b)) = ok!(p.read(&live)) { if let Some(e) = judge(Some(b.hash()), false) { bad(e) } },
            "changes" | "all changes" => {
                if case.op == "all changes" { p.look_at_all() }
                if let Some(x) = ok!(p.changes()) {
                    let (list, all) = match x { Changes::All(l) => (l, true), Changes::Some(l) => (l, false) };
                    let denied = p.denied();
                    computer(0, |c, _| {
                        let mut paths: BTreeSet<Vec<u8>> = FILES.iter().map(|f| f.0.as_bytes().to_vec()).collect();
                        for n in c.nodes.keys() { if let (true, false, Some(p)) = (c.under(*n, top), c.dir(*n).is_ok(), c.path(*n)) { if let Some(p) = p.strip_prefix(b"/sync/") { paths.insert(p.to_vec()); } } }
                        if id(c, ROOT) != Some(top) { return None } // the next step notices it
                        for path in paths {
                            let q = Path::new(&path);
                            let was = FILES.iter().find(|f| f.0.as_bytes() == path).map(|f| hash(f.1.as_bytes()));
                            let now = match truth(c, top, &path) { Truth::File(h) => Some(h), Truth::Gone => None, Truth::Elsewhere => continue };
                            // Changed while Syncia looked: the next event, or the next look, tells.
                            let late = |n| c.open.values().any(|h| h.node == n && h.late); // NTFS tells it when the program closes the file
                            if id(c, &format!("{ROOT}/{}", String::from_utf8_lossy(&path))).is_some_and(late) { continue }
                            let at = |c: &Computer| id(c, &format!("{ROOT}/{}", String::from_utf8_lossy(&path)));
                            if now == was || !steady && (truth(&before, top, &path) != truth(c, top, &path) || at(&before) != at(c)) { continue }
                            let hidden = denied.iter().any(|d| d.bytes().is_empty() || path == d.bytes() || path.starts_with(&[d.bytes(), b"/"].concat()));
                            if !(list.contains(&q) || all && was.is_some() || hidden || p.unsure()) { return Some(format!("does not name {q:?}, which {}", if now.is_none() { "is gone" } else { "is new or changed" })) }
                        }
                        None
                    }).into_iter().for_each(&mut bad)
                }
            }
            "is it in use" => if let Some(x) = ok!(p.in_use(&live)) { let writes = computer(0, |c, _| id(c, "/sync/d/e/b").is_some_and(|n| c.open.values().any(|h| h.person && h.node == n && matches!(c.node(n).what, What::File(_)) && h.access & WRITE != 0))); let unknown = !case.windows && (matches!(case.fault, Fault::Error(..)) || format!("{case:?}").contains("somebody else")); // Linux does not tell it about files of somebody else
                if !x && writes && !unknown { bad("says that no program writes into it, but one does".into()) } },
            "take it out" => {
                match ok!(p.rename(&live, &old)) {
                    Some(Moved::Done(_)) => if text(&old).is_none() { bad("says that it moved, and it did not".into()) },
                    Some(_) => if text(&old).is_some() { bad("says that it did not move, but it did".into()) },
                    None => {}
                }
            }
            "put the new one in place" => match ok!(p.rename(&new, &live)) {
                Some(Moved::Done(_)) => if !seen.borrow().contains(&Truth::File(hash(b"new text"))) && !landed(b"new text") && p.still_there().is_ok() { bad("says that it is in place, and it is not".into()) },
                Some(_) => if text(&new).is_none() { bad("says that it is not in place, but it left".into()) },
                None => {}
            },
            "put the old one back" => match ok!(p.rename(&old, &live)) {
                Some(Moved::Done(_)) => if !seen.borrow().contains(&Truth::File(hash(b"old text"))) && !landed(b"old text") && p.still_there().is_ok() { bad("says that it is back, and it is not".into()) },
                Some(_) => if text(&old).is_none() { bad("says that it is not back, but it left".into()) },
                None => {}
            },
            "keep it in history" | "keep the old one in history" => {
                let from = if case.op == "keep it in history" { &live } else { &old };
                match ok!(p.keep(from, Some(&file))) {
                    Some(Some(_)) => if text(from).is_some() && from == &old || !computer(0, |c, _| id(c, &format!("{SIDE}/history")).is_some_and(|h| c.nodes.keys().any(|n| c.dir(*n).is_err() && c.under(*n, h)))) { bad("says that it is in history, and it is not".into()) },
                    Some(None) => if from == &old && text(from).is_none() { bad("says that it is not in history, but it left".into()) },
                    None => {}
                }
            }
            "prepare a new file" => if ok!(p.write(&new, &body("new text"))).is_some() && text(&new) != Some(hash(b"new text")) { bad("says that it is written, and it is not".into()) },
            "write the list" => if ok!(p.ready(5, &[&file])).is_some() { kernel::hook(None); if ok!(p.ready_paths(5)) != Some(vec![file.clone()]) { bad("says that the list is written, and it is not".into()) } },
            "read the list" => if let Some(x) = ok!(p.ready_paths(5)) { if x != [file.clone()] { bad("does not show the list that is there".into()) } },
            "remove what was prepared" => if ok!(p.remove(&new)).is_some() && text(&new).is_some() { bad("says that it is removed, and it is not".into()) } else { lost.borrow_mut().insert(b"new text".to_vec()); },
            "what is left over" => if let Some(x) = ok!(p.leftovers()) { if !x.contains(&new) || !x.contains(&ready) { bad("does not name a file that is left over".into()) } },
            "damaged" => { ok!(p.damaged(&live, &body("new text"))); }
            "a batch" => {
                // As the core does it: everything is flushed before the next step counts on it.
                let r: Result<bool, syncia_core::Stop> = (|| { p.write(&new, &body("new text"))?; p.ready(5, &[&file])?; p.flush()?; p.harden()?; let out = p.rename(&live, &old)?; let done = matches!(out, Moved::Done(_)) && matches!(p.rename(&new, &live)?, Moved::Done(_)); p.flush()?; p.harden()?; Ok(done) })();
                if let Some(done) = ok!(r) {
                    let undisturbed = matches!(case.fault, Fault::None | Fault::Error(..)) && case.first == "nothing";
                    if done && undisturbed {
                        kernel::hook(None);
                        computer(0, |c, _| c.cut(0, || false));
                        if text(&live) != Some(hash(b"new text")) { bad("says that it is on the disk, and a power cut takes it".into()) }
                        if text(&old) != Some(hash(b"old text")) { bad("says that the old file is on the disk, and a power cut takes it".into()) }
                    }
                }
            }
            "records" => {
                let q = Path::new(b"x");
                let row = Row { agreed: Some(Some(hash(b"x"))), ..Row::default() };
                let r = p.commit(Change { rows: [(q.clone(), row.clone())].into(), ..Change::default() }).and_then(|_| p.flush_records()).and_then(|_| p.harden());
                let sure = ok!(r).is_some();
                kernel::hook(None);
                if case.first == "nothing" && steady | matches!(case.fault, Fault::Error(..)) {
                    computer(0, |c, _| c.cut(0, || false));
                    std::mem::forget(place.take()); // it ended with the power
                    kernel::end_background(0);
                    let p = place.insert(open());
                    let is = p.row(&q);
                    if sure && is != row { bad("says that the records are on the disk, and a power cut takes them".into()) }
                    if !sure && is != row && is != Row::default() || p.row(&file).here() != recorded { bad("the records are damaged".into()) }
                }
            }
            "pack" => {
                let pack = Pack { no: 1, id: Id(7), after: None, items: vec![PackItem { path: file.clone(), base: recorded, new: Some(body("new text")), refused: false }], memory: syncia_core::Memory { past: vec![], points: syncia_core::Points::All(vec![]) } };
                if ok!(p.add_pack(pack.clone()).and_then(|_| p.flush_packs())).is_some() {
                    kernel::hook(None);
                    computer(0, |c, _| c.cut(0, || false));
                    std::mem::forget(place.take());
                    kernel::end_background(0);
                    if case.first == "nothing" && !matches!(case.fault, Fault::Happens(..)) && place.insert(open()).pack(1) != Some(pack) { bad("says that the batch is on the disk, and a power cut takes it".into()) }
                }
            }
            "close" => { let p = place.take().unwrap(); if let Err(e) = p.close() { stopped = true; if talk { println!("  {e}") } } }
            "open" => {
                drop(place.take());
                match try_open() {
                    Ok(p) => { if p.row(&file).here() != recorded && p.error().is_none() { bad("opens without the records".into()) } place = Some(p) }
                    Err(e) => { stopped = true; if talk { println!("  {e}") } }
                }
            }
            op => panic!("{op}?"),
        }
        kernel::hook(None);
        if let Some(p) = &place { if let Some(e) = p.error() { if talk { println!("  stops: {e}") } } else if stopped && !matches!(case.op, "close" | "open" | "records" | "pack") { bad("stops without a reason".into()) } }
        // Whatever is the case with one file or its folders, the others go on.
        let small = |s: &str| !matches!(s, "the synced folder is deleted" | "another folder has its place" | "the synced folder is moved" | "the drive is not there" | "the disk is full");
        if stopped && small(case.first) && match case.fault { Fault::None => true, Fault::Happens(_, s) => small(s), Fault::Error(..) => false } { bad("stops everything because of one file".into()) }
        // Whatever was answered: nothing is gone that no person took away.
        let after = computer(0, |c, _| c.clone());
        if after.boots == before.boots && after.nodes.get(&top).is_some_and(|n| n.born == born) {
            for t in texts(&before, top).difference(&texts(&after, top)) { if !lost.borrow().contains(t) && FILES.iter().any(|f| f.1.as_bytes() == t) | [&b"new text"[..], b"saved again", b"a new file", b"a file now", b"in the folder", b"text elsewhere"].contains(&&t[..]) { bad(format!("{:?} is nowhere any more", String::from_utf8_lossy(t))) } }
        }
        // And nothing of it is somewhere outside. Windows moves by name: if somebody puts a link in the place of the folder
        // between the last look at it and the move, the new file goes there. The other laptop still has it.
        let moved_later = matches!(case.fault, Fault::Happens(..)) || matches!(case.op, "damaged" | "keep the old one in history");
        let race = case.windows && matches!(case.fault, Fault::Happens(_, s) if s.contains("link"));
        if let (Some(far), false) = (id(&after, "/far"), race) { for (n, x) in &after.nodes { if matches!(x.what, What::File(_)) && after.under(*n, far) && !after.under(*n, top) && after.bytes(*n) == b"new text" && !(moved_later && (after.nodes.contains_key(&folder) && after.under(*n, folder) || within_moved(&after, *n))) { bad("the new file went to another drive".into()) } } }
        // The next start is as good as ever.
        if stopped { drop(place.take()); kernel::end_background(0); if id(&after, ROOT) == Some(top) && after.node(top).born == born { computer(0, |c, _| { c.full = false; c.open.clear() }); match try_open() { Ok(p) => if p.row(&file).here() != recorded { bad("the records are gone after the next start".into()) }, Err(e) => bad(format!("the next start fails: {e}")) } } }
        if calls.get() > ENOUGH { wrong = Some("goes on and on".into()) }
        Ran { calls: calls.get(), wrong, stopped }
    }
} } }
system!(linux, sim_local_linux);
system!(windows, sim_local_windows);

fn run(case: &Case, talk: bool) -> Ran {
    let r = std::panic::catch_unwind(|| if case.windows { windows::run(case, talk) } else { linux::run(case, talk) });
    r.unwrap_or_else(|e| { kernel::hook(None); Ran { calls: 0, wrong: Some(format!("panics: {}", e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default().chars().take(150).collect::<String>())), stopped: true } })
}
/// Windows has no such thing, or Linux. A drive in a folder is a link on Windows.
fn possible(windows: bool, s: &str) -> bool {
    if windows { !matches!(s, "nobody may enter its folder" | "its folder can be entered but not listed" | "its folder can be listed but not entered" | "it belongs to somebody else" | "a drive appears in its folder") } else { !matches!(s, "only its case is another" | "its folder's case is another" | "OneDrive has its content") }
}
fn describe(case: &Case) -> String {
    let fault = match &case.fault { Fault::None => String::new(), Fault::Error(k, once, e) => format!("{}{k}:{}", if *once { "once " } else { "" }, errors(case.windows)[*e].0), Fault::Happens(k, s) => format!("{k}:{s}") };
    format!("{} \"{}\" \"{}{}\" \"{fault}\"", if case.windows { "windows" } else { "linux" }, case.op, if case.watch { "" } else { "unwatched " }, case.first)
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::panic::set_hook(Box::new(|p| if std::env::var("TALK").is_ok() { println!("{p}") }));
    if args.len() >= 3 && args[0] != "both" {
        let windows = args[0] == "windows";
        let (watch, first) = args[2].strip_prefix("unwatched ").map_or((true, &args[2][..]), |f| (false, f));
        let find = |all: &[&'static str], x: &str| *all.iter().find(|s| **s == x).unwrap_or_else(|| panic!("{x}: one of {all:?}"));
        let fault = args.get(3).filter(|f| !f.is_empty()).map_or(Fault::None, |f| {
            let (once, f) = f.strip_prefix("once ").map_or((false, &f[..]), |f| (true, f));
            let (k, what) = f.split_once(':').unwrap();
            let k = k.parse().unwrap();
            errors(windows).iter().position(|e| e.0 == what).map_or_else(|| Fault::Happens(k, find(SITUATIONS, what)), |e| Fault::Error(k, once, e))
        });
        let r = run(&Case { windows, op: find(OPERATIONS, &args[1]), first: find(SITUATIONS, first), fault, watch }, true);
        println!("{}", r.wrong.unwrap_or("right".into()));
        return
    }
    let both = args.first().is_some_and(|a| a == "both");
    let (part, parts): (usize, usize) = if both { (args[1].parse().unwrap(), args[2].parse().unwrap()) } else { (0, 1) };
    // One job: a system, an operation and a situation, with every fault at every call.
    let mut jobs = vec![];
    for windows in [false, true] { for op in OPERATIONS { for first in SITUATIONS { for watch in [true, false] {
        if !possible(windows, first) || !watch && !matches!(*op, "changes" | "all changes") { continue }
        jobs.push(Case { windows, op, first, fault: Fault::None, watch })
    } } } }
    let jobs: Vec<Case> = jobs.into_iter().enumerate().filter(|j| j.0 % parts == part).map(|j| j.1).collect();
    let (next, runs, stops, found) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), Mutex::new(BTreeMap::<String, (usize, String)>::new()));
    std::thread::scope(|s| for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) { s.spawn(|| while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
        let one = |case: Case| {
            let r = run(&case, false);
            runs.fetch_add(1, Ordering::Relaxed);
            stops.fetch_add(r.stopped as usize, Ordering::Relaxed);
            if let Some(e) = r.wrong {
                let of = match &case.fault { Fault::None => case.first.to_string(), Fault::Error(_, _, n) => format!("{}, error: {}", case.first, errors(case.windows)[*n].0), Fault::Happens(_, s) => format!("{}, then {s}", case.first) };
                let e: String = e.lines().next().unwrap_or("").into();
                let _ = of;
                let mut f = found.lock().unwrap();
                let x = f.entry(format!("{} {}: {e}", if case.windows { "windows" } else { "linux" }, case.op)).or_insert((0, String::new()));
                x.0 += 1;
                let d = describe(&case);
                if x.1.is_empty() || matches!(case.fault, Fault::None) && !x.1.ends_with("\"\"") || d.len() < x.1.len() && !x.1.ends_with("\"\"") { x.1 = d }
            }
            r.calls
        };
        let calls = one(job.clone());
        if !both && job.first != "nothing" { continue }
        for k in 0..calls {
            for e in 0..errors(job.windows).len() { for once in [true, false] { one(Case { fault: Fault::Error(k, once, e), ..job.clone() }); } }
            for s in SITUATIONS.iter().filter(|s| possible(job.windows, s) && **s != "nothing") { one(Case { fault: Fault::Happens(k, s), ..job.clone() }); }
        }
    }); });
    let found = found.into_inner().unwrap();
    for (kind, (n, example)) in &found { println!("{kind}\n  {n} times, for example: calls {example}") }
    println!("{} runs, in {} of them Syncia stopped with a reason, {} kinds of broken promises", runs.into_inner(), stops.into_inner(), found.len());
    std::process::exit(!found.is_empty() as i32)
}

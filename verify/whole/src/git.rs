//! A small git on the simulated laptops. It writes the same files as the real one, in the same order and with the same locks, and
//! between any two of its steps Syncia may do something. It knows nothing of how Syncia reads them.
use crate::{judge::Files, program::{BESIDE, ROOT}, world::{files_if, short, Name, AWAY, OTHER}};
use serde::{Deserialize, Serialize};
use sim_os::kernel::{self, computer, Code, Computer, What, TOP};
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet, HashMap}, io::{Read, Write}, rc::Rc};

/// A repository can have one of these names. Files below them are not judged one by one: all of it together is one version.
pub const REPOS: [&str; 2] = ["r", "s"];
/// The folder of a worktree. It belongs to whichever of the two is there.
pub const TREE: &str = "w";
pub fn in_tree(path: &str) -> bool { path.starts_with("w/") }
/// A worktree cannot come before there is an answer about its main folder, and that one cannot go before there is one about the worktree.
pub fn waits(denied: &[u8], asked: &[u8]) -> bool { let main = |p: &[u8]| p == b"r/.git" || p == b"s/.git"; denied == b"w/.git" && main(asked) || main(denied) && asked == b"w/.git" || denied.ends_with(b"/.git") && asked == crate::judge::LIST.as_bytes() }
/// There is a worktree that git can work with.
pub fn here(c: &Computer) -> bool { repos(c, ROOT).contains(&TREE) }
/// Something is to be saved where there is no worktree yet, or no longer.
pub fn astray(l: usize, path: &str) -> bool { in_tree(path) && computer(l, |c, _| !repos(c, ROOT).contains(&TREE)) }
pub fn covered(path: &str) -> bool { REPOS.iter().chain([&TREE]).any(|r| path.strip_prefix(r).is_some_and(|p| p.starts_with('/'))) && !path.contains("/.git") }

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "'de: 'static"))]
pub enum Do {
    Init,
    Add(Name),
    /// What was added, or everything.
    Commit { all: bool },
    /// Opens this branch. If there is none, it begins here.
    Switch(Name),
    /// What Syncia shows of the other laptop, into the open branch. If both changed a file, ours stays.
    Merge,
    /// The branch is deleted.
    Drop(Name),
    /// The last commit of the open branch is given up.
    Back,
    /// All objects go into one pack, and all branches into one file.
    Pack,
    /// `git worktree add`, with this branch.
    Tree(Name),
    /// `git worktree remove`.
    Leave,
    /// This one in the worktree.
    In(Box<Do>),
}

type Id = [u8; 20];
fn hex(id: &Id) -> String { id.iter().map(|b| format!("{b:02x}")).collect() }
fn parse(text: &str) -> Option<Id> { let t = text.trim(); (t.len() == 40).then(|| { let mut id = [0; 20]; for i in 0..20 { id[i] = u8::from_str_radix(t.get(2 * i..2 * i + 2)?, 16).ok()? } Some(id) }).flatten() }
fn sha(bytes: &[u8]) -> Id { let mut s = sha1_smol::Sha1::new(); s.update(bytes); s.digest().bytes() }
fn zip(bytes: &[u8]) -> Vec<u8> { let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast()); z.write_all(bytes).unwrap(); z.finish().unwrap() }
fn unzip(bytes: &[u8]) -> Option<Vec<u8>> { let mut out = vec![]; flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut out).ok()?; Some(out) }
type Object = (&'static str, Vec<u8>);
fn full(o: &Object) -> Vec<u8> { [format!("{} {}\0", o.0, o.1.len()).as_bytes(), &o.1].concat() }
fn id_of(o: &Object) -> Id { sha(&full(o)) }
fn kind(name: &str) -> Option<&'static str> { ["commit", "tree", "blob"].into_iter().find(|k| *k == name) }

/// Path below the working directory: whether it may be run, and its content.
type Entries = BTreeMap<String, (bool, Id)>;

fn index_bytes(all: &Entries) -> Vec<u8> {
    let mut out = [&b"DIRC"[..], &2u32.to_be_bytes(), &(all.len() as u32).to_be_bytes()].concat();
    for (path, (run, id)) in all {
        let mut e = vec![0; 24];
        e.extend((if *run { 0o100755u32 } else { 0o100644 }).to_be_bytes());
        e.extend([0; 12]);
        e.extend(id);
        e.extend((path.len() as u16).to_be_bytes());
        e.extend(path.as_bytes());
        e.extend(vec![0; 8 - e.len() % 8]);
        out.extend(e)
    }
    let sum = sha(&out);
    out.extend(sum);
    out
}
fn read_index(bytes: &[u8]) -> Option<Entries> {
    let (body, sum) = bytes.split_at_checked(bytes.len().checked_sub(20)?)?;
    if sha(body) != sum || body.get(..8)? != b"DIRC\0\0\0\x02" { return None }
    let mut out = Entries::new();
    let mut at = 12;
    for _ in 0..u32::from_be_bytes(body[8..12].try_into().unwrap()) {
        let e = &body[at..];
        let mode = u32::from_be_bytes(e.get(24..28)?.try_into().ok()?);
        let len = (u16::from_be_bytes(e.get(60..62)?.try_into().ok()?) & 0xfff) as usize;
        out.insert(String::from_utf8_lossy(e.get(62..62 + len)?).into_owned(), (mode & 0o100 != 0, e[40..60].try_into().unwrap()));
        at += (62 + len) / 8 * 8 + 8
    }
    Some(out)
}
fn tree_of(all: &Entries, out: &mut Vec<Object>) -> Id {
    let mut names: BTreeMap<String, (&str, Id)> = BTreeMap::new();
    let mut dirs: BTreeMap<&str, Entries> = BTreeMap::new();
    for (path, e) in all { match path.split_once('/') { Some((d, rest)) => { dirs.entry(d).or_default().insert(rest.into(), *e); } None => { names.insert(path.clone(), (if e.0 { "100755" } else { "100644" }, e.1)); } } }
    for (d, below) in dirs { names.insert(format!("{d}/"), ("40000", tree_of(&below, out))); }
    let body = names.iter().flat_map(|(n, (mode, id))| [format!("{mode} {}\0", n.trim_end_matches('/')).as_bytes(), id].concat()).collect();
    out.push(("tree", body));
    id_of(out.last().unwrap())
}

/// A repository as it is on a laptop now.
struct Repo<'a> { c: &'a Computer, top: u64, git: u64, /** What all checkouts have in common. */ common: u64, packs: Vec<BTreeMap<Id, Object>> }
thread_local! {
    /// Packs and loose objects that were read before, by all their bytes.
    static READ: RefCell<HashMap<u64, Rc<BTreeMap<Id, Object>>>> = RefCell::default();
    /// Every state of a repository that was seen, by the text that stands for it.
    static HALF: RefCell<Vec<(usize, &'static str, bool)>> = RefCell::default();
    static STATES: RefCell<HashMap<String, Rc<State>>> = RefCell::default();
    /// Every line that a person writes into the list in this case.
    static LISTS: RefCell<Vec<&'static str>> = RefCell::default();
    /// The states with a file that one of these lines hides.
    static LISTED: RefCell<BTreeSet<String>> = RefCell::default();
}
fn number(bytes: &[u8]) -> u64 { use std::hash::{DefaultHasher, Hasher}; let mut h = DefaultHasher::new(); h.write(bytes); h.finish() }
/// Nothing if it is damaged.
fn loose(bytes: &[u8]) -> Rc<BTreeMap<Id, Object>> {
    remembered(bytes, || { let all = unzip(bytes)?; let end = all.iter().position(|b| *b == 0)?; let head = std::str::from_utf8(&all[..end]).ok()?; let (k, len) = head.split_once(' ')?; let o = (kind(k)?, all[end + 1..].to_vec()); (len.parse() == Ok(o.1.len())).then(|| [(sha(&all), o)].into()) })
}
fn remembered(bytes: &[u8], read: impl FnOnce() -> Option<BTreeMap<Id, Object>>) -> Rc<BTreeMap<Id, Object>> {
    let n = number(bytes);
    if let Some(known) = READ.with_borrow(|r| r.get(&n).cloned()) { return known }
    let new = Rc::new(read().unwrap_or_default());
    READ.with_borrow_mut(|r| { if r.len() > 5000 { r.clear() } r.insert(n, new.clone()) });
    new
}
fn pack_bytes(all: &BTreeMap<Id, Object>) -> (Vec<u8>, Vec<u8>, String) {
    let mut pack = [&b"PACK"[..], &2u32.to_be_bytes(), &(all.len() as u32).to_be_bytes()].concat();
    let mut places = vec![];
    for (id, (k, body)) in all {
        let at = pack.len();
        let mut n = body.len();
        let mut byte = (match *k { "commit" => 1u8, "tree" => 2, _ => 3 }) << 4 | (n & 15) as u8;
        n >>= 4;
        while n > 0 { pack.push(byte | 128); byte = (n & 127) as u8; n >>= 7 }
        pack.push(byte);
        pack.extend(zip(body));
        let mut crc = flate2::Crc::new();
        crc.update(&pack[at..]);
        places.push((id, at as u32, crc.sum()))
    }
    let sum = sha(&pack);
    pack.extend(sum);
    let mut idx = b"\xfftOc\0\0\0\x02".to_vec();
    for first in 0..=255u8 { idx.extend((places.iter().filter(|p| p.0[0] <= first).count() as u32).to_be_bytes()) }
    places.iter().for_each(|p| idx.extend(p.0));
    places.iter().for_each(|p| idx.extend(p.2.to_be_bytes()));
    places.iter().for_each(|p| idx.extend(p.1.to_be_bytes()));
    idx.extend(sum);
    let end = sha(&idx);
    idx.extend(end);
    (pack, idx, hex(&sum))
}
fn read_pack(pack: &[u8]) -> Rc<BTreeMap<Id, Object>> {
    remembered(pack, || {
        let (body, sum) = pack.split_at_checked(pack.len().checked_sub(20)?)?;
        if sha(body) != sum { return None }
        let (mut out, mut at) = (BTreeMap::new(), 12);
        while at < body.len() {
            let k = [None, Some("commit"), Some("tree"), Some("blob")].get((body[at] >> 4 & 7) as usize).copied().flatten()?;
            while body[at] & 128 != 0 { at += 1 }
            at += 1;
            let mut z = flate2::bufread::ZlibDecoder::new(&body[at..]);
            let mut o = vec![];
            z.read_to_end(&mut o).ok()?;
            at += z.total_in() as usize;
            out.insert(id_of(&(k, o.clone())), (k, o));
        }
        Some(out)
    })
}
impl<'a> Repo<'a> {
    /// `top`: from the top of the disk.
    fn new(c: &'a Computer, at: &str) -> Option<Repo<'a>> {
        let top = c.find(TOP, at.as_bytes(), true).ok()?;
        let git = c.child(top, b".git").ok()?;
        if c.dir(git).is_ok() { return Repo::at(c, top, git, git) }
        let own = c.find(TOP, own_of(c, at)?.as_bytes(), true).ok()?;
        Repo::at(c, top, own, c.parent(c.parent(own)?.0)?.0)
    }
    fn at(c: &'a Computer, top: u64, git: u64, common: u64) -> Option<Repo<'a>> {
        c.dir(git).ok()?;
        let mut r = Repo { c, top, git, common, packs: vec![] };
        for name in r.names("objects/pack") { if let Some(idx) = name.strip_suffix(".pack").and_then(|n| r.file(&format!("objects/pack/{n}.idx"))) { if idx.len() < 1072 || sha(&idx[..idx.len() - 20]) != idx[idx.len() - 20..] { continue } let pack = r.file(&format!("objects/pack/{name}")).unwrap(); r.packs.push((*read_pack(&pack)).clone()) } }
        Some(r)
    }
    fn place(&self, name: &str) -> u64 { if shared(name) { self.common } else { self.git } }
    /// Branches that are open in another checkout.
    fn others(&self) -> Vec<String> {
        let main = Repo { c: self.c, top: self.top, git: self.common, common: self.common, packs: vec![] };
        let mut out: Vec<String> = main.names("worktrees").iter().filter(|n| self.c.find(self.common, format!("worktrees/{n}").as_bytes(), true) != Ok(self.git)).filter_map(|n| Some(main.text(&format!("worktrees/{n}/HEAD"))?.strip_prefix("ref: ")?.to_string())).collect();
        if self.git != self.common { out.extend(main.branch()) }
        out
    }
    fn names(&self, dir: &str) -> Vec<String> { self.c.find(self.place(dir), dir.as_bytes(), true).ok().and_then(|d| self.c.dir(d).ok()).map_or(vec![], |d| d.keys().map(|n| String::from_utf8_lossy(n).into_owned()).collect()) }
    fn file(&self, name: &str) -> Option<Vec<u8>> { let n = self.c.find(self.place(name), name.as_bytes(), true).ok()?; matches!(self.c.node(n).what, What::File(_)).then(|| self.c.bytes(n).to_vec()) }
    fn text(&self, name: &str) -> Option<String> { Some(String::from_utf8_lossy(&self.file(name)?).trim().into()) }
    fn head(&self) -> Option<String> { self.text("HEAD") }
    fn branch(&self) -> Option<String> { self.head()?.strip_prefix("ref: ").map(String::from) }
    fn refs(&self) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, String> = self.text("packed-refs").iter().flat_map(|t| t.lines()).filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(' ')).map(|(id, name)| (name.into(), id.into())).collect();
        let mut left = vec!["refs".to_string()];
        while let Some(d) = left.pop() { for n in self.names(&d) { let at = format!("{d}/{n}"); match self.text(&at) { Some(_) if n.ends_with(".lock") || n.contains("..") => {} Some(t) => { out.insert(at, t); } None => left.push(at) } } }
        out
    }
    fn tip(&self) -> Option<Id> { match self.branch() { Some(b) => parse(self.refs().get(&b)?), None => parse(&self.head()?) } }
    fn index(&self) -> Option<Entries> { self.file("index").map_or(Some(Entries::new()), |b| read_index(&b)) }
    fn object(&self, id: &Id) -> Option<Object> {
        let h = hex(id);
        self.file(&format!("objects/{}/{}", &h[..2], &h[2..])).and_then(|b| loose(&b).get(id).cloned()).or_else(|| self.packs.iter().find_map(|p| p.get(id).cloned()))
    }
    fn commit(&self, id: &Id) -> Option<(Id, Vec<Id>)> {
        let (k, body) = self.object(id)?;
        let text = String::from_utf8_lossy(&body).into_owned();
        (k == "commit").then_some(())?;
        Some((parse(text.lines().next()?.strip_prefix("tree ")?)?, text.lines().filter_map(|l| parse(l.strip_prefix("parent ")?)).collect()))
    }
    fn files_of(&self, tree: &Id) -> Option<Entries> {
        let (k, body) = self.object(tree)?;
        (k == "tree").then_some(())?;
        let (mut out, mut rest) = (Entries::new(), &body[..]);
        while !rest.is_empty() {
            let end = rest.iter().position(|b| *b == 0)?;
            let (mode, name) = std::str::from_utf8(&rest[..end]).ok()?.split_once(' ')?;
            let id: Id = rest.get(end + 1..end + 21)?.try_into().ok()?;
            if mode == "40000" { for (p, e) in self.files_of(&id)? { out.insert(format!("{name}/{p}"), e); } } else { out.insert(name.into(), (mode == "100755", id)); }
            rest = &rest[end + 21..]
        }
        Some(out)
    }
    fn committed(&self, id: Option<Id>) -> Option<Entries> { id.map_or(Some(Entries::new()), |id| self.files_of(&self.commit(&id)?.0)) }
    /// The commit, and all before it.
    fn before(&self, from: Id) -> BTreeSet<Id> { let (mut out, mut left) = (BTreeSet::new(), vec![from]); while let Some(id) = left.pop() { if out.insert(id) { left.extend(self.commit(&id).into_iter().flat_map(|c| c.1)) } } out }
    /// Every file of the person's, as git would add it.
    fn work(&self) -> BTreeMap<String, (bool, Vec<u8>)> {
        let (mut out, mut left) = (BTreeMap::new(), vec![(String::new(), self.top)]);
        while let Some((at, d)) = left.pop() { for (name, &n) in self.c.dir(d).into_iter().flatten() {
            let path = format!("{at}{}", String::from_utf8_lossy(name));
            if path == ".git" || path.ends_with("~.swp") { continue }
            match &self.c.node(n).what { What::Dir(_) => left.push((path + "/", n)), What::File(_) => { out.insert(path, (!self.c.windows && self.c.node(n).mode & 0o100 != 0, self.c.bytes(n).to_vec())); } What::Link(_) => {} }
        } }
        out
    }
    /// Why git could not work with it.
    fn trouble(&self) -> Option<String> {
        if self.index().is_none() { return Some("its index is damaged".into()) }
        for (_, (_, id)) in self.index().unwrap() { if self.object(&id).is_none() { return Some(format!("its index has {}, which is not there", hex(&id))) } }
        for (name, id) in self.refs() {
            let Some(id) = parse(&id) else { return Some(format!("{name} is {id:?}")) };
            for id in self.before(id) { let Some((tree, _)) = self.commit(&id) else { return Some(format!("{name} needs the commit {}, which is not there", hex(&id))) }; let Some(files) = self.files_of(&tree) else { return Some(format!("a folder of the commit {} is not there", hex(&id))) }; for (path, (_, blob)) in files { if self.object(&blob).is_none() { return Some(format!("{path} of the commit {} is not there", hex(&id))) } } }
        }
        None
    }
}

fn shared(name: &str) -> bool { ["refs", "objects", "packed-refs", "config", "info", "worktrees"].iter().any(|s| name.starts_with(s)) }
fn whole_path(c: &Computer, at: &str) -> String { format!("{}/{at}", if c.windows { "C:" } else { "" }) }
/// Where git keeps the files of the worktree in `at`, from the top of the disk.
fn own_of(c: &Computer, at: &str) -> Option<String> {
    let n = c.find(TOP, format!("{at}/.git").as_bytes(), true).ok()?;
    if !matches!(c.node(n).what, What::File(_)) { return None }
    let text = String::from_utf8_lossy(c.bytes(n)).into_owned();
    // The whole folder may have another name for a while.
    Some(format!("{}/{}", at.rsplit_once('/')?.0, text.trim().strip_prefix("gitdir: ")?.split_once(ROOT)?.1.trim_start_matches('/')))
}
/// What one state of a repository consists of.
struct State { tip: Option<Id>, before: BTreeSet<Id>, staged: BTreeSet<Id>, files: BTreeSet<String>, clean: bool }
/// The folder has a repository. `top`: the synced folder.
fn repos(c: &Computer, top: &str) -> Vec<&'static str> { mains(c, top).into_iter().chain(Some(TREE).filter(|t| own_of(c, &format!("{top}/{t}")).is_some_and(|own| { let has = |n: &str| c.find(TOP, format!("{own}/{n}").as_bytes(), true).is_ok(); has("HEAD") && (has("index") || !has("locked")) }))).collect() }
fn mains(c: &Computer, top: &str) -> Vec<&'static str> { REPOS.into_iter().filter(|r| c.find(TOP, format!("{top}/{r}/.git/HEAD").as_bytes(), true).is_ok()).collect() }
/// The main folder of the repository that `name` belongs to.
fn main_of(c: &Computer, name: &'static str) -> Option<&'static str> { if name != TREE { return Some(name) } let own = own_of(c, &format!("{ROOT}/{TREE}"))?; REPOS.into_iter().find(|r| own.starts_with(&format!("{ROOT}/{r}/"))) }
/// The same branch is open in one checkout here and in the other one there, so neither can come here or go there. Their items.
pub fn crossed() -> Vec<String> {
    let open = |l: usize, name: &str| computer(l, |c, _| Repo::new(c, &format!("{ROOT}/{name}")).and_then(|r| r.branch()));
    REPOS.iter().filter(|r| (0..2).any(|l| open(l, r).is_some_and(|b| open(1 - l, TREE) == Some(b)))).flat_map(|r| {
        let mut out = vec![format!("{r}/.git"), format!("{TREE}/.git")];
        for l in 0..2 { computer(l, |c, _| if let Some(r) = Repo::new(c, &format!("{ROOT}/{r}")) { out.extend(r.refs().into_keys()) }) }
        out.into_iter().map(move |p| if p.starts_with("refs/") { format!("{r}/.git/{p}") } else { p })
    }).collect()
}
/// The main folder has another name now, and a person tells git: `git worktree repair`.
/// `true`: that was needed.
pub fn repair(l: usize) -> bool {
    let Some((own, from)) = computer(l, |c, _| { let at = own_of(c, &format!("{ROOT}/{TREE}"))?; if c.find(TOP, at.as_bytes(), true).is_ok() { return None } let id = at.rsplit('/').next()?.to_string(); mains(c, ROOT).into_iter().map(|r| format!("{ROOT}/{r}/.git/worktrees/{id}")).find(|p| c.find(TOP, p.as_bytes(), true).is_ok()).map(|p| (p, at)) }) else { return false };
    let _ = (from, put(l, &format!("{ROOT}/{TREE}/.git"), format!("gitdir: {}\n", computer(l, |c, _| whole_path(c, &own))).as_bytes(), true, false));
    true
}
/// Each repository as one version, and each branch.
pub fn versions(c: &Computer, top: &str) -> Files {
    let mut out = Files::new();
    for name in repos(c, top) {
        let Some(r) = Repo::new(c, &format!("{top}/{name}")) else { continue };
        let (tip, index, mut work) = (r.tip(), r.index().unwrap_or_default(), r.work());
        // What a list hides may differ, unless git tracks it.
        let hides = |p: &String| LISTS.with_borrow(|l| l.iter().any(|line| crate::judge::hides(line, &format!("{name}/{p}"))));
        let listed = work.keys().chain(index.keys()).any(hides);
        work.retain(|p, _| index.contains_key(p) || !hides(p));
        if r.git == r.common { for (b, id) in r.refs() { if b.starts_with("refs/heads/") { out.insert(format!("{name}/.git/{b}"), id); } } }
        let texts: Vec<(&String, bool, String)> = work.iter().map(|(p, (run, b))| (p, *run, short(b))).collect();
        let print = format!("{:?} {:?} {index:?} {texts:?}", r.head(), tip.map(|t| hex(&t)));
        let print = format!("repo-{:016x}", number(print.as_bytes()));
        STATES.with_borrow_mut(|s| { s.entry(print.clone()).or_insert_with(|| {
            let now: Entries = work.iter().map(|(p, (run, b))| (p.clone(), (*run, id_of(&("blob", b.clone()))))).collect();
            let clean = r.committed(tip).is_some_and(|c| c == index) && now == index;
            Rc::new(State { tip, before: tip.map_or(BTreeSet::new(), |t| r.before(t)), staged: index.values().map(|e| e.1).collect(), files: texts.iter().map(|t| t.2.clone()).collect(), clean })
        }); });
        if listed { LISTED.with_borrow_mut(|l| l.insert(print.clone())); }
        out.insert(format!("{name}/.git"), print);
    }
    out
}
/// Every state that could be made again from what this laptop has, and every commit that a branch or the like still leads to.
pub fn whole(c: &Computer) -> BTreeSet<String> {
    if STATES.with_borrow(|s| s.is_empty()) { return BTreeSet::new() }
    let mut texts: BTreeSet<String> = [ROOT, AWAY, OTHER].iter().flat_map(|t| files_if(c, t, |_| true)).chain(files_if(c, BESIDE, |p| ["history/", "work/", "large/"].iter().any(|d| p.starts_with(d)))).filter(|f| !f.0.contains("/.git/")).map(|f| f.1).collect();
    let (mut commits, mut blobs) = (BTreeSet::new(), BTreeSet::new());
    // Also in the history.
    for n in c.nodes.values() { let What::Dir(d) = &n.what else { continue }; let Some(r) = d.get(&b".git"[..]).and_then(|&git| Repo::at(c, git, git, git)) else { continue };
        for id in r.refs().values().filter_map(|t| parse(t)).chain(r.tip()) { for id in r.before(id) { if r.commit(&id).is_some_and(|x| r.files_of(&x.0).is_some_and(|f| f.values().all(|e| { let o = r.object(&e.1); if let Some(o) = &o { texts.insert(short(&o.1)); } o.is_some() }))) { commits.insert(id); } } }
        for top in r.names("objects") { for name in r.names(&format!("objects/{top}")) { if let Some(id) = parse(&format!("{top}{name}")) { if let Some(o) = r.object(&id).filter(|o| o.0 == "blob") { texts.insert(short(&o.1)); blobs.insert(id); } } } }
        for p in &r.packs { for (id, o) in p { if o.0 == "blob" { texts.insert(short(&o.1)); blobs.insert(*id); } } }
    }
    let mut out: BTreeSet<String> = STATES.with_borrow(|s| s.iter().filter(|(_, s)| s.tip.is_none_or(|t| commits.contains(&t)) && s.staged.is_subset(&blobs) && s.files.is_subset(&texts)).map(|x| x.0.clone()).collect());
    out.extend(commits.iter().map(hex));
    out
}
pub fn listed(text: &str) -> bool { LISTED.with_borrow(|l| l.contains(text)) }
/// A new case begins.
pub fn start(lists: Vec<&'static str>) { LISTS.set(lists); LISTED.take(); STATES.with_borrow_mut(|s| s.clear()); HALF.with_borrow_mut(|h| h.clear()) }
/// A person deleted this one, and then the power went: some of it is back, and what git cannot work with then is nobody's fault.
pub fn deleted(l: usize, name: &str) { HALF.with_borrow_mut(|h| h.extend(REPOS.iter().chain([&TREE]).find(|r| **r == name).map(|r| (l, *r, false)))) }
pub fn cut(l: usize) { HALF.with_borrow_mut(|h| h.iter_mut().for_each(|h| h.2 |= h.0 == l)) }
/// A state without anything that is not committed, on this commit.
pub fn has(text: &str, commit: &str) -> bool { STATES.with_borrow(|s| s.get(text).is_some_and(|s| s.clean && s.tip.is_some_and(|t| hex(&t) == commit))) }
/// A repository is on its way into the history there, or out of it, and in pieces for now. Syncia finishes that first.
pub fn moving(l: usize) -> bool { computer(l, |c, _| files_if(c, BESIDE, |p| p.starts_with("work/")).iter().any(|f| f.0.ends_with(".journal"))) }
pub fn known(text: &str) -> bool { STATES.with_borrow(|s| s.contains_key(text) || parse(text).is_some_and(|id| s.values().any(|s| s.before.contains(&id)))) }
/// Some of this one is not there any more: it cannot be sent.
pub fn half() -> bool { HALF.with_borrow(|h| h.iter().any(|h| h.2 && computer(h.0, |c, _| Repo::new(c, &format!("{ROOT}/{}", h.1)).is_some_and(|r| r.trouble().is_some())))) }
/// This commit comes after the other one.
pub fn after(new: &str, old: &str) -> bool { let (Some(new), Some(old)) = (parse(new), parse(old)) else { return false }; STATES.with_borrow(|s| s.values().any(|s| s.tip == Some(new) && s.before.contains(&old))) }
/// This state of a repository needs that commit.
pub fn needs(text: &str, commit: &str) -> bool { let Some(id) = parse(commit) else { return false }; STATES.with_borrow(|s| s.get(text).is_some_and(|s| s.before.contains(&id))) }
/// One of its files has this content.
pub fn with_file(text: &str, file: &str) -> bool { STATES.with_borrow(|s| s.get(text).is_some_and(|s| s.files.contains(file))) }
/// The commit and the index of one of those, and files that are in one of those: a person saved a file just when the rest came.
pub fn mixed<'a>(text: &str, all: impl Iterator<Item = &'a str>) -> bool { STATES.with_borrow(|s| { let (Some(t), all) = (s.get(text), all.filter_map(|a| s.get(a)).collect::<Vec<_>>()) else { return false }; all.iter().any(|a| a.tip == t.tip && a.staged == t.staged) && t.files.iter().all(|f| all.iter().any(|a| a.files.contains(f))) }) }
/// Everything in the first one is committed, and the second one goes on from there.
pub fn passed(a: &str, b: &str) -> bool { STATES.with_borrow(|s| matches!((s.get(a), s.get(b)), (Some(a), Some(b)) if a.clean && a.tip != b.tip && a.tip.is_some_and(|t| b.before.contains(&t)))) }
/// All that is in the first one is in the second one too, which came later.
pub fn within(a: &str, b: &str) -> bool { STATES.with_borrow(|s| match (s.get(a), s.get(b)) { (Some(a), Some(b)) => a.tip.is_none_or(|t| b.before.contains(&t)) && (a.clean && a.tip.is_some() || a.staged.is_subset(&b.staged) && a.files.is_subset(&b.files)), _ => false }) }
/// This is the branch that is open there.
pub fn is_open(l: usize, path: &str) -> bool { path.split_once("/.git/").is_some_and(|(repo, name)| computer(l, |c, _| Repo::new(c, &format!("{ROOT}/{repo}")).is_some_and(|r| r.branch().into_iter().chain(Repo::new(c, &format!("{ROOT}/{TREE}")).filter(|w| w.common == r.common).and_then(|w| w.branch())).any(|b| b == name)))) }
/// Git works with every repository, and no lock is left.
pub fn check(l: usize) -> Result<(), String> {
    // What is missing there cannot be here either.
    if half() { return Ok(()) }
    computer(l, |c, _| {
        for name in repos(c, ROOT) {
            let r = Repo::new(c, &format!("{ROOT}/{name}")).unwrap();
            if let Some(why) = r.trouble().filter(|_| !HALF.with_borrow(|h| h.contains(&(l, name, true)))) { return Err(format!("TORN: the repository {name} on laptop {l}: {why}")) }
            // Unless git made it at the same moment in the same folder. Then what came is only a name that git has for it.
            let twice = name != TREE && c.find(TOP, format!("{ROOT}/{TREE}/.git").as_bytes(), true).is_ok() && Repo::new(c, &format!("{ROOT}/{TREE}")).is_some_and(|w| w.common == r.git && w.branch() == r.branch());
            if twice { return Err(format!("OPEN TWICE: {name} on laptop {l} has a branch open that another checkout there has open")) }
            if name == TREE && r.text("gitdir") != Some(whole_path(c, &format!("{ROOT}/{TREE}/.git"))) { return Err(format!("LINK: the worktree on laptop {l} is not where git thinks it is: {:?}", r.text("gitdir"))) }
            let mut left = vec![(String::new(), r.git)];
            while let Some((at, d)) = left.pop() { for (n, &id) in c.dir(d).unwrap() { let path = format!("{at}/{}", String::from_utf8_lossy(n)); if path.ends_with(".lock") { return Err(format!("LOCKED: {name}/.git{path} on laptop {l} is {:?}", String::from_utf8_lossy(c.bytes(id)))) } if c.dir(id).is_ok() { left.push((path, id)) } } }
        }
        Ok(())
    })
}

/// One command that runs. The laptop, and how far it is.
pub struct Command { pub l: usize, pub repo: &'static str, /** Of the worktree: where its files are. */ own: Option<String>, /** Of the worktree: the main folder. */ main: &'static str, what: Do, text: String, id: u32, at: Vec<Step>, /** For so many calls of Syncia it does nothing after its first look. */ wait: u32, begun: bool, tries: u32, /** Its locks. */ locks: Vec<String>, index: Option<Entries>, new_index: Option<Entries>, /** The commit that was merged, and into which branch. */ pub merged: Option<(String, String)> }
enum Step {
    Lock,
    /// What there is now, and what has to be done.
    Plan,
    Put(String, Vec<u8>),
    Work(String, Option<(bool, Vec<u8>)>),
    IndexLock,
    /// Under its lock: only if it still is the first.
    Point(String, Option<String>, Option<String>),
    PointNow(String, Option<String>),
    Index,
    Remove(String),
    /// A file by its whole path.
    File(String, Option<Vec<u8>>),
    Name(String, String),
    /// A folder with whatever is still in it.
    Folder(String),
    /// It is in `packed-refs` now.
    Prune(String, String),
}
/// A file of git's, on the disk when this returns.
fn put(l: usize, path: &str, bytes: &[u8], over: bool, run: bool) -> Result<(), Code> {
    let id = kernel::handle();
    computer(l, |c, now| {
        let (d, name) = path.rsplit_once('/').unwrap();
        let d = crate::world::dir(c, d, now)?;
        let node = match c.child(d, name.as_bytes()) { Ok(_) if !over => return Err(Code::Exists), Ok(n) => n, Err(Code::NoEntry) => c.add(d, name.as_bytes(), What::File(0), if run { 0o755 } else { 0o644 }, now)?, Err(e) => return Err(e) };
        c.open(id, node, kernel::READ | kernel::WRITE, 7, false)?;
        let r = c.set_len(id, 0, now).and_then(|_| c.write_at(id, 0, bytes, now));
        c.flush(node, true, now);
        c.close(id);
        r
    })
}
fn remove(l: usize, path: &str) -> Result<(), Code> { computer(l, |c, now| { let (d, name) = path.rsplit_once('/').unwrap(); let d = match c.find(TOP, d.as_bytes(), true) { Err(Code::NoEntry | Code::NoPath) => return Ok(()), d => d? }; match c.remove(d, name.as_bytes(), false, now) { Err(Code::NoEntry) => Ok(()), r => r } }) }
/// With all that is in it.
fn folder(l: usize, path: &str) -> Result<(), Code> {
    while let Some((d, name)) = computer(l, |c, _| { let mut at = c.find(TOP, path.as_bytes(), true).ok()?; loop { match c.dir(at).ok()?.iter().next() { Some((n, &id)) if c.dir(id).is_err() => return Some((at, Some(n.clone()))), Some((_, &id)) => at = id, None => return Some((at, None)) } } }) {
        computer(l, |c, now| match &name { Some(n) => c.remove(d, n, false, now), None => { let (a, n) = c.parent(d).unwrap(); c.remove(a, &n, true, now) } })?
    }
    Ok(())
}
fn rename(l: usize, from: &str, to: &str) -> Result<(), Code> { computer(l, |c, now| { let place = |c: &Computer, p: &str| -> Result<(u64, String), Code> { let (d, n) = p.rsplit_once('/').unwrap(); Ok((c.find(TOP, d.as_bytes(), true)?, n.into())) }; let (a, b) = (place(c, from)?, place(c, to)?); c.rename((a.0, a.1.as_bytes()), (b.0, b.1.as_bytes()), true, now)?; let n = c.find(TOP, to.as_bytes(), true)?; c.flush(n, true, now); Ok(()) }) }

impl Command {
    pub fn new(l: usize, repo: &'static str, what: Do, text: String, wait: u32) -> Result<Command, Code> {
        let (repo, what) = match what { Do::In(what) => (TREE, *what), what => (repo, what) };
        if repo == TREE && matches!(what, Do::Init | Do::Tree(_) | Do::Leave | Do::In(_)) { return Err(Code::Invalid) }
        let (main, own) = computer(l, |c, _| (main_of(c, repo), (repo == TREE).then(|| own_of(c, &format!("{ROOT}/{TREE}"))).flatten()));
        let Some(main) = main else { return Err(Code::Invalid) };
        let is = computer(l, |c, _| repos(c, ROOT).contains(&repo));
        if is == (what == Do::Init) || what == Do::Init && computer(l, |c, _| REPOS.iter().any(|r| c.find(TOP, format!("{ROOT}/{r}").as_bytes(), true).is_ok()) && !repos(c, ROOT).is_empty()) { return Err(Code::Invalid) }
        let at = match what { Do::Init | Do::Drop(_) | Do::Pack | Do::Tree(_) | Do::Leave => vec![Step::Plan], _ => vec![Step::Plan, Step::Lock] };
        let id = kernel::handle();
        computer(l, |c, _| c.commands.push(id));
        Ok(Command { l, repo, own, main, what, text, id, at, wait, begun: false, tries: 0, locks: vec![], index: None, new_index: None, merged: None })
    }
    fn git(&self, name: &str) -> String { match &self.own { Some(own) if !shared(name) => format!("{own}/{name}"), _ => format!("{ROOT}/{}/.git/{name}", self.main) } }
    /// Syncia has the locks and waits for it, for a second. Git is never slower than that between its look at the index and its lock.
    pub fn hurry(&mut self) { self.wait = self.wait.min(150) }
    /// `Ok(false)`: it goes on. `Err`: git gives up and says why.
    pub fn step(&mut self) -> Result<bool, String> {
        // `git commit` reads the index before it takes the lock.
        if !std::mem::replace(&mut self.begun, true) { if let Do::Commit { .. } = self.what { self.index = self.read(|r| r.index()).flatten() } return Ok(false) }
        if self.wait > 0 { self.wait -= 1; return Ok(false) }
        let Some(step) = self.at.pop() else { return Ok(true) };
        if self.own.as_ref().is_some_and(|own| computer(self.l, |c, _| c.find(TOP, own.as_bytes(), true).is_err())) { return Err("not a git repository".into()) }
        // `at` is in reverse order: the last one comes first.
        match self.take(&step) {
            Ok(()) => Ok(self.at.is_empty()),
            // On Windows somebody has the file open.
            Err(Ok(Code::Sharing | Code::Again | Code::Access)) if self.tries < 200 => { self.tries += 1; self.at.push(step); Ok(false) }
            Err(why) => Err(why.map_or_else(|e| e, |c| format!("{c:?}"))),
        }
    }
    fn read<T>(&self, f: impl FnOnce(&Repo) -> T) -> Option<T> { computer(self.l, |c, _| Repo::new(c, &format!("{ROOT}/{}", self.repo)).map(|r| f(&r))) }
    fn take(&mut self, step: &Step) -> Result<(), Result<Code, String>> {
        let l = self.l;
        let no = |why: &str| Err(Err(why.to_string()));
        match step {
            Step::Lock => put(l, &self.git("index.lock"), b"", false, false).map_err(|e| if e == Code::Exists { Err("index.lock is there".into()) } else { self.locks.push("index.lock".into()); Ok(e) }).map(|_| self.locks.push("index.lock".into()))?,
            Step::Plan => return self.plan(),
            Step::Put(name, bytes) => { let part = self.git("objects/tmp_x"); if let Err(e) = put(l, &part, bytes, true, false) { let _ = remove(l, &part); return Err(Ok(e)) } let to = self.git(name); computer(l, |c, now| crate::world::dir(c, to.rsplit_once('/').unwrap().0, now).map(drop)).map_err(Ok)?; rename(l, &part, &to).map_err(Ok)? }
            Step::Work(path, new) => { let at = format!("{ROOT}/{}/{path}", self.repo); remove(l, &at).map_err(Ok)?; if let Some((run, bytes)) = new { put(l, &at, bytes, true, *run).map_err(Ok)? } }
            Step::IndexLock => put(l, &self.git("index.lock"), &index_bytes(self.new_index.as_ref().unwrap()), true, false).map_err(Ok)?,
            Step::Point(name, old, new) => {
                put(l, &self.git(&format!("{name}.lock")), new.as_deref().unwrap_or("").as_bytes(), false, false).map_err(|e| if e == Code::Exists { Err(format!("{name}.lock is there")) } else { self.locks.push(format!("{name}.lock")); Ok(e) })?;
                self.locks.push(format!("{name}.lock"));
                let now = self.read(|r| if name == "HEAD" { r.head() } else { r.refs().remove(name) }).flatten();
                if now != *old { let _ = remove(l, &self.git(&format!("{name}.lock"))); return no("the branch is not where it was") }
                self.at.push(Step::PointNow(name.clone(), new.clone()))
            }
            Step::PointNow(name, new) => match new {
                Some(_) => rename(l, &self.git(&format!("{name}.lock")), &self.git(name)).map_err(Ok)?,
                None => {
                    if let Some(t) = self.read(|r| r.text("packed-refs")).flatten() { let left: String = t.lines().filter(|l| l.split_once(' ').is_none_or(|x| x.1 != name)).map(|l| format!("{l}\n")).collect(); put(l, &self.git("packed-refs.lock"), left.as_bytes(), true, false).map_err(Ok)?; rename(l, &self.git("packed-refs.lock"), &self.git("packed-refs")).map_err(Ok)? }
                    remove(l, &self.git(name)).map_err(Ok)?;
                    remove(l, &self.git(&format!("{name}.lock"))).map_err(Ok)?
                }
            },
            Step::Index => {
                let now = self.read(|r| r.index()).flatten();
                if now != self.index { return no("OVERWRITTEN") }
                rename(l, &self.git("index.lock"), &self.git("index")).map_err(Ok)?
            }
            Step::Remove(name) => remove(l, &self.git(name)).map_err(Ok)?,
            Step::File(path, Some(bytes)) => put(l, path, bytes, true, false).map_err(Ok)?,
            Step::File(path, None) => remove(l, path).map_err(Ok)?,
            Step::Name(from, to) => rename(l, from, to).map_err(Ok)?,
            Step::Folder(path) => folder(l, path).map_err(Ok)?,
            Step::Prune(name, id) => if self.read(|r| r.text(name)).flatten().as_ref() == Some(id) && self.read(|r| r.file(&format!("{name}.lock"))).flatten().is_none() { remove(l, &self.git(name)).map_err(Ok)? },
        }
        Ok(())
    }
    fn plan(&mut self) -> Result<(), Result<Code, String>> {
        let no = |why: &str| Err(Err(why.to_string()));
        if self.what == Do::Init {
            self.at = vec![Step::Point("HEAD".into(), None, Some("ref: refs/heads/main".into())), Step::Put("config".into(), b"[core]\n\trepositoryformatversion = 0\n\tbare = false\n".to_vec()), Step::Remove("objects/info/x".into()), Step::Put("objects/info/x".into(), vec![]), Step::Remove("refs/heads/x".into()), Step::Put("refs/heads/x".into(), vec![])];
            return Ok(());
        }
        let early = matches!(self.what, Do::Commit { .. });
        let (l, what, text, repo, main) = (self.l, self.what.clone(), self.text.clone(), self.repo, self.main);
        let index = self.index.clone();
        let r = computer(l, |c, _| -> Result<_, String> {
            let r = Repo::new(c, &format!("{ROOT}/{repo}")).ok_or("no repository")?;
            let index = if early { index } else { r.index() }.ok_or("the index is damaged")?;
            let work = r.work();
            let now: Entries = work.iter().map(|(p, (run, b))| (p.clone(), (*run, id_of(&("blob", b.clone()))))).collect();
            let (branch, tip, refs) = (r.branch(), r.tip(), r.refs());
            let last = r.committed(tip).ok_or("a commit is damaged")?;
            let clean = last == index && now == index;
            let show = |id: Id| Some(hex(&id));
            let commit = |tree: Id, parents: &[Id]| -> Object { ("commit", format!("tree {}\n{}author {l} <x> 1800000000 +0000\ncommitter {l} <x> 1800000000 +0000\n\n{text}\n", hex(&tree), parents.iter().map(|p| format!("parent {}\n", hex(p))).collect::<String>()).into_bytes()) };
            let object = |o: &Object| { let h = hex(&id_of(o)); Step::Put(format!("objects/{}/{}", &h[..2], &h[2..]), zip(&full(o))) };
            // From what is open now to another state: objects, files, the index, and what points to a commit.
            let go = |to: &Entries, new: &[Object]| -> Result<Vec<Step>, String> {
                let mut steps: Vec<Step> = new.iter().map(object).collect();
                let blob = |id: &Id| new.iter().find(|o| id_of(o) == *id).cloned().or_else(|| r.object(id)).ok_or("a file is damaged");
                for p in now.keys().filter(|p| !to.contains_key(*p)) { steps.push(Step::Work(p.clone(), None)) }
                for (p, e) in to { if now.get(p) != Some(e) { steps.push(Step::Work(p.clone(), Some((e.0, blob(&e.1)?.1)))) } }
                Ok(steps)
            };
            let (mut steps, mut merged, mut to) = (vec![], None, None);
            match &what {
                Do::Init | Do::In(_) => unreachable!(),
                Do::Tree(b) => {
                    let name = format!("refs/heads/{b}");
                    let to = format!("{ROOT}/{TREE}");
                    let tip = tip.ok_or("no commit")?;
                    if c.find(TOP, to.as_bytes(), true).is_ok() { return Err("the folder is there".into()) }
                    if Some(&name) == branch.as_ref() || r.others().contains(&name) { return Err("it is open".into()) }
                    let id = match refs.get(&name) { Some(t) => parse(t).ok_or("a branch is damaged")?, None => { steps.push(Step::Point(name.clone(), None, show(tip))); tip } };
                    let new = r.committed(Some(id)).ok_or("a commit is damaged")?;
                    let own = (0..).map(|n| format!("{ROOT}/{repo}/.git/worktrees/{TREE}{}", if n == 0 { String::new() } else { n.to_string() })).find(|p| c.find(TOP, p.as_bytes(), true).is_err()).unwrap();
                    let mut file = |path: String, bytes: Vec<u8>| steps.push(Step::File(path, Some(bytes)));
                    file(format!("{own}/locked"), b"initializing\n".to_vec());
                    file(format!("{own}/gitdir"), format!("{}\n", whole_path(c, &format!("{to}/.git"))).into_bytes());
                    file(format!("{to}/.git"), format!("gitdir: {}\n", whole_path(c, &own)).into_bytes());
                    file(format!("{own}/HEAD"), format!("{}\n", "0".repeat(40)).into_bytes());
                    file(format!("{own}/commondir"), b"../..\n".to_vec());
                    file(format!("{own}/HEAD"), format!("ref: {name}\n").into_bytes());
                    file(format!("{own}/index.lock"), index_bytes(&new));
                    for (p, e) in &new { file(format!("{to}/{p}"), r.object(&e.1).ok_or("a file is damaged")?.1) }
                    steps.extend([Step::Name(format!("{own}/index.lock"), format!("{own}/index")), Step::File(format!("{own}/locked"), None)]);
                    return Ok((steps, index.clone(), index, None))
                }
                Do::Leave => {
                    let to = format!("{ROOT}/{TREE}");
                    let own = own_of(c, &to).filter(|own| own.starts_with(&format!("{ROOT}/{repo}/"))).ok_or("no worktree")?;
                    let w = Repo::new(c, &to).ok_or("no worktree")?;
                    if w.index().is_none() || w.names("").iter().any(|n| n == "locked" || n == "index.lock") { return Err("it is locked".into()) }
                    let mut all: Vec<String> = w.work().into_keys().chain([".git".into()]).collect();
                    // In the order of the folder on the disk, whatever that is.
                    if text.len() % 2 == 0 { all.reverse() }
                    for p in all { steps.push(Step::File(format!("{to}/{p}"), None)) }
                    steps.extend([Step::Folder(to), Step::Folder(own)]);
                    return Ok((steps, index.clone(), index, None))
                }
                Do::Add(p) => { let mut new = index.clone(); match work.get(*p) { Some((run, b)) => { let o = ("blob", b.clone()); new.insert(p.to_string(), (*run, id_of(&o))); steps.push(object(&o)) } None if index.contains_key(*p) => { new.remove(*p); } None => return Err("no such file".into()) } to = Some(new) }
                Do::Commit { all } => {
                    let new = if *all { now.clone() } else { index.clone() };
                    if new == last { return Err("nothing to commit".into()) }
                    if *all { steps.extend(work.values().map(|w| object(&("blob", w.1.clone())))) }
                    let mut objects = vec![];
                    let tree = tree_of(&new, &mut objects);
                    objects.push(commit(tree, &tip.into_iter().collect::<Vec<_>>()));
                    let id = id_of(objects.last().unwrap());
                    steps.extend(objects.iter().map(object));
                    steps.push(Step::IndexLock);
                    steps.push(match &branch { Some(b) => Step::Point(b.clone(), tip.and_then(show), show(id)), None => Step::Point("HEAD".into(), r.head(), show(id)) });
                    steps.push(Step::Index);
                    return Ok((steps, index, new, None));
                }
                Do::Switch(b) => {
                    let name = format!("refs/heads/{b}");
                    if r.others().contains(&name) { return Err("it is open in another worktree".into()) }
                    let from = r.head();
                    if Some(&name) == branch.as_ref() { return Err("it is open".into()) }
                    match refs.get(&name).and_then(|t| parse(t)) {
                        Some(id) => { if !clean { return Err("something is not committed".into()) } let new = r.committed(Some(id)).ok_or("a commit is damaged")?; steps = go(&new, &[])?; to = Some(new) }
                        None => if let Some(t) = tip { steps.push(Step::Point(name.clone(), None, show(t))) },
                    }
                    let head = Step::Point("HEAD".into(), from, Some(format!("ref: {name}")));
                    if to.is_some() { steps.extend([Step::IndexLock, Step::Index]) }
                    steps.push(head);
                    if to.is_none() { steps.push(Step::Remove("index.lock".into())); to = Some(index.clone()) }
                    return Ok((steps, index, to.unwrap(), None));
                }
                Do::Merge => {
                    let theirs = refs.iter().filter(|x| x.0.starts_with("refs/remotes/")).find_map(|x| parse(x.1)).ok_or("nothing to merge")?;
                    if !clean { return Err("something is not committed".into()) }
                    let (Some(tip), Some(branch)) = (tip, &branch) else { return Err("no branch, or no commit yet".into()) };
                    if r.before(tip).contains(&theirs) { return Err("already up to date".into()) }
                    let other = r.committed(Some(theirs)).ok_or("a commit is damaged")?;
                    let ours = r.before(tip);
                    let (new, id, mut objects) = if r.before(theirs).contains(&tip) { (other, theirs, vec![]) } else {
                        // The newest one that both have. Any will do.
                        let base = r.before(theirs).into_iter().filter(|b| ours.contains(b)).max_by_key(|b| r.before(*b).len());
                        let base = r.committed(base).ok_or("a commit is damaged")?;
                        let mut new = index.clone();
                        for p in other.keys().chain(base.keys()) { if index.get(p) == base.get(p) { match other.get(p) { Some(e) => new.insert(p.clone(), *e), None => new.remove(p) }; } }
                        let mut objects = vec![];
                        let tree = tree_of(&new, &mut objects);
                        objects.push(commit(tree, &[tip, theirs]));
                        (new, id_of(objects.last().unwrap()), objects)
                    };
                    let work = go(&new, &[])?;
                    steps = objects.drain(..).map(|o| object(&o)).collect();
                    steps.extend(work);
                    steps.extend([Step::IndexLock, Step::Index, Step::Point(branch.clone(), show(tip), show(id))]);
                    merged = Some((hex(&theirs), format!("{main}/.git/{branch}")));
                    return Ok((steps, index, new, merged));
                }
                Do::Back => {
                    let (Some(t), Some(b)) = (tip, &branch) else { return Err("no commit".into()) };
                    let before = *r.commit(&t).ok_or("a commit is damaged")?.1.first().ok_or("it is the first")?;
                    let new = r.committed(Some(before)).ok_or("a commit is damaged")?;
                    steps = go(&new, &[])?;
                    steps.extend([Step::IndexLock, Step::Index, Step::Point(b.clone(), show(t), show(before))]);
                    to = Some(new);
                    return Ok((steps, index, to.unwrap(), None));
                }
                Do::Drop(b) => { let name = format!("refs/heads/{b}"); if Some(&name) == branch.as_ref() || r.others().contains(&name) { return Err("it is open".into()) } let old = refs.get(&name).ok_or("no such branch")?; steps.push(Step::Point(name, Some(old.clone()), None)); return Ok((steps, index.clone(), index, None)) }
                Do::Pack => {
                    // Git leaves out a name whose file is damaged.
                    let refs: BTreeMap<String, String> = refs.into_iter().filter(|r| parse(&r.1).is_some()).collect();
                    let mut all = BTreeMap::new();
                    for id in refs.values().filter_map(|t| parse(t)).chain(tip).flat_map(|t| r.before(t)) { let o = r.object(&id).ok_or("a commit is damaged")?; all.insert(id, o); fn trees(r: &Repo, id: Id, all: &mut BTreeMap<Id, Object>) -> Option<()> { let o = r.object(&id)?; let mut rest = &o.1[..]; if o.0 == "tree" { while !rest.is_empty() { let end = rest.iter().position(|b| *b == 0)?; trees(r, rest[end + 1..end + 21].try_into().unwrap(), all)?; rest = &rest[end + 21..] } } all.insert(id, o); Some(()) } trees(&r, r.commit(&id).unwrap().0, &mut all).ok_or("an object is damaged")? }
                    for e in index.values() { all.insert(e.1, r.object(&e.1).ok_or("a file is damaged")?); }
                    if all.is_empty() { return Err("nothing to pack".into()) }
                    let (pack, idx, name) = pack_bytes(&all);
                    steps.extend([Step::Put(format!("objects/pack/pack-{name}.pack"), pack), Step::Put(format!("objects/pack/pack-{name}.idx"), idx)]);
                    for id in all.keys() { let h = hex(id); steps.push(Step::Remove(format!("objects/{}/{}", &h[..2], &h[2..]))) }
                    let lines: String = refs.iter().map(|(n, id)| format!("{id} {n}\n")).collect();
                    steps.extend([Step::Point("packed-refs".into(), refs.get("packed-refs").cloned(), Some(format!("# pack-refs with: peeled fully-peeled sorted \n{lines}")))]);
                    for (n, id) in &refs { steps.push(Step::Prune(n.clone(), id.clone())) }
                    return Ok((steps, index.clone(), index, None));
                }
            }
            steps.extend([Step::IndexLock, Step::Index]);
            Ok((steps, index, to.unwrap(), merged))
        });
        match r {
            Ok((mut steps, index, new, merged)) => { steps.reverse(); (self.at, self.index, self.new_index, self.merged) = (steps, Some(index), Some(new), merged); Ok(()) }
            Err(e) => no(&e),
        }
    }
    /// It ends, or gives up.
    pub fn end(&mut self, well: bool) {
        computer(self.l, |c, _| c.commands.retain(|x| *x != self.id));
        if !well { for lock in std::mem::take(&mut self.locks) { let mine = computer(self.l, |c, _| c.find(TOP, self.git(&lock).as_bytes(), true).is_ok_and(|n| c.bytes(n) != b"syncia\n")); if mine { let _ = remove(self.l, &self.git(&lock)); } } }
    }
}
/// The power went while git was at work, and a person removes its locks, as git tells them to.
pub fn unlock(l: usize) {
    // Or a worktree that is not all there.
    let to = format!("{ROOT}/{TREE}");
    if computer(l, |c, _| !here(c) && c.find(TOP, format!("{to}/.git").as_bytes(), true).is_ok()) {
        let own = computer(l, |c, _| own_of(c, &to).filter(|own| own.contains("/worktrees/")));
        for path in [Some(to), own].into_iter().flatten() { folder(l, &path).unwrap() }
    }
    for name in computer(l, |c, _| mains(c, ROOT)) {
        let locks: Vec<String> = computer(l, |c, _| { let (mut out, mut left) = (vec![], vec![(format!("{ROOT}/{name}/.git"), c.find(TOP, format!("{ROOT}/{name}/.git").as_bytes(), true).unwrap())]); while let Some((at, d)) = left.pop() { for (n, &id) in c.dir(d).unwrap() { let p = format!("{at}/{}", String::from_utf8_lossy(n)); if c.dir(id).is_ok() { left.push((p, id)) } else if p.ends_with(".lock") && c.bytes(id) != b"syncia\n" { out.push(p) } } } out });
        for p in locks { let _ = remove(l, &p); }
    }
}

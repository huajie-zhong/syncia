//! Repositories in a synced folder, with git itself at work in it.
use super::{state::*, tests::git};
use crate::{Options, Place};
use std::path::PathBuf;
use syncia_core::{At, Changes, Disk, Engine, Id, Path, Side, Store};

pub struct Laptop {
    pub root: PathBuf,
    pub place: Option<Place>,
    side: PathBuf,
}
impl Laptop {
    pub fn new(at: &std::path::Path, name: &str) -> Self {
        let root = at.join(name);
        std::fs::create_dir_all(&root).unwrap();
        let mut new = Laptop { side: at.join(format!("{name}.syncia")), root, place: None };
        new.open();
        new
    }
    pub fn open(&mut self) {
        // A command that starts in this moment has the lock too.
        let r = (0..).map(|_| Place::open(&self.root, &self.side, Options::default())).find(|r| !r.as_ref().is_err_and(|e| e.to_string().contains("already")));
        self.place = Some(r.unwrap().unwrap())
    }
    fn items(&mut self) -> Vec<String> {
        let place = self.place.as_mut().unwrap();
        place.look_at_all();
        let Ok(Changes::All(all)) = place.changes() else { panic!("{:?}", place.error()) };
        let mut all: Vec<_> = all.iter().map(|p| String::from_utf8_lossy(p.bytes()).into_owned()).collect();
        all.sort();
        all
    }
    fn checkout(&mut self, path: &str) -> Checkout {
        let place = self.place.as_mut().unwrap();
        let seen = place.look(&At::Live(Path::new(path.as_bytes()))).unwrap();
        let body = place.read(&At::Live(Path::new(path.as_bytes()))).unwrap().unwrap_or_else(|| panic!("{:?}", place.denied()));
        assert_eq!(seen.unwrap().hash, syncia_core::Body::hash(&body));
        Checkout::read(body.bytes().unwrap()).unwrap()
    }
}
fn write(at: &std::path::Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        std::fs::create_dir_all(at.join(name).parent().unwrap()).unwrap();
        std::fs::write(at.join(name), text).unwrap()
    }
}

#[test]
fn what_the_core_sees() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Laptop::new(dir.path(), "a");
    let x = a.root.join("x");
    std::fs::create_dir(&x).unwrap();
    git(&x, &["init", "-q", "-b", "main"]);
    write(&x, &[("f", "1\n"), ("d/g", "2\n"), (".gitignore", "*.log\nout/\n"), ("a.log", "log"), ("out/o", "o"), ("new", "n"), ("target/t", "t"), ("node_modules/n", "n")]);
    write(&a.root, &[("free", "")]);
    git(&x, &["add", "f", "d", ".gitignore"]);
    git(&x, &["add", "-f", "target/t"]);
    git(&x, &["commit", "-qm", "1"]);
    git(&x, &["branch", "other"]);
    git(&x, &["tag", "v1"]);
    assert_eq!(a.items(), ["free", "x/.git", "x/.git/config", "x/.git/info/exclude", "x/.git/refs/heads/other", "x/.git/refs/tags/v1", "x/a.log", "x/out/o"]);
    let c = a.checkout("x/.git");
    let names = |c: &Checkout| c.files.iter().map(|f| format!("{}{}", String::from_utf8_lossy(&f.path), if f.changed { "*" } else { "" })).collect::<Vec<_>>();
    assert_eq!(names(&c), [".gitignore", "d/g", "f", "new*", "target/t"]);
    assert_eq!((&c.head[..], c.tip.unwrap().to_string()), (&b"ref: refs/heads/main"[..], git(&x, &["rev-parse", "HEAD"])));
    assert_eq!(c.index.as_ref().unwrap().len(), 4);

    // The same again, and only what is a change of the checkout changes it.
    git(&x, &["update-index", "--index-version", "4"]);
    std::fs::write(x.join("f"), "1\n").unwrap();
    std::fs::write(x.join("a.log"), "more").unwrap();
    git(&x, &["status"]);
    git(&x, &["gc", "-q"]);
    a.items();
    assert_eq!(a.checkout("x/.git"), c);
    std::fs::write(x.join("target/t"), "T").unwrap();
    git(&x, &["checkout", "-q", "other"]);
    assert_eq!(a.items(), ["free", "x/.git", "x/.git/config", "x/.git/info/exclude", "x/.git/refs/heads/main", "x/.git/refs/tags/v1", "x/a.log", "x/out/o"]);
    let c = a.checkout("x/.git");
    assert_eq!((&c.head[..], names(&c)[4].as_str()), (&b"ref: refs/heads/other"[..], "target/t*"));
    git(&x, &["stash", "-q"]);
    std::fs::write(x.join(".gitignore"), "out/\n").unwrap();
    let items = a.items();
    assert!(items.contains(&"x/.git/refs/stash".into()) && !items.contains(&"x/a.log".into()));
    // Known again after a new start, without reading it all.
    let c = a.checkout("x/.git");
    a.place.take().unwrap().close().unwrap();
    a.open();
    a.items();
    assert_eq!(a.checkout("x/.git"), c);
    // One that cannot be synced says why, and none of its files is synced.
    git(&x, &["config", "extensions.partialClone", "x"]);
    assert_eq!(a.items(), ["free"]);
    assert_eq!(a.place.as_ref().unwrap().repos[&b"x"[..]].trouble.as_deref(), Some("a partial clone"));
    git(&x, &["config", "--unset", "extensions.partialClone"]);
    std::fs::rename(x.join(".git"), x.join("git")).unwrap();
    let items = a.items();
    assert!(items.contains(&"x/f".into()) && !items.iter().any(|i| i.contains(".git/")), "{items:?}");
}

/// Git is at work all the time, and every state that is read is one that a commit had.
#[test]
fn moments() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = Laptop::new(dir.path(), "a");
    let x = a.root.join("x");
    std::fs::create_dir(&x).unwrap();
    git(&x, &["init", "-q", "-b", "main"]);
    for branch in ["one", "two"] {
        git(&x, &["checkout", "-q", "--orphan", branch]);
        write(&x, &(0..20).map(|i| (["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s", "t"][i], branch)).collect::<Vec<_>>());
        git(&x, &["add", "."]);
        git(&x, &["commit", "-qm", branch]);
    }
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                for branch in ["one", "two"] {
                    git(&x, &["checkout", "-q", branch]);
                    std::thread::sleep(std::time::Duration::from_millis(25))
                }
            }
        });
        let mut found = 0;
        for _ in 0..40 {
            a.items();
            let place = a.place.as_mut().unwrap();
            let Some(body) = place.read(&At::Live(Path::new(b"x/.git"))).unwrap() else { continue };
            let c = Checkout::read(body.bytes().unwrap()).unwrap();
            assert_eq!(c.files.len(), 20);
            assert!(c.files.iter().all(|f| !f.changed && f.hash == c.files[0].hash), "{c:?}");
            found += 1
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(found > 20, "{found}")
    })
}

/// Two laptops. Everything that one sends reaches the other at once.
struct Two {
    dir: tempfile::TempDir,
    on: [Option<(Laptop, Engine)>; 2],
    round: u64,
}
const SIDES: [Side; 2] = [Side::Leader, Side::Follower];
impl Two {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let on = ["a", "b"].map(|name| {
            let mut l = Laptop::new(dir.path(), name);
            l.place.as_mut().unwrap().pair(Id(1)).unwrap();
            let engine = l.place.as_mut().unwrap().start(if name == "a" { SIDES[0] } else { SIDES[1] }).unwrap();
            Some((l, engine))
        });
        Two { dir, on, round: 0 }
    }
    fn at(&self, l: usize, path: &str) -> PathBuf {
        self.dir.path().join(["a", "b"][l]).join(path)
    }
    fn on(&mut self, l: usize) -> (&mut Place, &mut Engine) {
        let (laptop, engine) = self.on[l].as_mut().unwrap();
        (laptop.place.as_mut().unwrap(), engine)
    }
    /// The program ends and starts again. `false`: it ended once more at the start.
    fn again(&mut self, l: usize, power: bool) -> bool {
        self.on[l] = None;
        let side = self.dir.path().join(["a.syncia", "b.syncia"][l]);
        if power {
            let db = rusqlite::Connection::open(side.join("records.db")).unwrap();
            db.execute("REPLACE INTO meta VALUES ('running', x'00')", []).unwrap();
        }
        let mut laptop = Laptop { side, root: self.at(l, ""), place: None };
        laptop.open();
        let engine = laptop.place.as_mut().unwrap().start(SIDES[l]).unwrap();
        self.on[l] = Some((laptop, engine));
        true
    }
    /// `None`: it stopped at a step.
    fn once(&mut self) -> Option<()> {
        self.round += 1;
        let round = self.round;
        let mut wire = std::collections::VecDeque::new();
        for l in 0..2 {
            let (place, engine) = self.on(l);
            place.retry();
            wire.extend(engine.begin(place, round).ok()?.into_iter().map(|m| (1 - l, m)))
        }
        while let Some((to, mut msg)) = wire.pop_front() {
            let (place, _) = self.on(to);
            let mut wants = place.lacking(&mut msg).unwrap();
            for git in place.take_asks() {
                let files = self.on(1 - to).0.object_files(&git).unwrap();
                wants.extend(self.on(to).0.told_objects(&git, files).ok()?);
                loop {
                    for want in std::mem::take(&mut wants) {
                        let Some(bytes) = self.on(1 - to).0.whole(&want).unwrap() else { continue };
                        assert!(self.on(to).0.add_whole(&want, &bytes).unwrap(), "{want:?}")
                    }
                    wants = self.on(to).0.next_objects(&git).ok()?;
                    if wants.is_empty() {
                        break;
                    }
                }
            }
            for want in wants {
                let Some(bytes) = self.on(1 - to).0.whole(&want).unwrap() else { continue };
                assert!(self.on(to).0.add_whole(&want, &bytes).unwrap())
            }
            let (place, engine) = self.on(to);
            wire.extend(engine.receive_msg(place, round, msg).ok()?.into_iter().map(|m| (1 - to, m)))
        }
        for l in 0..2 {
            let (place, engine) = self.on(l);
            if round % 2 == 0 { engine.tidy(place).ok()? } else { engine.checkpoint(place).ok()? }
            if place.new_rules(&[]).unwrap() {
                engine.tidy(place).ok()?;
                place.take_rules().unwrap()
            }
        }
        Some(())
    }
    /// The program of this one ends after so many steps, and starts again. `false`: there were not so many.
    fn stop(&mut self, l: usize, steps: u32, power: bool) -> bool {
        self.on(l).0.steps = Some(steps);
        let stopped = (0..4).any(|_| self.once().is_none());
        if stopped {
            self.again(l, power);
        }
        self.on(l).0.steps = None;
        stopped
    }
    fn sync(&mut self) {
        for i in 0..12 {
            if self.once().is_none() {
                let e = [0, 1].map(|l| self.on(l).0.error());
                panic!("{e:?}")
            }
            let open = [0, 1].map(|l| self.on(l).0.open_rows());
            if i > 3 && open.iter().all(|o| o.is_empty()) && [0, 1].iter().all(|&l| !self.on(l).0.new_rules(&[]).unwrap()) {
                return;
            }
        }
        for l in 0..2 {
            let denied = self.on(l).0.denied();
            println!("{l}: {:?} {denied:?}", self.on(l).0.open_rows())
        }
        panic!("it does not end")
    }
    /// What git says about a repository, and all files.
    fn says(&self, l: usize, x: &str) -> String {
        let x = self.at(l, x);
        let mut out = String::new();
        let mut settings: Vec<_> = git(&x, &["config", "--local", "--get-regexp", "remote|branch|user"]).lines().map(|l| l.to_string()).collect();
        settings.sort();
        out += &settings.join("\n");
        for args in [&["symbolic-ref", "-q", "HEAD"][..], &["rev-parse", "HEAD"], &["status", "--porcelain=v2", "--untracked-files=all"], &["for-each-ref", "--format=%(objectname) %(refname)", "refs/heads", "refs/tags", "refs/stash", "refs/notes"], &["stash", "list"], &["ls-files", "-s"], &["fsck", "--strict", "--no-dangling"]] {
            out += &format!("{args:?}\n{}\n", git(&x, args))
        }
        let mut left = vec![x.clone()];
        let mut files = vec![];
        while let Some(at) = left.pop() {
            for e in std::fs::read_dir(at).unwrap() {
                let e = e.unwrap();
                if e.file_name() == ".git" {
                    continue;
                }
                if e.file_type().unwrap().is_dir() {
                    left.push(e.path())
                } else {
                    files.push(format!("{} {:?} {}", e.path().strip_prefix(&x).unwrap().display(), std::fs::read_link(e.path()).ok(), String::from_utf8_lossy(&std::fs::read(e.path()).unwrap_or_default())))
                }
            }
        }
        files.sort();
        out + &files.join("\n")
    }
    fn same(&mut self, x: &str) -> String {
        self.sync();
        let [a, b] = [0, 1].map(|l| self.says(l, x));
        if a != b {
            let (a, b): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
            a.iter().zip(&b).filter(|(a, b)| a != b).take(9).for_each(|(a, b)| println!("a: {a}\nb: {b}"));
            panic!("not the same")
        }
        a
    }
}

/// A day of work, now on one laptop and then on the other.
#[test]
fn both_have_the_same_repository() {
    let mut t = Two::new();
    let [a, b] = [t.at(0, "p/x"), t.at(1, "p/x")];
    std::fs::create_dir_all(&a).unwrap();
    git(&a, &["init", "-q", "-b", "main"]);
    t.same("p/x");
    write(&a, &[("f", "1\n"), ("d/g", "2\n"), (".gitignore", "*.log\nout/\n"), ("a.log", "log"), ("out/o", "o"), ("new", "n")]);
    #[cfg(unix)]
    std::os::unix::fs::symlink("d/g", a.join("link")).unwrap();
    #[cfg(windows)]
    write(&a, &[("link", "l")]);
    git(&a, &["add", "f", "d", ".gitignore", "link"]);
    t.same("p/x");
    git(&a, &["commit", "-qm", "1"]);
    git(&a, &["config", "user.name", "Somebody"]);
    git(&a, &["remote", "add", "origin", "https://example.com/x"]);
    t.same("p/x");
    assert_eq!(git(&b, &["log", "--format=%s"]), "1");
    // On the other one now: branches, tags, a stash, a file that goes, another that moves.
    git(&b, &["checkout", "-qb", "topic/one"]);
    write(&b, &[("f", "more\n"), ("d/h", "h")]);
    git(&b, &["mv", "d/g", "moved"]);
    git(&b, &["add", "."]);
    git(&b, &["commit", "-qm", "2"]);
    t.same("p/x");
    git(&b, &["tag", "-am", "tag", "v1"]);
    write(&b, &[("f", "stashed\n")]);
    git(&b, &["stash", "-q"]);
    write(&b, &[("f", "again\n")]);
    git(&b, &["stash", "-q"]);
    write(&b, &[("d", "")][..0]);
    t.same("p/x");
    git(&a, &["checkout", "-q", "main"]);
    git(&a, &["stash", "drop", "-q"]);
    write(&a, &[("f", "main\n")]);
    git(&a, &["commit", "-qam", "3"]);
    t.same("p/x");
    // A merge that stops in the middle, and goes on elsewhere.
    git(&a, &["merge", "topic/one"]);
    assert!(t.same("p/x").contains("u UU N..."));
    write(&b, &[("f", "both\n")]);
    git(&b, &["add", "f"]);
    git(&b, &["commit", "-qm", "merged"]);
    git(&b, &["branch", "-d", "topic/one"]);
    git(&b, &["gc", "-q"]);
    t.same("p/x");
    assert!(git(&a, &["log", "--format=%s"]).starts_with("merged\n"));
    assert!(!git(&a, &["branch"]).contains("topic"));
    // A branch goes back: the commit that is on no branch any more can still be found.
    let lost = git(&b, &["rev-parse", "HEAD"]);
    git(&b, &["reset", "-q", "--hard", "HEAD~"]);
    std::fs::write(b.join(".gitignore"), "out/\n").unwrap();
    t.same("p/x");
    assert!(git(&a, &["for-each-ref", "refs/syncia"]).contains(&lost));
    // The whole project goes.
    std::fs::remove_dir_all(&b).unwrap();
    t.sync();
    assert!(!a.exists());
}

/// The same with worktrees: one beside the main folder, and one in it with the same name.
#[test]
fn worktrees() {
    let mut t = Two::new();
    let [a, b] = [t.at(0, "p/x"), t.at(1, "p/x")];
    std::fs::create_dir_all(&a).unwrap();
    git(&a, &["init", "-q", "-b", "main"]);
    write(&a, &[("f", "1\n"), ("d/g", "2\n")]);
    git(&a, &["add", "."]);
    git(&a, &["commit", "-qm", "1"]);
    // All of it at once.
    git(&a, &["worktree", "add", "-q", "-b", "topic", "../t 1"]);
    git(&a, &["worktree", "add", "-q", "-b", "agent", ".claude/worktrees/t 1"]);
    let all = ["p/x", "p/t 1", "p/x/.claude/worktrees/t 1"];
    let same = |t: &mut Two| all.map(|x| t.same(x));
    same(&mut t);
    assert_eq!(git(&b, &["worktree", "list"]).lines().count(), 3);
    assert_eq!(git(&b, &["worktree", "prune", "-nv"]), "");
    // Work in each of them, on either laptop.
    let [aw, bw, bn] = [t.at(0, all[1]), t.at(1, all[1]), t.at(1, all[2])];
    write(&bw, &[("f", "topic\n"), ("new", "n")]);
    git(&bw, &["commit", "-qam", "2"]);
    write(&bn, &[("d/g", "agent\n")]);
    git(&bn, &["add", "."]);
    same(&mut t);
    assert_eq!(git(&aw, &["log", "-1", "--format=%s"]), "2");
    git(&aw, &["checkout", "-qb", "other"]);
    git(&aw, &["commit", "-q", "--allow-empty", "-m", "3"]);
    git(&a, &["merge", "-q", "topic"]);
    same(&mut t);
    git(&b, &["gc", "-q"]);
    git(&b, &["branch", "-d", "topic"]);
    git(&bw, &["checkout", "-q", "--detach"]);
    write(&bw, &[("f", "no branch\n")]);
    git(&bw, &["commit", "-qam", "4"]);
    let lost = git(&bw, &["rev-parse", "HEAD"]);
    same(&mut t);
    assert_eq!(git(&aw, &["rev-parse", "HEAD"]), lost);
    // One goes, and its branch stays. The other one goes with its branch.
    git(&a, &["worktree", "remove", "--force", ".claude/worktrees/t 1"]);
    t.same(all[0]);
    t.same(all[1]);
    assert!(!bn.exists());
    assert_eq!(git(&b, &["worktree", "list"]).lines().count(), 2);
    assert!(git(&b, &["branch"]).contains("agent"));
    git(&b, &["worktree", "remove", "--force", "../t 1"]);
    git(&b, &["branch", "-D", "other"]);
    let end = t.same(all[0]);
    assert!(!aw.exists() && !end.contains("other"), "{end}");
    // Then all goes at once.
    git(&a, &["worktree", "add", "-q", "-b", "last", "../t 1"]);
    t.same(all[1]);
    std::fs::remove_dir_all(&bw).unwrap();
    std::fs::remove_dir_all(&b).unwrap();
    t.sync();
    // `git worktree remove` left these folders here.
    std::fs::remove_dir_all(a.join(".claude")).unwrap();
    assert!(std::fs::read_dir(&a).is_ok_and(|mut d| d.next().is_none()) && !aw.exists());
}

/// A branch that is open in another checkout here is not touched: a commit there would undo what came.
#[test]
fn a_branch_that_is_open_elsewhere() {
    let mut t = Two::new();
    let [a, b] = [t.at(0, "x"), t.at(1, "x")];
    std::fs::create_dir_all(&a).unwrap();
    git(&a, &["init", "-q", "-b", "main"]);
    write(&a, &[("f", "1\n")]);
    git(&a, &["add", "."]);
    git(&a, &["commit", "-qm", "1"]);
    git(&a, &["branch", "topic"]);
    t.same("x");
    // A worktree that is not in the synced folder has it open there.
    let away = t.dir.path().join("away");
    git(&b, &["worktree", "add", "-q", away.to_str().unwrap(), "topic"]);
    git(&a, &["checkout", "-q", "topic"]);
    write(&a, &[("f", "2\n")]);
    git(&a, &["commit", "-qam", "2"]);
    (0..6).for_each(|_| t.once().unwrap());
    assert_eq!(git(&b, &["log", "--all", "--format=%s"]), "1");
    assert_eq!(git(&b, &["symbolic-ref", "HEAD"]), "refs/heads/main");
    let why = t.on(1).0.refused.values().next().cloned().unwrap_or_default();
    assert!(why.starts_with("the branch topic is open in ") && why.contains("away"), "{why}");
    // Work there goes on, and nothing of it is lost.
    git(&a, &["checkout", "-q", "main"]);
    (0..6).for_each(|_| t.once().unwrap());
    assert_eq!(git(&b, &["log", "--all", "--format=%s"]), "1");
    assert_eq!(git(&away, &["status", "--porcelain"]), "");
    git(&b, &["worktree", "remove", away.to_str().unwrap()]);
    t.same("x");
    assert_eq!(git(&b, &["log", "-1", "--format=%s", "topic"]), "2");
    // The same for one that is synced: it opens another branch there, while this one is opened in the main folder here.
    git(&a, &["worktree", "add", "-q", "../w", "topic"]);
    t.same("w");
    git(&t.at(0, "w"), &["checkout", "-qb", "new"]);
    git(&b, &["checkout", "-q", "--detach"]);
    git(&a, &["checkout", "-q", "topic"]);
    (0..6).for_each(|_| t.once().unwrap());
    for l in 0..2 {
        assert!(git(&t.at(l, "w"), &["status", "--porcelain"]).is_empty());
        assert_eq!(git(&t.at(l, "x"), &["for-each-ref", "refs/heads", "--format=%(refname:short)"]), "main\nnew\ntopic");
    }
    assert_eq!(git(&t.at(1, "w"), &["symbolic-ref", "HEAD"]), "refs/heads/new")
}
/// The folders get other names, and git has to be told. Until then nothing is read as a deletion, or put in place.
#[test]
fn worktrees_that_git_does_not_find() {
    let mut t = Two::new();
    let [a, b] = [t.at(0, "x"), t.at(1, "x")];
    std::fs::create_dir_all(&a).unwrap();
    git(&a, &["init", "-q", "-b", "main"]);
    write(&a, &[("f", "1\n")]);
    git(&a, &["add", "."]);
    git(&a, &["commit", "-qm", "1"]);
    git(&a, &["worktree", "add", "-q", "../w"]);
    t.same("x");
    t.same("w");
    let [y, w, bw] = [t.at(0, "y"), t.at(0, "w"), t.at(1, "w")];
    std::fs::rename(&a, &y).unwrap();
    write(&w, &[("f", "2\n")]);
    (0..8).for_each(|_| t.once().unwrap());
    let place = t.on(0).0;
    let broken = Path::new(b"w/.git");
    assert!(place.denied().contains(&broken) && place.why(&broken).unwrap().contains("git worktree repair"));
    assert_eq!(std::fs::read_to_string(bw.join("f")).unwrap(), "1\n");
    assert_eq!(git(&bw, &["status", "--porcelain"]), "");
    git(&y, &["worktree", "repair", w.to_str().unwrap()]);
    t.same("y");
    assert!(t.same("w").contains("M f") || !b.exists());
    assert!(!b.exists());
    assert_eq!(git(&bw, &["worktree", "list"]).lines().count(), 2);
    // The worktree itself, with git.
    git(&t.at(1, "y"), &["worktree", "move", "../w", "../v"]);
    t.same("y");
    t.same("v");
    assert!(!w.exists());
    // A question about one of them is one of git, too.
    write(&t.at(0, "v"), &[("f", "3\n")]);
    git(&t.at(0, "v"), &["commit", "-qam", "3"]);
    write(&t.at(1, "v"), &[("f", "4\n")]);
    git(&t.at(1, "v"), &["commit", "-qam", "4"]);
    (0..3).for_each(|_| t.once().unwrap());
    let open = t.on(0).0.open_rows();
    assert!(open.len() == 1 && open[0].0 == Path::new(b"v/.git") && open[0].1.card.is_some(), "{open:?}");
}
/// Every step of the landing of a worktree: a new one, a commit in it, and its end.
#[test]
fn worktrees_stopped_anywhere() {
    everywhere(|steps, power| {
        let mut t = Two::new();
        let [a, b] = [t.at(0, "x"), t.at(1, "x")];
        std::fs::create_dir_all(&a).unwrap();
        git(&a, &["init", "-q", "-b", "main"]);
        write(&a, &[("f", "1\n"), ("d/g", "2\n")]);
        git(&a, &["add", "."]);
        git(&a, &["commit", "-qm", "1"]);
        t.same("x");
        git(&a, &["worktree", "add", "-q", "../w"]);
        let new = t.stop(1, steps, power);
        t.same("x");
        t.same("w");
        write(&t.at(1, "w"), &[("f", "2\n")]);
        git(&t.at(1, "w"), &["commit", "-qam", "2"]);
        let next = t.stop(0, steps, power);
        t.same("w");
        assert_eq!(git(&a, &["log", "-1", "--format=%s", "w"]), "2");
        git(&b, &["worktree", "remove", "--force", "../w"]);
        let end = t.stop(0, steps, power);
        t.same("x");
        assert!(!t.at(0, "w").exists(), "{steps}");
        assert_eq!(git(&a, &["worktree", "list"]).lines().count(), 1, "{steps}");
        assert_eq!(git(&a, &["log", "-1", "--format=%s", "w"]), "2");
        new || next || end
    })
}

/// The program ends at any step of a landing, with or without the power. Afterwards there is the old or the new one, and it is finished.
#[test]
fn stopped_anywhere() {
    everywhere(|steps, power| {
        let mut t = Two::new();
        let [a, b] = [t.at(0, "x"), t.at(1, "x")];
        std::fs::create_dir_all(&a).unwrap();
        git(&a, &["init", "-q", "-b", "main"]);
        write(&a, &[("f", "1\n"), ("d/g", "2\n"), ("gone", "")]);
        git(&a, &["add", "."]);
        git(&a, &["commit", "-qm", "1"]);
        git(&a, &["branch", "o"]);
        t.same("x");
        write(&a, &[("f", "2\n"), ("h", "h")]);
        std::fs::remove_file(a.join("gone")).unwrap();
        git(&a, &["add", "."]);
        git(&a, &["commit", "-qm", "2"]);
        git(&a, &["branch", "-f", "o"]);
        write(&a, &[("f", "3\n")]);
        let stopped = t.stop(1, steps, power);
        if stopped {
            let status = git(&b, &["status", "--porcelain"]);
            assert!(["", " M f"].contains(&&*status), "{steps}: {status}");
        }
        t.same("x");
        assert_eq!(std::fs::read_to_string(b.join("f")).unwrap(), "3\n", "{steps}");
        stopped
    })
}
/// The same for a repository that is new, and one that goes.
#[test]
fn stopped_at_the_first_and_the_last() {
    everywhere(|steps, power| {
        let mut t = Two::new();
        let [a, b] = [t.at(0, "x"), t.at(1, "x")];
        std::fs::create_dir_all(&a).unwrap();
        git(&a, &["init", "-q", "-b", "main"]);
        write(&a, &[("f", "1\n"), ("d/g", "2\n")]);
        git(&a, &["add", "."]);
        git(&a, &["commit", "-qm", "1"]);
        git(&a, &["branch", "o"]);
        write(&a, &[("f", "2\n")]);
        let first = t.stop(1, steps, power);
        t.same("x");
        std::fs::remove_dir_all(&b).unwrap();
        let last = t.stop(0, steps, power);
        t.sync();
        assert!(!a.exists() && !b.exists(), "{steps}");
        first || last
    })
}
fn everywhere(case: impl Fn(u32, bool) -> bool + Sync) {
    // Each step takes a minute altogether: `EVERY=1`.
    let every = std::env::var("EVERY").map_or(5, |n| n.parse().unwrap());
    let next = std::sync::atomic::AtomicU32::new(0);
    let end = std::sync::atomic::AtomicU32::new(u32::MAX);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| loop {
                let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if n / 2 >= end.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| case(n / 2 * every, n % 2 == 1)));
                match stopped {
                    Ok(true) => {}
                    Ok(false) => drop(end.fetch_min(n / 2, std::sync::atomic::Ordering::Relaxed)),
                    Err(_) => {
                        end.store(0, std::sync::atomic::Ordering::Relaxed);
                        panic!("after {} steps, power {}", n / 2 * every, n % 2 == 1)
                    }
                }
            });
        }
    });
    assert!(end.into_inner() * every > 20)
}

/// Names and states that are allowed in git and easily forgotten.
#[test]
fn unusual_repositories() {
    let mut t = Two::new();
    let [a, b] = [t.at(0, "x"), t.at(1, "x")];
    std::fs::create_dir_all(&a).unwrap();
    git(&a, &["init", "-q", "-b", "main"]);
    for i in 0..6 {
        write(&a, &[("f", &format!("{i}\n"))]);
        git(&a, &["add", "."]);
        git(&a, &["commit", "-qm", &i.to_string()]);
    }
    // Branches with the names of files that are never synced, or that Syncia could use itself.
    for name in ["main.new", "target", "node_modules/x"] {
        git(&a, &["branch", name, "HEAD~2"]);
    }
    t.same("x");
    git(&a, &["commit", "-q", "--allow-empty", "-m", "6"]);
    git(&a, &["pack-refs", "--all"]);
    git(&a, &["branch", "-f", "target", "HEAD~1"]);
    let end = t.same("x");
    assert!(["main.new", "target", "node_modules/x"].iter().all(|n| end.contains(&format!("refs/heads/{n}"))), "{end}");
    assert_eq!(git(&b, &["log", "-1", "--format=%s", "target"]), "5");
    // One branch that is only a name for another one.
    git(&a, &["branch", "alias"]);
    t.same("x");
    git(&a, &["symbolic-ref", "refs/heads/alias", "refs/heads/main"]);
    git(&a, &["commit", "-q", "--allow-empty", "-m", "7"]);
    t.same("x");
    assert_eq!(git(&b, &["log", "-1", "--format=%s", "alias"]), "7");
    git(&a, &["symbolic-ref", "-d", "refs/heads/alias"]);
    git(&a, &["branch", "-f", "alias"]);
    t.same("x");
    // A search for the commit that broke something goes on over there.
    git(&a, &["bisect", "start", "HEAD", "HEAD~5"]);
    t.same("x");
    let next = |x: &std::path::Path| git(x, &["bisect", "good"]);
    assert!(next(&b).contains("Bisecting"), "{}", git(&b, &["bisect", "log"]));
    t.same("x");
    git(&a, &["bisect", "reset"]);
    let end = t.same("x");
    assert!(git(&b, &["for-each-ref", "refs/bisect"]).is_empty() && !end.contains("bisect"));
    // A file takes the name of a folder, and back.
    write(&a, &[("n", "file")]);
    t.same("x");
    std::fs::remove_file(a.join("n")).unwrap();
    write(&a, &[("n/m", "in it")]);
    t.same("x");
    // An object that a power cut emptied here does not count as one.
    git(&a, &["commit", "-q", "--allow-empty", "-m", "8"]);
    let id = git(&a, &["rev-parse", "HEAD"]);
    write(&b, &[(&format!(".git/objects/{}/{}", &id[..2], &id[2..]), "")]);
    t.same("x");
    assert_eq!(git(&b, &["log", "-1", "--format=%s"]), "8");
    // Nor does a pack.
    write(&a, &[("f", "packed\n")]);
    git(&a, &["commit", "-qam", "9"]);
    git(&a, &["gc", "-q"]);
    let name = std::fs::read_dir(a.join(".git/objects/pack")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).find(|n| n.ends_with(".idx")).unwrap();
    std::fs::create_dir_all(b.join(".git/objects/pack")).unwrap();
    std::fs::copy(a.join(".git/objects/pack").join(&name), b.join(".git/objects/pack").join(&name)).unwrap();
    write(&b, &[(&format!(".git/objects/pack/{}", name.replace(".idx", ".pack")), "")]);
    t.same("x");
    assert_eq!(git(&b, &["log", "-1", "--format=%s"]), "9");
    // A rebase that put aside what was not committed, and is given up over there.
    write(&a, &[("other", "1\n")]);
    git(&a, &["add", "."]);
    git(&a, &["commit", "-qm", "10"]);
    git(&a, &["checkout", "-qb", "side"]);
    write(&a, &[("f", "side\n")]);
    git(&a, &["commit", "-qam", "side"]);
    git(&a, &["checkout", "-q", "main"]);
    write(&a, &[("f", "main\n")]);
    git(&a, &["commit", "-qam", "11"]);
    t.same("x");
    write(&a, &[("other", "not committed\n")]);
    assert!(git(&a, &["rebase", "--autostash", "side"]).contains("could not apply"));
    t.same("x");
    git(&b, &["rebase", "--abort"]);
    assert_eq!(std::fs::read_to_string(b.join("other")).unwrap().trim_end(), "not committed");
    t.same("x");
    // Git takes the folder alone for a rebase that goes on.
    assert!(!a.join(".git/rebase-merge").exists());
    // Several commits that no branch has are picked, and the first one waits for a person.
    git(&a, &["reset", "-q", "--hard"]);
    git(&a, &["checkout", "-q", "--detach", "side"]);
    for text in ["pick 1\n", "pick 2\n"] {
        write(&a, &[(if text == "pick 1\n" { "f" } else { "g" }, text)]);
        git(&a, &["add", "."]);
        git(&a, &["commit", "-qm", text]);
    }
    let last = git(&a, &["rev-parse", "HEAD"]);
    git(&a, &["checkout", "-q", "main"]);
    t.same("x");
    // Over there is the first one, but not the second.
    let first = git(&a, &["rev-parse", &format!("{last}~1")]);
    git(&b, &["fetch", "-q", a.to_str().unwrap(), &first]);
    assert!(git(&a, &["cherry-pick", &format!("{last}~2..{last}")]).contains("could not apply"));
    t.same("x");
    write(&b, &[("f", "picked\n")]);
    git(&b, &["add", "."]);
    git(&b, &["-c", "core.editor=true", "cherry-pick", "--continue"]);
    assert_eq!(git(&b, &["log", "-1", "--format=%s"]), "pick 2");
    t.same("x");
    // A rebase with a merge in it, in a worktree: it has names of its own for the commits that it goes back to.
    git(&a, &["worktree", "add", "-q", "-b", "whole", "../y", "side~1"]);
    let [c, d] = [t.at(0, "y"), t.at(1, "y")];
    for (branch, file) in [("part", "p"), ("whole", "f")] {
        git(&c, &["checkout", "-q", "-B", branch, "side~1"]);
        write(&c, &[(file, branch)]);
        git(&c, &["add", "."]);
        git(&c, &["commit", "-qm", branch]);
    }
    git(&c, &["merge", "-q", "--no-edit", "part"]);
    t.same("x");
    assert!(git(&c, &["rebase", "--rebase-merges", "side"]).contains("could not apply"));
    t.sync();
    assert_eq!(git(&d, &["for-each-ref", "refs/rewritten"]), git(&c, &["for-each-ref", "refs/rewritten"]));
    assert!(!git(&d, &["for-each-ref", "refs/rewritten"]).is_empty());
    write(&d, &[("f", "both\n")]);
    git(&d, &["add", "."]);
    let said = git(&d, &["-c", "core.editor=true", "rebase", "--continue"]);
    assert_eq!(git(&d, &["log", "-1", "--format=%s"]), "Merge branch 'part' into whole", "{said}");
    t.sync();
    assert_eq!(git(&c, &["rev-parse", "HEAD"]), git(&d, &["rev-parse", "HEAD"]));
    assert!(git(&c, &["for-each-ref", "refs/rewritten"]).is_empty());
    assert!(!a.join(".git/worktrees/y/rebase-merge").exists());
    git(&c, &["bisect", "start", "HEAD", "HEAD~3"]);
    t.sync();
    assert!(git(&d, &["bisect", "log"]).contains("good:"));
    assert!(!git(&d, &["for-each-ref", "refs/bisect"]).is_empty());
    t.sync();
    git(&c, &["bisect", "reset"]);
    t.sync();
    assert!(git(&d, &["for-each-ref", "refs/bisect"]).is_empty());
}

/// A line for one file says nothing about the checkouts that have such a file.
#[test]
fn a_list_and_a_worktree() {
    let mut t = Two::new();
    let [a, b] = [t.at(0, "x"), t.at(1, "x")];
    std::fs::create_dir_all(&a).unwrap();
    git(&a, &["init", "-q", "-b", "main"]);
    write(&a, &[("f", "1\n")]);
    git(&a, &["add", "."]);
    git(&a, &["commit", "-qm", "1"]);
    write(&t.at(0, ""), &[(".synciaignore", "x/x\ny/x\n")]);
    git(&a, &["worktree", "add", "-q", "-b", "other", "../y"]);
    t.sync();
    t.sync();
    write(&t.at(0, "y"), &[("f", "2\n")]);
    t.sync();
    assert_eq!(std::fs::read_to_string(t.at(1, "y/f")).unwrap().trim_end(), "2");
    assert_eq!(git(&b, &["worktree", "list"]).lines().count(), 2);
}

/// The person's list hides what git does not track. That is not a deletion on the other laptop.
#[test]
fn a_list_in_a_repository() {
    let mut t = Two::new();
    let [a, b] = [t.at(0, "x"), t.at(1, "x")];
    std::fs::create_dir_all(&a).unwrap();
    git(&a, &["init", "-q", "-b", "main"]);
    write(&a, &[("f", "1\n"), ("data/tracked", "t")]);
    git(&a, &["add", "."]);
    git(&a, &["commit", "-qm", "1"]);
    write(&a, &[("data/d", "d")]);
    t.same("x");
    write(&t.at(0, ""), &[(".synciaignore", "data\n")]);
    write(&a, &[("g", "g"), ("data/tracked", "2")]);
    t.same("x");
    assert_eq!(std::fs::read(b.join("data/tracked")).unwrap(), b"2");
    write(&a, &[("data/d", "changed")]);
    write(&a, &[("g", "h")]);
    t.sync();
    assert_eq!(std::fs::read(b.join("data/d")).unwrap(), b"d");
    assert_eq!(std::fs::read(b.join("g")).unwrap(), b"h");
    // It is no longer hidden.
    write(&b, &[("data/d", "changed")]);
    write(&t.at(0, ""), &[(".synciaignore", "")]);
    t.sync();
    // Without a watcher this never comes by itself: the last list goes.
    (0..4).for_each(|l| t.on(l % 2).0.take_rules().unwrap());
    t.same("x");
    write(&a, &[("data/e", "e")]);
    t.same("x");
    assert!(b.join("data/e").exists());
}

/// A commit that no branch has any more is kept as long as the old versions of that day.
#[test]
fn saved_commits_go_with_their_day() {
    let mut t = Two::new();
    let [a, b] = [t.at(0, "x"), t.at(1, "x")];
    std::fs::create_dir_all(&a).unwrap();
    git(&a, &["init", "-q", "-b", "main"]);
    for i in ["1", "2", "3"] {
        write(&a, &[("f", i)]);
        git(&a, &["add", "."]);
        git(&a, &["commit", "-qm", i]);
        t.same("x");
    }
    let saved = |x: &std::path::Path| git(x, &["for-each-ref", "refs/syncia", "--format=%(refname)"]).lines().map(|l| l.to_string()).collect::<Vec<_>>();
    git(&a, &["reset", "-q", "--hard", "HEAD~1"]);
    t.same("x");
    git(&b, &["pack-refs", "--all"]);
    git(&a, &["reset", "-q", "--hard", "HEAD~1"]);
    t.same("x");
    // Another branch needs the name of the first one as a folder.
    for name in ["t", "t/u", "t"] {
        git(&a, &["checkout", "-qb", name]);
        git(&a, &["commit", "-q", "--allow-empty", "-m", &format!("on {name} {}", saved(&b).len())]);
        git(&a, &["checkout", "-q", "main"]);
        t.same("x");
        git(&a, &["branch", "-qD", name]);
        t.same("x");
    }
    let names = saved(&b);
    assert_eq!(names.len(), 5, "{names:?}");
    let day = names[0].split('/').nth(2).unwrap().to_string();
    assert!(t.on(1).0.drop_tips("2020-01-01").unwrap());
    assert_eq!(saved(&b).len(), 5);
    assert!(t.on(1).0.drop_tips(&day).unwrap());
    assert!(saved(&b).is_empty());
    t.same("x");
}

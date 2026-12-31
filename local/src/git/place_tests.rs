//! Repositories in a synced folder, with git itself at work in it.
use super::{state::*, tests::git};
use crate::{Options, Place};
use std::path::PathBuf;
use syncia_core::{At, Changes, Disk, Path};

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
        self.place = Some(Place::open(&self.root, &self.side, Options::default()).unwrap())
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
    assert_eq!(a.place.as_ref().unwrap().repos[&b"x"[..]].trouble.as_deref(), Some("cannot be synced yet: a partial clone"));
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

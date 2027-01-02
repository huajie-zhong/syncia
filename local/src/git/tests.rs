//! Everything that is read here is compared with what git says itself.
use super::{format::*, ignored::Ignored, objects::*};
use crate::files::Tree;
use std::{path::Path, process::Command};

pub fn git(at: &Path, args: &[&str]) -> String {
    let mut c = Command::new("git");
    c.current_dir(at).args(["-c", "user.name=V", "-c", "user.email=v@example.com", "-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"]).args(args);
    c.env("GIT_CONFIG_GLOBAL", at.join("none")).env("GIT_CONFIG_NOSYSTEM", "1");
    let out = c.output().unwrap();
    String::from_utf8_lossy(&[out.stdout, if out.status.success() { vec![] } else { out.stderr }].concat()).trim_end().into()
}
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main", "x"]);
    dir
}

#[test]
fn objects() {
    let dir = repo();
    let x = dir.path().join("x");
    std::fs::create_dir_all(x.join("d/e")).unwrap();
    let text: String = (0..3000).map(|i| format!("line {i}\n")).collect();
    for i in 0..12 {
        std::fs::write(x.join("big"), text.replace("line 77\n", &format!("changed {i}\n"))).unwrap();
        std::fs::write(x.join("d/e").join(i.to_string()), i.to_string()).unwrap();
        git(&x, &["add", "."]);
        git(&x, &["commit", "-q", "-m", &format!("number {i}")]);
        if i == 5 {
            git(&x, &["repack", "-qad", "--depth=20"]);
        }
        if i == 8 {
            git(&x, &["repack", "-q", "-d"]);
        }
    }
    let mut root = Tree::open(dir.path()).unwrap();
    let all = Objects::new(&mut root, b"x/.git").unwrap();
    let ids: Vec<Oid> = git(&x, &["rev-list", "--objects", "--all"]).lines().map(|l| Oid::parse(&l.as_bytes()[..40]).unwrap()).collect();
    assert!(ids.len() > 40 && git(&x, &["count-objects", "-v"]).contains("packs: 2"));
    for id in &ids {
        let (kind, bytes) = all.get(&mut root, id).unwrap().unwrap();
        assert_eq!(Oid::of(kind, &bytes), *id);
        assert!(all.has(&mut root, id).unwrap())
    }
    assert!(!all.has(&mut root, &Oid([7; 20])).unwrap());
    let log: Vec<Oid> = git(&x, &["rev-list", "HEAD"]).lines().map(|l| Oid::parse(l.as_bytes()).unwrap()).collect();
    assert!(all.contains(&mut root, &log[0], &log[11]).unwrap() && !all.contains(&mut root, &log[11], &log[0]).unwrap());
    assert_eq!(all.commit(&mut root, &log[1]).unwrap().unwrap().subject, "number 10");
    let files = all.files_of(&mut root, &log[0]).unwrap().unwrap();
    let theirs = git(&x, &["ls-tree", "-r", "HEAD"]);
    assert_eq!(files.len(), theirs.lines().count());
    for l in theirs.lines() {
        let (head, name) = l.split_once('\t').unwrap();
        assert_eq!(files[name.as_bytes()].1.to_string(), head.split(' ').nth(2).unwrap())
    }
    let names = all.files(&mut root).unwrap();
    assert_eq!(names.iter().filter(|n| n.starts_with("pack/")).count(), 2);
    for name in names {
        let parts = if name.starts_with("pack/") { vec![format!("{name}.pack"), format!("{name}.idx")] } else { vec![name] };
        for name in parts {
            let mut bytes = std::fs::read(x.join(".git/objects").join(&name)).unwrap();
            assert!(good_name(&name) && whole(&name, &bytes), "{name}");
            let n = bytes.len();
            bytes[n / 2] ^= 1;
            assert!(!whole(&name, &bytes) && !whole(&name, &[]))
        }
    }
    assert!(!good_name("pack/../x") && !good_name("info/packs"))
}

#[test]
fn index() {
    let dir = repo();
    let x = dir.path().join("x");
    std::fs::create_dir_all(x.join("d")).unwrap();
    for name in ["a", "d/b", "d/c", "e"] {
        std::fs::write(x.join(name), name).unwrap()
    }
    git(&x, &["add", "."]);
    git(&x, &["commit", "-qm", "1"]);
    git(&x, &["checkout", "-qb", "o"]);
    std::fs::write(x.join("a"), "o").unwrap();
    git(&x, &["commit", "-qam", "2"]);
    git(&x, &["checkout", "-q", "main"]);
    std::fs::write(x.join("a"), "m").unwrap();
    git(&x, &["commit", "-qam", "3"]);
    git(&x, &["merge", "-q", "o"]);
    std::fs::write(x.join("new"), "n").unwrap();
    git(&x, &["add", "-N", "new"]);
    git(&x, &["update-index", "--skip-worktree", "d/b"]);
    git(&x, &["update-index", "--assume-unchanged", "d/c"]);
    let at = x.join(".git/index");
    for version in ["2", "3", "4"] {
        git(&x, &["update-index", "--index-version", version]);
        let bytes = std::fs::read(&at).unwrap();
        let read = read_index(&bytes).unwrap();
        let says = || git(&x, &["ls-files", "-s", "-v", "--debug"]);
        let before = says();
        assert_eq!(read.entries.len(), git(&x, &["ls-files", "-s"]).lines().count());
        assert!(read.entries.iter().any(|e| e.0.stage == 2));
        std::fs::write(&at, write_index(&read.entries)).unwrap();
        // git reads it as it read its own.
        assert_eq!(says(), before);
        assert_eq!(read_index(&std::fs::read(&at).unwrap()).unwrap().entries, read.entries);
        std::fs::write(&at, bytes).unwrap()
    }
    let mut bytes = std::fs::read(&at).unwrap();
    bytes[40] ^= 1;
    assert!(read_index(&bytes).is_err());
    for n in 0..bytes.len() {
        let _ = read_index(&bytes[..n]);
    }
}

#[test]
fn ignored() {
    let dir = repo();
    let x = dir.path().join("x");
    let lists = [("", "*.log\n!keep.log\n/top\nbuild/\na/**/z\n**/deep\nd/*.x\n# no\n\\#yes\nsp\\ \ntrail  \n[ab]1\n\\!bang\nfoo/**\n?q\n"), ("d", "!e.x\nonly\n/here\n*.log\n"), ("d/f", "!*.log\n")];
    for (at, text) in lists {
        std::fs::create_dir_all(x.join(at)).unwrap();
        std::fs::write(x.join(at).join(".gitignore"), text).unwrap()
    }
    std::fs::write(x.join(".git/info/exclude"), "excluded\n!top\n").unwrap();
    let mut mine = Ignored::new(b"excluded\n!top\n", cfg!(windows));
    for (at, text) in lists {
        mine.add(at.as_bytes(), text.as_bytes())
    }
    let names = ["x.log", "keep.log", "d/keep.log", "d/f/x.log", "top", "d/top", "build/x", "d/build/y", "build", "a/z", "a/b/z", "a/b/c/z", "b/a/z", "q/deep", "deep/x", "d/y.x", "d/e.x", "d/g/y.x", "#yes", "# no", "sp ",
        "trail", "a1", "c1", "!bang", "foo/a/b", "foo", "d/only", "d/f/only", "only", "d/here", "d/f/here", "xq", "excluded", "d/excluded", "TOP", "é.log", ".gitignore"];
    for name in names {
        let says = !git(&x, &["check-ignore", "--no-index", name]).is_empty();
        assert_eq!(mine.file(name.as_bytes()), says, "{name}")
    }
}

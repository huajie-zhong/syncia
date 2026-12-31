//! Names that are never synced. They hold what programs make again by themselves, or belong to one laptop only.
//! And the person's own list, `.synciaignore`. What git tracks is synced in spite of its name (`git/state.rs`).

const NAMES: &[&str] = &[
    "node_modules", "target", ".venv", "__pycache__", ".mypy_cache", ".pytest_cache", ".ruff_cache", ".tox", ".nox", ".gradle", ".next", ".turbo",
    ".parcel-cache", ".DS_Store", "Thumbs.db", "desktop.ini", ".syncia", ".stfolder", ".stversions",
    // Copying this file by file would mix two states of a repository. `git/` takes care of it.
    ".git",
];

/// The name of one file or folder.
pub fn ignored(name: &[u8]) -> bool {
    NAMES.iter().any(|n| n.as_bytes() == name) || name.starts_with(b"~$") || name.starts_with(b".syncthing.") || name.starts_with(b"~syncthing~") || name.ends_with(b".swp")
}
pub fn ignored_path(path: &[u8]) -> bool {
    path.split(|&b| b == b'/').any(ignored)
}

/// Changes of it are not even looked at. Git's own folder is watched, though not its objects.
pub fn unwatched(path: &[u8]) -> bool {
    let mut names = path.split(|&b| b == b'/');
    if names.by_ref().take_while(|n| *n != b".git").any(ignored) {
        return true;
    }
    match names.next() {
        Some(b"objects" | b"hooks" | b"lfs" | b"modules" | b"fsmonitor--daemon") => true,
        Some(b"worktrees") => names.nth(1) == Some(b"logs"),
        Some(b"logs") => path.ends_with(b"/logs/refs/stash") == false && !matches!(names.next(), None | Some(b"refs")),
        Some(_) => path.ends_with(b".lock"),
        None => false,
    }
}

/// The person's list, in the top folder, and synced like any other file.
pub const LIST: &[u8] = b".synciaignore";

/// One line of it, as in Syncthing: `*` and `?` stay inside one name, `**` does not, and `[a-z]` and `{a,b}` work as in a
/// shell. A leading `/` means the top folder, `!` that it is synced, `(?i)` that case does not matter, `//` a comment. The same on
/// both systems, or a file could wait for ever for the laptop that does not want it.
#[derive(Debug)]
struct Line {
    ignore: bool,
    any_case: bool,
    /// Alternatives.
    globs: Vec<Vec<char>>,
}
/// The first line that fits decides about a path. A folder's line is valid for all that is in it.
#[derive(Debug, Default)]
pub struct Rules {
    pub text: Vec<u8>,
    lines: Vec<Line>,
}
impl Rules {
    pub fn new(text: Vec<u8>) -> Self {
        let lines = String::from_utf8_lossy(&text).trim_start_matches('\u{feff}').lines().filter_map(line).collect();
        Rules { text, lines }
    }
    pub fn ignored(&self, path: &[u8]) -> bool {
        if self.lines.is_empty() {
            return false;
        }
        let path: Vec<char> = String::from_utf8_lossy(path).chars().collect();
        let small: Vec<char> = path.iter().flat_map(|c| c.to_lowercase()).collect();
        let fits = |l: &&Line| {
            let path = if l.any_case { &small } else { &path };
            let ends = path.iter().enumerate().filter(|x| *x.1 == '/').map(|x| x.0).chain([path.len()]);
            ends.into_iter().any(|end| l.globs.iter().any(|g| fits(g, &path[..end])))
        };
        self.lines.iter().find(fits).is_some_and(|l| l.ignore)
    }
    /// Nothing in this folder is synced.
    pub fn skipped(&self, dir: &[u8]) -> bool {
        self.lines.iter().all(|l| l.ignore) && self.ignored(dir)
    }
    /// Everything that `old` ignored is still ignored, as far as that is easy to say.
    pub fn only_adds_to(&self, old: &Rules) -> bool {
        old.lines.is_empty() || self.text.starts_with(&old.text) && old.text.ends_with(b"\n") && old.lines.iter().all(|l| l.ignore)
    }
}
fn line(text: &str) -> Option<Line> {
    let mut rest = text.trim();
    if rest.is_empty() || rest.starts_with("//") || rest.starts_with('#') {
        return None;
    }
    let mut line = Line { ignore: true, any_case: false, globs: vec![] };
    loop {
        if let Some(r) = rest.strip_prefix('!') {
            (rest, line.ignore) = (r, false)
        } else if let Some(r) = rest.strip_prefix("(?i)") {
            (rest, line.any_case) = (r, true)
        } else if let Some(r) = rest.strip_prefix("(?d)") {
            rest = r // for Syncthing: may be deleted with its folder
        } else {
            break;
        }
    }
    let rest = if line.any_case { rest.to_lowercase() } else { rest.into() };
    let rest = rest.trim_end_matches("/**").trim_end_matches('/');
    let (top, rest) = (rest.starts_with('/'), rest.trim_start_matches('/'));
    if rest.is_empty() {
        return None;
    }
    for one in alternatives(rest) {
        if !top {
            line.globs.push(format!("**/{one}").chars().collect())
        }
        line.globs.push(one.chars().collect())
    }
    Some(line)
}
/// `{a,b}c` is `ac` or `bc`.
fn alternatives(text: &str) -> Vec<String> {
    let Some((before, inner, after)) = text.find('{').and_then(|i| {
        let end = i + text[i..].find('}')?;
        Some((&text[..i], &text[i + 1..end], &text[end + 1..]))
    }) else {
        return vec![text.into()];
    };
    alternatives(after).iter().flat_map(|after| inner.split(',').map(move |one| format!("{before}{one}{after}"))).collect()
}
pub(crate) fn fits(glob: &[char], name: &[char]) -> bool {
    match glob {
        [] => name.is_empty(),
        ['*', '*', rest @ ..] => (0..=name.len()).any(|i| fits(rest, &name[i..])),
        ['*', rest @ ..] => (0..=name.len()).take_while(|&i| i == 0 || name[i - 1] != '/').any(|i| fits(rest, &name[i..])),
        ['?', rest @ ..] => name.first().is_some_and(|c| *c != '/') && fits(rest, &name[1..]),
        ['\\', c, rest @ ..] => name.first() == Some(c) && fits(rest, &name[1..]),
        ['[', rest @ ..] if rest.iter().skip(1).any(|c| *c == ']') => {
            let end = 1 + rest[1..].iter().position(|c| *c == ']').unwrap();
            let (not, set) = if matches!(rest[0], '^' | '!') { (true, &rest[1..end]) } else { (false, &rest[..end]) };
            let Some(&c) = name.first().filter(|c| **c != '/') else { return false };
            let (mut i, mut found) = (0, false);
            while i < set.len() {
                if i + 2 < set.len() && set[i + 1] == '-' {
                    found |= (set[i]..=set[i + 2]).contains(&c);
                    i += 3
                } else {
                    found |= set[i] == c;
                    i += 1
                }
            }
            found != not && fits(&rest[end + 1..], &name[1..])
        }
        [c, rest @ ..] => name.first() == Some(c) && fits(rest, &name[1..]),
    }
}

#[test]
fn list() {
    let rules = Rules::new("// a comment\n!/data/keep.txt\r\n/data\n*.log\nbuild/\n(?i)thumbs\n/a/**/z\nx{1,2}.[a-c]\n?.tmp\n[!q]q\n\n".into());
    for name in ["data", "data/x/y", "a.log", "d/e.log", "build/x", "d/build", "THUMBS/x", "a/b/c/z", "a/b/z/x", "d/x1.b", "x2.c", "a.tmp", "wq"] {
        assert!(rules.ignored(name.as_bytes()), "{name}")
    }
    for name in ["data/keep.txt", "d/data", "a.logs", "builds", "z", "x3.a", "x1.d", "ab.tmp", "qq", "/.tmp", ".synciaignore"] {
        assert!(!rules.ignored(name.as_bytes()), "{name}")
    }
    let old = Rules::new("a\n".into());
    assert!(Rules::new("a\nb\n".into()).only_adds_to(&old) && old.only_adds_to(&Rules::default()));
    assert!(!Rules::new("b\n".into()).only_adds_to(&old) && !Rules::new("a\n!a/b\nb".into()).only_adds_to(&Rules::new("a\n!a/c\n".into())))
}

#[test]
fn names() {
    for name in ["node_modules/a/b", "web/node_modules", "x/target/debug/x", "a/.git", ".git/index", "~$letter.docx", "a/.x.swp", ".syncthing.a.tmp", "a/~syncthing~b.tmp"] {
        assert!(ignored_path(name.as_bytes()), "{name}")
    }
    for name in ["target.rs", "a/targets/x", ".gitignore", "a/.github/x", "node_modules.md", "a~$b", "swp"] {
        assert!(!ignored_path(name.as_bytes()), "{name}")
    }
}

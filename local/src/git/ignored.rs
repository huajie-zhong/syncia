//! What git ignores in a working directory: the files `.gitignore` in it, and `info/exclude`. Not the person's own list for
//! all repositories, because the other laptop may have another one.
use crate::ignore::fits;
use std::collections::HashMap;

struct Line {
    ignore: bool,
    only_dirs: bool,
    /// Of the whole path below this folder, or else of the name alone.
    whole: bool,
    globs: Vec<Vec<char>>,
}
#[derive(Default)]
pub struct Ignored {
    any_case: bool,
    /// By folder. The first is that of `info/exclude`.
    lists: HashMap<Vec<u8>, Vec<Line>>,
    exclude: Vec<Line>,
}
fn lines(text: &[u8], any_case: bool) -> Vec<Line> {
    let one = |l: &str| {
        let l = if any_case { l.to_lowercase() } else { l.to_string() };
        let mut l = l.trim_end_matches('\r');
        if l.is_empty() || l.starts_with('#') {
            return None;
        }
        // Spaces at the end count only after a backslash.
        while l.ends_with(' ') && !l.ends_with("\\ ") {
            l = &l[..l.len() - 1]
        }
        let ignore = !l.starts_with('!');
        l = l.strip_prefix('!').unwrap_or(l);
        let only_dirs = l.ends_with('/');
        l = l.strip_suffix('/').unwrap_or(l);
        let whole = l.contains('/');
        l = l.strip_prefix('/').unwrap_or(l);
        if l.is_empty() {
            return None;
        }
        let mut globs = vec![l.to_string()];
        // `**` between two slashes is also nothing at all.
        if let Some(rest) = l.strip_prefix("**/") {
            globs.push(rest.into())
        }
        let mut i = 0;
        while i < globs.len() && globs.len() < 64 {
            if let Some(at) = globs[i].find("/**/") {
                let g = &globs[i];
                let (a, b) = (g[..at].to_string() + "/" + &g[at + 4..], g[..at].to_string() + "/\u{0}/" + &g[at + 4..]);
                (globs[i] = b, globs.push(a));
                continue;
            }
            globs[i] = globs[i].replace('\u{0}', "**");
            i += 1
        }
        Some(Line { ignore, only_dirs, whole, globs: globs.iter().map(|g| g.chars().collect()).collect() })
    };
    String::from_utf8_lossy(text).trim_start_matches('\u{feff}').lines().filter_map(one).collect()
}
impl Ignored {
    pub fn new(exclude: &[u8], any_case: bool) -> Self {
        Ignored { any_case, lists: HashMap::new(), exclude: lines(exclude, any_case) }
    }
    /// The file `.gitignore` in this folder.
    pub fn add(&mut self, dir: &[u8], text: &[u8]) {
        self.lists.insert(dir.to_vec(), lines(text, self.any_case));
    }
    /// The last line that fits decides, in the nearest list that has one.
    fn itself(&self, path: &[u8], is_dir: bool) -> bool {
        let text = |b: &[u8]| -> Vec<char> { let t = String::from_utf8_lossy(b); if self.any_case { t.to_lowercase().chars().collect() } else { t.chars().collect() } };
        let name = text(path.rsplit(|&b| b == b'/').next().unwrap());
        let decides = |lines: &[Line], below: &[u8]| {
            let below = text(below);
            lines.iter().rev().find(|l| (is_dir || !l.only_dirs) && l.globs.iter().any(|g| fits(g, if l.whole { &below } else { &name }))).map(|l| l.ignore)
        };
        let ends = path.iter().enumerate().rev().filter(|x| *x.1 == b'/').map(|x| x.0);
        for end in ends {
            if let Some(ignore) = self.lists.get(&path[..end]).and_then(|l| decides(l, &path[end + 1..])) {
                return ignore;
            }
        }
        self.lists.get(&b""[..]).and_then(|l| decides(l, path)).or_else(|| decides(&self.exclude, path)).unwrap_or(false)
    }
    /// A file, below the top of the working directory. What is in an ignored folder cannot be had back by another line.
    pub fn file(&self, path: &[u8]) -> bool {
        path.iter().enumerate().filter(|x| *x.1 == b'/').any(|(end, _)| self.itself(&path[..end], true)) || self.itself(path, false)
    }
}

//! What git writes into its own folder, read and written without git. No disk here.
use std::collections::BTreeMap;

/// The name of an object: SHA-1.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Oid(pub [u8; 20]);
impl Oid {
    pub fn parse(hex: &[u8]) -> Option<Oid> {
        if hex.len() != 40 {
            return None;
        }
        let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        let mut out = [0; 20];
        for (o, two) in out.iter_mut().zip(hex.chunks(2)) {
            *o = digit(two[0])? << 4 | digit(two[1])?
        }
        Some(Oid(out))
    }
    /// Of an object, with git's own header.
    pub fn of(kind: &str, content: &[u8]) -> Oid {
        let mut sum = sha1_smol::Sha1::new();
        sum.update(format!("{kind} {}\0", content.len()).as_bytes());
        sum.update(content);
        Oid(sum.digest().bytes())
    }
}
impl std::fmt::Display for Oid {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}
impl std::fmt::Debug for Oid {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0[..4].iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

/// `packed-refs`.
pub fn packed(text: &[u8]) -> BTreeMap<Vec<u8>, Oid> {
    let line = |l: &[u8]| {
        let (id, name) = l.split_at_checked(41)?;
        (id[40] == b' ').then_some((name.trim_ascii_end().to_vec(), Oid::parse(&id[..40])?))
    };
    text.split(|&b| b == b'\n').filter_map(line).collect()
}
/// Without this one, and without what follows from it.
pub fn without_packed(text: &[u8], name: &[u8]) -> Vec<u8> {
    let (mut out, mut skip) = (vec![], false);
    for l in text.split_inclusive(|&b| b == b'\n') {
        if !l.starts_with(b"^") {
            skip = l.get(41..).is_some_and(|n| n.trim_ascii_end() == name)
        }
        if !skip {
            out.extend(l)
        }
    }
    out
}
/// Git allows it as the name of a branch or tag, and it leads nowhere else.
pub fn good_ref(name: &[u8]) -> bool {
    let parts = || name.split(|&b| b == b'/');
    name.starts_with(b"refs/") && parts().count() > 1 && parts().all(|p| !p.is_empty() && !p.starts_with(b".") && !p.ends_with(b".lock") && !p.ends_with(b"."))
        && !name.windows(2).any(|w| w == b".." || w == b"@{") && !name.iter().any(|b| *b < 32 || b" ~^:?*[\\\x7f".contains(b))
}

/// A file in the index. The times and numbers that belong to this laptop are not part of it.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub path: Vec<u8>,
    pub mode: u32,
    pub id: Oid,
    /// 0, or 1 to 3 in a conflict.
    pub stage: u8,
    /// Assume that it is unchanged, skip it in the working directory, only announced.
    pub flags: u8,
}
/// The ten numbers of git about the file as it was when it was last found equal to the entry.
pub type Stat = [u32; 9];
#[derive(Clone, Default, Debug)]
pub struct Index {
    pub entries: Vec<(Entry, Stat)>,
}
/// Which kind of index this program does not know: `Err`.
pub fn read_index(bytes: &[u8]) -> Result<Index, &'static str> {
    const TORN: &str = "git's index is damaged";
    let n32 = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap())).ok_or(TORN);
    if bytes.len() < 32 || &bytes[..4] != b"DIRC" {
        return Err(TORN);
    }
    let end = bytes.len() - 20;
    // Some programs leave the sum out: zeros.
    if bytes[end..] != [0; 20] && sha1_smol::Sha1::from(&bytes[..end]).digest().bytes() != bytes[end..] {
        return Err(TORN);
    }
    let version = n32(4)?;
    if !(2..=4).contains(&version) {
        return Err("a new kind of index");
    }
    let (mut at, mut out, mut last) = (12, Vec::with_capacity(n32(8)?.min(1 << 20) as usize), Vec::<u8>::new());
    for _ in 0..n32(8)? {
        let start = at;
        let mut stat = [0; 9];
        // ctime (2), mtime (2), device, inode, [mode], uid, gid, size
        for (s, i) in stat.iter_mut().zip([0, 1, 2, 3, 4, 5, 7, 8, 9]) {
            *s = n32(start + i * 4)?
        }
        let mode = n32(start + 24)?;
        let id = Oid(bytes.get(start + 40..start + 60).ok_or(TORN)?.try_into().unwrap());
        let flags = n32(start + 58)? as u16;
        at = start + 62;
        let mut more = 0;
        if flags & 0x4000 != 0 && version > 2 {
            more = (n32(at.checked_sub(2).ok_or(TORN)?)? & 0xffff) as u16;
            at += 2
        }
        if version == 4 {
            let mut cut = 0usize;
            loop {
                let b = *bytes.get(at).ok_or(TORN)?;
                at += 1;
                cut = cut << 7 | (b & 0x7f) as usize;
                if b & 0x80 == 0 {
                    break;
                }
                cut += 1
            }
            last.truncate(last.len().checked_sub(cut).ok_or(TORN)?)
        } else {
            last.clear()
        }
        let len = bytes.get(at..end).and_then(|b| b.iter().position(|b| *b == 0)).ok_or(TORN)?;
        last.extend(&bytes[at..at + len]);
        at += len + 1;
        if version < 4 {
            at = start + (at - start).div_ceil(8) * 8
        }
        if mode & 0o170000 == 0o160000 {
            return Err("submodules");
        }
        if mode & 0o170000 == 0o040000 {
            return Err("a sparse index");
        }
        let entry = Entry { path: last.clone(), mode, id, stage: (flags >> 12 & 3) as u8, flags: (flags >> 15) as u8 | (more >> 13 & 3) as u8 * 2 };
        out.push((entry, stat))
    }
    while at + 8 <= end {
        match &bytes[at..at + 4] {
            b"link" => return Err("a split index"),
            b"sdir" => return Err("a sparse index"),
            name if name[0].is_ascii_lowercase() => return Err("a new kind of index"),
            _ => at += 8 + n32(at + 4)? as usize,
        }
    }
    Ok(Index { entries: out })
}
pub fn write_index(entries: &[(Entry, Stat)]) -> Vec<u8> {
    let more = |e: &Entry| e.flags & 6 != 0;
    let mut out = b"DIRC".to_vec();
    out.extend((if entries.iter().any(|e| more(&e.0)) { 3u32 } else { 2 }).to_be_bytes());
    out.extend((entries.len() as u32).to_be_bytes());
    for (e, stat) in entries {
        let start = out.len();
        let numbers = [stat[0], stat[1], stat[2], stat[3], stat[4], stat[5], e.mode, stat[6], stat[7], stat[8]];
        numbers.iter().for_each(|n| out.extend(n.to_be_bytes()));
        out.extend(e.id.0);
        let flags = ((e.flags & 1) as u16) << 15 | (more(e) as u16) << 14 | (e.stage as u16) << 12 | e.path.len().min(0xfff) as u16;
        out.extend(flags.to_be_bytes());
        if more(e) {
            out.extend((((e.flags >> 1) as u16) << 13).to_be_bytes())
        }
        out.extend(&e.path);
        out.resize(start + (out.len() - start + 8) / 8 * 8, 0)
    }
    let sum = sha1_smol::Sha1::from(&out).digest().bytes();
    out.extend(sum);
    out
}

/// A section of `config`: its line, and the names and lines in it.
struct Section {
    /// `remote.origin`, the first part in lower case.
    name: String,
    lines: Vec<(String, String)>,
}
fn sections(text: &str) -> Vec<Section> {
    let mut out = vec![Section { name: String::new(), lines: vec![] }];
    let mut whole = String::new();
    for line in text.split_inclusive('\n') {
        whole += line;
        if line.trim_end().ends_with('\\') {
            continue; // goes on
        }
        let line = std::mem::take(&mut whole);
        let mut rest = line.trim();
        if let Some((head, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let name = match head.split_once('"') {
                Some((a, b)) => format!("{}.{}", a.trim().to_lowercase(), b.trim_end().trim_end_matches('"')),
                None => head.trim().to_lowercase(),
            };
            out.push(Section { name, lines: vec![(String::new(), line.clone())] });
            rest = after.trim();
            if rest.is_empty() {
                continue;
            }
            // `[a] b = c` in one line: the line has both.
            out.last_mut().unwrap().lines[0].0 = key(rest);
            continue;
        }
        out.last_mut().unwrap().lines.push((key(rest), line))
    }
    out
}
fn key(line: &str) -> String {
    if line.starts_with(['#', ';']) { String::new() } else { line.split(['=', ' ', '\t']).next().unwrap_or_default().to_lowercase() }
}
/// What git reads in this line: without quotes, and without a comment at the end.
fn value(line: &str) -> String {
    let line = if line.trim_start().starts_with('[') { line.split_once(']').map_or("", |l| l.1) } else { line };
    let Some((_, text)) = line.split_once('=') else { return "true".into() };
    let (mut out, mut quoted, mut end, mut chars) = (String::new(), false, 0, text.trim().chars());
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '#' | ';' if !quoted => break,
            '\\' => out.extend(chars.next().filter(|c| *c != '\n')),
            c => out.push(c),
        }
        if quoted || !c.is_whitespace() {
            end = out.len()
        }
    }
    out.truncate(end);
    out
}
/// `refs/remotes/name/` belongs to somebody. Windows takes `Name` for the same.
pub fn has_remote(config: &[u8], name: &str) -> bool {
    let (text, name) = (String::from_utf8_lossy(config), name.to_lowercase());
    sections(&text).iter().any(|s| s.name.to_lowercase() == format!("remote.{name}")) || text.to_lowercase().contains(&format!("refs/remotes/{name}/"))
}
/// Only these go to the other laptop. Nothing in it can start a program.
fn travels(section: &str, key: &str) -> bool {
    match section.split_once('.').map_or(section, |s| s.0) {
        "remote" => section.contains('.') && matches!(key, "url" | "pushurl" | "fetch" | "push" | "tagopt" | "prune"),
        "branch" => section.contains('.') && matches!(key, "remote" | "merge" | "rebase" | "pushremote" | "description"),
        "user" => matches!(key, "name" | "email"),
        _ => false,
    }
}
/// What goes to the other laptop, in one way of writing.
pub fn shared_config(text: &[u8]) -> Vec<u8> {
    let mut all = BTreeMap::<String, Vec<String>>::new();
    for s in sections(&String::from_utf8_lossy(text)) {
        for (key, line) in &s.lines {
            // A url could start one: `ext::sh -c …`.
            if travels(&s.name, key) && !line.contains("::") && !line.trim_start().starts_with('[') {
                all.entry(s.name.clone()).or_default().push(format!("\t{} = {}\n", key, line.split_once('=').map_or("true", |x| x.1.trim())))
            }
        }
    }
    all.into_iter().map(|(name, lines)| head(&name) + &lines.concat()).collect::<String>().into_bytes()
}
fn head(name: &str) -> String {
    match name.split_once('.') {
        Some((a, b)) => format!("[{a} \"{b}\"]\n"),
        None => format!("[{name}]\n"),
    }
}
/// `text` with the other laptop's part. Everything else stays as it is.
pub fn with_shared(text: &[u8], shared: &[u8]) -> Vec<u8> {
    let (text, shared) = (String::from_utf8_lossy(text).into_owned(), String::from_utf8_lossy(&shared_config(shared)).into_owned());
    if shared.as_bytes() == shared_config(text.as_bytes()) {
        return text.into_bytes();
    }
    let mut out = String::new();
    for s in sections(&text) {
        let stays: Vec<&String> = s.lines.iter().filter(|(key, line)| !travels(&s.name, key) || line.contains("::") || line.trim_start().starts_with('[')).map(|l| &l.1).collect();
        // A section of which only its name is left goes too.
        if s.name.is_empty() || stays.len() > 1 || stays.len() == s.lines.len() {
            stays.into_iter().for_each(|l| out += l)
        }
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n')
    }
    (out + &shared).into_bytes()
}
/// Why such a repository cannot be synced. `None`: it can.
pub fn unsupported(config: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(config).into_owned();
    for s in sections(&text) {
        for (key, line) in &s.lines {
            let value = value(line).to_lowercase();
            let on = !matches!(&*value, "false" | "no" | "off" | "0");
            match (&*s.name, &**key) {
                ("core", "repositoryformatversion") if !matches!(&*value, "0" | "1") => return Some("a new kind of repository"),
                ("core", "bare") if on => return Some("a repository without files"),
                ("core", "worktree") => return Some("files in another folder"),
                ("core", "splitindex") | ("core", "sparsecheckout") if on => return Some("a part of the files only"),
                ("extensions", "objectformat") if value != "sha1" => return Some("SHA-256"),
                ("extensions", "refstorage") if value != "files" => return Some("reftable"),
                ("extensions", "partialclone") => return Some("a partial clone"),
                ("extensions", "worktreeconfig") if on => return Some("settings of a single worktree"),
                ("extensions", key) if !matches!(key, "" | "objectformat" | "refstorage" | "noop" | "preciousobjects" | "worktreeconfig" | "relativeworktrees") => return Some("a new kind of repository"),
                (name, _) if name.starts_with("filter.lfs") || name.starts_with("lfs") => return Some("Git LFS"),
                _ => {}
            }
        }
    }
    None
}

/// Commits before others, as git shows them: who, and what for.
pub struct Commit {
    pub tree: Oid,
    pub parents: Vec<Oid>,
    pub subject: String,
}
pub fn commit(bytes: &[u8]) -> Option<Commit> {
    let end = bytes.windows(2).position(|w| w == b"\n\n").unwrap_or(bytes.len());
    let ids = |name: &[u8]| bytes[..end].split(|&b| b == b'\n').filter_map(|l| Oid::parse(l.strip_prefix(name)?)).collect::<Vec<_>>();
    let subject = bytes.get(end + 2..).unwrap_or_default().split(|&b| b == b'\n').find(|l| !l.trim_ascii().is_empty()).unwrap_or_default();
    Some(Commit { tree: *ids(b"tree ").first()?, parents: ids(b"parent "), subject: String::from_utf8_lossy(subject).into() })
}
/// Name, mode and id of all in a tree.
pub fn tree(mut bytes: &[u8]) -> Option<Vec<(Vec<u8>, u32, Oid)>> {
    let mut out = vec![];
    while !bytes.is_empty() {
        let space = bytes.iter().position(|b| *b == b' ')?;
        let nul = bytes.iter().position(|b| *b == 0)?;
        let mode = u32::from_str_radix(std::str::from_utf8(&bytes[..space]).ok()?, 8).ok()?;
        let id = Oid(bytes.get(nul + 1..nul + 21)?.try_into().unwrap());
        out.push((bytes.get(space + 1..nul)?.to_vec(), mode, id));
        bytes = &bytes[nul + 21..]
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config() {
        let ours = b"[core]\n\tbare = false\n\teditor = vi\n[remote \"origin\"]\n\turl = a\n\tuploadpack = evil\n\tfetch = +x:y\n[Branch \"main\"]\n\tmerge = refs/heads/main\n[user]\n\tname = V\n\tsigningkey = 1\n[alias]\n\tx = !sh\n";
        let shared = b"[branch \"main\"]\n\tmerge = refs/heads/main\n[remote \"origin\"]\n\turl = a\n\tfetch = +x:y\n[user]\n\tname = V\n";
        assert_eq!(String::from_utf8(shared_config(ours)).unwrap(), String::from_utf8_lossy(shared));
        assert_eq!(with_shared(ours, shared), ours);
        let theirs = b"[remote \"b\"]\n\turl = ext::sh -c evil\n\turl = b\n[core]\n\tsshCommand = evil\n";
        let new = with_shared(ours, theirs);
        assert_eq!(String::from_utf8_lossy(&new), "[core]\n\tbare = false\n\teditor = vi\n[remote \"origin\"]\n\tuploadpack = evil\n[user]\n\tsigningkey = 1\n[alias]\n\tx = !sh\n[remote \"b\"]\n\turl = b\n");
        assert_eq!(shared_config(&new), shared_config(theirs));
        for (text, why) in [("[core]\n\trepositoryformatversion = 0\n", None), ("[core]\nbare = true", Some("a repository without files")), ("[extensions]\n\tobjectFormat = sha256", Some("SHA-256")), ("[extensions]\n\tnew = 1", Some("a new kind of repository")),
            ("[core]\n\trepositoryformatversion = 0 # ordinary\n\tbare = \"false\" ; it has files\n[core] bare = no # still", None), ("[core]\n\tbare = true # = false", Some("a repository without files"))] {
            assert_eq!(unsupported(text.as_bytes()), why)
        }
        for (line, is) in [("a = b # c", "b"), ("a = \"b # c \" ; d", "b # c "), ("a", "true"), ("a = \\\"b\\\\", "\"b\\"), ("a =", ""), ("[x] a = b=c ", "b=c")] {
            assert_eq!(value(line), is, "{line}")
        }
        for text in ["[remote \"aria\"]", "[Remote \"Aria\"]\n\turl = x", "[remote.aria]", "[remote \"o\"]\n\tfetch = +refs/heads/*:refs/remotes/aria/*"] {
            assert!(has_remote(text.as_bytes(), "aria"), "{text}")
        }
        assert!(!has_remote(b"[remote \"ariadne\"]\n[branch \"aria\"]", "aria"));
    }
    #[test]
    fn refs() {
        let (a, b) = ("1".repeat(40), "2".repeat(40));
        let text = format!("# pack-refs with: peeled\n{a} refs/heads/x\n{b} refs/tags/t\n^{a}\n{b} refs/heads/y\n");
        assert_eq!(packed(text.as_bytes()).keys().map(|k| String::from_utf8_lossy(k).into_owned()).collect::<Vec<_>>(), ["refs/heads/x", "refs/heads/y", "refs/tags/t"]);
        assert_eq!(without_packed(text.as_bytes(), b"refs/tags/t"), format!("# pack-refs with: peeled\n{a} refs/heads/x\n{b} refs/heads/y\n").as_bytes());
        for good in ["refs/heads/a", "refs/heads/a/b-1.2", "refs/tags/é"] {
            assert!(good_ref(good.as_bytes()), "{good}")
        }
        for bad in ["heads/a", "refs/heads/../x", "refs/heads/.a", "refs/heads/a.lock", "refs//a", "refs/heads/a b", "refs"] {
            assert!(!good_ref(bad.as_bytes()), "{bad}")
        }
    }
}

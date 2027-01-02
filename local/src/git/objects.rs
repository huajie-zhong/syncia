//! The objects of a repository: which are here, and what is in them.
use super::format::{commit, tree, Oid};
use crate::{files::{Open, Tree}, Result};
use std::{collections::{HashMap, HashSet}, io::Read};

/// An object this large is not looked into: no commit or folder is.
const MOST: usize = 64 << 20;

struct Pack {
    idx: Vec<u8>,
    count: usize,
}
impl Pack {
    fn new(idx: Vec<u8>) -> Option<Pack> {
        if idx.get(..8)? != b"\xfftOc\0\0\0\x02" {
            return None;
        }
        let count = u32::from_be_bytes(idx.get(8 + 255 * 4..8 + 256 * 4)?.try_into().ok()?) as usize;
        (idx.len() >= 1032 + count * 28 + 40).then_some(Pack { idx, count })
    }
    fn n32(&self, at: usize) -> usize {
        self.idx.get(at..at + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap()) as usize)
    }
    fn id(&self, i: usize) -> &[u8] {
        &self.idx[1032 + i * 20..][..20]
    }
    fn ids(&self) -> impl Iterator<Item = Oid> + '_ {
        (0..self.count).map(|i| Oid(self.id(i).try_into().unwrap()))
    }
    fn find(&self, id: &Oid) -> Option<u64> {
        let first = id.0[0] as usize;
        let (mut a, mut b) = (if first == 0 { 0 } else { self.n32(8 + (first - 1) * 4) }, self.n32(8 + first * 4).min(self.count));
        while a < b {
            let m = (a + b) / 2;
            match self.id(m).cmp(&id.0[..]) {
                std::cmp::Ordering::Less => a = m + 1,
                std::cmp::Ordering::Greater => b = m,
                std::cmp::Ordering::Equal => {
                    let at = self.n32(1032 + self.count * 24 + m * 4);
                    if at >> 31 == 0 {
                        return Some(at as u64);
                    }
                    let far = 1032 + self.count * 28 + (at & 0x7fff_ffff) * 8;
                    return self.idx.get(far..far + 8).map(|b| u64::from_be_bytes(b.try_into().unwrap()));
                }
            }
        }
        None
    }
}

/// Of one repository, for as long as somebody looks into it. A pack that git removes meanwhile only makes an object
/// look missing.
#[derive(Default)]
pub struct Objects {
    /// `X/.git/objects/`
    top: Vec<u8>,
    packs: HashMap<Vec<u8>, Pack>,
}
type Object = (&'static str, Vec<u8>);
const KINDS: [&str; 5] = ["", "commit", "tree", "blob", "tag"];

impl Objects {
    pub fn new(root: &mut Tree, git: &[u8]) -> Result<Objects> {
        let mut new = Objects { top: [git, b"/objects/"].concat(), packs: HashMap::new() };
        new.look_again(root)?;
        Ok(new)
    }
    /// Which packs are there now.
    pub fn look_again(&mut self, root: &mut Tree) -> Result<()> {
        let mut now = HashSet::new();
        for path in root.list(&[&self.top[..], b"pack"].concat(), |_| true)? {
            let Some(name) = path.strip_suffix(b".idx") else { continue };
            now.insert(name.to_vec());
            // A power cut can leave an empty pack beside its index.
            if root.stat(&[name, b".pack"].concat())?.is_none_or(|s| s.size == 0) {
                self.packs.remove(name);
                continue;
            }
            if self.packs.contains_key(name) {
                continue;
            }
            if let Some(pack) = readable(root, &path)?.map(|f| f.read()).transpose()?.and_then(Pack::new) {
                self.packs.insert(name.to_vec(), pack);
            }
        }
        self.packs.retain(|name, _| now.contains(name));
        Ok(())
    }
    fn loose(&self, id: &Oid) -> Vec<u8> {
        let hex = id.to_string();
        [&self.top[..], hex[..2].as_bytes(), b"/", hex[2..].as_bytes()].concat()
    }
    /// A power cut can leave an empty one, which counts as nothing.
    pub fn has(&self, root: &mut Tree, id: &Oid) -> Result<bool> {
        Ok(self.packs.values().any(|p| p.find(id).is_some()) || root.stat(&self.loose(id))?.is_some_and(|s| s.size > 0))
    }
    /// One whose name begins like this, as git shortens them.
    pub fn has_short(&self, root: &mut Tree, hex: &str) -> Result<bool> {
        let packed = |p: &Pack| {
            let (mut a, mut b) = (0, p.count);
            while a < b {
                let m = (a + b) / 2;
                if Oid(p.id(m).try_into().unwrap()).to_string().as_str() < hex { a = m + 1 } else { b = m }
            }
            a < p.count && Oid(p.id(a).try_into().unwrap()).to_string().starts_with(hex)
        };
        if self.packs.values().any(packed) {
            return Ok(true);
        }
        for path in root.list(&[&self.top[..], hex[..2].as_bytes()].concat(), |_| true)? {
            if path[self.top.len() + 3..].starts_with(hex[2..].as_bytes()) && root.stat(&path)?.is_some_and(|s| s.size > 0) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// The files that hold objects, below `objects/`: single ones, and packs without their ending.
    pub fn files(&self, root: &mut Tree) -> Result<Vec<String>> {
        let mut out: Vec<String> = self.packs.keys().filter_map(|p| String::from_utf8(p[self.top.len()..].to_vec()).ok()).collect();
        for path in root.list(&self.top[..self.top.len() - 1], |dir| dir.len() != self.top.len() + 2)? {
            let name = &path[self.top.len()..];
            if name.len() == 41 && loose_name(name).is_some() {
                out.push(String::from_utf8_lossy(name).into())
            }
        }
        out.sort();
        Ok(out)
    }
    /// Something in this index is not here.
    pub fn news(&self, root: &mut Tree, idx: Vec<u8>) -> Result<bool> {
        let Some(pack) = Pack::new(idx) else { return Ok(false) };
        for id in pack.ids() {
            if !self.has(root, &id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `None`: it is not here, or damaged.
    pub fn get(&self, root: &mut Tree, id: &Oid) -> Result<Option<Object>> {
        for (name, pack) in &self.packs {
            if let Some(at) = pack.find(id) {
                if let Some(file) = readable(root, &[&name[..], b".pack"].concat())? {
                    if let Some(found) = self.packed(root, pack, &file, at, 0)? {
                        return Ok(Some(found));
                    }
                }
            }
        }
        let Some(file) = readable(root, &self.loose(id))? else { return Ok(None) };
        Ok(open_loose(&file.read()?))
    }
    fn packed(&self, root: &mut Tree, pack: &Pack, file: &Open, at: u64, depth: u32) -> Result<Option<Object>> {
        let head = file.part(at, 64)?;
        let Some(&first) = head.first() else { return Ok(None) };
        let (kind, mut size, mut i, mut shift) = (first >> 4 & 7, (first & 15) as usize, 1, 4);
        let mut more = first & 0x80 != 0;
        while let (true, Some(&b)) = (more, head.get(i)) {
            size |= ((b & 0x7f) as usize) << shift;
            (shift, i, more) = (shift + 7, i + 1, b & 0x80 != 0)
        }
        if size > MOST || depth > 4096 || shift > 60 {
            return Ok(None);
        }
        let base = match kind {
            1..=4 => return Ok(inflate(file, at + i as u64, size)?.map(|b| (KINDS[kind as usize], b))),
            6 => {
                let Some(&b) = head.get(i) else { return Ok(None) };
                let (mut back, mut more) = ((b & 0x7f) as u64, b & 0x80 != 0);
                i += 1;
                while let (true, Some(&b)) = (more, head.get(i)) {
                    back = (back + 1) << 7 | (b & 0x7f) as u64;
                    (i, more) = (i + 1, b & 0x80 != 0)
                }
                match at.checked_sub(back).filter(|_| back > 0) {
                    Some(at) => self.packed(root, pack, file, at, depth + 1)?,
                    None => None,
                }
            }
            7 => {
                let Some(id) = head.get(i..i + 20).map(|b| Oid(b.try_into().unwrap())) else { return Ok(None) };
                i += 20;
                match pack.find(&id) {
                    Some(at) => self.packed(root, pack, file, at, depth + 1)?,
                    None => None,
                }
            }
            _ => None,
        };
        let (Some((kind, base)), Some(delta)) = (base, inflate(file, at + i as u64, size)?) else { return Ok(None) };
        Ok(apply(&base, &delta).map(|b| (kind, b)))
    }

    pub fn commit(&self, root: &mut Tree, id: &Oid) -> Result<Option<super::format::Commit>> {
        Ok(self.get(root, id)?.filter(|o| o.0 == "commit").and_then(|o| commit(&o.1)))
    }
    /// `new` is `old`, or was made on top of it. Not if a commit in between is missing.
    pub fn contains(&self, root: &mut Tree, new: &Oid, old: &Oid) -> Result<bool> {
        let (mut left, mut seen) = (std::collections::VecDeque::from([*new]), HashSet::from([*new]));
        while let Some(id) = left.pop_front() {
            if id == *old {
                return Ok(true);
            }
            for p in self.commit(root, &id)?.map_or(vec![], |c| c.parents) {
                if seen.insert(p) {
                    left.push_back(p)
                }
            }
        }
        Ok(false)
    }
    /// Every file of a commit: path, mode, id. `None`: something of it is missing.
    pub fn files_of(&self, root: &mut Tree, id: &Oid) -> Result<Option<HashMap<Vec<u8>, (u32, Oid)>>> {
        let Some(top) = self.commit(root, id)? else { return Ok(None) };
        let (mut left, mut out) = (vec![(vec![], top.tree)], HashMap::new());
        while let Some((at, id)) = left.pop() {
            let Some(all) = self.get(root, &id)?.filter(|o| o.0 == "tree").and_then(|o| tree(&o.1)) else { return Ok(None) };
            for (name, mode, id) in all {
                let path = if at.is_empty() { name } else { [&at[..], b"/", &name].concat() };
                if mode == 0o040000 {
                    left.push((path, id))
                } else {
                    out.insert(path, (mode, id));
                }
            }
        }
        Ok(Some(out))
    }
}

/// `ab/cdef…`
pub fn loose_name(name: &[u8]) -> Option<Oid> {
    (name.len() == 41 && name[2] == b'/').then(|| Oid::parse(&[&name[..2], &name[3..]].concat())).flatten()
}
/// Below `objects/`: a name that git would use, and nothing else.
pub fn good_name(name: &str) -> bool {
    let pack = name.strip_prefix("pack/pack-").and_then(|n| n.strip_suffix(".pack").or(n.strip_suffix(".idx")));
    loose_name(name.as_bytes()).is_some() || pack.is_some_and(|n| n.len() == 40 && Oid::parse(n.as_bytes()).is_some())
}
/// A file with objects is whole: a power cut can leave an empty one.
pub fn whole(name: &str, bytes: &[u8]) -> bool {
    match loose_name(name.as_bytes()) {
        Some(id) => named_right(id, bytes),
        None => bytes.len() > 32 && sha1_smol::Sha1::from(&bytes[..bytes.len() - 20]).digest().bytes() == bytes[bytes.len() - 20..],
    }
}
/// What is packed in a single object has this name. It may be much larger than the memory.
fn named_right(id: Oid, packed: impl Read) -> bool {
    let (mut z, mut sum, mut part) = (flate2::read::ZlibDecoder::new(packed), sha1_smol::Sha1::new(), vec![0; 1 << 16]);
    loop {
        match z.read(&mut part) {
            Ok(0) => return sum.digest().bytes() == id.0,
            Ok(n) => sum.update(&part[..n]),
            Err(_) => return false,
        }
    }
}
struct Parts<'a> {
    file: &'a Open,
    at: u64,
}
impl Read for Parts<'_> {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        let part = self.file.part(self.at, to.len())?;
        to[..part.len()].copy_from_slice(&part);
        self.at += part.len() as u64;
        Ok(part.len())
    }
}
/// The same for one that may be larger than the memory.
pub fn whole_file(name: &str, file: &Open) -> Result<bool> {
    let size = file.sig()?.size;
    if let Some(id) = loose_name(name.as_bytes()) {
        return Ok(named_right(id, Parts { file, at: 0 }));
    }
    if size < 32 {
        return Ok(false);
    }
    let (mut sum, mut at) = (sha1_smol::Sha1::new(), 0);
    while at < size - 20 {
        let part = file.part(at, (size - 20 - at).min(1 << 20) as usize)?;
        if part.is_empty() {
            return Ok(false);
        }
        sum.update(&part);
        at += part.len() as u64
    }
    Ok(file.part(at, 21)? == sum.digest().bytes())
}
/// What a loose object is, and the commits that it needs.
pub fn needs(file: &Open) -> Result<(u8, Vec<Oid>)> {
    let mut start = [0; 8];
    let n = flate2::read::ZlibDecoder::new(&file.part(0, 512)?[..]).read(&mut start).unwrap_or(0);
    Ok(match &start[..n] {
        [b'b', ..] => (0, vec![]),
        [b't', b'r', ..] => (1, vec![]),
        [b'c', ..] => (2, open_loose(&file.read()?).and_then(|o| super::format::commit(&o.1)).map_or(vec![], |c| c.parents)),
        _ => (3, vec![]),
    })
}
fn readable(root: &mut Tree, path: &[u8]) -> Result<Option<Open>> {
    match root.read(path) {
        Err(e) if e.one_file => Ok(None),
        r => r,
    }
}
fn open_all(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut all = vec![];
    flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut all).ok()?;
    Some(all)
}
fn open_loose(bytes: &[u8]) -> Option<Object> {
    let all = open_all(bytes)?;
    let end = all.iter().position(|b| *b == 0)?;
    let kind = KINDS[1..].iter().find(|k| all.starts_with(k.as_bytes()) && all.get(k.len()) == Some(&b' '))?;
    Some((kind, all[end + 1..].to_vec()))
}
/// `size` bytes, from here on in the file.
fn inflate(file: &Open, mut at: u64, size: usize) -> Result<Option<Vec<u8>>> {
    let mut out = Vec::with_capacity(size);
    let mut z = flate2::Decompress::new(true);
    loop {
        let part = file.part(at, (size / 2).clamp(512, 1 << 20))?;
        let (from, before) = (z.total_in(), out.len());
        // One byte more, or it could not say that it has ended.
        out.reserve(size + 1 - out.len());
        let done = z.decompress_vec(&part, &mut out, flate2::FlushDecompress::None);
        at += z.total_in() - from;
        match done {
            Ok(flate2::Status::StreamEnd) => return Ok((out.len() == size).then_some(out)),
            Ok(_) if !part.is_empty() && out.len() <= size && (z.total_in() > from || out.len() > before) => {}
            _ => return Ok(None),
        }
    }
}
fn apply(base: &[u8], delta: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = delta.iter().copied();
    let mut size = || {
        let (mut n, mut shift) = (0usize, 0);
        loop {
            let b = bytes.next()?;
            n |= ((b & 0x7f) as usize).checked_shl(shift)?;
            shift += 7;
            if b & 0x80 == 0 {
                return Some(n);
            }
        }
    };
    let (from, to) = (size()?, size()?);
    if from != base.len() || to > MOST {
        return None;
    }
    let mut out = Vec::with_capacity(to);
    while let Some(b) = bytes.next() {
        if b & 0x80 == 0 {
            let n = out.len() + b as usize;
            out.extend(bytes.by_ref().take(b as usize));
            if b == 0 || out.len() != n {
                return None;
            }
            continue;
        }
        let mut n = [0usize; 2];
        for i in 0..7 {
            if b >> i & 1 == 1 {
                let (which, shift) = if i < 4 { (0, i) } else { (1, i - 4) };
                n[which] |= (bytes.next()? as usize) << (shift * 8)
            }
        }
        let [at, len] = n;
        out.extend(base.get(at..at + if len == 0 { 0x10000 } else { len })?)
    }
    (out.len() == to).then_some(out)
}

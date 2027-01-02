//! Large files. A batch only names them. A laptop that lacks one takes it out of the batch, so that nothing else waits,
//! and fetches it in blocks: only those that differ from its own version of the file, or that did not arrive before the
//! connection was lost. The other laptop offers the file again in the next round, and then it is here.
//! A file that is here under another name is copied instead.
use crate::{files::{Body, Kind, Renamed, Tree}, os::fs::{self, File}, place::Place, Error, Result};
use std::{
    collections::HashMap,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path as FsPath,
    time::Duration,
};
use syncia_core::{Body as _, Hash, Msg, Pack, Path, Seen};

pub const BLOCK: usize = 256 << 10;
/// Copying more than this for one batch would keep the other laptop waiting for too long.
const COPIED: u64 = 1 << 30;
const KEPT: Duration = Duration::from_secs(7 * 86_400);

#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Want {
    pub path: Path,
    pub kind: Kind,
    pub hash: Hash,
    pub len: u64,
}
impl Want {
    pub fn blocks(&self) -> u32 {
        self.len.div_ceil(BLOCK as u64) as u32
    }
    fn part(&self) -> String {
        format!("large/{}.part", name(&self.path))
    }
    fn whole(&self) -> String {
        format!("large/{}-{}", name(&self.path), blake3::Hash::from(self.hash.0).to_hex())
    }
}
fn name(path: &Path) -> String {
    blake3::hash(path.bytes()).to_hex()[..32].into()
}
/// Of one block.
pub type Sum = [u8; 16];
pub fn sum(block: &[u8]) -> Sum {
    blake3::hash(block).as_bytes()[..16].try_into().unwrap()
}

/// What nobody continued for a week.
pub fn forget_old(side: &FsPath) -> Result<()> {
    let dir = side.join("large");
    fs::create_dir_all(&dir)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.metadata()?.modified()?.elapsed().is_ok_and(|age| age > KEPT) {
            fs::remove_file(entry.path())?
        }
    }
    Ok(())
}
/// After a power cut. What came in blocks was flushed before it got its name; what came whole was not, and may be zeros.
pub fn forget_torn(side: &FsPath) -> Result<()> {
    for entry in fs::read_dir(side.join("large"))? {
        let at = entry?.path();
        let Some(name) = at.file_name().and_then(|n| n.to_str()).filter(|n| !n.ends_with(".part")) else { continue };
        let meta = fs::symlink_metadata(&at)?;
        if meta.is_symlink() || meta.len() > BLOCK as u64 {
            continue;
        }
        let content = blake3::hash(&fs::read(&at)?);
        let whole = [Kind::File, Kind::Program, Kind::Link].iter().any(|k| name.ends_with(&*blake3::Hash::from(k.version(content).0).to_hex()));
        if !whole {
            fs::remove_file(at)?
        }
    }
    Ok(())
}

impl Place {
    /// Takes the large files out of a batch whose content is not here. They are to be fetched.
    pub fn lacking(&mut self, msg: &mut Msg<Body>) -> Result<Vec<Want>> {
        let Msg::Offer(batch) = msg else { return Ok(vec![]) };
        let (mut wants, mut twins, mut copied) = (vec![], None, 0);
        let mut kept: Vec<syncia_core::Item<Body>> = vec![];
        for item in std::mem::take(&mut batch.items) {
            if self.hidden(item.path.bytes()) {
                continue; // the other laptop keeps it for later, until it has the same list
            }
            if item.new.as_ref().is_some_and(|b| !Tree::holds(item.path.bytes(), b.kind())) {
                self.impossible.insert(item.path);
                continue;
            }
            let want = item.new.as_ref().filter(|b| b.bytes().is_none()).map(|b| Want { path: item.path.clone(), kind: b.kind(), hash: b.hash(), len: b.len() });
            match want {
                Some(want) if self.needed(&want)? && !self.brought_before(&want)? && self.side.stat(want.whole().as_bytes())?.is_none() => {
                    if twins.is_none() {
                        let all = self.records.larger(self.options.large)?;
                        twins = Some(all.into_iter().filter_map(|(path, row)| Some((row.here()?, path))).collect::<HashMap<_, _>>())
                    }
                    let twin = twins.as_ref().unwrap().get(&want.hash).filter(|_| copied + want.len <= COPIED);
                    if let Some(true) = twin.map(|twin| self.copy(twin, &want)).transpose()? {
                        copied += want.len;
                        kept.push(item)
                    } else {
                        wants.push(want)
                    }
                }
                _ if self.is_virtual(&item.path) && self.needed_version(&item.path, item.new.as_ref().map(|b| b.hash()))? => {
                    let git = crate::git::state::join(crate::git::state::item(item.path.bytes()).unwrap().0, b".git");
                    let coming = kept.iter().any(|k| k.path.bytes() == git);
                    match self.lacking_git(&item, coming)? {
                        Some(more) => wants.extend(more),
                        None => kept.push(item),
                    }
                }
                _ => kept.push(item),
            }
        }
        batch.items = kept;
        Ok(wants)
    }
    /// A moved file: its content is still here under the old name. Afterwards it is as if it had been fetched.
    fn copy(&mut self, twin: &Path, want: &Want) -> Result<bool> {
        let from = match self.root.read(twin.bytes()) {
            Ok(Some(file)) if file.sig()?.size == want.len => file,
            Err(e) if !e.one_file => return Err(e),
            _ => return Ok(false),
        };
        let mut part = self.part(want)?;
        part.set_len(want.len)?;
        part.seek(SeekFrom::Start(0))?;
        for i in 0..want.blocks() {
            part.write_all(&from.part(i as u64 * BLOCK as u64, BLOCK)?)?
        }
        drop(part);
        self.complete(want)
    }
    /// Not if the file is here already, or if it will be asked about first.
    fn needed(&self, want: &Want) -> Result<bool> {
        self.needed_version(&want.path, Some(want.hash))
    }
    fn needed_version(&self, path: &Path, version: syncia_core::Version) -> Result<bool> {
        let row = self.records.row(path)?;
        Ok(row.card.is_none() && !row.changed() && row.here() != version)
    }
    /// Before the batch is written down, its large files are where it will look for them.
    pub(crate) fn place_large(&mut self, pack: &Pack<Body>) -> Result<()> {
        for (i, item) in pack.items.iter().enumerate() {
            self.placed |= self.is_virtual(&item.path); // what it needs is beside the folder already
            let Some(body) = item.new.as_ref().filter(|b| b.bytes().is_none() && !item.refused) else { continue };
            let want = Want { path: item.path.clone(), kind: body.kind(), hash: body.hash(), len: body.len() };
            let to = format!("work/{}/{i}.new", pack.no);
            if let Renamed::Yes(..) = self.side.rename(want.whole().as_bytes(), None, to.as_bytes())? {
                self.placed = true;
                self.brought.insert(to.into_bytes(), want);
            } else if self.needed(&want)? {
                return Err(Error::new("a large file of a batch is missing")); // it was here when the batch came
            }
        }
        Ok(())
    }

    /// It could not be put in place yet, so it waits here for the next try and need not be sent again.
    pub(crate) fn kept_for_later(&mut self, slot: &[u8]) -> Result<bool> {
        let Some(want) = self.brought.remove(slot) else { return Ok(false) };
        Ok(self.needed(&want)? && matches!(self.side.rename(slot, None, want.whole().as_bytes())?, Renamed::Yes(..)))
    }

    /// It is still in the slot of the last batch, which is over.
    fn brought_before(&mut self, want: &Want) -> Result<bool> {
        let slot = self.brought.iter().find(|x| x.1 == want).map(|x| x.0.clone());
        slot.map_or(Ok(false), |slot| self.kept_for_later(&slot))
    }

    /// The person's file. `None` also if it cannot be read now.
    pub(crate) fn readable_now(&mut self, path: &Path) -> Result<Option<crate::files::Open>> {
        match self.root.read(path.bytes()) {
            Err(e) if e.one_file => Ok(None),
            other => other,
        }
    }
    /// The person's file, if it still is what was offered.
    fn offered(&mut self, want: &Want) -> Result<Option<crate::files::Open>> {
        self.version(&want.path, want.hash)
    }
    /// The person's file, if it still is this version.
    pub(crate) fn version(&mut self, path: &Path, version: Hash) -> Result<Option<crate::files::Open>> {
        if let Some(found) = self.version_git(path, version)? {
            return Ok(found);
        }
        let Some(Seen { sig: Some(sig), hash }) = self.records.row(path)?.seen else { return Ok(None) };
        let file = self.readable_now(path)?;
        Ok(match file {
            Some(file) if hash == version && file.sig()? == sig => Some(file),
            _ => None,
        })
    }
    /// Sender: what the blocks from `first` on are, at most `most`. `None`: the file is not what was offered any more.
    pub fn sums(&mut self, want: &Want, first: u32, most: u32) -> Result<Option<Vec<Sum>>> {
        let Some(file) = self.offered(want)? else { return Ok(None) };
        let end = want.blocks().min(first.saturating_add(most));
        Ok(Some((first..end).map(|i| Ok(sum(&file.part(i as u64 * BLOCK as u64, BLOCK)?))).collect::<io::Result<_>>()?))
    }
    /// Sender: one block.
    pub fn block(&mut self, want: &Want, i: u32) -> Result<Option<Vec<u8>>> {
        let Some(file) = self.offered(want)? else { return Ok(None) };
        Ok(Some(file.part(i as u64 * BLOCK as u64, BLOCK)?))
    }

    fn part(&self, want: &Want) -> Result<File> {
        Ok(File::options().read(true).write(true).create(true).truncate(false).open(self.beside.join(want.part()))?)
    }
    /// Receiver: which of these blocks are neither here from an earlier try nor in this laptop's own version.
    pub fn missing(&mut self, want: &Want, first: u32, sums: &[Sum]) -> Result<Vec<u32>> {
        let mut part = self.part(want)?;
        part.set_len(want.len)?;
        let own = self.readable_now(&want.path)?;
        let mut missing = vec![];
        for (i, want) in (first..).zip(sums) {
            let at = i as u64 * BLOCK as u64;
            part.seek(SeekFrom::Start(at))?;
            let mut here = vec![];
            (&mut part).take(BLOCK as u64).read_to_end(&mut here)?;
            if sum(&here) == *want {
                continue;
            }
            let ours = own.as_ref().map(|f| f.part(at, here.len())).transpose()?.unwrap_or_default();
            if sum(&ours) == *want {
                part.seek(SeekFrom::Start(at))?;
                part.write_all(&ours)?
            } else {
                missing.push(i)
            }
        }
        Ok(missing)
    }
    /// Receiver: a block that was missing.
    pub fn add_block(&mut self, want: &Want, i: u32, bytes: &[u8]) -> Result<()> {
        let at = i as u64 * BLOCK as u64;
        if bytes.len() > BLOCK || at + bytes.len() as u64 > want.len {
            return Err(Error::new("a block that is too long"));
        }
        let mut part = self.part(want)?;
        part.seek(SeekFrom::Start(at))?;
        Ok(part.write_all(bytes)?)
    }
    /// Receiver: all blocks came. `false`: they do not make up the file, because it was changed meanwhile.
    pub fn complete(&mut self, want: &Want) -> Result<bool> {
        self.side.set_kind(want.part().as_bytes(), Kind::File, None)?; // it may be one already, from a try that was interrupted here
        let Some(file) = self.side.read(want.part().as_bytes())? else { return Ok(false) };
        let same = match Self::whole_object(want, &file)? {
            Some(same) => same,
            None => file.body(0, || true)?.is_some_and(|b| want.kind.version(blake3::Hash::from(b.hash().0)) == want.hash),
        };
        drop(file);
        if same {
            self.side.set_kind(want.part().as_bytes(), want.kind, None)?;
            self.part(want)?.sync_all()?;
            self.side.remove(want.whole().as_bytes())?;
            self.side.rename(want.part().as_bytes(), None, want.whole().as_bytes())?;
        }
        Ok(same)
    }
}

//! The file that holds batches from their arrival until they are finished on disk.
//!
//! One file, made before it is needed, because a new file can be lost although it was flushed. Batches follow each
//! other in it and start again at the front when the end is reached. Each starts on a block of its own:
//! number, oldest batch still needed, length, checksum, content.
use crate::{Error, Result};
use std::{collections::BTreeMap, fs::File, io, ops::Range, path::Path};

const BLOCK: u64 = 4096;
const HEAD: usize = 8 + 8 + 8 + 32;
/// 64 MB.
pub const SIZE: u64 = 64 << 20;

#[cfg(unix)]
fn write_at(file: &File, bytes: &[u8], pos: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, pos)
}
#[cfg(unix)]
fn read_at(file: &File, bytes: &mut [u8], pos: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, bytes, pos)
}
#[cfg(windows)]
fn write_at(file: &File, mut bytes: &[u8], mut pos: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_write(file, bytes, pos)?;
        (bytes, pos) = (&bytes[n..], pos + n as u64)
    }
    Ok(())
}
#[cfg(windows)]
fn read_at(file: &File, mut bytes: &mut [u8], mut pos: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        match std::os::windows::fs::FileExt::seek_read(file, bytes, pos)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => (bytes, pos) = (&mut bytes[n..], pos + n as u64),
        }
    }
    Ok(())
}

pub struct Packs {
    file: File,
    /// Of this file only, so that a copy of an old one inside a synced file is not taken for a batch.
    key: [u8; 32],
    size: u64,
    live: BTreeMap<u64, Range<u64>>,
}

impl Packs {
    pub fn create(at: &Path, size: u64, key: [u8; 32]) -> Result<()> {
        let file = File::create(at)?;
        // Real blocks, not a hole: writing a batch later must not need new space.
        let zeros = vec![0; 1 << 20];
        let mut done = 0;
        while done < size {
            let n = (size - done).min(zeros.len() as u64);
            write_at(&file, &zeros[..n as usize], done)?;
            done += n
        }
        write_at(&file, &key, 0)?;
        file.sync_all()?;
        Ok(())
    }
    pub fn open(at: &Path) -> Result<Self> {
        let file = File::options().read(true).write(true).open(at)?;
        let size = file.metadata()?.len();
        if size < 2 * BLOCK {
            return Err(Error::new("the file for batches is damaged"));
        }
        let mut key = [0; 32];
        read_at(&file, &mut key, 0)?;
        let mut packs = Packs { file, key, size, live: BTreeMap::new() };
        let mut first = 0;
        let mut pos = BLOCK;
        while pos + BLOCK <= size {
            match packs.read_at(pos)? {
                Some((no, oldest, body)) => {
                    let end = pos + space(body.len());
                    packs.live.insert(no, pos..end);
                    first = first.max(oldest);
                    pos = end
                }
                None => pos += BLOCK,
            }
        }
        packs.live.retain(|&no, _| no >= first);
        Ok(packs)
    }

    fn checksum(&self, head: &[u8], body: &[u8]) -> [u8; 32] {
        *blake3::Hasher::new_keyed(&self.key).update(head).update(body).finalize().as_bytes()
    }
    fn read_at(&self, pos: u64) -> Result<Option<(u64, u64, Vec<u8>)>> {
        let mut head = [0; HEAD];
        read_at(&self.file, &mut head, pos)?;
        let number = |i: usize| u64::from_le_bytes(head[i * 8..i * 8 + 8].try_into().unwrap());
        let (no, oldest, len) = (number(0), number(1), number(2));
        if no == 0 || len > self.size || pos + HEAD as u64 + len > self.size {
            return Ok(None);
        }
        let mut body = vec![0; len as usize];
        read_at(&self.file, &mut body, pos + HEAD as u64)?;
        Ok((self.checksum(&head[..24], &body) == head[24..]).then_some((no, oldest, body)))
    }

    pub fn size(&self) -> u64 {
        self.size
    }
    pub fn numbers(&self) -> Vec<u64> {
        self.live.keys().copied().collect()
    }
    pub fn get(&self, no: u64) -> Result<Option<Vec<u8>>> {
        let Some(range) = self.live.get(&no) else { return Ok(None) };
        Ok(self.read_at(range.start)?.filter(|x| x.0 == no).map(|x| x.2))
    }
    pub fn add(&mut self, no: u64, body: &[u8]) -> Result<()> {
        let need = space(body.len());
        let start = self.free(need)?;
        let oldest = self.live.keys().next().copied().unwrap_or(no);
        let mut all = Vec::with_capacity(HEAD + body.len());
        for n in [no, oldest, body.len() as u64] {
            all.extend(n.to_le_bytes())
        }
        let sum = self.checksum(&all, body);
        all.extend(sum);
        all.extend(body);
        write_at(&self.file, &all, start)?;
        self.live.insert(no, start..start + need);
        Ok(())
    }
    /// The start of `need` free bytes: after the newest batch, else at the front, else the file grows.
    fn free(&mut self, need: u64) -> Result<u64> {
        let newest = self.live.values().next_back().map_or(BLOCK, |r| r.end);
        for start in [newest, BLOCK] {
            if start + need <= self.size && self.live.values().all(|r| r.end <= start || r.start >= start + need) {
                return Ok(start);
            }
        }
        let start = self.live.values().map(|r| r.end).max().unwrap_or(BLOCK);
        let size = start + need;
        write_at(&self.file, &vec![0; (size - self.size.min(size)) as usize], self.size)?;
        self.file.sync_all()?;
        self.size = self.size.max(size);
        Ok(start)
    }
    pub fn flush(&self) -> Result<()> {
        Ok(self.file.sync_data()?)
    }
    pub fn drop_until(&mut self, no: u64) {
        self.live.retain(|&n, _| n > no)
    }
}
fn space(body: usize) -> u64 {
    ((HEAD + body) as u64).next_multiple_of(BLOCK)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn body(no: u64) -> Vec<u8> {
        (0..(no * 7919 % 30_000)).map(|i| (i * no) as u8).collect()
    }
    #[test]
    fn batches_survive_wrapping_and_growing() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("packs");
        Packs::create(&at, 128 << 10, [7; 32]).unwrap();
        let mut packs = Packs::open(&at).unwrap();
        for no in 1..400 {
            packs.add(no, &body(no)).unwrap();
            // Mostly two are kept, for a while many: the file grows.
            let kept = if (100..120).contains(&no) { 30 } else { 1 };
            packs.drop_until(no.saturating_sub(kept + 1));
            let again = Packs::open(&at).unwrap();
            for n in packs.numbers() {
                assert_eq!(again.get(n).unwrap(), Some(body(n)), "batch {n} after {no}");
                assert_eq!(packs.get(n).unwrap(), Some(body(n)))
            }
        }
    }
    #[test]
    fn half_a_batch_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("packs");
        Packs::create(&at, 64 << 10, [7; 32]).unwrap();
        let mut packs = Packs::open(&at).unwrap();
        packs.add(1, &[1; 9000]).unwrap();
        packs.add(2, &[2; 9000]).unwrap();
        let start = packs.live[&2].start;
        write_at(&packs.file, &[0; 100], start + 8192).unwrap();
        assert_eq!(Packs::open(&at).unwrap().numbers(), [1])
    }
}

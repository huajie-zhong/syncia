//! What the core sees of the simulated world: one laptop. Each call that matters is a step at which anything may happen.
use crate::sim::*;
use syncia_core::{At, Change, Changes, Disk, Env, Event, Hash, Head, Id, Moved, Pack, Past, Path, Put, Res, Row, Seen, Sig, Store};
pub struct Lap<'a> { pub w: &'a mut World, pub l: usize }
impl Lap<'_> { fn d(&mut self) -> &mut crate::sim::Disk { &mut self.w.d[self.l] } fn viewed(&mut self, at: &At) { if let At::Live(p) = at { self.w.view(self.l, number(p)) } } }
impl Disk for Lap<'_> {
    type Body = Blob;
    #[track_caller] fn changes(&mut self) -> Res<Changes> { self.w.op(self.l)?; let d = self.d(); let some = std::mem::take(&mut d.events).into_iter().map(path).collect(); Ok(if std::mem::take(&mut d.all) { Changes::All((0..PATHS).filter(|&p| d.live(p) != 0).map(path).collect()) } else { Changes::Some(some) }) }
    #[track_caller] fn stat(&mut self, at: &At) -> Res<Option<Sig>> { self.w.op(self.l)?; self.viewed(at); Ok(self.d().seen(at).and_then(|s| s.sig)) }
    #[track_caller] fn look(&mut self, at: &At) -> Res<Option<Seen>> { self.w.op(self.l)?; self.viewed(at); Ok(self.d().seen(at)) }
    #[track_caller] fn read(&mut self, at: &At) -> Res<Option<Blob>> { self.w.op(self.l)?; Ok(self.d().get(at)) }
    #[track_caller] fn write(&mut self, at: &At, body: &Blob) -> Res<()> { self.w.op(self.l)?; self.d().write(at, *body); Ok(()) }
    #[track_caller] fn ready(&mut self, no: u64, _: &[&Path]) -> Res<()> { self.w.op(self.l)?; let b = Blob { c: 1, tag: self.w.oracle.first(), n: 0 }; self.d().write(&At::Ready(no), b); Ok(()) }
    fn ready_paths(&mut self, no: u64) -> Res<Vec<Path>> { Ok(self.d().ready_paths(no)) }
    #[track_caller] fn rename(&mut self, from: &At, to: &At) -> Res<Moved> { self.w.op(self.l)?; let gap = self.w.has("gap"); let d = self.d(); if d.stiff(from) || matches!(from, At::New(..)) && d.blocked(to) { return Ok(Moved::Busy) } Ok(d.rename(from, to, gap).map_or(Moved::No, |s| Moved::Done(Some(s)))) }
    #[track_caller] fn remove(&mut self, at: &At) -> Res<()> { self.w.op(self.l)?; self.d().remove(at); Ok(()) }
    #[track_caller] fn keep(&mut self, from: &At, _: Option<&Path>) -> Res<Option<At>> { self.w.op(self.l)?; Ok(self.d().put_aside(from)) }
    #[track_caller] fn in_use(&mut self, at: &At) -> Res<bool> { self.w.op(self.l)?; Ok(self.d().in_use(at)) }
    /// Half of the damage can be recognised, the other half looks like an ordinary file.
    fn damaged(&mut self, at: &At, _: &Blob) -> Res<bool> { Ok(self.d().get(at).is_some_and(|b| b.c >= crate::oracle::GARBAGE && b.c % 2 == 0)) }
    fn leftovers(&mut self) -> Res<Vec<At>> { Ok(self.d().leftovers()) }
    #[track_caller] fn flush(&mut self) -> Res<()> { self.w.op(self.l)?; self.d().flush_files(); Ok(()) }
    #[track_caller] fn harden(&mut self) -> Res<()> { self.w.op(self.l)?; if !self.w.has("oneflush") { self.d().harden() } Ok(()) }
    fn room(&self, puts: &[Put]) -> usize { if self.w.has("narrow") { 1 } else { puts.len() } }
    fn packs(&mut self) -> Vec<u64> { self.d().packs() }
    fn pack(&mut self, no: u64) -> Option<Pack<Blob>> { self.d().pack(no) }
    #[track_caller] fn add_pack(&mut self, pack: Pack<Blob>) -> Res<()> { self.w.op(self.l)?; self.d().add_pack(pack); Ok(()) }
    #[track_caller] fn flush_packs(&mut self) -> Res<()> { self.w.op(self.l)?; if !self.w.has("noflush") { self.d().flush_packs() } Ok(()) }
    fn drop_packs(&mut self, no: u64) -> Res<()> { self.d().drop_packs(no); Ok(()) }
}
impl Store for Lap<'_> {
    fn head(&self) -> Head { self.w.d[self.l].db().head.clone() }
    fn row(&self, path: &Path) -> Row { self.w.d[self.l].db().row(path) }
    fn rows(&self) -> Vec<(Path, Row)> { self.w.d[self.l].db().rows() }
    fn open_rows(&self) -> Vec<(Path, Row)> { self.w.d[self.l].db().open_rows() }
    fn had(&self, path: &Path, hash: &Hash) -> bool { self.w.d[self.l].db().had(path, hash) }
    fn past(&self) -> Vec<Past> { self.w.d[self.l].db().past().cloned().collect() }
    fn untold(&self, again: Option<Id>) -> Vec<Past> { self.w.d[self.l].db().untold(again) }
    fn points(&self) -> Vec<Id> { self.w.d[self.l].db().points().collect() }
    #[track_caller] fn commit(&mut self, change: Change) -> Res<()> {
        self.w.op(self.l)?; let was = self.d().db().head.point; let point = change.head.point; self.d().commit(change);
        if let (true, Some(Id(id))) = (was != point, point) { let id = id as u32; if let Some(s) = self.w.sent().filter(|s| s.0 != self.l && s.1 == Id(id as u128)) { for p in s.2 { self.w.recorded(p, id) } } if self.l == 0 { self.w.answered(id) } }
        Ok(())
    }
    #[track_caller] fn flush_records(&mut self) -> Res<()> { self.w.op(self.l)?; self.d().flush_db(); Ok(()) }
}
impl Env for Lap<'_> {
    fn random(&mut self) -> Id { self.w.id() }
    fn crashed(&self) -> bool { self.w.crashed[self.l] }
    fn many(&self) -> usize { if self.w.has("spare") { 1 } else { 100 } }
    fn event(&mut self, e: Event) { match e { Event::Same(p) => self.w.matched(self.l, number(p)) } }
}

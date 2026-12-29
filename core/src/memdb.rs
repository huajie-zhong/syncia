//! The records in memory: what the simulator uses, and the reference for the real database.
use crate::{planted::planted, record::*, types::*};
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct MemDb {
    pub head: Head,
    rows: BTreeMap<Path, Row>,
    log: Vec<Entry>,
}
/// Past versions and checkpoints in the order they came.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Entry {
    Past(Past),
    Point(Id),
}
impl MemDb {
    pub fn row(&self, path: &Path) -> Row {
        self.rows.get(path).cloned().unwrap_or_default()
    }
    pub fn get(&self, path: &Path) -> Option<&Row> {
        self.rows.get(path)
    }
    pub fn rows(&self) -> Vec<(Path, Row)> {
        self.rows.iter().map(|(p, r)| (p.clone(), r.clone())).collect()
    }
    pub fn open_rows(&self) -> Vec<(Path, Row)> {
        self.rows.iter().filter(|x| x.1.open()).map(|(p, r)| (p.clone(), r.clone())).collect()
    }
    pub fn past(&self) -> impl Iterator<Item = &Past> {
        self.log.iter().filter_map(|e| if let Entry::Past(p) = e { Some(p) } else { None })
    }
    pub fn points(&self) -> impl Iterator<Item = Id> + '_ {
        self.log.iter().filter_map(|e| if let Entry::Point(id) = e { Some(*id) } else { None })
    }
    pub fn had(&self, path: &Path, hash: &Hash) -> bool {
        self.past().any(|p| p.path == *path && p.hash == *hash)
    }
    pub fn untold(&self, again: Option<Id>) -> Vec<Past> {
        self.past().filter(|p| p.told.is_none() || p.told == again || !planted("told") && !self.points().any(|x| Some(x) == p.told)).cloned().collect()
    }
    pub fn apply(&mut self, change: Change) {
        for (path, row) in change.rows {
            if row == Row::default() {
                self.rows.remove(&path);
            } else {
                self.rows.insert(path, row);
            }
        }
        for op in change.log {
            self.log_op(op)
        }
        self.head = change.head
    }
    fn log_op(&mut self, op: LogOp) {
        match op {
            LogOp::Had(p) => self.log.push(Entry::Past(p)),
            LogOp::Pass(id) => self.log.push(Entry::Point(id)),
            LogOp::Tell(id, all) => {
                let new: Vec<Past> = if all { self.past().cloned().collect() } else { self.untold(None) };
                for e in &mut self.log {
                    if let Entry::Past(p) = e {
                        if new.contains(p) {
                            p.told = Some(id)
                        }
                    }
                }
            }
            LogOp::KeepPoints(ids) => self.log.retain(|e| !matches!(e, Entry::Point(id) if !ids.contains(id))),
            LogOp::From(None) => self.log.retain(|e| !matches!(e, Entry::Point(_))),
            LogOp::From(Some(first)) => {
                if let Some(at) = self.log.iter().position(|e| *e == Entry::Point(first)) {
                    let mut n = 0;
                    self.log.retain(|e| {
                        n += 1;
                        n > at || !matches!(e, Entry::Point(_))
                    })
                }
            }
            LogOp::DropOldest => match self.log.iter().position(|e| matches!(e, Entry::Point(_))) {
                Some(at) => drop(self.log.drain(..=at)),
                None => self.log.clear(),
            },
        }
    }
}

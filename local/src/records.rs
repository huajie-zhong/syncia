//! The database: SQLite with a write-ahead log. Commits are not flushed; a power cut takes the newest ones, never one
//! in the middle. The queries name their indexes, or SQLite reads the whole log once it is long.
use crate::{os, Error, Result};
use rusqlite::{config::DbConfig, ffi, params, Connection, ErrorCode, OptionalExtension, Row as Found};
use std::path::Path as File;
use syncia_core::{Change, Hash, Head, Id, Keep, LogOp, Past, Path, Row, Seen, Sig, Version};

const SCHEMA: &str = "
    CREATE TABLE meta(name TEXT PRIMARY KEY, value BLOB) WITHOUT ROWID;
    CREATE TABLE files(
        path BLOB PRIMARY KEY, size INTEGER, modified INTEGER, changed INTEGER, file INTEGER, hash BLOB,
        agreed BLOB, card BLOB, doubt INTEGER, lost BLOB, loses INTEGER, choice INTEGER, open INTEGER
    ) WITHOUT ROWID;
    CREATE INDEX open_files ON files(path) WHERE open;
    -- Past versions and checkpoints (no path) in the order they came.
    -- known: a past version was told in a batch that is one of the checkpoints.
    CREATE TABLE log(no INTEGER PRIMARY KEY, path BLOB, hash BLOB, id BLOB, known INTEGER NOT NULL DEFAULT 0);
    CREATE INDEX past ON log(path, hash) WHERE path IS NOT NULL;
    CREATE INDEX told ON log(id) WHERE path IS NOT NULL;
    CREATE INDEX untold ON log(no) WHERE path IS NOT NULL AND NOT known;
    CREATE INDEX points ON log(no) WHERE path IS NULL;
    CREATE INDEX point ON log(id) WHERE path IS NULL;
    PRAGMA user_version = 1;";
const PAST: &str = "SELECT path, hash, id FROM log WHERE path IS NOT NULL";

pub struct Records(Connection);

/// SQLite would move its log into the database by itself after some commits and when it is closed.
fn start(db: &Connection) -> rusqlite::Result<()> {
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "wal_autocheckpoint", 0)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    Ok(())
}
/// The version, or `None` if it is broken. Everything is read only if it was not closed: that is so after any error too.
fn trusted(db: &Connection) -> rusqlite::Result<Option<u32>> {
    start(db)?;
    db.pragma_update(None, "synchronous", "NORMAL")?;
    let version = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version == 1 && db.prepare("SELECT 1 FROM meta WHERE name = 'running'")?.exists([])? {
        let found: String = db.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
        if found.contains("get the page") || found.contains("failed to get") {
            return Err(rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_IOERR), Some(found))); // the disk's fault
        }
        return Ok((found == "ok").then_some(1));
    }
    Ok(Some(version))
}
fn broken(e: &rusqlite::Error) -> bool {
    matches!(e.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase))
}
impl Records {
    /// `None`: there is no database yet, or it was never finished, or it is broken. Then nothing in it can be trusted,
    /// and without it both laptops compare their files.
    pub fn open(at: &File) -> Result<Option<Self>> {
        if !os::fs::exists(at)? {
            return Ok(None);
        }
        let db = os::database(at)?;
        let version = match trusted(&db) {
            Err(e) if broken(&e) => None,
            r => r?,
        };
        let Some(version) = version else {
            drop(db);
            // Kept, because it should not have happened. The log goes with it if there is one.
            os::fs::rename(at, at.with_extension("broken"))?;
            let _ = os::fs::rename(at.with_extension("db-wal"), at.with_extension("broken-wal"));
            return Ok(None);
        };
        match version {
            0 => Ok(None),
            1 => Ok(Some(Records(db))),
            n => Err(Error::new(format!("database: version {n} is newer than this program"))),
        }
    }
    pub fn create(at: &File) -> Result<Self> {
        let mut db = os::database(at)?;
        start(&db)?;
        db.pragma_update(None, "synchronous", "FULL")?;
        let t = db.transaction()?;
        t.execute_batch(SCHEMA)?;
        t.commit()?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(Records(db))
    }

    pub fn meta(&self, name: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.0.prepare_cached("SELECT value FROM meta WHERE name = ?")?.query_row([name], |r| r.get(0)).optional()?)
    }
    pub fn set_meta(&self, name: &str, value: &[u8]) -> Result<()> {
        self.0.prepare_cached("REPLACE INTO meta VALUES (?, ?)")?.execute(params![name, value])?;
        Ok(())
    }
    /// All names that begin like this.
    pub fn metas(&self, start: &str) -> Result<Vec<String>> {
        let mut s = self.0.prepare_cached("SELECT name FROM meta WHERE substr(name, 1, length(?1)) = ?1")?;
        let rows = s.query_map([start], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
    pub fn forget_meta(&self, name: &str) -> Result<()> {
        self.0.execute("DELETE FROM meta WHERE name = ?", [name])?;
        Ok(())
    }
    /// A commit in this mode writes the whole log to the disk, and with it everything before. The value must be a new one:
    /// if nothing differs, SQLite writes nothing and flushes nothing.
    pub fn flush(&self) -> Result<()> {
        self.0.pragma_update(None, "synchronous", "FULL")?;
        let done = self.0.prepare_cached("REPLACE INTO meta VALUES ('flush', randomblob(16))").and_then(|mut s| s.execute([])).map(drop);
        self.0.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(done?)
    }

    /// Move the log into the database. The log must be safe on the disk before, and the database after, or a power cut
    /// can leave half of it: `Place::harden`.
    pub fn shorten(&self) -> Result<()> {
        Ok(self.0.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?)
    }

    pub fn head(&self) -> Result<Head> {
        Ok(match self.meta("head")? {
            Some(bytes) => postcard::from_bytes(&bytes)?,
            None => Head::default(),
        })
    }
    fn files(&self, rest: &str, by: impl rusqlite::Params) -> Result<Vec<(Path, Row)>> {
        let mut s = self.0.prepare_cached(&format!("SELECT * FROM files {rest}"))?;
        let rows = s.query_map(by, file)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
    pub fn row(&self, path: &Path) -> Result<Row> {
        Ok(self.files("WHERE path = ?", [path.bytes()])?.pop().map_or_else(Row::default, |x| x.1))
    }
    pub fn rows(&self) -> Result<Vec<(Path, Row)>> {
        self.files("ORDER BY path", [])
    }
    /// Files that are larger than this.
    pub fn larger(&self, size: u64) -> Result<Vec<(Path, Row)>> {
        self.files("WHERE size > ?", [size as i64])
    }
    /// Of files that changed after this time.
    pub fn after(&self, time: i64) -> Result<Vec<Path>> {
        let mut s = self.0.prepare("SELECT path FROM files WHERE changed > ?")?;
        let rows = s.query_map([time], |r| path(r, 0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    /// Of all files in this folder.
    pub fn below(&self, dir: &[u8]) -> Result<Vec<Path>> {
        let mut s = self.0.prepare_cached("SELECT path FROM files WHERE path > ? AND path < ?")?;
        let rows = s.query_map([[dir, b"/"].concat(), [dir, b"0"].concat()], |r| path(r, 0))?; // '0' comes right after '/'
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    /// Of all files: when each was saved, by the system's own clock, its size and its path.
    pub fn each_time(&self, mut tell: impl FnMut(i64, u64, &[u8])) -> Result<()> {
        let mut s = self.0.prepare_cached("SELECT modified, size, path FROM files WHERE hash IS NOT NULL AND modified IS NOT NULL")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            tell(r.get(0)?, r.get::<_, i64>(1)? as u64, r.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?)
        }
        Ok(())
    }
    pub fn open_rows(&self) -> Result<Vec<(Path, Row)>> {
        self.files("WHERE open ORDER BY path", [])
    }

    pub fn had(&self, path: &Path, hash: &Hash) -> Result<bool> {
        Ok(self.0.prepare_cached("SELECT 1 FROM log INDEXED BY past WHERE path = ? AND hash = ?")?.exists(params![path.bytes(), hash.0])?)
    }
    fn log(&self, sql: &str, by: impl rusqlite::Params) -> Result<Vec<Past>> {
        let mut s = self.0.prepare_cached(sql)?;
        let rows = s.query_map(by, |r| Ok(Past { path: path(r, 0)?, hash: hash(r, 1)?, told: r.get::<_, Option<[u8; 16]>>(2)?.map(id) }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn past(&self) -> Result<Vec<Past>> {
        self.log(&format!("{PAST} ORDER BY no"), [])
    }
    pub fn untold(&self, again: Option<Id>) -> Result<Vec<Past>> {
        let one = |index: &str, which: &str| format!("SELECT no, path, hash, id FROM log INDEXED BY {index} WHERE path IS NOT NULL AND {which}");
        let sql = format!("SELECT path, hash, id FROM ({} UNION {}) ORDER BY no", one("untold", "NOT known"), one("told", "id = ?"));
        self.log(&sql, [again.map(raw)])
    }
    pub fn points(&self) -> Result<Vec<Id>> {
        let mut s = self.0.prepare_cached("SELECT id FROM log WHERE path IS NULL ORDER BY no")?;
        let rows = s.query_map([], |r| r.get(0).map(id))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
    pub fn first_point(&self) -> Result<Option<Id>> {
        let mut s = self.0.prepare_cached("SELECT id FROM log INDEXED BY points WHERE path IS NULL ORDER BY no LIMIT 1")?;
        Ok(s.query_row([], |r| r.get(0).map(id)).optional()?)
    }

    /// As if there had never been such files, or only these rows. The next round compares everything if `whole`.
    pub fn forget(&mut self, hidden: impl Fn(&[u8]) -> bool, instead: &[(Path, Row)], whole: bool, rules: &[u8]) -> Result<()> {
        let mut head = self.head()?;
        let t = self.0.transaction()?;
        for table in ["files", "log"] {
            let paths: Vec<Vec<u8>> = t.prepare(&format!("SELECT DISTINCT path FROM {table} WHERE path IS NOT NULL"))?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            for path in paths.into_iter().filter(|p| hidden(p)) {
                t.execute(&format!("DELETE FROM {table} WHERE path = ?"), [path])?;
            }
        }
        for (path, row) in instead {
            write(&t, path, row)?
        }
        if whole {
            (head.point, head.offer) = (None, None);
            t.execute("REPLACE INTO meta VALUES ('head', ?)", [postcard::to_stdvec(&head)?])?;
        }
        t.execute("REPLACE INTO meta VALUES ('rules', ?)", [rules])?;
        t.commit()?;
        self.flush()
    }
    pub fn put(&mut self, path: &Path, row: &Row) -> Result<()> {
        write(&self.0, path, row)
    }
    /// Of every file, and of every past version.
    pub fn all_paths(&self) -> Result<Vec<Vec<u8>>> {
        let mut s = self.0.prepare("SELECT path FROM files UNION SELECT path FROM log WHERE path IS NOT NULL")?;
        let rows = s.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn commit(&mut self, change: Change) -> Result<()> {
        let head = postcard::to_stdvec(&change.head)?;
        let t = self.0.transaction()?;
        for (path, row) in &change.rows {
            write(&t, path, row)?
        }
        for op in change.log {
            log(&t, op)?
        }
        t.prepare_cached("REPLACE INTO meta VALUES ('head', ?)")?.execute([head])?;
        Ok(t.commit()?)
    }
}

fn raw(id: Id) -> [u8; 16] {
    id.0.to_be_bytes()
}
fn id(raw: [u8; 16]) -> Id {
    Id(u128::from_be_bytes(raw))
}
fn path(r: &Found, i: usize) -> rusqlite::Result<Path> {
    Ok(Path::new(r.get_ref(i)?.as_blob()?))
}
fn hash(r: &Found, i: usize) -> rusqlite::Result<Hash> {
    r.get(i).map(Hash)
}
/// Not known: NULL. No file: empty.
fn version(r: &Found, i: usize) -> rusqlite::Result<Option<Version>> {
    Ok(match r.get_ref(i)?.as_blob_or_null()? {
        None => None,
        Some([]) => Some(None),
        Some(_) => Some(Some(hash(r, i)?)),
    })
}
fn put(version: &Option<Version>) -> Option<&[u8]> {
    version.as_ref().map(|v| v.as_ref().map_or(&[][..], |h| &h.0[..]))
}

fn write(db: &Connection, path: &Path, row: &Row) -> Result<()> {
    if *row == Row::default() {
        db.prepare_cached("DELETE FROM files WHERE path = ?")?.execute([path.bytes()])?;
        return Ok(());
    }
    let sig = row.seen.and_then(|s| s.sig);
    let lost: Vec<u8> = row.lost.iter().flat_map(|h| h.0).collect();
    let choice = row.choice.map(|c| (c == Keep::Mine) as u8);
    db.prepare_cached("REPLACE INTO files VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")?.execute(params![
        path.bytes(),
        sig.map(|s| s.size as i64),
        sig.map(|s| s.modified),
        sig.map(|s| s.changed),
        sig.map(|s| s.file as i64),
        row.here().map(|h| h.0),
        put(&row.agreed),
        put(&row.card),
        row.doubt,
        lost,
        row.loses,
        choice,
        row.open(),
    ])?;
    Ok(())
}
fn file(r: &Found) -> rusqlite::Result<(Path, Row)> {
    let sig = match r.get::<_, Option<i64>>(1)? {
        Some(size) => Some(Sig { size: size as u64, modified: r.get(2)?, changed: r.get(3)?, file: r.get::<_, i64>(4)? as u64 }),
        None => None,
    };
    let row = Row {
        seen: r.get::<_, Option<[u8; 32]>>(5)?.map(|h| Seen { sig, hash: Hash(h) }),
        agreed: version(r, 6)?,
        card: version(r, 7)?,
        doubt: r.get(8)?,
        lost: r.get_ref(9)?.as_blob()?.chunks_exact(32).map(|h| Hash(h.try_into().unwrap())).collect(),
        loses: r.get(10)?,
        choice: r.get::<_, Option<bool>>(11)?.map(|mine| if mine { Keep::Mine } else { Keep::Theirs }),
    };
    Ok((path(r, 0)?, row))
}

/// Is this batch, the parameter ?1, a checkpoint?
const KNOWN: &str = "EXISTS (SELECT 1 FROM log INDEXED BY point WHERE path IS NULL AND id = ?1)";

fn log(db: &Connection, op: LogOp) -> Result<()> {
    match op {
        LogOp::Had(p) => {
            let sql = format!("INSERT INTO log(id, path, hash, known) VALUES (?1, ?2, ?3, {KNOWN})");
            db.prepare_cached(&sql)?.execute(params![p.told.map(raw), p.path.bytes(), p.hash.0])?;
        }
        LogOp::Pass(id) => {
            db.prepare_cached("INSERT INTO log(id) VALUES (?)")?.execute([raw(id)])?;
            db.prepare_cached("UPDATE log INDEXED BY told SET known = 1 WHERE path IS NOT NULL AND id = ?")?.execute([raw(id)])?;
        }
        LogOp::Tell(id, all) => {
            let (from, which) = if all { ("", "") } else { ("INDEXED BY untold", "AND NOT known") };
            db.prepare_cached(&format!("UPDATE log {from} SET id = ?1, known = {KNOWN} WHERE path IS NOT NULL {which}"))?.execute([raw(id)])?;
        }
        LogOp::KeepPoints(ids) => {
            let mut s = db.prepare_cached("SELECT id FROM log WHERE path IS NULL")?;
            let all = s.query_map([], |r| r.get(0).map(id))?.collect::<rusqlite::Result<Vec<_>>>()?;
            for id in all.into_iter().filter(|id| !ids.contains(id)) {
                forget(db, "id = ?", [raw(id)])?
            }
        }
        LogOp::From(None) => forget(db, "true", [])?,
        LogOp::From(Some(first)) => forget(db, "no < (SELECT min(no) FROM log INDEXED BY point WHERE path IS NULL AND id = ?)", [raw(first)])?,
        LogOp::Forget => drop(db.execute("DELETE FROM log", [])?),
    }
    Ok(())
}
/// These checkpoints. What was told in them counts as untold again.
fn forget(db: &Connection, which: &str, by: impl rusqlite::Params) -> Result<()> {
    let mut s = db.prepare_cached(&format!("DELETE FROM log INDEXED BY points WHERE path IS NULL AND {which} RETURNING id"))?;
    let ids = s.query_map(by, |r| r.get(0))?.collect::<rusqlite::Result<Vec<[u8; 16]>>>()?;
    for id in ids {
        db.prepare_cached(&format!("UPDATE log INDEXED BY told SET known = {KNOWN} WHERE path IS NOT NULL AND id = ?1"))?.execute([id])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use syncia_core::{MemDb, Note, Offer, Put, Side};

    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(0x5851F42D4C957F2D).wrapping_add(0x14057B7EF767814F);
            (self.0 >> 33) % n
        }
        fn path(&mut self) -> Path {
            Path::new(format!("a/{}", self.roll(5)).as_bytes())
        }
        fn hash(&mut self) -> Hash {
            Hash([self.roll(6) as u8; 32])
        }
        fn id(&mut self) -> Id {
            Id(self.roll(12) as u128 + (1 << 100))
        }
        fn version(&mut self) -> Version {
            (self.roll(3) > 0).then(|| self.hash())
        }
        fn maybe(&mut self) -> Option<Version> {
            (self.roll(2) > 0).then(|| self.version())
        }
        fn row(&mut self) -> Row {
            if self.roll(4) == 0 {
                return Row::default();
            }
            let sig = Sig { size: u64::MAX - self.roll(3), modified: -5, changed: 7, file: u64::MAX };
            let seen = self.version().map(|hash| Seen { sig: (hash.0[0] > 1).then_some(sig), hash });
            let choice = [None, Some(Keep::Mine), Some(Keep::Theirs)][self.roll(3) as usize];
            Row { seen, agreed: self.maybe(), card: self.maybe(), doubt: self.roll(2) > 0, lost: (0..self.roll(3)).map(|_| self.hash()).collect(), loses: self.roll(2) > 0, choice }
        }
        fn change(&mut self) -> Change {
            let mut c = Change::default();
            for _ in 0..self.roll(3) {
                c.rows.insert(self.path(), self.row());
            }
            for _ in 0..self.roll(4) {
                let told = (self.roll(2) > 0).then(|| self.id());
                c.log.push(match self.roll(12) {
                    0..5 => LogOp::Had(Past { path: self.path(), hash: self.hash(), told }),
                    5..8 => LogOp::Pass(self.id()),
                    8 => LogOp::Tell(self.id(), self.roll(4) == 0),
                    9 => LogOp::KeepPoints((0..9).map(|_| self.id()).collect()),
                    10 => LogOp::From((self.roll(9) > 0).then(|| self.id())),
                    _ => LogOp::Forget,
                })
            }
            c.head.released = self.roll(100);
            let notes = vec![Note::Same { path: self.path(), version: self.version() }, Note::Decided { path: self.path(), keep: Side::Follower, against: None }];
            c.head.offer = (self.roll(2) > 0).then(|| Offer { id: self.id(), whole: true, notes, puts: vec![Put { path: self.path(), base: None, new: self.version() }] });
            c
        }
    }

    /// The simulator checked the core on `MemDb`, so this must behave in the same way.
    #[test]
    fn same_as_in_the_simulator() {
        for seed in 0..60 {
            let dir = tempfile::tempdir().unwrap();
            let at = dir.path().join("records.db");
            assert!(Records::open(&at).unwrap().is_none());
            let (mut db, mut mem, mut dice) = (Records::create(&at).unwrap(), MemDb::default(), Dice(seed));
            for step in 0..60 {
                let change = dice.change();
                mem.apply(change.clone());
                db.commit(change).unwrap();
                match dice.roll(20) {
                    0 => db = Records::open(&at).unwrap().unwrap(),
                    1 => db.flush().unwrap(),
                    _ => {}
                }
                let again = Some(dice.id());
                assert_eq!(db.head().unwrap(), mem.head);
                assert_eq!(db.rows().unwrap(), mem.rows());
                assert_eq!(db.open_rows().unwrap(), mem.open_rows());
                assert_eq!(db.past().unwrap(), mem.past().cloned().collect::<Vec<_>>(), "seed {seed}, step {step}");
                assert_eq!(db.untold(again).unwrap(), mem.untold(again));
                assert_eq!(db.points().unwrap(), mem.points().collect::<Vec<_>>());
                assert_eq!(db.first_point().unwrap(), mem.points().next());
                for (p, h) in (0..5).map(|_| (dice.path(), dice.hash())) {
                    assert_eq!(db.had(&p, &h).unwrap(), mem.had(&p, &h));
                    assert_eq!(db.row(&p).unwrap(), mem.row(&p))
                }
            }
        }
    }
}

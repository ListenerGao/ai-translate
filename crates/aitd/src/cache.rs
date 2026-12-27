use rusqlite::{Connection, OptionalExtension, params};
use std::{
    fs,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub struct Cache {
    db: Connection,
    writes: u64,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl Cache {
    pub fn open(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        let db = Connection::open(path)?;
        db.execute_batch("PRAGMA busy_timeout=5000;
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL;
            CREATE TABLE IF NOT EXISTS translations (key TEXT PRIMARY KEY, text TEXT NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS translations_at ON translations(at);")?;
        let cache = Self { db, writes: 0 };
        cache.prune()?;
        Ok(cache)
    }

    fn prune(&self) -> rusqlite::Result<()> {
        self.db.execute("DELETE FROM translations WHERE key IN (SELECT key FROM translations ORDER BY at DESC LIMIT -1 OFFSET 100000)",[])?;
        Ok(())
    }

    pub fn get_many(&mut self, keys: &[String]) -> Vec<Option<String>> {
        if keys.is_empty() {
            return Vec::new();
        }
        let mut results = Vec::with_capacity(keys.len());
        let mut hit_indices = Vec::new();
        for (idx, key) in keys.iter().enumerate() {
            let found = self
                .db
                .prepare_cached("SELECT text FROM translations WHERE key=?")
                .and_then(|mut stmt| stmt.query_row([key], |r| r.get::<_, String>(0)).optional())
                .ok()
                .flatten();
            if found.is_some() {
                hit_indices.push(idx);
            }
            results.push(found);
        }
        if !hit_indices.is_empty()
            && let Ok(tx) = self.db.transaction()
        {
            let ts = now();
            if let Ok(mut stmt) = tx.prepare_cached("UPDATE translations SET at=? WHERE key=?") {
                for idx in hit_indices {
                    let _ = stmt.execute(params![ts, &keys[idx]]);
                }
            }
            let _ = tx.commit();
        }
        results
    }

    pub fn put(&mut self, key: &str, text: &str) -> rusqlite::Result<()> {
        let mut stmt = self
            .db
            .prepare_cached("INSERT OR REPLACE INTO translations(key,text,at) VALUES (?,?,?)")?;
        stmt.execute(params![key, text, now()])?;
        drop(stmt);
        self.writes += 1;
        if self.writes.is_multiple_of(200) {
            self.prune()?;
        }
        Ok(())
    }

    pub fn size(&self) -> rusqlite::Result<i64> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT COUNT(*) FROM translations")?;
        stmt.query_row([], |r| r.get(0))
    }
}

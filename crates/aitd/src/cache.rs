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
        db.execute_batch("PRAGMA journal_mode=WAL;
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

    pub fn get(&self, key: &str) -> rusqlite::Result<Option<String>> {
        let result = self
            .db
            .query_row("SELECT text FROM translations WHERE key=?", [key], |r| {
                r.get(0)
            })
            .optional()?;
        if result.is_some() {
            self.db.execute(
                "UPDATE translations SET at=? WHERE key=?",
                params![now(), key],
            )?;
        }
        Ok(result)
    }

    pub fn put(&mut self, key: &str, text: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO translations(key,text,at) VALUES (?,?,?)",
            params![key, text, now()],
        )?;
        self.writes += 1;
        if self.writes.is_multiple_of(200) {
            self.prune()?;
        }
        Ok(())
    }

    pub fn size(&self) -> rusqlite::Result<i64> {
        self.db
            .query_row("SELECT COUNT(*) FROM translations", [], |r| r.get(0))
    }
}

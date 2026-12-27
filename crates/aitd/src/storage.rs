use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::Mutex,
};
use tempfile::NamedTempFile;

pub fn write(path: &Path, data: &str) -> io::Result<()> {
    let mut file = NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(data.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub fn new_key() -> io::Result<String> {
    use std::fmt::Write;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("无法生成密钥"))?;
    let mut key = String::with_capacity(64);
    for byte in bytes {
        write!(key, "{byte:02x}").unwrap();
    }
    Ok(key)
}

pub fn api_key(path: &Path) -> io::Result<String> {
    if let Ok(raw) = fs::read_to_string(path) {
        let existing = ait_core::trim(&raw);
        if !existing.is_empty() {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            return Ok(existing.into());
        }
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let key = new_key()?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    tmp.write_all(key.as_bytes())?;
    tmp.as_file().sync_all()?;
    match tmp.persist_noclobber(path) {
        Ok(_) => Ok(key),
        Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => {
            let raw = fs::read_to_string(path)?;
            let existing = ait_core::trim(&raw);
            if !existing.is_empty() {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
                Ok(existing.into())
            } else {
                // 已有空文件时原子替换
                err.file.persist(path).map_err(|e| e.error)?;
                Ok(key)
            }
        }
        Err(err) => Err(err.error),
    }
}

pub struct Log {
    path: std::path::PathBuf,
    lock: Mutex<()>,
}

impl Log {
    pub fn new(home: &Path) -> io::Result<Self> {
        let logs = home.join("logs");
        fs::create_dir_all(&logs)?;
        fs::set_permissions(&logs, fs::Permissions::from_mode(0o700))?;
        Ok(Self {
            path: logs.join("aitd.log"),
            lock: Mutex::new(()),
        })
    }

    pub fn event(&self, event: &str, fields: Value) {
        let _guard = self.lock.lock().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let mut line = json!({"event":event,"time":now});
        if let Some(map) = fields.as_object() {
            line.as_object_mut().unwrap().extend(map.clone());
        }
        let line = format!("{line}\n");
        if self
            .path
            .metadata()
            .is_ok_and(|m| m.len() + line.len() as u64 > 5 * 1024 * 1024)
        {
            let _ = fs::rename(&self.path, self.path.with_extension("log.1"));
        }
        if let Ok(mut file) = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

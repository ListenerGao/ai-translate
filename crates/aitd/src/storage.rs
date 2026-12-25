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
    let mut file = fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    let key = fs::read_to_string(path)?;
    let key = key.trim();
    if !key.is_empty() {
        return Ok(key.into());
    }
    let key = new_key()?;
    file.write_all(key.as_bytes())?;
    Ok(key)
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

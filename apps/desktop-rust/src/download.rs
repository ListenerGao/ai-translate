use crate::client::Event;
use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use reqwest::{Client, Proxy, Url, header};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    os::unix::{fs::OpenOptionsExt, io::AsRawFd},
    path::Path,
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;

const REPO: &str = "IndexTeam/Index-Translate-2B-GGUF";
const DISK_MARGIN_BYTES: u64 = 64 * 1024 * 1024;

#[link(name = "CFNetwork", kind = "framework")]
unsafe extern "C" {
    fn CFNetworkCopySystemProxySettings() -> *mut NSDictionary;
}

#[derive(Debug, Clone, Default)]
struct SystemProxy {
    https_proxy: Option<String>,
    http_proxy: Option<String>,
    exceptions: Vec<String>,
}

fn read_system_proxy() -> Option<SystemProxy> {
    let raw = unsafe { CFNetworkCopySystemProxySettings() };
    let dict = unsafe { Retained::from_raw(raw) }?;
    let get_bool = |key: &str| -> bool {
        dict.objectForKey(&NSString::from_str(key))
            .and_then(|v| v.downcast::<NSNumber>().ok())
            .is_some_and(|n| n.integerValue() != 0)
    };
    let get_str = |key: &str| -> Option<String> {
        dict.objectForKey(&NSString::from_str(key))
            .and_then(|v| v.downcast::<NSString>().ok())
            .map(|s| s.to_string())
            .filter(|s| !s.trim().is_empty())
    };
    let get_port = |key: &str| -> Option<u16> {
        dict.objectForKey(&NSString::from_str(key))
            .and_then(|v| v.downcast::<NSNumber>().ok())
            .and_then(|n| u16::try_from(n.integerValue()).ok())
            .filter(|p| *p != 0)
    };
    let https_proxy = if get_bool("HTTPSEnable") {
        get_str("HTTPSProxy").map(|host| match get_port("HTTPSPort") {
            Some(port) => format!("http://{host}:{port}"),
            None => format!("http://{host}"),
        })
    } else {
        None
    };
    let http_proxy = if get_bool("HTTPEnable") {
        get_str("HTTPProxy").map(|host| match get_port("HTTPPort") {
            Some(port) => format!("http://{host}:{port}"),
            None => format!("http://{host}"),
        })
    } else {
        None
    };
    let mut exceptions = Vec::new();
    if let Some(arr) = dict
        .objectForKey(&NSString::from_str("ExceptionsList"))
        .and_then(|v| v.downcast::<NSArray>().ok())
    {
        for idx in 0..arr.count() {
            let item = arr.objectAtIndex(idx);
            if let Ok(s) = item.downcast::<NSString>() {
                exceptions.push(s.to_string());
            }
        }
    }
    Some(SystemProxy {
        https_proxy,
        http_proxy,
        exceptions,
    })
}

fn host_matches_exception(host: &str, pattern: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    let pat = pattern.trim().to_ascii_lowercase();
    if pat.is_empty() {
        return false;
    }
    if pat == "*" || host == pat {
        return true;
    }
    if let Some(suffix) = pat.strip_prefix("*.") {
        return host == suffix || host.ends_with(&format!(".{suffix}"));
    }
    if let Some(suffix) = pat.strip_prefix('.') {
        return host == suffix || host.ends_with(&format!(".{suffix}"));
    }
    false
}

fn env_proxy_for(scheme: &str) -> Option<String> {
    let keys: &[&str] = if scheme == "https" {
        &[
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
            "HTTP_PROXY",
            "http_proxy",
        ]
    } else {
        &["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]
    };
    for key in keys {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn resolve_proxy(target: &Url, env_proxy: Option<&str>, sys: Option<&SystemProxy>) -> Option<Url> {
    let host = target.host_str()?;
    if matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]") {
        return None;
    }
    if let Some(raw) = env_proxy {
        return Url::parse(raw)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"));
    }
    let sys = sys?;
    if sys
        .exceptions
        .iter()
        .any(|pat| host_matches_exception(host, pat))
    {
        return None;
    }
    let raw = if target.scheme() == "https" {
        sys.https_proxy.as_deref().or(sys.http_proxy.as_deref())
    } else {
        sys.http_proxy.as_deref()
    }?;
    Url::parse(raw).ok()
}

fn free_disk_bytes(path: &Path) -> Option<u64> {
    let cstr = std::ffi::CString::new(path.to_string_lossy().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cstr.as_ptr(), &mut stat) } == 0 {
        Some(stat.f_bavail as u64 * stat.f_frsize as u64)
    } else {
        None
    }
}

fn client() -> Result<Client, String> {
    let sys = read_system_proxy();
    let proxy = Proxy::custom(move |target| {
        let env_val = env_proxy_for(target.scheme());
        resolve_proxy(target, env_val.as_deref(), sys.as_ref())
    });
    Client::builder()
        .proxy(proxy)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.url().scheme() != "https" || attempt.previous().len() > 10 {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|_| "无法初始化下载器".into())
}

pub fn validate_mirror(endpoint: &str) -> Result<String, String> {
    url(endpoint)
}

fn url(endpoint: &str) -> Result<String, String> {
    let value =
        Url::parse(endpoint.trim().trim_end_matches('/')).map_err(|_| "镜像地址格式不对")?;
    if value.scheme() != "https"
        || value.host_str().is_none()
        || value.query().is_some()
        || value.fragment().is_some()
        || !value.username().is_empty()
        || value.password().is_some()
    {
        return Err("请输入 HTTPS 镜像地址".into());
    }
    Ok(value.to_string().trim_end_matches('/').to_owned())
}

pub fn valid_quant(name: &str) -> bool {
    (1..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn models(entries: &Value) -> Vec<Value> {
    entries
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry["path"]
                .as_str()?
                .strip_prefix("Index-Translate-2B.")?
                .strip_suffix(".gguf")?;
            let hash = entry["lfs"]["oid"].as_str()?;
            let size = entry["lfs"]["size"].as_u64()?;
            if !valid_quant(name)
                || size == 0
                || hash.len() != 64
                || !hash
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return None;
            }
            Some(json!({"quant":name,"size":size,"sha256":hash}))
        })
        .collect()
}

pub async fn list(endpoint: &str) -> Result<Vec<Value>, String> {
    let endpoint = url(endpoint)?;
    let response = client()?
        .get(format!("{endpoint}/api/models/{REPO}/tree/main"))
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|_| "无法获取模型列表")?;
    if !response.status().is_success() {
        return Err(format!("模型列表返回 HTTP {}", response.status().as_u16()));
    }
    let entries = response
        .json::<Value>()
        .await
        .map_err(|_| "模型列表格式不对")?;
    let files = models(&entries);
    if files.is_empty() {
        return Err("没有可校验的模型文件".into());
    }
    Ok(files)
}

fn verify(file: &mut fs::File, expected: &str) -> Result<(), String> {
    use std::io::Seek;
    file.rewind().map_err(|_| "无法校验模型")?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let size = file.read(&mut buffer).map_err(|_| "无法校验模型")?;
        if size == 0 {
            break;
        }
        hash.update(&buffer[..size]);
    }
    let hex = hash
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if hex != expected {
        file.set_len(0)
            .map_err(|_| "模型校验失败，无法重置下载文件")?;
        return Err("模型校验失败，请重新下载".into());
    }
    Ok(())
}

pub async fn download(
    endpoint: &str,
    home: &Path,
    name: &str,
    events: UnboundedSender<Event>,
) -> Result<(), String> {
    let endpoint = url(endpoint)?;
    let entry = list(&endpoint)
        .await?
        .into_iter()
        .find(|item| item["quant"] == name)
        .ok_or("没有这个模型版本")?;
    let size = entry["size"].as_u64().unwrap();
    let hash = entry["sha256"].as_str().unwrap();
    let filename = format!("Index-Translate-2B.{name}.gguf");
    let request = client()?.get(format!("{endpoint}/{REPO}/resolve/main/{filename}"));
    transfer(request, home, &filename, size, hash, events).await
}

async fn transfer(
    request: reqwest::RequestBuilder,
    home: &Path,
    filename: &str,
    size: u64,
    hash: &str,
    events: UnboundedSender<Event>,
) -> Result<(), String> {
    let dir = home.join("models");
    fs::create_dir_all(&dir).map_err(|_| "无法创建模型目录")?;
    let final_path = dir.join(filename);
    if final_path.exists() {
        return Err("模型已存在".into());
    }
    let part = dir.join(format!("{filename}.part"));
    let mut file = fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&part)
        .map_err(|_| "无法写入下载文件")?;
    // 保持锁直到校验和发布都结束，避免同时下载或校验同一个 .part。
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("此模型正在下载或校验".into());
    }
    if final_path.exists() {
        return Err("模型已存在".into());
    }
    let mut written = file.metadata().map_err(|_| "无法读取下载进度")?.len();
    if written > size {
        file.set_len(0).map_err(|_| "下载文件无法重置")?;
        written = 0;
    }
    if written < size {
        let remaining = size - written;
        let required = if size > DISK_MARGIN_BYTES {
            remaining.saturating_add(DISK_MARGIN_BYTES)
        } else {
            remaining
        };
        if let Some(free) = free_disk_bytes(&dir)
            && free < required
        {
            return Err("磁盘空间不足，请先清理空间后再下载".into());
        }
        let request = if written > 0 {
            request.header(header::RANGE, format!("bytes={written}-"))
        } else {
            request
        };
        let mut response = request.send().await.map_err(|_| "模型下载连接失败")?;
        match response.status().as_u16() {
            200 => {
                file.set_len(0).map_err(|_| "下载文件无法重置")?;
                written = 0;
            }
            206 if response
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|s| s.to_str().ok())
                .is_some_and(|s| s == format!("bytes {written}-{}/{size}", size - 1)) => {}
            status => return Err(format!("下载地址返回 HTTP {status}")),
        }
        while let Some(bytes) = response
            .chunk()
            .await
            .map_err(|_| "下载中断，可再次点击继续")?
        {
            if written.saturating_add(bytes.len() as u64) > size {
                return Err("模型文件大小不符".into());
            }
            file.write_all(&bytes)
                .map_err(|_| "写入失败，请检查磁盘空间")?;
            written += bytes.len() as u64;
            let _ = events.send(Event::DownloadProgress(written, size));
        }
    }
    if written != size {
        return Err("文件未下载完整".into());
    }
    file.sync_all().map_err(|_| "保存模型失败")?;
    let expected = hash.to_string();
    let _locked = tokio::task::spawn_blocking(move || {
        verify(&mut file, &expected)?;
        Ok::<_, String>(file)
    })
    .await
    .map_err(|_| "校验失败")??;
    fs::hard_link(&part, &final_path).map_err(|_| "无法保存模型，检查是否已有同名文件")?;
    let _ = fs::remove_file(part);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_valid_model_files() {
        let files = json!([{"path":"Index-Translate-2B.Q4_K_M.gguf","lfs":{"size":100,"oid":"a".repeat(64)}},
            {"path":"../file.gguf","lfs":{"size":100,"oid":"a".repeat(64)}},{"path":"Index-Translate-2B.Q8_0.gguf","lfs":{"size":100,"oid":"bad"}}]);
        assert_eq!(models(&files).len(), 1);
        assert!(url("http://example.org").is_err());
        assert!(url("https://example.org/x?query").is_err());
        assert_eq!(url("https://example.org/").unwrap(), "https://example.org");
    }

    #[test]
    fn system_proxy_and_exceptions() {
        let sys = SystemProxy {
            https_proxy: Some("http://127.0.0.1:7890".into()),
            http_proxy: Some("http://127.0.0.1:7891".into()),
            exceptions: vec!["*.local".into(), "mirror.internal".into()],
        };
        let hf = Url::parse("https://huggingface.co/file").unwrap();
        assert_eq!(
            resolve_proxy(&hf, None, Some(&sys)).unwrap().as_str(),
            "http://127.0.0.1:7890/"
        );
        assert_eq!(
            resolve_proxy(&hf, Some("http://127.0.0.1:8888"), Some(&sys))
                .unwrap()
                .as_str(),
            "http://127.0.0.1:8888/"
        );
        let local = Url::parse("http://127.0.0.1:8790/health").unwrap();
        assert!(resolve_proxy(&local, Some("http://127.0.0.1:8888"), Some(&sys)).is_none());
        let excluded = Url::parse("https://nas.local/model").unwrap();
        assert!(resolve_proxy(&excluded, None, Some(&sys)).is_none());
        let excluded2 = Url::parse("https://mirror.internal/model").unwrap();
        assert!(resolve_proxy(&excluded2, None, Some(&sys)).is_none());
    }

    #[tokio::test]
    async fn interrupted_transfer_resumes_and_rejects_bad_hash() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for (range, reply) in [
                ("", "200 OK\r\nContent-Length: 8\r\n\r\nABCD"),
                (
                    "bytes=4-",
                    "206 Partial Content\r\nContent-Range: bytes 4-7/8\r\nContent-Length: 4\r\n\r\nEFGH",
                ),
                ("", "200 OK\r\nContent-Length: 8\r\n\r\nBAD_DATA"),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut data = [0; 1024];
                let size = stream.read(&mut data).unwrap();
                let request = String::from_utf8_lossy(&data[..size]).to_lowercase();
                if !range.is_empty() {
                    assert!(request.contains(&format!("range: {range}")));
                }
                write!(stream, "HTTP/1.1 {reply}").unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let hash = Sha256::digest(b"ABCDEFGH")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let fetch = |name: &'static str| {
            transfer(
                client().unwrap().get(&url),
                dir.path(),
                name,
                8,
                &hash,
                tx.clone(),
            )
        };
        assert!(fetch("test.gguf").await.is_err());
        assert_eq!(
            fs::read(dir.path().join("models/test.gguf.part")).unwrap(),
            b"ABCD"
        );
        fetch("test.gguf").await.unwrap();
        assert_eq!(
            fs::read(dir.path().join("models/test.gguf")).unwrap(),
            b"ABCDEFGH"
        );
        assert!(fetch("bad.gguf").await.is_err());
        assert!(!dir.path().join("models/bad.gguf").exists());
        server.join().unwrap();
    }
}

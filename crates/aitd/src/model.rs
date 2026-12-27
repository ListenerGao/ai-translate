use crate::storage;
use ait_core::{DEFAULT_MODEL_ID, ErrorCode, Segment, endpoint, glossary::Entry, translation};
use reqwest::Client;
use serde_json::{Value, json};
use std::{
    env, fs,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
    sync::{Mutex, RwLock},
    time::{sleep, timeout},
};

#[derive(Clone)]
pub struct Failure {
    pub code: ErrorCode,
    pub detail: String,
}

impl Failure {
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
    pub fn message(&self) -> String {
        let message = match self.code {
            ErrorCode::Server => "模型服务出错",
            ErrorCode::Invalid => "译文不合格，保留原文",
            ErrorCode::Timeout => "翻译超时",
            ErrorCode::Unauthorized => "模型服务的密钥不对",
            ErrorCode::Unreachable => "连不上模型服务",
            ErrorCode::NoKey => "缺少模型服务的密钥",
            ErrorCode::Endpoint => "模型服务地址不对",
        };
        if self.detail.is_empty() {
            message.into()
        } else {
            format!("{message}：{}", self.detail)
        }
    }
}

type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone)]
struct Connection {
    url: String,
    key: String,
}

impl Connection {
    async fn complete(&self, client: &Client, prompt: String) -> Result<String> {
        let response=client.post(format!("{}/v1/chat/completions",self.url))
            .bearer_auth(&self.key).timeout(Duration::from_secs(30))
            .json(&json!({"model":DEFAULT_MODEL_ID,"messages":[{"role":"user","content":prompt}],
                "temperature":0,"max_tokens":1024,"chat_template_kwargs":{"enable_thinking":false}}))
            .send().await.map_err(|err|if err.is_timeout(){Failure::new(ErrorCode::Timeout,"")}else{Failure::new(ErrorCode::Unreachable,"")})?;
        match response.status().as_u16() {
            401 | 403 => return Err(Failure::new(ErrorCode::Unauthorized, "")),
            200..=299 => {}
            status => return Err(Failure::new(ErrorCode::Server, format!("HTTP {status}"))),
        }
        let data: Value = response.json().await.map_err(|err| {
            if err.is_timeout() {
                Failure::new(ErrorCode::Timeout, "")
            } else {
                Failure::new(ErrorCode::Server, "返回的不是 JSON")
            }
        })?;
        data["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Failure::new(ErrorCode::Server, "返回格式不对"))
    }
}

fn valid_quant(name: &str) -> bool {
    (1..=32).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub fn models(home: &Path) -> Vec<Value> {
    let mut entries = Vec::new();
    if let Ok(files) = fs::read_dir(home.join("models")) {
        for file in files.flatten() {
            let filename = file.file_name();
            let Some(name) = filename
                .to_str()
                .and_then(|s| s.strip_prefix("Index-Translate-2B."))
                .and_then(|s| s.strip_suffix(".gguf"))
            else {
                continue;
            };
            if valid_quant(name)
                && let Ok(meta) = file.metadata()
                && meta.is_file()
            {
                entries.push(json!({"quant":name,"size":meta.len()}));
            }
        }
    }
    entries.sort_by_key(|value| value["size"].as_u64());
    entries
}

fn settings(home: &Path) -> Value {
    fs::read_to_string(home.join("settings.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn choose(home: &Path) -> std::result::Result<(String, bool), String> {
    if let Ok(name) = env::var("AIT_QUANT")
        && !name.is_empty()
    {
        if !valid_quant(&name) {
            return Err("AIT_QUANT 格式不对".into());
        }
        return Ok((name, true));
    }
    let saved = settings(home);
    let name = saved["quant"]
        .as_str()
        .filter(|s| valid_quant(s))
        .unwrap_or("Q8_0");
    let files = models(home);
    for candidate in [name, "Q8_0", "Q4_K_M"] {
        if files.iter().any(|m| m["quant"] == candidate) {
            return Ok((candidate.into(), false));
        }
    }
    Ok((
        files
            .last()
            .and_then(|v| v["quant"].as_str())
            .unwrap_or(name)
            .into(),
        false,
    ))
}

struct Process {
    child: Child,
    connection: Connection,
}

struct Runtime {
    quant: String,
    process: Option<Process>,
    failures: Vec<Instant>,
}

pub struct Model {
    client: Client,
    external: Option<Connection>,
    home: PathBuf,
    port: u16,
    pinned: bool,
    idle: Duration,
    runtime: Mutex<Runtime>,
    last_use: std::sync::Mutex<Instant>,
    child_pid: std::sync::atomic::AtomicI32,
    closing: std::sync::atomic::AtomicBool,
    // 模型切换等已开始的请求结束，后续请求等新模型就绪。
    access: RwLock<()>,
    state: std::sync::Mutex<Value>,
}

impl Model {
    pub fn new(home: &Path, key: &str) -> std::result::Result<Arc<Self>, String> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve("localhost", SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .build()
            .map_err(|_| "无法初始化本机 HTTP 客户端")?;
        let external = env::var("AIT_MODEL_URL")
            .ok()
            .map(|input| {
                endpoint::local(&input).map(|url| Connection {
                    url,
                    key: key.into(),
                })
            })
            .transpose()?;
        let (quant, pinned) = choose(home)?;
        let port = env::var("AIT_LLAMA_PORT")
            .unwrap_or_else(|_| "8791".into())
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or("模型端口不对")?;
        let idle = env::var("AIT_IDLE_MINUTES")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 1e6)
            .unwrap_or(30.0);
        let state = json!({"model":DEFAULT_MODEL_ID,"quant":quant,"state":"stopped"});
        Ok(Arc::new(Self {
            client,
            external,
            home: home.into(),
            port,
            pinned,
            idle: Duration::from_secs_f64(idle * 60.0),
            runtime: Mutex::new(Runtime {
                quant,
                process: None,
                failures: Vec::new(),
            }),
            last_use: std::sync::Mutex::new(Instant::now()),
            child_pid: std::sync::atomic::AtomicI32::new(0),
            closing: std::sync::atomic::AtomicBool::new(false),
            access: RwLock::new(()),
            state: std::sync::Mutex::new(state),
        }))
    }

    fn set_status(&self, quant: &str, status: &str, detail: Option<&str>) {
        let mut state = json!({"model":DEFAULT_MODEL_ID,"quant":quant,"state":status});
        if let Some(message) = detail {
            state["detail"] = json!(message);
        }
        *self.state.lock().unwrap() = state;
    }

    pub async fn status(&self) -> Value {
        if let Some(connection) = &self.external {
            let response = self
                .client
                .get(format!("{}/health", connection.url))
                .timeout(Duration::from_secs(1))
                .send()
                .await;
            return match response {
                Ok(res) if res.status().is_success() => {
                    json!({"model":DEFAULT_MODEL_ID,"state":"ready"})
                }
                Ok(res) => {
                    json!({"model":DEFAULT_MODEL_ID,"state":"error","detail":format!("模型服务返回 HTTP {}",res.status().as_u16())})
                }
                Err(_) => {
                    json!({"model":DEFAULT_MODEL_ID,"state":"error","detail":"连不上模型服务"})
                }
            };
        }
        self.state.lock().unwrap().clone()
    }

    fn model_file(&self, name: &str) -> PathBuf {
        self.home
            .join("models")
            .join(format!("Index-Translate-2B.{name}.gguf"))
    }

    async fn launch(&self, quant: &str) -> Result<Process> {
        let file = self.model_file(quant);
        let failure = |detail: &str| Failure::new(ErrorCode::Server, detail);
        if !file.is_file() {
            return Err(failure(&format!(
                "模型文件不存在，路径为 {}。请在桌面应用的「设置 → 模型」中下载；从源码安装的，请运行 scripts/download-model.sh",
                file.display()
            )));
        }
        let run = self.home.join("run");
        let keyfile = run.join("llama-server.key");
        let pidfile = run.join("llama-server.pid");
        fs::create_dir_all(&run).map_err(|_| failure("无法创建模型运行目录"))?;
        recover(&pidfile, &keyfile).await;
        let socket =
            std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, self.port)).map_err(|_| {
                failure(&format!(
                    "端口 {} 被占用（可能还开着 scripts/start-model.sh），先停掉它",
                    self.port
                ))
            })?;
        drop(socket);
        let key = storage::new_key().map_err(|_| failure("无法生成模型密钥"))?;
        storage::write(&keyfile, &key).map_err(|_| failure("无法保存模型密钥"))?;
        let command = env::var("AIT_LLAMA_SERVER").unwrap_or_else(|_| "llama-server".into());
        let mut child = Command::new(&command)
            .arg("-m")
            .arg(&file)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &self.port.to_string(),
                "-c",
                "16384",
                "-np",
                "4",
                "-ngl",
                "99",
                "--cache-ram",
                "0",
                "--reasoning",
                "off",
                "--chat-template-kwargs",
                r#"{"enable_thinking":false}"#,
                "--api-key-file",
            ])
            .arg(&keyfile)
            .args(["--alias", DEFAULT_MODEL_ID])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    failure(&format!("找不到 {command}：先运行 brew install llama.cpp"))
                } else {
                    failure("模型服务启动失败")
                }
            })?;
        // 只保留已知的启动错误标识，避免把模型输出、请求或密钥写入日志。
        let mut stderr = child.stderr.take().unwrap();
        let diagnostic = tokio::spawn(async move {
            let mut tail = Vec::new();
            let mut buffer = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buffer).await {
                if n == 0 {
                    break;
                }
                tail.extend_from_slice(&buffer[..n]);
                if tail.len() > 8192 {
                    tail.drain(..tail.len() - 8192);
                }
            }
            let text = String::from_utf8_lossy(&tail);
            [
                "failed to load model weights",
                "failed to load model",
                "error loading model",
                "Metal library not found",
            ]
            .into_iter()
            .find(|code| text.contains(code))
        });
        let pid = child.id().unwrap_or(0) as i32;
        self.child_pid
            .store(pid, std::sync::atomic::Ordering::Release);
        storage::write(&pidfile, &pid.to_string()).map_err(|_| failure("无法记录模型进程"))?;
        let url = format!("http://127.0.0.1:{}", self.port);
        let ready = timeout(Duration::from_secs(60), async {
            loop {
                if self.closing.load(std::sync::atomic::Ordering::Acquire) {
                    if pid > 1 {
                        terminate(pid);
                    }
                    let _ = child.kill().await;
                    return Err(failure("服务正在停止"));
                }
                if !matches!(child.try_wait(), Ok(None)) {
                    let detail = timeout(Duration::from_millis(200), diagnostic)
                        .await
                        .ok()
                        .and_then(|v| v.ok())
                        .flatten()
                        .unwrap_or("进程退出");
                    return Err(failure(&format!("模型服务启动失败：{detail}")));
                }
                if self
                    .client
                    .get(format!("{url}/health"))
                    .timeout(Duration::from_secs(1))
                    .send()
                    .await
                    .is_ok_and(|r| r.status().is_success())
                {
                    return Ok(());
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(|_| failure("模型服务启动超时"))?;
        ready?;
        Ok(Process {
            child,
            connection: Connection { url, key },
        })
    }

    fn cleanup(&self) {
        let _ = fs::remove_file(self.home.join("run/llama-server.key"));
        let _ = fs::remove_file(self.home.join("run/llama-server.pid"));
    }

    async fn start(&self, runtime: &mut Runtime) -> Result<Connection> {
        if self.closing.load(std::sync::atomic::Ordering::Acquire) {
            return Err(Failure::new(ErrorCode::Server, "本机服务正在停止"));
        }
        if let Some(process) = &mut runtime.process {
            if matches!(process.child.try_wait(), Ok(None)) {
                return Ok(process.connection.clone());
            }
            runtime.process = None;
            self.child_pid
                .store(0, std::sync::atomic::Ordering::Release);
            self.cleanup();
        }
        runtime
            .failures
            .retain(|time| time.elapsed() < Duration::from_secs(60));
        if runtime.failures.len() >= 3 {
            let state = self.state.lock().unwrap();
            return Err(Failure::new(
                ErrorCode::Server,
                state["detail"].as_str().unwrap_or("模型服务连续启动失败"),
            ));
        }
        self.set_status(&runtime.quant, "starting", None);
        match self.launch(&runtime.quant).await {
            Ok(process) => {
                let connection = process.connection.clone();
                runtime.process = Some(process);
                runtime.failures.clear();
                *self.last_use.lock().unwrap() = Instant::now();
                self.set_status(&runtime.quant, "ready", None);
                Ok(connection)
            }
            Err(err) => {
                self.child_pid
                    .store(0, std::sync::atomic::Ordering::Release);
                self.cleanup();
                runtime.failures.push(Instant::now());
                self.set_status(&runtime.quant, "error", Some(&err.detail));
                Err(err)
            }
        }
    }

    pub fn mark_starting(&self) {
        let mut state = self.state.lock().unwrap();
        if self.external.is_none() && matches!(state["state"].as_str(), Some("stopped" | "error")) {
            state["state"] = json!("starting");
            if let Some(map) = state.as_object_mut() {
                map.remove("detail");
            }
        }
    }

    pub async fn preload(&self) {
        if self.external.is_some() {
            return;
        }
        let _access = self.access.read().await;
        let mut runtime = self.runtime.lock().await;
        runtime.failures.clear();
        let _ = self.start(&mut runtime).await;
    }

    pub async fn translate(
        &self,
        segment: &Segment,
        source: &str,
        target: &str,
        terms: &[Entry],
    ) -> Result<String> {
        let _access = self.access.read().await;
        let connection = if let Some(external) = &self.external {
            external.clone()
        } else {
            let mut runtime = self.runtime.lock().await;
            self.start(&mut runtime).await?
        };
        let result = translation::translate(segment, source, target, terms, |prompt| {
            connection.complete(&self.client, prompt)
        })
        .await;
        if self.external.is_none() && result.is_ok() {
            *self.last_use.lock().unwrap() = Instant::now();
        }
        result.map_err(|err| match err {
            translation::Failure::Model(error)
                if error.code == ErrorCode::Unreachable && self.external.is_none() =>
            {
                Failure::new(ErrorCode::Server, "模型服务意外退出，下次请求会重新启动")
            }
            translation::Failure::Model(error) => error,
            translation::Failure::Invalid(issue) => Failure::new(ErrorCode::Invalid, issue),
            translation::Failure::Prompt(_) => Failure::new(ErrorCode::Invalid, ""),
        })
    }

    async fn stop(&self, runtime: &mut Runtime) {
        if let Some(mut process) = runtime.process.take() {
            if let Some(pid) = process.child.id() {
                terminate(pid as i32);
            }
            if timeout(Duration::from_secs(5), process.child.wait())
                .await
                .is_err()
            {
                let _ = process.child.kill().await;
            }
            self.child_pid
                .store(0, std::sync::atomic::Ordering::Release);
            self.cleanup();
        }
        self.set_status(&runtime.quant, "stopped", None);
    }

    pub async fn monitor(&self) {
        if self.external.is_some() {
            return;
        }
        loop {
            sleep(Duration::from_millis(500)).await;
            let Ok(_access) = self.access.try_write() else {
                continue;
            };
            let mut runtime = self.runtime.lock().await;
            if let Some(process) = &mut runtime.process {
                if !matches!(process.child.try_wait(), Ok(None)) {
                    runtime.process = None;
                    self.child_pid
                        .store(0, std::sync::atomic::Ordering::Release);
                    self.cleanup();
                    self.set_status(
                        &runtime.quant,
                        "stopped",
                        Some("模型服务意外退出，下次请求会重新启动"),
                    );
                } else if !self.idle.is_zero()
                    && self.last_use.lock().unwrap().elapsed() >= self.idle
                {
                    self.stop(&mut runtime).await;
                }
            }
        }
    }

    pub async fn close(&self) {
        // 不阻塞等待 access.write()：先立刻给子进程发 SIGTERM 打断在途 HTTP 请求，避免退出卡死残留孤儿进程
        self.closing
            .store(true, std::sync::atomic::Ordering::Release);
        let pid = self.child_pid.load(std::sync::atomic::Ordering::Acquire);
        if pid > 1 {
            terminate(pid);
        }
        if let Ok(mut runtime) = timeout(Duration::from_secs(5), self.runtime.lock()).await {
            self.stop(&mut runtime).await;
        } else {
            if pid > 1 && unsafe { libc::kill(pid, 0) } == 0 {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
            self.child_pid
                .store(0, std::sync::atomic::Ordering::Release);
            self.cleanup();
        }
    }

    pub fn list(&self) -> Value {
        json!({"current":self.state.lock().unwrap()["quant"],"pinned":self.pinned,"models":models(&self.home)})
    }

    pub async fn manage(
        &self,
        name: &str,
        delete: bool,
    ) -> std::result::Result<Value, (u16, &'static str, String)> {
        if self.external.is_some() {
            return Err((
                409,
                "external-model",
                "连的是外部模型服务（AIT_MODEL_URL），不管理模型文件".into(),
            ));
        }
        if !valid_quant(name) {
            return Err((
                400,
                "bad-request",
                "量化版本名只能是字母、数字和下划线，如 Q8_0".into(),
            ));
        }
        let _access = self.access.write().await;
        let mut runtime = self.runtime.lock().await;
        if !delete && self.pinned {
            return Err((
                409,
                "pinned",
                format!(
                    "量化版本由环境变量 AIT_QUANT 固定为 {}，不能切换",
                    runtime.quant
                ),
            ));
        }
        if delete && runtime.quant == name {
            return Err((409, "in-use", format!("{name} 正在使用，不能删除")));
        }
        let file = self.model_file(name);
        if !file.is_file() {
            return Err((404, "not-found", format!("本机没有 {name} 的模型文件")));
        }
        if delete {
            fs::remove_file(file).map_err(|_| (500, "internal", "删除模型失败".into()))?;
            return Ok(self.list());
        }
        if runtime.quant != name {
            self.stop(&mut runtime).await;
            let old = std::mem::replace(&mut runtime.quant, name.into());
            runtime.failures.clear();
            let result = self.start(&mut runtime).await;
            let mut saved = settings(&self.home);
            saved["quant"] = json!(name);
            let data = format!("{}\n", serde_json::to_string_pretty(&saved).unwrap());
            let failure = match result {
                Err(error) => Some(error.detail),
                Ok(_) if storage::write(&self.home.join("settings.json"), &data).is_err() => {
                    Some("无法保存模型设置".into())
                }
                _ => None,
            };
            if let Some(detail) = failure {
                self.stop(&mut runtime).await;
                runtime.quant = old.clone();
                runtime.failures.clear();
                let _ = self.start(&mut runtime).await;
                return Err((
                    500,
                    "switch-failed",
                    format!("换成 {name} 失败，已退回 {old}：{detail}"),
                ));
            }
        } else if runtime.process.is_none() {
            runtime.failures.clear();
            if let Err(error) = self.start(&mut runtime).await {
                return Err((
                    500,
                    "switch-failed",
                    format!("启动 {name} 失败：{}", error.detail),
                ));
            }
        }
        let mut value = self.list();
        value["model"] = self.status().await;
        Ok(value)
    }
}

fn terminate(pid: i32) {
    // 仅对自己启动或核对过命令行的模型进程发送 SIGTERM。
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
}

async fn recover(pidfile: &Path, keyfile: &Path) {
    let Some(pid) = fs::read_to_string(pidfile)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .filter(|pid| *pid > 1)
    else {
        return;
    };
    let Ok(output) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "args="])
        .output()
        .await
    else {
        return;
    };
    if !output.status.success() {
        return;
    }
    let args = String::from_utf8_lossy(&output.stdout);
    if !args.contains(&format!(
        "--api-key-file {} --alias {DEFAULT_MODEL_ID}",
        keyfile.display()
    )) {
        return;
    }
    terminate(pid);
    for _ in 0..50 {
        if unsafe { libc::kill(pid, 0) } != 0 {
            return;
        }
        sleep(Duration::from_millis(100)).await;
    }
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
    for _ in 0..10 {
        if unsafe { libc::kill(pid, 0) } != 0 {
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
}

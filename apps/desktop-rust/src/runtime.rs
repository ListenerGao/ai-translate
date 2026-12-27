use crate::client::Aitd;
use std::{
    env,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub fn home() -> PathBuf {
    env::var_os("AIT_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::home_dir()
                .unwrap()
                .join("Library/Application Support/ai-translate")
        })
}

pub fn check_service() -> Result<(), String> {
    if env::var_os("AIT_HOME").is_none() || env::var_os("AIT_URL").is_none() {
        return Err("请先为检查指定独立的 AIT_HOME 和 AIT_URL".into());
    }
    let rt = tokio::runtime::Runtime::new().map_err(|_| "无法启动运行时")?;
    rt.block_on(async {
        let host = Host::start(None).await?;
        let mut translation = crate::data::Translation::default();
        let segments = translation.begin("A small step forward.", "en", "zh")?;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        host.client.translate(segments, "en", "zh", tx).await?;
        while let Some(event) = rx.recv().await {
            if let crate::client::Event::Row(index, result) = event {
                translation.update(index, Ok(result?));
            }
        }
        if translation.done() != 1 {
            return Err("没有收到译文".into());
        }
        println!("检查通过，收到 1 段译文");
        Ok(())
    })
}

pub fn isolated() -> bool {
    env::var_os("AIT_HOME").is_some()
        || env::var_os("AIT_URL").is_some()
        || env::args()
            .any(|arg| matches!(arg.as_str(), "--snapshot" | "--probe" | "--check-service"))
}

fn candidates(start: u16, saved: Option<u16>) -> Vec<u16> {
    let mut ports = (start..=start.saturating_add(9)).collect::<Vec<_>>();
    if let Some(port) = saved.filter(|port| *port != 0) {
        ports.retain(|value| *value != port);
        ports.insert(0, port);
    }
    ports
}

fn free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

fn helpers() -> Option<PathBuf> {
    let executable = env::current_exe().ok()?;
    let dir = executable.parent()?;
    let bundled = dir.parent()?.join("Helpers");
    if bundled.join("aitd").is_file() {
        Some(bundled)
    } else if dir.join("aitd").is_file() {
        Some(dir.into())
    } else {
        None
    }
}

fn agent_target() -> String {
    format!("gui/{}/com.listenergao.ai-translate.aitd", unsafe {
        libc::getuid()
    })
}

fn launchctl(args: &[&str]) -> bool {
    Command::new("/bin/launchctl")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|result| result.success())
}

pub struct Host {
    pub client: Aitd,
    pub port: u16,
    process: Option<Child>,
    agent: bool,
}

impl Host {
    pub async fn start(saved: Option<u16>) -> Result<Self, String> {
        let home = home();
        let address = match env::var("AIT_URL") {
            Ok(address) => address,
            Err(_) if isolated() => {
                let port =
                    env::var("AIT_PORT").map_err(|_| "隔离模式请设置 AIT_URL 或 AIT_PORT")?;
                format!("http://127.0.0.1:{port}")
            }
            Err(_) => "http://127.0.0.1:8790".into(),
        };
        let base = Aitd::new(&address, &home)?;
        let start = base
            .address
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse::<u16>().ok())
            .filter(|p| *p != 0)
            .ok_or("端口格式不对")?;
        let explicit = env::var_os("AIT_URL").is_some();
        let ports = if explicit {
            vec![start]
        } else {
            candidates(start, saved)
        };
        let mut available = None;
        let agent = !isolated() && launchctl(&["print", &agent_target()]);
        for port in ports {
            if free(port) {
                available.get_or_insert(port);
                continue;
            }
            let client = Aitd::new(&format!("http://127.0.0.1:{port}"), &home)?;
            if client.health().await.is_ok() && client.probe_status().await.is_ok() {
                return Ok(Self {
                    client,
                    port,
                    process: None,
                    agent: agent && port == 8790,
                });
            }
        }
        let port = available.ok_or("翻译服务端口已被占用")?;
        let client = Aitd::new(&format!("http://127.0.0.1:{port}"), &home)?;
        if agent && free(8790) && launchctl(&["kickstart", &agent_target()]) {
            let mut host = Self {
                client: Aitd::new("http://127.0.0.1:8790", &home)?,
                port: 8790,
                process: None,
                agent: true,
            };
            if host.wait_ready().await.is_ok() {
                // 仅在已有本地模型时立即触发模型加载，避免全新安装无模型时立刻进入 error 态。
                let has_models = host
                    .client
                    .call(reqwest::Method::GET, "/api/models", None)
                    .await
                    .ok()
                    .and_then(|v| v["models"].as_array().map(|a| !a.is_empty()))
                    .unwrap_or(false);
                if has_models {
                    let _ = host
                        .client
                        .call(reqwest::Method::POST, "/api/model/load", None)
                        .await;
                }
                return Ok(host);
            }
            if helpers().is_none() {
                return Err("无法启动本机服务".into());
            }
        }
        let dir = helpers().ok_or("未找到内置 aitd，请先启动本机服务")?;
        let llama = env::var_os("AIT_LLAMA_SERVER")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join("llama/llama-server"));
        let model_port = match env::var("AIT_LLAMA_PORT") {
            Ok(value) => value
                .parse()
                .ok()
                .filter(|p: &u16| *p != 0 && *p != port && free(*p)),
            Err(_) => {
                (port.saturating_add(1)..=port.saturating_add(20)).find(|p| *p != port && free(*p))
            }
        }
        .ok_or("没有可用的模型服务端口")?;
        let process = Command::new(dir.join("aitd"))
            .env("AIT_HOME", &home)
            .env("AIT_PORT", port.to_string())
            .env("AIT_LLAMA_PORT", model_port.to_string())
            .env("AIT_LLAMA_SERVER", llama)
            .env("AIT_EXIT_WITH_PARENT", "1")
            .env("AIT_PRELOAD_SECONDS", "10")
            .env("AIT_IDLE_MINUTES", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "本机服务启动失败")?;
        let mut host = Self {
            client,
            port,
            process: Some(process),
            agent: false,
        };
        host.wait_ready().await?;
        Ok(host)
    }

    async fn wait_ready(&mut self) -> Result<(), String> {
        for _ in 0..100 {
            if self
                .process
                .as_mut()
                .is_some_and(|child| child.try_wait().ok().flatten().is_some())
            {
                return Err("翻译服务提前退出".into());
            }
            if self.client.health().await.is_ok() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err("翻译服务启动超时".into())
    }

    pub fn managed(&self) -> bool {
        self.process.is_some() || self.agent
    }

    pub fn cli_path() -> Option<PathBuf> {
        helpers()
            .map(|dir| dir.join("ait"))
            .filter(|path| path.is_file())
    }

    pub fn install_cli_for_port(port: u16, target: &Path) -> Result<(), String> {
        let bin = Self::cli_path().ok_or("找不到内置命令行工具")?;
        Self::install_cli_with_bin(port, &bin, target)
    }

    fn install_cli_with_bin(port: u16, bin: &Path, target: &Path) -> Result<(), String> {
        let mut overwrite = false;
        if let Ok(meta) = target.symlink_metadata() {
            let is_ours = meta.file_type().is_file()
                && std::fs::read_to_string(target).is_ok_and(|content| {
                    content.contains("# 由 AI Translate 桌面应用安装的 ait 启动脚本")
                        || content.contains("# ai-translate ait 启动脚本")
                });
            if !is_ours {
                return Err("命令行入口已存在且不是 AI Translate 创建的，请先确认是否替换".into());
            }
            overwrite = true;
        }
        let parent = target.parent().ok_or("安装目录无效")?;
        std::fs::create_dir_all(parent).map_err(|_| "无法创建命令行目录")?;
        let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
        let script = format!(
            "#!/bin/sh\n# 由 AI Translate 桌面应用安装的 ait 启动脚本\nif [ -z \"$AIT_URL\" ]; then\n  port=$(defaults read com.listenergao.ai-translate.desktop aitdPort 2>/dev/null) || port={}\n  export AIT_URL=\"http://127.0.0.1:$port\"\nfi\nexec {} \"$@\"\n",
            port,
            quote(&bin.to_string_lossy())
        );
        crate::data::save_text(target, &script, overwrite)?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(target, std::fs::Permissions::from_mode(0o755))
            .map_err(|_| "无法设置命令行权限".into())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if self.agent {
            launchctl(&["kill", "SIGTERM", &agent_target()]);
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(6) && !free(self.port) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if let Some(mut child) = self.process.take() {
            drop(child.stdin.take());
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(4) {
                if child.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            // 先发正常终止信号，给模型进程清理时间。
            unsafe {
                libc::kill(child.id() as i32, libc::SIGTERM);
            }
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(4) {
                if child.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn candidates_prioritize_saved_port() {
        assert_eq!(
            candidates(8790, Some(8794)),
            [8794, 8790, 8791, 8792, 8793, 8795, 8796, 8797, 8798, 8799]
        );
        assert_eq!(candidates(65535, None), [65535]);
    }

    #[test]
    fn install_cli_overwrites_own_marker_and_protects_foreign() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("ait");
        let bin = dir.path().join("bin-ait");
        std::fs::write(&bin, b"#!/bin/sh\n").unwrap();
        Host::install_cli_with_bin(8790, &bin, &target).unwrap();
        // 旧版或同款自有启动脚本允许升级覆写
        Host::install_cli_with_bin(8792, &bin, &target).unwrap();
        assert!(
            std::fs::read_to_string(&target)
                .unwrap()
                .contains("port=8792")
        );
        // 非本项目脚本禁止覆盖
        let foreign = dir.path().join("foreign-ait");
        std::fs::write(&foreign, "#!/bin/sh\necho custom\n").unwrap();
        assert!(Host::install_cli_with_bin(8790, &bin, &foreign).is_err());
    }
}

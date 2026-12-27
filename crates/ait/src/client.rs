use crate::{Error, Options};
use ait_core::{DEFAULT_MODEL_ID, Segment, document::Translations, endpoint, trim};
use reqwest::{Client, Response};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env, fs,
    io::IsTerminal,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    time::Duration,
};

pub struct Connection {
    endpoint: String,
    client: Client,
    key: String,
    key_file: PathBuf,
}

#[derive(Default)]
pub struct Results {
    pub translated: Translations,
    pub errors: HashMap<String, String>,
}

impl Connection {
    pub fn connect() -> Result<Self, Error> {
        let home = env::var_os("AIT_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                env::home_dir().map(|dir| dir.join("Library/Application Support/ai-translate"))
            })
            .ok_or_else(|| Error::service("找不到数据目录"))?;
        let key_file = home.join("api-key");
        let key = fs::read_to_string(&key_file).map_err(|_| {
            Error::service(format!(
                "找不到密钥文件 {} ：先启动一次 aitd 生成",
                key_file.display()
            ))
        })?;
        if trim(&key).is_empty() {
            return Err(Error::service(format!(
                "密钥文件是空的：{}",
                key_file.display()
            )));
        }
        let address = env::var("AIT_URL").unwrap_or_else(|_| endpoint::DEFAULT.into());
        let endpoint =
            endpoint::local(&address).map_err(|s| Error::service(format!("服务地址不对：{s}")))?;
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .resolve("localhost", SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .build()
            .map_err(|_| Error::service("无法初始化本机 HTTP 客户端"))?;
        Ok(Self {
            endpoint,
            client,
            key: trim(&key).into(),
            key_file,
        })
    }

    fn transport(&self, error: reqwest::Error) -> Error {
        if error.is_timeout() {
            return Error::service(
                "等本机翻译服务太久了：看看 aitd 和模型是不是卡住了（ait status）",
            );
        }
        Error::service(format!(
            "连不上本机翻译服务 aitd（{}）：请先打开 AI Translate 桌面应用；从源码开发可运行 npm run aitd",
            self.endpoint
        ))
    }

    async fn check(&self, response: Response) -> Result<Response, Error> {
        if response.status().is_success() {
            return Ok(response);
        }
        if response.status().as_u16() == 401 {
            return Err(Error::service(format!(
                "密钥不对：{} 和 aitd 用的不是同一个",
                self.key_file.display()
            )));
        }
        let status = response.status().as_u16();
        let value = response.json::<Value>().await.unwrap_or_default();
        Err(Error::service(
            value["error"]["message"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("本机翻译服务出错（HTTP {status}）")),
        ))
    }

    pub async fn status(&self) -> Result<(), Error> {
        let health = self
            .client
            .get(format!("{}/health", self.endpoint))
            .timeout(Duration::from_millis(1500))
            .send()
            .await
            .map_err(|err| self.transport(err))?;
        let health = self
            .check(health)
            .await?
            .json::<Value>()
            .await
            .map_err(|err| self.transport(err))?;
        if health["api"] != 1 {
            return Err(Error::service(
                "本机翻译服务和命令行的版本对不上：两边更新到同一版本",
            ));
        }
        let status = self
            .client
            .get(format!("{}/api/status", self.endpoint))
            .bearer_auth(&self.key)
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .map_err(|err| self.transport(err))?;
        let value = self
            .check(status)
            .await?
            .json::<Value>()
            .await
            .map_err(|err| self.transport(err))?;
        let model = &value["model"];
        let state = match model["state"].as_str() {
            Some("ready") => "运行中",
            Some("starting") => "启动中",
            Some("stopped") => "已休眠（用到时自动启动）",
            _ => "出错",
        };
        let name = model["model"].as_str().unwrap_or_default();
        let name = if name == DEFAULT_MODEL_ID {
            "Index-Translate-2B"
        } else {
            name
        };
        let quant = model["quant"]
            .as_str()
            .map(|q| format!(" {q}"))
            .unwrap_or_default();
        let detail = model["detail"]
            .as_str()
            .map(|d| format!("：{d}"))
            .unwrap_or_default();
        println!(
            "aitd {} 正常（{}）",
            value["version"].as_str().unwrap_or_default(),
            self.endpoint
        );
        println!("模型：{name}{quant}，{state}{detail}");
        println!(
            "队列：排队 {}，进行中 {}",
            value["queue"]["pending"], value["queue"]["active"]
        );
        println!("缓存：{} 条", value["cache"]["entries"]);
        Ok(())
    }

    pub async fn translate(
        &self,
        segments: &[Segment],
        options: &Options,
        progress: bool,
    ) -> Result<Results, Error> {
        const MAX_BATCH_SEGMENTS: usize = 200;
        const MAX_BATCH_BYTES: usize = 512 * 1024;
        const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

        let terms = options.terms()?;
        let base_overhead = serde_json::to_vec(&terms).map(|v| v.len()).unwrap_or(0) + 256;
        let mut output = Results::default();
        let mut printed_progress = false;
        let mut offset = 0;
        while offset < segments.len() {
            let mut end = offset;
            let mut bytes = base_overhead;
            while end < segments.len() && end - offset < MAX_BATCH_SEGMENTS {
                let seg_bytes = serde_json::to_vec(&segments[end])
                    .map(|v| v.len() + 2)
                    .unwrap_or(1024);
                if end > offset && bytes + seg_bytes > MAX_BATCH_BYTES {
                    break;
                }
                bytes += seg_bytes;
                end += 1;
            }
            let batch = &segments[offset..end];
            offset = end;
            let body = json!({"model":DEFAULT_MODEL_ID,"source":options.from,"target":options.to,"glossary":terms,"segments":batch,"lane":"batch","priority":0});
            let response = self
                .client
                .post(format!("{}/api/translate", self.endpoint))
                .bearer_auth(&self.key)
                .json(&body)
                .send()
                .await
                .map_err(|err| self.transport(err))?;
            let mut response = self.check(response).await?;
            let mut data = Vec::new();
            loop {
                let chunk = tokio::time::timeout(STREAM_IDLE_TIMEOUT, response.chunk())
                    .await
                    .map_err(|_| {
                        if printed_progress {
                            eprintln!();
                        }
                        Error::service(
                            "等本机翻译服务太久了：看看 aitd 和模型是不是卡住了（ait status）",
                        )
                    })?
                    .map_err(|err| {
                        if printed_progress {
                            eprintln!();
                        }
                        self.transport(err)
                    })?;
                if let Some(bytes) = &chunk {
                    data.extend_from_slice(bytes);
                } else {
                    data.push(b'\n');
                }
                let mut start = 0;
                for (i, byte) in data.iter().enumerate() {
                    if *byte != b'\n' {
                        continue;
                    }
                    let line = &data[start..i];
                    start = i + 1;
                    if line.iter().all(u8::is_ascii_whitespace) {
                        continue;
                    }
                    let row: Value = serde_json::from_slice(line)
                        .map_err(|_| Error::service("本机翻译服务返回格式不对"))?;
                    let id = row["id"]
                        .as_str()
                        .ok_or_else(|| Error::service("本机翻译服务返回格式不对"))?;
                    if let Some(text) = row["text"].as_str() {
                        output.translated.insert(id.into(), text.into());
                    } else {
                        output.errors.insert(
                            id.into(),
                            row["error"]["message"]
                                .as_str()
                                .unwrap_or("没有返回")
                                .into(),
                        );
                    }
                    if progress && std::io::stderr().is_terminal() {
                        let done = output.translated.len() + output.errors.len();
                        printed_progress = done < segments.len();
                        eprint!(
                            "\r已完成 {done} / {}{}",
                            segments.len(),
                            if done == segments.len() { "\n" } else { "" }
                        );
                    }
                }
                data.drain(..start);
                if chunk.is_none() {
                    break;
                }
            }
        }
        if printed_progress {
            eprintln!();
        }
        Ok(output)
    }
}

use crate::data::Document;
use ait_core::{DEFAULT_MODEL_ID, Segment, endpoint, trim};
use reqwest::{Client, Response};
use serde_json::{Value, json};
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone)]
pub struct Aitd {
    pub address: String,
    key_path: PathBuf,
    client: Client,
}

#[derive(Debug)]
pub enum Event {
    Row(usize, Result<String, String>),
    Progress(usize, usize),
    File(String, Vec<usize>),
    Finished,
    Failed(String),
    Status(Value),
    Glossary(String),
    Saved,
    Models(Value),
    RemoteModels(Result<Vec<Value>, String>),
    Downloaded(String),
    DownloadProgress(u64, u64),
}

impl Aitd {
    pub fn new(url: &str, home: &Path) -> Result<Self, String> {
        let address = endpoint::local(url)?;
        if !(address.starts_with("http://127.0.0.1:") || address.starts_with("http://localhost:")) {
            return Err("桌面应用只支持本机 HTTP 服务".into());
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve("localhost", SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .connect_timeout(Duration::from_secs(2))
            .read_timeout(Duration::from_secs(120))
            .build()
            .map_err(|_| "无法初始化本机连接")?;
        Ok(Self {
            address,
            key_path: home.join("api-key"),
            client,
        })
    }

    pub fn key(&self) -> Result<String, String> {
        let key = std::fs::read_to_string(&self.key_path)
            .map_err(|_| "找不到密钥文件，请先启动本机翻译服务")?;
        let key = trim(&key);
        if key.is_empty() {
            return Err("密钥文件为空".into());
        }
        Ok(key.into())
    }

    pub async fn health(&self) -> Result<(), String> {
        let response = self
            .client
            .get(format!("{}/health", self.address))
            .timeout(Duration::from_millis(800))
            .send()
            .await
            .map_err(|_| "本机翻译服务未启动")?;
        let value = response
            .json::<Value>()
            .await
            .map_err(|_| "服务响应格式不对")?;
        if value["api"] != 1 || value["status"] != "ok" {
            return Err("服务版本不兼容".into());
        }
        Ok(())
    }

    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<String>,
        media: &str,
        timeout: Option<u64>,
    ) -> Result<Response, String> {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.address))
            .bearer_auth(self.key()?);
        if let Some(secs) = timeout {
            request = request.timeout(Duration::from_secs(secs));
        }
        if let Some(body) = body {
            request = request.header("Content-Type", media).body(body);
        }
        let response = request.send().await.map_err(|_| "本机翻译服务连接失败")?;
        if response.status().is_success() {
            return Ok(response);
        }
        if response.status().as_u16() == 401 {
            return Err("密钥不对，请核对本机服务".into());
        }
        let body = response.json::<Value>().await.unwrap_or_default();
        let error = &body["error"];
        let mut message = error["message"]
            .as_str()
            .unwrap_or("本机翻译服务出错")
            .to_owned();
        if let Some(lines) = error["lines"].as_array() {
            for line in lines {
                message.push_str(&format!(
                    "\n第 {} 行 {}",
                    line["line"],
                    line["message"].as_str().unwrap_or_default()
                ));
            }
        }
        Err(message)
    }

    pub async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        self.request(
            method,
            path,
            body.map(|v| v.to_string()),
            "application/json",
            Some(90),
        )
        .await?
        .json()
        .await
        .map_err(|_| "服务响应格式不对".into())
    }

    pub async fn probe_status(&self) -> Result<Value, String> {
        self.request(
            reqwest::Method::GET,
            "/api/status",
            None,
            "application/json",
            Some(2),
        )
        .await?
        .json()
        .await
        .map_err(|_| "服务响应格式不对".into())
    }

    pub async fn glossary(&self) -> Result<String, String> {
        self.request(
            reqwest::Method::GET,
            "/api/glossary",
            None,
            "text/plain",
            Some(5),
        )
        .await?
        .text()
        .await
        .map_err(|_| "无法读取术语表".into())
    }

    pub async fn save_glossary(&self, text: String) -> Result<(), String> {
        self.request(
            reqwest::Method::PUT,
            "/api/glossary",
            Some(text),
            "text/plain; charset=utf-8",
            Some(5),
        )
        .await?;
        Ok(())
    }

    pub async fn status(&self) -> Result<Value, String> {
        self.call(reqwest::Method::GET, "/api/status", None).await
    }

    pub fn format_status(status: &Value) -> String {
        let model = &status["model"];
        let state = match model["state"].as_str() {
            Some("ready") => "运行中",
            Some("starting") => "启动中",
            Some("stopped") => "已休眠",
            _ => "出错",
        };
        let quant = model["quant"].as_str().unwrap_or_default();
        let detail = model["detail"].as_str().unwrap_or_default();
        if detail.is_empty() {
            format!("Index-Translate-2B {quant} · {state}")
        } else {
            format!("Index-Translate-2B {quant} · {state}  {detail}")
        }
    }

    pub async fn translate(
        &self,
        segments: Vec<Segment>,
        source: &str,
        target: &str,
        events: UnboundedSender<Event>,
    ) -> Result<(), String> {
        self.stream("/api/translate",json!({"segments":segments,"model":DEFAULT_MODEL_ID,"source":source,"target":target,"lane":"interactive"}),events).await
    }

    pub async fn document(
        &self,
        doc: Document,
        source: &str,
        target: &str,
        bilingual: bool,
        events: UnboundedSender<Event>,
    ) -> Result<(), String> {
        self.stream("/api/translate-document",json!({"text":doc.text,"format":doc.format,"model":DEFAULT_MODEL_ID,"source":source,"target":target,"bilingual":bilingual,"lane":"batch"}),events).await
    }

    async fn stream(
        &self,
        path: &str,
        body: Value,
        events: UnboundedSender<Event>,
    ) -> Result<(), String> {
        let mut response = self
            .request(
                reqwest::Method::POST,
                path,
                Some(body.to_string()),
                "application/json",
                None,
            )
            .await?;
        let mut buffer = Vec::new();
        let mut done = false;
        loop {
            let chunk = response.chunk().await.map_err(|_| "翻译连接已断开")?;
            if let Some(bytes) = &chunk {
                buffer.extend_from_slice(bytes);
            } else {
                buffer.push(b'\n');
            }
            let mut start = 0;
            for (idx, byte) in buffer.iter().enumerate() {
                if *byte != b'\n' {
                    continue;
                }
                let line = &buffer[start..idx];
                start = idx + 1;
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let value: Value = serde_json::from_slice(line).map_err(|_| "翻译响应格式错误")?;
                let event = match value["type"].as_str() {
                    Some("progress") => Event::Progress(
                        value["done"].as_u64().unwrap_or(0) as usize,
                        value["total"].as_u64().unwrap_or(0) as usize,
                    ),
                    Some("done") => {
                        done = true;
                        let text = value["text"].as_str().ok_or("缺少文件译文")?.to_owned();
                        let failed = value["failed"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|item| item["line"].as_u64().map(|v| v as usize))
                            .collect();
                        Event::File(text, failed)
                    }
                    _ => {
                        let id = value["id"]
                            .as_str()
                            .and_then(|id| id.parse::<usize>().ok())
                            .ok_or("段落编号错误")?;
                        let result = value["text"].as_str().map(str::to_owned).ok_or_else(|| {
                            value["error"]["message"]
                                .as_str()
                                .unwrap_or("段落翻译失败")
                                .to_owned()
                        });
                        Event::Row(id, result)
                    }
                };
                if events.send(event).is_err() {
                    return Ok(());
                }
            }
            buffer.drain(..start);
            if chunk.is_none() {
                break;
            }
        }
        if path == "/api/translate-document" && !done {
            return Err("文档翻译中断".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoints_are_local() {
        for url in [
            "http://example.org",
            "https://127.0.0.1:8790",
            "http://localhost.example.org:123",
            "http://127.0.0.1@example.org",
        ] {
            assert!(Aitd::new(url, Path::new(".")).is_err());
        }
        assert!(Aitd::new("http://localhost:8790", Path::new(".")).is_ok());
    }
}

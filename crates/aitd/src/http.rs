use crate::{
    cache::Cache,
    model::Model,
    queue::{Options, Queue},
    storage::{self, Log},
};
use ait_core::{
    DEFAULT_MODEL_ID, Segment,
    document::{self, Document, Translations},
    glossary::{self, Entry},
    language_name, trim,
};
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    convert::Infallible,
    env, fs,
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
    sync::mpsc::unbounded_channel,
};
use tokio_stream::wrappers::UnboundedReceiverStream;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_BODY: usize = 1024 * 1024;
const MAX_DOC_UNITS: usize = 5000;

struct App {
    port: u16,
    key: [u8; 32],
    home: PathBuf,
    glossary: Mutex<(String, Vec<Entry>)>,
    model: Arc<Model>,
    queue: Arc<Queue>,
    log: Log,
}

fn reply(status: u16, body: Value) -> Response {
    (StatusCode::from_u16(status).unwrap(), axum::Json(body)).into_response()
}

fn error(status: u16, code: &str, message: &str) -> Response {
    reply(status, json!({"error":{"code":code,"message":message}}))
}

fn bad(message: &str) -> Response {
    error(400, "bad-request", message)
}

async fn read(request: Request) -> Result<String, Response> {
    let data = to_bytes(request.into_body(), MAX_BODY)
        .await
        .map_err(|err| {
            let msg = format!("{err:?}");
            if msg.contains("LengthLimit") || msg.contains("length limit") {
                error(413, "too-large", "请求体超过 1024KB")
            } else {
                bad("读取请求体失败")
            }
        })?;
    String::from_utf8(data.to_vec()).map_err(|_| bad("请求体不是合法的 UTF-8"))
}

async fn object(request: Request) -> Result<Value, Response> {
    let data: Value =
        serde_json::from_str(&read(request).await?).map_err(|_| bad("请求体不是合法的 JSON"))?;
    if !data.is_object() {
        return Err(bad("请求体应为 JSON 对象"));
    }
    Ok(data)
}

fn options(app: &App, body: &Value, batch: bool) -> Result<Options, Response> {
    let raw_source = body
        .get("source")
        .map_or(Some("auto"), Value::as_str)
        .ok_or_else(|| bad("source 应为字符串"))?;
    let trimmed_source = trim(raw_source);
    let source = if trimmed_source.is_empty() || trimmed_source.eq_ignore_ascii_case("auto") {
        "auto".to_owned()
    } else if language_name(trimmed_source).is_some() {
        trimmed_source.to_owned()
    } else {
        return Err(bad("source 是不支持的语言"));
    };
    let target = body["target"]
        .as_str()
        .filter(|code| language_name(code).is_some())
        .ok_or_else(|| bad("target 缺失或是不支持的语言"))?;
    if body["model"] != DEFAULT_MODEL_ID {
        return Err(bad("model 应为 index-translate-2b（aitd 当前加载的模型）"));
    }
    let mut terms: Vec<Entry> = Vec::new();
    if let Some(glossary) = body.get("glossary") {
        for (index, entry) in glossary
            .as_array()
            .ok_or_else(|| bad("glossary 应为数组"))?
            .iter()
            .enumerate()
        {
            let entry: Entry = serde_json::from_value(entry.clone())
                .ok()
                .filter(|e: &Entry| !trim(&e.from).is_empty() && !trim(&e.to).is_empty())
                .ok_or_else(|| bad(&format!("第 {} 条术语缺少 from 或 to", index + 1)))?;
            terms.push(Entry {
                from: trim(&entry.from).into(),
                to: trim(&entry.to).into(),
            });
        }
    }
    let batch = match body.get("lane").map(Value::as_str) {
        None => batch,
        Some(Some("interactive")) => false,
        Some(Some("batch")) => true,
        _ => return Err(bad("lane 只能是 interactive 或 batch")),
    };
    let priority = body
        .get("priority")
        .map_or(Some(0.0), Value::as_f64)
        .ok_or_else(|| bad("priority 应为数字"))?;
    let saved = app.glossary.lock().unwrap().1.clone();
    let terms = glossary::merge(&terms, &glossary::merge(&saved, &glossary::builtin()));
    Ok(Options {
        source,
        target: target.into(),
        terms,
        batch,
        priority,
    })
}

fn segments(body: &Value) -> Result<Vec<Segment>, Response> {
    let segments = body["segments"]
        .as_array()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("segments 应为非空数组"))?;
    if segments.len() > 1000 {
        return Err(bad("一个请求最多 1000 段，请分批发送"));
    }
    let mut ids = HashSet::new();
    let mut result = Vec::with_capacity(segments.len());
    for (i, item) in segments.iter().enumerate() {
        let id = item["id"].as_str().unwrap_or_default();
        let text = item["text"].as_str().unwrap_or_default();
        if id.is_empty() || trim(text).is_empty() {
            return Err(bad(&format!("第 {} 段缺少 id 或 text", i + 1)));
        }
        if !ids.insert(id) {
            return Err(bad(&format!("段落 id 重复：第 {} 段", i + 1)));
        }
        let markup = match item.get("markup") {
            None => None,
            Some(Value::String(s)) => Some(s.clone()),
            _ => return Err(bad(&format!("第 {} 段的 markup 应为字符串", i + 1))),
        };
        result.push(Segment {
            id: id.into(),
            text: text.into(),
            context: None,
            markup,
        });
    }
    Ok(result)
}

fn stream(app: Arc<App>, body: Value, is_document: bool) -> Response {
    let (sender, receiver) = unbounded_channel::<Result<Bytes, Infallible>>();
    let disconnect = sender.clone();
    let send = move |value: Value| sender.send(Ok(Bytes::from(format!("{value}\n")))).is_ok();
    let started = Instant::now();
    if is_document {
        let Some(format) = body["format"]
            .as_str()
            .filter(|s| matches!(*s, "srt" | "markdown"))
        else {
            return bad("format 只能是 markdown 或 srt");
        };
        let Some(text) = body["text"].as_str() else {
            return bad("text 应为字符串");
        };
        let Some(bilingual) = body.get("bilingual").map_or(Some(false), Value::as_bool) else {
            return bad("bilingual 应为 true 或 false");
        };
        let opts = match options(&app, &body, true) {
            Ok(o) => o,
            Err(e) => return e,
        };
        if format == "srt"
            && let Err(err) = document::srt::parse(text)
        {
            return reply(
                400,
                json!({"error":{"code":"format","line":err.line,"message":format!("第 {} 行格式不对：{}",err.line,err.message)}}),
            );
        }
        let unit_count = if format == "srt" {
            document::srt::parse(text)
                .map(|d| d.units().count())
                .unwrap_or(0)
        } else {
            document::markdown::parse(text).units().count()
        };
        if unit_count > MAX_DOC_UNITS {
            return bad(&format!("文档段落超过 {MAX_DOC_UNITS} 段，请拆分后再翻译"));
        }
        tokio::spawn(async move {
            let text = body["text"].as_str().unwrap();
            let document = if body["format"] == "srt" {
                Document::Srt(document::srt::parse(text).unwrap())
            } else {
                Document::Markdown(document::markdown::parse(text))
            };
            let units = document.units();
            let mut jobs = app
                .queue
                .submit(units.iter().map(|u| u.segment.clone()).collect(), opts);
            let mut translations = Translations::new();
            let mut errors = std::collections::HashMap::new();
            loop {
                let item = tokio::select! {
                    _ = disconnect.closed() => {
                        app.log.event("translate-document",json!({"cancelled":true,"ms":started.elapsed().as_millis()}));
                        return;
                    }
                    item = jobs.recv() => item,
                };
                let Some(item) = item else {
                    break;
                };
                let id = item["id"].as_str().unwrap().to_owned();
                if let Some(text) = item["text"].as_str() {
                    translations.insert(id, text.to_owned());
                } else {
                    errors.insert(id, item["error"]["message"].clone());
                }
                if !send(
                    json!({"type":"progress","done":translations.len()+errors.len(),"total":units.len()}),
                ) {
                    return;
                }
            }
            let failed = units
                .iter()
                .filter_map(|unit| {
                    errors
                        .get(&unit.segment.id)
                        .map(|error| json!({"line":unit.line,"error":error}))
                })
                .collect::<Vec<_>>();
            let output = document.render(&translations, bilingual);
            send(json!({"type":"done","text":output,"failed":failed}));
            app.log.event("translate-document",json!({"segments":units.len(),"failed":failed.len(),"ms":started.elapsed().as_millis()}));
        });
    } else {
        let segments = match segments(&body) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let opts = match options(&app, &body, false) {
            Ok(o) => o,
            Err(e) => return e,
        };
        let count = segments.len();
        let mut jobs = app.queue.submit(segments, opts);
        tokio::spawn(async move {
            let mut cached = 0;
            let mut failed = 0;
            let mut cancelled = false;
            loop {
                let item = tokio::select! {
                    _ = disconnect.closed() => {cancelled=true;break;}
                    item = jobs.recv() => item,
                };
                let Some(item) = item else {
                    break;
                };
                cached += usize::from(item["cached"] == true);
                failed += usize::from(item.get("error").is_some());
                if !send(item) {
                    cancelled = true;
                    break;
                }
            }
            app.log.event("translate",json!({"segments":count,"cached":cached,"failed":failed,"cancelled":cancelled,"ms":started.elapsed().as_millis()}));
        });
    }
    (
        [(header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8")],
        Body::from_stream(UnboundedReceiverStream::new(receiver)),
    )
        .into_response()
}

async fn handle(State(app): State<Arc<App>>, request: Request) -> Response {
    let headers = request.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    if !host.eq_ignore_ascii_case(&format!("127.0.0.1:{}", app.port))
        && !host.eq_ignore_ascii_case(&format!("localhost:{}", app.port))
    {
        return error(403, "forbidden", "只接受发往 127.0.0.1 或 localhost 的请求");
    }
    if headers
        .get_all(header::ORIGIN)
        .iter()
        .any(|h| !h.as_bytes().starts_with(b"chrome-extension://"))
    {
        return error(403, "forbidden", "不接受网页发起的请求");
    }
    let path = request.uri().path().to_owned();
    if path == "/health" {
        return if request.method() == Method::GET {
            reply(200, json!({"status":"ok","version":VERSION,"api":1}))
        } else {
            error(405, "method", "只支持 GET")
        };
    }
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(trim)
        .unwrap_or_default();
    if given.is_empty() || !bool::from(Sha256::digest(given.as_bytes()).as_slice().ct_eq(&app.key))
    {
        return error(401, "unauthorized", "密钥不对：用 api-key 文件里的密钥");
    }
    match (request.method(), path.as_str()) {
        (&Method::GET, "/api/status") => {
            let (queue, entries) = app.queue.status();
            reply(
                200,
                json!({"version":VERSION,"api":1,"model":app.model.status().await,"queue":queue,"cache":{"entries":entries}}),
            )
        }
        (&Method::POST, "/api/translate" | "/api/translate-document") => {
            let body = match object(request).await {
                Ok(body) => body,
                Err(err) => return err,
            };
            stream(app, body, path == "/api/translate-document")
        }
        (&Method::GET, "/api/glossary") => app.glossary.lock().unwrap().0.clone().into_response(),
        (&Method::PUT, "/api/glossary") => {
            let text = match read(request).await {
                Ok(text) => text,
                Err(err) => return err,
            };
            let parsed = glossary::parse(&text);
            if !parsed.errors.is_empty() {
                return reply(
                    400,
                    json!({"error":{"code":"invalid-glossary","message":"术语表有错误，没有保存","lines":parsed.errors}}),
                );
            }
            let path = app.home.join("glossary.txt");
            let write_text = text.clone();
            let written = tokio::task::spawn_blocking(move || storage::write(&path, &write_text))
                .await
                .ok()
                .is_some_and(|r| r.is_ok());
            if !written {
                return error(500, "internal", "术语表保存失败");
            }
            let count = parsed.entries.len();
            *app.glossary.lock().unwrap() = (text, parsed.entries);
            reply(200, json!({"entries":count}))
        }
        (&Method::POST, "/api/model/load") => {
            app.log.event("model-load-requested", json!({}));
            let model = app.model.clone();
            model.mark_starting();
            tokio::spawn(async move {
                model.preload().await;
            });
            tokio::task::yield_now().await;
            reply(202, json!({"model":app.model.status().await}))
        }
        (&Method::GET, "/api/models") => {
            if env::var_os("AIT_MODEL_URL").is_some() {
                return error(
                    409,
                    "external-model",
                    "连的是外部模型服务（AIT_MODEL_URL），不管理模型文件",
                );
            }
            reply(200, app.model.list())
        }
        (&Method::PUT, "/api/models/current") => {
            let body = match object(request).await {
                Ok(body) => body,
                Err(err) => return err,
            };
            manage(
                app.model.clone(),
                body["quant"].as_str().unwrap_or_default().to_owned(),
                false,
            )
            .await
        }
        (&Method::DELETE, path)
            if path.starts_with("/api/models/") && path != "/api/models/current" =>
        {
            manage(
                app.model.clone(),
                path["/api/models/".len()..].to_owned(),
                true,
            )
            .await
        }
        (
            _,
            "/api/status"
            | "/api/translate"
            | "/api/translate-document"
            | "/api/glossary"
            | "/api/model/load"
            | "/api/models"
            | "/api/models/current",
        ) => error(405, "method", "不支持这个请求方法"),
        (_, path) if path.starts_with("/api/models/") => error(405, "method", "不支持这个请求方法"),
        _ => error(404, "not-found", "没有这个接口"),
    }
}

async fn manage(model: Arc<Model>, name: String, delete: bool) -> Response {
    // 客户端中途断开也必须完成切换或回退。
    match tokio::spawn(async move { model.manage(&name, delete).await }).await {
        Ok(Ok(data)) => reply(200, data),
        Ok(Err((status, code, message))) => error(status, code, &message),
        Err(_) => error(500, "internal", "模型管理失败"),
    }
}

async fn shutdown() {
    let mut term = signal(SignalKind::terminate()).unwrap();
    let mut interrupt = signal(SignalKind::interrupt()).unwrap();
    let parent = async {
        if env::var("AIT_EXIT_WITH_PARENT").as_deref() != Ok("1") {
            std::future::pending::<()>().await;
        }
        let _ = tokio::io::copy(&mut tokio::io::stdin(), &mut tokio::io::sink()).await;
    };
    tokio::select! {_=term.recv()=>{},_=interrupt.recv()=>{},_=parent=>{}}
}

pub async fn serve() -> Result<(), String> {
    let home = env::var_os("AIT_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::home_dir().map(|dir| dir.join("Library/Application Support/ai-translate"))
        })
        .ok_or("无法确定数据目录")?;
    let port = env::var("AIT_PORT")
        .unwrap_or_else(|_| "8790".into())
        .parse::<u16>()
        .map_err(|_| "端口格式不对")?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|_| "无法监听本机端口")?;
    let port = listener
        .local_addr()
        .map_err(|_| "无法读取服务地址")?
        .port();
    let log = Log::new(&home).map_err(|_| "无法创建日志目录")?;
    let key = storage::api_key(&home.join("api-key")).map_err(|_| "无法读取或生成密钥")?;
    let model = Model::new(&home, &key)?;
    let cache = Cache::open(&home.join("cache.db")).map_err(|_| "无法打开缓存")?;
    let glossary_text = fs::read_to_string(home.join("glossary.txt")).unwrap_or_default();
    let glossary_entries = glossary::parse(&glossary_text).entries;
    let queue = Queue::new(model.clone(), cache);
    let app = Arc::new(App {
        port,
        home,
        log,
        glossary: Mutex::new((glossary_text, glossary_entries)),
        model: model.clone(),
        queue,
        key: Sha256::digest(key.as_bytes()).into(),
    });
    let monitor = tokio::spawn({
        let model = model.clone();
        async move { model.monitor().await }
    });
    if let Some(delay) = env::var("AIT_PRELOAD_SECONDS")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|n| n.is_finite() && *n >= 0.0 && *n < 1e6)
    {
        let model = model.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs_f64(delay)).await;
            model.preload().await;
        });
    }
    let log_app = app.clone();
    let router = Router::new()
        .fallback(handle)
        .with_state(app.clone())
        .layer(axum::middleware::from_fn(
            move |request: Request, next: axum::middleware::Next| {
                let app=log_app.clone();
                async move {
                let started=Instant::now();
                let mut response = next.run(request).await;
                app.log.event("request",json!({"status":response.status().as_u16(),"ms":started.elapsed().as_millis()}));
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static("no-store"),
                );
                response
                }
            },
        ));
    app.log.event("started", json!({"port":port}));
    println!("aitd {VERSION} 已启动：http://127.0.0.1:{port}");
    tokio::select! {_=shutdown()=>{},_=axum::serve(listener,router)=>{}}
    monitor.abort();
    model.close().await;
    app.log.event("stopped", json!({}));
    Ok(())
}

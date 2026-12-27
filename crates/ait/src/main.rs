mod client;

use ait_core::{
    Segment,
    document::{Document, markdown, srt},
    glossary::{self, Entry},
    language_name, trim,
};
use client::{Connection, Results};
use std::{
    env, fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
use tempfile::NamedTempFile;

const HELP:&str="ait：用本机模型翻译，内容不出本机

用法：
  ait [文字]                  翻译文字；不给文字时读标准输入（如 pbpaste | ait）
  ait translate <文件>        翻译 .md / .markdown / .srt 文件，默认写到原文件旁边（如 README.zh.md）
  ait status                  看 aitd、模型和缓存的状态

选项：
  --to <语言>        目标语言，默认 zh
  --from <语言>      原文语言，默认 auto（自动识别）
  --glossary <文件>  本次额外用的术语表（一行一条 原文=译文），和 aitd 的术语表合并，冲突时以它为准
  --bilingual        翻译文件时输出双语
  -o <路径>          输出到指定文件；-o - 打到终端
  --force            输出文件已存在时覆盖
  -h, --help         显示帮助
  -v, --version      显示版本

退出码：0 成功；1 参数或文件错误；2 aitd 没启动或密钥不对；3 有段落未翻译（已保留原文）";

struct Error {
    code: u8,
    message: String,
}
impl Error {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
        }
    }
    fn service(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }
}

struct Options {
    from: String,
    to: String,
    glossary: Option<String>,
    output: Option<String>,
    force: bool,
    bilingual: bool,
    help: bool,
    version: bool,
    after_dash: bool,
    args: Vec<String>,
}

impl Options {
    fn parse() -> Result<Self, Error> {
        let mut options = Self {
            from: "auto".into(),
            to: "zh".into(),
            glossary: None,
            output: None,
            force: false,
            bilingual: false,
            help: false,
            version: false,
            after_dash: false,
            args: Vec::new(),
        };
        let mut args = env::args().skip(1);
        while let Some(arg) = args.next() {
            if arg == "--" {
                options.after_dash = true;
                options.args.extend(args);
                break;
            }
            let (flag, attached) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(flag, value)| (flag, Some(value)));
            let mut value = || {
                attached
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .ok_or_else(|| Error::usage(format!("{flag} 缺少参数（ait --help 看用法）")))
            };
            match flag {
                "--from" => options.from = value()?,
                "--to" => options.to = value()?,
                "--glossary" => options.glossary = Some(value()?),
                "-o" | "--output" => options.output = Some(value()?),
                "--bilingual" if attached.is_none() => options.bilingual = true,
                "--force" if attached.is_none() => options.force = true,
                "-h" | "--help" if attached.is_none() => options.help = true,
                "-v" | "--version" if attached.is_none() => options.version = true,
                _ if arg.starts_with('-') && arg != "-" => {
                    return Err(Error::usage(format!("未知参数 {arg}（ait --help 看用法）")));
                }
                _ => options.args.push(arg),
            }
        }
        if language_name(&options.to).is_none() {
            return Err(Error::usage(format!("不支持的目标语言：{}", options.to)));
        }
        if !options.from.eq_ignore_ascii_case("auto") && language_name(&options.from).is_none() {
            return Err(Error::usage(format!("不支持的原文语言：{}", options.from)));
        }
        if options.from.eq_ignore_ascii_case("auto") {
            options.from = "auto".into();
        }
        Ok(options)
    }

    fn terms(&self) -> Result<Vec<Entry>, Error> {
        let Some(path) = &self.glossary else {
            return Ok(Vec::new());
        };
        let text = fs::read_to_string(path).map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => Error::usage(format!("找不到术语表文件：{path}")),
            io::ErrorKind::InvalidData => {
                Error::usage(format!("术语表文件不是 UTF-8 编码：{path}"))
            }
            _ => Error::usage(format!("无法读取术语表文件：{path}")),
        })?;
        let parsed = glossary::parse(&text);
        if !parsed.errors.is_empty() {
            let errors = parsed
                .errors
                .iter()
                .map(|error| format!("第 {} 行{}", error.line, error.message))
                .collect::<Vec<_>>()
                .join("；");
            return Err(Error::usage(format!("术语表 {path} 有错误：{errors}")));
        }
        Ok(parsed.entries)
    }
}

async fn translate_text(options: &Options) -> Result<u8, Error> {
    let conn = Connection::connect()?;
    let input = if options.args.is_empty() {
        if io::stdin().is_terminal() {
            println!("{HELP}");
            return Ok(1);
        }
        use tokio::io::AsyncReadExt;
        let mut text = String::new();
        tokio::io::stdin()
            .read_to_string(&mut text)
            .await
            .map_err(|_| Error::usage("无法读取标准输入"))?;
        text
    } else {
        options.args.join(" ")
    };
    let spaces = regex::Regex::new(r"\n[\s\u{feff}]*\n").unwrap();
    let segments = spaces
        .split(&input)
        .map(trim)
        .filter(|s| !s.is_empty())
        .enumerate()
        .map(|(index, text)| Segment {
            id: format!("p{index}"),
            text: text.into(),
            markup: None,
            context: None,
        })
        .collect::<Vec<_>>();
    if segments.is_empty() {
        return Err(Error::usage("没有要翻译的文字（ait --help 看用法）"));
    }
    let result = conn.translate(&segments, options, false).await?;
    let mut failed = false;
    let mut output = Vec::new();
    for (i, segment) in segments.iter().enumerate() {
        if let Some(text) = result.translated.get(&segment.id) {
            output.push(text);
        } else {
            failed = true;
            let message = result
                .errors
                .get(&segment.id)
                .map(String::as_str)
                .unwrap_or("没有返回");
            eprintln!("第 {} 段未翻译，已保留原文。{message}", i + 1);
            output.push(&segment.text);
        }
    }
    println!(
        "{}",
        output
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    );
    Ok(if failed { 3 } else { 0 })
}

fn destination(file: &Path, options: &Options) -> Result<Option<PathBuf>, Error> {
    if options.output.as_deref() == Some("-") {
        return Ok(None);
    }
    let path = options
        .output
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let stem = file.file_stem().unwrap().to_string_lossy();
            let extension = file.extension().unwrap().to_string_lossy();
            file.with_file_name(format!("{stem}.{}.{extension}", options.to))
        });
    if path == file || (path.exists() && path.canonicalize().ok() == file.canonicalize().ok()) {
        return Err(Error::usage(format!(
            "输出文件不能是原文件本身：{}",
            path.display()
        )));
    }
    if path.exists() && !options.force {
        return Err(Error::usage(format!(
            "{} 已存在：加 --force 覆盖，或用 -o 指定别的位置",
            path.display()
        )));
    }
    Ok(Some(path))
}

fn write_output(target: &Path, content: &str, force: bool) -> Result<(), Error> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let fail = |err: io::Error| Error::usage(format!("写不进 {}：{err}", target.display()));
    let mut file = NamedTempFile::new_in(parent).map_err(fail)?;
    file.write_all(content.as_bytes()).map_err(fail)?;
    if force {
        file.persist(target)
    } else {
        file.persist_noclobber(target)
    }
    .map_err(|err| fail(err.error))?;
    Ok(())
}

async fn translate_file(options: &Options) -> Result<u8, Error> {
    let file = options
        .args
        .get(1)
        .ok_or_else(|| Error::usage("缺少要翻译的文件：ait translate <文件>"))?;
    if options.args.len() > 2 {
        return Err(Error::usage("一次只翻一个文件：ait translate <文件>"));
    }
    let path = Path::new(file);
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "md" | "markdown" | "srt") {
        return Err(Error::usage(format!(
            "不支持的文件类型：{file}（只支持 .md、.markdown、.srt）"
        )));
    }
    if !path.exists() {
        return Err(Error::usage(format!("找不到文件：{file}")));
    }
    if !path.is_file() {
        return Err(Error::usage(format!("不是文件：{file}")));
    }
    let source = fs::read_to_string(path).map_err(|err| match err.kind() {
        io::ErrorKind::InvalidData => Error::usage(format!(
            "{file} 不是 UTF-8 编码：先转成 UTF-8 再翻（如 iconv -f GBK -t UTF-8 原文件 > 新文件）"
        )),
        _ => Error::usage(format!("无法读取文件：{file}")),
    })?;
    let target = destination(path, options)?;
    let doc = if ext == "srt" {
        Document::Srt(srt::parse(&source).map_err(|err| {
            Error::usage(format!(
                "{file} 第 {} 行格式不对：{}",
                err.line, err.message
            ))
        })?)
    } else {
        Document::Markdown(markdown::parse(&source))
    };
    let units = doc.units();
    let result = if units.is_empty() {
        options.terms()?;
        eprintln!("没有要翻译的文字（只有代码块、空字幕等），原样输出");
        Results::default()
    } else {
        let segments = units
            .iter()
            .map(|unit| unit.segment.clone())
            .collect::<Vec<_>>();
        Connection::connect()?
            .translate(&segments, options, true)
            .await?
    };
    let mut failed = false;
    for unit in units {
        let id = &unit.segment.id;
        if !result.translated.contains_key(id) {
            failed = true;
            let message = result
                .errors
                .get(id)
                .map(String::as_str)
                .unwrap_or("没有返回");
            eprintln!("第 {} 行未翻译，已保留原文。{message}", unit.line);
        }
    }
    let output = doc.render(&result.translated, options.bilingual);
    if let Some(path) = target {
        write_output(&path, &output, options.force)?;
        eprintln!("已写入 {}", path.display());
    } else {
        print!("{output}");
    }
    Ok(if failed { 3 } else { 0 })
}

async fn run() -> Result<u8, Error> {
    let options = Options::parse()?;
    if options.help {
        println!("{HELP}");
        return Ok(0);
    }
    if options.version {
        println!("ait {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    if !options.after_dash {
        match options.args.first().map(String::as_str) {
            Some("status") if options.args.len() == 1 => {
                Connection::connect()?.status().await?;
                return Ok(0);
            }
            Some("translate") => return translate_file(&options).await,
            _ => {}
        }
    }
    translate_text(&options).await
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let result = tokio::select! {
        _=tokio::signal::ctrl_c()=>{eprintln!("\n已中断");return ExitCode::from(130);}
        result=run()=>result,
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{}", error.message);
            ExitCode::from(error.code)
        }
    }
}

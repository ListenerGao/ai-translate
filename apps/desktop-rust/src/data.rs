use ait_core::{Segment, trim};
use regex::Regex;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub const LANGUAGES: [(&str, &str); 8] = [
    ("auto", "自动检测"),
    ("zh", "简体中文"),
    ("en", "英语"),
    ("ja", "日语"),
    ("ko", "韩语"),
    ("fr", "法语"),
    ("de", "德语"),
    ("es", "西班牙语"),
];

pub fn language(index: isize) -> &'static str {
    LANGUAGES.get(index as usize).map_or("auto", |v| v.0)
}
pub fn language_index(code: &str) -> isize {
    LANGUAGES.iter().position(|v| v.0 == code).unwrap_or(0) as isize
}
pub fn language_name(code: &str) -> &'static str {
    LANGUAGES
        .iter()
        .find(|v| v.0 == code)
        .map_or("简体中文", |v| v.1)
}

static FENCED_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?ms)^```[^\n]*\n.*?^```[ \t]*$").unwrap());
static INLINE_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`[^`\n]+`").unwrap());
static URL_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://[^\s)\]>]+").unwrap());

/// 当目标语言为 `auto` 时根据原文自动决定目标语言：中文译为英语，英文及其他语种译为简体中文。
pub fn resolve_target(source: &str, target: &str, text: &str) -> &'static str {
    if target != "auto" {
        return LANGUAGES
            .iter()
            .find(|v| v.0 == target)
            .map_or("zh", |v| v.0);
    }
    if source == "zh" {
        return "en";
    }
    if source != "auto" {
        return "zh";
    }
    let cleaned = FENCED_CODE.replace_all(text, " ");
    let cleaned = INLINE_CODE.replace_all(&cleaned, " ");
    let cleaned = URL_PATTERN.replace_all(&cleaned, " ");
    let mut kana_or_hangul = 0usize;
    let mut cjk = 0usize;
    let mut latin = 0usize;
    for ch in cleaned.chars() {
        let cp = ch as u32;
        if matches!(
            cp,
            0x3041..=0x3096
                | 0x30A1..=0x30FA
                | 0x31F0..=0x31FF
                | 0xAC00..=0xD7AF
                | 0x1100..=0x11FF
        ) {
            kana_or_hangul += 1;
        } else if matches!(cp, 0x4E00..=0x9FFF | 0x3400..=0x4DBF) {
            cjk += 1;
        } else if ch.is_ascii_alphabetic() || matches!(cp, 0x00C0..=0x024F) {
            latin += 1;
        }
    }
    if kana_or_hangul > 0 && (cjk == 0 || (kana_or_hangul >= 2 && kana_or_hangul * 5 >= cjk)) {
        return "zh";
    }
    if cjk > 0 && (latin == 0 || cjk * 5 >= latin) {
        "en"
    } else {
        "zh"
    }
}

static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n[\s\u{feff}]*\n").unwrap());

pub fn paragraphs(input: &str) -> Result<Vec<String>, String> {
    let text = input.replace("\r\n", "\n").replace('\r', "\n");
    let parts = BREAK
        .split(&text)
        .map(trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if text.chars().count() > 20_000 || parts.len() > 1000 {
        return Err("一次最多 2 万字、1000 段。长文档请用「翻译文件」".into());
    }
    Ok(parts)
}

#[derive(Default)]
pub struct Translation {
    pub original: Vec<String>,
    pub result: Vec<Option<String>>,
    pub errors: Vec<Option<String>>,
    memo: HashMap<(String, String, String), String>,
    source: String,
    target: String,
}

impl Translation {
    pub fn begin(
        &mut self,
        text: &str,
        source: &str,
        target: &str,
    ) -> Result<Vec<Segment>, String> {
        self.original.clear();
        self.result.clear();
        self.errors.clear();
        self.original = paragraphs(text)?;
        self.source = source.into();
        self.target = target.into();
        self.errors.resize(self.original.len(), None);
        let mut segments = Vec::new();
        for (i, part) in self.original.iter().enumerate() {
            let key = (self.source.clone(), self.target.clone(), part.clone());
            let value = self.memo.get(&key).cloned();
            if value.is_none() {
                segments.push(Segment {
                    id: i.to_string(),
                    text: part.clone(),
                    markup: None,
                    context: None,
                });
            }
            self.result.push(value);
        }
        Ok(segments)
    }

    pub fn update(&mut self, index: usize, result: Result<String, String>) {
        if index >= self.original.len() {
            return;
        }
        match result {
            Ok(text) => {
                if self.memo.len() >= 5000 {
                    self.memo.clear();
                }
                self.memo.insert(
                    (
                        self.source.clone(),
                        self.target.clone(),
                        self.original[index].clone(),
                    ),
                    text.clone(),
                );
                self.result[index] = Some(text);
            }
            Err(message) => self.errors[index] = Some(message),
        }
    }

    pub fn output(&self, preview: bool) -> String {
        self.original
            .iter()
            .enumerate()
            .map(|(i, text)| {
                if let Some(value) = &self.result[i] {
                    return value.as_str();
                }
                if preview {
                    return self.errors[i].as_deref().unwrap_or("翻译中…");
                }
                text.as_str()
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub fn done(&self) -> usize {
        self.result.iter().filter(|s| s.is_some()).count()
    }

    pub fn clear_memo(&mut self) {
        self.memo.clear();
    }
}

#[derive(Clone)]
pub struct Document {
    pub source: PathBuf,
    pub text: String,
    pub format: &'static str,
}

impl Document {
    pub fn read(path: &Path) -> Result<Self, String> {
        let format = match path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "md" | "markdown" => "markdown",
            "srt" => "srt",
            _ => return Err("只支持 .md、.markdown、.srt".into()),
        };
        let info = path.metadata().map_err(|_| "读不了这个文件")?;
        if !info.is_file() {
            return Err("请选一个文件".into());
        }
        if info.len() > 900 * 1024 {
            return Err("桌面应用一次最多翻 900 KB，更大的文件用命令行 ait translate".into());
        }
        let text = std::fs::read_to_string(path).map_err(|_| "请使用 UTF-8 编码文件")?;
        if text.len() > 900 * 1024 {
            return Err("文件超过 900 KB".into());
        }
        Ok(Self {
            source: path.into(),
            text,
            format,
        })
    }

    pub fn output(&self, target: &str) -> PathBuf {
        let stem = self
            .source
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let ext = self
            .source
            .extension()
            .unwrap_or_default()
            .to_string_lossy();
        self.source.with_file_name(format!("{stem}.{target}.{ext}"))
    }
}

pub fn save_text(path: &Path, text: &str, overwrite: bool) -> Result<(), String> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| "无法创建临时文件")?;
    file.write_all(text.as_bytes())
        .map_err(|_| "无法写入译文")?;
    if overwrite {
        file.persist(path)
    } else {
        file.persist_noclobber(path)
    }
    .map_err(|_| "无法保存译文，检查目标位置是否已有文件")?;
    Ok(())
}

pub fn scroll_position(y: f64, from: &[f64], to: &[f64], a: f64, b: f64) -> f64 {
    if a <= 0.0 || b <= 0.0 {
        return 0.0;
    }
    let y = y.clamp(0.0, a);
    let mut start = (0.0, 0.0);
    for (x, t) in from
        .iter()
        .copied()
        .zip(to.iter().copied())
        .chain(std::iter::once((a, b)))
    {
        if x <= start.0
            || t <= start.1
            || x > a
            || t > b
            || (x == a && t != b)
            || (t == b && x != a)
        {
            continue;
        }
        if y <= x {
            return start.1 + (t - start.1) * (y - start.0) / (x - start.0);
        }
        start = (x, t);
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paragraphs_and_reuse() {
        let mut model = Translation::default();
        let segments = model.begin("One\r\n \r\nTwo\nlines", "auto", "zh").unwrap();
        assert_eq!(segments.len(), 2);
        model.update(0, Ok("一".into()));
        assert_eq!(model.begin("One\n\nOther", "auto", "zh").unwrap().len(), 1);
        assert_eq!(model.output(false), "一\n\nOther");
        assert_eq!(model.begin("One\n\nOther", "auto", "fr").unwrap().len(), 2);
        assert!(model.begin(&"a".repeat(20_001), "auto", "zh").is_err());
    }
    #[test]
    fn anchors_and_file_protection() {
        assert_eq!(
            scroll_position(50., &[0., 100.], &[0., 200.], 300., 500.),
            100.
        );
        assert_eq!(
            scroll_position(300., &[0., 100.], &[0., 200.], 300., 500.),
            500.
        );
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("guide.md");
        save_text(&file, "old", false).unwrap();
        assert!(save_text(&file, "new", false).is_err());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "old");
    }
    #[test]
    fn resolve_auto_target_languages() {
        // 英文 -> 简体中文；中文 -> 英语
        assert_eq!(resolve_target("auto", "auto", "Hello world!"), "zh");
        assert_eq!(resolve_target("auto", "auto", "你好，世界！"), "en");
        // 中英混排：中文为主译为英语，英文为主译为中文
        assert_eq!(resolve_target("auto", "auto", "用 Rust 写桌面应用"), "en");
        assert_eq!(
            resolve_target("auto", "auto", "用 Claude Code 写文章"),
            "en"
        );
        assert_eq!(
            resolve_target(
                "auto",
                "auto",
                "在 macOS 上使用 Claude Code 和 Antigravity 调试 Rust 代码"
            ),
            "en"
        );
        // 中文里夹带中点・、长音ー或单个「の」仍应判为中文 -> 英语
        assert_eq!(
            resolve_target("auto", "auto", "本地模型・零联网，支持一键切换"),
            "en"
        );
        assert_eq!(
            resolve_target("auto", "auto", "今日份の本地翻译体验记录"),
            "en"
        );
        // Markdown 含代码块与链接的中文文档仍应判为中文 -> 英语
        assert_eq!(
            resolve_target(
                "auto",
                "auto",
                "# 标题\n\n查看 https://github.com/ListenerGao/ai-translate 说明。\n\n```rust\nfn main() { println!(\"hello world\"); }\n```"
            ),
            "en"
        );
        assert_eq!(
            resolve_target("auto", "auto", "The character 中 means middle in English."),
            "zh"
        );
        // 日语/韩语含假名或谚文 -> 简体中文
        assert_eq!(resolve_target("auto", "auto", "日本語のテキストです"), "zh");
        assert_eq!(resolve_target("auto", "auto", "한국어 텍스트입니다"), "zh");
        // 显式指定源语言或目标语言时尊重用户选择
        assert_eq!(resolve_target("zh", "auto", "Hello"), "en");
        assert_eq!(resolve_target("en", "auto", "你好"), "zh");
        assert_eq!(resolve_target("auto", "ja", "你好"), "ja");
        assert_eq!(resolve_target("auto", "zh", "你好"), "zh");
        assert_eq!(language(0), "auto");
        assert_eq!(language_index("auto"), 0);
        assert_eq!(language_name("en"), "英语");
    }
}

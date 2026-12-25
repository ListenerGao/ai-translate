use crate::{collapse, trim};
use regex::Regex;
use std::sync::LazyLock;

static THINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)</?think\b").unwrap());
static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z]+").unwrap());
static HAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Script=Han}").unwrap());
static CJK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Hangul}]").unwrap());

pub fn translation(source: &str, output: &str, target: &str) -> Option<&'static str> {
    let source = trim(source);
    let output = trim(output);
    if output.is_empty() {
        return Some("empty");
    }
    if THINK.is_match(output) {
        return Some("think");
    }
    let long_enough = WORDS.find_iter(source).take(3).count() == 3;
    if long_enough && collapse(output).to_lowercase() == collapse(source).to_lowercase() {
        return Some("same-as-source");
    }
    // 旧版按 UTF-16 码元计长，东亚文字每个再加 2。
    let weight = source.encode_utf16().count() + 2 * CJK.find_iter(source).count();
    if output.encode_utf16().count() > weight * 4 + 20 {
        return Some("too-long");
    }
    if long_enough && target.to_lowercase().starts_with("zh") && !HAN.is_match(output) {
        return Some("wrong-language");
    }
    None
}

pub mod cache_key;
pub mod document;
pub mod endpoint;
pub mod glossary;
pub mod inline;
pub mod prompt;
pub mod translation;
pub mod validate;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MODEL_ID: &str = "index-translate-2b";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markup: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ErrorCode {
    Endpoint,
    NoKey,
    Unreachable,
    Unauthorized,
    Timeout,
    Server,
    Invalid,
}

// JavaScript 的 trim 和 \s 包含 BOM，不包含 U+0085。
fn is_space(ch: char) -> bool {
    ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}')
}

pub fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

fn collapse(text: &str) -> String {
    text.split(is_space)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// Index-Translate 的提示词使用官方语言名。
pub fn language_name(code: &str) -> Option<&'static str> {
    Some(match code.to_lowercase().as_str() {
        "en" => "英语",
        "zh" => "中文",
        "de" => "德语",
        "fr" => "法语",
        "es" => "西班牙语",
        "ja" => "日语",
        "ko" => "韩语",
        "pt" => "葡萄牙语",
        "ru" => "俄语",
        "ar" => "阿拉伯语",
        "it" => "意大利语",
        "nl" => "荷兰语",
        "pl" => "波兰语",
        "ro" => "罗马尼亚语",
        "sv" => "瑞典语",
        "tr" => "土耳其语",
        "hi" => "印地语",
        "vi" => "越南语",
        "th" => "泰语",
        "id" => "印尼语",
        "ms" => "马来语",
        "fil" => "菲律宾语",
        "ukr_cyrl" => "乌克兰语",
        "fas_arab" => "波斯语",
        "ces_latn" => "捷克语",
        "ell_grek" => "希腊语",
        "dan_latn" => "丹麦语",
        "hun_latn" => "匈牙利语",
        "fin_latn" => "芬兰语",
        "nob_latn" => "书面挪威语",
        "slk_latn" => "斯洛伐克语",
        "bul_cyrl" => "保加利亚语",
        _ => return None,
    })
}

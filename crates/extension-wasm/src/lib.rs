use ait_core::{
    glossary,
    inline::{self, Node},
};
use regex::Regex;
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashMap, sync::LazyLock};
use wasm_bindgen::prelude::*;

mod scheduler;

static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}").unwrap());
static HAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Han}").unwrap());
static JAPANESE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{Hiragana}\p{Katakana}\p{Han}]").unwrap());
static KOREAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Hangul}").unwrap());

#[wasm_bindgen]
pub fn already_target(text: &str, target: &str) -> bool {
    let target = target.to_lowercase();
    let pattern = match target.as_str() {
        "ja" => &*JAPANESE,
        "ko" => &*KOREAN,
        _ if target.starts_with("zh") => &*HAN,
        _ => return false,
    };
    pattern.find_iter(text).count() * 2 > LETTER.find_iter(text).count()
}

#[wasm_bindgen]
pub fn plain_text(input: &str) -> Result<String, JsError> {
    let nodes: Vec<Node> = serde_json::from_str(input)?;
    Ok(inline::plain_text(&nodes))
}

#[wasm_bindgen]
pub fn markup(input: &str) -> Result<Option<String>, JsError> {
    let nodes: Vec<Node> = serde_json::from_str(input)?;
    Ok(inline::can_use_markup(&nodes).then(|| inline::to_tagged(&nodes)))
}

#[wasm_bindgen]
pub fn strip_markers(text: &str) -> String {
    inline::strip_markers(text)
}

#[wasm_bindgen]
pub fn parse_markup(output: &str, source: &str) -> Result<String, JsError> {
    Ok(serde_json::to_string(&inline::parse_markup(
        output, source,
    ))?)
}

#[wasm_bindgen]
pub fn glossary_text(input: &str) -> String {
    glossary::parse(input)
        .entries
        .into_iter()
        .map(|entry| format!("{}={}", entry.from, entry.to))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Block {
    length: usize,
    link_share: f64,
    parent: Option<usize>,
    grandparent: Option<usize>,
}

#[wasm_bindgen]
pub fn page_metrics(
    input: &str,
    target_chars: usize,
    link_density: f64,
    og_article: bool,
) -> Result<String, JsError> {
    let blocks: Vec<Block> = serde_json::from_str(input)?;
    let total = blocks.iter().map(|b| b.length).sum::<usize>() + target_chars;
    let target_share = if total == 0 {
        0.0
    } else {
        target_chars as f64 / total as f64
    };
    let mut scores = HashMap::new();
    let mut count = 0;
    let mut length = 0;
    let mut max_length = 0;
    let mut selected = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if block.length < 80 || block.link_share >= 0.5 {
            continue;
        }
        selected.push(index);
        count += 1;
        length += block.length;
        max_length = max_length.max(block.length);
        if let Some(id) = block.parent {
            *scores.entry(id).or_insert(0.0) += block.length as f64;
        }
        if let Some(id) = block.grandparent {
            *scores.entry(id).or_insert(0.0) += block.length as f64 / 2.0;
        }
    }
    let concentration = if length == 0 {
        0.0
    } else {
        scores.values().copied().fold(0.0, f64::max) / length as f64
    };
    let enough = length >= 1500 && (count >= 5 || max_length >= 1500);
    let article = link_density <= 0.5 && (og_article || (enough && concentration >= 0.2));
    let round = |x: f64| (x * 100.0).round() / 100.0;
    Ok(json!({"article":article,"targetShare":round(target_share),"targetLanguage":target_share>=0.2,
        "longBlocks":count,"longChars":length,"maxBlockChars":max_length,"concentration":round(concentration),
        "linkDensity":round(link_density),"selected":selected}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules_and_language() {
        assert!(already_target("中文测试", "zh"));
        assert!(already_target("これはテストです", "ja"));
        assert!(!already_target("AI中文", "zh"));
        assert_eq!(glossary_text("AI=人工智能\nai=重复\nbad"), "AI=人工智能");
        let result = page_metrics(
            r#"[{"length":1500,"linkShare":0.1,"parent":1}]"#,
            375,
            0.5,
            false,
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(value["article"], true);
        assert_eq!(value["targetLanguage"], true);
    }
}

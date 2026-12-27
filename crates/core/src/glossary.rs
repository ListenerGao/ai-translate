use crate::trim;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub from: String,
    pub to: String,
}

pub fn builtin() -> Vec<Entry> {
    [
        ("mockup", "设计稿"),
        ("single source of truth", "单一事实来源"),
        ("sequence transduction", "序列转导"),
        ("under the hood", "底层"),
    ]
    .into_iter()
    .map(|(from, to)| Entry {
        from: from.into(),
        to: to.into(),
    })
    .collect()
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct LineError {
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct ParsedGlossary {
    pub entries: Vec<Entry>,
    pub errors: Vec<LineError>,
}

pub fn parse(input: &str) -> ParsedGlossary {
    let mut result = ParsedGlossary::default();
    let mut seen = HashSet::new();
    for (index, raw) in input.split('\n').enumerate() {
        let line = trim(raw);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let message = match line.split_once('=') {
            None => "缺少「=」，格式应为 原文=译文".to_owned(),
            Some((from, to)) if trim(from).is_empty() || trim(to).is_empty() => {
                "原文和译文都不能为空".to_owned()
            }
            Some((from, _)) if !seen.insert(trim(from).to_lowercase()) => {
                format!("「{}」重复，只保留第一条", trim(from))
            }
            Some((from, to)) => {
                result.entries.push(Entry {
                    from: trim(from).into(),
                    to: trim(to).into(),
                });
                continue;
            }
        };
        result.errors.push(LineError {
            line: index + 1,
            message,
        });
    }
    result
}

fn word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

// JS 的非 Unicode /i 按单个字符转大写，不能把非 ASCII 字符折叠到 ASCII。
fn fold(ch: char) -> char {
    let mut upper = ch.to_uppercase();
    let first = upper.next().unwrap_or(ch);
    if upper.next().is_some() || (!ch.is_ascii() && first.is_ascii()) {
        ch
    } else {
        first
    }
}

pub fn matching(text: &str, entries: &[Entry]) -> Vec<Entry> {
    let text: String = text.chars().map(fold).collect();
    entries
        .iter()
        .filter(|entry| {
            let trimmed = trim(&entry.from);
            if trimmed.is_empty() {
                return false;
            }
            let term: String = trimmed.chars().map(fold).collect();
            let starts_word = term.starts_with(word);
            let ends_word = term.ends_with(word);
            let mut offset = 0;
            while let Some(index) = text[offset..].find(&term) {
                let start = offset + index;
                let end = start + term.len();
                if !(starts_word && text[..start].ends_with(word)
                    || ends_word && text[end..].starts_with(word))
                {
                    return true;
                }
                offset = start + text[start..].chars().next().unwrap().len_utf8();
            }
            false
        })
        .cloned()
        .collect()
}

pub fn merge(primary: &[Entry], secondary: &[Entry]) -> Vec<Entry> {
    let seen: HashSet<_> = primary
        .iter()
        .map(|entry| trim(&entry.from).to_lowercase())
        .collect();
    primary
        .iter()
        .chain(
            secondary
                .iter()
                .filter(|entry| !seen.contains(&trim(&entry.from).to_lowercase())),
        )
        .cloned()
        .collect()
}

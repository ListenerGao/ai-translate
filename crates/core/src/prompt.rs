use crate::{glossary::Entry, language_name, trim};

pub const VERSION: u32 = 1;

pub fn build(
    text: &str,
    source: &str,
    target: &str,
    glossary: &[Entry],
    markers: &[&str],
) -> Result<String, String> {
    let target = language_name(target).ok_or_else(|| format!("不支持的目标语言：{target}"))?;
    let source = if trim(source).is_empty() || trim(source).eq_ignore_ascii_case("auto") {
        ""
    } else {
        language_name(source).unwrap_or(source)
    };
    let body = trim(text);
    let mut constraints = Vec::new();
    if !markers.is_empty() {
        let sample = markers[..markers.len().min(3)].join("、");
        constraints.push(format!(
            "【硬性要求】保留所有的标记（如 {sample}）原样不变，标记内的文字照常翻译"
        ));
    }
    if !glossary.is_empty() {
        let terms = glossary
            .iter()
            .map(|entry| format!("{}→{}", trim(&entry.from), trim(&entry.to)))
            .collect::<Vec<_>>()
            .join("、");
        constraints.push(format!("【硬性要求】专名/术语对照: {terms}"));
    }
    if constraints.is_empty() {
        return Ok(format!(
            "请将以下{source}文本翻译为{target}，直接输出翻译结果，不要进行任何解释。\n\n{body}"
        ));
    }
    let requirements = constraints
        .iter()
        .enumerate()
        .map(|(i, rule)| format!("{}. {rule}", i + 1))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(format!(
        "请将以下{source}文本翻译成{target}，并且严格遵循所有约束要求。\n\n【源文】\n{body}\n\n【约束要求】\n{requirements}\n\n只输出译文，不要有任何额外说明。"
    ))
}

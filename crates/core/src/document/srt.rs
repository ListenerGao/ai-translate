use super::{LETTER, Lines, Syntax, Translations, Unit, restore, unit};
use crate::{inline::Node, trim};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

static TIMING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9]{1,2}:[0-9]{2}:[0-9]{2}[,.][0-9]{1,3}\s*-->\s*[0-9]{1,2}:[0-9]{2}:[0-9]{2}[,.][0-9]{1,3}(?:\s.*)?$").unwrap()
});
static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</?(?:b|i|u|font)(?-u:\b)[^>]*>|\{\\[^}]*\}").unwrap());
static PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\{\\[^}]*\}\s*)*").unwrap());
static CJK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Hangul}　-〿＀-￯]").unwrap());
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\u{feff}]+").unwrap());

#[derive(Debug)]
pub struct FormatError {
    pub line: usize,
    pub message: &'static str,
}

#[derive(Debug)]
pub struct Srt<'a> {
    source: Lines<'a>,
    cues: Vec<Cue>,
}

#[derive(Debug)]
struct Cue {
    unit: Unit,
    lines: Range<usize>,
    prefix: String,
    wrappers: Vec<Syntax>,
    syntax: Vec<Syntax>,
}

fn join_lines(lines: &[&str]) -> String {
    let mut output = String::new();
    let mut previous_cjk = false;
    for line in lines {
        let text = trim(line);
        if text.is_empty() {
            continue;
        }
        let first = text.chars().next().unwrap();
        if !output.is_empty() && !(previous_cjk && CJK.is_match(first.encode_utf8(&mut [0; 4]))) {
            output.push(' ');
        }
        output.push_str(text);
        let last = text.chars().next_back().unwrap();
        previous_cjk = CJK.is_match(last.encode_utf8(&mut [0; 4]));
    }
    output
}

fn tag_name(tag: &str) -> &str {
    tag.trim_start_matches(['<', '/'])
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .next()
        .unwrap()
}

fn balanced(text: &str) -> bool {
    let mut stack = Vec::new();
    for found in TAG.find_iter(text) {
        let tag = found.as_str();
        if tag.starts_with("</") {
            let Some(open): Option<&str> = stack.pop() else {
                return false;
            };
            if !open.eq_ignore_ascii_case(tag_name(tag)) {
                return false;
            }
        } else if tag.starts_with('<') {
            stack.push(tag_name(tag));
            if stack.len() > 128 {
                return false;
            }
        }
    }
    stack.is_empty()
}

fn parse_tags(text: &str) -> (Vec<Node>, Vec<Syntax>) {
    let paired = balanced(text);
    let mut nodes = Vec::new();
    let mut syntax: Vec<Syntax> = Vec::new();
    let mut stack: Vec<(u64, Vec<Node>)> = Vec::new();
    let mut pos = 0;
    for found in TAG.find_iter(text) {
        if found.start() > pos {
            nodes.push(Node::Text {
                text: text[pos..found.start()].into(),
            });
        }
        pos = found.end();
        let tag = found.as_str();
        if paired && tag.starts_with("</") {
            let (id, mut parent) = stack.pop().unwrap();
            syntax[id as usize - 1].close = tag.into();
            parent.push(Node::Tag {
                id,
                children: nodes,
            });
            nodes = parent;
            continue;
        }
        syntax.push(Syntax {
            open: tag.into(),
            close: String::new(),
            link: false,
        });
        let id = syntax.len() as u64;
        if paired && tag.starts_with('<') {
            stack.push((id, std::mem::take(&mut nodes)));
        } else {
            nodes.push(Node::Atom { id, text: None });
        }
    }
    if pos < text.len() {
        nodes.push(Node::Text {
            text: text[pos..].into(),
        });
    }
    (nodes, syntax)
}

fn renumber(nodes: &mut [Node], old: &[Syntax], syntax: &mut Vec<Syntax>) {
    for node in nodes {
        let id = match node {
            Node::Tag { id, .. } | Node::Atom { id, .. } => id,
            Node::Text { .. } => continue,
        };
        syntax.push(old[*id as usize - 1].clone());
        *id = syntax.len() as u64;
        if let Node::Tag { children, .. } = node {
            renumber(children, old, syntax);
        }
    }
}

fn cue(lines: &[&str], range: Range<usize>, number: usize) -> Option<Cue> {
    let text = join_lines(&lines[range.clone()]);
    let prefix = PREFIX.find(&text).unwrap().as_str();
    let (mut nodes, old) = parse_tags(&text[prefix.len()..]);
    let mut wrappers = Vec::new();
    loop {
        let mut same = None;
        for node in &nodes {
            match node {
                Node::Text { text } if trim(text).is_empty() => continue,
                Node::Tag { id, .. } if same.is_none_or(|prev| prev == &old[*id as usize - 1]) => {
                    same = Some(&old[*id as usize - 1])
                }
                _ => {
                    same = None;
                    break;
                }
            }
        }
        let Some(wrapper) = same else {
            break;
        };
        wrappers.push(wrapper.clone());
        let mut unwrapped: Vec<Node> = Vec::new();
        for node in nodes.into_iter().flat_map(|node| match node {
            Node::Tag { children, .. } => children,
            _ => vec![node],
        }) {
            if let (Some(Node::Text { text: prev }), Node::Text { text }) =
                (unwrapped.last_mut(), &node)
            {
                prev.push_str(text);
            } else {
                unwrapped.push(node);
            }
        }
        nodes = unwrapped;
    }
    let mut syntax = Vec::new();
    renumber(&mut nodes, &old, &mut syntax);
    let unit = unit(format!("s{number}"), range.start + 1, &nodes);
    if !LETTER.is_match(&unit.segment.text) {
        return None;
    }
    Some(Cue {
        unit,
        lines: range,
        prefix: prefix.into(),
        wrappers,
        syntax,
    })
}

pub fn parse(input: &str) -> Result<Srt<'_>, FormatError> {
    let source = Lines::new(input);
    let lines = &source.lines;
    let mut cues = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let index = trim(lines[i]);
        if index.is_empty() {
            i += 1;
            continue;
        }
        if !index.bytes().all(|ch| ch.is_ascii_digit()) {
            return Err(FormatError {
                line: i + 1,
                message: "这里应该是字幕序号（一个数字）",
            });
        }
        if !lines.get(i + 1).is_some_and(|s| TIMING.is_match(trim(s))) {
            return Err(FormatError {
                line: i + 2,
                message: "这里应该是时间轴，如 00:00:01,000 --> 00:00:03,500",
            });
        }
        i += 2;
        let start = i;
        while i < lines.len() && !trim(lines[i]).is_empty() {
            if TIMING.is_match(trim(lines[i])) {
                return Err(FormatError {
                    line: i + 1,
                    message: "字幕文字里出现了时间轴：上一条字幕后面缺了空行",
                });
            }
            i += 1;
        }
        if let Some(cue) = cue(lines, start..i, cues.len() + 1) {
            cues.push(cue);
        }
    }
    Ok(Srt { source, cues })
}

fn rebuild(nodes: &[Node], syntax: &[Syntax]) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            Node::Text { text } => out.push_str(&SPACE.replace_all(text, " ")),
            Node::Atom { id, .. } => {
                if let Some(tag) = usize::try_from(*id)
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|idx| syntax.get(idx))
                {
                    out.push_str(&tag.open);
                }
            }
            Node::Tag { id, children } => {
                if let Some(tag) = usize::try_from(*id)
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|idx| syntax.get(idx))
                {
                    out.push_str(&tag.open);
                    out.push_str(&rebuild(children, syntax));
                    out.push_str(&tag.close);
                } else {
                    out.push_str(&rebuild(children, syntax));
                }
            }
        }
    }
    out
}

impl Srt<'_> {
    pub fn units(&self) -> impl Iterator<Item = &Unit> {
        self.cues.iter().map(|cue| &cue.unit)
    }

    pub fn render(&self, translations: &Translations, bilingual: bool) -> String {
        let lines = &self.source.lines;
        let mut output = Vec::new();
        let mut pos = 0;
        for cue in &self.cues {
            let Some(text) = translations.get(&cue.unit.segment.id) else {
                continue;
            };
            let mut translated = restore(&cue.unit, text, &cue.syntax, rebuild);
            if translated.is_empty() {
                continue;
            }
            let end = if bilingual {
                cue.lines.end
            } else {
                cue.lines.start
            };
            output.extend(lines[pos..end].iter().map(|s| s.to_string()));
            for tag in cue.wrappers.iter().rev() {
                translated = format!("{}{}{}", tag.open, translated, tag.close);
            }
            if !bilingual {
                translated.insert_str(0, &cue.prefix);
            }
            output.push(translated);
            pos = cue.lines.end;
        }
        output.extend(lines[pos..].iter().map(|s| s.to_string()));
        self.source.join(&output)
    }
}

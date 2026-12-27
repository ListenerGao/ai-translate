use crate::{collapse, is_space, trim};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::LazyLock};

pub const MAX_MARKERS: usize = 20;
static MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?g[0-9]+>|<x[0-9]+/>").unwrap());
static CJK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Han}　-〿＀-￯]").unwrap());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Node {
    Text {
        text: String,
    },
    Tag {
        id: u64,
        children: Vec<Node>,
    },
    Atom {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
}

fn write_nodes(nodes: &[Node], tagged: bool, output: &mut String) {
    use std::fmt::Write;
    for node in nodes {
        match node {
            Node::Text { text } => output.push_str(text),
            Node::Atom { id, text } => {
                if tagged {
                    write!(output, "<x{id}/>").unwrap();
                } else if let Some(text) = text {
                    output.push_str(text);
                }
            }
            Node::Tag { id, children } => {
                if tagged {
                    write!(output, "<g{id}>").unwrap();
                }
                write_nodes(children, tagged, output);
                if tagged {
                    write!(output, "</g{id}>").unwrap();
                }
            }
        }
    }
}

pub fn plain_text(nodes: &[Node]) -> String {
    let mut output = String::new();
    write_nodes(nodes, false, &mut output);
    collapse(&output)
}

pub fn to_tagged(nodes: &[Node]) -> String {
    let mut output = String::new();
    write_nodes(nodes, true, &mut output);
    collapse(&output)
}

pub fn can_use_markup(nodes: &[Node]) -> bool {
    fn count(nodes: &[Node], plain: &mut String) -> usize {
        let mut total = 0;
        for node in nodes {
            total += match node {
                Node::Text { text } => {
                    if MARKER.is_match(text) {
                        return MAX_MARKERS + 1;
                    }
                    plain.push_str(text);
                    0
                }
                Node::Atom { .. } => {
                    // 原子节点打断两侧相邻纯文本，防止误报
                    plain.push('\0');
                    1
                }
                Node::Tag { children, .. } => {
                    plain.push('\0');
                    let inner = count(children, plain);
                    plain.push('\0');
                    2 + inner
                }
            };
            if total > MAX_MARKERS {
                break;
            }
        }
        total
    }
    let mut plain = String::new();
    let total = count(nodes, &mut plain);
    (1..=MAX_MARKERS).contains(&total) && !MARKER.is_match(&plain)
}

pub fn markers(text: &str) -> Vec<&str> {
    MARKER.find_iter(text).map(|m| m.as_str()).collect()
}

pub fn strip_markers(text: &str) -> String {
    collapse(&MARKER.replace_all(text, ""))
}

fn marker_id(marker: &str) -> Option<u64> {
    marker
        .trim_matches(|c: char| !c.is_ascii_digit())
        .parse()
        .ok()
}

pub fn parse_markup(output: &str, source: &str) -> Option<Vec<Node>> {
    let mut tags = HashSet::new();
    let mut atoms = HashSet::new();
    for marker in markers(source) {
        let id = marker_id(marker)?;
        if marker.starts_with("<x") {
            atoms.insert(id);
        } else {
            tags.insert(id);
        }
    }
    let mut stack: Vec<(u64, Vec<Node>)> = Vec::new();
    let mut current = Vec::new();
    let mut position = 0;
    for found in MARKER.find_iter(output) {
        if found.start() > position {
            current.push(Node::Text {
                text: output[position..found.start()].into(),
            });
        }
        position = found.end();
        let marker = found.as_str();
        let id = marker_id(marker)?;
        if marker.starts_with("<x") {
            if !atoms.remove(&id) {
                return None;
            }
            current.push(Node::Atom { id, text: None });
        } else if marker.starts_with("</") {
            let (open, mut parent) = stack.pop()?;
            if open != id {
                return None;
            }
            parent.push(Node::Tag {
                id,
                children: current,
            });
            current = parent;
        } else {
            if !tags.remove(&id) {
                return None;
            }
            stack.push((id, std::mem::take(&mut current)));
        }
    }
    if !stack.is_empty() || !tags.is_empty() || !atoms.is_empty() {
        return None;
    }
    if position < output.len() {
        current.push(Node::Text {
            text: output[position..].into(),
        });
    }
    Some(current)
}

pub fn normalize_spacing(output: &str, target: &str) -> String {
    if !target.to_lowercase().starts_with("zh") {
        return output.into();
    }
    let mut parts = Vec::new();
    let mut pos = 0;
    for found in MARKER.find_iter(output) {
        parts.push(&output[pos..found.start()]);
        parts.push(found.as_str());
        pos = found.end();
    }
    parts.push(&output[pos..]);
    // 逐段查找左右可见字符。原样保留的元素会打断中文间距合并。
    let mut right = vec![false; parts.len()];
    let mut next = false;
    for i in (0..parts.len()).rev() {
        right[i] = next;
        if i % 2 == 1 {
            if parts[i].starts_with("<x") {
                next = false;
            }
        } else if let Some(ch) = trim(parts[i]).chars().next() {
            next = CJK.is_match(ch.encode_utf8(&mut [0; 4]));
        }
    }
    let mut result = String::new();
    let mut previous = false;
    for (i, part) in parts.into_iter().enumerate() {
        if i % 2 == 1 {
            if part.starts_with("<x") {
                previous = false;
            }
            result.push_str(part);
            continue;
        }
        let visible = trim(part);
        let first = visible
            .chars()
            .next()
            .map(|ch| CJK.is_match(ch.encode_utf8(&mut [0; 4])));
        let last = visible
            .chars()
            .next_back()
            .map(|ch| CJK.is_match(ch.encode_utf8(&mut [0; 4])));
        let mut text = part;
        if i > 0 && previous && first.unwrap_or(right[i]) {
            text = text.trim_start_matches(is_space);
        }
        if i + 1 < right.len() && last.unwrap_or(previous) && right[i] {
            text = text.trim_end_matches(is_space);
        }
        result.push_str(text);
        previous = last.unwrap_or(previous);
    }
    result
}

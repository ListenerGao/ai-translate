use super::super::{LETTER, Syntax};
use crate::{inline::Node, is_space, trim};
use regex::Regex;
use std::sync::LazyLock;

static ATOM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\[\^[^\]\s]+\]|<(?:[A-Za-z][A-Za-z0-9+.-]{1,31}:[^\s<>]*|[^\s<>@]+@[^\s<>@]+)>|</?[A-Za-z][A-Za-z0-9-]*(?:\s[^<>]*)?/?>|(?s:<!--.*?-->))").unwrap()
});
static PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{P}").unwrap());
static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\p{P}\p{S}]").unwrap());
static NEWLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\n\s*").unwrap());
const BACKTICK: char = '\x60';

fn run(text: &str, ch: char) -> usize {
    text.bytes().take_while(|&b| b == ch as u8).count()
}

fn code_end(text: &str) -> Option<usize> {
    let size = run(text, BACKTICK);
    let mut offset = size;
    while let Some(index) = text[offset..].find(BACKTICK) {
        offset += index;
        let len = run(&text[offset..], BACKTICK);
        offset += len;
        if len == size {
            return Some(offset);
        }
    }
    None
}

fn closing(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    let mut pos = 0;
    while pos < text.len() {
        let part = &text[pos..];
        let ch = part.chars().next()?;
        pos += ch.len_utf8();
        if ch == '\\' {
            pos += text[pos..].chars().next()?.len_utf8();
        } else if ch == BACKTICK {
            pos += code_end(part).unwrap_or(1) - 1;
        } else if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(pos - 1);
            }
        }
    }
    None
}

fn emphasis_end(text: &str, mark: &str) -> Option<usize> {
    let ch = mark.chars().next()?;
    let mut pos = mark.len();
    while pos < text.len() {
        let part = &text[pos..];
        let next = part.chars().next()?;
        if next == ch {
            let count = run(part, ch);
            let before = text[..pos].chars().next_back()?;
            let after = part[count..].chars().next();
            if count == mark.len()
                && pos > mark.len()
                && !is_space(before)
                && !(ch == '_' && after.is_some_and(char::is_alphanumeric))
            {
                return Some(pos);
            }
            pos += count;
        } else if next == BACKTICK {
            pos += code_end(part).unwrap_or(1);
        } else {
            pos += next.len_utf8();
            if next == '\\' {
                pos += text[pos..].chars().next()?.len_utf8();
            }
        }
    }
    None
}

enum Token<'a> {
    Atom {
        raw: &'a str,
        plain: &'a str,
    },
    Tag {
        open: &'a str,
        inner: &'a str,
        close: &'a str,
        link: bool,
    },
}

use std::collections::HashMap;

struct ScanCache {
    brackets: Option<HashMap<usize, usize>>,
    parens: Option<HashMap<usize, usize>>,
    no_backtick_len: [bool; 8],
    no_emph: [bool; 5],
}

fn precompute_pairs(text: &str, open: char, close: char) -> HashMap<usize, usize> {
    let mut stack = Vec::new();
    let mut pairs = HashMap::new();
    let mut pos = 0;
    while pos < text.len() {
        let part = &text[pos..];
        let Some(ch) = part.chars().next() else {
            break;
        };
        if ch == '\\' {
            pos += ch.len_utf8();
            if let Some(next) = text[pos..].chars().next() {
                pos += next.len_utf8();
            }
        } else if ch == BACKTICK {
            pos += code_end(part).unwrap_or(1);
        } else if ch == open {
            stack.push(pos);
            pos += ch.len_utf8();
        } else if ch == close {
            if let Some(start) = stack.pop() {
                pairs.insert(start, pos);
            }
            pos += ch.len_utf8();
        } else {
            pos += ch.len_utf8();
        }
    }
    pairs
}

impl ScanCache {
    fn new(full: &str) -> Self {
        let precompute = full.len() > 256;
        Self {
            brackets: precompute.then(|| precompute_pairs(full, '[', ']')),
            parens: precompute.then(|| precompute_pairs(full, '(', ')')),
            no_backtick_len: [false; 8],
            no_emph: [false; 5],
        }
    }

    fn closing_bracket(&self, text: &str, abs_pos: usize) -> Option<usize> {
        if let Some(map) = &self.brackets {
            map.get(&abs_pos).map(|&end| end - abs_pos)
        } else {
            closing(text, '[', ']')
        }
    }

    fn closing_paren(&self, text: &str, abs_pos: usize) -> Option<usize> {
        if let Some(map) = &self.parens {
            map.get(&abs_pos).map(|&end| end - abs_pos)
        } else {
            closing(text, '(', ')')
        }
    }

    fn emph_index(mark: &str) -> Option<usize> {
        match mark {
            "**" => Some(0),
            "__" => Some(1),
            "~~" => Some(2),
            "*" => Some(3),
            "_" => Some(4),
            _ => None,
        }
    }
}

fn token<'a>(
    text: &'a str,
    pos: usize,
    previous: Option<char>,
    cache: &mut ScanCache,
) -> Option<Token<'a>> {
    let ch = text.chars().next()?;
    if ch == '\\' && text[1..].chars().next()?.is_ascii_punctuation() {
        return Some(Token::Atom {
            raw: &text[..2],
            plain: &text[1..2],
        });
    }
    if ch == BACKTICK {
        let size = run(text, BACKTICK);
        if size < cache.no_backtick_len.len() && cache.no_backtick_len[size] {
            return None;
        }
        let Some(end) = code_end(text) else {
            if size < cache.no_backtick_len.len() {
                cache.no_backtick_len[size] = true;
            }
            return None;
        };
        return Some(Token::Atom {
            raw: &text[..end],
            plain: trim(&text[size..end - size]),
        });
    }
    if matches!(ch, '[' | '<')
        && let Some(found) = ATOM.find(text)
    {
        return Some(Token::Atom {
            raw: found.as_str(),
            plain: "",
        });
    }
    let image = text.starts_with("![");
    if image || ch == '[' {
        let start = usize::from(image);
        let rel_bracket = cache.closing_bracket(&text[start..], pos + start)?;
        let bracket = start + rel_bracket;
        let tail = &text[bracket + 1..];
        let end = if tail.starts_with('(') {
            cache.closing_paren(tail, pos + bracket + 1)?
        } else if !image && tail.starts_with('[') {
            tail.find(']')?
        } else {
            return None;
        };
        let end = bracket + 2 + end;
        if image {
            return Some(Token::Atom {
                raw: &text[..end],
                plain: "",
            });
        }
        return Some(Token::Tag {
            open: "[",
            inner: &text[1..bracket],
            close: &text[bracket..end],
            link: true,
        });
    }
    let mark = ["**", "__", "~~", "*", "_"]
        .into_iter()
        .find(|mark| text.starts_with(mark))?;
    if text[mark.len()..].chars().next().is_none_or(is_space)
        || (ch == '_' && previous.is_some_and(char::is_alphanumeric))
    {
        return None;
    }
    let idx = ScanCache::emph_index(mark);
    if idx.is_some_and(|i| cache.no_emph[i]) {
        return None;
    }
    let Some(end) = emphasis_end(text, mark) else {
        if let Some(i) = idx {
            cache.no_emph[i] = true;
        }
        return None;
    };
    Some(Token::Tag {
        open: mark,
        inner: &text[mark.len()..end],
        close: mark,
        link: false,
    })
}

pub fn parse(text: &str, syntax: &mut Vec<Syntax>, depth: usize) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut start = 0;
    let mut pos = 0;
    let mut cache = ScanCache::new(text);
    while pos < text.len() && depth < 128 {
        let part = &text[pos..];
        let ch = part.chars().next().unwrap();
        let Some(token) = token(part, pos, text[..pos].chars().next_back(), &mut cache) else {
            pos += if matches!(ch, '*' | '_' | '~' | BACKTICK) {
                run(part, ch)
            } else {
                ch.len_utf8()
            };
            continue;
        };
        if pos > start {
            nodes.push(Node::Text {
                text: text[start..pos].into(),
            });
        }
        let id = syntax.len() as u64 + 1;
        match token {
            Token::Atom { raw, plain } => {
                syntax.push(Syntax {
                    open: raw.into(),
                    close: String::new(),
                    link: false,
                });
                nodes.push(Node::Atom {
                    id,
                    text: Some(plain.into()),
                });
                pos += raw.len();
            }
            Token::Tag {
                open,
                inner,
                close,
                link,
            } => {
                syntax.push(Syntax {
                    open: open.into(),
                    close: close.into(),
                    link,
                });
                nodes.push(Node::Tag {
                    id,
                    children: parse(inner, syntax, depth + 1),
                });
                pos += open.len() + inner.len() + close.len();
            }
        }
        start = pos;
    }
    if start < text.len() {
        nodes.push(Node::Text {
            text: text[start..].into(),
        });
    }
    nodes
}

pub fn has_words(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Text { text } => LETTER.is_match(text),
        Node::Tag { children, .. } => has_words(children),
        Node::Atom { .. } => false,
    })
}

pub fn only_links(nodes: &[Node], syntax: &[Syntax]) -> bool {
    nodes.iter().all(|node| match node {
        Node::Text { text } => text
            .chars()
            .all(|ch| is_space(ch) || "|·•,;/\\-".contains(ch)),
        Node::Tag { id, children } => syntax[*id as usize - 1].link || only_links(children, syntax),
        Node::Atom { .. } => true,
    })
}

fn tight(ch: Option<char>) -> bool {
    ch.is_some_and(|ch| !SEPARATOR.is_match(ch.encode_utf8(&mut [0; 4])))
}

fn punctuation(ch: char) -> bool {
    !"*_~[]()\x60\\<>!".contains(ch) && PUNCT.is_match(ch.encode_utf8(&mut [0; 4]))
}

fn edge(node: &Node, syntax: &[Syntax], last: bool) -> Option<char> {
    let text = match node {
        Node::Text { text } => text,
        Node::Atom { id, .. } => &syntax[*id as usize - 1].open,
        Node::Tag { id, .. } => {
            let tag = &syntax[*id as usize - 1];
            if last { &tag.close } else { &tag.open }
        }
    };
    if last {
        text.chars().next_back()
    } else {
        text.chars().next()
    }
}

pub fn rebuild(nodes: &[Node], syntax: &[Syntax]) -> String {
    let mut result = String::new();
    for (index, node) in nodes.iter().enumerate() {
        match node {
            Node::Text { text } => result.push_str(&NEWLINE.replace_all(text, " ")),
            Node::Atom { id, .. } => result.push_str(&syntax[*id as usize - 1].open),
            Node::Tag { id, children } => {
                let tag = &syntax[*id as usize - 1];
                let inner = rebuild(children, syntax);
                let before = index
                    .checked_sub(1)
                    .and_then(|i| edge(&nodes[i], syntax, true));
                let after = nodes.get(index + 1).and_then(|n| edge(n, syntax, false));
                if tag.link || !(tight(before) || tight(after)) {
                    result.push_str(&tag.open);
                    result.push_str(&inner);
                    result.push_str(&tag.close);
                    continue;
                }
                let mark = tag.open.replace('_', "*");
                let body = inner.trim_matches(punctuation);
                if body.is_empty() {
                    result.push_str(&format!("{mark}{inner}{mark}"));
                } else {
                    let start = inner.len() - inner.trim_start_matches(punctuation).len();
                    result.push_str(&format!(
                        "{}{mark}{body}{mark}{}",
                        &inner[..start],
                        &inner[start + body.len()..]
                    ));
                }
            }
        }
    }
    result
}

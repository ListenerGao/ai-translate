mod inline;

use super::{LETTER, Lines, Syntax, Translations, Unit, restore, unit};
use crate::{is_space, trim};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\x60{3,}|~{3,})").unwrap());
static RULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^ {0,3}(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})$").unwrap()
});
static HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^( {0,3}#{1,6}[ \t]+)(.*?)((?:[ \t]+#+)?[ \t]*)$").unwrap());
static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ {0,3}> ?").unwrap());
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^( *(?:[-*+]|[0-9]{1,9}[.)]) +)(\[[ xX]\] +)?(.*)$").unwrap());
static DEFINITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^ {0,3}\[[^\]]+\]:\s*\S").unwrap());
static TABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^ *\|? *:?-+:? *(?:\| *:?-+:? *)*\|? *$").unwrap());
static SETEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ {0,3}(?:=+|-+)[ \t]*$").unwrap());
static HTML: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^ {0,3}(?:<!--|<(?:pre|script|style|textarea)(?:[\s>]|$)|</?(?:address|article|aside|blockquote|body|center|details|dialog|dd|div|dl|dt|fieldset|figcaption|figure|footer|form|h[1-6]|head|header|hr|html|iframe|li|main|nav|ol|p|picture|section|summary|table|tbody|td|tfoot|th|thead|tr|ul|video|audio|img|br)(?:[\s/>]|$)|</?[A-Za-z][A-Za-z0-9-]*(?:\s[^<>]*)?/?>\s*$)").unwrap()
});
static RAW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*<(?:pre|script|style|textarea)").unwrap());
static RAW_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</(?:pre|script|style|textarea)>").unwrap());

pub struct Markdown<'a> {
    source: Lines<'a>,
    units: Vec<Unit>,
    blocks: Vec<Block<'a>>,
}

struct Data {
    index: usize,
    syntax: Vec<Syntax>,
    text: String,
}

enum Layout<'a> {
    Heading(&'a str, &'a str),
    Item(&'a str, usize),
    Paragraph(&'a str),
}

struct Cell<'a> {
    raw: &'a str,
    data: Option<Data>,
}

enum Block<'a> {
    Raw(Range<usize>),
    Text(Range<usize>, Data, Layout<'a>),
    Quote(usize, Vec<&'a str>, Vec<Block<'a>>),
    Table(usize, Vec<Cell<'a>>),
}

fn starts_block(line: &str) -> bool {
    FENCE.is_match(line)
        || RULE.is_match(line)
        || HEADING.is_match(line)
        || QUOTE.is_match(line)
        || ITEM.is_match(line)
        || HTML.is_match(line)
}

fn html_end(lines: &[&str], start: usize) -> usize {
    let first = lines[start];
    let comment = first.trim_start().starts_with("<!--");
    let raw = RAW.is_match(first);
    let mut i = start;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if if comment {
            line.contains("-->")
        } else if raw {
            RAW_END.is_match(line)
        } else {
            lines.get(i).is_none_or(|l| trim(l).is_empty())
        } {
            break;
        }
    }
    i
}

fn split_row(line: &str) -> Vec<&str> {
    let mut cells = Vec::new();
    let mut start = 0;
    for (index, _) in line.match_indices('|') {
        if !line[..index].ends_with('\\') {
            cells.push(&line[start..index]);
            start = index + 1;
        }
    }
    cells.push(&line[start..]);
    cells
}

fn data(units: &mut Vec<Unit>, text: &str, line: usize) -> Option<Data> {
    let text = trim(text);
    if !LETTER.is_match(text) {
        return None;
    }
    let mut syntax = Vec::new();
    let nodes = inline::parse(text, &mut syntax, 0);
    if !inline::has_words(&nodes) || inline::only_links(&nodes, &syntax) {
        return None;
    }
    let index = units.len();
    units.push(unit(format!("m{}", index + 1), line + 1, &nodes));
    Some(Data {
        index,
        syntax,
        text: text.into(),
    })
}

fn blocks<'a>(
    lines: &[&'a str],
    offset: usize,
    units: &mut Vec<Unit>,
    depth: usize,
) -> Vec<Block<'a>> {
    let mut output = Vec::new();
    let mut i = 0;
    let mut in_list = false;
    if depth == 0
        && let Some(&first @ ("---" | "+++")) = lines.first()
        && let Some(end) = lines
            .iter()
            .skip(1)
            .position(|&line| line == first || (first == "---" && line == "..."))
    {
        i = end + 2;
        output.push(Block::Raw(offset..offset + i));
    }
    while i < lines.len() {
        let start = i;
        let line = lines[i];
        let indent = &line[..line.len() - line.trim_start_matches(is_space).len()];
        if indent.is_empty() && !ITEM.is_match(line) {
            in_list = false;
        }
        if trim(line).is_empty() || RULE.is_match(line) || DEFINITION.is_match(line) {
            i += 1;
        } else if !in_list && (line.starts_with("    ") || line.starts_with('\t')) {
            while i < lines.len()
                && (lines[i].starts_with("    ")
                    || lines[i].starts_with('\t')
                    || trim(lines[i]).is_empty())
            {
                i += 1;
            }
        } else if let Some(fence) = FENCE.captures(line) {
            let mark = &fence[1];
            i += 1;
            while i < lines.len() {
                let end = trim(lines[i]);
                i += 1;
                if end.starts_with(mark) && end.bytes().all(|b| b == mark.as_bytes()[0]) {
                    break;
                }
            }
        } else if HTML.is_match(line) {
            i = html_end(lines, start);
        } else if let Some(heading) = HEADING.captures(line) {
            i += 1;
            if let Some(data) = data(units, &heading[2], offset + start) {
                output.push(Block::Text(
                    offset + start..offset + i,
                    data,
                    Layout::Heading(
                        heading.get(1).unwrap().as_str(),
                        heading.get(3).unwrap().as_str(),
                    ),
                ));
                continue;
            }
        } else if line.contains('|')
            && lines
                .get(i + 1)
                .is_some_and(|s| s.contains('|') && s.contains('-') && TABLE.is_match(s))
        {
            while i < lines.len() && lines[i].contains('|') {
                if i == start + 1 {
                    output.push(Block::Raw(offset + i..offset + i + 1));
                } else {
                    let cells = split_row(lines[i])
                        .into_iter()
                        .map(|raw| Cell {
                            raw,
                            data: data(units, raw, offset + i),
                        })
                        .collect();
                    output.push(Block::Table(offset + i, cells));
                }
                i += 1;
            }
            continue;
        } else if QUOTE.is_match(line) && depth < 128 {
            let mut prefixes = Vec::new();
            let mut inner = Vec::new();
            while i < lines.len() {
                let Some(prefix) = QUOTE.find(lines[i]) else {
                    break;
                };
                prefixes.push(prefix.as_str());
                inner.push(&lines[i][prefix.end()..]);
                i += 1;
            }
            output.push(Block::Quote(
                offset + start,
                prefixes,
                blocks(&inner, offset + start, units, depth + 1),
            ));
            continue;
        } else if let Some(item) = ITEM.captures(line) {
            in_list = true;
            i += 1;
            while i < lines.len() && !trim(lines[i]).is_empty() && !starts_block(lines[i]) {
                i += 1;
            }
            let text = std::iter::once(&item[3])
                .chain(lines[start + 1..i].iter().map(|s| trim(s)))
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(data) = data(units, &text, offset + start) {
                let prefix = &line[..item.get(3).unwrap().start()];
                output.push(Block::Text(
                    offset + start..offset + i,
                    data,
                    Layout::Item(prefix, item[1].len()),
                ));
                continue;
            }
        } else {
            i += 1;
            while i < lines.len()
                && !trim(lines[i]).is_empty()
                && !SETEXT.is_match(lines[i])
                && !starts_block(lines[i])
            {
                i += 1;
            }
            let para = &lines[start..i];
            let setext = lines.get(i).is_some_and(|s| SETEXT.is_match(s));
            if setext {
                i += 1;
            }
            if !para.iter().any(|s| {
                s.trim_start()
                    .strip_prefix(':')
                    .is_some_and(|tail| tail.starts_with(is_space))
            }) {
                let text = para.iter().map(|s| trim(s)).collect::<Vec<_>>().join(" ");
                if let Some(data) = data(units, &text, offset + start) {
                    let layout = if setext {
                        Layout::Heading(indent, "")
                    } else {
                        Layout::Paragraph(indent)
                    };
                    output.push(Block::Text(offset + start..offset + i, data, layout));
                    continue;
                }
            }
        }
        output.push(Block::Raw(offset + start..offset + i));
    }
    output
}

pub fn parse(input: &str) -> Markdown<'_> {
    let source = Lines::new(input);
    let mut units = Vec::new();
    let blocks = blocks(&source.lines, 0, &mut units, 0);
    Markdown {
        source,
        units,
        blocks,
    }
}

fn escape_pipes(text: &str) -> String {
    let mut output = String::new();
    for ch in text.chars() {
        if ch == '|' && !output.ends_with('\\') {
            output.push('\\');
        }
        output.push(ch);
    }
    output
}

impl Markdown<'_> {
    pub fn units(&self) -> impl Iterator<Item = &Unit> {
        self.units.iter()
    }

    fn translated(&self, data: &Data, translations: &Translations) -> Option<String> {
        let unit = &self.units[data.index];
        let output = translations.get(&unit.segment.id)?;
        Some(restore(unit, output, &data.syntax, inline::rebuild))
    }

    fn render_blocks(
        &self,
        blocks: &[Block<'_>],
        translations: &Translations,
        bilingual: bool,
        lines: &[&str],
        offset: usize,
    ) -> Vec<(String, Option<usize>)> {
        let mut output = Vec::new();
        for block in blocks {
            match block {
                Block::Raw(range) => {
                    for i in range.clone() {
                        output.push((lines[i - offset].into(), Some(i)));
                    }
                }
                Block::Quote(start, prefixes, inner) => {
                    let start = *start;
                    let stripped = prefixes
                        .iter()
                        .enumerate()
                        .map(|(i, p)| &lines[start - offset + i][p.len()..])
                        .collect::<Vec<_>>();
                    for (text, original) in
                        self.render_blocks(inner, translations, bilingual, &stripped, start)
                    {
                        let prefix = original
                            .map(|i| prefixes[i - start])
                            .unwrap_or_else(|| prefixes[0].trim_end());
                        let gap = if original.is_none() && !text.is_empty() {
                            " "
                        } else {
                            ""
                        };
                        output.push((format!("{prefix}{gap}{text}"), original));
                    }
                }
                Block::Table(line, cells) => {
                    let mut rendered: Vec<String> = Vec::new();
                    for cell in cells {
                        let Some(text) = cell
                            .data
                            .as_ref()
                            .and_then(|data| self.translated(data, translations))
                        else {
                            rendered.push(cell.raw.into());
                            continue;
                        };
                        let raw = trim(cell.raw);
                        let lead = cell.raw.len() - cell.raw.trim_start_matches(is_space).len();
                        let mut value = escape_pipes(&text);
                        if bilingual {
                            value = format!("{raw}<br>{value}");
                        }
                        rendered.push(format!(
                            "{}{value}{}",
                            &cell.raw[..lead],
                            &cell.raw[lead + raw.len()..]
                        ));
                    }
                    let original = (rendered.join("|") == lines[*line - offset]).then_some(*line);
                    output.push((rendered.join("|"), original));
                }
                Block::Text(range, data, layout) => {
                    let translated = self.translated(data, translations);
                    if translated.is_none() || (bilingual && matches!(layout, Layout::Paragraph(_)))
                    {
                        for i in range.clone() {
                            output.push((lines[i - offset].into(), Some(i)));
                        }
                    }
                    let Some(text) = translated else {
                        continue;
                    };
                    match layout {
                        Layout::Heading(prefix, suffix) => {
                            let value = if bilingual {
                                format!("{} / {text}", data.text)
                            } else {
                                text
                            };
                            output.push((format!("{prefix}{value}{suffix}"), None));
                            if range.len() > 1 {
                                output.push((
                                    lines[range.end - 1 - offset].into(),
                                    Some(range.end - 1),
                                ));
                            }
                        }
                        Layout::Item(prefix, indent) => {
                            if bilingual {
                                output.push((format!("{prefix}{}\\", data.text), None));
                                output.push((format!("{}{text}", " ".repeat(*indent)), None));
                            } else {
                                output.push((format!("{prefix}{text}"), None));
                            }
                        }
                        Layout::Paragraph(indent) => {
                            if bilingual {
                                output.push((String::new(), None));
                            }
                            output.push((format!("{indent}{text}"), None));
                        }
                    }
                }
            }
        }
        output
    }

    pub fn render(&self, translations: &Translations, bilingual: bool) -> String {
        let lines =
            self.render_blocks(&self.blocks, translations, bilingual, &self.source.lines, 0);
        self.source
            .join(&lines.into_iter().map(|(line, _)| line).collect::<Vec<_>>())
    }
}

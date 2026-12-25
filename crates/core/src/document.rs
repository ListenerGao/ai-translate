use crate::{
    Segment,
    inline::{self, Node},
    trim,
};
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

pub mod markdown;
pub mod srt;

static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}").unwrap());

#[derive(Debug)]
pub struct Unit {
    pub segment: Segment,
    pub line: usize,
}

#[derive(Debug)]
struct Lines<'a> {
    bom: &'a str,
    eol: &'a str,
    lines: Vec<&'a str>,
}

impl<'a> Lines<'a> {
    fn new(input: &'a str) -> Self {
        let body = input.strip_prefix('\u{feff}').unwrap_or(input);
        let lines = body
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .collect();
        Self {
            bom: &input[..input.len() - body.len()],
            eol: if body.contains("\r\n") { "\r\n" } else { "\n" },
            lines,
        }
    }

    fn join(&self, lines: &[String]) -> String {
        format!("{}{}", self.bom, lines.join(self.eol))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Syntax {
    open: String,
    close: String,
    link: bool,
}

fn unit(id: String, line: usize, nodes: &[Node]) -> Unit {
    Unit {
        line,
        segment: Segment {
            id,
            text: inline::plain_text(nodes),
            markup: inline::can_use_markup(nodes).then(|| inline::to_tagged(nodes)),
            context: None,
        },
    }
}

fn restore(
    unit: &Unit,
    output: &str,
    syntax: &[Syntax],
    rebuild: fn(&[Node], &[Syntax]) -> String,
) -> String {
    if let Some(markup) = &unit.segment.markup
        && let Some(nodes) = inline::parse_markup(trim(output), markup)
    {
        return trim(&rebuild(&nodes, syntax)).to_owned();
    }
    inline::strip_markers(output)
}

pub type Translations = HashMap<String, String>;

pub enum Document<'a> {
    Markdown(markdown::Markdown<'a>),
    Srt(srt::Srt<'a>),
}

impl Document<'_> {
    pub fn units(&self) -> Vec<&Unit> {
        match self {
            Self::Markdown(doc) => doc.units().collect(),
            Self::Srt(doc) => doc.units().collect(),
        }
    }
    pub fn render(&self, translations: &Translations, bilingual: bool) -> String {
        match self {
            Self::Markdown(doc) => doc.render(translations, bilingual),
            Self::Srt(doc) => doc.render(translations, bilingual),
        }
    }
}

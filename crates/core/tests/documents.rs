use ait_core::document::{Translations, Unit, srt};

use ait_core::document::markdown;

#[test]
fn markdown_golden_files() {
    let input = include_str!("../../../tests/fixtures/cli/guide.md");
    let doc = markdown::parse(input);
    let translated = fake(doc.units());
    assert_eq!(doc.render(&Translations::new(), false), input);
    assert_eq!(
        doc.render(&translated, false),
        include_str!("../../../tests/fixtures/cli/guide.zh.md")
    );
    assert_eq!(
        doc.render(&translated, true),
        include_str!("../../../tests/fixtures/cli/guide.bilingual.md")
    );
}

#[test]
fn markdown_nested_quote_and_partial_output() {
    let source = "\u{feff}# Title\r\n\r\n>Plain quote\r\n> > Nested quote\r\n\r\n| Head |\r\n|---|\r\n| 42 |\r\n";
    let doc = markdown::parse(source);
    assert_eq!(
        doc.units().map(|unit| unit.line).collect::<Vec<_>>(),
        [1, 3, 4, 6]
    );
    let translated = Translations::from([
        ("m3".into(), "嵌套".into()),
        ("m4".into(), "名字 | 称呼".into()),
    ]);
    assert_eq!(
        doc.render(&translated, false),
        source
            .replace("Nested quote", "嵌套")
            .replace("Head", "名字 \\| 称呼")
    );
}

#[test]
fn markdown_formatting_and_fallback() {
    let doc = markdown::parse(
        "Run \x60npm test\x60 and read the [guide](https://example.com/a_b \"Guide\") **first**.\n",
    );
    let unit = doc.units().next().unwrap();
    assert_eq!(
        unit.segment.markup.as_deref(),
        Some("Run <x1/> and read the <g2>guide</g2> <g3>first</g3>.")
    );
    let mut translations = Translations::from([(
        "m1".into(),
        "先读<g2>指南</g2>里的<g3>第一节</g3>，再运行 <x1/>。".into(),
    )]);
    assert_eq!(
        doc.render(&translations, false),
        "先读[指南](https://example.com/a_b \"Guide\")里的**第一节**，再运行 \x60npm test\x60。\n"
    );
    translations.insert("m1".into(), "先读<g2>指南</g2>。".into());
    assert_eq!(doc.render(&translations, false), "先读指南。\n");
}

fn fake<'a>(units: impl Iterator<Item = &'a Unit>) -> Translations {
    units
        .map(|unit| {
            let segment = &unit.segment;
            let text = segment.markup.as_ref().unwrap_or(&segment.text);
            (segment.id.clone(), format!("【译】{text}"))
        })
        .collect()
}

#[test]
fn srt_golden_files() {
    let doc = srt::parse(include_str!("../../../tests/fixtures/cli/talk.srt")).unwrap();
    assert_eq!(doc.units().count(), 18);
    assert_eq!(doc.units().nth(3).unwrap().line, 15);
    let translated = fake(doc.units());
    assert_eq!(
        doc.render(&translated, false),
        include_str!("../../../tests/fixtures/cli/talk.zh.srt")
    );
    assert_eq!(
        doc.render(&translated, true),
        include_str!("../../../tests/fixtures/cli/talk.bilingual.srt")
    );
}

#[test]
fn srt_markers_crlf_and_fallback() {
    let source = "\u{feff}1\r\n00:00:01.000 --> 00:00:02.500 X1:10\r\n{\\an8}<i>I told you</i>\r\n<i>it was <b>never</b> mine.</i>\r\n";
    let doc = srt::parse(source).unwrap();
    assert_eq!(doc.render(&Translations::new(), false), source);
    let unit = doc.units().next().unwrap();
    assert_eq!(
        unit.segment.markup.as_deref(),
        Some("I told you it was <g1>never</g1> mine.")
    );
    let mut translations =
        Translations::from([("s1".into(), "我跟你说过，它<g1>从来</g1>不是我的。".into())]);
    assert!(
        doc.render(&translations, false)
            .ends_with("{\\an8}<i>我跟你说过，它<b>从来</b>不是我的。</i>\r\n")
    );
    translations.insert("s1".into(), "我跟你说过，它从来不是我的。".into());
    assert!(
        doc.render(&translations, true)
            .ends_with("</i>\r\n<i>我跟你说过，它从来不是我的。</i>\r\n")
    );
}

#[test]
fn malformed_subtitles_report_original_line() {
    for (input, line) in [
        ("1\nHello", 2),
        ("abc\n", 1),
        (
            "1\n00:00:01,000 --> 00:00:02,000\nFirst.\n2\n00:00:03,000 --> 00:00:04,000\nSecond.",
            5,
        ),
    ] {
        assert_eq!(srt::parse(input).unwrap_err().line, line);
    }
}

#[test]
fn srt_unwrapped_split_marker_does_not_panic() {
    let input = "1\n00:00:01,000 --> 00:00:02,000\n<i>hello <x0</i><i>/> <b>world</b></i>\n";
    let doc = srt::parse(input).unwrap();
    let unit = doc.units().next().unwrap();
    // 合并相邻文本后检测到潜在标记，应自动退回纯文本而非越界崩溃
    assert!(unit.segment.markup.is_none());
    let translated = Translations::from([("s1".into(), "你好 <x0/> 世界".into())]);
    let rendered = doc.render(&translated, false);
    assert!(rendered.contains("<i>你好 世界</i>"));
}

#[test]
fn markdown_blockquote_rules_and_linear_unclosed_delimiters() {
    let quote_doc = markdown::parse("> ---\n> Quoted text\n> ---\n");
    let units: Vec<_> = quote_doc.units().collect();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].segment.text, "Quoted text");

    // 嵌套未闭合括号内仍保留合法链接
    let nested = markdown::parse("[[guide](https://example.com) text\n");
    let nested_unit = nested.units().next().unwrap();
    assert!(
        nested_unit
            .segment
            .markup
            .as_deref()
            .is_some_and(|m| m.contains("<g1>guide</g1>"))
    );

    // 20,000 个未闭合 `[` 应在线性时间内完成，不发生 O(N^2) 退化
    let huge = format!("{}a\n", "[".repeat(20_000));
    let started = std::time::Instant::now();
    let doc = markdown::parse(&huge);
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(doc.units().count(), 1);
}

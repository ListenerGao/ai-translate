use ait_core::{
    cache_key,
    glossary::{self, Entry},
    inline, prompt, validate,
};
use serde::Deserialize;

#[test]
fn retry_and_markup_fallback() {
    use ait_core::{
        Segment,
        translation::{self, Failure},
    };
    let segment = Segment {
        id: "1".into(),
        text: "Read this guide.".into(),
        context: None,
        markup: Some("Read this <g1>guide</g1>.".into()),
    };
    let mut replies = ["请读这份指南。", "  ", "请阅读指南。"].into_iter();
    let mut prompts = Vec::new();
    let task = translation::translate(&segment, "auto", "zh", &[], |prompt| {
        prompts.push(prompt);
        std::future::ready(Ok::<_, ()>(replies.next().unwrap().to_string()))
    });
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    let value = std::future::Future::poll(std::pin::pin!(task), &mut context);
    assert_eq!(value, std::task::Poll::Ready(Ok("请阅读指南。".into())));
    assert!(prompts[0].contains("保留所有的标记"));
    assert_eq!(prompts[1], prompts[2]);
    assert!(!prompts[1].contains("标记"));
    let segment = Segment {
        markup: None,
        ..segment
    };
    let task = translation::translate(&segment, "auto", "zh", &[], |_| {
        std::future::ready(Ok::<_, ()>(String::new()))
    });
    assert_eq!(
        std::future::Future::poll(std::pin::pin!(task), &mut context),
        std::task::Poll::Ready(Err(Failure::Invalid("empty")))
    );
}

#[test]
fn official_prompts_match_byte_for_byte() {
    #[derive(Deserialize)]
    struct Case {
        text: String,
        source: String,
        target: String,
        glossary: Vec<Entry>,
        expected: String,
    }
    #[derive(Deserialize)]
    struct Cases {
        cases: Vec<Case>,
    }
    let data = include_str!("../../../packages/core/src/fixtures/official-prompts.json");
    for case in serde_json::from_str::<Cases>(data).unwrap().cases {
        let actual =
            prompt::build(&case.text, &case.source, &case.target, &case.glossary, &[]).unwrap();
        assert_eq!(actual, case.expected);
    }
    assert!(prompt::build("Hi", "auto", "xx", &[], &[]).is_err());
}

#[test]
fn cache_keys_match_node_en_us() {
    let terms = [
        "Z", "é", "e", "a", "A", "中", "あ", "Ö", "o", "Öl", "o\u{308}", "€", "_", "1", "2", "ä",
        "ß",
    ]
    .map(|from| Entry {
        from: from.into(),
        to: "测试".into(),
    });
    for (entries, expected) in [
        (
            &terms[..0],
            "5a8c4189d0bf012bf3cfe5579e55fa7ade9faa867b7bd53bfb7255dc475e1266",
        ),
        (
            &terms[..],
            "b0a29091a435c7adb3ec6cf477a2b250b740cddf5630f5cd6675c350a1f59db6",
        ),
        (
            &terms[..5],
            "5bfb646634f7e68501f52181178389cbe7855bae591db15a499d06181097e81a",
        ),
        (
            &terms[6..13],
            "3db69220197eed26669f65a8049045bbbc04aa449e40cb577c178281428319e1",
        ),
    ] {
        assert_eq!(
            cache_key::key(
                "index-translate-2b",
                " Auto ",
                "ZH",
                entries,
                "  hello\n🌍\u{2028}  "
            ),
            expected
        );
    }
}

#[test]
fn glossary_boundaries_and_duplicate_lines() {
    let parsed = glossary::parse(
        "\u{feff}# title\r\nAI=人工智能\r\nai=重复\nC++=语言\n大模型=LLM\nbad\n=empty\nfoo=a=b",
    );
    assert_eq!(
        parsed.errors.iter().map(|e| e.line).collect::<Vec<_>>(),
        [3, 6, 7]
    );
    assert_eq!(parsed.entries[3].to, "a=b");
    assert_eq!(
        glossary::matching("said C++和大模型", &parsed.entries),
        parsed.entries[1..3]
    );
    assert_eq!(
        glossary::matching("ai", &parsed.entries),
        parsed.entries[0..1]
    );
    assert_eq!(
        glossary::merge(&parsed.entries, &parsed.entries),
        parsed.entries
    );
}

#[test]
fn inline_round_trip_and_failure() {
    let source = "<g1>the <g2>setup</g2> guide</g1> before <x3/>";
    let output = "<x3/>之前先阅读<g2>安装</g2><g1>指南</g1>";
    let nodes = inline::parse_markup(output, source).unwrap();
    assert_eq!(inline::to_tagged(&nodes), output);
    assert_eq!(inline::plain_text(&nodes), "之前先阅读安装指南");
    for invalid in [
        "<g1>指南</g1><x3/>",
        "<g1><g2>安装</g1></g2><x3/>",
        "<g1><g2>安装</g2></g1><x3/><x3/>",
        "<g1><g2>安装</g2><x3/>",
        "</g1><g1><g2>安装</g2></g1><x3/>",
    ] {
        assert!(inline::parse_markup(invalid, source).is_none());
    }
    assert_eq!(
        inline::normalize_spacing("新版本 <g1> 速度显著更快</g1>，", "zh"),
        "新版本<g1>速度显著更快</g1>，"
    );
    assert_eq!(
        inline::normalize_spacing("在 <g2>Apple Silicon</g2> 设备上", "zh"),
        "在 <g2>Apple Silicon</g2> 设备上"
    );
    assert_eq!(
        inline::normalize_spacing("字符 <x1/> 开头", "zh"),
        "字符 <x1/> 开头"
    );
}

#[test]
fn translation_validation() {
    for (output, expected) in [
        ("  ", Some("empty")),
        ("</think>", Some("think")),
        ("HELLO   WORLD AGAIN", Some("same-as-source")),
        ("Hello again.", Some("wrong-language")),
        ("你好", None),
    ] {
        assert_eq!(
            validate::translation("Hello world again", output, "zh"),
            expected
        );
    }
    assert_eq!(
        validate::translation("Hi", &"重复".repeat(40), "zh"),
        Some("too-long")
    );
    assert_eq!(
        validate::translation("GitHub Actions", "GitHub Actions", "zh"),
        None
    );
}

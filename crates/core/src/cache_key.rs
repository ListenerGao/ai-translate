use crate::{glossary::Entry, prompt, trim};
use icu_collator::{Collator, CollatorBorrowed};
use icu_locale_core::locale;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

static COLLATOR: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| {
    Collator::try_new(locale!("en-US").into(), Default::default())
        .expect("embedded en-US collation data")
});

pub fn key(model: &str, source: &str, target: &str, terms: &[Entry], text: &str) -> String {
    let mut terms: Vec<_> = terms
        .iter()
        .map(|term| (trim(&term.from), trim(&term.to)))
        .collect();
    // 旧版 Node 在当前环境下使用 en-US 的 localeCompare，等价项保留输入顺序。
    if terms.len() > 1 {
        terms.sort_by(|a, b| COLLATOR.compare(a.0, b.0));
    }
    let material = serde_json::to_vec(&(
        prompt::VERSION,
        model,
        trim(source).to_lowercase(),
        trim(target).to_lowercase(),
        terms,
        trim(text),
    ))
    .expect("serializable cache material");
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(material) {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

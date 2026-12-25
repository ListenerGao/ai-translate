use crate::{Segment, glossary::Entry, inline, prompt, trim, validate};
use std::future::Future;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
    Model(E),
    Prompt(String),
    Invalid(&'static str),
}

/// 每次只提交一个段落，传输层负责超时和取消，核心负责标记回退与译文校验。
pub async fn translate<E, F, Fut>(
    segment: &Segment,
    source: &str,
    target: &str,
    terms: &[Entry],
    mut complete: F,
) -> Result<String, Failure<E>>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<String, E>>,
{
    if let Some(markup) = &segment.markup {
        let prompt = prompt::build(markup, source, target, terms, &inline::markers(markup))
            .map_err(Failure::Prompt)?;
        let output = complete(prompt).await.map_err(Failure::Model)?;
        let output = inline::normalize_spacing(trim(&output), target);
        let issue = validate::translation(&segment.text, &inline::strip_markers(&output), target);
        if matches!(issue, None | Some("same-as-source"))
            && inline::parse_markup(&output, markup).is_some()
        {
            return Ok(output);
        }
    }

    let prompt =
        prompt::build(&segment.text, source, target, terms, &[]).map_err(Failure::Prompt)?;
    for attempt in 0..2 {
        let output = complete(prompt.clone()).await.map_err(Failure::Model)?;
        let output = trim(&output);
        match validate::translation(&segment.text, output, target) {
            None => return Ok(output.into()),
            Some("same-as-source") if attempt == 1 => return Ok(output.into()),
            Some(issue) if attempt == 1 => return Err(Failure::Invalid(issue)),
            Some(_) => continue,
        }
    }
    unreachable!()
}

//! Text scrubbing helpers, mirroring the cleanup the original Go client did:
//! strip Chinese datelines, remove `【…】` blocks, and peel trailing `（…）`
//! attribution.
//!
//! Each source declares *what* to clean as a declarative [`ScrubSpec`] (kept
//! next to the source that owns it, or in the [`FlashSpec`](crate::sources::flash::FlashSpec)
//! a flash feed points at); this module is the pure executor that knows *how*. No
//! per-source string literals live here.
//!
//! **The grammar is Chinese-specific.** `月`/`日` datelines, `【】` markers, and
//! full-width parentheses are hard-coded, so a recipe here is a *Chinese* news-body
//! recipe — the English feeds pass through [`strip_html`] only. Extending it to
//! another script means new steps, not just a new [`ScrubSpec`] value.

/// Declarative recipe for cleaning one source's raw text. Co-located with the
/// owning source rather than buried in an imperative `scrub_*` fn, so the
/// "which dateline / which steps" knowledge sits in one obvious place and this
/// module stays a pure executor.
///
/// A spec is applied by the adapter that owns it, before a [`NewsItem`](crate::NewsItem) is
/// assembled — so [`NewsItem::content`](crate::NewsItem::content) is scrubbed by
/// construction, and a caller cannot hand raw text to the LLM by accident.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrubSpec {
    /// If `Some((prefix, suffix))`, strip a leading `<prefix><M>月<D>日<suffix>`
    /// dateline (e.g. `("财联社", "电，")`).
    pub dateline: Option<(&'static str, &'static str)>,
    /// Strip HTML tags and decode XML/HTML entities.
    pub html: bool,
    /// Remove `【…】` segments.
    pub brackets: bool,
    /// Peel a trailing full-width `（…）` attribution off the end.
    pub trailing_full_paren: bool,
    /// Peel a trailing half-width `(…)` attribution off the end.
    pub trailing_ascii_paren: bool,
}

/// Apply a [`ScrubSpec`] to `raw`, returning cleaned display text. The steps run
/// in a fixed order (HTML → brackets → dateline → trailing parens) so the
/// recipes compose deterministically; a disabled step is a no-op.
pub fn apply(spec: &ScrubSpec, raw: &str) -> String {
    let mut s = raw.to_owned();
    if spec.html {
        s = strip_html(&s);
    }
    if spec.brackets {
        s = strip_brackets(&s);
    }
    if let Some((prefix, suffix)) = spec.dateline {
        s = strip_dateline(&s, prefix, suffix);
    }
    if spec.trailing_full_paren {
        s = extract_trailing_paren(&s).1;
    }
    if spec.trailing_ascii_paren {
        s = extract_trailing_ascii_paren(&s).1;
    }
    s
}

/// Remove a leading Chinese dateline of the form `<PREFIX><M>月<D>日<SUFFIX>`
/// where M/D are digits, e.g. `财联社8月17日电，` or `东方财富网17日讯，`.
pub fn strip_dateline(text: &str, prefix: &str, suffix: &str) -> String {
    let Some(rest) = text.strip_prefix(prefix) else {
        return text.to_owned();
    };
    let mut chars = rest.chars();

    let mut month = String::new();
    for c in chars.by_ref() {
        if c == '月' {
            break;
        }
        if !c.is_ascii_digit() {
            return text.to_owned();
        }
        month.push(c);
    }
    if month.is_empty() {
        return text.to_owned();
    }

    let mut day = String::new();
    for c in chars.by_ref() {
        if c == '日' {
            break;
        }
        if !c.is_ascii_digit() {
            return text.to_owned();
        }
        day.push(c);
    }
    if day.is_empty() {
        return text.to_owned();
    }

    let remain: String = chars.collect();
    if let Some(stripped) = remain.strip_prefix(suffix) {
        stripped.to_owned()
    } else {
        text.to_owned()
    }
}

/// Remove every `【…】` segment (brackets included) from `text`.
pub fn strip_brackets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_bracket = false;
    for c in text.chars() {
        match c {
            '【' => in_bracket = true,
            '】' => in_bracket = false,
            _ if !in_bracket => out.push(c),
            _ => {}
        }
    }
    out
}

/// If `text` ends with `（…）`, return `(Some(inner), kept)` where `kept` has the
/// trailing paren removed; otherwise `(None, original)`.
pub fn extract_trailing_paren(text: &str) -> (Option<String>, String) {
    extract_trailing_paren_with(text, '（', '）')
}

/// If `text` ends with `(…)`, return `(Some(inner), kept)` where `kept` has the
/// trailing paren removed; otherwise `(None, original)`.
pub fn extract_trailing_ascii_paren(text: &str) -> (Option<String>, String) {
    extract_trailing_paren_with(text, '(', ')')
}

fn extract_trailing_paren_with(
    text: &str,
    open_c: char,
    close_c: char,
) -> (Option<String>, String) {
    let open = match text.rfind(open_c) {
        Some(i) => i,
        None => return (None, text.to_owned()),
    };
    let close_rel = match text[open..].find(close_c) {
        Some(i) => i,
        None => return (None, text.to_owned()),
    };
    let close = open + close_rel;
    if close != text.len() - close_c.len_utf8() {
        return (None, text.to_owned());
    }
    let inner = text[open + open_c.len_utf8()..close].to_owned();
    let kept = text[..open].to_owned();
    (Some(inner), kept)
}

/// Strip HTML tags and decode the common XML/HTML entities, returning plain text
/// suitable for display and TTS. Used for RSS `<description>` bodies.
pub fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_dateline_removes_prefix_date_suffix() {
        // The suffix is matched against the text immediately following 日
        // (日 is consumed by the parser), so it excludes 日 itself.
        assert_eq!(
            strip_dateline("东方财富网8月17日讯，市场高开。", "东方财富网", "讯，"),
            "市场高开。"
        );
        assert_eq!(
            strip_dateline("财联社8月17日电，大涨。", "财联社", "电，"),
            "大涨。"
        );
    }

    #[test]
    fn strip_dateline_returns_original_on_no_match() {
        assert_eq!(strip_dateline("没有前缀", "财联社", "日电，"), "没有前缀");
        assert_eq!(
            strip_dateline("财联社x月y日电，", "财联社", "日电，"),
            "财联社x月y日电，"
        );
    }

    #[test]
    fn strip_brackets_removes_segments() {
        assert_eq!(strip_brackets("【快讯】美联储加息"), "美联储加息");
        assert_eq!(strip_brackets("a【1】b【2】c"), "abc");
        assert_eq!(strip_brackets("no brackets"), "no brackets");
    }

    #[test]
    fn extract_trailing_paren_peels_end_only() {
        let (inner, kept) = extract_trailing_paren("正文（记者张三）");
        assert_eq!(inner.as_deref(), Some("记者张三"));
        assert_eq!(kept, "正文");
    }

    #[test]
    fn extract_trailing_paren_ignores_mid_text() {
        assert_eq!(
            extract_trailing_paren("（开头）正文"),
            (None, "（开头）正文".to_string())
        );
        assert_eq!(
            extract_trailing_paren("no paren"),
            (None, "no paren".to_string())
        );
    }

    #[test]
    fn extract_trailing_ascii_paren_handles_half_width() {
        let (inner, kept) = extract_trailing_ascii_paren("正文(人民财讯)");
        assert_eq!(inner.as_deref(), Some("人民财讯"));
        assert_eq!(kept, "正文");
        assert_eq!(
            extract_trailing_ascii_paren("no paren"),
            (None, "no paren".to_string())
        );
    }

    #[test]
    fn strip_html_removes_tags_and_decodes_entities() {
        assert_eq!(
            strip_html("<b>Hello</b> &amp; <i>world</i>"),
            "Hello & world"
        );
        assert_eq!(strip_html("a&nbsp;&nbsp;b"), "a b");
        assert_eq!(strip_html("&lt;tag&gt;"), "<tag>");
    }

    // The recipes below mirror each source's `ScrubSpec` so the executor's
    // behavior is locked independently of any network fetch.
    #[test]
    fn cailianpress_recipe() {
        let spec = ScrubSpec {
            dateline: Some(("财联社", "电，")),
            brackets: true,
            ..Default::default()
        };
        assert_eq!(
            apply(&spec, "财联社8月17日电，央行今日开展逆回购操作。"),
            "央行今日开展逆回购操作。"
        );
        assert_eq!(apply(&spec, "【快讯】美债收益率下行"), "美债收益率下行");
    }

    #[test]
    fn eastmoney_recipe() {
        let spec = ScrubSpec {
            dateline: Some(("东方财富网", "讯，")),
            brackets: true,
            trailing_full_paren: true,
            ..Default::default()
        };
        assert_eq!(
            apply(&spec, "东方财富网8月17日讯，市场高开。"),
            "市场高开。"
        );
        assert_eq!(
            apply(&spec, "【快讯】A股放量上涨（记者张三）"),
            "A股放量上涨"
        );
    }

    #[test]
    fn jin10_recipe() {
        let spec = ScrubSpec {
            html: true,
            brackets: true,
            dateline: Some(("金十数据", "讯，")),
            ..Default::default()
        };
        assert_eq!(
            apply(&spec, "【快讯】金十数据8月18日讯，央行开展逆回购操作。"),
            "央行开展逆回购操作。"
        );
        assert_eq!(apply(&spec, "金十数据8月18日讯，市场高开。"), "市场高开。");
    }

    #[test]
    fn sina_recipe() {
        let spec = ScrubSpec {
            html: true,
            brackets: true,
            ..Default::default()
        };
        assert_eq!(
            apply(&spec, "<p>【快讯】央行开展逆回购操作。</p>"),
            "央行开展逆回购操作。"
        );
    }

    #[test]
    fn tonghuashun_recipe() {
        let spec = ScrubSpec {
            brackets: true,
            trailing_full_paren: true,
            trailing_ascii_paren: true,
            ..Default::default()
        };
        assert_eq!(
            apply(&spec, "【快讯】北部湾港集团拜访厦门国贸（记者张三）"),
            "北部湾港集团拜访厦门国贸"
        );
    }

    #[test]
    fn empty_spec_is_identity() {
        assert_eq!(apply(&ScrubSpec::default(), "原文（保留）"), "原文（保留）");
    }
}

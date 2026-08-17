//! Text scrubbing helpers, mirroring the cleanup the original Go client did:
//! strip Chinese datelines, remove `【…】` blocks, and peel trailing `（…）`
//! attribution.

/// Remove a leading dateline of the form `<PREFIX><M>月<D>日<SUFFIX>` where M/D are
/// digits, e.g. `财联社8月17日电，` or `东方财富网17日讯，`.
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
    let open = match text.rfind('（') {
        Some(i) => i,
        None => return (None, text.to_owned()),
    };
    let close_rel = match text[open..].find('）') {
        Some(i) => i,
        None => return (None, text.to_owned()),
    };
    let close = open + close_rel;
    if close != text.len() - '）'.len_utf8() {
        return (None, text.to_owned());
    }
    let inner = text[open + '（'.len_utf8()..close].to_owned();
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

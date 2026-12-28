//! Locale resolution and restricted single-pass substitution for bot messages.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
include!(concat!(env!("OUT_DIR"), "/messages.rs"));
pub type Catalog = BTreeMap<String, String>;
pub const GLOBALS: [&str; 5] = ["first_name", "name", "shop", "support", "username"];
fn build(files: &[&str]) -> Catalog {
    let mut d = Catalog::new();
    for file in files {
        for (k, v) in serde_json::from_str::<Catalog>(file).expect("invalid bot catalog") {
            d.entry(k).or_insert(v);
        }
    }
    d
}
pub fn catalog(lang: &str) -> &'static Catalog {
    static FA_TEXT: LazyLock<Catalog> = LazyLock::new(|| build(FA));
    static EN_TEXT: LazyLock<Catalog> = LazyLock::new(|| build(EN));
    if lang == "en" { &EN_TEXT } else { &FA_TEXT }
}
pub fn lookup<'a>(lang: &str, key: &'a str) -> &'a str {
    catalog(lang)
        .get(key)
        .filter(|s| !s.is_empty())
        .or_else(|| catalog("fa").get(key))
        .map_or(key, String::as_str)
}
// Deliberately exclude attribute lookup, indexing and nested format strings.
// The bridge delegates uncommon conversion/format specs to the restricted formatter.
pub fn render(t: &str, mut get: impl FnMut(&str) -> Option<String>) -> Option<String> {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let ch = rest.as_bytes()[i] as char;
        rest = &rest[i + 1..];
        if let Some(tail) = rest.strip_prefix(ch) {
            out.push(ch);
            rest = tail;
            continue;
        }
        if ch == '}' {
            return None;
        }
        let (name, tail) = rest.split_once('}')?;
        if name.is_empty()
            || name.as_bytes()[0].is_ascii_digit()
            || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return None;
        }
        out.push_str(&get(name)?);
        rest = tail;
    }
    out.push_str(rest);
    Some(out)
}
pub fn fields(t: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let _ = render(t, |key| {
        names.insert(key.into());
        Some(String::new())
    });
    names
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}
pub fn table(
    rows: &[(String, String)],
    title: &str,
    footer: &str,
    quote: bool,
) -> (String, String) {
    let (title, footer) = (title.trim(), footer.trim());
    let (mut html, mut plain, mut lines) = (vec![], vec![], vec![]);
    if !title.is_empty() {
        html.push(format!("<b>{}</b>", escape(title)));
        plain.push(title.to_string());
        plain.push("─".repeat(title.chars().count().clamp(12, 28)));
    }
    for (label, value) in rows {
        let (l, v) = (label.trim(), value.trim());
        if l.is_empty() && v.is_empty() {
            continue;
        }
        plain.push(format!(
            "• {l}{}{v}",
            if !l.is_empty() && !v.is_empty() {
                ": "
            } else {
                ""
            }
        ));
        let (a, b) = (escape(l), escape(v));
        lines.push(if l.is_empty() {
            format!("▫️ {b}")
        } else if v.is_empty() {
            format!("▫️ <b>{a}</b>")
        } else {
            format!("▫️ <b>{a}:</b> <code>{b}</code>")
        });
    }
    if !lines.is_empty() {
        let body = lines.join("\n");
        html.push(if quote {
            format!("<blockquote>{body}</blockquote>")
        } else {
            body
        });
    }
    if !footer.is_empty() {
        html.push(escape(footer));
        plain.push(String::new());
        plain.push(footer.into());
    }
    (html.join("\n\n"), plain.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_template_parses() {
        for lang in ["fa", "en"] {
            for (k, v) in catalog(lang) {
                assert!(render(v, |_| Some(String::new())).is_some(), "{lang} {k}");
            }
        }
    }
    #[test]
    fn never_evaluate_arguments() {
        assert_eq!(
            render("{{{name}}}", |_| Some("{code}".into())).unwrap(),
            "{{code}}"
        );
        for s in ["{x.y}", "{x[0]}", "{x:{y}}", "{", "}", "{}", "{0}"] {
            assert!(render(s, |_| panic!()).is_none())
        }
    }
}

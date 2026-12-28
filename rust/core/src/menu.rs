#[derive(Default)]
pub struct Options {
    pub own: bool,
    pub trial: bool,
    pub used: bool,
    pub hide_used: bool,
    pub referral: bool,
    pub apps: bool,
    pub wheel: bool,
    pub lottery: bool,
    pub accounts: bool,
    pub https: bool,
    pub miniapp: bool,
    pub languages: usize,
}
impl Options {
    pub fn available(&self) -> Vec<&'static str> {
        let mut buttons = vec!["buy", "services", "wallet", "tickets", "guide"];
        for (id, show) in [
            ("reseller", !self.own),
            ("trial", self.trial && !(self.used && self.hide_used)),
            ("accounts", self.accounts && !self.own),
            ("referral", self.referral),
            ("apps", self.apps),
            ("wheel", self.wheel),
            ("lottery", self.lottery),
            ("miniapp", self.https && self.miniapp),
            ("language", self.languages >= 2 && !self.own),
        ] {
            if show {
                buttons.push(id);
            }
        }
        buttons
    }
}
pub fn mode(request: &str, has_miniapp: bool) -> &'static str {
    match request {
        "miniapp" if has_miniapp => "miniapp",
        "inline" | "miniapp" => "inline",
        _ => "reply",
    }
}
use crate::settings::CATALOG;
use std::collections::{HashMap, HashSet};
pub fn layout(mut rows: Vec<Vec<String>>) -> Result<Vec<Vec<String>>, &'static str> {
    let mut seen = HashSet::new();
    if rows.len() > 8
        || rows.iter().any(|row| {
            row.len() > 4
                || row
                    .iter()
                    .any(|s| !CATALOG.buttons.contains(s) || !seen.insert(s.as_str()))
        })
    {
        return Err("menu_layout_invalid");
    }
    if !(rows.is_empty() || seen.contains("buy") && seen.contains("services")) {
        return Err("menu_layout_needs_buy");
    }
    rows.retain(|row| !row.is_empty());
    Ok(rows)
}
pub type Looks = HashMap<String, HashMap<String, String>>;
pub fn styles(entries: Vec<(String, String, String)>, labels: bool) -> Result<Looks, &'static str> {
    let err = if labels {
        "button_looks_invalid"
    } else {
        "button_styles_invalid"
    };
    if labels && entries.len() > 1000 {
        return Err(err);
    }
    let mut out = HashMap::new();
    for (k, color, id) in entries {
        let known = if labels {
            CATALOG.labels.binary_search(&k).is_ok()
        } else {
            k == "admin" || CATALOG.buttons.contains(&k)
        };
        if !known || !matches!(color.as_str(), "" | "primary" | "success" | "danger") {
            return Err(err);
        }
        let mut style = HashMap::new();
        if !color.is_empty() {
            style.insert("style".into(), color);
        }
        if !id.is_empty() {
            if !(5..=25).contains(&id.chars().count())
                || !id
                    .chars()
                    .all(|c| matches!(c,'0'..='9'|'۰'..='۹'|'٠'..='٩'))
            {
                return Err(if labels { err } else { "button_emoji_invalid" });
            }
            style.insert("emoji_id".into(), id);
        }
        if !style.is_empty() {
            out.insert(k, style);
        }
    }
    Ok(out)
}
pub fn help(
    entries: Vec<(String, String, String)>,
) -> Result<Vec<HashMap<String, String>>, &'static str> {
    let err = "help_items_invalid";
    if entries.len() > 20 {
        return Err(err);
    }
    entries
        .into_iter()
        .map(|(title, text, url)| {
            let (t, v, u) = (title.trim(), text.trim(), url.trim());
            if !(1..=48).contains(&t.chars().count())
                || v.chars().count() > 3000
                || (v.is_empty() && u.is_empty())
                || (!u.is_empty()
                    && !u.strip_prefix("https://").is_some_and(|s| {
                        (4..=300).contains(&s.chars().count()) && !s.contains(char::is_whitespace)
                    }))
            {
                return Err(err);
            }
            Ok(HashMap::from([
                ("title".into(), t.into()),
                ("text".into(), v.into()),
                ("url".into(), u.into()),
            ]))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dedicated() {
        let cfg = Options {
            own: true,
            trial: true,
            used: true,
            hide_used: true,
            accounts: true,
            languages: 2,
            miniapp: true,
            ..Default::default()
        };
        assert_eq!(
            cfg.available(),
            ["buy", "services", "wallet", "tickets", "guide"]
        );
        assert_eq!(mode("miniapp", false), "inline");
    }
}

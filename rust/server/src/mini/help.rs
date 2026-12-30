use super::*;

fn safe(v: &Value) -> Option<&str> {
    let s = v.as_str()?;
    if s.len() > 2048
        || !s.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        || !s.get(..8)?.eq_ignore_ascii_case("https://")
    {
        return None;
    }
    for w in s.as_bytes().windows(3) {
        if w[0] == b'%'
            && matches!(
                u8::from_str_radix(std::str::from_utf8(&w[1..]).ok()?, 16),
                Ok(0..=31 | 92 | 127)
            )
        {
            return None;
        }
    }
    let authority = s[8..].split(['/', '?', '#']).next()?;
    let (host, port) = authority.split_once(':').unwrap_or((authority, ""));
    if !port.is_empty()
        && (!port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>() != Ok(443))
    {
        return None;
    }
    if host.len() > 253
        || !host.contains('.')
        || !host.split('.').all(|l| {
            (1..=63).contains(&l.len())
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    let suffix = host.rsplit('.').next()?.to_ascii_lowercase();
    (suffix.as_bytes()[0].is_ascii_alphabetic()
        && !matches!(suffix.as_str(), "local" | "localhost" | "internal"))
    .then_some(s)
}
fn text(v: &Value, max: usize) -> String {
    v.as_str().unwrap_or("").trim().chars().take(max).collect()
}
fn repo_part(s: &str, n: usize) -> bool {
    (1..=n).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}
pub(super) async fn project(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    editor: bool,
) -> Result<Value> {
    let keys = if editor {
        vec![
            "miniapp_content_overrides",
            "miniapp_theme_icons",
            "forced_miniapp_mode",
        ]
    } else {
        vec!["help_items", "download_apps"]
    };
    let cfg:Value=sqlx::query_scalar("SELECT coalesce(jsonb_object_agg(key,value),'{}'::jsonb) FROM shop_settings WHERE shop_id=$1 AND key=ANY($2)").bind(shop).bind(keys).fetch_one(&mut **tx).await?;
    if editor {
        return Ok(
            json!({"content_overrides":cfg["miniapp_content_overrides"].as_array().cloned().unwrap_or_default(),"theme_icons":cfg["miniapp_theme_icons"].as_array().cloned().unwrap_or_default(),"forced_miniapp_mode":cfg["forced_miniapp_mode"]==true}),
        );
    }
    let username: Option<String> = sqlx::query_scalar("SELECT bot_username FROM shops WHERE id=$1")
        .bind(shop)
        .fetch_one(&mut **tx)
        .await?;
    let name = username.as_deref().unwrap_or("").trim_start_matches('@');
    let bot = ((5..=32).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    .then(|| format!("https://t.me/{name}"));
    let mut articles = vec![];
    for (id, v) in cfg["help_items"]
        .as_array()
        .into_iter()
        .flatten()
        .take(30)
        .enumerate()
    {
        let title = text(&v["title"], 128);
        let content = text(&v["text"], 8000);
        let url = safe(&v["url"]);
        if !title.is_empty() && (!content.is_empty() || url.is_some()) {
            articles.push(json!({"id":id,"title":title,"text":content,"url":url}))
        }
    }
    let mut apps = vec![];
    for (id, v) in cfg["download_apps"]
        .as_array()
        .into_iter()
        .flatten()
        .take(20)
        .enumerate()
    {
        let name = text(&v["name"], 32);
        let platform = v["platform"].as_str();
        if name.is_empty()
            || !matches!(
                platform,
                Some("android" | "ios" | "windows" | "mac" | "linux")
            )
        {
            continue;
        }
        let store = safe(&v["store_url"]);
        let repo = text(&v["repo"], 160);
        let release = repo
            .split_once('/')
            .filter(|(a, b)| repo_part(a, 39) && repo_part(b, 100))
            .map(|_| format!("https://github.com/{repo}/releases"));
        if release.is_some() || store.is_some() {
            apps.push(json!({"id":id,"name":name,"platform":platform,"store_url":store,"release_url":release}))
        }
    }
    Ok(json!({"articles":articles,"apps":apps,"bot_url":bot}))
}
#[test]
fn filters_links() {
    for s in [
        "https://127.0.0.1",
        "https://x.internal",
        "http://example.org",
        "https://user@example.com",
        "https://example.com/%0a",
        "https://example.com:123",
    ] {
        assert_eq!(safe(&json!(s)), None)
    }
    let s = "https://example.org:443/a?b=c";
    assert_eq!(safe(&json!(s)), Some(s));
}

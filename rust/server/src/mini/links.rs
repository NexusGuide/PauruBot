use super::*;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE},
};
use reqwest::Url;
use sqlx::Row;

fn proxy(link: &str) -> Option<(String, String)> {
    if link.len() > 2048
        || link
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let u = Url::parse(link).ok()?;
    if !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        return None;
    }
    let kind = match (u.scheme(), u.host_str()?) {
        ("tg", host) if matches!(u.path(), "" | "/") => host,
        ("https" | "http", "t.me" | "telegram.me") => u.path().trim_matches('/'),
        _ => return None,
    }
    .to_ascii_lowercase();
    let query = u.query()?;
    if !matches!(kind.as_str(), "proxy" | "socks") || query.split('&').count() > 20 {
        return None;
    }
    let param = |key: &str| {
        u.query_pairs()
            .find(|(k, v)| k == key && !v.is_empty())
            .map(|(_, v)| v.into_owned())
    };
    let host = param("server")?;
    if param("port")?.parse::<u16>().ok()? == 0 {
        return None;
    }
    if kind == "proxy" {
        param("secret")?;
    }
    Some((format!("https://t.me/{kind}?{query}"), host))
}

fn decode(encoded: &str, url_safe: bool) -> Option<Vec<u8>> {
    let mut raw = encoded.to_owned();
    raw.extend(std::iter::repeat_n('=', (4 - raw.len() % 4) % 4));
    STANDARD.decode(&raw).ok().or_else(|| {
        if url_safe {
            URL_SAFE.decode(raw).ok()
        } else {
            None
        }
    })
}
fn local(link: &str, proxy_host: Option<&str>) -> Option<bool> {
    let host = if let Some(host) = proxy_host {
        host.to_owned()
    } else {
        let (scheme, content) = link.split_once("://")?;
        match scheme.to_ascii_lowercase().as_str() {
            "vmess" if !content.contains('@') => {
                let encoded = content.split(['#', '?']).next()?;
                if encoded.len() > 32768 {
                    return None;
                }
                let json: Value = serde_json::from_slice(&decode(encoded, true)?).ok()?;
                json["add"].as_str()?.to_owned()
            }
            "vmess" | "vless" | "trojan" | "ss" | "ssr" | "hysteria" | "hysteria2" | "hy2"
            | "tuic" | "socks" => Url::parse(link).ok()?.host_str()?.to_owned(),
            _ => return None,
        }
    };
    let host = host
        .trim()
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return Some(true);
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => Some(ip.is_loopback() || ip.is_unspecified()),
        Err(_) => host.contains('.').then_some(false),
    }
}
fn view(links: Vec<String>, filter: bool) -> Value {
    let mut rows = Vec::new();
    let mut public = false;
    for link in links {
        let info = proxy(&link);
        let flag = if filter {
            local(&link, info.as_ref().map(|(_, h)| h.as_str()))
        } else {
            None
        };
        public |= flag == Some(false);
        rows.push((link, info, flag))
    }
    let mut proxies = serde_json::Map::new();
    let mut visible = Vec::new();
    for (link, info, flag) in rows {
        if public && flag == Some(true) {
            continue;
        }
        if let Some((url, _)) = info {
            proxies.insert(visible.len().to_string(), json!(url));
        }
        visible.push(link);
    }
    let mut out = json!({"links":visible});
    if !proxies.is_empty() {
        out["telegram_proxies"] = Value::Object(proxies)
    }
    out
}

async fn fetch(row: &sqlx::postgres::PgRow) -> Option<Vec<String>> {
    let sub = Url::parse(row.try_get("subscription_url").ok()?).ok()?;
    let base = Url::parse(row.try_get("base_url").ok()?).ok()?;
    if !matches!(sub.scheme(), "http" | "https")
        || !sub.username().is_empty()
        || sub.password().is_some()
    {
        return None;
    }
    let host = sub.host_str()?.trim_matches(['[', ']']);
    let private = row.try_get::<bool, _>("allow_private_address").ok()?;
    let addrs = tokio::net::lookup_host((host, sub.port_or_known_default()?))
        .await
        .ok()?
        .collect::<Vec<_>>();
    if !addrs
        .iter()
        .all(|a| pauru_server::bulk::allowed(a.ip(), private))
    {
        return None;
    }
    let mut client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve(host, *addrs.first()?)
        .timeout(std::time::Duration::from_secs(10));
    if sub.origin() == base.origin()
        && let Some(pem) = row.try_get::<Option<String>, _>("tls_cert_pem").ok()?
    {
        client = client
            .tls_built_in_root_certs(false)
            .add_root_certificate(reqwest::Certificate::from_pem(pem.as_bytes()).ok()?);
    }
    let mut response = client
        .build()
        .ok()?
        .get(sub)
        .header("User-Agent", "v2rayNG/1.8.0")
        .send()
        .await
        .ok()?;
    if response.status() != 200 {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > 2097152 {
            return None;
        }
        body.extend_from_slice(&chunk)
    }
    let raw = String::from_utf8_lossy(&body);
    let text = if raw.contains("://") {
        raw.into_owned()
    } else {
        String::from_utf8_lossy(&decode(&raw.split_whitespace().collect::<String>(), false)?)
            .into_owned()
    };
    Some(
        text.lines()
            .filter(|s| s.contains("://"))
            .map(|s| s.trim().to_owned())
            .collect(),
    )
}

pub(super) async fn list(
    tx: &mut Transaction<'_, Postgres>,
    shop: i64,
    user: i64,
    id: i64,
) -> Result<Value> {
    let row=sqlx::query("SELECT p.kind,p.base_url,p.allow_private_address,p.tls_cert_pem,p.national_mode,s.subscription_url FROM services s JOIN panels p ON p.id=s.panel_id WHERE s.shop_id=$1 AND s.customer_id=$2 AND s.id=$3 AND s.status<>'deleted'").bind(shop).bind(user).bind(id).fetch_optional(&mut **tx).await?.ok_or(Fail(404,"service_not_found"))?;
    if row.try_get("national_mode")? {
        let token=sqlx::query_scalar::<_,String>("SELECT i.payload_enc FROM stock_items i JOIN orders o ON o.id=i.order_id AND o.shop_id=i.shop_id WHERE o.service_id=$1 AND i.customer_id=$2 AND i.shop_id=$3 AND i.status='sold' ORDER BY i.id DESC LIMIT 1").bind(id).bind(user).bind(shop).fetch_optional(&mut **tx).await?;
        let Some(token) = token else {
            return Ok(json!({"links":[]}));
        };
        let parts =
            tokio::task::spawn_blocking(move || crate::management::stock::customer_parts(&token))
                .await
                .map_err(|_| DOWN)?
                .ok_or(DOWN)?;
        return Ok(view(
            parts
                .into_iter()
                .filter(|p| p.data.is_none())
                .map(|p| p.text)
                .collect(),
            false,
        ));
    }
    let links = tokio::time::timeout(std::time::Duration::from_secs(12), fetch(&row))
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    Ok(view(
        links,
        !matches!(
            row.try_get::<&str, _>("kind")?,
            "mikrotik" | "ibsng" | "wgdashboard"
        ),
    ))
}
#[test]
fn presentation() {
    let local = "vless://test@localhost:443";
    assert_eq!(view(vec![local.into()], true), json!({"links":[local]}));
    let tg = "tg://socks?server=example.org&port=1080";
    assert_eq!(
        view(vec![local.into(), tg.into()], true),
        json!({"links":[tg],"telegram_proxies":{"0":"https://t.me/socks?server=example.org&port=1080"}})
    );
    assert!(proxy("https://t.me/proxy?server=example.org&port=443").is_none());
    assert!(proxy("https://t.me.evil.invalid/socks?server=example.org&port=443").is_none());
}

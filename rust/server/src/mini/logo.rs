use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use redis::AsyncCommands;
const TELEGRAM: Fail = Fail(502, "telegram_unavailable");
const MISSING: Fail = Fail(404, "no_logo");
const LIMIT: usize = 512 * 1024;
fn closest(photos: &Value) -> Option<&str> {
    photos["photos"][0]
        .as_array()?
        .iter()
        .filter_map(|s| Some((s["width"].as_u64()?.abs_diff(320), s["file_id"].as_str()?)))
        .min_by_key(|s| s.0)
        .map(|s| s.1)
}
async fn fetch(who: &Identity) -> Result<String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|_| TELEGRAM)?;
    let me = channel::telegram(&client, &who.token, "getMe", json!({}))
        .await
        .ok_or(TELEGRAM)?;
    let photos = channel::telegram(
        &client,
        &who.token,
        "getUserProfilePhotos",
        json!({"user_id":me["id"].as_i64().ok_or(TELEGRAM)?,"limit":1}),
    )
    .await
    .ok_or(TELEGRAM)?;
    let Some(id) = closest(&photos) else {
        return Ok("-".into());
    };
    let Some(data) = download(&client, &who.token, id, LIMIT).await? else {
        return Ok("-".into());
    };
    Ok(if data.is_empty() {
        "-".into()
    } else {
        STANDARD.encode(data)
    })
}
pub(super) async fn serve(redis: &mut MultiplexedConnection, who: &Identity) -> Result<Response> {
    let key = format!("brand-logo:{}", who.shop);
    let hit: Option<String> = redis.get(&key).await?;
    let encoded = match hit {
        Some(s) => s,
        None => {
            let value = tokio::time::timeout(std::time::Duration::from_secs(15), fetch(who))
                .await
                .map_err(|_| TELEGRAM)??;
            let _: () = redis.set_ex(key, &value, 21600).await?;
            value
        }
    };
    if encoded == "-" || encoded.is_empty() || encoded.len() > LIMIT.div_ceil(3) * 4 {
        return Err(MISSING);
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| TELEGRAM)?;
    if bytes.len() > LIMIT {
        return Err(MISSING);
    }
    Ok((
        [
            ("content-type", "image/jpeg"),
            ("cache-control", "private, max-age=3600"),
            ("vary", "x-telegram-init-data"),
        ],
        bytes,
    )
        .into_response())
}
pub(super) async fn download(
    client: &reqwest::Client,
    token: &str,
    id: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>> {
    let info = channel::telegram(client, token, "getFile", json!({"file_id":id}))
        .await
        .ok_or(TELEGRAM)?;
    let path = info["file_path"].as_str().ok_or(TELEGRAM)?;
    if path.contains("..")
        || !path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
    {
        return Err(TELEGRAM);
    }
    let mut response = client
        .get(format!("https://api.telegram.org/file/bot{}/{path}", token))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| TELEGRAM)?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| TELEGRAM)? {
        if data.len() + chunk.len() > limit {
            return Ok(None);
        }
        data.extend_from_slice(&chunk);
    }

    Ok(Some(data))
}
pub(super) async fn receipt(who: &Identity, id: &str) -> Result<Response> {
    receipt_for(&who.token, id).await
}
pub(super) async fn receipt_for(token: &str, id: &str) -> Result<Response> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|_| TELEGRAM)?;
    let bytes = download(&client, token, id, 20 * 1024 * 1024)
        .await?
        .ok_or(TELEGRAM)?;
    Ok((
        [
            ("content-type", "image/jpeg"),
            ("cache-control", "private, max-age=3600"),
            ("vary", "x-telegram-init-data"),
        ],
        bytes,
    )
        .into_response())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selects_size_nearest_to_home_screen() {
        let photos = json!({"photos":[[{"width":1280,"file_id":"large"},{"width":160,"file_id":"small"},{"width":310,"file_id":"best"}]]});
        assert_eq!(closest(&photos), Some("best"));
        assert_eq!(closest(&json!({"photos":[]})), None);
    }
}

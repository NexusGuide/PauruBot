use super::*;
use pauru_core::messages;
use redis::{AsyncCommands, aio::ConnectionManager};
use serde::Deserialize;
use zeroize::Zeroizing;
const PREFIX: &str = "password-reset:v1:";
pub(super) const CONSUME: &str =
    "if redis.call('GET',KEYS[1])==ARGV[1] then return redis.call('DEL',KEYS[1]) end return 0";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    username: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirm {
    token: String,
    new_password: String,
}
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/auth/password-reset/request", post(request))
        .route("/api/auth/password-reset/confirm", post(confirm))
        .layer(DefaultBodyLimit::max(8192))
}
fn success() -> Response {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"ok":true})),
    )
        .into_response()
}
fn limited(headers: &HeaderMap, seconds: i64) -> Response {
    let mut response = error(headers, StatusCode::TOO_MANY_REQUESTS, "too_many_attempts");
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, seconds.into());
    response
}
fn unavailable(headers: &HeaderMap) -> Response {
    error(headers, StatusCode::SERVICE_UNAVAILABLE, "unavailable")
}
fn offline(_: redis::RedisError) -> Failure {
    Failure::Unavailable
}
async fn redis_conn(app: &App) -> Result<ConnectionManager, Failure> {
    Ok(app
        .redis
        .get_or_try_init(|| app.cache.get_connection_manager())
        .await
        .map_err(offline)?
        .clone())
}
async fn hit(cache: &mut ConnectionManager, key: String, limit: i64) -> Result<bool, Failure> {
    let (n,): (i64,) = redis::pipe()
        .atomic()
        .cmd("INCR")
        .arg(&key)
        .cmd("EXPIRE")
        .arg(&key)
        .arg(600)
        .arg("NX")
        .ignore()
        .query_async(cache)
        .await
        .map_err(offline)?;
    Ok(n <= limit)
}
type Account = (i64, i64, i32, i64, Option<String>);
fn binding((staff, shop, version, telegram, password): &Account) -> String {
    json!({"password":digest(password.as_deref().unwrap_or_default()),"shop_id":shop,"staff_id":staff,"telegram_id":telegram,"version":version}).to_string()
}
fn notice(name: &str, code: &str) -> String {
    let escaped = name
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;");
    let [en, fa] = ["en", "fa"].map(|lang| {
        messages::lookup(lang, "auth_password_reset_notice").replace("{username}", &escaped)
    });
    format!("{en}\n\n{fa}\n<code>{code}</code>")
}
pub(crate) async fn bot(app: &App, shop: i64) -> Result<Option<Zeroizing<String>>, Failure> {
    let (personal,encrypted):(bool,Option<String>)=sqlx::query_as("SELECT parent_id IS NOT NULL OR reseller_profile_id IS NOT NULL OR own_account_id IS NOT NULL OR own_owner_customer_id IS NOT NULL,bot_token_enc FROM shops WHERE id=$1 AND status='active'").bind(shop).fetch_optional(&app.db).await?.unwrap_or((true,None));
    if !personal {
        return Ok(std::env::var("BOT_TOKEN")
            .ok()
            .filter(|v| !v.is_empty())
            .map(Zeroizing::new));
    }
    let Some(ciphertext) = encrypted.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let master = Zeroizing::new(std::env::var("MASTER_KEY").map_err(|_| Failure::Unavailable)?);
    if master.chars().count() < 32 {
        return Err(Failure::Unavailable);
    }
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(Some(b"paurubot/secretbox/v1"), master.as_bytes())
        .expand(b"bot-token", key.as_mut())
        .map_err(|_| Failure::Unavailable)?;
    let encoded = Zeroizing::new(base64::engine::general_purpose::URL_SAFE.encode(key.as_slice()));
    let cipher = fernet::Fernet::new(&encoded).ok_or(Failure::Unavailable)?;
    let decrypted = cipher
        .decrypt(&ciphertext)
        .map_err(|_| Failure::Unavailable)?;
    Ok(Some(Zeroizing::new(
        String::from_utf8(decrypted).map_err(|_| Failure::Unavailable)?,
    )))
}
pub(super) async fn send(bot: &str, chat: i64, message: &str) -> Option<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    let response = client
        .post(format!("https://api.telegram.org/bot{bot}/sendMessage"))
        .json(&json!({"chat_id":chat,"text":message,"parse_mode":"HTML"}))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<Value>()
        .await
        .ok()?;
    (response["ok"] == true).then_some(())
}
async fn request(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Request>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return invalid(&headers, &["username"]);
    };
    if !(1..=64).contains(&body.username.chars().count()) {
        return invalid(&headers, &["username"]);
    }
    issue(&app, &headers, body.username.trim().to_lowercase(), false)
        .await
        .unwrap_or_else(|_| unavailable(&headers))
}
pub(super) async fn issue(
    app: &App,
    headers: &HeaderMap,
    username: String,
    via_code: bool,
) -> Result<Response, Failure> {
    let mut cache = redis_conn(app).await?;
    let name = &digest(&username)[..32];
    let addr = &digest(PEER)[..32];
    for suffix in [
        format!("pair:{name}:{addr}"),
        format!("ip:{addr}"),
        format!("user:{name}"),
    ] {
        let ttl: i64 = cache
            .ttl(format!("loginlock:login:{suffix}"))
            .await
            .map_err(offline)?;
        if ttl > 0 {
            return Ok(limited(headers, ttl));
        }
    }
    let kind = if via_code { "otp" } else { "reset" };
    for (key, n) in [
        (format!("rl:send:{kind}:pair:{name}:{addr}"), 3),
        (format!("rl:send:{kind}:user:{name}"), 12),
    ] {
        if !hit(&mut cache, key, n).await? {
            return Ok(limited(headers, 600));
        }
    }
    if !via_code
        && !hit(
            &mut cache,
            format!("rl:{PREFIX}send:ip:{}", digest(PEER)),
            10,
        )
        .await?
    {
        return Ok(limited(headers, 600));
    }
    let rows=sqlx::query_as::<_,(i64,i64,i32,Option<i64>,Option<String>,String,bool)>("SELECT id,shop_id,session_version,telegram_id,password_hash,username,is_active FROM staff WHERE lower(username)=$1 LIMIT 2").bind(username).fetch_all(&app.db).await?;
    let [(staff, shop, version, Some(chat), password, display, true)] = rows.as_slice() else {
        return Ok(success());
    };
    if *chat <= 0 {
        return Ok(success());
    }
    let Some(bot) = bot(app, *shop).await? else {
        return Ok(success());
    };
    if via_code {
        if !otp::issue(app, &mut cache, *shop, *staff, *chat, &bot).await? {
            return Ok(success());
        }
    } else {
        let code = Zeroizing::new(token::<32>()?);
        let key = format!("{PREFIX}{}", digest(&code));
        let state = binding(&(*staff, *shop, *version, *chat, password.clone()));
        let _: () = cache.set_ex(&key, &state, 300).await.map_err(offline)?;
        if send(&bot, *chat, &notice(display, &code)).await.is_none() {
            let _: i64 = cache.del(&key).await.map_err(offline)?;
            return Ok(success());
        }
    }
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,action,entity,entity_id,ip,created_at) VALUES($1,'anonymous',$4,'staff',$2,$3,now())").bind(shop).bind(staff).bind(PEER).bind(if via_code{"auth.code_sent"}else{"auth.password_reset_requested"}).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(success())
}
async fn confirm(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Confirm>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return invalid(&headers, &[]);
    };
    if !(32..=128).contains(&body.token.chars().count())
        || !(10..=256).contains(&body.new_password.chars().count())
    {
        return invalid(&headers, &[]);
    }
    match consume(&app, &headers, body).await {
        Ok(r) => r,
        Err(Failure::Revoked) => error(&headers, StatusCode::BAD_REQUEST, "invalid_reset"),
        Err(_) => unavailable(&headers),
    }
}
async fn consume(app: &App, headers: &HeaderMap, body: Confirm) -> Result<Response, Failure> {
    let mut cache = redis_conn(app).await?;
    if !hit(
        &mut cache,
        format!("rl:{PREFIX}verify:{}", digest(PEER)),
        10,
    )
    .await?
    {
        return Ok(limited(headers, 600));
    }
    let key = format!("{PREFIX}{}", digest(&body.token));
    let raw = cache
        .get::<_, Option<String>>(&key)
        .await
        .map_err(offline)?
        .ok_or(Failure::Revoked)?;
    let id = serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v["staff_id"].as_i64())
        .ok_or(Failure::Revoked)?;
    // Validate before claiming a token, without holding a row lock during Argon2.
    let snapshot:Account=sqlx::query_as("SELECT id,shop_id,session_version,telegram_id,password_hash FROM staff WHERE id=$1 AND is_active AND telegram_id>0").bind(id).fetch_optional(&app.db).await?.ok_or(Failure::Revoked)?;
    if binding(&snapshot) != raw {
        return Err(Failure::Revoked);
    }
    let slot = SLOTS.try_acquire().map_err(|_| Failure::Unavailable)?;
    let consumed: i64 = redis::cmd("EVAL")
        .arg(CONSUME)
        .arg(1)
        .arg(key)
        .arg(&raw)
        .query_async(&mut cache)
        .await
        .map_err(offline)?;
    if consumed != 1 {
        return Err(Failure::Revoked);
    }
    let hash = tokio::task::spawn_blocking(move || {
        let _guard = slot;
        hash_password(&body.new_password)
    })
    .await
    .map_err(|_| Failure::Unavailable)??;
    // Competing resets or account changes during hashing invalidate this claim.
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    let account:Account=sqlx::query_as("SELECT id,shop_id,session_version,telegram_id,password_hash FROM staff WHERE id=$1 AND is_active AND telegram_id>0 FOR UPDATE").bind(id).fetch_optional(&mut *tx).await?.ok_or(Failure::Revoked)?;
    if binding(&account) != raw {
        return Err(Failure::Revoked);
    }
    sqlx::query("UPDATE staff SET password_hash=$1,session_version=session_version+1 WHERE id=$2")
        .bind(hash)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE staff_api_keys SET revoked_at=now() WHERE staff_id=$1 AND revoked_at IS NULL",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,ip,created_at) VALUES($1,'staff',$2,'auth.password_reset','staff',$2,$3,now())").bind(account.1).bind(id).bind(PEER).execute(&mut *tx).await?;
    // Only remove sessions that belong to this version or an older one.
    let index = format!("staff_sessions:{id}");
    let keys: Vec<String> = cache.smembers(&index).await.map_err(offline)?;
    for candidate in keys.into_iter().filter(|s| super::super::valid_key(s)) {
        if let Some(value) = cache
            .get::<_, Option<String>>(&candidate)
            .await
            .map_err(offline)?
            && serde_json::from_str::<Session>(&value)
                .is_ok_and(|s| s.staff_id == id && s.session_version <= i64::from(account.2))
        {
            let _:i64=redis::cmd("EVAL").arg("if redis.call('GET',KEYS[1])==ARGV[1] then redis.call('SREM',KEYS[2],KEYS[1]);return redis.call('DEL',KEYS[1]) end return 0").arg(2).arg(&candidate).arg(&index).arg(value).query_async(&mut cache).await.map_err(offline)?;
        }
    }
    tx.commit().await?;
    Ok(success())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bilingual_and_escaped() {
        let text = notice("<A&B>", "sample");
        assert_eq!(text.matches("&lt;A&amp;B&gt;").count(), 2);
        assert!(text.contains("Password reset"));
        assert!(text.ends_with("<code>sample</code>"));
    }
}

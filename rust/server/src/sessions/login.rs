//! Optional development password login. The listener only accepts local peers.
mod otp;
pub(crate) mod recovery;
mod setup;
use super::{Action, App, Failure, Session, identity, invalid, request_id};
use argon2::{Argon2, PasswordHash, PasswordVerifier};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

const PEER: &str = "127.0.0.1";
const DUMMY: &str = "$argon2id$v=19$m=65536,t=3,p=1$+9/ZOp5FpfqXk8FZlK3MPQ$aj3zxrtkv+vWSvlGVNmu6UobsXbW6atOZ6tNYaOGcws";
// Bound Argon2 memory even when a client disconnects mid-verification.
static SLOTS: Semaphore = Semaphore::const_new(2);

pub fn routes() -> Router<App> {
    let router = Router::new().route("/api/setup/status", get(status));
    if enabled() {
        router
            .merge(super::keys::routes())
            .merge(recovery::routes())
            .merge(otp::routes())
            .route(
                "/api/setup/complete",
                post(setup::complete).layer(DefaultBodyLimit::max(8192)),
            )
            .route(
                "/api/auth/password",
                post(password).layer(DefaultBodyLimit::max(8192)),
            )
            .merge(super::manage::routes())
            .route(
                "/api/auth/login",
                post(login).layer(DefaultBodyLimit::max(8192)),
            )
    } else {
        router
    }
}
async fn status(State(app): State<App>, headers: HeaderMap) -> Response {
    match sqlx::query_scalar::<_, bool>("SELECT NOT EXISTS(SELECT 1 FROM staff WHERE role='owner')")
        .fetch_one(&app.db)
        .await
    {
        Ok(required) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"setup_required":required})),
        )
            .into_response(),
        Err(_) => error(&headers, StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    }
}
#[derive(serde::Deserialize)]
struct Credentials {
    username: String,
    password: String,
}
fn error(headers: &HeaderMap, code: StatusCode, reason: &str) -> Response {
    (
        code,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"error":reason,"correlation_id":request_id(headers)})),
    )
        .into_response()
}
fn setting(name: &str, default: u32) -> Result<u32, Failure> {
    match std::env::var(name) {
        Ok(s) => s
            .parse::<u32>()
            .ok()
            .filter(|v| *v > 0)
            .ok_or(Failure::Unavailable),
        Err(std::env::VarError::NotPresent) => Ok(default),
        _ => Err(Failure::Unavailable),
    }
}
fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
fn token<const N: usize>() -> Result<String, Failure> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(|_| Failure::Unavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

async fn login(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Credentials>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return invalid(&headers, &[]);
    };
    let mut fields = vec![];
    if !(1..=64).contains(&body.username.chars().count()) {
        fields.push("username")
    }
    if !(1..=256).contains(&body.password.chars().count()) {
        fields.push("password")
    }
    if !fields.is_empty() {
        return invalid(&headers, &fields);
    }
    match tokio::time::timeout(
        Duration::from_secs(20),
        authenticate(&app, &headers, body, false),
    )
    .await
    {
        Ok(Ok(response)) => response,
        _ => error(&headers, StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    }
}
type Account = (i64, i64, i32, bool, Option<String>);
fn verify(password: String, hash: Option<String>) -> bool {
    let parsed = hash
        .as_deref()
        .and_then(|s| PasswordHash::new(s).ok())
        .filter(|h| h.algorithm.as_str() == "argon2id");
    let fallback = PasswordHash::new(DUMMY).expect("static Argon2id hash");
    let verified = Argon2::default()
        .verify_password(password.as_bytes(), parsed.as_ref().unwrap_or(&fallback))
        .is_ok();
    parsed.is_some() && verified
}
async fn authenticate(
    app: &App,
    headers: &HeaderMap,
    body: Credentials,
    via_code: bool,
) -> Result<Response, Failure> {
    let username = body.username.trim().to_lowercase();
    let name = &digest(&username)[..32];
    let ip = &digest(PEER)[..32];
    let keys = [
        format!("login:pair:{name}:{ip}"),
        format!("login:ip:{ip}"),
        format!("login:user:{name}"),
    ];
    let mut cache = app
        .redis
        .get_or_try_init(|| app.cache.get_connection_manager())
        .await
        .map_err(|_| Failure::Unavailable)?
        .clone();
    let mut pipe = redis::pipe();
    for key in &keys {
        pipe.cmd("TTL").arg(format!("loginlock:{key}"));
    }
    let locks: Vec<i64> = pipe
        .query_async(&mut cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    if let Some(ttl) = locks.into_iter().find(|ttl| *ttl > 0) {
        let mut result = error(headers, StatusCode::TOO_MANY_REQUESTS, "too_many_attempts");
        result.headers_mut().insert(header::RETRY_AFTER, ttl.into());
        return Ok(result);
    }
    let mut rows=sqlx::query_as::<_,Account>("SELECT id,shop_id,session_version,is_active,password_hash FROM staff WHERE lower(username)=$1 LIMIT 2")
        .bind(&username).fetch_all(&app.db).await?;
    let account = if rows.len() == 1 { rows.pop() } else { None };
    let verified = if via_code {
        match &account {
            Some(staff) => otp::consume(&mut cache, staff, &body.password).await?,
            None => false,
        }
    } else {
        let slot = SLOTS.try_acquire().map_err(|_| Failure::Unavailable)?;
        let hash = account.as_ref().and_then(|r| r.4.clone());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            verify(body.password, hash)
        })
        .await
        .map_err(|_| Failure::Unavailable)?
    };
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    let Some((id, shop, version, true, hash)) = account.as_ref().filter(|_| verified) else {
        let limit = setting("LOGIN_MAX_ATTEMPTS", 5)?;
        let seconds = setting("LOGIN_LOCK_SECONDS", 900)?;
        // Same Redis keys and fixed windows as the Python listener.
        let mut count = redis::cmd("EVAL");
        count
            .arg(include_str!("login_failed.lua"))
            .arg(3)
            .arg(&keys)
            .arg(limit)
            .arg(seconds);
        count
            .query_async::<i64>(&mut cache)
            .await
            .map_err(|_| Failure::Unavailable)?;
        sqlx::query(
            "INSERT INTO audit_log(shop_id,actor_type,action,entity,entity_id,ip,created_at)
            VALUES($1,'anonymous',$4,'staff',$2,$3,now())",
        )
        .bind(account.as_ref().map(|r| r.1))
        .bind(account.as_ref().map(|r| r.0))
        .bind(PEER)
        .bind(if via_code {
            "auth.code_failed"
        } else {
            "auth.login_failed"
        })
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(error(
            headers,
            StatusCode::UNAUTHORIZED,
            if via_code {
                "invalid_code"
            } else {
                "invalid_credentials"
            },
        ));
    };
    let changed = sqlx::query(
        "UPDATE staff SET last_login_at=now() WHERE id=$1 AND shop_id=$2 AND session_version=$3
        AND is_active AND password_hash IS NOT DISTINCT FROM $4 AND lower(username)=$5",
    )
    .bind(id)
    .bind(shop)
    .bind(version)
    .bind(hash)
    .bind(username)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(Failure::Revoked);
    }
    sqlx::query(
        "INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,ip,created_at)
        VALUES($1,'staff',$2,$4,'staff',$2,$3,now())",
    )
    .bind(shop)
    .bind(id)
    .bind(PEER)
    .bind(if via_code {
        "auth.login_code"
    } else {
        "auth.login"
    })
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let ttl = setting("SESSION_TTL_SECONDS", 43200)?;
    let cookie = token::<32>()?;
    let csrf = token::<24>()?;
    let data = Session {
        staff_id: *id,
        shop_id: *shop,
        session_version: i64::from(*version),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Failure::Unavailable)?
            .as_secs_f64(),
        csrf: csrf.clone(),
        ip: PEER.into(),
        acting_shop_id: None,
    };
    let raw = serde_json::to_string(&data).map_err(|_| Failure::Unavailable)?;
    let profile: Value = identity(app, data, Action::Profile).await?;
    let key = format!("session:{}", digest(&cookie));
    let index = format!("staff_sessions:{id}");
    redis::pipe()
        .atomic()
        .cmd("SET")
        .arg(&key)
        .arg(raw)
        .arg("EX")
        .arg(ttl)
        .ignore()
        .cmd("SADD")
        .arg(&index)
        .arg(&key)
        .ignore()
        .cmd("EXPIRE")
        .arg(&index)
        .arg(ttl)
        .ignore()
        .cmd("DEL")
        .arg(format!("rl:{}", keys[0]))
        .arg(format!("rl:{}", keys[2]))
        .ignore()
        .query_async::<()>(&mut cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    cookies(profile, &cookie, &csrf, ttl)
}
fn cookies(profile: Value, cookie: &str, csrf: &str, ttl: u32) -> Result<Response, Failure> {
    let secure = if std::env::var("PUBLIC_URL").is_ok_and(|s| s.starts_with("https://")) {
        "; Secure"
    } else {
        ""
    };
    let mut response = ([(header::CACHE_CONTROL, "no-store")], Json(profile)).into_response();
    for cookie in [
        format!("pb_session={cookie}; HttpOnly"),
        format!("pb_csrf={csrf}"),
    ] {
        let value = format!("{cookie}; Path=/; Max-Age={ttl}; SameSite=Strict{secure}");
        response.headers_mut().append(
            header::SET_COOKIE,
            value.parse().map_err(|_| Failure::Unavailable)?,
        );
    }
    Ok(response)
}

#[derive(serde::Deserialize)]
struct ChangePassword {
    current_password: String,
    new_password: String,
}
async fn password(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<ChangePassword>, JsonRejection>,
) -> Response {
    let Ok(Json(data)) = body else {
        return invalid(&headers, &[]);
    };
    if data.current_password.chars().count() > 256
        || !(10..=256).contains(&data.new_password.chars().count())
    {
        return invalid(&headers, &["new_password"]);
    }
    match change(&app, &headers, data).await {
        Ok(r) => r,
        Err(Failure::Missing) => error(&headers, StatusCode::UNAUTHORIZED, "not_authenticated"),
        Err(Failure::Revoked) => error(&headers, StatusCode::UNAUTHORIZED, "session_revoked"),
        Err(Failure::Csrf) => error(&headers, StatusCode::FORBIDDEN, "csrf_failed"),
        _ => error(&headers, StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    }
}
async fn change(app: &App, headers: &HeaderMap, body: ChangePassword) -> Result<Response, Failure> {
    use redis::AsyncCommands;
    use subtle::ConstantTimeEq;
    let current = super::key(headers).ok_or(Failure::Missing)?;
    let mut cache = app
        .redis
        .get_or_try_init(|| app.cache.get_connection_manager())
        .await
        .map_err(|_| Failure::Unavailable)?
        .clone();
    let raw: String = cache
        .get::<_, Option<String>>(&current)
        .await
        .map_err(|_| Failure::Unavailable)?
        .ok_or(Failure::Missing)?;
    let mut data: Session = serde_json::from_str(&raw).map_err(|_| Failure::Missing)?;
    let supplied = headers.get("x-csrf-token").ok_or(Failure::Csrf)?;
    if data.csrf.is_empty() || !bool::from(data.csrf.as_bytes().ct_eq(supplied.as_bytes())) {
        return Err(Failure::Csrf);
    }
    let slot = SLOTS.try_acquire().map_err(|_| Failure::Unavailable)?;
    let old:Option<String>=sqlx::query_scalar("SELECT password_hash FROM staff WHERE id=$1 AND shop_id=$2 AND session_version=$3 AND is_active")
.bind(data.staff_id).bind(data.shop_id).bind(data.session_version).fetch_optional(&app.db).await?.ok_or(Failure::Revoked)?;
    let prior = old.clone();
    let changed = tokio::task::spawn_blocking(move || -> Result<Option<String>, Failure> {
        let _guard = slot;
        if !verify(body.current_password, prior) {
            return Ok(None);
        }
        hash_password(&body.new_password).map(Some)
    })
    .await
    .map_err(|_| Failure::Unavailable)??;
    let Some(hash) = changed else {
        return Ok(error(headers, StatusCode::BAD_REQUEST, "wrong_password"));
    };
    let ttl = setting("SESSION_TTL_SECONDS", 43200)?;
    let cookie = token::<32>()?;
    let csrf = token::<24>()?;
    let key = format!("session:{}", digest(&cookie));
    let index = format!("staff_sessions:{}", data.staff_id);
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    // Compare both the original hash and version under the row lock after the expensive verification.
    let version:i32=sqlx::query_scalar("UPDATE staff SET password_hash=$1,session_version=session_version+1 WHERE id=$2 AND shop_id=$3 AND session_version=$4 AND is_active AND password_hash=$5 RETURNING session_version")
.bind(hash).bind(data.staff_id).bind(data.shop_id).bind(data.session_version).bind(old).fetch_optional(&mut *tx).await?.ok_or(Failure::Revoked)?;
    sqlx::query(
        "UPDATE staff_api_keys SET revoked_at=now() WHERE staff_id=$1 AND revoked_at IS NULL",
    )
    .bind(data.staff_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,ip,created_at) VALUES($1,'staff',$2,'auth.password_changed','staff',$2,$3,now())").bind(data.shop_id).bind(data.staff_id).bind(PEER).execute(&mut *tx).await?;
    super::manage::destroy_others(&mut cache, &data, &current, &raw).await?;
    data.session_version = i64::from(version);
    data.acting_shop_id = None;
    data.csrf = csrf.clone();
    data.created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Failure::Unavailable)?
        .as_secs_f64();
    let next = serde_json::to_string(&data).map_err(|_| Failure::Unavailable)?;
    let answer = cookies(json!({"ok":true,"csrf_token":csrf}), &cookie, &csrf, ttl)?;
    if cache
        .get::<_, Option<String>>(&current)
        .await
        .map_err(|_| Failure::Unavailable)?
        .as_ref()
        != Some(&raw)
    {
        return Err(Failure::Revoked);
    }
    tx.commit().await?;
    redis::pipe()
        .atomic()
        .cmd("DEL")
        .arg(&current)
        .ignore()
        .cmd("SREM")
        .arg(&index)
        .arg(&current)
        .ignore()
        .cmd("SET")
        .arg(&key)
        .arg(next)
        .arg("EX")
        .arg(ttl)
        .ignore()
        .cmd("SADD")
        .arg(&index)
        .arg(&key)
        .ignore()
        .cmd("EXPIRE")
        .arg(&index)
        .arg(ttl)
        .ignore()
        .query_async::<()>(&mut cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    Ok(answer)
}

pub(super) fn enabled() -> bool {
    std::env::var("PAURU_RUST_LOGIN").as_deref() == Ok("1")
        && matches!(
            std::env::var("ENVIRONMENT").as_deref(),
            Ok("test" | "development")
        )
}

fn hash_password(password: &str) -> Result<String, Failure> {
    use argon2::{Algorithm, Params, PasswordHasher, Version, password_hash::SaltString};
    let mut salt = [0u8; 16];
    getrandom::getrandom(&mut salt).map_err(|_| Failure::Unavailable)?;
    let salt = SaltString::encode_b64(&salt).map_err(|_| Failure::Unavailable)?;
    let params = Params::new(65536, 3, 1, Some(32)).map_err(|_| Failure::Unavailable)?;
    let hash = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(password.as_bytes(), &salt)
        .map_err(|_| Failure::Unavailable)?;
    Ok(hash.to_string())
}

pub(crate) async fn issue_setup_token(app: &App) -> Result<String, &'static str> {
    if !enabled() {
        return Err("setup requires development login");
    }
    let mut cache = app
        .cache
        .get_multiplexed_async_connection()
        .await
        .map_err(|_| "cache unavailable")?;
    let mut tx = app.db.begin().await.map_err(|_| "database unavailable")?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await
        .map_err(|_| "database unavailable")?;
    sqlx::query("LOCK TABLE staff IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .map_err(|_| "setup busy")?;
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT FROM staff WHERE role='owner')")
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| "cannot check installation")?
    {
        return Err("already set up");
    }
    let code = token::<24>().map_err(|_| "entropy unavailable")?;
    let stored: Option<String> = tokio::time::timeout(
        Duration::from_secs(2),
        redis::cmd("SET")
            .arg(setup::KEY)
            .arg(digest(&code))
            .arg("NX")
            .arg("EX")
            .arg(86400)
            .query_async(&mut cache),
    )
    .await
    .map_err(|_| "cache timeout")?
    .map_err(|_| "cache unavailable")?;
    stored.ok_or("setup token already exists")?;
    Ok(code)
}

pub(crate) async fn staff_hash(password: String) -> Result<String, Failure> {
    let slot = SLOTS.try_acquire().map_err(|_| Failure::Unavailable)?;
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        hash_password(&password)
    })
    .await
    .map_err(|_| Failure::Unavailable)?
}

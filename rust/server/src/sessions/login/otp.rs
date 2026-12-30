use super::*;
use pauru_core::messages;
use redis::aio::ConnectionManager;
use subtle::ConstantTimeEq;

#[derive(serde::Deserialize)]
struct User {
    username: String,
}
#[derive(serde::Deserialize)]
struct Login {
    username: String,
    code: String,
}
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/auth/code", post(request))
        .route("/api/auth/code/verify", post(check))
        .layer(DefaultBodyLimit::max(8192))
}
async fn request(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<User>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return invalid(&headers, &["username"]);
    };
    if !(1..=64).contains(&body.username.chars().count()) {
        return invalid(&headers, &["username"]);
    }
    recovery::issue(&app, &headers, body.username.trim().to_lowercase(), true)
        .await
        .unwrap_or_else(|_| error(&headers, StatusCode::SERVICE_UNAVAILABLE, "unavailable"))
}
async fn check(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Login>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return invalid(&headers, &[]);
    };
    if !(1..=64).contains(&body.username.chars().count())
        || body.code.len() != 6
        || !body.code.bytes().all(|b| b.is_ascii_digit())
    {
        return invalid(&headers, &[]);
    }
    let creds = Credentials {
        username: body.username,
        password: body.code,
    };
    authenticate(&app, &headers, creds, true)
        .await
        .unwrap_or_else(|_| error(&headers, StatusCode::SERVICE_UNAVAILABLE, "unavailable"))
}
fn generate() -> Result<String, Failure> {
    loop {
        let mut bytes = [0u8; 4];
        getrandom::getrandom(&mut bytes).map_err(|_| Failure::Unavailable)?;
        let n = u32::from_le_bytes(bytes);
        if n < 4_294_000_000 {
            return Ok(format!("{:06}", n % 1_000_000));
        }
    }
}
pub(super) async fn issue(
    app: &App,
    cache: &mut ConnectionManager,
    shop: i64,
    id: i64,
    chat: i64,
    bot: &str,
) -> Result<bool, Failure> {
    let code = generate()?;
    let template:Option<String>=sqlx::query_scalar("SELECT coalesce(
 (SELECT temporary_value FROM temporary_bot_texts WHERE shop_id=$1 AND lang='fa' AND text_key='staff_login_code' AND expires_at>now() ORDER BY id DESC LIMIT 1),
 (SELECT value FROM bot_texts WHERE shop_id=$1 AND locale='fa' AND key='staff_login_code'))").bind(shop).fetch_one(&app.db).await?;
    let text = template
        .as_deref()
        .unwrap_or_else(|| messages::lookup("fa", "staff_login_code"))
        .replace("{code}", &code)
        .replace("{ip}", PEER);
    let hash = digest(&format!("{id}:{code}"));
    let key = format!("otp:code:{id}");
    redis::pipe()
        .atomic()
        .cmd("SET")
        .arg(&key)
        .arg(&hash)
        .arg("EX")
        .arg(300)
        .ignore()
        .cmd("DEL")
        .arg(format!("otp:tries:{id}"))
        .ignore()
        .query_async::<()>(cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    if recovery::send(bot, chat, &text).await.is_some() {
        return Ok(true);
    }
    let _: i64 = redis::cmd("EVAL")
        .arg(recovery::CONSUME)
        .arg(1)
        .arg(key)
        .arg(hash)
        .query_async(cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    Ok(false)
}
pub(super) async fn consume(
    cache: &mut ConnectionManager,
    staff: &Account,
    code: &str,
) -> Result<bool, Failure> {
    let id = staff.0;
    let key = format!("otp:code:{id}");
    let hash = digest(&format!("{id}:{code}"));
    let stored: Option<String> = redis::cmd("GET")
        .arg(&key)
        .query_async(cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    if staff.3 && stored.is_some_and(|s| bool::from(s.as_bytes().ct_eq(hash.as_bytes()))) {
        let won:i64=redis::cmd("EVAL").arg("if redis.call('GET',KEYS[1])==ARGV[1] then redis.call('DEL',KEYS[1],KEYS[2]);return 1 end return 0").arg(2).arg(&key).arg(format!("otp:tries:{id}")).arg(hash).query_async(cache).await.map_err(|_|Failure::Unavailable)?;
        if won == 1 {
            return Ok(true);
        }
    }
    let _:i64=redis::cmd("EVAL").arg("local n=redis.call('INCR',KEYS[2]);redis.call('EXPIRE',KEYS[2],300);if n>=5 then redis.call('DEL',KEYS[1]) end;return n").arg(2).arg(key).arg(format!("otp:tries:{id}")).query_async(cache).await.map_err(|_|Failure::Unavailable)?;
    Ok(false)
}

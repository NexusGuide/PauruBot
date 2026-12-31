use super::*;
use redis::{AsyncCommands, aio::ConnectionManager};
use subtle::ConstantTimeEq;
pub(super) const KEY: &str = "setup:token_sha256";
const LOCK: &str = "lock:setup";
#[derive(serde::Deserialize)]
pub(super) struct Setup {
    token: String,
    shop_title: String,
    username: String,
    password: String,
    telegram_id: Option<i64>,
}
pub(super) async fn complete(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Setup>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return invalid(&headers, &[]);
    };
    if !(10..=128).contains(&body.token.chars().count())
        || !(1..=96).contains(&body.shop_title.chars().count())
        || !(3..=64).contains(&body.username.len())
        || !body
            .username
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        || !(10..=256).contains(&body.password.chars().count())
        || body.telegram_id.is_some_and(|id| id <= 0)
    {
        return invalid(&headers, &[]);
    }
    match initialize(&app, body).await {
        Ok(data) => ([(header::CACHE_CONTROL, "no-store")], Json(data)).into_response(),
        Err(Failure::Conflict(reason)) => error(&headers, StatusCode::CONFLICT, reason),
        Err(Failure::Forbidden) => error(&headers, StatusCode::FORBIDDEN, "invalid_token"),
        Err(_) => error(&headers, StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    }
}
async fn initialize(app: &App, body: Setup) -> Result<Value, Failure> {
    let mut cache = app
        .redis
        .get_or_try_init(|| app.cache.get_connection_manager())
        .await
        .map_err(|_| Failure::Unavailable)?
        .clone();
    let owner = token::<16>()?;
    let acquired: Option<String> = redis::cmd("SET")
        .arg(LOCK)
        .arg(&owner)
        .arg("NX")
        .arg("EX")
        .arg(30)
        .query_async(&mut cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    if acquired.is_none() {
        return Err(Failure::Conflict("setup_in_progress"));
    }
    let result = run(app, &mut cache, &owner, body).await;
    let _: redis::RedisResult<i64> = redis::cmd("EVAL")
        .arg(recovery::CONSUME)
        .arg(1)
        .arg(LOCK)
        .arg(owner)
        .query_async(&mut cache)
        .await;
    result
}
async fn run(
    app: &App,
    cache: &mut ConnectionManager,
    owner: &str,
    body: Setup,
) -> Result<Value, Failure> {
    const INSTALLED: &str = "SELECT EXISTS(SELECT FROM staff WHERE role='owner')";
    if sqlx::query_scalar::<_, bool>(INSTALLED)
        .fetch_one(&app.db)
        .await?
    {
        return Err(Failure::Conflict("already_set_up"));
    }
    let stored: Option<String> = cache.get(KEY).await.map_err(|_| Failure::Unavailable)?;
    let supplied = digest(&body.token);
    if !stored.is_some_and(|v| bool::from(v.as_bytes().ct_eq(supplied.as_bytes()))) {
        return Err(Failure::Forbidden);
    }
    let slot = SLOTS.try_acquire().map_err(|_| Failure::Unavailable)?;
    let hash = tokio::task::spawn_blocking(move || {
        let _guard = slot;
        hash_password(&body.password)
    })
    .await
    .map_err(|_| Failure::Unavailable)??;
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    // Serialize first-owner creation even if the Redis lease expires during hashing.
    sqlx::query("LOCK TABLE staff IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    if sqlx::query_scalar::<_, bool>(INSTALLED)
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(Failure::Conflict("already_set_up"));
    }
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM staff WHERE lower(username)=lower($1))",
    )
    .bind(&body.username)
    .fetch_one(&mut *tx)
    .await?
    {
        return Err(Failure::Conflict("username_taken"));
    }
    let shop:i64=sqlx::query_scalar("INSERT INTO shops(title,currency,default_locale,status,created_at,updated_at) VALUES($1,'IRT','fa','active',now(),now()) RETURNING id").bind(body.shop_title.trim()).fetch_one(&mut *tx).await?;
    sqlx::query("INSERT INTO ledger_accounts(shop_id,kind,code,balance,allow_negative,created_at) SELECT $1,split_part(code,':',1),code,0,true,now() FROM unnest(ARRAY['revenue','promotions','adjustments','refunds','bank','commissions','gateway:card','gateway:zarinpal','gateway:stars','gateway:admin']) AS a(code)").bind(shop).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO shop_settings(shop_id,key,value) VALUES($1,'start_reaction',$2)")
        .bind(shop)
        .bind(json!("🔥"))
        .execute(&mut *tx)
        .await?;
    let staff:i64=sqlx::query_scalar("INSERT INTO staff(shop_id,role,username,password_hash,display_name,telegram_id,is_active,session_version,created_at) VALUES($1,'owner',$2,$3,$2,$4,true,1,now()) RETURNING id").bind(shop).bind(body.username).bind(hash).bind(body.telegram_id).fetch_one(&mut *tx).await?;
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,action,entity,entity_id,ip,created_at) VALUES($1,'system','setup.completed','shop',$1,$2,now())").bind(shop).bind(PEER).execute(&mut *tx).await?;
    let (holder, valid): (Option<String>, Option<String>) = redis::cmd("MGET")
        .arg(LOCK)
        .arg(KEY)
        .query_async(cache)
        .await
        .map_err(|_| Failure::Unavailable)?;
    if holder.as_deref() != Some(owner) || valid != Some(supplied.clone()) {
        return Err(Failure::Forbidden);
    }
    tx.commit().await?;
    let _: redis::RedisResult<i64> = redis::cmd("EVAL")
        .arg(recovery::CONSUME)
        .arg(1)
        .arg(KEY)
        .arg(supplied)
        .query_async(cache)
        .await;
    Ok(json!({"shop_id":shop,"owner_id":staff}))
}

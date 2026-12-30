//! Preserve the exact Redis record and its TTL on shop switches. A stale
//! request must never recreate a signed-out session or overwrite a second switch.
use super::{Action, App, Failure, Session, identity, invalid, response};
use axum::{
    Json, Router,
    extract::{State, rejection::JsonRejection},
    http::HeaderMap,
    response::Response,
    routing::{delete, post},
};
use redis::{AsyncCommands, aio::ConnectionManager};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub enum Change {
    Switch(Option<i64>),
    RevokeOthers,
}
pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/auth/switch-shop", post(enter))
        .route("/api/auth/exit-shop", post(exit))
        .route("/api/auth/sessions/others", delete(revoke))
}
async fn enter(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return invalid(&headers, &[]);
    };
    let Some(id) = body["shop_id"].as_i64().filter(|id| *id > 0) else {
        return invalid(&headers, &["shop_id"]);
    };
    response(&app, &headers, Action::Manage(Change::Switch(Some(id)))).await
}
async fn exit(State(app): State<App>, headers: HeaderMap) -> Response {
    response(&app, &headers, Action::Manage(Change::Switch(None))).await
}
async fn revoke(State(app): State<App>, headers: HeaderMap) -> Response {
    response(&app, &headers, Action::Manage(Change::RevokeOthers)).await
}
fn cache_error(_: redis::RedisError) -> Failure {
    Failure::Unavailable
}
pub(super) async fn destroy_others(
    cache: &mut ConnectionManager,
    data: &Session,
    current: &str,
    raw: &str,
) -> Result<i64, Failure> {
    let index = format!("staff_sessions:{}", data.staff_id);
    let mut keys: Vec<String> = cache.smembers(&index).await.map_err(cache_error)?;
    keys.retain(|k| k != current && super::valid_key(k));
    let mut removed = 0;
    for batch in keys.chunks(128) {
        let rows: Vec<Option<String>> = redis::cmd("MGET")
            .arg(batch)
            .query_async(cache)
            .await
            .map_err(cache_error)?;
        let mut cmd = redis::cmd("EVAL");
        cmd.arg(include_str!("revoke.lua"))
            .arg(2 + batch.len())
            .arg(current)
            .arg(&index)
            .arg(batch)
            .arg(raw);
        for row in rows {
            let owned = row
                .as_deref()
                .and_then(|s| serde_json::from_str::<Session>(s).ok())
                .is_some_and(|s| s.staff_id == data.staff_id);
            cmd.arg(if owned {
                row.unwrap_or_default()
            } else {
                String::new()
            });
        }
        let count: i64 = cmd.query_async(cache).await.map_err(cache_error)?;
        if count < 0 {
            return Err(Failure::Revoked);
        }
        removed += count;
    }
    Ok(removed)
}
pub(super) async fn apply(
    app: &App,
    cache: &mut ConnectionManager,
    current: &str,
    raw: &str,
    mut data: Session,
    change: Change,
) -> Result<Value, Failure> {
    let home = data.shop_id;
    let staff = data.staff_id;
    let previous = data.acting_shop_id;
    if let Change::Switch(target) = change {
        data.acting_shop_id = target
    }
    let profile = identity(app, data.clone(), Action::Profile).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    let (result, shop, action, entity, id, after) = match change {
        Change::Switch(target) => {
            if let Some(id) = target {
                if profile["role"] == "reseller"
                    || !profile["permissions"]
                        .as_array()
                        .is_some_and(|v| v.iter().any(|p| p == "resellers.manage"))
                {
                    return Err(Failure::Forbidden);
                }
                if profile["acting_shop"]["id"] != id {
                    return Err(Failure::ChildNotFound);
                }
            }
            if previous == target {
                return Ok(profile);
            }
            let stored = serde_json::to_string(&data).map_err(|_| Failure::Unavailable)?;
            let changed:i64=redis::cmd("EVAL").arg("if redis.call('GET',KEYS[1])~=ARGV[1] then return 0 end redis.call('SET',KEYS[1],ARGV[2],'KEEPTTL') return 1")
                .arg(1).arg(current).arg(raw).arg(&stored).query_async(cache).await.map_err(cache_error)?;
            if changed != 1 {
                return Err(Failure::Revoked);
            }
            let after=target.map(|_|json!({"child_bot":profile["acting_shop"]["bot_username"],"title":profile["acting_shop"]["title"]}));
            (
                profile,
                home,
                if target.is_some() {
                    "shop.switch_enter"
                } else {
                    "shop.switch_exit"
                },
                "shop",
                target.or(previous),
                after,
            )
        }
        Change::RevokeOthers => {
            let removed = destroy_others(cache, &data, current, raw).await?;
            let shop = profile["shop_id"].as_i64().ok_or(Failure::Unavailable)?;
            let output = json!({"revoked":removed});
            (
                output.clone(),
                shop,
                "auth.sessions_revoked",
                "staff",
                Some(staff),
                Some(output),
            )
        }
    };
    sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,after,ip,created_at)
        VALUES ($1,'staff',$2,$3,$4,$5,$6,'127.0.0.1',now())")
        .bind(shop).bind(staff).bind(action).bind(entity).bind(id).bind(after).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(result)
}

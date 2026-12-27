//! Mutations are only registered on an explicitly enabled development listener.
use super::{
    App,
    sessions::{self, Action, Failure},
};
use axum::{
    Json, Router,
    extract::{Path, State, rejection::JsonRejection},
    http::HeaderMap,
    response::Response,
    routing::post,
};
use pauru_server::queue;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/admin/jobs/{id}/retry", post(retry))
        .route("/api/admin/jobs/{id}/cancel", post(cancel))
        .route("/api/admin/jobs/retry-dead", post(retry_dead))
        .route("/api/admin/jobs/clear-dead", post(clear_dead))
}

#[derive(Clone, Copy)]
pub enum Change<'a> {
    Retry(i64),
    Cancel(i64),
    RetryDead(Option<&'a str>),
    ClearDead(Option<&'a str>),
}
#[derive(Deserialize)]
struct Body {
    queue: Option<String>,
}
type Input = Result<Json<Body>, JsonRejection>;

async fn retry(State(app): State<App>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    sessions::response(&app, &headers, Action::Change(Change::Retry(id))).await
}
async fn cancel(State(app): State<App>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    sessions::response(&app, &headers, Action::Change(Change::Cancel(id))).await
}
async fn retry_dead(State(app): State<App>, headers: HeaderMap, body: Input) -> Response {
    let Ok(Json(b)) = body else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(
        &app,
        &headers,
        Action::Change(Change::RetryDead(b.queue.as_deref())),
    )
    .await
}
async fn clear_dead(State(app): State<App>, headers: HeaderMap, body: Input) -> Response {
    let Ok(Json(b)) = body else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(
        &app,
        &headers,
        Action::Change(Change::ClearDead(b.queue.as_deref())),
    )
    .await
}

impl Change<'_> {
    pub async fn apply(
        self,
        db: &mut PgConnection,
        staff: i64,
        shop: i64,
    ) -> Result<Value, Failure> {
        let (action, id, after, reply) = match self {
            Self::Retry(id) | Self::Cancel(id) => {
                // Lock the shop-owned row before handing its ID to the queue.
                sqlx::query("SELECT id FROM jobs WHERE shop_id=$1 AND id=$2 FOR UPDATE")
                    .bind(shop)
                    .bind(id)
                    .fetch_optional(&mut *db)
                    .await?
                    .ok_or(Failure::NotFound)?;
                let action = if matches!(self, Self::Retry(_)) {
                    if !queue::retry_dead(db, id).await? {
                        return Err(Failure::Conflict("not_retryable"));
                    }
                    "job.retry"
                } else {
                    if !queue::cancel(db, id).await? {
                        return Err(Failure::Conflict("not_cancelable"));
                    }
                    "job.cancel"
                };
                (action, Some(id), None, json!({"ok":true}))
            }
            Self::ClearDead(name) | Self::RetryDead(name) => {
                if name.is_some_and(|s| s.chars().count() > 32 || s.contains('\0')) {
                    return Err(Failure::Invalid(vec!["queue"]));
                }
                let filter = name.filter(|s| !s.is_empty());
                let (action, count, field) = if matches!(self, Self::ClearDead(_)) {
                    (
                        "job.clear_dead",
                        queue::clear_dead(db, shop, filter).await?,
                        "cleared",
                    )
                } else {
                    let count=sqlx::query("WITH targets AS (
 SELECT id FROM jobs WHERE shop_id=$1 AND status='dead' AND ($2::text IS NULL OR queue=$2)
 ORDER BY id LIMIT 5000 FOR UPDATE)
 UPDATE jobs j SET status='queued',run_at=statement_timestamp(),updated_at=statement_timestamp(),attempts=0,finished_at=NULL
 FROM targets WHERE j.id=targets.id AND j.shop_id=$1 AND j.status='dead'")
 .bind(shop).bind(filter).execute(&mut *db).await?.rows_affected();
                    ("job.retry_dead", count, "retried")
                };
                (
                    action,
                    None,
                    Some(json!({"queue":name,"count":count})),
                    json!({(field):count}),
                )
            }
        };
        // The listener binds exclusively to IPv4 loopback. Do not trust forwarded IPs.
        sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,after,ip,created_at)
 VALUES($1,'staff',$2,$3,'job',$4,$5,'127.0.0.1',now())")
 .bind(shop).bind(staff).bind(action).bind(id).bind(after).execute(db).await?;
        Ok(reply)
    }
}

//! Per-staff inbox. Only the dismissal table is writable here.
use super::{
    App,
    sessions::{self, Action, Failure},
    tickets::LABEL,
    timestamps,
};
use axum::{
    Json, Router,
    extract::{State, rejection::JsonRejection},
    http::HeaderMap,
    response::Response,
    routing::{get, post},
};
use serde_json::{Value, json};
use sqlx::PgConnection;

#[derive(Clone, Copy)]
pub enum Request {
    Read,
    Reset,
    Dismiss(&'static str, i64),
}
impl Request {
    pub fn writes(self) -> bool {
        !matches!(self, Self::Read)
    }
}
const TYPES: [(&str, &str); 6] = [
    ("payment", "payments.review"),
    ("ticket", "tickets.reply"),
    ("order", "orders.read"),
    ("job", "settings.read"),
    ("application", "resellers.manage"),
    ("cancellation", "services.read"),
];
pub fn routes() -> Router<App> {
    let router = Router::new().route("/api/admin/inbox", get(list));
    if std::env::var("PAURU_RUST_INBOX_WRITES").as_deref() == Ok("1") {
        router
            .route("/api/admin/inbox/dismiss", post(dismiss))
            .route("/api/admin/inbox/reset", post(reset))
    } else {
        router
    }
}
async fn list(State(app): State<App>, headers: HeaderMap) -> Response {
    sessions::response(&app, &headers, Action::Inbox(Request::Read)).await
}
async fn reset(State(app): State<App>, headers: HeaderMap) -> Response {
    sessions::response(&app, &headers, Action::Inbox(Request::Reset)).await
}
async fn dismiss(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return sessions::invalid(&headers, &[]);
    };
    let Some(&(kind, _)) = TYPES.iter().find(|(kind, _)| body["type"] == *kind) else {
        return sessions::invalid(&headers, &["type"]);
    };
    let Some(id) = body["id"]
        .as_i64()
        .or_else(|| body["id"].as_str()?.parse().ok())
    else {
        return sessions::invalid(&headers, &["id"]);
    };
    sessions::response(&app, &headers, Action::Inbox(Request::Dismiss(kind, id))).await
}
pub async fn execute(
    db: &mut PgConnection,
    shop: i64,
    staff: i64,
    grants: &[&str],
    request: Request,
) -> Result<Value, Failure> {
    match request {
        Request::Read => {
            let query = include_str!("inbox.sql").replace("{customer}", LABEL);
            let visible: Vec<&str> = TYPES
                .iter()
                .filter(|(_, p)| grants.contains(p))
                .map(|(k, _)| *k)
                .collect();
            let items: Value = sqlx::query_scalar(&query)
                .bind(shop)
                .bind(staff)
                .bind(visible)
                .fetch_one(db)
                .await?;
            Ok(timestamps::normalize(json!({"items":items})))
        }
        Request::Dismiss(kind, id) => {
            if !TYPES.iter().any(|(k, p)| *k == kind && grants.contains(p)) {
                return Err(Failure::Forbidden);
            }
            sqlx::query(
                "INSERT INTO inbox_dismissals(staff_id,item_type,item_id,created_at)
                VALUES($1,$2,$3,now()) ON CONFLICT(staff_id,item_type,item_id) DO NOTHING",
            )
            .bind(staff)
            .bind(kind)
            .bind(id)
            .execute(db)
            .await?;
            Ok(json!({"ok":true}))
        }
        Request::Reset => {
            let n = sqlx::query("DELETE FROM inbox_dismissals WHERE staff_id=$1")
                .bind(staff)
                .execute(db)
                .await?
                .rows_affected();
            Ok(json!({"restored":n}))
        }
    }
}

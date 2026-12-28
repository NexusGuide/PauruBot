//! Staff edits run in the session transaction, including audit and response readback.
use super::{Action, App, Failure, Request, load, sessions, timestamps};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::JsonRejection},
    http::HeaderMap,
    response::Response,
    routing::put,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/admin/services/{service_id}/note", put(note))
        .route("/api/admin/services/{service_id}/keep", put(keep))
        .route("/api/admin/panel-accounts/{row_id}/note", put(account_note))
        .layer(DefaultBodyLimit::max(32768))
}
#[derive(Deserialize)]
struct Note {
    note: Option<String>,
}
#[derive(Clone, Copy, Deserialize, Default)]
#[serde(default)]
struct Keep {
    days: i32,
    forever: bool,
    extend: bool,
}
#[derive(Clone, Copy)]
enum Change<'a> {
    Note(Option<&'a str>),
    Keep(Keep),
    Account(Option<&'a str>),
}
#[derive(Clone, Copy)]
pub struct Edit<'a> {
    id: i64,
    change: Change<'a>,
    correlation: Option<&'a str>,
}
async fn submit(app: &App, h: &HeaderMap, id: i64, change: Change<'_>) -> Response {
    let edit = Edit {
        id,
        change,
        correlation: sessions::request_id(h),
    };
    sessions::response(app, h, Action::Services(Request::Edit(edit))).await
}
async fn set_note(
    app: &App,
    h: &HeaderMap,
    id: i64,
    body: Result<Json<Note>, JsonRejection>,
    account: bool,
) -> Response {
    let Ok(Json(body)) = body else {
        return sessions::invalid(h, &["note"]);
    };
    let raw = body.note.as_deref().unwrap_or_default();
    let limit = if account { 2000 } else { 255 };
    if raw.chars().count() > limit || raw.contains('\0') {
        return sessions::invalid(h, &["note"]);
    }
    let value = Some(raw.trim()).filter(|s| !s.is_empty());
    submit(
        app,
        h,
        id,
        if account {
            Change::Account(value)
        } else {
            Change::Note(value)
        },
    )
    .await
}
async fn note(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<i64>,
    body: Result<Json<Note>, JsonRejection>,
) -> Response {
    set_note(&app, &h, id, body, false).await
}
async fn account_note(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<i64>,
    body: Result<Json<Note>, JsonRejection>,
) -> Response {
    set_note(&app, &h, id, body, true).await
}
async fn keep(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<i64>,
    body: Result<Json<Keep>, JsonRejection>,
) -> Response {
    let Ok(Json(k)) = body else {
        return sessions::invalid(&h, &[]);
    };
    if !(0..=3650).contains(&k.days) || (k.extend && k.days == 0) || (k.days > 0 && k.forever) {
        return sessions::invalid(&h, &["days"]);
    }
    submit(&app, &h, id, Change::Keep(k)).await
}
impl Edit<'_> {
    pub fn permission(self) -> &'static str {
        if matches!(self.change, Change::Account(_)) {
            "resellers.manage"
        } else {
            "services.write"
        }
    }
    pub async fn apply(
        self,
        db: &mut PgConnection,
        shop: i64,
        profile: Option<i64>,
        staff: i64,
    ) -> Result<Value, Failure> {
        let id = self.id;
        if let Change::Account(note) = self.change {
            if profile.is_some() {
                return Err(Failure::Forbidden);
            }
            let updated = sqlx::query(
                "UPDATE panel_accounts SET note=$3,updated_at=now() WHERE shop_id=$1 AND id=$2",
            )
            .bind(shop)
            .bind(id)
            .bind(note)
            .execute(&mut *db)
            .await?;
            if updated.rows_affected() != 1 {
                return Err(Failure::NotFound);
            }
            sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,ip,created_at,correlation_id)
 VALUES($1,'staff',$2,'panel_account.note','panel_account',$3,'127.0.0.1',now(),$4)")
 .bind(shop).bind(staff).bind(id).bind(self.correlation).execute(&mut *db).await?;
            let sql = include_str!("../panel_accounts.sql").replace("{customer}", super::LABEL);
            let mut rows: Value = sqlx::query_scalar(&sql)
                .bind(shop)
                .bind(None::<i64>)
                .bind(None::<&str>)
                .bind(None::<&str>)
                .bind(None::<i64>)
                .bind(1_i64)
                .bind(0_i64)
                .bind(id)
                .fetch_one(db)
                .await?;
            let mut item = rows
                .as_array_mut()
                .and_then(Vec::pop)
                .ok_or(Failure::NotFound)?;
            timestamps::row(&mut item);
            return Ok(json!({"item":item}));
        }
        // Scope is checked inside the same repeatable-read snapshot as the update.
        let before = load(db, shop, profile, id).await?;
        let (action, fields): (&str, &[&str]) = match self.change {
            Change::Note(note) => {
                sqlx::query(
                    "UPDATE services SET staff_note=$3,updated_at=now() WHERE shop_id=$1 AND id=$2",
                )
                .bind(shop)
                .bind(id)
                .bind(note)
                .execute(&mut *db)
                .await?;
                ("service.note", &["staff_note"])
            }
            Change::Keep(k) => {
                let update=sqlx::query("UPDATE services SET cleanup_exempt=$3,cleanup_warned_at=NULL,updated_at=now(),
 keep_until=CASE WHEN $4::int>0 THEN (CASE WHEN $5 THEN keep_until ELSE statement_timestamp() END)+make_interval(days=>$4) END
 WHERE shop_id=$1 AND id=$2 AND (NOT $5::boolean OR (NOT cleanup_exempt AND keep_until>statement_timestamp()))")
 .bind(shop).bind(id).bind(k.forever).bind(k.days).bind(k.extend).execute(&mut *db).await?;
                if update.rows_affected() == 0 {
                    return Err(Failure::Conflict("keep_not_temporary"));
                }
                ("service.keep", &["keep_until", "cleanup_exempt"])
            }
            Change::Account(_) => unreachable!(),
        };
        let mut after = load(db, shop, profile, id).await?;
        let (mut old, mut new) = (json!({}), json!({}));
        for &field in fields {
            if before["service"][field] != after["service"][field] {
                old[field] = before["service"][field].clone();
                new[field] = after["service"][field].clone();
            }
        }
        sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,before,after,ip,created_at,correlation_id)
 VALUES($1,'staff',$2,$3,'service',$4,$5,$6,'127.0.0.1',now(),$7)")
 .bind(shop).bind(staff).bind(action).bind(id).bind(old).bind(new).bind(self.correlation).execute(db).await?;
        after
            .as_object_mut()
            .ok_or(Failure::Unavailable)?
            .remove("renew_link");
        Ok(after)
    }
}

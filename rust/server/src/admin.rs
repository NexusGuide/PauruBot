//! Read-only administration endpoints. Authorize and read within one DB snapshot.
use super::{
    App,
    sessions::{self, Action, Failure},
};
use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;

#[derive(Deserialize, Default)]
pub struct Filters {
    limit: Option<i64>,
    offset: Option<i64>,
    status: Option<String>,
    action: Option<String>,
    entity: Option<String>,
    entity_id: Option<i64>,
    actor_id: Option<i64>,
}

#[derive(Clone, Copy)]
pub enum Report<'a> {
    Audit(&'a Filters),
    Export(&'a Filters),
    Jobs(&'a Filters),
}
pub async fn audit(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Filters>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Ok(Query(filter)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Report(Report::Audit(&filter))).await
}
pub async fn jobs(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Filters>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Ok(Query(filter)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Report(Report::Jobs(&filter))).await
}

const STATES: [&str; 8] = [
    "draft", "queued", "running", "done", "failed", "dead", "canceled", "paused",
];
impl Report<'_> {
    pub async fn fetch(
        self,
        db: &mut PgConnection,
        shop: i64,
        grants: &[&str],
    ) -> Result<Value, Failure> {
        let (permission, f) = match self {
            Self::Audit(f) | Self::Export(f) => ("audit.read", f),
            Self::Jobs(f) => ("settings.write", f),
        };
        if !grants.contains(&permission) {
            return Err(Failure::Forbidden);
        }
        let limit = f.limit.unwrap_or(25);
        let offset = f.offset.unwrap_or(0);
        let mut errors = Vec::new();
        if !(1..=200).contains(&limit) {
            errors.push("limit")
        }
        if offset < 0 {
            errors.push("offset")
        }
        if !matches!(self, Self::Jobs(_)) {
            if f.action.as_ref().is_some_and(|s| s.chars().count() > 64) {
                errors.push("action")
            }
            if f.entity.as_ref().is_some_and(|s| s.chars().count() > 32) {
                errors.push("entity")
            }
        }
        if !errors.is_empty() {
            return Err(Failure::Invalid(errors));
        }
        match self {
            Self::Audit(_) | Self::Export(_) => {
                let condition=" FROM audit_log WHERE shop_id=$1 AND ($2::text IS NULL OR starts_with(action,$2))
 AND ($3::text IS NULL OR entity=$3) AND ($4::bigint IS NULL OR entity_id=$4)
 AND ($5::bigint IS NULL OR (actor_type='staff' AND actor_id=$5))";
                if matches!(self, Self::Export(_)) {
                    let sql=format!("SELECT to_char(now(),'YYYYMMDD-HH24MI'),COALESCE(json_agg(page ORDER BY id DESC),'[]'::json)
                        FROM (SELECT id,actor_type,actor_id,action,entity,entity_id,before,after,ip,created_at
                        {condition} ORDER BY id DESC LIMIT 5000) page");
                    let (stamp, items) = sqlx::query_as::<_, (String, Value)>(&sql)
                        .bind(shop)
                        .bind(f.action.as_deref().filter(|s| !s.is_empty()))
                        .bind(f.entity.as_deref().filter(|s| !s.is_empty()))
                        .bind(f.entity_id)
                        .bind(f.actor_id)
                        .fetch_one(db)
                        .await?;
                    return Ok(json!({"stamp":stamp,"items":items}));
                }
                let query = format!(
                    "SELECT (SELECT count(*) {condition}),
 COALESCE((SELECT json_agg(page ORDER BY id DESC) FROM (
 SELECT id,actor_type,actor_id,action,entity,entity_id,before,after,ip,created_at
 {condition} ORDER BY id DESC LIMIT $6 OFFSET $7) page),'[]'::json)"
                );
                let (total, items) = sqlx::query_as::<_, (i64, Value)>(&query)
                    .bind(shop)
                    .bind(f.action.as_deref().filter(|s| !s.is_empty()))
                    .bind(f.entity.as_deref().filter(|s| !s.is_empty()))
                    .bind(f.entity_id)
                    .bind(f.actor_id)
                    .bind(limit)
                    .bind(offset)
                    .fetch_one(db)
                    .await?;
                Ok(json!({"items":items,"total":total}))
            }
            Self::Jobs(_) => {
                if f.status.as_deref().is_some_and(|s| !STATES.contains(&s)) {
                    return Err(Failure::Invalid(vec!["status"]));
                }
                let mut counts = serde_json::Map::new();
                for state in STATES {
                    counts.insert(state.into(), json!(0));
                }
                let mut total = 0i64;
                for (status, n) in sqlx::query_as::<_, (String, i64)>(
                    "SELECT status,count(*) FROM jobs WHERE shop_id=$1 GROUP BY status",
                )
                .bind(shop)
                .fetch_all(&mut *db)
                .await?
                {
                    if f.status.as_ref().is_none_or(|s| s == &status) {
                        total += n;
                    }
                    if counts.contains_key(&status) {
                        counts.insert(status, json!(n));
                    }
                }
                let items:Value=sqlx::query_scalar("SELECT COALESCE(json_agg(page ORDER BY id DESC),'[]'::json) FROM (
 SELECT id,queue,kind,status,attempts,max_attempts,run_at,last_error,created_at,finished_at FROM jobs
 WHERE shop_id=$1 AND ($2::text IS NULL OR status=$2) ORDER BY id DESC LIMIT $3 OFFSET $4) page")
 .bind(shop).bind(f.status.as_deref()).bind(limit).bind(offset).fetch_one(db).await?;
                Ok(json!({"items":items,"total":total,"counts":counts}))
            }
        }
    }
}

pub async fn export(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Filters>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Ok(Query(filter)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Report(Report::Export(&filter))).await
}

pub(crate) fn csv_field(out: &mut String, value: &Value) {
    let text = match value {
        Value::Null => return,
        Value::String(s) => std::borrow::Cow::Borrowed(s.as_str()),
        other => std::borrow::Cow::Owned(other.to_string()),
    };
    let quote = text.contains([',', '"', '\r', '\n']);
    if quote {
        out.push('"')
    }
    if text.starts_with(['\t', '\r']) || text.trim_start().starts_with(['=', '+', '-', '@']) {
        out.push('\'')
    }
    for c in text.chars() {
        if c == '"' {
            out.push('"')
        }
        out.push(c)
    }
    if quote {
        out.push('"')
    }
}

pub fn download(body: Value) -> Response {
    use axum::{http::header, response::IntoResponse};
    const FIELDS: [&str; 10] = [
        "id",
        "created_at",
        "actor_type",
        "actor_id",
        "action",
        "entity",
        "entity_id",
        "ip",
        "before",
        "after",
    ];
    let mut output = String::from("\u{feff}");
    output.push_str(&FIELDS.join(","));
    output.push_str("\r\n");
    if let Some(rows) = body["items"].as_array() {
        for row in rows {
            for (i, key) in FIELDS.iter().enumerate() {
                if i > 0 {
                    output.push(',')
                }
                csv_field(&mut output, &row[key]);
            }
            output.push_str("\r\n");
        }
    }
    let stamp = body["stamp"].as_str().unwrap_or("export");
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"audit-{stamp}.csv\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        output,
    )
        .into_response()
}

#[test]
fn safe_fields() {
    for (raw, expected) in [
        ("=2", "'=2"),
        (" +3", "' +3"),
        ("متن", "متن"),
        ("a,\"b", "\"a,\"\"b\""),
        ("\t1", "'\t1"),
    ] {
        let mut out = String::new();
        csv_field(&mut out, &json!(raw));
        assert_eq!(out, expected)
    }
}

//! Browser help desk reads. Scope is derived from the authenticated staff record.
use super::{
    App,
    sessions::{self, Action, Failure},
};
use axum::{
    Router,
    extract::{Path, Query, State, rejection::QueryRejection},
    http::HeaderMap,
    response::Response,
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;

pub fn routes() -> Router<App> {
    Router::new()
        .route(
            "/api/admin/tickets/{ticket_id}/messages/{message_id}/attachment",
            get(attachment),
        )
        .route("/api/admin/tickets", get(list))
        .route("/api/admin/tickets/stats", get(stats))
        .route("/api/admin/tickets/{id}", get(detail))
}

#[derive(Clone, Copy)]
pub enum Request<'a> {
    List(&'a Filters),
    Stats,
    Detail(i64),
    Attachment(i64, i64),
}
#[derive(Deserialize, Default)]
pub struct Filters {
    limit: Option<i64>,
    offset: Option<i64>,
    status: Option<String>,
    department_id: Option<i64>,
    priority: Option<String>,
    assigned: Option<String>,
    assigned_staff_id: Option<i64>,
    awaiting: Option<String>,
}
async fn list(
    State(app): State<App>,
    headers: HeaderMap,
    q: Result<Query<Filters>, QueryRejection>,
) -> Response {
    let Ok(Query(f)) = q else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Tickets(Request::List(&f))).await
}
async fn attachment(
    State(app): State<App>,
    headers: HeaderMap,
    Path((ticket, message)): Path<(i64, i64)>,
) -> Response {
    sessions::response(
        &app,
        &headers,
        Action::Tickets(Request::Attachment(ticket, message)),
    )
    .await
}
async fn detail(State(app): State<App>, headers: HeaderMap, Path(id): Path<i64>) -> Response {
    sessions::response(&app, &headers, Action::Tickets(Request::Detail(id))).await
}
async fn stats(State(app): State<App>, headers: HeaderMap) -> Response {
    sessions::response(&app, &headers, Action::Tickets(Request::Stats)).await
}

pub(super) const WAIT: &str = "(t.status<>'closed' AND t.last_customer_at IS NOT NULL AND (t.last_staff_at IS NULL OR t.last_staff_at<t.last_customer_at))";
pub(super) const COLUMNS:&str="t.id,t.subject,t.status,t.source,t.customer_id,t.department_id,t.priority,t.is_complaint,
 t.assigned_staff_id,t.last_customer_at,t.last_staff_at,t.created_at,t.updated_at,t.service_context,t.service_id";
pub(super) const LABEL:&str="CASE WHEN c.id IS NULL THEN NULL WHEN coalesce(c.username,'')<>'' THEN '@'||c.username
 ELSE coalesce(nullif(btrim(c.first_name),'')||' · ','')||CASE WHEN c.telegram_id>0 THEN c.telegram_id::text ELSE '#'||c.id END END";
const SCOPE: &str = "t.shop_id=$1 AND ($2::bigint IS NULL OR t.customer_id=$2)";
impl Request<'_> {
    pub async fn fetch(
        self,
        db: &mut PgConnection,
        shop: i64,
        staff: i64,
        owner: Option<i64>,
    ) -> Result<Value, Failure> {
        match self {
            Self::Attachment(_, _) => Ok(json!({"shop":shop,"owner":owner})),
            Self::List(f) => {
                let limit = f.limit.unwrap_or(25);
                let offset = f.offset.unwrap_or(0);
                let mut errors = Vec::new();
                if !(1..=200).contains(&limit) {
                    errors.push("limit")
                }
                if offset < 0 {
                    errors.push("offset")
                }
                if !matches!(
                    f.priority.as_deref(),
                    None | Some("low" | "normal" | "high" | "urgent")
                ) {
                    errors.push("priority")
                }
                if !matches!(
                    f.status.as_deref(),
                    None | Some("open" | "answered" | "closed")
                ) {
                    errors.push("status")
                }
                if !errors.is_empty() {
                    return Err(Failure::Invalid(errors));
                }
                let (unassigned, assigned) = match f.assigned.as_deref() {
                    Some("me") => (false, Some(staff)),
                    Some("none") => (true, None),
                    None => (false, f.assigned_staff_id),
                    _ => return Err(Failure::Invalid(vec!["assigned"])),
                };
                let wait = match f
                    .awaiting
                    .as_ref()
                    .map(|s| s.to_ascii_lowercase())
                    .as_deref()
                {
                    None => None,
                    Some("t" | "true" | "1" | "yes" | "y" | "on") => Some(true),
                    Some("f" | "false" | "0" | "no" | "n" | "off") => Some(false),
                    _ => return Err(Failure::Invalid(vec!["awaiting"])),
                };
                let filter = format!(
                    "{SCOPE} AND ($3::text IS NULL OR t.status=$3)
 AND ($4::bigint IS NULL OR ($4=0 AND t.department_id IS NULL) OR t.department_id=$4)
 AND ($5::text IS NULL OR t.priority=$5) AND (NOT $6::boolean OR t.assigned_staff_id IS NULL)
 AND ($7::bigint IS NULL OR t.assigned_staff_id=$7) AND ($8::boolean IS NULL OR {WAIT}=$8)"
                );
                let query=format!("SELECT (SELECT count(*) FROM tickets t WHERE {filter}),coalesce(json_agg(page ORDER BY updated_at DESC,id DESC),'[]'::json)
 FROM (SELECT {COLUMNS},{WAIT} AS awaiting,{LABEL} AS customer FROM tickets t LEFT JOIN customers c ON c.id=t.customer_id AND c.shop_id=t.shop_id
 WHERE {filter} ORDER BY t.updated_at DESC,t.id DESC LIMIT $9 OFFSET $10) page");
                let (total, items) = sqlx::query_as::<_, (i64, Value)>(&query)
                    .bind(shop)
                    .bind(owner)
                    .bind(&f.status)
                    .bind(f.department_id)
                    .bind(&f.priority)
                    .bind(unassigned)
                    .bind(assigned)
                    .bind(wait)
                    .bind(limit)
                    .bind(offset)
                    .fetch_one(db)
                    .await?;
                Ok(json!({"items":items,"total":total}))
            }
            Self::Detail(id) => {
                let sql=format!("SELECT row_to_json(page),{LABEL} FROM (SELECT {COLUMNS},{WAIT} AS awaiting FROM tickets t WHERE {SCOPE} AND t.id=$3) page
 LEFT JOIN customers c ON c.id=page.customer_id AND c.shop_id=$1");
                let (ticket, customer) = sqlx::query_as::<_, (Value, Option<String>)>(&sql)
                    .bind(shop)
                    .bind(owner)
                    .bind(id)
                    .fetch_optional(&mut *db)
                    .await?
                    .ok_or(Failure::NotFound)?;
                let messages:Value=sqlx::query_scalar("SELECT coalesce(json_agg(page ORDER BY id),'[]'::json) FROM (
 SELECT id,author_type,author_id,text,attachment_kind,is_internal,created_at,reaction,attachment_expired,
 (coalesce(attachment_file_id,'')<>'' OR coalesce(attachment_size,0)<>0) AS has_attachment
 FROM ticket_messages WHERE ticket_id=$1 AND ($2 OR NOT is_internal) ORDER BY id DESC LIMIT 200) page")
 .bind(id).bind(owner.is_none()).fetch_one(db).await?;
                Ok(json!({"ticket":ticket,"customer":customer,"messages":messages}))
            }
            Self::Stats => {
                let sql=format!("SELECT count(*) FILTER(WHERE status='open'), count(*) FILTER(WHERE status='answered'),
 count(*) FILTER(WHERE status='closed'),count(*) FILTER(WHERE {WAIT}) FROM tickets t WHERE {SCOPE}");
                let (open, answered, closed, awaiting) =
                    sqlx::query_as::<_, (i64, i64, i64, i64)>(&sql)
                        .bind(shop)
                        .bind(owner)
                        .fetch_one(&mut *db)
                        .await?;
                let sql=format!("SELECT greatest(0,extract(epoch FROM min(m.created_at)-t.created_at))::float8 / 60
 FROM tickets t JOIN ticket_messages m ON m.ticket_id=t.id WHERE {SCOPE} AND m.author_type='staff' AND NOT m.is_internal
 GROUP BY t.id,t.created_at ORDER BY t.id DESC LIMIT 500");
                let minutes: Vec<f64> = sqlx::query_scalar(&sql)
                    .bind(shop)
                    .bind(owner)
                    .fetch_all(&mut *db)
                    .await?;
                let sql=format!("SELECT count(*) FILTER(WHERE m.reaction='up'),count(*) FILTER(WHERE m.reaction='down')
 FROM tickets t JOIN ticket_messages m ON m.ticket_id=t.id WHERE {SCOPE} AND m.reaction IN ('up','down')");
                let (up, down) = sqlx::query_as::<_, (i64, i64)>(&sql)
                    .bind(shop)
                    .bind(owner)
                    .fetch_one(db)
                    .await?;
                let tenth = |v: f64| format!("{v:.1}").parse::<f64>().ok();
                let avg = if minutes.is_empty() {
                    None
                } else {
                    tenth(minutes.iter().sum::<f64>() / minutes.len() as f64)
                };
                let satisfaction = if up + down == 0 {
                    None
                } else {
                    tenth(up as f64 * 100. / (up + down) as f64)
                };
                Ok(
                    json!({"open":open,"answered":answered,"closed":closed,"awaiting":awaiting,"avg_first_reply_minutes":avg,"reactions_up":up,"reactions_down":down,"satisfaction_percent":satisfaction}),
                )
            }
        }
    }
}

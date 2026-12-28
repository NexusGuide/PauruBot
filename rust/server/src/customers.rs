//! Customer directory with page-local account, wallet and service summaries.
use super::{
    App,
    sessions::{self, Action, Failure},
    timestamps,
};
use axum::{
    Router,
    extract::{Query, State, rejection::QueryRejection},
    http::HeaderMap,
    response::Response,
    routing::get,
};
use serde_json::{Value, json};
use sqlx::PgConnection;
pub fn routes() -> Router<App> {
    Router::new().route("/api/admin/customers", get(list))
}
#[derive(serde::Deserialize)]
pub struct Filters {
    limit: Option<i64>,
    offset: Option<i64>,
    sort: Option<String>,
    q: Option<String>,
    banned: Option<String>,
    tag: Option<String>,
    risk: Option<String>,
    color: Option<String>,
    segment: Option<String>,
}
async fn list(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Filters>, QueryRejection>,
) -> Response {
    let Ok(Query(f)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Customers(&f)).await
}
fn number(q: &str) -> Option<i64> {
    if q.is_empty() {
        return None;
    }
    q.chars().try_fold(0i64, |acc, c| {
        let digit = match c {
            '۰'..='۹' => c as u32 - '۰' as u32,
            '٠'..='٩' => c as u32 - '٠' as u32,
            _ => c.to_digit(10)?,
        };
        acc.checked_mul(10)?.checked_add(i64::from(digit))
    })
}
impl Filters {
    pub async fn fetch(
        &self,
        db: &mut PgConnection,
        shop: i64,
        scoped: bool,
    ) -> Result<Value, Failure> {
        let limit = self.limit.unwrap_or(25);
        let offset = self.offset.unwrap_or(0);
        let mut errors = vec![];
        if !(1..=200).contains(&limit) {
            errors.push("limit")
        }
        if offset < 0 {
            errors.push("offset")
        }
        let banned = match self
            .banned
            .as_ref()
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            None => None,
            Some("1" | "true" | "on" | "yes" | "y" | "t") => Some(true),
            Some("0" | "false" | "off" | "no" | "n" | "f") => Some(false),
            _ => {
                errors.push("banned");
                None
            }
        };
        for (field, val, max) in [
            ("q", &self.q, 64),
            ("tag", &self.tag, 24),
            ("color", &self.color, 12),
        ] {
            if val.as_ref().is_some_and(|s| s.chars().count() > max) {
                errors.push(field)
            }
        }
        if !matches!(
            self.segment.as_deref(),
            None | Some("active" | "ending" | "buyers" | "none")
        ) {
            errors.push("segment")
        }
        if !matches!(
            self.risk.as_deref(),
            None | Some("none" | "low" | "medium" | "high")
        ) {
            errors.push("risk")
        }
        let sort = self.sort.as_deref().unwrap_or("-id");
        let col = sort.strip_prefix('-').unwrap_or(sort);
        if sort.len() > 32
            || col.is_empty()
            || !col.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        {
            errors.push("sort")
        }
        if !errors.is_empty() {
            return Err(Failure::Invalid(errors));
        }
        if scoped {
            return Ok(json!({"items":[],"total":0}));
        }
        if !matches!(col, "id" | "username" | "last_seen_at" | "created_at") {
            return Err(Failure::BadSort);
        }
        let dir = if sort.starts_with('-') { "DESC" } else { "ASC" };
        let sql = include_str!("customers.sql")
            .replace("{sort}", &format!("c.{col} {dir} NULLS LAST,c.id DESC"));
        let q = self
            .q
            .as_deref()
            .unwrap_or_default()
            .trim()
            .trim_start_matches('@');
        let pattern = (!q.is_empty()).then(|| {
            format!(
                "%{}%",
                q.replace('!', "!!").replace('%', "!%").replace('_', "!_")
            )
        });
        let value: Value = sqlx::query_scalar(&sql)
            .bind(shop)
            .bind(pattern)
            .bind(number(q))
            .bind(banned)
            .bind(self.tag.as_deref().filter(|s| !s.is_empty()))
            .bind(self.risk.as_deref())
            .bind(self.color.as_deref().filter(|s| !s.is_empty()))
            .bind(self.segment.as_deref())
            .bind(limit)
            .bind(offset)
            .fetch_one(db)
            .await?;
        Ok(timestamps::normalize(value))
    }
}
#[test]
fn numeric_search() {
    assert_eq!(number("۲٣4"), Some(234));
    assert_eq!(number(""), None);
    assert_eq!(number(&"9".repeat(64)), None);
}

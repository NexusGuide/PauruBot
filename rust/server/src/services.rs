//! Read-only service directory and free trial conversions.
use super::{
    App,
    sessions::{self, Action, Failure},
    tickets::LABEL,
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
    Router::new()
        .route("/api/admin/services", get(list))
        .route("/api/admin/trial-users", get(trials))
}
#[derive(serde::Deserialize)]
pub struct Filters {
    limit: Option<i64>,
    offset: Option<i64>,
    sort: Option<String>,
    q: Option<String>,
    status: Option<String>,
    retention: Option<String>,
    panel_id: Option<i64>,
    customer_id: Option<i64>,
    plan_id: Option<i64>,
}
#[derive(serde::Deserialize)]
pub struct Trials {
    filter: Option<String>,
    limit: Option<i64>,
}
#[derive(Clone, Copy)]
pub enum Request<'a> {
    List(&'a Filters),
    Trials(&'a Trials),
}
async fn list(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Filters>, QueryRejection>,
) -> Response {
    let Ok(Query(f)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Services(Request::List(&f))).await
}
async fn trials(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Trials>, QueryRejection>,
) -> Response {
    let Ok(Query(f)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Services(Request::Trials(&f))).await
}
impl Request<'_> {
    pub fn permission(self) -> &'static str {
        match self {
            Self::List(_) => "services.read",
            Self::Trials(_) => "customers.read",
        }
    }
    pub async fn fetch(
        self,
        db: &mut PgConnection,
        shop: i64,
        profile: Option<i64>,
    ) -> Result<Value, Failure> {
        match self {
            Self::List(f) => f.fetch(db, shop, profile).await,
            Self::Trials(_) if profile.is_some() => Err(Failure::Forbidden),
            Self::Trials(f) => {
                let limit = f.limit.unwrap_or(100);
                if !(1..=500).contains(&limit) {
                    return Err(Failure::Invalid(vec!["limit"]));
                }
                let buyer = match f.filter.as_deref() {
                    None | Some("all") => None,
                    Some("bought") => Some(true),
                    Some("not_bought") => Some(false),
                    _ => return Err(Failure::Invalid(vec!["filter"])),
                };
                let sql = include_str!("trials.sql").replace("{customer}", LABEL);
                let (total, bought, items) = sqlx::query_as::<_, (i64, i64, Value)>(&sql)
                    .bind(shop)
                    .bind(buyer)
                    .bind(limit)
                    .fetch_one(db)
                    .await?;
                let rate = if total == 0 {
                    0
                } else {
                    (100.0 * bought as f64 / total as f64).round_ties_even() as i64
                };
                Ok(timestamps::normalize(
                    json!({"summary":{"trials":total,"bought":bought,"rate":rate},"items":items}),
                ))
            }
        }
    }
}
// Match core.sub_links without persisting or logging a pasted bearer token.
fn token(text: &str) -> Option<&str> {
    if text.chars().any(char::is_whitespace) {
        return None;
    }
    let part = if let Some((scheme, rest)) = text.split_once("://") {
        if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
            return None;
        }
        let (host, path) = rest.split(['?', '#']).next()?.split_once('/')?;
        if host.is_empty() {
            return None;
        }
        path.trim_end_matches('/').rsplit('/').next()?
    } else if text.len() >= 33 {
        text
    } else {
        return None;
    };
    ((12..=200).contains(&part.len())
        && part
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-=.~".contains(&c)))
    .then_some(part)
}
impl Filters {
    async fn fetch(
        &self,
        db: &mut PgConnection,
        shop: i64,
        profile: Option<i64>,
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
        let raw = self.q.as_deref().unwrap_or_default();
        if raw.chars().count() > 512 {
            errors.push("q")
        }
        if !matches!(
            self.status.as_deref(),
            None | Some(
                "pending" | "active" | "on_hold" | "limited" | "expired" | "disabled" | "deleted"
            )
        ) {
            errors.push("status")
        }
        if !matches!(
            self.retention.as_deref(),
            None | Some("held" | "permanent" | "temporary" | "normal")
        ) {
            errors.push("retention")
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
        if !matches!(
            col,
            "id" | "expire_at" | "used_bytes" | "data_limit" | "created_at" | "status"
        ) {
            return Err(Failure::BadSort);
        }
        let dir = if sort.starts_with('-') { "DESC" } else { "ASC" };
        let sql = include_str!("services.sql")
            .replace("{sort}", &format!("s.{col} {dir} NULLS LAST,s.id DESC"))
            .replace("{customer}", LABEL);
        let q = raw.trim();
        let key = token(q);
        let pattern = (!q.is_empty() && key.is_none()).then(|| {
            format!(
                "%{}%",
                q.replace('!', "!!").replace('%', "!%").replace('_', "!_")
            )
        });
        let base = std::env::var("PUBLIC_URL").unwrap_or_default();
        let (total, items) = sqlx::query_as::<_, (i64, Value)>(&sql)
            .bind(shop)
            .bind(profile)
            .bind(self.status.as_deref())
            .bind(self.panel_id.filter(|n| *n != 0))
            .bind(self.customer_id.filter(|n| *n != 0))
            .bind(self.plan_id.filter(|n| *n != 0))
            .bind(self.retention.as_deref())
            .bind(pattern)
            .bind(key)
            .bind(limit)
            .bind(offset)
            .bind(base.trim_end_matches('/'))
            .fetch_one(db)
            .await?;
        Ok(timestamps::normalize(json!({"items":items,"total":total})))
    }
}
#[test]
fn link_tokens() {
    assert_eq!(
        token("https://shop.example/s/abc_12345678/?x=1"),
        Some("abc_12345678")
    );
    assert_eq!(token("abc_12345678"), None);
    assert_eq!(token("https:///s/abc_12345678"), None);
    assert_eq!(token("https://shop.example/a b/c12345678901"), None);
    assert_eq!(token("https://shop.example/?u=/abc_12345678"), None);
    assert!(token(&"a".repeat(33)).is_some());
    assert!(token(&"a".repeat(201)).is_none());
}

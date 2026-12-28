pub(super) fn number(q: &str) -> Option<i64> {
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
/// Parameter for ILIKE ... ESCAPE '!'. User input is always literal.
pub(super) fn contains(q: &str) -> Option<String> {
    (!q.is_empty()).then(|| {
        format!(
            "%{}%",
            q.replace('!', "!!").replace('%', "!%").replace('_', "!_")
        )
    })
}
#[test]
fn literal_search() {
    assert_eq!(contains(""), None);
    assert_eq!(contains("!%_").as_deref(), Some("%!!!%!_%"));
}
#[test]
fn numeric_search() {
    assert_eq!(number("۲٣4"), Some(234));
    assert_eq!(number(""), None);
    assert_eq!(number(&"9".repeat(64)), None);
}

use super::{
    App,
    sessions::{self, Action, Failure},
};
use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::Response,
};
use serde_json::{Value, json};
#[derive(serde::Deserialize)]
pub struct Term {
    q: Option<String>,
}
pub async fn get(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<Term>,
) -> Response {
    let Some(q) = query
        .q
        .filter(|s| (2..=64).contains(&s.chars().count()) && !s.contains('\0'))
    else {
        return sessions::invalid(&headers, &["q"]);
    };
    sessions::response(&app, &headers, Action::Search(q.trim())).await
}
pub async fn lookup(
    db: &mut sqlx::PgConnection,
    shop: i64,
    profile: Option<i64>,
    term: &str,
    grants: &[&str],
) -> Result<Value, Failure> {
    let Some(pattern) = contains(term) else {
        return Ok(json!({"items":[]}));
    };
    let sql = include_str!("search.sql").replace("{scope}", include_str!("service_scope.sql"));
    let items: Value = sqlx::query_scalar(&sql)
        .bind(shop)
        .bind(profile)
        .bind(pattern)
        .bind(grants.contains(&"services.read"))
        .bind(grants.contains(&"tickets.read"))
        .fetch_one(db)
        .await?;
    Ok(json!({"items":items}))
}

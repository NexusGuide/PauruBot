//! Read-only commerce projections. Page before loading optional plan and panel data.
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
        .route("/api/admin/orders", get(orders))
        .route("/api/admin/payments", get(payments))
        .route("/api/admin/payments/{payment_id}/receipt", get(receipt))
}
#[derive(serde::Deserialize)]
pub struct Filters {
    limit: Option<i64>,
    offset: Option<i64>,
    sort: Option<String>,
    id: Option<i64>,
    customer_id: Option<i64>,
    status: Option<String>,
    provider: Option<String>,
    group: Option<String>,
}
#[derive(Clone, Copy)]
pub enum Report<'a> {
    Orders(&'a Filters),
    Payments(&'a Filters),
}
async fn receipt(
    State(app): State<App>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Response {
    sessions::response(&app, &headers, Action::PaymentReceipt(id)).await
}
async fn orders(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Filters>, QueryRejection>,
) -> Response {
    let Ok(Query(f)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Commerce(Report::Orders(&f))).await
}
async fn payments(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Filters>, QueryRejection>,
) -> Response {
    let Ok(Query(f)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Commerce(Report::Payments(&f))).await
}
fn sorting(key: Option<&str>) -> Result<String, Failure> {
    let raw = key.unwrap_or("-id");
    let col = raw.strip_prefix('-').unwrap_or(raw);
    if raw.len() > 32 || col.is_empty() || !col.bytes().all(|c| c.is_ascii_lowercase() || c == b'_')
    {
        return Err(Failure::Invalid(vec!["sort"]));
    }
    if !matches!(col, "id" | "amount" | "status" | "created_at") {
        return Err(Failure::BadSort);
    }
    let dir = if raw.starts_with('-') { "DESC" } else { "ASC" };
    Ok(format!("o.{col} {dir} NULLS LAST, o.id DESC"))
}
impl Report<'_> {
    pub fn permission(self) -> &'static str {
        match self {
            Self::Orders(_) => "orders.read",
            Self::Payments(_) => "payments.read",
        }
    }
    pub async fn fetch(
        self,
        db: &mut PgConnection,
        shop: i64,
        profile: Option<i64>,
    ) -> Result<Value, Failure> {
        let (f, sql, allowed): (_, _, &[&str]) = match self {
            Self::Orders(f) => (
                f,
                include_str!("orders.sql"),
                &[
                    "pending",
                    "awaiting_payment",
                    "paid",
                    "provisioning",
                    "completed",
                    "failed",
                    "canceled",
                    "refunded",
                ],
            ),
            Self::Payments(f) => (
                f,
                include_str!("payments.sql"),
                &[
                    "created",
                    "pending",
                    "verifying",
                    "paid",
                    "failed",
                    "expired",
                    "refunded",
                    "disputed",
                    "voided",
                ],
            ),
        };
        let limit = f.limit.unwrap_or(25);
        let offset = f.offset.unwrap_or(0);
        let mut errors = vec![];
        if !(1..=200).contains(&limit) {
            errors.push("limit")
        }
        if offset < 0 {
            errors.push("offset")
        }
        if f.status.as_deref().is_some_and(|s| !allowed.contains(&s)) {
            errors.push("status")
        }
        let filter = match self {
            Self::Orders(_) => {
                if !matches!(f.group.as_deref(), None | Some("services" | "accounts")) {
                    errors.push("group")
                }
                f.group.as_deref()
            }
            Self::Payments(_) => f.provider.as_deref().filter(|s| !s.is_empty()),
        };
        if !errors.is_empty() {
            return Err(Failure::Invalid(errors));
        }
        let sql = sql
            .replace("{customer}", LABEL)
            .replace("{sort}", &sorting(f.sort.as_deref())?);
        let q = sqlx::query_as::<_, (i64, Value)>(&sql)
            .bind(shop)
            .bind(f.id)
            .bind(f.customer_id.filter(|v| *v != 0))
            .bind(f.status.as_deref())
            .bind(filter)
            .bind(limit)
            .bind(offset);
        let (total, mut items) = match self {
            Self::Orders(_) => q.bind(profile).fetch_one(db).await?,
            Self::Payments(_) => q.fetch_one(db).await?,
        };
        for row in items.as_array_mut().ok_or(Failure::Unavailable)? {
            match self {
                Self::Orders(_) => order_view(row),
                Self::Payments(_) => payment_view(row),
            }
        }
        Ok(timestamps::normalize(json!({"items":items,"total":total})))
    }
}
pub(super) async fn customer_orders(
    db: &mut PgConnection,
    shop: i64,
    id: i64,
    accounts: bool,
) -> Result<Value, Failure> {
    let filters = Filters {
        limit: Some(50),
        offset: None,
        sort: None,
        id: None,
        customer_id: Some(id),
        status: None,
        provider: None,
        group: accounts.then(|| "accounts".to_owned()),
    };
    let mut page = Report::Orders(&filters).fetch(db, shop, None).await?;
    for item in page["items"].as_array_mut().ok_or(Failure::Unavailable)? {
        if let Some(fields) = item.as_object_mut() {
            fields.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "id" | "kind"
                        | "status"
                        | "service_id"
                        | "amount"
                        | "created_at"
                        | "completed_at"
                        | "error"
                        | "plan"
                        | "account_id"
                        | "account_username"
                        | "service_username"
                        | "panel"
                        | "details"
                )
            });
        }
    }
    Ok(page)
}
fn positive(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0)
}
pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn order_view(row: &mut Value) {
    let Some(map) = row.as_object_mut() else {
        return;
    };
    let params = map.remove("spec").unwrap_or_default();
    let mut details = json!({});
    let mut add = |key: &str, v: &Value| {
        if let Some(n) = positive(v) {
            details[key] = json!(n)
        }
    };
    match row["kind"].as_str() {
        Some("account_renew") => {
            add("gb", &params["renew"]["gb"]);
            add("days", &params["renew"]["days"])
        }
        Some("account_gb" | "extra_volume") => add(
            "gb",
            if truthy(&params["gb"]) {
                &params["gb"]
            } else {
                &params["extra_gb"]
            },
        ),
        Some("account_days" | "extra_days") => add(
            "days",
            if truthy(&params["days"]) {
                &params["days"]
            } else {
                &params["extra_days"]
            },
        ),
        Some("account_users") => add("users", &params["users"]),
        _ => (),
    }
    row["details"] = details;
}
pub(crate) fn payment_view(row: &mut Value) {
    let Some(map) = row.as_object_mut() else {
        return;
    };
    let late = truthy(&map.remove("late_tx").unwrap_or_default());
    let disputed = truthy(&map.remove("disputed_tx").unwrap_or_default());
    let amount = positive(&map.remove("disputed_amount").unwrap_or_default());
    let flags = pauru_core::payments::review(
        row["status"].as_str().unwrap_or_default(),
        row["provider"].as_str().unwrap_or_default(),
        late,
        amount.filter(|_| disputed),
        row["failure_reason"] == "rial_order_mismatch",
        !row["fulfilled_at"].is_null(),
    );
    row["review_amount"] = json!(flags.credit);
    row["reviewable"] = json!(flags.awaiting);
    row["voidable"] = json!(flags.voidable);
}

#[test]
fn amounts_and_flags() {
    let mut row = json!({"status":"disputed","disputed_tx":"tx","disputed_amount":"850"});
    payment_view(&mut row);
    assert_eq!(
        row,
        json!({"status":"disputed","review_amount":850,"reviewable":true,"voidable":false})
    );
    let mut row = json!({"kind":"account_renew","spec":{"renew":{"gb":"5","days":-2}}});
    order_view(&mut row);
    assert_eq!(row, json!({"kind":"account_renew","details":{"gb":5}}));
}

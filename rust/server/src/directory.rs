//! Shop-scoped administrative reports. Return only fields needed by the panel.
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
use serde_json::{Value, json};
use sqlx::PgConnection;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/admin/account-plans", get(plans))
        .route("/api/admin/panel-accounts", get(accounts))
        .route("/api/admin/staff", get(staff))
        .route("/api/admin/reseller-prices", get(prices))
        .route("/api/admin/settlements", get(settlements))
        .route("/api/admin/payments/{payment_id}/matches", get(matches))
}

#[derive(Clone, Copy, serde::Deserialize)]
pub struct Prices {
    plan_id: Option<i64>,
    group_id: Option<i64>,
    profile_id: Option<i64>,
}
#[derive(serde::Deserialize)]
struct Window {
    minutes: Option<i32>,
}
#[derive(Clone, Copy)]
pub enum Request<'a> {
    Plans,
    Accounts(&'a Accounts),
    Staff,
    Prices(Prices),
    Settlements,
    Matches(i64, i32),
}

async fn staff(State(app): State<App>, headers: HeaderMap) -> Response {
    sessions::response(&app, &headers, Action::Directory(Request::Staff)).await
}
async fn settlements(State(app): State<App>, headers: HeaderMap) -> Response {
    sessions::response(&app, &headers, Action::Directory(Request::Settlements)).await
}
async fn prices(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Prices>, QueryRejection>,
) -> Response {
    let Ok(Query(filters)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Directory(Request::Prices(filters))).await
}
async fn matches(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    query: Result<Query<Window>, QueryRejection>,
) -> Response {
    let Ok(Query(window)) = query else {
        return sessions::invalid(&headers, &["minutes"]);
    };
    sessions::response(
        &app,
        &headers,
        Action::Directory(Request::Matches(id, window.minutes.unwrap_or(120))),
    )
    .await
}

impl Request<'_> {
    pub fn permission(self) -> &'static str {
        match self {
            Self::Plans | Self::Accounts(_) => "resellers.manage",
            Self::Staff => "staff.manage",
            Self::Prices(_) => "resellers.manage",
            Self::Settlements => "reports.read",
            Self::Matches(..) => "payments.read",
        }
    }
    pub async fn fetch(self, db: &mut PgConnection, shop: i64) -> Result<Value, Failure> {
        match self {
            Self::Plans => Ok(sqlx::query_scalar(include_str!("account_plans.sql"))
                .bind(shop)
                .fetch_one(db)
                .await?),
            Self::Accounts(f) => f.fetch(db, shop).await,
            Self::Staff => {
                let items:Value=sqlx::query_scalar("SELECT coalesce(json_agg(s ORDER BY id),'[]') FROM
 (SELECT id,role,username,telegram_id,display_name,is_active,reseller_profile_id,last_login_at,created_at FROM staff WHERE shop_id=$1) s")
 .bind(shop).fetch_one(db).await?;
                let roles = [
                    "owner", "admin", "finance", "support", "reseller", "merchant",
                ];
                let matrix: serde_json::Map<_, _> = roles
                    .iter()
                    .map(|r| (r.to_string(), json!(pauru_core::access::grants(r, None))))
                    .collect();
                Ok(super::timestamps::normalize(
                    json!({"items":items,"roles":roles,"matrix":matrix}),
                ))
            }
            Self::Prices(f) => {
                let items: Value = sqlx::query_scalar(
                    "SELECT coalesce(json_agg(p ORDER BY plan_id,id),'[]') FROM
 (SELECT id,plan_id,group_id,profile_id,price FROM reseller_prices WHERE shop_id=$1
 AND ($2::bigint IS NULL OR plan_id=$2) AND ($3::bigint IS NULL OR group_id=$3)
 AND ($4::bigint IS NULL OR profile_id=$4)) p",
                )
                .bind(shop)
                .bind(f.plan_id)
                .bind(f.group_id)
                .bind(f.profile_id)
                .fetch_one(db)
                .await?;
                Ok(json!({"items":items}))
            }
            Self::Matches(id, minutes) => {
                if !(1..=1440).contains(&minutes) {
                    return Err(Failure::Invalid(vec!["minutes"]));
                }
                // Preserve the source even when there are no eligible matches.
                let sql=format!("SELECT (SELECT coalesce(json_agg(m ORDER BY created_at DESC,id DESC),'[]') FROM
 (SELECT p.id,{} AS customer,p.created_at,p.provider FROM payments p
 JOIN customers c ON c.shop_id=p.shop_id AND c.id=p.customer_id
 WHERE p.shop_id=$1 AND p.id<>src.id AND p.amount=src.amount AND p.currency=src.currency
 AND p.status IN ('pending','verifying') AND p.created_at BETWEEN now()-make_interval(mins=>$3) AND now()
 AND (p.expires_at IS NULL OR p.expires_at>now()) ORDER BY p.created_at DESC,p.id DESC LIMIT 20) m)
 FROM payments src WHERE src.shop_id=$1 AND src.id=$2",super::tickets::LABEL);
                let items: Value = sqlx::query_scalar(&sql)
                    .bind(shop)
                    .bind(id)
                    .bind(minutes)
                    .fetch_optional(db)
                    .await?
                    .ok_or(Failure::NotFound)?;
                // FastAPI serializes this datetime directly with a UTC Z suffix.
                let mut payload = super::timestamps::normalize(json!({"items":items}));
                if let Some(rows) = payload["items"].as_array_mut() {
                    for row in rows {
                        if let Some(Value::String(s)) = row.get_mut("created_at")
                            && s.ends_with("+00:00")
                        {
                            s.truncate(s.len() - 6);
                            s.push('Z');
                        }
                    }
                }
                Ok(payload)
            }
            Self::Settlements => {
                let result:Value=sqlx::query_scalar(r#"
 WITH amounts AS (
 SELECT provider,sum(amount) collected,0 settled,0 outstanding FROM payments
 WHERE shop_id=$1 AND status='paid' GROUP BY provider
 UNION ALL SELECT provider,0,sum(amount),0 FROM settlements WHERE shop_id=$1 GROUP BY provider
 UNION ALL SELECT substr(code,strpos(code,':')+1),0,0,-balance::numeric FROM ledger_accounts
 WHERE shop_id=$1 AND kind='gateway' AND balance<>0
 ), totals AS (
 SELECT provider,sum(collected) collected,sum(settled) settled,sum(outstanding) outstanding FROM amounts GROUP BY provider
 ), recent AS (
 SELECT id,provider,amount,reference,note,staff_id,created_at FROM settlements WHERE shop_id=$1 ORDER BY id DESC LIMIT 50
 )
 SELECT json_build_object('balances',(SELECT coalesce(json_agg(t ORDER BY provider COLLATE "C"),'[]') FROM totals t),
 'items',(SELECT coalesce(json_agg(r ORDER BY id DESC),'[]') FROM recent r))"#).bind(shop).fetch_one(db).await?;
                Ok(super::timestamps::normalize(result))
            }
        }
    }
}

#[derive(serde::Deserialize)]
pub struct Accounts {
    q: Option<String>,
    customer_id: Option<i64>,
    status: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}
async fn plans(State(app): State<App>, headers: HeaderMap) -> Response {
    sessions::response(&app, &headers, Action::Directory(Request::Plans)).await
}
async fn accounts(
    State(app): State<App>,
    headers: HeaderMap,
    query: Result<Query<Accounts>, QueryRejection>,
) -> Response {
    let Ok(Query(f)) = query else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(&app, &headers, Action::Directory(Request::Accounts(&f))).await
}
impl Accounts {
    async fn fetch(&self, db: &mut PgConnection, shop: i64) -> Result<Value, Failure> {
        let limit = self.limit.unwrap_or(50);
        let offset = self.offset.unwrap_or(0);
        let mut errors = vec![];
        let raw = self.q.as_deref().unwrap_or_default();
        if raw.chars().count() > 64 {
            errors.push("q")
        }
        if self.status.as_ref().is_some_and(|s| s.chars().count() > 16) {
            errors.push("status")
        }
        if !(1..=200).contains(&limit) {
            errors.push("limit")
        }
        if offset < 0 {
            errors.push("offset")
        }
        if !errors.is_empty() {
            return Err(Failure::Invalid(errors));
        }
        let q = raw.trim();
        let pattern = super::search::contains(q);
        let sql = include_str!("panel_accounts.sql").replace("{customer}", super::tickets::LABEL);
        let items: Value = sqlx::query_scalar(&sql)
            .bind(shop)
            .bind(self.customer_id)
            .bind(self.status.as_deref().filter(|s| !s.is_empty()))
            .bind(pattern)
            .bind(super::search::number(q))
            .bind(limit)
            .bind(offset)
            .bind(None::<i64>)
            .fetch_one(db)
            .await?;
        Ok(super::timestamps::normalize(json!({"items":items})))
    }
}

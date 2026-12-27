//! Staff catalog read model, including delivered services and ready stock.
use super::{
    App,
    sessions::{self, Action, Failure},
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
        .route("/api/admin/catalog", get(catalog))
        .route("/api/admin/ticket-departments", get(departments))
        .route("/api/admin/canned-replies", get(replies))
}
#[derive(Clone, Copy)]
pub enum Listing {
    Plans,
    Departments,
    Replies(Option<i64>),
}

async fn catalog(State(app): State<App>, headers: HeaderMap) -> Response {
    sessions::response(&app, &headers, Action::Listing(Listing::Plans)).await
}
async fn departments(State(app): State<App>, headers: HeaderMap) -> Response {
    sessions::response(&app, &headers, Action::Listing(Listing::Departments)).await
}
#[derive(serde::Deserialize)]
struct Filter {
    department_id: Option<i64>,
}
async fn replies(
    State(app): State<App>,
    headers: HeaderMap,
    q: Result<Query<Filter>, QueryRejection>,
) -> Response {
    let Ok(Query(f)) = q else {
        return sessions::invalid(&headers, &[]);
    };
    sessions::response(
        &app,
        &headers,
        Action::Listing(Listing::Replies(f.department_id)),
    )
    .await
}
impl Listing {
    pub fn permission(self) -> &'static str {
        match self {
            Self::Plans => "catalog.read",
            Self::Departments => "tickets.read",
            Self::Replies(_) => "tickets.reply",
        }
    }
    pub async fn fetch(
        self,
        db: &mut PgConnection,
        shop: i64,
        reseller: bool,
    ) -> Result<Value, Failure> {
        let items:Value=match self{
 Self::Plans=>return plans(db,shop).await,
 Self::Departments=>sqlx::query_scalar("SELECT coalesce(json_agg(d ORDER BY sort,id),'[]'::json) FROM
 (SELECT id,title,sort,is_active,log_chat_id,log_thread_id FROM ticket_departments WHERE shop_id=$1) d")
 .bind(shop).fetch_one(db).await?,
 Self::Replies(dept)=>{
 if reseller{return Err(Failure::NotFound)}
 sqlx::query_scalar("SELECT coalesce(json_agg(r ORDER BY sort,id),'[]'::json) FROM
 (SELECT id,title,text,department_id,sort FROM canned_replies WHERE shop_id=$1
 AND ($2::bigint IS NULL OR department_id IS NULL OR department_id=$2)) r")
 .bind(shop).bind(dept).fetch_one(db).await?
 }
 };
        Ok(json!({"items":items}))
    }
}

async fn plans(db: &mut PgConnection, shop: i64) -> Result<Value, Failure> {
    // Aggregate by plan once. Never load encrypted payloads, even for a stock plan.
    let locations: Value = sqlx::query_scalar(
        "SELECT coalesce(json_agg(l ORDER BY sort,id),'[]'::json) FROM
 (SELECT id,title,flag,sort,is_active FROM locations WHERE shop_id=$1) l",
    )
    .bind(shop)
    .fetch_one(&mut *db)
    .await?;
    let categories: Value = sqlx::query_scalar(
        "SELECT coalesce(json_agg(c ORDER BY sort,id),'[]'::json) FROM
 (SELECT id,title,sort,is_active,parent_id FROM categories WHERE shop_id=$1) c",
    )
    .bind(shop)
    .fetch_one(&mut *db)
    .await?;
    let plans:Value=sqlx::query_scalar(r#"
 WITH totals AS (
   SELECT plan_id,count(*) AS services FROM services WHERE shop_id=$1 GROUP BY plan_id
 ), inventory AS (
   SELECT plan_id,jsonb_object_agg(status,n) AS stock FROM
    (SELECT plan_id,status,count(*) AS n FROM stock_items WHERE shop_id=$1 GROUP BY plan_id,status) grouped
   GROUP BY plan_id
 ), visible AS (
   SELECT p.id,p.title,p.description,p.category_id,p.location_id,p.panel_id,p.price,p.days,p.data_gb,p.ip_limit,
          p.audience,p.renewable,p.sort,p.is_active,p.button_style,p.on_hold,p.panel_options,p.username_prefix,
          p.addons,p.delivery,p.renew_mode,coalesce(t.services,0) AS services
   FROM plans p LEFT JOIN totals t ON t.plan_id=p.id WHERE p.shop_id=$1
 )
 SELECT coalesce(json_agg(to_jsonb(v) ||
    CASE WHEN v.delivery='stock' THEN jsonb_build_object('stock',
      '{"available":0,"reserved":0,"sold":0,"disabled":0}'::jsonb || coalesce(i.stock,'{}'::jsonb))
    ELSE '{}'::jsonb END ORDER BY v.sort,v.id),'[]'::json)
 FROM visible v LEFT JOIN inventory i ON i.plan_id=v.id"#).bind(shop).fetch_one(db).await?;
    Ok(json!({"categories":categories,"locations":locations,"plans":plans}))
}

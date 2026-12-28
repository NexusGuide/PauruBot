//! Shop administration. Each route is paired with an operation at registration time.
//! Table names, projections and write columns are all static allowlists.
mod codes;
mod desk;
mod growth;
mod records;
mod reports;
use super::{
    App,
    sessions::{self, Action, Failure},
    timestamps,
};
use Op::*;
use axum::{
    Extension, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::HeaderMap,
    response::Response,
    routing::{delete, get, post, put},
};
use records::Kind::{self, *};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
type Result<T> = std::result::Result<T, Failure>;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Save(Kind),
    Remove(Kind),
    Price,
    Channels,
    Domains,
    Claims,
    Cancellations,
    Stuck,
    SaveGift,
    SaveDiscount,
    Discounts,
    Gifts,
    DiscountUses,
    GiftUses,
    Buttons,
    Broadcasts,
    Failures,
    Pause,
    Resume,
    Cancel,
    Clear,
    RemoveBroadcast,
    RemoveDiscount,
    RemoveGift,
    Note,
    Reopen,
    Update,
    SaveButtons,
    DeleteButtons,
}
#[derive(Clone, Copy)]
pub struct Request<'a> {
    op: Op,
    id: Option<i64>,
    body: &'a Value,
    set_id: Option<&'a str>,
    status: Option<&'a str>,
    cid: Option<&'a str>,
    limit: i64,
    offset: i64,
}
pub fn routes() -> Router<App> {
    let router = Router::new()
        .route(
            "/api/admin/channels",
            get(handle).layer(Extension(Channels)),
        )
        .route("/api/admin/domains", get(handle).layer(Extension(Domains)))
        .route(
            "/api/admin/service-claims",
            get(handle).layer(Extension(Claims)),
        )
        .route(
            "/api/admin/cancellations",
            get(handle).layer(Extension(Cancellations)),
        )
        .route(
            "/api/admin/stuck-orders",
            get(handle).layer(Extension(Stuck)),
        )
        .route(
            "/api/admin/discounts",
            get(handle).layer(Extension(Discounts)),
        )
        .route("/api/admin/gift-codes", get(handle).layer(Extension(Gifts)))
        .route(
            "/api/admin/discounts/{code_id}/redemptions",
            get(handle).layer(Extension(DiscountUses)),
        )
        .route(
            "/api/admin/gift-codes/{code_id}/redemptions",
            get(handle).layer(Extension(GiftUses)),
        )
        .route(
            "/api/admin/broadcasts",
            get(handle).layer(Extension(Broadcasts)),
        )
        .route(
            "/api/admin/broadcasts/{broadcast_id}/failures",
            get(handle).layer(Extension(Failures)),
        )
        .route(
            "/api/admin/broadcast-button-sets",
            get(handle).layer(Extension(Buttons)),
        );
    if !matches!(
        std::env::var("ENVIRONMENT").as_deref(),
        Ok("test" | "development")
    ) || std::env::var("PAURU_RUST_MANAGEMENT_WRITES").as_deref() != Ok("1")
    {
        return router;
    }
    router
        .route(
            "/api/admin/categories",
            post(handle).layer(Extension(Save(Category))),
        )
        .route(
            "/api/admin/categories/{row_id}",
            put(handle).layer(Extension(Save(Category))),
        )
        .route(
            "/api/admin/categories/{row_id}",
            delete(handle).layer(Extension(Remove(Category))),
        )
        .route(
            "/api/admin/locations",
            post(handle).layer(Extension(Save(Location))),
        )
        .route(
            "/api/admin/locations/{row_id}",
            put(handle).layer(Extension(Save(Location))),
        )
        .route(
            "/api/admin/locations/{row_id}",
            delete(handle).layer(Extension(Remove(Location))),
        )
        .route(
            "/api/admin/ticket-departments",
            post(handle).layer(Extension(Save(Department))),
        )
        .route(
            "/api/admin/ticket-departments/{department_id}",
            put(handle).layer(Extension(Save(Department))),
        )
        .route(
            "/api/admin/ticket-departments/{department_id}",
            delete(handle).layer(Extension(Remove(Department))),
        )
        .route(
            "/api/admin/canned-replies",
            post(handle).layer(Extension(Save(Reply))),
        )
        .route(
            "/api/admin/canned-replies/{reply_id}",
            put(handle).layer(Extension(Save(Reply))),
        )
        .route(
            "/api/admin/canned-replies/{reply_id}",
            delete(handle).layer(Extension(Remove(Reply))),
        )
        .route(
            "/api/admin/contacts",
            post(handle).layer(Extension(Save(Contact))),
        )
        .route(
            "/api/admin/contacts/{row_id}",
            delete(handle).layer(Extension(Remove(Contact))),
        )
        .route(
            "/api/admin/reseller-groups",
            post(handle).layer(Extension(Save(Group))),
        )
        .route(
            "/api/admin/reseller-groups/{group_id}",
            put(handle).layer(Extension(Save(Group))),
        )
        .route(
            "/api/admin/channels/trust/{row_id}",
            put(handle).layer(Extension(Save(Trust))),
        )
        .route(
            "/api/admin/channels/trust/{row_id}",
            delete(handle).layer(Extension(Remove(Trust))),
        )
        .route(
            "/api/admin/channels/forced/{row_id}",
            put(handle).layer(Extension(Save(Forced))),
        )
        .route(
            "/api/admin/channels/forced/{row_id}",
            delete(handle).layer(Extension(Remove(Forced))),
        )
        .route(
            "/api/admin/channels/logs",
            put(handle).layer(Extension(Save(Log))),
        )
        .route(
            "/api/admin/channels/logs/{row_id}",
            delete(handle).layer(Extension(Remove(Log))),
        )
        .route(
            "/api/admin/reseller-prices",
            put(handle).layer(Extension(Price)),
        )
        .route(
            "/api/admin/broadcasts/{broadcast_id}/pause",
            post(handle).layer(Extension(Pause)),
        )
        .route(
            "/api/admin/broadcasts/{broadcast_id}/resume",
            post(handle).layer(Extension(Resume)),
        )
        .route(
            "/api/admin/broadcasts/{broadcast_id}/cancel",
            post(handle).layer(Extension(Cancel)),
        )
        .route(
            "/api/admin/broadcasts/clear",
            post(handle).layer(Extension(Clear)),
        )
        .route(
            "/api/admin/discounts/{code_id}",
            delete(handle).layer(Extension(RemoveDiscount)),
        )
        .route(
            "/api/admin/gift-codes/{code_id}",
            delete(handle).layer(Extension(RemoveGift)),
        )
        .route(
            "/api/admin/broadcasts/{broadcast_id}",
            delete(handle).layer(Extension(RemoveBroadcast)),
        )
        .route(
            "/api/admin/discounts",
            post(handle).layer(Extension(SaveDiscount)),
        )
        .route(
            "/api/admin/discounts/{code_id}",
            put(handle).layer(Extension(SaveDiscount)),
        )
        .route(
            "/api/admin/gift-codes",
            post(handle).layer(Extension(SaveGift)),
        )
        .route(
            "/api/admin/gift-codes/{code_id}",
            put(handle).layer(Extension(SaveGift)),
        )
        .route(
            "/api/admin/tickets/{id}/note",
            post(handle).layer(Extension(Note)),
        )
        .route(
            "/api/admin/tickets/{id}/reopen",
            post(handle).layer(Extension(Reopen)),
        )
        .route(
            "/api/admin/tickets/{id}",
            axum::routing::patch(handle).layer(Extension(Update)),
        )
        .route(
            "/api/admin/broadcast-button-sets",
            post(handle).layer(Extension(SaveButtons)),
        )
        .route(
            "/api/admin/broadcast-button-sets/{set_id}",
            delete(handle).layer(Extension(DeleteButtons)),
        )
        .layer(DefaultBodyLimit::max(65536))
}
async fn handle(
    State(app): State<App>,
    Extension(op): Extension<Op>,
    headers: HeaderMap,
    Path(params): Path<HashMap<String, String>>,
    Query(query): Query<HashMap<String, String>>,
    bytes: Bytes,
) -> Response {
    let id = match params
        .values()
        .next()
        .filter(|_| op != DeleteButtons)
        .map(|s| s.parse::<i64>())
        .transpose()
    {
        Ok(v) => v,
        Err(_) => return sessions::invalid(&headers, &["id"]),
    };
    let mut limit = 25;
    let mut offset = 0;
    if matches!(op, Discounts | Gifts | Broadcasts | Failures) {
        if let Some(s) = query.get("limit") {
            limit = s.parse().unwrap_or(-1)
        }
        if let Some(s) = query.get("offset") {
            offset = s.parse().unwrap_or(-1)
        }
        if !(1..=200).contains(&limit) {
            return sessions::invalid(&headers, &["limit"]);
        }
        if offset < 0 {
            return sessions::invalid(&headers, &["offset"]);
        }
    }
    let mut body = Value::Null;
    if matches!(
        op,
        Save(_) | Price | SaveGift | SaveDiscount | Update | Note | SaveButtons
    ) {
        let mime = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        if !mime.eq_ignore_ascii_case("application/json") && !mime.ends_with("+json") {
            return sessions::invalid(&headers, &[]);
        }
        body = serde_json::from_slice(&bytes).unwrap_or_default();
        if !body.is_object() {
            return sessions::invalid(&headers, &[]);
        }
    }
    let req = Request {
        op,
        id,
        body: &body,
        set_id: params.get("set_id").map(String::as_str),
        status: query.get("status").map(String::as_str),
        cid: sessions::request_id(&headers),
        limit,
        offset,
    };
    sessions::response(&app, &headers, Action::ManageShop(req)).await
}
impl Request<'_> {
    pub fn writes(self) -> bool {
        !matches!(
            self.op,
            Discounts
                | Gifts
                | DiscountUses
                | GiftUses
                | Buttons
                | Broadcasts
                | Failures
                | Channels
                | Domains
                | Claims
                | Cancellations
                | Stuck
        )
    }
    pub fn allowed(self, permissions: &[&str]) -> bool {
        let key = match self.op {
            Save(Location | Category) | Remove(Location | Category) => "catalog.write",
            Save(Group) | Price => "resellers.manage",
            Save(_) | Remove(_) => "settings.write",
            Channels | Domains => "settings.read",
            Claims | Cancellations => "services.write",
            Stuck => "orders.read",
            Note | Reopen | Update => "tickets.reply",
            SaveGift | RemoveGift if !permissions.contains(&"wallet.adjust") => return false,
            SaveGift | SaveDiscount | Discounts | Gifts | DiscountUses | GiftUses
            | RemoveDiscount | RemoveGift => "discounts.write",
            _ => "broadcast.send",
        };
        permissions.contains(&key)
    }
    pub async fn execute(
        self,
        db: &mut PgConnection,
        shop: i64,
        staff: i64,
        locked: bool,
        performance: bool,
    ) -> Result<Value> {
        let mut ctx = Context {
            db,
            shop,
            staff,
            cid: self.cid,
        };
        match self.op {
            Update | Note | Reopen => desk::edit(&mut ctx, self).await,
            SaveButtons | DeleteButtons => growth::buttons(&mut ctx, self).await,
            Save(Forced) if locked => Err(Failure::Forbidden),
            Save(k) | Remove(k) => records::change(&mut ctx, self, k).await,
            SaveGift | SaveDiscount => codes::save(&mut ctx, self).await,
            Channels | Domains | Claims | Cancellations | Stuck => {
                reports::read(&mut ctx, self).await
            }
            Price => records::price(&mut ctx, self.body).await,
            _ => growth::execute(&mut ctx, self, performance).await,
        }
    }
}
struct Context<'a> {
    db: &'a mut PgConnection,
    shop: i64,
    staff: i64,
    cid: Option<&'a str>,
}
impl Context<'_> {
    async fn audit(
        &mut self,
        action: &str,
        entity: &str,
        id: Option<i64>,
        mut before: Option<Value>,
        mut after: Option<Value>,
    ) -> Result<()> {
        if let (Some(a), Some(b)) = (&mut before, &mut after) {
            let same: Vec<_> = a
                .as_object()
                .ok_or(Failure::Unavailable)?
                .iter()
                .filter(|(k, v)| b.get(k).is_some_and(|w| w == *v))
                .map(|(k, _)| k.clone())
                .collect();
            for k in same {
                a.as_object_mut().unwrap().remove(&k);
                b.as_object_mut().unwrap().remove(&k);
            }
        }
        sqlx::query("INSERT INTO audit_log(shop_id,actor_type,actor_id,action,entity,entity_id,before,after,ip,created_at,correlation_id)
 VALUES($1,'staff',$2,$3,$4,$5,$6,$7,'127.0.0.1',now(),$8)")
 .bind(self.shop).bind(self.staff).bind(action).bind(entity).bind(id).bind(before).bind(after).bind(self.cid).execute(&mut *self.db).await?;
        Ok(())
    }
    async fn owned(&mut self, table: &'static str, id: i64) -> Result<()> {
        let sql = format!("SELECT id FROM {table} WHERE shop_id=$1 AND id=$2");
        sqlx::query(&sql)
            .bind(self.shop)
            .bind(id)
            .fetch_optional(&mut *self.db)
            .await?
            .ok_or(Failure::NotFound)?;
        Ok(())
    }
}

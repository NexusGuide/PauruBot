//! Browser session validation, inventory and sign-out. Raw cookie values never leave this boundary.
pub(crate) mod keys;
pub mod login;
mod manage;
use super::App;
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use pauru_core::access::valid_staff;
use redis::AsyncCommands;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::time::timeout;

#[derive(Clone, Deserialize, serde::Serialize)]
struct Session {
    staff_id: i64,
    shop_id: i64,
    session_version: i64,
    created_at: f64,
    ip: String,
    csrf: String,
    acting_shop_id: Option<i64>,
}
#[derive(Clone, Copy)]
pub(crate) enum Action<'a> {
    Keys(keys::Request<'a>),
    Search(&'a str),
    ManageShop(super::management::Request<'a>),
    Readiness,
    Builds,
    Services(super::services::Request<'a>),
    EditCustomer(super::customers::edits::Edit<'a>),
    Customers(&'a super::customers::Filters),
    Commerce(super::commerce::Report<'a>),
    Inbox(super::inbox::Request),
    Dashboard(super::dashboard::Window, bool),
    Directory(super::directory::Request<'a>),
    Report(super::admin::Report<'a>),
    PaymentReceipt(i64),
    Tickets(super::tickets::Request<'a>),
    Listing(super::catalog::Listing),
    Change(super::job_actions::Change<'a>),
    List,
    Profile,
    Manage(manage::Change),
    Logout,
}
impl Action<'_> {
    fn writes(self) -> bool {
        matches!(self, Self::ManageShop(r) if r.writes())
            || matches!(
                self,
                Self::Keys(keys::Request::Create(_) | keys::Request::Revoke(_))
            )
            || matches!(self, Self::EditCustomer(_))
            || matches!(self, Self::Services(request) if request.writes())
            || matches!(self, Self::Change(_))
            || matches!(self,Self::Inbox(request) if request.writes())
    }
}
pub(crate) enum Failure {
    InvalidKey,
    ReadOnlyKey,
    BrowserRequired,
    UnknownFeature(String),
    PartnerMissing(&'static str),
    TextProblems(Vec<String>),
    Rule(&'static str),
    ChildNotFound,
    Insufficient,
    BadSort,
    HttpError(u16, &'static str),
    NotManual,
    NotFound,
    Conflict(&'static str),
    Forbidden,
    Invalid(Vec<&'static str>),
    Csrf,
    Missing,
    Revoked,
    Unavailable,
}
fn valid_key(k: &str) -> bool {
    k.strip_prefix("session:")
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn key(headers: &HeaderMap) -> Option<String> {
    if headers.contains_key(header::AUTHORIZATION) {
        return None;
    }
    let mut found = None;
    for value in headers.get_all(header::COOKIE) {
        for pair in value.to_str().ok()?.split(';') {
            let Some(("pb_session", token)) = pair.trim().split_once('=') else {
                continue;
            };
            if found.is_some()
                || token.is_empty()
                || token.len() > 128
                || !token
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                return None;
            }
            found = Some(format!("session:{:x}", Sha256::digest(token.as_bytes())));
        }
    }
    found
}

async fn read(app: &App, headers: &HeaderMap, action: Action<'_>) -> Result<Value, Failure> {
    if headers.contains_key(header::AUTHORIZATION) && login::enabled() {
        return keys::authenticate(app, headers, action).await;
    }
    let current = key(headers).ok_or(Failure::Missing)?;
    let mut cache = app
        .redis
        .get_or_try_init(|| app.cache.get_connection_manager())
        .await
        .map_err(|_| Failure::Unavailable)?
        .clone();
    let raw: Option<String> = cache
        .get(&current)
        .await
        .map_err(|_| Failure::Unavailable)?;
    let raw = raw.ok_or(Failure::Missing)?;
    let data: Session = serde_json::from_str(&raw).map_err(|_| Failure::Missing)?;
    let (active, shop, version) = sqlx::query_as::<_, (bool, i64, i32)>(
        "SELECT is_active,shop_id,session_version FROM staff WHERE id=$1",
    )
    .bind(data.staff_id)
    .fetch_optional(&app.db)
    .await
    .map_err(|_| Failure::Unavailable)?
    .ok_or(Failure::Revoked)?;
    if !valid_staff(
        active,
        shop,
        version.into(),
        data.shop_id,
        data.session_version,
    ) {
        return Err(Failure::Revoked);
    }
    // Viewing stock records an audit event but does not mutate inventory.
    let audited_get = matches!(action,Action::ManageShop(req) if req.audited_view());
    if matches!(action, Action::Logout | Action::Manage(_)) || (action.writes() && !audited_get) {
        use subtle::ConstantTimeEq;
        let supplied = headers.get("x-csrf-token").ok_or(Failure::Csrf)?;
        if data.csrf.is_empty() || !bool::from(data.csrf.as_bytes().ct_eq(supplied.as_bytes())) {
            return Err(Failure::Csrf);
        }
        if let Action::Manage(change) = action {
            return manage::apply(app, &mut cache, &current, &raw, data, change).await;
        }
        if action.writes() {
            return identity(app, data, action).await;
        }
        let (deleted, _): (i64, i64) = redis::pipe()
            .atomic()
            .cmd("DEL")
            .arg(&current)
            .cmd("SREM")
            .arg(format!("staff_sessions:{}", data.staff_id))
            .arg(&current)
            .query_async(&mut cache)
            .await
            .map_err(|_| Failure::Unavailable)?;
        if deleted != 1 {
            return Err(Failure::Revoked);
        }
        return Ok(json!({"ok":true}));
    }
    if matches!(
        action,
        Action::Profile
            | Action::Keys(_)
            | Action::Search(_)
            | Action::ManageShop(_)
            | Action::Readiness
            | Action::Builds
            | Action::Services(_)
            | Action::Customers(_)
            | Action::PaymentReceipt(_)
            | Action::Commerce(_)
            | Action::Inbox(_)
            | Action::Dashboard(..)
            | Action::Directory(_)
            | Action::Listing(_)
            | Action::Report(_)
            | Action::Tickets(_)
    ) {
        return identity(app, data, action).await;
    }
    let mut keys: Vec<String> = cache
        .smembers(format!("staff_sessions:{}", data.staff_id))
        .await
        .map_err(|_| Failure::Unavailable)?;
    keys.retain(|k| valid_key(k));
    keys.sort();
    let mut items = Vec::new();
    for chunk in keys.chunks(128) {
        let values: Vec<Option<String>> = redis::cmd("MGET")
            .arg(chunk)
            .query_async(&mut cache)
            .await
            .map_err(|_| Failure::Unavailable)?;
        for (id, value) in chunk.iter().zip(values) {
            let Some(row) = value.and_then(|v| serde_json::from_str::<Session>(&v).ok()) else {
                continue;
            };
            if row.staff_id == data.staff_id
                && row.shop_id == shop
                && row.session_version == data.session_version
            {
                items.push((id==&current,row.created_at,json!({"id":&id[8..20],"created_at":row.created_at,"ip":row.ip,"current":id==&current})));
            }
        }
    }
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
    Ok(json!({"items":items.into_iter().map(|x|x.2).collect::<Vec<_>>()}))
}
pub async fn sessions(State(app): State<App>, headers: HeaderMap) -> Response {
    response(&app, &headers, Action::List).await
}
pub async fn me(State(app): State<App>, headers: HeaderMap) -> Response {
    response(&app, &headers, Action::Profile).await
}
pub(super) fn request_id(headers: &HeaderMap) -> Option<&str> {
    headers.get("x-request-id")?.to_str().ok()
}
pub(crate) fn invalid(headers: &HeaderMap, fields: &[&str]) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        [(header::CACHE_CONTROL,"no-store"),(header::X_CONTENT_TYPE_OPTIONS,"nosniff")],Json(json!({"error":"validation_error","fields":fields,"correlation_id":request_id(headers)})),
    )
        .into_response()
}
pub(crate) async fn response(app: &App, headers: &HeaderMap, action: Action<'_>) -> Response {
    // Password writes use the login budget for Argon2. Normal requests keep their short deadline.
    let seconds = if matches!(action,Action::ManageShop(r) if r.verifies_backup() || r.long_operation())
    {
        300
    } else if matches!(action,Action::ManageShop(r) if r.hashes_password() || r.uses_telegram()) {
        20
    } else {
        3
    };
    let (status, mut body) = match timeout(Duration::from_secs(seconds), read(app, headers, action))
        .await
    {
        Ok(Ok(scope)) if matches!(action, Action::PaymentReceipt(_)) => {
            return super::mini::admin_receipt(app, scope).await;
        }
        Ok(Ok(scope))
            if matches!(
                action,
                Action::Tickets(super::tickets::Request::Attachment(..))
            ) =>
        {
            let Action::Tickets(super::tickets::Request::Attachment(ticket, message)) = action
            else {
                unreachable!()
            };
            return super::mini::media::staff(app, scope, ticket, message).await;
        }
        Ok(Ok(value)) if matches!(action, Action::Report(super::admin::Report::Export(_))) => {
            return super::admin::download(value);
        }
        Ok(Ok(value)) if matches!(action,Action::ManageShop(req) if req.is_download()) => {
            if let Action::ManageShop(req) = action {
                return req.download(value);
            }
            unreachable!()
        }
        Ok(Ok(value)) if matches!(action,Action::ManageShop(req) if req.created()) => {
            (StatusCode::CREATED, value)
        }
        Ok(Ok(value)) => (StatusCode::OK, value),
        Ok(Err(Failure::ChildNotFound)) => (
            StatusCode::NOT_FOUND,
            json!({"error":"child_shop_not_found"}),
        ),
        Ok(Err(Failure::TextProblems(problems))) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"error":{"problems":problems}}),
        ),
        Ok(Err(Failure::UnknownFeature(k))) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"error":format!("unknown_feature:{k}")}),
        ),
        Ok(Err(Failure::PartnerMissing(k))) => (StatusCode::NOT_FOUND, json!({"error":k})),
        Ok(Err(Failure::Rule(key))) => (StatusCode::UNPROCESSABLE_ENTITY, json!({"error":key})),
        Ok(Err(Failure::Insufficient)) => (
            StatusCode::BAD_REQUEST,
            json!({"error":"insufficient_balance"}),
        ),
        Ok(Err(Failure::HttpError(status, key))) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
            json!({"error":key}),
        ),
        Ok(Err(Failure::NotManual)) => (StatusCode::BAD_REQUEST, json!({"error":"not_manual"})),
        Ok(Err(Failure::BadSort)) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"error":"bad_sort"}),
        ),
        Ok(Err(Failure::InvalidKey)) => {
            (StatusCode::UNAUTHORIZED, json!({"error":"invalid_api_key"}))
        }
        Ok(Err(Failure::ReadOnlyKey)) => (StatusCode::FORBIDDEN, json!({"error":"read_only_key"})),
        Ok(Err(Failure::BrowserRequired)) => (
            StatusCode::FORBIDDEN,
            json!({"error":"needs_browser_session"}),
        ),
        Ok(Err(Failure::NotFound)) => (StatusCode::NOT_FOUND, json!({"error":"not_found"})),
        Ok(Err(Failure::Conflict(reason))) => (StatusCode::CONFLICT, json!({"error":reason})),
        Ok(Err(Failure::Forbidden)) => (StatusCode::FORBIDDEN, json!({"error":"forbidden"})),
        Ok(Err(Failure::Invalid(fields))) => return invalid(headers, &fields),
        Ok(Err(Failure::Csrf)) => (StatusCode::FORBIDDEN, json!({"error":"csrf_failed"})),
        Ok(Err(Failure::Missing)) => (
            StatusCode::UNAUTHORIZED,
            json!({"error":"not_authenticated"}),
        ),
        Ok(Err(Failure::Revoked)) => (StatusCode::UNAUTHORIZED, json!({"error":"session_revoked"})),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"unavailable"}),
        ),
    };
    if !status.is_success() {
        body["correlation_id"] = json!(request_id(headers));
    }
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Json(body),
    )
        .into_response()
}

#[derive(Deserialize)]
struct Catalog {
    features: Vec<Feature>,
}
#[derive(Deserialize)]
struct Feature {
    key: String,
    default: bool,
    stripped_permissions: Vec<String>,
    #[serde(default)]
    setting_off: serde_json::Map<String, Value>,
}
impl From<sqlx::Error> for Failure {
    fn from(_: sqlx::Error) -> Self {
        Self::Unavailable
    }
}
async fn identity(app: &App, data: Session, action: Action<'_>) -> Result<Value, Failure> {
    authorized(app, data, action, None).await
}
async fn authorized(
    app: &App,
    data: Session,
    action: Action<'_>,
    api_key: Option<i64>,
) -> Result<Value, Failure> {
    use sqlx::Row;
    let mut tx = app.db.begin().await?;
    sqlx::query(
        if api_key.is_some() || (matches!(action, Action::Keys(_)) && action.writes()) {
            "SET TRANSACTION ISOLATION LEVEL READ COMMITTED, READ WRITE"
        } else if action.writes() {
            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ WRITE"
        } else {
            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY"
        },
    )
    .execute(&mut *tx)
    .await?;
    let staff=sqlx::query("SELECT s.role,s.username,s.display_name,s.reseller_profile_id,h.parent_id,h.own_mode
 FROM staff s JOIN shops h ON h.id=s.shop_id WHERE s.id=$1 AND s.shop_id=$2 AND s.is_active AND s.session_version=$3")
 .bind(data.staff_id).bind(data.shop_id).bind(data.session_version).fetch_optional(&mut *tx).await?.ok_or(Failure::Revoked)?;
    let role: String = staff.try_get("role")?;
    let mut parent: Option<i64> = staff.try_get("parent_id")?;
    let mut mode: Option<String> = staff.try_get("own_mode")?;
    let mut narrow = None;
    if role == "reseller"
        && let Some(id) = staff.try_get::<Option<i64>, _>("reseller_profile_id")?
    {
        let row=sqlx::query_as::<_,(Value,bool)>("SELECT r.permissions,r.parent_id IS NULL AND EXISTS(
 SELECT 1 FROM shop_settings WHERE shop_id=r.shop_id AND key='reseller_bot_open' AND value::text='true')
 FROM reseller_profiles r WHERE r.id=$1 AND r.shop_id=$2 AND r.is_active AND (r.expires_at IS NULL OR r.expires_at>now())")
 .bind(id).bind(data.shop_id).fetch_optional(&mut *tx).await?;
        let mut rights = Vec::new();
        if let Some((raw, open)) = row {
            rights = serde_json::from_value::<Vec<String>>(raw).unwrap_or_default();
            if open {
                rights.push("resellers.bot".to_string());
            }
        }
        narrow = Some(rights);
    }
    let mut grants = pauru_core::access::grants(&role, narrow.as_deref());
    if let Some(key) = api_key {
        grants.retain(|p| !matches!(*p, "staff.manage" | "panels.secrets" | "backups.manage"));
        let write = action.writes() && !matches!(action,Action::ManageShop(r) if r.audited_view());
        let stale:bool=sqlx::query_scalar("SELECT last_used_at IS NULL OR last_used_at<now()-interval '5 minutes'
 FROM staff_api_keys WHERE id=$1 AND staff_id=$2 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at>clock_timestamp()) AND (NOT $3 OR NOT read_only) FOR UPDATE")
 .bind(key).bind(data.staff_id).bind(write).fetch_optional(&mut *tx).await?.ok_or(Failure::InvalidKey)?;
        if stale {
            sqlx::query("UPDATE staff_api_keys SET last_used_at=now() WHERE id=$1")
                .bind(key)
                .execute(&mut *tx)
                .await?;
        }
    }
    let mut shop = data.shop_id;
    let mut acting = Value::Null;
    if let Some(id) = data.acting_shop_id
        && parent.is_none()
        && grants.contains(&"resellers.manage")
        && let Some((title, bot, child_mode)) =
            sqlx::query_as::<_, (String, Option<String>, Option<String>)>(
                "SELECT title,bot_username,own_mode FROM shops WHERE id=$1 AND parent_id=$2",
            )
            .bind(id)
            .bind(shop)
            .fetch_optional(&mut *tx)
            .await?
    {
        acting = json!({"id":id,"title":title,"bot_username":bot});
        grants.retain(|p| !matches!(*p, "backups.manage" | "panels.secrets" | "staff.manage"));
        parent = Some(shop);
        shop = id;
        mode = child_mode;
    }
    if let Action::Keys(request) = action {
        let value = keys::execute(&mut tx, &data, shop, request).await?;
        tx.commit().await?;
        return Ok(value);
    }
    let mut result = json!({"id":data.staff_id,"shop_id":shop,"home_shop_id":data.shop_id,"acting_shop":acting,
 "username":staff.try_get::<Option<String>,_>("username")?,"display_name":staff.try_get::<Option<String>,_>("display_name")?,
 "role":role,"timezone":std::env::var("TIMEZONE").unwrap_or_else(|_|"Asia/Tehran".to_string()),"csrf_token":data.csrf});
    let mut off = serde_json::Map::new();
    if let Some(parent_id) = parent {
        let settings=sqlx::query_as::<_,(String,Value)>("SELECT key,value FROM shop_settings WHERE (shop_id=$1 AND key='child_bot_default_features') OR (shop_id=$2 AND key='child_bot_features')")
 .bind(parent_id).bind(shop).fetch_all(&mut *tx).await?;
        static CATALOG: std::sync::LazyLock<Option<Catalog>> = std::sync::LazyLock::new(|| {
            serde_json::from_str(include_str!(
                "../../../paurubot/core/child_features_catalog.json"
            ))
            .ok()
        });
        let catalog = CATALOG.as_ref().ok_or(Failure::Unavailable)?;
        let mut features = serde_json::Map::new();
        for spec in &catalog.features {
            let get = |key: &str| {
                settings
                    .iter()
                    .find(|(name, _)| name == key)
                    .and_then(|(_, v)| v.get(&spec.key)?.as_bool())
            };
            let enabled =
                if spec.key == "card_payments" && mode.as_deref() == Some("partner_panels") {
                    false
                } else {
                    get("child_bot_features")
                        .or_else(|| get("child_bot_default_features"))
                        .unwrap_or(spec.default)
                };
            if !enabled && matches!(action, Action::ManageShop(_)) {
                off.extend(spec.setting_off.clone());
            }
            if !enabled && shop == data.shop_id {
                grants.retain(|permission| {
                    !spec.stripped_permissions.iter().any(|p| p == permission)
                });
            }
            features.insert(spec.key.clone(), json!(enabled));
        }
        result["child_features"] = Value::Object(features);
    }
    if let Action::Search(term) = action {
        if data.acting_shop_id.is_some_and(|id| id != shop) || !grants.contains(&"customers.read") {
            return Err(Failure::Forbidden);
        }
        let profile = if role == "reseller" {
            Some(
                staff
                    .try_get::<Option<i64>, _>("reseller_profile_id")?
                    .ok_or(Failure::Forbidden)?,
            )
        } else {
            None
        };
        let response = super::search::lookup(&mut tx, shop, profile, term, &grants).await?;
        tx.commit().await?;
        return Ok(response);
    }
    if let Action::ManageShop(req) = action {
        let req = if role == "reseller" {
            req.for_reseller(
                staff
                    .try_get::<Option<i64>, _>("reseller_profile_id")?
                    .ok_or(Failure::Forbidden)?,
            )?
        } else {
            req
        };
        if data.acting_shop_id.is_some_and(|id| id != shop)
            || (req.parent_only() && (data.acting_shop_id.is_some() || parent.is_some()))
            || !req.allowed(&grants)
        {
            return Err(Failure::Forbidden);
        }
        let forced_locked =
            shop == data.shop_id && result["child_features"]["forced_join"] == false;
        let mut payload = req
            .execute(&mut tx, shop, data.staff_id, forced_locked, &grants, &off)
            .await?;
        tx.commit().await?;
        if req.verifies_backup() && payload.is_null() {
            return Err(Failure::Rule("backup_verify_failed"));
        }
        req.finish_report(app, shop, &mut payload).await?;
        return Ok(payload);
    }
    if matches!(action, Action::Readiness) {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || role == "reseller"
            || !grants.contains(&"dashboard.view")
        {
            return Err(Failure::Forbidden);
        }
        let payload = super::readiness::fetch(&mut tx, shop, &result["child_features"]).await?;
        tx.commit().await?;
        return Ok(payload);
    }
    if matches!(action, Action::Builds) {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || role == "reseller"
            || !grants.contains(&"settings.read")
        {
            return Err(Failure::Forbidden);
        }
        tx.commit().await?;
        return Ok(Value::Null);
    }
    if let Action::Services(request) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&request.permission())
        {
            return Err(Failure::Forbidden);
        }
        let profile = if role == "reseller" {
            Some(
                staff
                    .try_get::<Option<i64>, _>("reseller_profile_id")?
                    .ok_or(Failure::Forbidden)?,
            )
        } else {
            None
        };
        let payload = request.fetch(&mut tx, shop, profile, data.staff_id).await?;
        tx.commit().await?;
        return Ok(payload);
    }
    if let Action::EditCustomer(edit) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&"customers.write")
        {
            return Err(Failure::Forbidden);
        }
        if role == "reseller" {
            return Err(Failure::NotFound);
        }
        let result = edit.apply(&mut tx, shop, data.staff_id).await?;
        tx.commit().await?;
        return Ok(result);
    }
    if let Action::Customers(filters) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&"customers.read")
        {
            return Err(Failure::Forbidden);
        }
        let payload = filters.fetch(&mut tx, shop, role == "reseller").await?;
        tx.commit().await?;
        return Ok(payload);
    }
    if let Action::PaymentReceipt(id) = action {
        if role == "reseller"
            || data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&"payments.read")
        {
            return Err(Failure::Forbidden);
        }
        let file: Option<String> =
            sqlx::query_scalar("SELECT receipt_file_id FROM payments WHERE id=$1 AND shop_id=$2")
                .bind(id)
                .bind(shop)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(Failure::NotFound)?;
        tx.commit().await?;
        return Ok(json!({"shop":shop,"file":file}));
    }
    if let Action::Commerce(report) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&report.permission())
        {
            return Err(Failure::Forbidden);
        }
        let profile = if role == "reseller" {
            if matches!(report, super::commerce::Report::Payments(_)) {
                return Err(Failure::Forbidden);
            }
            Some(
                staff
                    .try_get::<Option<i64>, _>("reseller_profile_id")?
                    .ok_or(Failure::Forbidden)?,
            )
        } else {
            None
        };
        let payload = report.fetch(&mut tx, shop, profile).await?;
        tx.commit().await?;
        return Ok(payload);
    }
    if let Action::Inbox(request) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&"dashboard.view")
        {
            return Err(Failure::Forbidden);
        }
        if role == "reseller" {
            return if request.writes() {
                Err(Failure::Forbidden)
            } else {
                Ok(json!({"items":[]}))
            };
        }
        let payload = super::inbox::execute(&mut tx, shop, data.staff_id, &grants, request).await?;
        tx.commit().await?;
        return Ok(payload);
    }
    if let Action::Dashboard(window, badges) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&"dashboard.view")
        {
            return Err(Failure::Forbidden);
        }
        let profile = if role == "reseller" {
            Some(
                staff
                    .try_get::<Option<i64>, _>("reseller_profile_id")?
                    .ok_or(Failure::Forbidden)?,
            )
        } else {
            None
        };
        let mut payload =
            super::dashboard::fetch(&mut tx, shop, profile, &grants, window, badges).await?;
        tx.commit().await?;
        if !badges && profile.is_none() {
            payload["host"] = tokio::task::spawn_blocking(super::dashboard::host)
                .await
                .map_err(|_| Failure::Unavailable)?;
        }
        return Ok(payload);
    }
    if let Action::Directory(request) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || role == "reseller"
            || !grants.contains(&request.permission())
        {
            return Err(Failure::Forbidden);
        }
        let payload = request.fetch(&mut tx, shop).await?;
        tx.commit().await?;
        return Ok(payload);
    }
    if let Action::Listing(listing) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&listing.permission())
        {
            return Err(Failure::Forbidden);
        }
        let payload = listing.fetch(&mut tx, shop, role == "reseller").await?;
        tx.commit().await?;
        return Ok(payload);
    }
    if let Action::Tickets(request) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&"tickets.read")
        {
            return Err(Failure::Forbidden);
        }
        let owner = if role == "reseller" {
            let id = staff
                .try_get::<Option<i64>, _>("reseller_profile_id")?
                .ok_or(Failure::Forbidden)?;
            Some(sqlx::query_scalar::<_,i64>("SELECT customer_id FROM reseller_profiles WHERE id=$1 AND shop_id=$2 AND is_active AND (expires_at IS NULL OR expires_at>now())")
              .bind(id).bind(shop).fetch_optional(&mut *tx).await?.ok_or(Failure::Forbidden)?)
        } else {
            None
        };
        let payload = request.fetch(&mut tx, shop, data.staff_id, owner).await?;
        tx.commit().await?;
        return Ok(super::timestamps::normalize(payload));
    }
    if let Action::Change(change) = action {
        if data.acting_shop_id.is_some_and(|target| target != shop)
            || !grants.contains(&"settings.write")
        {
            return Err(Failure::Forbidden);
        }
        let payload = change.apply(&mut tx, data.staff_id, shop).await?;
        tx.commit().await?;
        return Ok(payload);
    }
    if let Action::Report(report) = action {
        // Never silently return the parent records for a stale child selection.
        if data.acting_shop_id.is_some_and(|target| target != shop) {
            return Err(Failure::Forbidden);
        }
        let payload = report.fetch(&mut tx, shop, &grants).await?;
        tx.commit().await?;
        return Ok(super::timestamps::normalize(payload));
    }
    tx.commit().await?;
    grants.sort_unstable();
    result["permissions"] = json!(grants);
    Ok(result)
}

pub async fn logout(State(app): State<App>, headers: HeaderMap) -> Response {
    let mut result = response(&app, &headers, Action::Logout).await;
    if result.status() == StatusCode::OK {
        for cookie in [
            "pb_session=; Max-Age=0; Path=/; HttpOnly; SameSite=Strict",
            "pb_csrf=; Max-Age=0; Path=/; SameSite=Strict",
        ] {
            result.headers_mut().append(
                header::SET_COOKIE,
                axum::http::HeaderValue::from_static(cookie),
            );
        }
    }
    result
}

pub(crate) async fn revoke_staff(app: &App, id: i64) -> Result<(), Failure> {
    use redis::AsyncCommands;
    let mut redis = app
        .cache
        .get_multiplexed_async_connection()
        .await
        .map_err(|_| Failure::Unavailable)?;
    let index = format!("staff_sessions:{id}");
    let keys: Vec<String> = redis
        .smembers(&index)
        .await
        .map_err(|_| Failure::Unavailable)?;
    for key in keys.into_iter().filter(|k| valid_key(k)) {
        let raw: Option<String> = redis.get(&key).await.map_err(|_| Failure::Unavailable)?;
        if let Some(value) = raw
            && serde_json::from_str::<Session>(&value).is_ok_and(|s| s.staff_id == id)
        {
            redis::cmd("EVAL").arg("if redis.call('GET',KEYS[1]) == ARGV[1] then redis.call('DEL',KEYS[1]); redis.call('SREM',KEYS[2],KEYS[1]); end return 1").arg(2).arg(key).arg(&index).arg(value).query_async::<i64>(&mut redis).await.map_err(|_|Failure::Unavailable)?;
        }
    }
    Ok(())
}

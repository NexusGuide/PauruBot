//! Development Mini App routes. Use the same signed Telegram identity for every gate.
mod accounts;
mod apply;
mod atlas;
mod cards;
mod catalog;
pub(crate) mod channel;
mod crypto;
mod discounts;
mod external;
mod gifts;
mod help;
mod history;
mod inbox;
mod links;
mod logo;
mod lottery;
pub(crate) mod media;
mod merchant;
mod merchant_plans;
mod orders;
mod overview;
mod payments;
mod payout;
mod preferences;
mod preview;
mod receipts;
mod referral;
mod reports;
pub(crate) mod reseller;
mod reviews;
mod services;
mod shop;
mod stock;
mod tickets;
mod transfers;
mod wheel;
use crate::App;
use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use pauru_server::webapp::{
    self, BotKeys, Identity, Signed,
    customer::{self, Account, Admission},
};
use redis::aio::MultiplexedConnection;
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use std::{
    collections::HashMap,
    env,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq)]
enum Op {
    AddAdmin,
    RemoveAdmin,
    OwnAdmins,
    AddChannel,
    SetChannel,
    RemoveChannel,
    OwnPayment,
    Destination,
    Payouts,
    RequestPayout,
    SaveFeatures,
    SavePayment,
    Overview,
    OwnPlans,
    CreatePlan,
    EditPlan,
    RemovePlan,
    OwnChannels,
    PartnerList,
    PartnerThread,
    PartnerNew,
    PartnerReply,
    Accounts,
    Account,
    AccountAuto,
    AccountPlans,
    AccountLogin,
    Lottery,
    LotteryJoin,
    Apply,
    Application,
    Install,
    Payments,
    Payment,
    Resume,
    Receipts,
    Receipt,
    ReceiptUpload,
    LegacyReceipt,
    Order,
    CancelOrder,
    PayOrder,
    PreviewRenewal,
    Services,
    ServiceDetail,
    Devices,
    ServiceLinks,
    ServiceRevoke,
    MoveOptions,
    CancelQuote,
    Rename,
    Volume,
    Cards,
    SubmitCard,
    Logo,
    Catalog,
    CryptoClaim,
    ExternalLookup,
    AtlasInit,
    AtlasReceipt,
    ResellerDesk,
    Discounts,
    Gift,
    ReferralClaim,
    TransferQuote,
    TransferConfirm,
    Reviews,
    ReviewImage,
    ReviewReject,
    ReviewApprove,
    StaffDashboard,
    Inventory,
    Content,
    File,
    Usage,
    Policy,
    Targets,
    WheelClaim,
    WheelInfo,
    WheelSpin,
    Dispute,
    Telemetry,
    Inbox,
    Mark,
    Note,
    SaveNote,
    Help,
    Editor,
    Join,
    Check,
    Gate,
    Terms,
    Phone,
    Marketing,
    Alerts,
    Locale,
    History,
    Groups,
    Attachment,
    Upload,
    Tickets,
    Thread,
    Close,
    React,
    Open,
    Reply,
}
pub fn routes() -> Router<App> {
    if !matches!(
        env::var("ENVIRONMENT").as_deref(),
        Ok("test" | "development")
    ) || env::var("PAURU_RUST_WEBAPP").as_deref() != Ok("1")
    {
        return Router::new();
    }
    Router::new()
        .route(
            "/api/webapp/staff/dashboard",
            get(handle).layer(Extension(Op::StaffDashboard)),
        )
        .route(
            "/api/webapp/staff/reviews",
            get(handle).layer(Extension(Op::Reviews)),
        )
        .route(
            "/api/webapp/staff/reviews/{payment_id}/approve",
            post(handle).layer(Extension(Op::ReviewApprove)),
        )
        .route(
            "/api/webapp/staff/reviews/{payment_id}/reject",
            post(handle).layer(Extension(Op::ReviewReject)),
        )
        .route(
            "/api/webapp/staff/reviews/{payment_id}/receipt",
            get(handle).layer(Extension(Op::ReviewImage)),
        )
        .route(
            "/api/webapp/wallet/transfers/quote",
            post(handle).layer(Extension(Op::TransferQuote)),
        )
        .route(
            "/api/webapp/wallet/transfers/confirm",
            post(handle).layer(Extension(Op::TransferConfirm)),
        )
        .route(
            "/api/webapp/referral/claim",
            post(handle).layer(Extension(Op::ReferralClaim)),
        )
        .route(
            "/api/webapp/wallet/gift",
            post(handle).layer(Extension(Op::Gift)),
        )
        .route(
            "/api/webapp/reseller/desk",
            get(handle).layer(Extension(Op::ResellerDesk)),
        )
        .route(
            "/api/webapp/foxima/external-renewal/lookup",
            post(handle).layer(Extension(Op::ExternalLookup)),
        )
        .route(
            "/api/webapp/foxima/atlaspay-custom/init",
            post(handle).layer(Extension(Op::AtlasInit)),
        )
        .route(
            "/api/webapp/foxima/atlaspay-custom/receipt",
            post(handle).layer(Extension(Op::AtlasReceipt)),
        )
        .route(
            "/api/webapp/foxima/crypto/submit-hash",
            post(handle).layer(Extension(Op::CryptoClaim)),
        )
        .route(
            "/api/webapp/catalog",
            get(handle).layer(Extension(Op::Catalog)),
        )
        .route(
            "/api/webapp/discounts",
            get(handle).layer(Extension(Op::Discounts)),
        )
        .route(
            "/api/webapp/brand/logo",
            get(handle).layer(Extension(Op::Logo)),
        )
        .route(
            "/api/webapp/cards/verification",
            get(handle).layer(Extension(Op::Cards)),
        )
        .route(
            "/api/webapp/own/payout-destination",
            put(handle).layer(Extension(Op::Destination)),
        )
        .route(
            "/api/webapp/own/payout-requests",
            get(handle)
                .layer(Extension(Op::Payouts))
                .merge(post(handle).layer(Extension(Op::RequestPayout))),
        )
        .route(
            "/api/webapp/own/features",
            put(handle).layer(Extension(Op::SaveFeatures)),
        )
        .route(
            "/api/webapp/own/payment",
            get(handle)
                .layer(Extension(Op::OwnPayment))
                .merge(put(handle).layer(Extension(Op::SavePayment))),
        )
        .route(
            "/api/webapp/own",
            get(handle).layer(Extension(Op::Overview)),
        )
        .route(
            "/api/webapp/own/plans",
            get(handle)
                .layer(Extension(Op::OwnPlans))
                .merge(post(handle).layer(Extension(Op::CreatePlan))),
        )
        .route(
            "/api/webapp/own/plans/{plan_id}",
            delete(handle)
                .layer(Extension(Op::RemovePlan))
                .merge(put(handle).layer(Extension(Op::EditPlan))),
        )
        .route(
            "/api/webapp/services",
            get(handle).layer(Extension(Op::Services)),
        )
        .route(
            "/api/webapp/services/{service_id}",
            get(handle).layer(Extension(Op::ServiceDetail)),
        )
        .route(
            "/api/webapp/services/{service_id}/links",
            get(handle).layer(Extension(Op::ServiceLinks)),
        )
        .route(
            "/api/webapp/services/{service_id}/devices",
            get(handle).layer(Extension(Op::Devices)),
        )
        .route(
            "/api/webapp/services/{service_id}/revoke",
            post(handle).layer(Extension(Op::ServiceRevoke)),
        )
        .route(
            "/api/webapp/services/{service_id}/move",
            get(handle).layer(Extension(Op::MoveOptions)),
        )
        .route(
            "/api/webapp/services/{service_id}/cancel",
            get(handle).layer(Extension(Op::CancelQuote)),
        )
        .route(
            "/api/webapp/services/{service_id}/rename",
            post(handle).layer(Extension(Op::Rename)),
        )
        .route(
            "/api/webapp/services/{service_id}/volume-alert",
            post(handle).layer(Extension(Op::Volume)),
        )
        .route(
            "/api/webapp/orders/{order_id}",
            get(handle).layer(Extension(Op::Order)),
        )
        .route(
            "/api/webapp/orders/{order_id}/renewal-preview",
            get(handle).layer(Extension(Op::PreviewRenewal)),
        )
        .route(
            "/api/webapp/orders/{order_id}/pay",
            post(handle).layer(Extension(Op::PayOrder)),
        )
        .route(
            "/api/webapp/orders/{order_id}/cancel",
            post(handle).layer(Extension(Op::CancelOrder)),
        )
        .route(
            "/api/webapp/receipts",
            get(handle).layer(Extension(Op::Receipts)),
        )
        .route(
            "/api/webapp/payments/{payment_id}/receipt-state",
            get(handle).layer(Extension(Op::Receipt)),
        )
        .route(
            "/api/webapp/payments",
            get(handle).layer(Extension(Op::Payments)),
        )
        .route(
            "/api/webapp/payments/{payment_id}",
            get(handle).layer(Extension(Op::Payment)),
        )
        .route(
            "/api/webapp/payments/{payment_id}/resume",
            get(handle).layer(Extension(Op::Resume)),
        )
        .route(
            "/api/webapp/partner-apply",
            get(handle)
                .layer(Extension(Op::Application))
                .merge(post(handle).layer(Extension(Op::Apply))),
        )
        .route(
            "/api/webapp/partner-install/{install_id}",
            get(handle).layer(Extension(Op::Install)),
        )
        .route(
            "/api/webapp/lottery",
            get(handle).layer(Extension(Op::Lottery)),
        )
        .route(
            "/api/webapp/lottery/join",
            post(handle).layer(Extension(Op::LotteryJoin)),
        )
        .route(
            "/api/webapp/account-plans",
            get(handle).layer(Extension(Op::AccountPlans)),
        )
        .route(
            "/api/webapp/accounts",
            get(handle).layer(Extension(Op::Accounts)),
        )
        .route(
            "/api/webapp/accounts/{account_id}",
            get(handle).layer(Extension(Op::Account)),
        )
        .route(
            "/api/webapp/accounts/{account_id}/login",
            get(handle).layer(Extension(Op::AccountLogin)),
        )
        .route(
            "/api/webapp/accounts/{account_id}/auto-renew",
            post(handle).layer(Extension(Op::AccountAuto)),
        )
        .route(
            "/api/webapp/own/admins",
            get(handle)
                .layer(Extension(Op::OwnAdmins))
                .merge(post(handle).layer(Extension(Op::AddAdmin))),
        )
        .route(
            "/api/webapp/own/admins/{telegram_id}",
            delete(handle).layer(Extension(Op::RemoveAdmin)),
        )
        .route(
            "/api/webapp/own/channels",
            get(handle)
                .layer(Extension(Op::OwnChannels))
                .merge(post(handle).layer(Extension(Op::AddChannel))),
        )
        .route(
            "/api/webapp/own/channels/{row_id}",
            put(handle)
                .layer(Extension(Op::SetChannel))
                .merge(delete(handle).layer(Extension(Op::RemoveChannel))),
        )
        .route(
            "/api/webapp/own/partner-tickets",
            get(handle)
                .layer(Extension(Op::PartnerList))
                .merge(post(handle).layer(Extension(Op::PartnerNew))),
        )
        .route(
            "/api/webapp/own/partner-tickets/{ticket_id}",
            get(handle).layer(Extension(Op::PartnerThread)),
        )
        .route(
            "/api/webapp/own/partner-tickets/{ticket_id}/reply",
            post(handle).layer(Extension(Op::PartnerReply)),
        )
        .route(
            "/api/webapp/stock",
            get(handle).layer(Extension(Op::Inventory)),
        )
        .route(
            "/api/webapp/stock/{item_id}",
            get(handle).layer(Extension(Op::Content)),
        )
        .route(
            "/api/webapp/stock/{item_id}/files/{part_id}",
            get(handle).layer(Extension(Op::File)),
        )
        .route(
            "/api/webapp/services/{service_id}/usage",
            get(handle).layer(Extension(Op::Usage)),
        )
        .route(
            "/api/webapp/wallet/transfer-policy",
            get(handle).layer(Extension(Op::Policy)),
        )
        .route(
            "/api/webapp/wheel",
            get(handle).layer(Extension(Op::WheelInfo)),
        )
        .route(
            "/api/webapp/wheel/spin",
            post(handle).layer(Extension(Op::WheelSpin)),
        )
        .route(
            "/api/webapp/wheel/claim",
            post(handle).layer(Extension(Op::WheelClaim)),
        )
        .route(
            "/api/webapp/wheel/targets",
            get(handle).layer(Extension(Op::Targets)),
        )
        .route(
            "/api/webapp/foxima/services/{service_id}/dispute",
            post(handle).layer(Extension(Op::Dispute)),
        )
        .route(
            "/api/webapp/foxima/telemetry",
            post(handle).layer(Extension(Op::Telemetry)),
        )
        .route(
            "/api/webapp/announcements",
            get(handle).layer(Extension(Op::Inbox)),
        )
        .route(
            "/api/webapp/announcements/{row_id}/state",
            post(handle).layer(Extension(Op::Mark)),
        )
        .route(
            "/api/webapp/foxima/services/{service_id}/note",
            get(handle)
                .layer(Extension(Op::Note))
                .merge(put(handle).layer(Extension(Op::SaveNote))),
        )
        .route("/api/webapp/help", get(handle).layer(Extension(Op::Help)))
        .route(
            "/api/webapp/foxima/editor-overrides",
            get(handle).layer(Extension(Op::Editor)),
        )
        .route(
            "/api/webapp/tickets",
            get(handle)
                .layer(Extension(Op::Tickets))
                .merge(post(handle).layer(Extension(Op::Open))),
        )
        .route(
            "/api/webapp/tickets/{ticket_id}/reply",
            post(handle).layer(Extension(Op::Reply)),
        )
        .route(
            "/api/webapp/tickets/{ticket_id}",
            get(handle).layer(Extension(Op::Thread)),
        )
        .route(
            "/api/webapp/tickets/{ticket_id}/close",
            post(handle).layer(Extension(Op::Close)),
        )
        .route(
            "/api/webapp/tickets/{ticket_id}/messages/{message_id}/reaction",
            put(handle).layer(Extension(Op::React)),
        )
        .route(
            "/api/webapp/services/groups",
            get(handle).layer(Extension(Op::Groups)),
        )
        .route(
            "/api/webapp/me/marketing",
            post(handle).layer(Extension(Op::Marketing)),
        )
        .route(
            "/api/webapp/me/alerts",
            post(handle).layer(Extension(Op::Alerts)),
        )
        .route(
            "/api/webapp/me/locale",
            post(handle).layer(Extension(Op::Locale)),
        )
        .route(
            "/api/webapp/wallet/history",
            get(handle).layer(Extension(Op::History)),
        )
        .route("/api/webapp/join", get(handle).layer(Extension(Op::Join)))
        .route(
            "/api/webapp/join/check",
            post(handle).layer(Extension(Op::Check)),
        )
        .route("/api/webapp/gate", get(handle).layer(Extension(Op::Gate)))
        .route(
            "/api/webapp/gate/terms",
            post(handle).layer(Extension(Op::Terms)),
        )
        .route(
            "/api/webapp/gate/phone",
            post(handle).layer(Extension(Op::Phone)),
        )
        .layer(DefaultBodyLimit::max(16384))
        .route(
            "/api/webapp/cards/verification",
            post(handle)
                .layer::<_, std::convert::Infallible>(Extension(Op::SubmitCard))
                .layer(DefaultBodyLimit::max(4 * 1024 * 1024 + 1024)),
        )
        .route(
            "/api/webapp/payments/{payment_id}/receipt-upload",
            post(handle)
                .layer::<_, std::convert::Infallible>(Extension(Op::ReceiptUpload))
                .layer(DefaultBodyLimit::max(receipts::MAX + 16384)),
        )
        .route(
            "/api/webapp/payments/{payment_id}/receipt",
            post(handle)
                .layer::<_, std::convert::Infallible>(Extension(Op::LegacyReceipt))
                .layer(DefaultBodyLimit::max(receipts::MAX + 16384)),
        )
        .route(
            "/api/webapp/tickets/{ticket_id}/attachments",
            post(handle)
                .layer::<_, std::convert::Infallible>(Extension(Op::Upload))
                .layer(DefaultBodyLimit::max(media::MAX)),
        )
        .route(
            "/api/webapp/tickets/{ticket_id}/messages/{message_id}/attachment",
            get(handle).layer(Extension(Op::Attachment)),
        )
}
#[derive(Debug)]
pub(crate) struct Fail(pub(crate) u16, pub(crate) &'static str);
const DOWN: Fail = Fail(503, "unavailable");
const BAD: Fail = Fail(422, "invalid_body");
type Result<T> = std::result::Result<T, Fail>;
impl From<sqlx::Error> for Fail {
    fn from(_: sqlx::Error) -> Self {
        DOWN
    }
}
impl From<redis::RedisError> for Fail {
    fn from(_: redis::RedisError) -> Self {
        DOWN
    }
}
async fn handle(
    State(app): State<App>,
    Extension(op): Extension<Op>,
    Path(path): Path<HashMap<String, String>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    let result = run(&app, op, &headers, &q, &path, body).await;
    let mut response = match result {
        Ok(value) => value,
        Err(Fail(code, detail)) => (
            StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            Json(json!({"detail":detail})),
        )
            .into_response(),
    };
    if matches!(op, Op::Logo | Op::ReviewImage | Op::Attachment) && response.status().is_success() {
        return response;
    }
    response.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

async fn run(
    app: &App,
    op: Op,
    headers: &HeaderMap,
    query: &HashMap<String, String>,
    params: &HashMap<String, String>,
    body: Bytes,
) -> Result<Response> {
    use webapp::Failure;
    let install = params.get("install_id").map(String::as_str);
    let path = params
        .iter()
        .filter(|(k, _)| k.as_str() != "install_id")
        .map(|(k, v)| Ok((k.as_str(), v.parse::<i64>().map_err(|_| BAD)?)))
        .collect::<Result<HashMap<_, _>>>()?;
    let purchase = query.get("purpose").is_some_and(|s| s == "purchase");
    let main = Zeroizing::new(env::var("BOT_TOKEN").unwrap_or_default());
    let master = Zeroizing::new(env::var("MASTER_KEY").unwrap_or_default());
    let keys = BotKeys {
        main: &main,
        master: &master,
        max_age: env::var("WEBAPP_AUTH_MAX_AGE")
            .unwrap_or_else(|_| "7200".into())
            .parse()
            .map_err(|_| DOWN)?,
    };
    let raw = headers
        .get("x-telegram-init-data")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| DOWN)?
        .as_secs_f64();
    let mut redis = app.cache.get_multiplexed_async_connection().await?;
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION READ WRITE")
        .execute(&mut *tx)
        .await?;
    let who = webapp::identify(
        &mut tx,
        &mut redis,
        keys,
        raw,
        std::net::Ipv4Addr::LOCALHOST.into(),
        now,
    )
    .await
    .map_err(|e| match e {
        Failure::Invalid => Fail(401, "invalid_init_data"),
        Failure::Limited => Fail(429, "rate_limited"),
        Failure::NotConfigured => Fail(503, "not_set_up"),
        Failure::Unavailable => DOWN,
    })?;
    let owners = env::var("OWNER_TELEGRAM_IDS")
        .unwrap_or_default()
        .split([',', ';'])
        .filter_map(|s| s.trim().parse().ok())
        .collect::<Vec<i64>>();
    let mut account = match customer::visit(&mut tx, &who, &owners).await? {
        Admission::Banned => return Err(Fail(403, "banned")),
        Admission::Pending => {
            tx.commit().await?;
            return Err(Fail(403, "admission_pending"));
        }
        Admission::Declined => {
            tx.commit().await?;
            return Err(Fail(403, "admission_declined"));
        }
        Admission::Maintenance => return Err(Fail(503, "maintenance")),
        Admission::Allowed(a) => a,
    };
    if op == Op::Join {
        let list = channels(&mut tx, who.shop).await?;
        tx.commit().await?;
        return Ok(
            Json(json!({"channels":list.iter().map(public).collect::<Vec<_>>()})).into_response(),
        );
    }
    let missing = check(&mut tx, &mut redis, &who, &account, op == Op::Check).await?;
    if op == Op::Check {
        tx.commit().await?;
        return Ok(Json(json!({"ok":missing.is_empty(),"channels":missing})).into_response());
    }
    if !missing.is_empty() {
        return Err(Fail(403, "join_required"));
    }
    if matches!(
        op,
        Op::AddAdmin
            | Op::RemoveAdmin
            | Op::OwnAdmins
            | Op::AddChannel
            | Op::SetChannel
            | Op::RemoveChannel
            | Op::OwnPayment
            | Op::Destination
            | Op::Payouts
            | Op::RequestPayout
            | Op::SaveFeatures
            | Op::SavePayment
            | Op::Overview
            | Op::OwnPlans
            | Op::CreatePlan
            | Op::EditPlan
            | Op::RemovePlan
            | Op::OwnChannels
            | Op::PartnerList
            | Op::PartnerThread
            | Op::PartnerNew
            | Op::PartnerReply
            | Op::Accounts
            | Op::Account
            | Op::AccountPlans
            | Op::AccountLogin
            | Op::AccountAuto
            | Op::Lottery
            | Op::LotteryJoin
            | Op::Apply
            | Op::Application
            | Op::Install
            | Op::Payments
            | Op::Payment
            | Op::Resume
            | Op::Receipts
            | Op::Receipt
            | Op::LegacyReceipt
            | Op::ReceiptUpload
            | Op::Order
            | Op::CancelOrder
            | Op::PayOrder
            | Op::PreviewRenewal
            | Op::Services
            | Op::ServiceLinks
            | Op::Devices
            | Op::ServiceDetail
            | Op::ServiceRevoke
            | Op::MoveOptions
            | Op::CancelQuote
            | Op::Rename
            | Op::Volume
            | Op::Cards
            | Op::SubmitCard
            | Op::Logo
            | Op::ResellerDesk
            | Op::CryptoClaim
            | Op::ExternalLookup
            | Op::AtlasInit
            | Op::AtlasReceipt
            | Op::Catalog
            | Op::Discounts
            | Op::Gift
            | Op::ReferralClaim
            | Op::TransferQuote
            | Op::TransferConfirm
            | Op::Reviews
            | Op::ReviewImage
            | Op::ReviewReject
            | Op::ReviewApprove
            | Op::StaffDashboard
            | Op::Inventory
            | Op::Content
            | Op::File
            | Op::Usage
            | Op::Policy
            | Op::Targets
            | Op::WheelClaim
            | Op::WheelInfo
            | Op::WheelSpin
            | Op::Dispute
            | Op::Telemetry
            | Op::Inbox
            | Op::Mark
            | Op::Note
            | Op::SaveNote
            | Op::Help
            | Op::Editor
            | Op::Upload
            | Op::Attachment
            | Op::Tickets
            | Op::Thread
            | Op::Close
            | Op::React
            | Op::Open
            | Op::Reply
    ) {
        if let Some(reason) = account.requirement(false) {
            return Err(Fail(403, reason));
        }
        if op == Op::ServiceRevoke {
            let result = services::revoke(
                tx,
                &mut redis,
                who.shop,
                account.id,
                *path.get("service_id").ok_or(BAD)?,
            )
            .await?;
            return Ok(Json(result).into_response());
        }
        let id = path.get("ticket_id").copied().unwrap_or_default();
        let data = match op {
            Op::AddAdmin
            | Op::RemoveAdmin
            | Op::OwnAdmins
            | Op::AddChannel
            | Op::SetChannel
            | Op::RemoveChannel
            | Op::OwnPayment
            | Op::Destination
            | Op::Payouts
            | Op::RequestPayout
            | Op::SaveFeatures
            | Op::SavePayment
            | Op::Overview
            | Op::OwnPlans
            | Op::CreatePlan
            | Op::EditPlan
            | Op::RemovePlan
            | Op::OwnChannels
            | Op::PartnerList
            | Op::PartnerThread
            | Op::PartnerNew
            | Op::PartnerReply => {
                merchant::execute(
                    &mut tx,
                    &who,
                    account.id,
                    op,
                    path.get("row_id")
                        .or_else(|| path.get("telegram_id"))
                        .or_else(|| path.get("plan_id"))
                        .copied()
                        .unwrap_or(id),
                    body,
                )
                .await?
            }
            Op::Accounts | Op::Account | Op::AccountPlans | Op::AccountLogin | Op::AccountAuto => {
                accounts::execute(
                    &mut tx,
                    who.shop,
                    account.id,
                    op,
                    path.get("account_id").copied(),
                    body,
                )
                .await?
            }
            Op::Lottery | Op::LotteryJoin => {
                lottery::execute(&mut tx, who.shop, account.id, op == Op::LotteryJoin).await?
            }
            Op::Apply | Op::Application => {
                apply::execute(
                    &mut tx,
                    who.shop,
                    account.id,
                    (op == Op::Apply).then_some(body),
                )
                .await?
            }
            Op::Install => apply::progress(&mut redis, account.id, install.ok_or(BAD)?).await?,
            Op::Payments | Op::Payment | Op::Resume => {
                payments::execute(
                    &mut tx,
                    who.shop,
                    account.id,
                    path.get("payment_id").copied(),
                    op,
                    query,
                )
                .await?
            }
            Op::LegacyReceipt | Op::ReceiptUpload => {
                receipts::submit(
                    &mut tx,
                    &who,
                    account.id,
                    *path.get("payment_id").ok_or(BAD)?,
                    headers,
                    body,
                    op == Op::LegacyReceipt,
                )
                .await?
            }
            Op::Receipts | Op::Receipt => {
                receipts::execute(
                    &mut tx,
                    who.shop,
                    account.id,
                    path.get("payment_id").copied(),
                    query,
                )
                .await?
            }
            Op::PreviewRenewal => {
                preview::read(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("order_id").ok_or(BAD)?,
                )
                .await?
            }
            Op::PayOrder => {
                orders::pay(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("order_id").ok_or(BAD)?,
                    body,
                )
                .await?
            }
            Op::Order | Op::CancelOrder => {
                orders::execute(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("order_id").ok_or(BAD)?,
                    op == Op::CancelOrder,
                )
                .await?
            }
            Op::ServiceLinks => {
                links::list(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("service_id").ok_or(BAD)?,
                )
                .await?
            }
            Op::Devices => {
                services::devices(
                    &mut tx,
                    &mut redis,
                    who.shop,
                    account.id,
                    *path.get("service_id").ok_or(BAD)?,
                )
                .await?
            }
            Op::ServiceDetail => {
                services::detail(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("service_id").ok_or(BAD)?,
                    query,
                )
                .await?
            }
            Op::Services => services::list(&mut tx, who.shop, account.id, query).await?,
            Op::MoveOptions | Op::CancelQuote => {
                services::options(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("service_id").ok_or(BAD)?,
                    op,
                )
                .await?
            }
            Op::Rename | Op::Volume => {
                services::change(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("service_id").ok_or(BAD)?,
                    op,
                    body,
                )
                .await?
            }
            Op::SubmitCard => {
                cards::submit(&mut tx, &mut redis, &who, account.id, headers, body).await?
            }
            Op::Cards => cards::status(&mut tx, who.shop, account.id).await?,
            Op::Logo => {
                let enabled:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM shop_settings WHERE shop_id=$1 AND key='miniapp_logo' AND value::jsonb='true'::jsonb)").bind(who.shop).fetch_one(&mut *tx).await?;
                if !enabled {
                    return Err(Fail(404, "no_logo"));
                }
                tx.commit().await?;
                return logo::serve(&mut redis, &who).await;
            }
            Op::ResellerDesk => reseller::view(&mut tx, who.shop, account.id, query).await?,
            Op::ExternalLookup => external::lookup(&mut tx, who.shop, body).await?,
            Op::AtlasInit | Op::AtlasReceipt => {
                atlas::execute(&mut tx, &who, account.id, op, body).await?
            }
            Op::CryptoClaim => crypto::submit(&mut tx, who.shop, account.id, body).await?,
            Op::Catalog => catalog::list(&mut tx, who.shop, account.id).await?,
            Op::Discounts => discounts::list(&mut tx, who.shop, account.id, query).await?,
            Op::ReferralClaim => referral::claim(&mut tx, who.shop, account.id).await?,
            Op::Gift => gifts::redeem(&mut tx, &mut redis, &who, account.id, body).await?,
            Op::TransferQuote => {
                transfers::quote(&mut tx, who.shop, account.id, &master, body).await?
            }
            Op::TransferConfirm => {
                transfers::confirm(&mut tx, who.shop, account.id, &master, body).await?
            }
            Op::ReviewApprove => {
                let staff = reviews::authorize(&mut tx, &who).await?;
                let result = crate::management::approve(
                    &mut tx,
                    who.shop,
                    staff,
                    *path.get("payment_id").ok_or(BAD)?,
                )
                .await
                .map_err(|e| match e {
                    crate::sessions::Failure::NotFound => Fail(404, "not_found"),
                    crate::sessions::Failure::NotManual => Fail(400, "not_manual"),
                    crate::sessions::Failure::Conflict(msg) => Fail(409, msg),
                    crate::sessions::Failure::Invalid(_) => BAD,
                    _ => DOWN,
                })?;
                json!({"status":result["payment"]["status"],"order_settled":result["order_settled"]})
            }
            Op::ReviewReject => {
                let staff = reviews::authorize(&mut tx, &who).await?;
                let data: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
                if !data.is_object() {
                    return Err(BAD);
                }
                crate::management::reject_review(
                    &mut tx,
                    who.shop,
                    staff,
                    *path.get("payment_id").ok_or(BAD)?,
                    &data,
                )
                .await
                .map_err(|e| match e {
                    crate::sessions::Failure::Invalid(_) => BAD,
                    crate::sessions::Failure::NotFound => Fail(404, "not_found"),
                    crate::sessions::Failure::Conflict(msg) => Fail(409, msg),
                    _ => DOWN,
                })?
            }
            Op::Reviews | Op::ReviewImage => {
                reviews::authorize(&mut tx, &who).await?;
                if op == Op::ReviewImage {
                    let file =
                        reviews::file(&mut tx, who.shop, *path.get("payment_id").ok_or(BAD)?)
                            .await?;
                    tx.commit().await?;
                    return logo::receipt(&who, &file).await;
                }
                reviews::list(&mut tx, who.shop).await?
            }
            Op::StaffDashboard => reviews::dashboard(&mut tx, &who).await?,
            Op::Inventory => stock::list(&mut tx, who.shop, account.id, query).await?,
            Op::Content | Op::File => {
                let download = stock::deliver(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("item_id").ok_or(BAD)?,
                    path.get("part_id").copied(),
                )
                .await?;
                tx.commit().await?;
                return Ok(download);
            }
            Op::Usage => {
                history::series(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("service_id").ok_or(BAD)?,
                    query,
                )
                .await?
            }
            Op::Policy => history::policy(&mut tx, who.shop).await?,
            Op::WheelInfo | Op::WheelSpin => {
                wheel::run(&mut tx, who.shop, account.id, op == Op::WheelSpin).await?
            }
            Op::WheelClaim => history::claim(&mut tx, who.shop, account.id, body).await?,
            Op::Targets => history::targets(&mut tx, who.shop, account.id, query).await?,
            Op::Dispute => {
                reports::dispute(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("service_id").ok_or(BAD)?,
                    body,
                )
                .await?
            }
            Op::Telemetry => {
                reports::telemetry(&mut tx, &mut redis, who.shop, account.id, body).await?
            }
            Op::Inbox => inbox::list(&mut tx, who.shop, account.id, query).await?,
            Op::Mark => {
                inbox::mark(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("row_id").ok_or(BAD)?,
                    body,
                )
                .await?
            }
            Op::Note | Op::SaveNote => {
                inbox::note(
                    &mut tx,
                    who.shop,
                    account.id,
                    *path.get("service_id").ok_or(BAD)?,
                    (op == Op::SaveNote).then_some(body),
                )
                .await?
            }
            Op::Help | Op::Editor => help::project(&mut tx, who.shop, op == Op::Editor).await?,
            Op::Attachment => {
                return media::download(
                    tx,
                    media::Access::Customer(&who, account.id),
                    id,
                    *path.get("message_id").ok_or(BAD)?,
                )
                .await;
            }
            Op::Open | Op::Reply | Op::Upload => {
                tickets::submit(
                    &mut tx,
                    who.shop,
                    &account,
                    (op != Op::Open).then_some(id),
                    body,
                    (op == Op::Upload).then_some(headers),
                )
                .await?
            }
            Op::Tickets => tickets::list(&mut tx, who.shop, &account, query).await?,
            Op::Thread => tickets::detail(&mut tx, who.shop, &account, id, query).await?,
            Op::Close => tickets::change(&mut tx, who.shop, account.id, id, None, body).await?,
            Op::React => {
                tickets::change(
                    &mut tx,
                    who.shop,
                    account.id,
                    id,
                    Some(*path.get("message_id").ok_or(BAD)?),
                    body,
                )
                .await?
            }
            _ => return Err(BAD),
        };
        if matches!(
            op,
            Op::SaveFeatures | Op::RequestPayout | Op::CreatePlan | Op::EditPlan
        ) && data.get("detail").is_some()
        {
            return Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(data)).into_response());
        }
        tx.commit().await?;
        if op == Op::Close {
            let _: redis::RedisResult<i64> = redis::cmd("DEL")
                .arg(format!("mark:ticket_alerted:{id}"))
                .query_async(&mut redis)
                .await;
        }
        if matches!(op, Op::PartnerNew | Op::Apply | Op::RequestPayout) {
            return Ok((StatusCode::CREATED, Json(data)).into_response());
        }
        return Ok(Json(data).into_response());
    }
    if matches!(
        op,
        Op::Groups | Op::History | Op::Alerts | Op::Marketing | Op::Locale
    ) {
        if let Some(reason) = account.requirement(false) {
            return Err(Fail(403, reason));
        }
        let result = if op == Op::Groups {
            preferences::groups(&mut tx, who.shop, &account).await?
        } else {
            preferences::execute(&mut tx, who.shop, account.id, op, query, body).await?
        };
        tx.commit().await?;
        return Ok(Json(result).into_response());
    }
    if matches!(op, Op::Phone | Op::Terms) {
        let data: Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
        if data.as_object().map(|o| o.len()) != Some(1) {
            return Err(BAD);
        }
        if op == Op::Terms {
            let version = data["version"]
                .as_i64()
                .filter(|v| (1..=i32::MAX as i64).contains(v))
                .ok_or(BAD)?;
            if account.requirement(false) == Some("phone_required") {
                return Err(Fail(409, "phone_required"));
            }
            if account.settings["terms_required"] == true {
                if version != account.settings["terms_version"].as_i64().unwrap_or(1) {
                    return Err(Fail(409, "terms_changed"));
                }
                sqlx::query(
                    "UPDATE customers SET terms_accepted_version=$3 WHERE shop_id=$1 AND id=$2",
                )
                .bind(who.shop)
                .bind(account.id)
                .bind(version as i32)
                .execute(&mut *tx)
                .await?;
                account.accepted = Some(version as i32);
            }
        } else {
            let raw = data["response"]
                .as_str()
                .filter(|s| (1..=2048).contains(&s.len()))
                .ok_or(BAD)?;
            let contact = Signed::parse(raw)
                .ok_or(Fail(400, "invalid_contact"))?
                .contact(&who.token, now, 600, who.user.id)
                .map_err(|e| match e {
                    webapp::ContactError::Invalid => Fail(400, "invalid_contact"),
                    webapp::ContactError::WrongUser => Fail(403, "phone_not_yours"),
                })?;
            let codes = account.settings["phone_country_codes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string())
                })
                .collect();
            let phone = pauru_core::operations::phone(&contact.phone_number)
                .filter(|p| pauru_core::operations::phone_allowed(p, codes))
                .ok_or(Fail(422, "phone_country_not_allowed"))?;
            sqlx::query("UPDATE customers SET phone=$3 WHERE shop_id=$1 AND id=$2")
                .bind(who.shop)
                .bind(account.id)
                .bind(phone)
                .execute(&mut *tx)
                .await?;
            account.phone = true;
        }
    }
    let need = account.requirement(op == Op::Gate && purchase);
    let username: Option<String> = sqlx::query_scalar("SELECT bot_username FROM shops WHERE id=$1")
        .bind(who.shop)
        .fetch_one(&mut *tx)
        .await?;
    let mut view = json!({"requirement":need,"bot_username":username});
    if need == Some("terms_required") {
        let locale = if account.locale == "en" { "en" } else { "fa" };
        let override_text:Option<String>=sqlx::query_scalar("SELECT coalesce((SELECT temporary_value FROM temporary_bot_texts WHERE shop_id=$1 AND lang=$2 AND text_key='terms_text' AND expires_at>now()),(SELECT value FROM bot_texts WHERE shop_id=$1 AND locale=$2 AND key='terms_text'))").bind(who.shop).bind(locale).fetch_one(&mut *tx).await?;
        let text = match override_text {
            Some(s) => s,
            None => {
                let src = if locale == "en" {
                    include_str!("../../../paurubot/i18n/en.json")
                } else {
                    include_str!("../../../paurubot/i18n/fa.json")
                };
                serde_json::from_str::<Value>(src).map_err(|_| DOWN)?["terms_text"]
                    .as_str()
                    .ok_or(DOWN)?
                    .to_owned()
            }
        };
        view["terms"] = json!({"version":account.settings["terms_version"].as_i64().unwrap_or(1),"text":plain(&text)});
    }
    tx.commit().await?;
    Ok(Json(view).into_response())
}
type Channel = (String, String, String);
async fn channels(tx: &mut Transaction<'_, Postgres>, shop: i64) -> Result<Vec<Channel>> {
    Ok(sqlx::query_as("SELECT chat_id,title,url FROM forced_channels WHERE shop_id=$1 AND is_active ORDER BY sort,id")
        .bind(shop).fetch_all(&mut **tx).await?)
}
fn public(row: &Channel) -> Value {
    json!({"title":row.1,"url":row.2})
}
async fn check(
    tx: &mut Transaction<'_, Postgres>,
    redis: &mut MultiplexedConnection,
    who: &Identity,
    account: &Account,
    refresh: bool,
) -> Result<Vec<Value>> {
    let key = format!("mark:joined:{}:{}", who.shop, who.user.id);
    if refresh {
        redis::cmd("DEL")
            .arg(&key)
            .query_async::<i64>(redis)
            .await?;
    }
    if account.exempt
        || (!refresh
            && redis::cmd("EXISTS")
                .arg(&key)
                .query_async::<bool>(redis)
                .await?)
    {
        return Ok(vec![]);
    }
    let enabled = channel::enabled(tx, who.shop).await?;
    if !enabled {
        return Ok(vec![]);
    }
    let rows = channels(tx, who.shop).await?;
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| DOWN)?;
    let mut missing = Vec::new();
    for row in rows {
        let request = http
            .post(format!(
                "https://api.telegram.org/bot{}/getChatMember",
                who.token.as_str()
            ))
            .json(&json!({"chat_id":row.0,"user_id":who.user.id}));
        let result = async {
            let reply = request
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?
                .json::<Value>()
                .await
                .ok()?;
            if reply["ok"] != true {
                return None;
            }
            let member = &reply["result"];
            Some(pauru_core::operations::member(
                member["status"].as_str()?,
                member["is_member"].as_bool().unwrap_or(true),
            ))
        }
        .await;
        match result {
            Some(false) => missing.push(public(&row)),
            Some(true) => (),
            None => {
                redis::cmd("SET")
                    .arg(format!("mark:join:{}:{}", who.shop, row.0))
                    .arg("membership check unavailable")
                    .arg("EX")
                    .arg(900)
                    .query_async::<()>(redis)
                    .await?;
            }
        }
    }
    if missing.is_empty() {
        redis::cmd("SET")
            .arg(&key)
            .arg("1")
            .arg("EX")
            .arg(300)
            .query_async::<()>(redis)
            .await?;
    }
    Ok(missing)
}
fn plain(text: &str) -> String {
    let text = text.replace("<br>", "\n");
    let mut rest = text.as_str();
    let mut out = String::new();
    while let Some(ch) = rest.chars().next() {
        rest = &rest[ch.len_utf8()..];
        if ch == '<'
            && let Some(n) = rest.find('>')
            && rest[..n].chars().count() <= 500
        {
            rest = &rest[n + 1..];
            continue;
        }
        if ch == '&'
            && let Some(n) = rest.as_bytes().iter().take(32).position(|b| *b == b';')
        {
            let entity = &rest[..n];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => entity
                    .strip_prefix('#')
                    .and_then(|s| {
                        if let Some(hex) = s.strip_prefix(['x', 'X']) {
                            u32::from_str_radix(hex, 16).ok()
                        } else {
                            s.parse().ok()
                        }
                    })
                    .and_then(char::from_u32),
            };
            if let Some(c) = decoded {
                out.push(c);
                rest = &rest[n + 1..];
                continue;
            }
        }
        out.push(ch);
    }
    out.trim().into()
}
#[test]
fn plain_terms() {
    assert_eq!(
        plain(" <b>قوانین</b><br>&amp; &#x41; &#66; "),
        "قوانین\n& A B"
    );
}

pub(crate) async fn admin_receipt(app: &App, scope: Value) -> Response {
    let failure = |code, key: &str| {
        (
            code,
            [("cache-control", "no-store")],
            Json(json!({"error":key})),
        )
            .into_response()
    };
    let Some(file) = scope["file"].as_str().filter(|s| !s.is_empty()) else {
        return failure(StatusCode::NOT_FOUND, "no_receipt");
    };
    let unavailable = || failure(StatusCode::BAD_GATEWAY, "telegram_unavailable");
    let Some(shop) = scope["shop"].as_i64() else {
        return unavailable();
    };
    let Ok(Some(token)) = crate::sessions::login::recovery::bot(app, shop).await else {
        return unavailable();
    };
    match logo::receipt_for(&token, file).await {
        Ok(mut response) => {
            response.headers_mut().insert(
                "vary",
                axum::http::HeaderValue::from_static("Cookie, Authorization"),
            );
            response
        }
        Err(_) => unavailable(),
    }
}

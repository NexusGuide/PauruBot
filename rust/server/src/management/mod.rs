//! Shop administration. Each route is paired with an operation at registration time.
//! Table names, projections and write columns are all static allowlists.
mod actions;
pub(crate) mod analytics;
mod announcements;
mod backups;
mod billing;
mod bots;
mod brand;
mod bundle;
mod campaigns;
mod channels;
mod codes;
mod desk;
mod detail;
mod dispute;
mod foxima;
mod growth;
mod hooks;
mod import_bundle;
mod infrastructure;
pub(crate) mod lotteries;
mod masked_logs;
mod messages;
mod metering;
mod outreach;
mod own;
pub(crate) mod panel_access;
mod panel_webhook;
mod partners;
mod personnel;
mod plans;
mod profiles;
mod records;
mod refunds;
mod reports;
pub(crate) mod settlement;
mod sms;
pub(crate) mod stock;
mod system;
mod tools;
mod updater;
mod voids;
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
    Defaults,
    Features,
    Partners,
    Partner,
    Presets,
    Applications,
    Payouts,
    Leaderboard,
    PartnerTickets,
    PartnerTicket,
    CreatePreset,
    RejectApp,
    RejectPay,
    ApprovePay,
    PartnerReply,
    ManualPay,
    Quota,
    ResetFeatures,
    PartnerClose,
    SaveFeatures,
    SaveDefaults,
    UpdatePreset,
    Binding,
    EditPartner,
    DeletePreset,
    Texts,
    TempTexts,
    Variables,
    Looks,
    Links,
    Lotteries,
    Standings,
    CreateLottery,
    LotteryPrizes,
    LotteryAction,
    GiftPreview,
    TrialPreview,
    Ranking,
    ServicePreview,
    SendGift,
    ResetTrial,
    PlanPrices,
    CustomerBots,
    BotLogs,
    BotCsv,
    MyLogs,
    MyCsv,
    Billing,
    BillingCsv,
    BillNow,
    SettleDebt,
    OwnSettle,
    SuspendReseller,
    SaveProfile,
    DecideReseller,
    AddSub,
    EditSub,
    OwnBilling,
    OwnBillingCsv,
    ResellerDirectory,
    Hub,
    OwnHub,
    SubResellers,
    CustomerDetail,
    CreateCustomer,
    BulkCustomers,
    BanCustomer,
    AdjustWallet,
    RemoveCustomer,
    RetryOrder,
    Delivered,
    ListStock,
    ShowStock,
    Inventory,
    ImportStock,
    BulkStock,
    StockContent,
    StockMapping,
    NationalSwitch,
    AddStock,
    DeleteStock,
    SavePlan,
    ArchivePlan,
    ClonePlan,
    SaveAccountPlan,
    ArchiveAccountPlan,
    Unpin,
    ServiceGift,
    Audience,
    TargetAudience,
    SendBroadcast,
    TestBroadcast,
    SendTargeted,
    RetryBroadcast,
    Sales,
    SalesCsv,
    Funnel,
    TopCustomers,
    ReferralRank,
    Announcements,
    ResetTexts,
    SaveTemp,
    RevertTemp,
    PreviewTable,
    Publish,
    Revoke,
    ResetText,
    SaveText,
    Settings,
    FxSettings,
    PatchFxSettings,
    ImportBundle,
    ExportBundle,
    ExportSettings,
    RecordSettlement,
    ConfirmVoid,
    VoidPayment,
    RefundOrder,
    ConfirmRefund,
    UpdateStatus,
    RequestUpdate,
    CancelUpdate,
    BackupList,
    BackupDownload,
    BackupStart,
    BackupVerify,
    BackupDelete,
    BackupSchedule,
    BackupTelegram,
    SaveBackupTelegram,
    Files,
    Shelves,
    Overrides,
    Media,
    Cards,
    OldReceipts,
    RejectPayment,
    ApprovePayment,
    UpdateCron,
    RunCron,
    Brand,
    SaveBrand,
    Crons,
    MigrationLast,
    Telemetry,
    Deposits,
    Disputes,
    ResolveDispute,
    BulkPrice,
    LogFiles,
    LogRead,
    LogDownload,
    Tronado,
    TrustQueue,
    AddFile,
    AddShelf,
    AddItems,
    AddMap,
    SetOverride,
    AddCard,
    AttachDeposit,
    IgnoreDeposit,
    DeleteFile,
    DeleteOverride,
    DeleteMedia,
    DeleteCard,
    SetMedia,
    Save(Kind),
    Remove(Kind),
    Price,
    Channels,
    CheckChannel,
    VerifyChannels,
    AddForced,
    AddTrust,
    SetupTopics,
    TestTopic,
    PreviewText,
    PartnerInstall,
    CloneStarter,
    CreateStaff,
    EditStaff,
    ClearCache,
    AddDomain,
    RemoveDomain,
    LinkDomain,
    OwnHold,
    OwnExpiry,
    NotifyOwners,
    CustomerMessage,
    OwnDetails,
    OwnAdd,
    OwnRemove,
    OwnDisconnect,
    PartnerHook,
    PointPartner,
    OwnHook,
    PointOwn,
    ResellerHook,
    PointReseller,
    MyHook,
    PointMine,
    MyBot,
    DisconnectBot,
    ResellerBot,
    StopBot,
    AllowBot,
    Domains,
    Panels,
    PanelOptions,
    PlanOptions,
    PanelAdmins,
    PanelTest,
    PanelCheck,
    ConnectionHealth,
    AccountRoles,
    SellerDesk,
    Expiring,
    RotatePanelSecret,
    Claims,
    Cancellations,
    Stuck,
    BulkGift,
    BulkDiscount,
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
    TicketOpen,
    TicketReply,
    TicketFile,
    TicketClose,
    TicketResolve,
    Note,
    Reopen,
    Update,
    SaveButtons,
    DeleteButtons,
}
#[derive(Clone, Copy)]
pub struct Request<'a> {
    archive: &'a std::sync::Mutex<Option<tokio::fs::File>>,
    app: &'a App,
    upload: Option<(&'a HeaderMap, &'a Bytes)>,
    report_profile: Option<i64>,
    query: &'a HashMap<String, String>,
    op: Op,
    id: Option<i64>,
    body: &'a Value,
    locale: Option<&'a str>,
    text_key: Option<&'a str>,
    set_id: Option<&'a str>,
    status: Option<&'a str>,
    cid: Option<&'a str>,
    limit: i64,
    offset: i64,
    binding: Option<i64>,
}
pub fn routes() -> Router<App> {
    let router = Router::new()
        .route(
            "/api/admin/resellers",
            put(handle).layer(Extension(SaveProfile)),
        )
        .route(
            "/api/admin/reseller-applications/{application_id}",
            post(handle).layer(Extension(DecideReseller)),
        )
        .route(
            "/api/admin/sub-resellers",
            post(handle).layer(Extension(AddSub)),
        )
        .route(
            "/api/admin/sub-resellers/{profile_id}",
            put(handle).layer(Extension(EditSub)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/billing/bill-now",
            post(handle).layer(Extension(BillNow)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/billing/settle",
            post(handle).layer(Extension(SettleDebt)),
        )
        .route(
            "/api/admin/my/billing/settle",
            post(handle).layer(Extension(OwnSettle)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/suspend",
            post(handle).layer(Extension(SuspendReseller)),
        )
        .route(
            "/api/admin/foxima/bulk-price",
            post(handle).layer(Extension(BulkPrice)),
        )
        .route(
            "/api/admin/foxima/disputes/{dispute_id}/resolve",
            post(handle).layer(Extension(ResolveDispute)),
        )
        .route(
            "/api/admin/foxima/logs",
            get(handle).layer(Extension(LogFiles)),
        )
        .route(
            "/api/admin/foxima/logs/read",
            get(handle).layer(Extension(LogRead)),
        )
        .route(
            "/api/admin/foxima/logs/download",
            get(handle).layer(Extension(LogDownload)),
        )
        .route(
            "/api/admin/payments/{payment_id}/confirm-void",
            post(handle).layer(Extension(ConfirmVoid)),
        )
        .route(
            "/api/admin/payments/{payment_id}/void",
            post(handle).layer(Extension(VoidPayment)),
        )
        .route(
            "/api/admin/orders/{order_id}/refund",
            post(handle).layer(Extension(RefundOrder)),
        )
        .route(
            "/api/admin/orders/{order_id}/confirm-refund",
            post(handle).layer(Extension(ConfirmRefund)),
        )
        .route(
            "/api/admin/backups/{name}/verify",
            post(handle).layer(Extension(BackupVerify)),
        )
        .route(
            "/api/admin/updates",
            get(handle).layer(Extension(UpdateStatus)),
        )
        .route(
            "/api/admin/updates",
            post(handle).layer(Extension(RequestUpdate)),
        )
        .route(
            "/api/admin/updates",
            delete(handle).layer(Extension(CancelUpdate)),
        )
        .route(
            "/api/admin/backups",
            post(handle).layer(Extension(BackupStart)),
        )
        .route(
            "/api/admin/backups/{name}",
            get(handle).layer(Extension(BackupDownload)),
        )
        .route(
            "/api/admin/backups/{name}",
            delete(handle).layer(Extension(BackupDelete)),
        )
        .route(
            "/api/admin/settlements",
            post(handle).layer(Extension(RecordSettlement)),
        )
        .route(
            "/api/admin/backups",
            get(handle).layer(Extension(BackupList)),
        )
        .route(
            "/api/admin/backups/schedule",
            put(handle).layer(Extension(BackupSchedule)),
        )
        .route(
            "/api/admin/backups/telegram",
            get(handle).layer(Extension(BackupTelegram)),
        )
        .route(
            "/api/admin/backups/telegram",
            put(handle).layer(Extension(SaveBackupTelegram)),
        )
        .route(
            "/api/admin/bundle",
            post(handle)
                .layer::<_, std::convert::Infallible>(Extension(ImportBundle))
                .layer(DefaultBodyLimit::max(5 * 1024 * 1024 + 65536)),
        )
        .route(
            "/api/admin/bundle",
            get(handle).layer(Extension(ExportBundle)),
        )
        .route(
            "/api/admin/settings/export",
            get(handle).layer(Extension(ExportSettings)),
        )
        .route(
            "/api/admin/staff",
            post(handle).layer(Extension(CreateStaff)),
        )
        .route(
            "/api/admin/staff/{staff_id}",
            axum::routing::patch(handle).layer(Extension(EditStaff)),
        )
        .route(
            "/api/admin/install-brand/{target}",
            get(handle).layer(Extension(Brand)),
        )
        .route(
            "/api/admin/system/crons",
            get(handle).layer(Extension(Crons)),
        )
        .route(
            "/api/admin/migration/last",
            get(handle).layer(Extension(MigrationLast)),
        )
        .route(
            "/api/admin/resellers",
            get(handle).layer(Extension(ResellerDirectory)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/hub",
            get(handle).layer(Extension(Hub)),
        )
        .route("/api/admin/my/hub", get(handle).layer(Extension(OwnHub)))
        .route(
            "/api/admin/sub-resellers",
            get(handle).layer(Extension(SubResellers)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/billing",
            get(handle).layer(Extension(Billing)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/billing.csv",
            get(handle).layer(Extension(BillingCsv)),
        )
        .route(
            "/api/admin/my/billing",
            get(handle).layer(Extension(OwnBilling)),
        )
        .route(
            "/api/admin/my/billing.csv",
            get(handle).layer(Extension(OwnBillingCsv)),
        )
        .route(
            "/api/admin/partner-bots/network/leaderboard",
            get(handle).layer(Extension(Leaderboard)),
        )
        .route(
            "/api/admin/customer-bots/feature-defaults",
            get(handle).layer(Extension(Defaults)),
        )
        .route(
            "/api/admin/customer-bots/{shop_id}/features",
            get(handle).layer(Extension(Features)),
        )
        .route(
            "/api/admin/partner-bots",
            get(handle).layer(Extension(Partners)),
        )
        .route(
            "/api/admin/partner-bots/{shop_id}",
            get(handle).layer(Extension(Partner)),
        )
        .route(
            "/api/admin/partner-bots/network/presets",
            get(handle).layer(Extension(Presets)),
        )
        .route(
            "/api/admin/partner-bots/network/applications",
            get(handle).layer(Extension(Applications)),
        )
        .route(
            "/api/admin/partner-bots/network/payout-requests",
            get(handle).layer(Extension(Payouts)),
        )
        .route(
            "/api/admin/partner-bots/network/tickets",
            get(handle).layer(Extension(PartnerTickets)),
        )
        .route(
            "/api/admin/partner-bots/network/tickets/{ticket_id}",
            get(handle).layer(Extension(PartnerTicket)),
        )
        .route("/api/admin/texts", get(handle).layer(Extension(Texts)))
        .route(
            "/api/admin/foxima/temp-texts",
            get(handle).layer(Extension(TempTexts)),
        )
        .route(
            "/api/admin/message-variables",
            get(handle).layer(Extension(Variables)),
        )
        .route(
            "/api/admin/button-looks",
            get(handle).layer(Extension(Looks)),
        )
        .route(
            "/api/admin/quick-links",
            get(handle).layer(Extension(Links)),
        )
        .route(
            "/api/admin/announcements",
            get(handle).layer(Extension(Announcements)),
        )
        .route(
            "/api/admin/settings",
            get(handle).layer(Extension(Settings)),
        )
        .route(
            "/api/admin/foxima/settings",
            get(handle).layer(Extension(FxSettings)),
        )
        .route(
            "/api/admin/foxima/settings",
            axum::routing::patch(handle).layer(Extension(PatchFxSettings)),
        )
        .route(
            "/api/admin/foxima/file-rules",
            get(handle).layer(Extension(Files)),
        )
        .route(
            "/api/admin/foxima/shelves",
            get(handle).layer(Extension(Shelves)),
        )
        .route(
            "/api/admin/foxima/test-overrides",
            get(handle).layer(Extension(Overrides)),
        )
        .route(
            "/api/admin/foxima/section-media",
            get(handle).layer(Extension(Media)),
        )
        .route(
            "/api/admin/foxima/card-rules",
            get(handle).layer(Extension(Cards)),
        )
        .route(
            "/api/admin/foxima/telemetry",
            get(handle).layer(Extension(Telemetry)),
        )
        .route(
            "/api/admin/foxima/card-deposits",
            get(handle).layer(Extension(Deposits)),
        )
        .route(
            "/api/admin/foxima/disputes",
            get(handle).layer(Extension(Disputes)),
        )
        .route(
            "/api/admin/foxima/tronado-disputes",
            get(handle).layer(Extension(Tronado)),
        )
        .route(
            "/api/admin/foxima/trust-queue",
            get(handle).layer(Extension(TrustQueue)),
        )
        .route(
            "/api/admin/channels",
            get(handle).layer(Extension(Channels)),
        )
        .route(
            "/api/admin/partner-bots/installs/{install_id}",
            get(handle).layer(Extension(PartnerInstall)),
        )
        .route(
            "/api/admin/partner-bots/{shop_id}/clone-plans",
            post(handle).layer(Extension(CloneStarter)),
        )
        .route(
            "/api/admin/system/maintenance/clear-cache",
            post(handle).layer(Extension(ClearCache)),
        )
        .route(
            "/api/admin/connection",
            get(handle).layer(Extension(ConnectionHealth)),
        )
        .route(
            "/api/admin/account-plans/roles/{panel_id}",
            get(handle).layer(Extension(AccountRoles)),
        )
        .route("/api/admin/desk", get(handle).layer(Extension(SellerDesk)))
        .route(
            "/api/admin/desk/expiring",
            get(handle).layer(Extension(Expiring)),
        )
        .route(
            "/api/admin/panels/{panel_id}/test",
            post(handle).layer(Extension(PanelTest)),
        )
        .route(
            "/api/admin/panels/{panel_id}/check",
            post(handle).layer(Extension(PanelCheck)),
        )
        .route(
            "/api/admin/panels/{panel_id}/options",
            get(handle).layer(Extension(PanelOptions)),
        )
        .route(
            "/api/admin/plans/panel-options/{panel_id}",
            get(handle).layer(Extension(PlanOptions)),
        )
        .route(
            "/api/admin/panels/{panel_id}/admins",
            get(handle).layer(Extension(PanelAdmins)),
        )
        .route("/api/admin/panels", get(handle).layer(Extension(Panels)))
        .route("/api/admin/domains", get(handle).layer(Extension(Domains)))
        .route(
            "/api/admin/domains",
            post(handle).layer(Extension(AddDomain)),
        )
        .route(
            "/api/admin/domains/{domain_id}",
            delete(handle).layer(Extension(RemoveDomain)),
        )
        .route(
            "/api/admin/domains/links",
            put(handle).layer(Extension(LinkDomain)),
        )
        .route(
            "/api/admin/customers/{customer_id}/own-bot/expiry",
            post(handle).layer(Extension(OwnExpiry)),
        )
        .route(
            "/api/admin/customers/{customer_id}/own-bot/hold",
            post(handle).layer(Extension(OwnHold)),
        )
        .route(
            "/api/admin/customers/{customer_id}/message",
            post(handle).layer(Extension(CustomerMessage)),
        )
        .route(
            "/api/admin/partner-bots/network/broadcast-owners",
            post(handle).layer(Extension(NotifyOwners)),
        )
        .route(
            "/api/admin/customers/{customer_id}/own-bot",
            get(handle).layer(Extension(OwnDetails)),
        )
        .route(
            "/api/admin/customers/{customer_id}/own-bot",
            delete(handle).layer(Extension(OwnDisconnect)),
        )
        .route(
            "/api/admin/customers/{customer_id}/own-bot/admins",
            post(handle).layer(Extension(OwnAdd)),
        )
        .route(
            "/api/admin/customers/{customer_id}/own-bot/admins/{telegram_id}",
            delete(handle).layer(Extension(OwnRemove)),
        )
        .route(
            "/api/admin/partner-bots/{shop_id}/webhook",
            get(handle).layer(Extension(PartnerHook)),
        )
        .route(
            "/api/admin/partner-bots/{shop_id}/webhook/repoint",
            post(handle).layer(Extension(PointPartner)),
        )
        .route(
            "/api/admin/customers/{customer_id}/own-bot/webhook",
            get(handle).layer(Extension(OwnHook)),
        )
        .route(
            "/api/admin/customers/{customer_id}/own-bot/webhook/repoint",
            post(handle).layer(Extension(PointOwn)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/bot/webhook",
            get(handle).layer(Extension(ResellerHook)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/bot/webhook/repoint",
            post(handle).layer(Extension(PointReseller)),
        )
        .route(
            "/api/admin/my-bot/webhook",
            get(handle).layer(Extension(MyHook)),
        )
        .route(
            "/api/admin/my-bot/webhook/repoint",
            post(handle).layer(Extension(PointMine)),
        )
        .route("/api/admin/my-bot", get(handle).layer(Extension(MyBot)))
        .route(
            "/api/admin/my-bot",
            delete(handle).layer(Extension(DisconnectBot)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/bot",
            get(handle).layer(Extension(ResellerBot)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/bot/stop",
            post(handle).layer(Extension(StopBot)),
        )
        .route(
            "/api/admin/resellers/{profile_id}/bot/allow",
            post(handle).layer(Extension(AllowBot)),
        )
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
            "/api/admin/lotteries",
            get(handle).layer(Extension(Lotteries)),
        )
        .route(
            "/api/admin/lotteries/{lottery_id}/standings",
            get(handle).layer(Extension(Standings)),
        )
        .route(
            "/api/admin/tools/gift",
            get(handle).layer(Extension(GiftPreview)),
        )
        .route(
            "/api/admin/tools/trial-reset/preview",
            get(handle).layer(Extension(TrialPreview)),
        )
        .route(
            "/api/admin/tools/reseller-ranking",
            get(handle).layer(Extension(Ranking)),
        )
        .route(
            "/api/admin/tools/service-gift",
            get(handle).layer(Extension(ServicePreview)),
        )
        .route(
            "/api/admin/broadcasts/audience",
            get(handle).layer(Extension(Audience)),
        )
        .route(
            "/api/admin/broadcasts/targeted/audience",
            get(handle).layer(Extension(TargetAudience)),
        )
        .route(
            "/api/admin/reports/sales",
            get(handle).layer(Extension(Sales)),
        )
        .route(
            "/api/admin/reports/sales.csv",
            get(handle).layer(Extension(SalesCsv)),
        )
        .route(
            "/api/admin/reports/funnel",
            get(handle).layer(Extension(Funnel)),
        )
        .route(
            "/api/admin/reports/top-customers",
            get(handle).layer(Extension(TopCustomers)),
        )
        .route(
            "/api/admin/referrals/leaderboard",
            get(handle).layer(Extension(ReferralRank)),
        )
        .route(
            "/api/admin/customers/{customer_id}",
            get(handle).layer(Extension(CustomerDetail)),
        )
        .route(
            "/api/admin/customer-bots",
            get(handle).layer(Extension(CustomerBots)),
        )
        .route(
            "/api/admin/customer-bots/{shop_id}/logs",
            get(handle).layer(Extension(BotLogs)),
        )
        .route(
            "/api/admin/customer-bots/{shop_id}/logs.csv",
            get(handle).layer(Extension(BotCsv)),
        )
        .route(
            "/api/admin/my-bot/logs",
            get(handle).layer(Extension(MyLogs)),
        )
        .route(
            "/api/admin/my-bot/logs.csv",
            get(handle).layer(Extension(MyCsv)),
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
    let router = router.route(
        "/api/admin/manual-sales",
        get(handle).layer(Extension(Inventory)),
    );
    let router = router.route(
        "/api/admin/plans/{plan_id}/stock",
        get(handle).layer(Extension(ListStock)),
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
            "/api/admin/channels/check",
            post(handle).layer(Extension(CheckChannel)),
        )
        .route(
            "/api/admin/channels/verify",
            post(handle).layer(Extension(VerifyChannels)),
        )
        .route(
            "/api/admin/channels/forced",
            post(handle).layer(Extension(AddForced)),
        )
        .route(
            "/api/admin/channels/trust",
            post(handle).layer(Extension(AddTrust)),
        )
        .route(
            "/api/admin/channels/logs/auto-setup",
            post(handle).layer(Extension(SetupTopics)),
        )
        .route(
            "/api/admin/channels/logs/{row_id}/test",
            post(handle).layer(Extension(TestTopic)),
        )
        .route(
            "/api/admin/texts/{locale}/{key}/preview",
            post(handle).layer(Extension(PreviewText)),
        )
        .route(
            "/api/admin/payments/batch/old-receipts",
            post(handle).layer(Extension(OldReceipts)),
        )
        .route(
            "/api/admin/payments/{payment_id}/approve",
            post(handle).layer(Extension(ApprovePayment)),
        )
        .route(
            "/api/admin/payments/{payment_id}/reject",
            post(handle).layer(Extension(RejectPayment)),
        )
        .route(
            "/api/admin/system/crons/{name}",
            put(handle).layer(Extension(UpdateCron)),
        )
        .route(
            "/api/admin/system/crons/{name}/run",
            post(handle).layer(Extension(RunCron)),
        )
        .route(
            "/api/admin/partner-bots/network/presets",
            post(handle).layer(Extension(CreatePreset)),
        )
        .route(
            "/api/admin/partner-bots/network/applications/{app_id}/reject",
            post(handle).layer(Extension(RejectApp)),
        )
        .route(
            "/api/admin/partner-bots/network/payout-requests/{req_id}/reject",
            post(handle).layer(Extension(RejectPay)),
        )
        .route(
            "/api/admin/partner-bots/network/payout-requests/{req_id}/approve",
            post(handle).layer(Extension(ApprovePay)),
        )
        .route(
            "/api/admin/partner-bots/network/tickets/{ticket_id}/reply",
            post(handle).layer(Extension(PartnerReply)),
        )
        .route(
            "/api/admin/partner-bots/{shop_id}/payouts",
            post(handle).layer(Extension(ManualPay)),
        )
        .route(
            "/api/admin/partner-bots/{shop_id}/panels/{binding_id}/quota",
            post(handle).layer(Extension(Quota)),
        )
        .route(
            "/api/admin/customer-bots/{shop_id}/features/reset",
            post(handle).layer(Extension(ResetFeatures)),
        )
        .route(
            "/api/admin/partner-bots/network/tickets/{ticket_id}/close",
            post(handle).layer(Extension(PartnerClose)),
        )
        .route(
            "/api/admin/customer-bots/{shop_id}/features",
            put(handle).layer(Extension(SaveFeatures)),
        )
        .route(
            "/api/admin/customer-bots/feature-defaults",
            put(handle).layer(Extension(SaveDefaults)),
        )
        .route(
            "/api/admin/partner-bots/network/presets/{preset_id}",
            put(handle).layer(Extension(UpdatePreset)),
        )
        .route(
            "/api/admin/partner-bots/network/presets/{preset_id}",
            delete(handle).layer(Extension(DeletePreset)),
        )
        .route(
            "/api/admin/partner-bots/{shop_id}/panels/{binding_id}",
            axum::routing::patch(handle).layer(Extension(Binding)),
        )
        .route(
            "/api/admin/partner-bots/{shop_id}",
            axum::routing::patch(handle).layer(Extension(EditPartner)),
        )
        .route(
            "/api/admin/texts/reset",
            post(handle).layer(Extension(ResetTexts)),
        )
        .route(
            "/api/admin/foxima/temp-texts",
            post(handle).layer(Extension(SaveTemp)),
        )
        .route(
            "/api/admin/foxima/temp-texts/{item_id}/revert",
            post(handle).layer(Extension(RevertTemp)),
        )
        .route(
            "/api/admin/foxima/rich-table/preview",
            post(handle).layer(Extension(PreviewTable)),
        )
        .route(
            "/api/admin/announcements",
            post(handle).layer(Extension(Publish)),
        )
        .route(
            "/api/admin/announcements/{row_id}/revoke",
            post(handle).layer(Extension(Revoke)),
        )
        .route(
            "/api/admin/texts/{locale}/{key}",
            put(handle).layer(Extension(SaveText)),
        )
        .route(
            "/api/admin/texts/{locale}/{key}",
            delete(handle).layer(Extension(ResetText)),
        )
        .route(
            "/api/admin/foxima/file-rules",
            post(handle).layer(Extension(AddFile)),
        )
        .route(
            "/api/admin/foxima/shelves",
            post(handle).layer(Extension(AddShelf)),
        )
        .route(
            "/api/admin/foxima/shelves/{shelf_id}/items",
            post(handle).layer(Extension(AddItems)),
        )
        .route(
            "/api/admin/foxima/shelves/maps",
            post(handle).layer(Extension(AddMap)),
        )
        .route(
            "/api/admin/foxima/test-overrides",
            post(handle).layer(Extension(SetOverride)),
        )
        .route(
            "/api/admin/foxima/card-rules",
            post(handle).layer(Extension(AddCard)),
        )
        .route(
            "/api/pay/foxima/tronado-dispute/{shop_id}",
            post(dispute::receive).layer(DefaultBodyLimit::max(512 * 1024)),
        )
        .route(
            "/api/webhooks/panel/{panel_id}",
            post(panel_webhook::receive).layer(DefaultBodyLimit::max(512 * 1024)),
        )
        .route(
            "/api/admin/panels/{panel_id}/webhook",
            post(handle).layer(Extension(RotatePanelSecret)),
        )
        .route(
            "/api/sms/card/{shop_id}",
            post(sms::receive).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/api/admin/foxima/card-deposits/{deposit_id}/attach",
            post(handle).layer(Extension(AttachDeposit)),
        )
        .route(
            "/api/admin/foxima/card-deposits/{deposit_id}/ignore",
            post(handle).layer(Extension(IgnoreDeposit)),
        )
        .route(
            "/api/admin/foxima/section-media/{section_id}",
            put(handle).layer(Extension(SetMedia)),
        )
        .route(
            "/api/admin/foxima/file-rules/{rule_id}",
            delete(handle).layer(Extension(DeleteFile)),
        )
        .route(
            "/api/admin/foxima/test-overrides/{override_id}",
            delete(handle).layer(Extension(DeleteOverride)),
        )
        .route(
            "/api/admin/foxima/section-media/{section_id}",
            delete(handle).layer(Extension(DeleteMedia)),
        )
        .route(
            "/api/admin/foxima/card-rules/{rule_id}",
            delete(handle).layer(Extension(DeleteCard)),
        )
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
            "/api/admin/lotteries",
            post(handle).layer(Extension(CreateLottery)),
        )
        .route(
            "/api/admin/lotteries/{lottery_id}/prizes",
            put(handle).layer(Extension(LotteryPrizes)),
        )
        .route(
            "/api/admin/lotteries/{lottery_id}/{action}",
            post(handle).layer(Extension(LotteryAction)),
        )
        .route(
            "/api/admin/tools/gift",
            post(handle).layer(Extension(SendGift)),
        )
        .route(
            "/api/admin/tools/trial-reset",
            post(handle).layer(Extension(ResetTrial)),
        )
        .route(
            "/api/admin/tools/plan-prices",
            post(handle).layer(Extension(PlanPrices)),
        )
        .route(
            "/api/admin/tools/unpin-all",
            post(handle).layer(Extension(Unpin)),
        )
        .route(
            "/api/admin/tools/service-gift",
            post(handle).layer(Extension(ServiceGift)),
        )
        .route(
            "/api/admin/broadcasts",
            post(handle).layer(Extension(SendBroadcast)),
        )
        .route(
            "/api/admin/broadcasts/test",
            post(handle).layer(Extension(TestBroadcast)),
        )
        .route(
            "/api/admin/broadcasts/targeted",
            post(handle).layer(Extension(SendTargeted)),
        )
        .route(
            "/api/admin/broadcasts/{broadcast_id}/retry",
            post(handle).layer(Extension(RetryBroadcast)),
        )
        .route("/api/admin/plans", post(handle).layer(Extension(SavePlan)))
        .route(
            "/api/admin/plans/{row_id}",
            put(handle).layer(Extension(SavePlan)),
        )
        .route(
            "/api/admin/plans/{row_id}",
            delete(handle).layer(Extension(ArchivePlan)),
        )
        .route(
            "/api/admin/account-plans",
            post(handle).layer(Extension(SaveAccountPlan)),
        )
        .route(
            "/api/admin/account-plans/{row_id}",
            put(handle).layer(Extension(SaveAccountPlan)),
        )
        .route(
            "/api/admin/account-plans/{row_id}",
            delete(handle).layer(Extension(ArchiveAccountPlan)),
        )
        .route(
            "/api/admin/plans/{row_id}/clone",
            post(handle).layer(Extension(ClonePlan)),
        )
        .route(
            "/api/admin/customers",
            post(handle).layer(Extension(CreateCustomer)),
        )
        .route(
            "/api/admin/customers/bulk",
            post(handle).layer(Extension(BulkCustomers)),
        )
        .route(
            "/api/admin/customers/{customer_id}/ban",
            post(handle).layer(Extension(BanCustomer)),
        )
        .route(
            "/api/admin/customers/{customer_id}/adjust",
            post(handle).layer(Extension(AdjustWallet)),
        )
        .route(
            "/api/admin/customers/{customer_id}",
            delete(handle).layer(Extension(RemoveCustomer)),
        )
        .route(
            "/api/admin/orders/{order_id}/retry",
            post(handle).layer(Extension(RetryOrder)),
        )
        .route(
            "/api/admin/orders/{order_id}/mark-delivered",
            post(handle).layer(Extension(Delivered)),
        )
        .route(
            "/api/admin/discounts/bulk",
            post(handle).layer(Extension(BulkDiscount)),
        )
        .route(
            "/api/admin/gift-codes/bulk",
            post(handle).layer(Extension(BulkGift)),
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
            "/api/admin/tickets",
            post(handle).layer(Extension(TicketOpen)),
        )
        .route(
            "/api/admin/tickets/{id}/close",
            post(handle).layer(Extension(TicketClose)),
        )
        .route(
            "/api/admin/tickets/{id}/resolve",
            post(handle).layer(Extension(TicketResolve)),
        )
        .route(
            "/api/admin/tickets/{id}/reply",
            post(handle).layer(Extension(TicketReply)),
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
        .route(
            "/api/admin/stock/{item_id}",
            get(handle).layer(Extension(ShowStock)),
        )
        .route(
            "/api/admin/stock/{item_id}",
            delete(handle).layer(Extension(DeleteStock)),
        )
        .route(
            "/api/admin/manual-sales/{item_id}/content",
            get(handle).layer(Extension(StockContent)),
        )
        .route(
            "/api/admin/manual-sales/bulk",
            post(handle).layer(Extension(BulkStock)),
        )
        .route(
            "/api/admin/manual-sales/mapping/{plan_id}",
            put(handle).layer(Extension(StockMapping)),
        )
        .route(
            "/api/admin/manual-sales/national/{panel_id}",
            put(handle).layer(Extension(NationalSwitch)),
        )
        .layer(DefaultBodyLimit::max(65536))
        .route(
            "/api/admin/tickets/{id}/attachments",
            post(handle)
                .layer::<_, std::convert::Infallible>(Extension(TicketFile))
                .layer(DefaultBodyLimit::max(crate::mini::media::MAX)),
        )
        .route(
            "/api/admin/install-brand/{target}",
            post(handle)
                .layer::<_, std::convert::Infallible>(Extension(SaveBrand))
                .layer(DefaultBodyLimit::max(2 * 1024 * 1024 + 65536)),
        )
        .route(
            "/api/admin/manual-sales/import",
            post(handle)
                .layer::<_, std::convert::Infallible>(Extension(ImportStock))
                .layer(DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route(
            "/api/admin/plans/{plan_id}/stock",
            post(handle)
                .layer::<_, std::convert::Infallible>(Extension(AddStock))
                .layer(DefaultBodyLimit::max(12_001_024)),
        )
}
async fn handle(
    State(app): State<App>,
    Extension(op): Extension<Op>,
    headers: HeaderMap,
    Path(params): Path<HashMap<String, String>>,
    Query(query): Query<HashMap<String, String>>,
    bytes: Bytes,
) -> Response {
    let binding = match params
        .get("binding_id")
        .or_else(|| params.get("telegram_id"))
        .map(|v| v.parse::<i64>())
        .transpose()
    {
        Ok(v) => v,
        Err(_) => return sessions::invalid(&headers, &["binding_id"]),
    };
    let id = match params
        .get("shop_id")
        .or_else(|| params.get("customer_id"))
        .or_else(|| params.get("lottery_id"))
        .or_else(|| params.values().next())
        .filter(|_| {
            !matches!(
                op,
                BackupVerify
                    | BackupDelete
                    | BackupDownload
                    | PartnerInstall
                    | Brand
                    | SaveBrand
                    | UpdateCron
                    | RunCron
                    | DeleteButtons
                    | SetMedia
                    | DeleteMedia
                    | SaveText
                    | PreviewText
                    | ResetText
            )
        })
        .map(|s| s.parse::<i64>())
        .transpose()
    {
        Ok(v) => v,
        Err(_) => return sessions::invalid(&headers, &["id"]),
    };
    let mut limit = if op == Standings { 50 } else { 25 };
    let mut offset = 0;
    if matches!(op, Standings | Discounts | Gifts | Broadcasts | Failures) {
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
    if op == Announcements {
        limit = query.get("limit").map_or(20, |v| v.parse().unwrap_or(-1));
        if !(1..=50).contains(&limit) {
            return sessions::invalid(&headers, &["limit"]);
        }
        if let Some(v) = query.get("before") {
            offset = v.parse().unwrap_or(-1);
            if offset <= 0 {
                return sessions::invalid(&headers, &["before"]);
            }
        }
    }
    let mut body = Value::Null;
    if op == SaveBrand {
        body = match brand::form(&headers, bytes.clone()).await {
            Ok(v) => v,
            Err(status) => {
                return axum::response::IntoResponse::into_response((
                    status,
                    axum::Json(json!({"error":"install_image_invalid"})),
                ));
            }
        };
    } else if matches!(op, ResetTrial | RefundOrder)
        && (bytes.is_empty() || bytes.as_ref() == b"null")
    {
        body = json!({});
    } else if matches!(
        op,
        CreatePreset
            | RejectApp
            | RejectPay
            | ApprovePay
            | PartnerReply
            | ManualPay
            | Quota
            | SaveFeatures
            | SaveDefaults
            | UpdatePreset
            | Binding
            | EditPartner
            | SaveText
            | PreviewText
            | CheckChannel
            | AddForced
            | AddTrust
            | SetupTopics
            | ResetTexts
            | SaveTemp
            | PreviewTable
            | OwnHold
            | OwnExpiry
            | NotifyOwners
            | CustomerMessage
            | OwnAdd
            | RequestUpdate
            | BulkPrice
            | SuspendReseller
            | SaveProfile
            | DecideReseller
            | AddSub
            | EditSub
            | ResolveDispute
            | Publish
            | AddFile
            | AddMap
            | AddShelf
            | SetOverride
            | SetMedia
            | AddItems
            | AddCard
            | Save(_)
            | Price
            | ImportStock
            | BulkStock
            | StockMapping
            | NationalSwitch
            | CreateCustomer
            | BulkCustomers
            | BanCustomer
            | AdjustWallet
            | Delivered
            | AddStock
            | SavePlan
            | SaveAccountPlan
            | SendGift
            | ResetTrial
            | PlanPrices
            | ServiceGift
            | TestBroadcast
            | SendBroadcast
            | SendTargeted
            | CreateLottery
            | LotteryPrizes
            | BulkGift
            | BulkDiscount
            | SaveGift
            | SaveDiscount
            | Update
            | CloneStarter
            | CreateStaff
            | RecordSettlement
            | AttachDeposit
            | VoidPayment
            | RefundOrder
            | SaveBackupTelegram
            | BackupSchedule
            | EditStaff
            | AddDomain
            | LinkDomain
            | Note
            | TicketOpen
            | TicketResolve
            | TicketReply
            | OldReceipts
            | RejectPayment
            | PatchFxSettings
            | UpdateCron
            | SaveButtons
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
    let archive = std::sync::Mutex::new(None);
    let req = Request {
        archive: &archive,
        app: &app,
        upload: matches!(op, TicketFile | ImportBundle).then_some((&headers, &bytes)),
        report_profile: None,
        query: &query,
        op,
        id,
        body: &body,
        locale: params.get("locale").map(String::as_str),
        text_key: params
            .get("key")
            .or_else(|| params.get("install_id"))
            .or_else(|| params.get("target"))
            .or_else(|| params.get("name"))
            .map(String::as_str),
        binding,
        set_id: params
            .get("set_id")
            .or_else(|| params.get("action"))
            .or_else(|| params.get("section_id"))
            .map(String::as_str),
        status: query.get("status").map(String::as_str),
        cid: sessions::request_id(&headers),
        limit,
        offset,
    };
    sessions::response(&app, &headers, Action::ManageShop(req)).await
}
impl Request<'_> {
    pub fn parent_only(self) -> bool {
        matches!(
            self.op,
            NotifyOwners
                | PartnerHook
                | PointPartner
                | CloneStarter
                | PartnerInstall
                | Defaults
                | Features
                | Partners
                | Partner
                | Presets
                | Applications
                | Payouts
                | Leaderboard
                | PartnerTickets
                | PartnerTicket
                | CreatePreset
                | RejectApp
                | RejectPay
                | ApprovePay
                | PartnerReply
                | ManualPay
                | Quota
                | ResetFeatures
                | PartnerClose
                | SaveFeatures
                | SaveDefaults
                | UpdatePreset
                | Binding
                | EditPartner
                | DeletePreset
        )
    }
    pub fn for_reseller(mut self, id: i64) -> Result<Self> {
        if !matches!(
            self.op,
            SellerDesk
                | Expiring
                | MyHook
                | PointMine
                | MyBot
                | DisconnectBot
                | TicketOpen
                | TicketReply
                | TicketFile
                | TicketClose
                | TicketResolve
                | Sales
                | SalesCsv
                | TopCustomers
                | Funnel
                | MyLogs
                | MyCsv
                | OwnSettle
                | AddSub
                | EditSub
                | OwnBilling
                | OwnBillingCsv
                | OwnHub
                | SubResellers
        ) {
            return Err(Failure::Forbidden);
        }
        self.report_profile = Some(id);
        Ok(self)
    }
    pub fn is_download(self) -> bool {
        matches!(self.op, ExportBundle | BackupDownload | LogDownload) || self.csv()
    }
    fn csv(self) -> bool {
        matches!(
            self.op,
            SalesCsv | BotCsv | MyCsv | BillingCsv | OwnBillingCsv
        )
    }
    fn number(self, key: &'static str, default: i64) -> Result<i64> {
        self.query.get(key).map_or(Ok(default), |v| {
            v.parse().map_err(|_| Failure::Invalid(vec![key]))
        })
    }
    pub fn download(self, body: Value) -> Response {
        if self.op == ExportBundle {
            return bundle::download(body);
        }
        if self.op == LogDownload {
            return masked_logs::download(body);
        }
        if self.op == BackupDownload {
            return backups::download(self, body);
        }
        if matches!(self.op, BillingCsv | OwnBillingCsv) {
            billing::download(body)
        } else if self.op == SalesCsv {
            analytics::download(body)
        } else {
            bots::download(body, self.op == MyCsv)
        }
    }
    pub fn created(self) -> bool {
        self.op == CreatePreset
    }
    pub fn long_operation(self) -> bool {
        matches!(
            self.op,
            NotifyOwners | ImportBundle | VerifyChannels | SetupTopics
        )
    }
    pub fn uses_network(self) -> bool {
        matches!(
            self.op,
            CustomerMessage
                | AccountRoles
                | PanelOptions
                | PlanOptions
                | PanelAdmins
                | PanelCheck
                | PanelTest
                | AddTrust
                | AddForced
                | PreviewText
                | TestTopic
                | TestBroadcast
                | CheckChannel
                | OwnDisconnect
                | OwnExpiry
                | PartnerHook
                | PointPartner
                | ResellerHook
                | PointReseller
                | OwnHook
                | PointOwn
                | MyHook
                | PointMine
        )
    }
    pub fn verifies_backup(self) -> bool {
        self.op == BackupVerify
    }
    pub fn hashes_password(self) -> bool {
        matches!(self.op, CreateStaff | EditStaff) && self.body["password"].is_string()
    }
    pub fn audited_view(self) -> bool {
        matches!(
            self.op,
            ExportBundle | BackupDownload | ExportSettings | ShowStock | StockContent
        )
    }
    pub fn writes(self) -> bool {
        !matches!(
            self.op,
            PartnerInstall
                | Defaults
                | Features
                | Partners
                | Partner
                | Presets
                | Applications
                | Payouts
                | Leaderboard
                | PartnerTickets
                | PartnerTicket
                | Texts
                | TempTexts
                | Variables
                | Looks
                | Links
                | GiftPreview
                | TrialPreview
                | Ranking
                | ServicePreview
                | Audience
                | TargetAudience
                | Sales
                | SalesCsv
                | Funnel
                | TopCustomers
                | ReferralRank
                | CustomerBots
                | BotLogs
                | BotCsv
                | MyLogs
                | MyCsv
                | ResellerDirectory
                | Billing
                | BillingCsv
                | OwnBilling
                | OwnBillingCsv
                | Hub
                | OwnHub
                | SubResellers
                | CustomerDetail
                | Inventory
                | ListStock
                | Lotteries
                | Standings
                | Announcements
                | Settings
                | FxSettings
                | UpdateStatus
                | BackupList
                | BackupTelegram
                | Files
                | Shelves
                | Overrides
                | Media
                | Cards
                | Brand
                | Crons
                | MigrationLast
                | Telemetry
                | Deposits
                | Disputes
                | LogFiles
                | LogRead
                | LogDownload
                | Tronado
                | TrustQueue
                | Discounts
                | Gifts
                | DiscountUses
                | GiftUses
                | Buttons
                | Broadcasts
                | Failures
                | Channels
                | PartnerHook
                | MyHook
                | ResellerHook
                | OwnHook
                | OwnDetails
                | MyBot
                | ResellerBot
                | Domains
                | Panels
                | ConnectionHealth
                | AccountRoles
                | PanelOptions
                | PlanOptions
                | PanelAdmins
                | SellerDesk
                | Expiring
                | Claims
                | Cancellations
                | Stuck
        )
    }
    pub fn allowed(self, permissions: &[&str]) -> bool {
        if self.parent_only() {
            return permissions.contains(&"resellers.manage");
        }
        let key = match self.op {
            PatchFxSettings | ClearCache | ExportSettings | CheckChannel | VerifyChannels
            | AddForced | AddTrust | SetupTopics | TestTopic => "settings.write",
            CreateStaff | EditStaff => "staff.manage",
            VoidPayment | ConfirmVoid | RefundOrder | ConfirmRefund | RecordSettlement => {
                "payments.refund"
            }
            UpdateStatus | RequestUpdate | CancelUpdate | BackupVerify | BackupStart
            | ImportBundle | ExportBundle | BackupDownload | BackupDelete | BackupList
            | BackupTelegram | BackupSchedule | SaveBackupTelegram => "backups.manage",
            RotatePanelSecret | AddDomain | LinkDomain | RemoveDomain => "panels.secrets",
            MyHook | PointMine | MyBot | DisconnectBot => "resellers.bot",
            OwnHold | OwnExpiry | OwnDetails | OwnDisconnect | OwnAdd | OwnRemove
            | NotifyOwners | PartnerHook | PointPartner | ResellerHook | PointReseller
            | OwnHook | PointOwn | ResellerBot | StopBot | AllowBot => "resellers.manage",
            OldReceipts if !permissions.contains(&"payments.read") => return false,
            OldReceipts | RejectPayment | ApprovePayment => "payments.review",
            Brand | SaveBrand | UpdateCron | RunCron => "settings.write",
            Crons => "settings.read",
            MigrationLast => "backups.manage",
            Texts | SaveText | ResetTexts | ResetText | PreviewText => "texts.write",
            GiftPreview | SendGift => "wallet.adjust",
            ResetTrial | TrialPreview => "settings.write",
            ServicePreview | ServiceGift => "services.write",
            Ranking => "resellers.manage",
            CustomerMessage | CreateCustomer => "customers.write",
            RemoveCustomer | BulkCustomers | BanCustomer => "customers.ban",
            AdjustWallet => "wallet.adjust",
            Delivered | RetryOrder => "services.write",
            BillNow | SettleDebt | SuspendReseller | CustomerBots | BotLogs | BotCsv | Billing
            | BillingCsv | Hub | ResellerDirectory => "resellers.manage",
            SaveProfile | DecideReseller => "resellers.manage",
            OwnSettle | OwnBilling | OwnBillingCsv | OwnHub => "dashboard.view",
            AddSub | EditSub | SubResellers => "resellers.sub",
            MyLogs | MyCsv => "resellers.bot",
            CustomerDetail => "customers.read",
            Inventory => "catalog.read",
            StockMapping | NationalSwitch if !permissions.contains(&"panels.write") => {
                return false;
            }
            ImportStock | BulkStock | StockContent | StockMapping | NationalSwitch | ListStock
            | ShowStock | AddStock | DeleteStock | PlanPrices | SavePlan | ArchivePlan
            | ClonePlan => "catalog.write",
            SellerDesk | Expiring => "services.create",
            AccountRoles | SaveAccountPlan | ArchiveAccountPlan => "resellers.manage",
            Sales | SalesCsv | TopCustomers | Funnel => "reports.read",
            ReferralRank => "customers.read",
            TempTexts | Variables | Looks | Links | PreviewTable => "settings.read",
            SaveTemp | RevertTemp => "settings.write",
            Announcements | Publish | Revoke => "broadcast.send",
            Save(Location | Category) | Remove(Location | Category) => "catalog.write",
            Save(Group) | Price => "resellers.manage",
            Save(_) | Remove(_) => "settings.write",
            PanelOptions | PanelAdmins | PanelTest => "panels.write",
            PlanOptions => "catalog.write",
            ConnectionHealth | Panels | PanelCheck => "panels.read",
            Channels | Domains | Settings | FxSettings | Files | Shelves | Overrides | Media
            | Cards | Telemetry | Deposits | Tronado | TrustQueue => "settings.read",
            LogFiles | LogRead | LogDownload => "audit.read",
            BulkPrice => "catalog.write",
            ResolveDispute => "services.write",
            Disputes | SetOverride | DeleteOverride => "services.write",
            AddShelf | AddItems | AddMap => "catalog.write",
            AddFile | DeleteFile | AddCard | DeleteCard | SetMedia | DeleteMedia
            | AttachDeposit | IgnoreDeposit => "settings.write",
            Claims | Cancellations => "services.write",
            Stuck => "orders.read",
            TicketOpen | TicketReply | TicketFile | TicketClose | TicketResolve | Note | Reopen
            | Update => "tickets.reply",
            BulkGift | SaveGift | RemoveGift if !permissions.contains(&"wallet.adjust") => {
                return false;
            }
            BulkGift | BulkDiscount | SaveGift | SaveDiscount | Discounts | Gifts
            | DiscountUses | GiftUses | RemoveDiscount | RemoveGift => "discounts.write",
            _ => "broadcast.send",
        };
        permissions.contains(&key)
    }
    pub async fn execute(
        self,
        db: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        shop: i64,
        staff: i64,
        locked: bool,
        grants: &[&str],
        off: &serde_json::Map<String, Value>,
    ) -> Result<Value> {
        if matches!(self.op, PanelTest | PanelCheck) {
            return panel_access::probe(
                db,
                shop,
                self.id.ok_or(Failure::NotFound)?,
                self.op,
                &self.app.cache,
            )
            .await;
        }
        if matches!(self.op, ApprovePayment) {
            return approve(db, shop, staff, self.id.ok_or(Failure::NotFound)?).await;
        }
        let mut ctx = Context {
            db,
            shop,
            staff,
            cid: self.cid,
        };
        match self.op {
            Defaults | Features | Partners | Partner | Presets | Applications | Payouts
            | Leaderboard | PartnerTickets | PartnerTicket | CreatePreset | RejectApp
            | RejectPay | ApprovePay | PartnerReply | ManualPay | Quota | ResetFeatures
            | PartnerClose | SaveFeatures | SaveDefaults | UpdatePreset | Binding | EditPartner
            | DeletePreset => partners::execute(&mut ctx, self).await,
            ResellerDirectory | Billing | BillingCsv | OwnBilling | OwnBillingCsv | Hub
            | OwnHub | SubResellers => billing::execute(&mut ctx, self).await,
            CustomerBots | BotLogs | BotCsv | MyLogs | MyCsv => bots::execute(&mut ctx, self).await,
            CustomerDetail => {
                detail::detail(
                    &mut ctx,
                    self.id.ok_or(Failure::NotFound)?,
                    grants.contains(&"payments.review"),
                )
                .await
            }
            CreateCustomer | BulkCustomers | BanCustomer | AdjustWallet | RemoveCustomer
            | RetryOrder | Delivered => {
                actions::execute(&mut ctx, self, grants.contains(&"customers.write")).await
            }
            Inventory | ImportStock | BulkStock | StockMapping | NationalSwitch => {
                stock::manual::execute(&mut ctx, self).await
            }
            ListStock | ShowStock | StockContent | AddStock | DeleteStock => {
                stock::execute(&mut ctx, self).await
            }
            SavePlan | ArchivePlan | ClonePlan | SaveAccountPlan | ArchiveAccountPlan => {
                plans::execute(&mut ctx, self).await
            }
            GiftPreview | TrialPreview | Ranking | ServicePreview | SendGift | ResetTrial
            | PlanPrices | Unpin | ServiceGift => tools::execute(&mut ctx, self).await,
            Audience | TargetAudience | SendBroadcast | SendTargeted | RetryBroadcast => {
                campaigns::execute(&mut ctx, self).await
            }
            Sales | SalesCsv | Funnel | TopCustomers | ReferralRank => {
                analytics::execute(&mut ctx, self).await
            }
            Lotteries | Standings | CreateLottery | LotteryPrizes | LotteryAction => {
                lotteries::execute(&mut ctx, self, grants.contains(&"customers.read")).await
            }
            Announcements | Publish | Revoke => announcements::execute(&mut ctx, self).await,
            Texts | SaveText | ResetTexts | ResetText | TempTexts | SaveTemp | RevertTemp
            | Variables | Looks | Links | PreviewTable => {
                messages::execute(&mut ctx, self, off).await
            }
            BackupVerify | BackupStart | BackupDownload | BackupDelete | BackupList
            | BackupTelegram | BackupSchedule | SaveBackupTelegram => {
                backups::handle(&mut ctx, self).await
            }
            VoidPayment | ConfirmVoid => voids::process(db, shop, staff, self).await,
            RefundOrder | ConfirmRefund => refunds::process(db, shop, staff, self).await,
            SaveProfile | DecideReseller | AddSub | EditSub => {
                profiles::execute(&mut ctx, self).await
            }
            BillNow | SettleDebt | OwnSettle | SuspendReseller => {
                metering::execute(db, shop, staff, self).await
            }
            RecordSettlement => settlement::record(db, shop, staff, self).await,
            AttachDeposit => sms::attach(&mut ctx, self).await,
            ImportBundle => import_bundle::apply(&mut ctx, self).await,
            ExportBundle => bundle::export(&mut ctx).await,
            ExportSettings => foxima::export(&mut ctx, self).await,
            Settings | FxSettings => foxima::settings(&mut ctx, self.op, off).await,
            PatchFxSettings => foxima::patch(&mut ctx, self.body).await,
            AddDomain | LinkDomain | RemoveDomain => infrastructure::domain(&mut ctx, self).await,
            MyBot | DisconnectBot | ResellerBot | StopBot | AllowBot => {
                infrastructure::resale(&mut ctx, self).await
            }
            ClearCache => infrastructure::clear(&mut ctx, self.app).await,
            CreateStaff | EditStaff => personnel::save(&mut ctx, self).await,
            CloneStarter => infrastructure::clone_starter(&mut ctx, self).await,
            PartnerHook | PointPartner | ResellerHook | PointReseller | OwnHook | PointOwn
            | MyHook | PointMine => hooks::execute(&mut ctx, self).await,
            OwnHold | OwnExpiry | OwnDetails | OwnDisconnect | OwnAdd | OwnRemove => {
                own::execute(&mut ctx, self).await
            }
            CustomerMessage | NotifyOwners => outreach::execute(&mut ctx, self).await,
            PartnerInstall => infrastructure::progress(&ctx, self).await,
            OldReceipts => actions::old_receipts(&mut ctx, self.body).await,
            ApprovePayment => unreachable!(),
            RejectPayment => {
                actions::reject_payment(&mut ctx, self.id.ok_or(Failure::NotFound)?, self.body)
                    .await
            }
            Brand | SaveBrand => brand::execute(&mut ctx, self).await,
            UpdateCron | RunCron => system::change(&mut ctx, self).await,
            MigrationLast | Crons => system::read(&mut ctx, self.op).await,
            LogFiles | LogRead | LogDownload => masked_logs::read(self).await,
            UpdateStatus | RequestUpdate | CancelUpdate => {
                updater::handle_update(&mut ctx, self).await
            }
            BulkPrice => foxima::prices(&mut ctx, self.body).await,
            ResolveDispute => foxima::resolve(&mut ctx, self).await,
            Files | Shelves | Overrides | Media | Cards | Telemetry | Deposits | Disputes
            | Tronado | TrustQueue => foxima::read(&mut ctx, self).await,
            AddFile | AddShelf | AddItems | AddMap | SetOverride | AddCard | IgnoreDeposit
            | SetMedia | DeleteFile | DeleteOverride | DeleteMedia | DeleteCard => {
                foxima::write(&mut ctx, self).await
            }
            TicketOpen | TicketReply | TicketFile | TicketClose | TicketResolve => {
                desk::write(&mut ctx, self).await
            }
            Update | Note | Reopen => desk::edit(&mut ctx, self).await,
            SaveButtons | DeleteButtons => growth::buttons(&mut ctx, self).await,
            AddForced if locked => Err(Failure::Forbidden),
            CheckChannel | VerifyChannels | AddForced | AddTrust | SetupTopics | TestTopic
            | TestBroadcast | PreviewText => channels::execute(&mut ctx, self).await,
            Save(Forced) if locked => Err(Failure::Forbidden),
            Save(k) | Remove(k) => records::change(&mut ctx, self, k).await,
            BulkGift | BulkDiscount | SaveGift | SaveDiscount => codes::save(&mut ctx, self).await,
            SellerDesk | Expiring => {
                let profile = self.report_profile.ok_or(Failure::NotFound)?;
                let id=sqlx::query_scalar::<_,i64>("SELECT customer_id::bigint FROM reseller_profiles WHERE shop_id=$1 AND id=$2 AND is_active AND (expires_at IS NULL OR expires_at>now())").bind(shop).bind(profile).fetch_optional(&mut *ctx.db).await?.ok_or(Failure::NotFound)?;
                let days = if self.op == SellerDesk {
                    3
                } else {
                    self.number("days", 3)?
                };
                if !(1..=60).contains(&days) {
                    return Err(Failure::Invalid(vec!["days"]));
                }
                let mut view = crate::mini::reseller::desk(
                    ctx.db,
                    shop,
                    id,
                    days as i32,
                    self.op == SellerDesk,
                )
                .await?;
                if self.op == Expiring {
                    Ok(json!({"items":view["expiring"].take()}))
                } else {
                    Ok(view)
                }
            }
            RotatePanelSecret => {
                panel_webhook::rotate(&mut ctx, self.id.ok_or(Failure::NotFound)?).await
            }
            PanelOptions | PlanOptions | PanelAdmins => {
                panel_access::inspect(&mut ctx, self.id.ok_or(Failure::NotFound)?, self.op).await
            }
            AccountRoles => panel_access::roles(&mut ctx, self.id.ok_or(Failure::NotFound)?).await,
            ConnectionHealth | Panels | Channels | Domains | Claims | Cancellations | Stuck => {
                reports::read(&mut ctx, self).await
            }
            Price => records::price(&mut ctx, self.body).await,
            _ => growth::execute(&mut ctx, self, grants.contains(&"orders.read")).await,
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

pub(crate) async fn reject_review(
    db: &mut PgConnection,
    shop: i64,
    staff: i64,
    id: i64,
    body: &Value,
) -> Result<Value> {
    let mut ctx = Context {
        db,
        shop,
        staff,
        cid: None,
    };
    let result = actions::reject_payment(&mut ctx, id, body).await?;
    Ok(serde_json::json!({"status":result["payment"]["status"]}))
}

pub(crate) async fn record_approval(
    db: &mut PgConnection,
    shop: i64,
    staff: i64,
    id: i64,
) -> Result<()> {
    let mut ctx = Context {
        db,
        shop,
        staff,
        cid: None,
    };
    ctx.audit("payment.approved", "payment", Some(id), None, None)
        .await?;
    actions::announce_review(&mut ctx, id, "approved").await
}
// Keep the decision, wallet credit and notification records in one transaction.
// Never mark an order paid until the order settlement path can run here too.
pub(crate) async fn approve(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    shop: i64,
    staff: i64,
    id: i64,
) -> Result<Value> {
    let row:Value=sqlx::query_scalar("SELECT jsonb_build_object('provider',provider,'status',status,'meta',meta,
        'wallet',purpose='topup' AND order_id IS NULL,'available',fulfilled_at IS NULL AND paid_at IS NULL AND (lease_until IS NULL OR lease_until<now()))
        FROM payments WHERE shop_id=$1 AND id=$2 FOR UPDATE")
        .bind(shop).bind(id).fetch_optional(&mut **tx).await?.ok_or(Failure::NotFound)?;
    let status = row["status"].as_str().ok_or(Failure::Unavailable)?;
    let meta = &row["meta"];
    let credit = meta["disputed_amount"]
        .as_i64()
        .or_else(|| meta["disputed_amount"].as_str()?.trim().parse().ok())
        .filter(|n| {
            *n > 0 && status == "disputed" && crate::commerce::truthy(&meta["disputed_tx"])
        });
    let card = row["provider"] == "card";
    let conflict = Failure::Conflict("payment_already_reviewed");
    let (reference, amount) = if card {
        (format!("card:{id}"), None)
    } else if credit.is_some() {
        (
            meta["disputed_tx"]
                .as_str()
                .ok_or(Failure::Invalid(vec![]))?
                .to_owned(),
            credit,
        )
    } else if crate::commerce::truthy(&meta["late_tx"]) {
        (
            meta["late_tx"]
                .as_str()
                .ok_or(Failure::Invalid(vec![]))?
                .to_owned(),
            None,
        )
    } else {
        return Err(Failure::NotManual);
    };
    if row["available"] != true
        || (amount.is_none() && !matches!(status, "created" | "pending" | "verifying"))
    {
        return Err(conflict);
    }

    let update = sqlx::query(
        "UPDATE payments SET status='paid',provider_tx_id=$3,paid_at=now(),reviewed_at=now(),
        reviewed_by_staff_id=$4,updated_at=now(),amount=coalesce($5::bigint,amount),
        failure_reason=CASE WHEN $5 IS NOT NULL THEN NULL ELSE failure_reason END
        WHERE id=$1 AND shop_id=$2",
    )
    .bind(id)
    .bind(shop)
    .bind(reference)
    .bind(staff)
    .bind(amount)
    .execute(&mut **tx)
    .await;
    if let Err(e) = update {
        if e.as_database_error()
            .is_some_and(|db| db.is_unique_violation())
        {
            return Err(Failure::Conflict("payment_already_reviewed"));
        }
        return Err(Failure::Unavailable);
    }
    let settled = if row["wallet"] == true {
        if !matches!(
            pauru_server::topup::apply(tx, shop, id, None).await,
            Ok(pauru_server::topup::Outcome::Credited { .. })
        ) {
            return Err(Failure::Unavailable);
        }
        false
    } else {
        settlement::fulfill(tx, shop, id).await?
    };
    crate::management::record_approval(tx, shop, staff, id)
        .await
        .map_err(|_| Failure::Unavailable)?;
    let row = payment_result(tx, shop, id).await?;
    Ok(timestamps::normalize(
        json!({"payment":row,"order_settled":settled}),
    ))
}

async fn payment_result(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    shop: i64,
    id: i64,
) -> Result<Value> {
    let mut row:Value=sqlx::query_scalar("SELECT to_jsonb(v) FROM (SELECT p.id,p.customer_id,p.order_id,p.purpose,p.provider,p.status,p.amount,p.currency,
        p.provider_amount,p.provider_currency,p.provider_tx_id,p.receipt_text,p.duplicate_of_id,p.review_note,
        p.created_at,p.paid_at,p.fulfilled_at,p.reviewed_at,p.failure_reason,p.meta->'void' AS void,
        p.meta->'late_tx' AS late_tx,p.meta->'disputed_tx' AS disputed_tx,p.meta->'disputed_amount' AS disputed_amount
        FROM payments p WHERE p.shop_id=$1 AND p.id=$2) v").bind(shop).bind(id).fetch_one(&mut **tx).await?;
    crate::commerce::payment_view(&mut row);
    Ok(row)
}

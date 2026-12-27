// Partner Network Command Center (v0.1.3):
// 6 tabs: Leaderboard & Risk Radar | Presets | Approval-First Applications |
//         Payout Requests | Priority Partner Tickets | Owner Broadcast

import { useCallback, useEffect, useState } from "react";
import { digits } from "@shared/format";
import { call } from "../api";
import { useSession } from "../session";
import { Badge, Button, Field, Input, Loading, Money, NumberInput, Select, Sheet, Toggle } from "../ui";

type TabKey = "leaderboard" | "presets" | "applications" | "payouts" | "tickets" | "broadcast";

interface LeaderboardResp {
  totals: {
    partners_count: number;
    gross_30d: number;
    net_parent_30d: number;
    unpaid_available: number;
    unpaid_pending: number;
    pending_applications: number;
    pending_payout_requests: number;
    open_partner_tickets: number;
    risk_count: number;
  };
  items: {
    shop_id: number;
    title: string;
    bot_username: string | null;
    hold_sales: boolean;
    orders_30d: number;
    gross_30d: number;
    partner_share_30d: number;
    net_parent_30d: number;
    active_services: number;
    remaining_payable: number;
    pending_share: number;
    refund_rate: number;
    trials_30d: number;
    trial_ratio: number;
    open_tickets: number;
    risks: string[];
  }[];
}

interface PresetItem {
  id: number;
  name: string;
  description: string;
  commission_mode: "percent" | "markup";
  commission_percent: number;
  renewal_commission_percent: number | null;
  settlement_hold_days: number;
  min_payout_amount: number;
  min_price_per_gb: number;
  min_price_per_day: number;
  allowed_gateways: string[];
  watermark_text: string;
  clone_starter_plans: boolean;
  starter_plan_markup_pct: number;
}

interface ApplicationItem {
  id: number;
  customer_id: number;
  customer_name: string;
  customer_username: string | null;
  status: "pending" | "approved" | "completed" | "rejected";
  contact_info: string;
  channel_or_brand: string;
  expected_monthly_sales: string;
  note: string;
  preset_id: number | null;
  created_shop_id: number | null;
  admin_note: string;
  created_at: string;
}

interface PayoutReqItem {
  id: number;
  shop_id: number;
  shop_title: string;
  bot_username: string | null;
  customer_name: string;
  amount: number;
  method: string;
  destination: string;
  holder_name: string;
  status: "pending" | "paid" | "rejected";
  reference: string;
  admin_note: string;
  created_at: string;
}

interface PartnerTicketItem {
  id: number;
  shop_id: number;
  shop_title: string;
  bot_username: string | null;
  customer_name: string;
  subject: string;
  priority: "normal" | "high" | "urgent";
  status: "open" | "answered" | "closed";
  related_order_id: number | null;
  related_service_id: number | null;
  updated_at: string;
}

interface TicketThreadResp {
  ticket: PartnerTicketItem;
  messages: { id: number; author_type: string; body: string; created_at: string }[];
}

const RISK_LABEL_FA: Record<string, string> = {
  sales_drop: "افت فروش ناگهانی",
  high_refunds: "ریفاند بالا",
  trial_abuse: "سوءاستفاده تست",
  high_tickets: "تیکت باز بالا",
  panel_quota_80: "سهمیه پنل +۸۰٪",
};

export function PartnerNetworkSheet({
  onClose,
  onChanged,
}: {
  onClose: () => void;
  onChanged: () => void;
}) {
  const { locale, toast, errorText } = useSession();
  const isFa = locale === "fa";
  const [tab, setTab] = useState<TabKey>("leaderboard");
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);

  const [board, setBoard] = useState<LeaderboardResp | null>(null);
  const [presets, setPresets] = useState<PresetItem[]>([]);
  const [apps, setApps] = useState<ApplicationItem[]>([]);
  const [payoutReqs, setPayoutReqs] = useState<PayoutReqItem[]>([]);
  const [tickets, setTickets] = useState<PartnerTicketItem[]>([]);
  const [activeThread, setActiveThread] = useState<TicketThreadResp | null>(null);
  const [replyText, setReplyText] = useState("");

  // New preset form
  const [pName, setPName] = useState("");
  const [pMode, setPMode] = useState<"percent" | "markup">("percent");
  const [pPct, setPPct] = useState<number | null>(20);
  const [pRenewPct, setPRenewPct] = useState<number | null>(null);
  const [pHoldDays, setPHoldDays] = useState<number | null>(3);
  const [pMinPayout, setPMinPayout] = useState<number | null>(100000);
  const [pMinGb, setPMinGb] = useState<number | null>(2000);
  const [pMinDay, setPMinDay] = useState<number | null>(500);
  const [pWatermark, setPWatermark] = useState("");
  const [pClone, setPClone] = useState(true);
  const [pMarkup, setPMarkup] = useState<number | null>(20);

  // Per-row helpers
  const [appPresetMap, setAppPresetMap] = useState<Record<number, string>>({});
  const [payoutRefMap, setPayoutRefMap] = useState<Record<number, string>>({});

  // Broadcast form
  const [bcFilter, setBcFilter] = useState<"all" | "partner" | "own" | "reseller">("all");
  const [bcText, setBcText] = useState("");

  const loadAll = useCallback(async () => {
    setLoading(true);
    try {
      const [lb, pr, ap, pq, tk] = await Promise.all([
        call<LeaderboardResp>("/api/admin/partner-bots/network/leaderboard"),
        call<{ items: PresetItem[] }>("/api/admin/partner-bots/network/presets"),
        call<{ items: ApplicationItem[] }>("/api/admin/partner-bots/network/applications"),
        call<{ items: PayoutReqItem[] }>("/api/admin/partner-bots/network/payout-requests"),
        call<{ items: PartnerTicketItem[] }>("/api/admin/partner-bots/network/tickets"),
      ]);
      setBoard(lb);
      setPresets(pr.items);
      setApps(ap.items);
      setPayoutReqs(pq.items);
      setTickets(tk.items);
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setLoading(false);
    }
  }, [toast, errorText]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const createPreset = async () => {
    if (!pName.trim()) return;
    setBusy(true);
    try {
      await call("/api/admin/partner-bots/network/presets", {
        method: "POST",
        body: {
          name: pName.trim(),
          commission_mode: pMode,
          commission_percent: pPct ?? 20,
          renewal_commission_percent: pRenewPct,
          settlement_hold_days: pHoldDays ?? 3,
          min_payout_amount: pMinPayout ?? 100000,
          min_price_per_gb: pMinGb ?? 0,
          min_price_per_day: pMinDay ?? 0,
          watermark_text: pWatermark.trim(),
          clone_starter_plans: pClone,
          starter_plan_markup_pct: pMarkup ?? 20,
        },
      });
      setPName("");
      toast(isFa ? "پکیج آماده ساخته شد." : "Preset created.");
      await loadAll();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const deletePreset = async (id: number) => {
    setBusy(true);
    try {
      await call(`/api/admin/partner-bots/network/presets/${id}`, { method: "DELETE" });
      toast(isFa ? "پکیج حذف شد." : "Preset deleted.");
      await loadAll();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const approveApp = async (appId: number) => {
    setBusy(true);
    try {
      const pid = appPresetMap[appId] ? Number(appPresetMap[appId]) : null;
      await call(`/api/admin/partner-bots/network/applications/${appId}/approve`, {
        method: "POST",
        body: { preset_id: pid },
      });
      toast(
        isFa
          ? "تأیید شد! امکان ارسال توکن ربات برای کاربر باز شد."
          : "Approved! Token submission is now unlocked for this customer.",
      );
      await loadAll();
      onChanged();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const rejectApp = async (appId: number) => {
    setBusy(true);
    try {
      await call(`/api/admin/partner-bots/network/applications/${appId}/reject`, {
        method: "POST",
        body: { admin_note: "" },
      });
      toast(isFa ? "درخواست رد شد." : "Application rejected.");
      await loadAll();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const approvePayout = async (reqId: number, toWallet: boolean) => {
    setBusy(true);
    try {
      await call(`/api/admin/partner-bots/network/payout-requests/${reqId}/approve`, {
        method: "POST",
        body: {
          reference: payoutRefMap[reqId] || "",
          credit_to_parent_wallet: toWallet,
        },
      });
      toast(
        toWallet
          ? isFa
            ? "به کیف پول همکار در ربات اصلی واریز شد."
            : "Credited to partner's main-shop wallet."
          : isFa
            ? "تسویه ثبت و تأیید شد."
            : "Payout marked paid.",
      );
      await loadAll();
      onChanged();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const rejectPayout = async (reqId: number) => {
    setBusy(true);
    try {
      await call(`/api/admin/partner-bots/network/payout-requests/${reqId}/reject`, {
        method: "POST",
        body: { admin_note: "" },
      });
      toast(isFa ? "درخواست تسویه رد شد." : "Payout request rejected.");
      await loadAll();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const openThread = async (ticketId: number) => {
    try {
      const data = await call<TicketThreadResp>(`/api/admin/partner-bots/network/tickets/${ticketId}`);
      setActiveThread(data);
    } catch (err) {
      toast(errorText(err), "error");
    }
  };

  const sendReply = async () => {
    if (!activeThread || !replyText.trim()) return;
    setBusy(true);
    try {
      await call(`/api/admin/partner-bots/network/tickets/${activeThread.ticket.id}/reply`, {
        method: "POST",
        body: { body: replyText.trim() },
      });
      setReplyText("");
      await openThread(activeThread.ticket.id);
      await loadAll();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const closeTicket = async (ticketId: number) => {
    setBusy(true);
    try {
      await call(`/api/admin/partner-bots/network/tickets/${ticketId}/close`, { method: "POST" });
      setActiveThread(null);
      await loadAll();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const sendOwnerBroadcast = async () => {
    if (!bcText.trim()) return;
    setBusy(true);
    try {
      const res = await call<{ targeted: number; sent: number; failed: number }>(
        "/api/admin/partner-bots/network/broadcast-owners",
        {
          method: "POST",
          body: { text: bcText.trim(), kind_filter: bcFilter },
        },
      );
      setBcText("");
      toast(
        isFa
          ? `ارسال شد: ${digits(res.sent, locale)} از ${digits(res.targeted, locale)} صاحب ربات`
          : `Sent to ${res.sent} / ${res.targeted} bot owners`,
      );
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const tabs: { key: TabKey; label: string; count?: number }[] = [
    { key: "leaderboard", label: isFa ? "داشبورد و رتبه‌بندی" : "Leaderboard", count: board?.totals.risk_count },
    { key: "presets", label: isFa ? "پکیج‌های آماده" : "Presets", count: presets.length },
    {
      key: "applications",
      label: isFa ? "درخواست همکاری" : "Applications",
      count: board?.totals.pending_applications,
    },
    {
      key: "payouts",
      label: isFa ? "درخواست تسویه" : "Payouts",
      count: board?.totals.pending_payout_requests,
    },
    {
      key: "tickets",
      label: isFa ? "تیکت همکاران" : "Partner Desk",
      count: board?.totals.open_partner_tickets,
    },
    { key: "broadcast", label: isFa ? "اطلاعیه همکاران" : "Broadcast" },
  ];

  return (
    <Sheet open onClose={onClose} title={isFa ? "مرکز مدیریت شبکه همکاری" : "Partner Network Hub"}>
      {loading ? (
        <Loading />
      ) : (
        <div className="flex flex-col gap-4">
          <div className="flex flex-wrap gap-1.5 border-b border-[var(--line)] pb-3">
            {tabs.map((item) => (
              <button
                key={item.key}
                type="button"
                onClick={() => setTab(item.key)}
                className={`rounded-xl px-3 py-1.5 text-[0.82rem] font-bold transition-colors ${
                  tab === item.key
                    ? "bg-firouzeh-600 text-white"
                    : "bg-[var(--bg)] text-[var(--text)] ring-1 ring-[var(--line)]"
                }`}
              >
                {item.label}
                {item.count ? ` · ${digits(item.count, locale)}` : ""}
              </button>
            ))}
          </div>

          {tab === "leaderboard" && board && (
            <div className="flex flex-col gap-4">
              <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
                <Kpi label={isFa ? "فروش ۳۰ روز شبکه" : "30d Gross"} value={<Money amount={board.totals.gross_30d} />} />
                <Kpi label={isFa ? "سود خالص شما (۳۰ روز)" : "30d Parent Net"} value={<Money amount={board.totals.net_parent_30d} />} />
                <Kpi label={isFa ? "بدهی آزاد قابل تسویه" : "Payable Now"} value={<Money amount={board.totals.unpaid_available} />} />
                <Kpi label={isFa ? "در دوره نگهداری (Hold)" : "Pending Hold"} value={<Money amount={board.totals.unpaid_pending} />} />
              </div>

              {board.items.length === 0 ? (
                <p className="text-[0.84rem] text-[var(--hint)]">
                  {isFa ? "هنوز ربات همکاری ثبت نشده است." : "No partner bots yet."}
                </p>
              ) : (
                <div className="flex flex-col gap-2.5">
                  {board.items.map((row, idx) => (
                    <div
                      key={row.shop_id}
                      className="rounded-2xl bg-[var(--bg)] p-3.5 ring-1 ring-[var(--line)]"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <Badge tone="brand">#{digits(idx + 1, locale)}</Badge>
                          <span className="font-bold">{row.title}</span>
                          {row.bot_username && (
                            <span dir="ltr" className="text-[0.8rem] text-[var(--hint)]">
                              @{row.bot_username}
                            </span>
                          )}
                        </div>
                        <div className="flex flex-wrap gap-1">
                          {row.risks.length === 0 ? (
                            <Badge tone="health">{isFa ? "سالم" : "Healthy"}</Badge>
                          ) : (
                            row.risks.map((rk) => (
                              <Badge key={rk} tone="loss">
                                {isFa ? RISK_LABEL_FA[rk] || rk : rk}
                              </Badge>
                            ))
                          )}
                        </div>
                      </div>
                      <div className="mt-2 grid grid-cols-2 gap-2 text-[0.8rem] text-[var(--hint)] sm:grid-cols-4">
                        <span>
                          {isFa ? "فروش ۳۰ روز:" : "30d:"} <b className="text-[var(--text)]"><Money amount={row.gross_30d} /></b>
                        </span>
                        <span>
                          {isFa ? "سرویس فعال:" : "Active:"} <b className="text-[var(--text)]">{digits(row.active_services, locale)}</b>
                        </span>
                        <span>
                          {isFa ? "قابل تسویه:" : "Payable:"} <b className="text-[var(--text)]"><Money amount={row.remaining_payable} /></b>
                        </span>
                        <span>
                          {isFa ? "ریفاند / تست:" : "Refund/Trial:"}{" "}
                          <b className="text-[var(--text)]">
                            {digits(row.refund_rate, locale)}% · {digits(row.trials_30d, locale)}
                          </b>
                        </span>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          {tab === "presets" && (
            <div className="flex flex-col gap-4">
              <div className="rounded-2xl bg-[var(--bg)] p-4 ring-1 ring-[var(--line)]">
                <h3 className="mb-3 text-[0.9rem] font-extrabold">
                  {isFa ? "ساخت پکیج آماده جدید (مثل برنزی / نقره‌ای / VIP)" : "Create partner preset"}
                </h3>
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <Field label={isFa ? "نام پکیج" : "Preset name"}>
                    {(id) => (
                      <Input
                        id={id}
                        value={pName}
                        onChange={(e) => setPName(e.target.value)}
                        placeholder={isFa ? "مثلاً همکار نقره‌ای" : "e.g. Silver Partner"}
                      />
                    )}
                  </Field>
                  <Field label={isFa ? "مدل کمیسیون" : "Commission mode"}>
                    {(id) => (
                      <Select
                        id={id}
                        value={pMode}
                        onChange={(e) => setPMode(e.target.value as "percent" | "markup")}
                      >
                        <option value="percent">{isFa ? "درصد از کل فروش" : "Percent of gross sale"}</option>
                        <option value="markup">{isFa ? "سود مازاد روی کف قیمت" : "Markup above floor"}</option>
                      </Select>
                    )}
                  </Field>
                  <Field label={isFa ? "درصد خرید اول" : "New purchase %"}>
                    {(id) => <NumberInput id={id} value={pPct} onChange={setPPct} min={0} max={100} />}
                  </Field>
                  <Field label={isFa ? "درصد تمدید (خالی = همان خرید اول)" : "Renewal % (blank = same)"}>
                    {(id) => <NumberInput id={id} value={pRenewPct} onChange={setPRenewPct} min={0} max={100} />}
                  </Field>
                  <Field label={isFa ? "دوره نگهداری پورسانت (روز)" : "Settlement hold days"}>
                    {(id) => <NumberInput id={id} value={pHoldDays} onChange={setPHoldDays} min={0} max={60} />}
                  </Field>
                  <Field label={isFa ? "حداقل مبلغ درخواست تسویه" : "Min payout request"}>
                    {(id) => <NumberInput id={id} value={pMinPayout} onChange={setPMinPayout} min={0} />}
                  </Field>
                  <Field label={isFa ? "کف قیمت هر گیگ" : "Floor / GB"}>
                    {(id) => <NumberInput id={id} value={pMinGb} onChange={setPMinGb} min={0} />}
                  </Field>
                  <Field label={isFa ? "کف قیمت هر روز" : "Floor / Day"}>
                    {(id) => <NumberInput id={id} value={pMinDay} onChange={setPMinDay} min={0} />}
                  </Field>
                  <Field label={isFa ? "متن واترماک / فوتر برند اصلی" : "Watermark footer text"}>
                    {(id) => (
                      <Input
                        id={id}
                        value={pWatermark}
                        onChange={(e) => setPWatermark(e.target.value)}
                        placeholder={isFa ? "قدرت‌گرفته از ..." : "Powered by ..."}
                      />
                    )}
                  </Field>
                  <Field label={isFa ? "درصد سود پلن‌های کپی‌شده اولیه" : "Starter plan markup %"}>
                    {(id) => <NumberInput id={id} value={pMarkup} onChange={setPMarkup} min={0} max={500} />}
                  </Field>
                </div>
                <div className="mt-3 flex flex-wrap items-center justify-between gap-3">
                  <Toggle
                    checked={pClone}
                    onChange={setPClone}
                    label={isFa ? "کپی خودکار پلن‌های آماده هنگام ساخت ربات همکار" : "Auto-clone starter plans"}
                  />
                  <Button tone="primary" small disabled={busy || !pName.trim()} onClick={() => void createPreset()}>
                    {isFa ? "ذخیره پکیج" : "Save preset"}
                  </Button>
                </div>
              </div>

              <div className="flex flex-col gap-2">
                {presets.map((p) => (
                  <div key={p.id} className="flex flex-wrap items-center justify-between gap-2 rounded-2xl bg-[var(--bg)] p-3.5 ring-1 ring-[var(--line)]">
                    <div>
                      <p className="font-bold">{p.name}</p>
                      <p className="text-[0.78rem] text-[var(--hint)]">
                        {p.commission_mode === "markup"
                          ? isFa
                            ? "سود مازاد روی کف قیمت"
                            : "Markup"
                          : `${digits(p.commission_percent, locale)}%`}
                        {p.renewal_commission_percent !== null && ` (${isFa ? "تمدید" : "renew"}: ${digits(p.renewal_commission_percent, locale)}%)`}
                        {" · "}
                        {isFa ? `نگهداری ${digits(p.settlement_hold_days, locale)} روز` : `Hold ${p.settlement_hold_days}d`}
                      </p>
                    </div>
                    <Button small tone="danger" disabled={busy} onClick={() => void deletePreset(p.id)}>
                      {isFa ? "حذف" : "Delete"}
                    </Button>
                  </div>
                ))}
              </div>
            </div>
          )}

          {tab === "applications" && (
            <div className="flex flex-col gap-3">
              <p className="text-[0.8rem] text-[var(--hint)]">
                {isFa
                  ? "کاربر در مرحله اول فقط درخواست همکاری می‌فرستد (بدون توکن). پس از تأیید شما و انتخاب پکیج، ارسال توکن ربات و عنوان فروشگاه برای او باز می‌شود و رباتش خودکار راه‌اندازی خواهد شد."
                  : "Customers apply without a bot token first. Only after you approve and assign a preset does token submission unlock for automatic bot setup."}
              </p>
              {apps.length === 0 ? (
                <p className="text-[0.84rem] text-[var(--hint)]">{isFa ? "درخواستی ثبت نشده است." : "No applications."}</p>
              ) : (
                apps.map((a) => (
                  <div key={a.id} className="rounded-2xl bg-[var(--bg)] p-3.5 ring-1 ring-[var(--line)]">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div>
                        <p className="font-bold">
                          {a.customer_name}{" "}
                          {a.customer_username && <span dir="ltr" className="text-[0.8rem] text-[var(--hint)]">@{a.customer_username}</span>}
                        </p>
                        <p className="text-[0.8rem] text-[var(--hint)]">
                          {a.channel_or_brand} · {a.contact_info} · {a.expected_monthly_sales}
                        </p>
                        {a.note && <p className="mt-1 text-[0.8rem]">{a.note}</p>}
                      </div>
                      <Badge
                        tone={
                          a.status === "completed"
                            ? "health"
                            : a.status === "approved"
                              ? "brand"
                              : a.status === "rejected"
                                ? "loss"
                                : "wait"
                        }
                      >
                        {a.status === "pending"
                          ? isFa
                            ? "در انتظار تأیید"
                            : "Pending"
                          : a.status === "approved"
                            ? isFa
                              ? "تأیید شد · منتظر ارسال توکن"
                              : "Approved (awaiting token)"
                            : a.status === "completed"
                              ? isFa
                                ? "راه‌اندازی شده"
                                : "Completed"
                              : isFa
                                ? "رد شده"
                                : "Rejected"}
                      </Badge>
                    </div>
                    {a.status === "pending" && (
                      <div className="mt-3 flex flex-wrap items-center gap-2 border-t border-[var(--line)] pt-2.5">
                        <div className="w-52">
                          <Select
                            value={appPresetMap[a.id] || ""}
                            onChange={(e) => setAppPresetMap((prev) => ({ ...prev, [a.id]: e.target.value }))}
                          >
                            <option value="">{isFa ? "بدون پکیج (پیش‌فرض)" : "No preset (defaults)"}</option>
                            {presets.map((p) => (
                              <option key={p.id} value={String(p.id)}>
                                {p.name}
                              </option>
                            ))}
                          </Select>
                        </div>
                        <Button small tone="primary" disabled={busy} onClick={() => void approveApp(a.id)}>
                          {isFa ? "تأیید و باز کردن ارسال توکن" : "Approve & unlock token"}
                        </Button>
                        <Button small tone="danger" disabled={busy} onClick={() => void rejectApp(a.id)}>
                          {isFa ? "رد" : "Reject"}
                        </Button>
                      </div>
                    )}
                  </div>
                ))
              )}
            </div>
          )}

          {tab === "payouts" && (
            <div className="flex flex-col gap-3">
              {payoutReqs.length === 0 ? (
                <p className="text-[0.84rem] text-[var(--hint)]">{isFa ? "درخواست تسویه‌ای وجود ندارد." : "No payout requests."}</p>
              ) : (
                payoutReqs.map((r) => (
                  <div key={r.id} className="rounded-2xl bg-[var(--bg)] p-3.5 ring-1 ring-[var(--line)]">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div>
                        <p className="font-bold">
                          {r.shop_title} · <Money amount={r.amount} />
                        </p>
                        <p className="text-[0.8rem] text-[var(--hint)]">
                          {r.method} · <span dir="ltr">{r.destination || "—"}</span> {r.holder_name && `(${r.holder_name})`}
                        </p>
                      </div>
                      <Badge tone={r.status === "paid" ? "health" : r.status === "rejected" ? "loss" : "wait"}>
                        {r.status}
                      </Badge>
                    </div>
                    {r.status === "pending" && (
                      <div className="mt-3 flex flex-wrap items-center gap-2 border-t border-[var(--line)] pt-2.5">
                        <div className="w-48">
                          <Input
                            value={payoutRefMap[r.id] || ""}
                            onChange={(e) => setPayoutRefMap((prev) => ({ ...prev, [r.id]: e.target.value }))}
                            placeholder={isFa ? "کد پیگیری بانکی/تتر" : "Tracking reference"}
                          />
                        </div>
                        <Button small tone="primary" disabled={busy} onClick={() => void approvePayout(r.id, false)}>
                          {isFa ? "تأیید واریز دستی" : "Mark paid"}
                        </Button>
                        <Button small tone="quiet" disabled={busy} onClick={() => void approvePayout(r.id, true)}>
                          {isFa ? "واریز به کیف پول ربات اصلی" : "Credit parent wallet"}
                        </Button>
                        <Button small tone="danger" disabled={busy} onClick={() => void rejectPayout(r.id)}>
                          {isFa ? "رد" : "Reject"}
                        </Button>
                      </div>
                    )}
                  </div>
                ))
              )}
            </div>
          )}

          {tab === "tickets" && (
            <div className="flex flex-col gap-3">
              {activeThread ? (
                <div className="flex flex-col gap-3 rounded-2xl bg-[var(--bg)] p-4 ring-1 ring-[var(--line)]">
                  <div className="flex items-center justify-between gap-2">
                    <p className="font-bold">{activeThread.ticket.subject}</p>
                    <div className="flex gap-2">
                      {activeThread.ticket.status !== "closed" && (
                        <Button small tone="danger" disabled={busy} onClick={() => void closeTicket(activeThread.ticket.id)}>
                          {isFa ? "بستن تیکت" : "Close"}
                        </Button>
                      )}
                      <Button small tone="quiet" onClick={() => setActiveThread(null)}>
                        {isFa ? "بازگشت" : "Back"}
                      </Button>
                    </div>
                  </div>
                  <div className="flex flex-col gap-2">
                    {activeThread.messages.map((m) => (
                      <div
                        key={m.id}
                        className={`rounded-xl p-3 text-[0.83rem] ${
                          m.author_type === "staff"
                            ? "bg-firouzeh-600/15 text-[var(--text)]"
                            : "bg-[var(--surface)] ring-1 ring-[var(--line)]"
                        }`}
                      >
                        <p className="mb-1 text-[0.72rem] font-bold text-[var(--hint)]">
                          {m.author_type === "staff" ? (isFa ? "پاسخ شما" : "Admin") : isFa ? "همکار" : "Partner"}
                        </p>
                        <p className="whitespace-pre-wrap">{m.body}</p>
                      </div>
                    ))}
                  </div>
                  {activeThread.ticket.status !== "closed" && (
                    <div className="flex gap-2">
                      <Input
                        value={replyText}
                        onChange={(e) => setReplyText(e.target.value)}
                        placeholder={isFa ? "پاسخ خود را بنویسید..." : "Write a reply..."}
                      />
                      <Button tone="primary" small disabled={busy || !replyText.trim()} onClick={() => void sendReply()}>
                        {isFa ? "ارسال" : "Send"}
                      </Button>
                    </div>
                  )}
                </div>
              ) : tickets.length === 0 ? (
                <p className="text-[0.84rem] text-[var(--hint)]">{isFa ? "تیکتی از طرف همکاران ثبت نشده است." : "No partner tickets."}</p>
              ) : (
                tickets.map((tk) => (
                  <button
                    key={tk.id}
                    type="button"
                    onClick={() => void openThread(tk.id)}
                    className="flex flex-wrap items-center justify-between gap-2 rounded-2xl bg-[var(--bg)] p-3.5 text-start ring-1 ring-[var(--line)] hover:bg-[var(--surface)]"
                  >
                    <div>
                      <p className="font-bold">{tk.subject}</p>
                      <p className="text-[0.78rem] text-[var(--hint)]">
                        {tk.shop_title} · {tk.customer_name}
                      </p>
                    </div>
                    <div className="flex gap-1.5">
                      <Badge tone={tk.priority === "urgent" ? "loss" : "wait"}>{tk.priority}</Badge>
                      <Badge tone={tk.status === "open" ? "brand" : "neutral"}>{tk.status}</Badge>
                    </div>
                  </button>
                ))
              )}
            </div>
          )}

          {tab === "broadcast" && (
            <div className="flex flex-col gap-3 rounded-2xl bg-[var(--bg)] p-4 ring-1 ring-[var(--line)]">
              <Field label={isFa ? "مخاطبان اطلاعیه" : "Recipients"}>
                {(id) => (
                  <Select
                    id={id}
                    value={bcFilter}
                    onChange={(e) => setBcFilter(e.target.value as "all" | "partner" | "own" | "reseller")}
                  >
                    <option value="all">{isFa ? "همه صاحبان ربات‌های زیرمجموعه" : "All child-bot owners"}</option>
                    <option value="partner">{isFa ? "فقط ربات‌های همکاری" : "Partner bots only"}</option>
                    <option value="own">{isFa ? "فقط ربات‌های پنل اختصاصی" : "Own-panel bots only"}</option>
                    <option value="reseller">{isFa ? "فقط ربات‌های نمایندگی" : "Reseller bots only"}</option>
                  </Select>
                )}
              </Field>
              <Field label={isFa ? "متن اطلاعیه (مثلاً تغییر کف قیمت، سرور جدید یا جشنواره)" : "Announcement text"}>
                {(id) => (
                  <textarea
                    id={id}
                    rows={5}
                    value={bcText}
                    onChange={(e) => setBcText(e.target.value)}
                    className="w-full rounded-xl border border-[var(--line)] bg-[var(--surface)] p-3 text-[0.86rem]"
                    placeholder={isFa ? "پیام خود را برای صاحبان ربات‌ها بنویسید..." : "Write announcement..."}
                  />
                )}
              </Field>
              <div className="flex justify-end">
                <Button tone="primary" disabled={busy || !bcText.trim()} onClick={() => void sendOwnerBroadcast()}>
                  {isFa ? "ارسال اطلاعیه به صاحبان ربات‌ها" : "Send owner broadcast"}
                </Button>
              </div>
            </div>
          )}
        </div>
      )}
    </Sheet>
  );
}

function Kpi({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className="rounded-2xl bg-[var(--bg)] p-3 ring-1 ring-[var(--line)]">
      <p className="text-[0.74rem] text-[var(--hint)]">{label}</p>
      <p className="mt-1 text-[0.95rem] font-extrabold">{value}</p>
    </div>
  );
}

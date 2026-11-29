// Partner Own-Bot Manager (v0.1.3): multi-panel auto-admin binding, allowed PasarGuard groups,
// parent gateway inheritance, floor pricing, commission mode selector, and manual payouts.
import { useCallback, useEffect, useState } from "react";
import { InstallProgress, type InstallStepState } from "@shared/InstallProgress";
import { call } from "../api";
import { useSession } from "../session";
import { Button, Field, Input, Loading, Money, NumberInput, Section, Select, Sheet, Toggle } from "../ui";

interface InstallStatus {
  id: string;
  status: "running" | "done" | "failed";
  steps: Record<string, string>;
  percent: number;
  error: string | null;
}

const INSTALL_STEPS: { key: string; fa: string; en: string }[] = [
  { key: "token", fa: "بررسی توکن ربات", en: "Checking the bot token" },
  { key: "shop", fa: "ساخت فروشگاه اختصاصی", en: "Creating the shop" },
  { key: "panels", fa: "اتصال پنل و ساخت ادمین", en: "Binding panels" },
  { key: "plans", fa: "کپی پلن‌ها و قیمت‌ها", en: "Copying plans" },
  { key: "webhook", fa: "فعال‌سازی ربات", en: "Starting the bot" },
];

const installId = () =>
  typeof crypto !== "undefined" && "randomUUID" in crypto
    ? crypto.randomUUID()
    : `${Date.now()}-${Math.random().toString(16).slice(2)}`;

interface ParentPanelOption {
  id: number;
  name: string;
  kind: string;
  supports_auto_admin: boolean;
  groups: { id: string; title: string }[];
  roles: { id: number; name: string }[];
}

interface GatewayField {
  key: string;
  secret: boolean;
}

interface GatewayFields {
  gateway: string;
  fields: GatewayField[];
}

interface PanelDraft {
  parent_panel_id: number;
  role_id: number | null;
  allowed_group_ids: string[];
  min_price_per_gb_override: number | null;
  min_price_per_day_override: number | null;
  max_users: number | null;
}

interface PartnerSummary {
  sold_orders: number;
  sold_gb: number;
  gross_sales: number;
  floor_total: number;
  earned_share: number;
  reversed_share: number;
  settled_total: number;
  remaining_balance: number;
}

interface PartnerDetail {
  shop_id: number;
  title: string;
  bot_username: string | null;
  config: {
    commission_mode: "percent" | "markup";
    commission_percent: number;
    min_price_per_gb: number;
    min_price_per_day: number;
    allow_unlimited_gb: boolean;
    min_unlimited_gb_price: number;
    allow_unlimited_days: boolean;
    min_unlimited_days_price: number;
    allowed_gateways: string[];
    gateway_overrides?: Record<string, Record<string, string>>;
    allow_trials: boolean;
    trial_max_gb: number;
    trial_max_days: number;
    trial_max_daily: number;
    allow_discounts: boolean;
    max_active_services: number;
    daily_gb_cap: number;
    hold_sales: boolean;
  };
  panels: {
    id: number;
    parent_panel_id: number;
    panel_name: string;
    provision_mode: string;
    panel_admin_username: string | null;
    role_id: number | null;
    allowed_group_ids: string[];
    min_price_per_gb_override: number | null;
    min_price_per_day_override: number | null;
    is_active: boolean;
  }[];
  summary: PartnerSummary;
  payouts: { id: number; amount: number; reference: string; note: string; paid_at: string }[];
}

export function PartnerBotSheet({
  shopId,
  onClose,
  onSaved,
}: {
  /** Pass null to create a new partner bot; pass shopId to manage/settle an existing one. */
  shopId: number | null;
  onClose: () => void;
  onSaved: () => void;
}) {
  const { t, locale, toast, errorText } = useSession();
  const isFa = locale === "fa";
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [install, setInstall] = useState<InstallStatus | null>(null);

  const [parentPanels, setParentPanels] = useState<ParentPanelOption[]>([]);
  const [parentGateways, setParentGateways] = useState<string[]>([]);
  const [parentGatewayFields, setParentGatewayFields] = useState<GatewayFields[]>([]);
  const [gatewayOverrides, setGatewayOverrides] = useState<Record<string, Record<string, string>>>({});
  const [detail, setDetail] = useState<PartnerDetail | null>(null);

  // Create/edit form fields
  const [customerId, setCustomerId] = useState<number | null>(null);
  const [token, setToken] = useState("");
  const [title, setTitle] = useState("");
  const [commissionMode, setCommissionMode] = useState<"percent" | "markup">("percent");
  const [commissionPercent, setCommissionPercent] = useState<number | null>(20);
  const [minGb, setMinGb] = useState<number | null>(2000);
  const [minDay, setMinDay] = useState<number | null>(500);
  const [allowUnlimGb, setAllowUnlimGb] = useState(false);
  const [minUnlimGb, setMinUnlimGb] = useState<number | null>(0);
  const [allowUnlimDays, setAllowUnlimDays] = useState(false);
  const [minUnlimDays, setMinUnlimDays] = useState<number | null>(0);
  const [gateways, setGateways] = useState<string[]>([]);
  const [allowTrials, setAllowTrials] = useState(false);
  const [trialMaxGb, setTrialMaxGb] = useState<number | null>(1);
  const [trialMaxDays, setTrialMaxDays] = useState<number | null>(1);
  const [trialMaxDaily, setTrialMaxDaily] = useState<number | null>(10);
  const [allowDiscounts, setAllowDiscounts] = useState(false);
  const [maxActiveServices, setMaxActiveServices] = useState<number | null>(0);
  const [dailyGbCap, setDailyGbCap] = useState<number | null>(0);
  const [holdSales, setHoldSales] = useState(false);

  // Multi-panel drafts (for create or adding a panel to existing partner)
  const [panelDrafts, setPanelDrafts] = useState<PanelDraft[]>([]);
  const [addPanelId, setAddPanelId] = useState<number | null>(null);
  const [addRoleId, setAddRoleId] = useState<number | null>(null);
  const [addGroups, setAddGroups] = useState<string[]>([]);
  const [addMinGbOv, setAddMinGbOv] = useState<number | null>(null);
  const [addMinDayOv, setAddMinDayOv] = useState<number | null>(null);
  const [addMaxUsers, setAddMaxUsers] = useState<number | null>(null);

  // Manual payout form
  const [payoutAmount, setPayoutAmount] = useState<number | null>(null);
  const [payoutRef, setPayoutRef] = useState("");
  const [payoutNote, setPayoutNote] = useState("");

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const opts = await call<{ panels: ParentPanelOption[]; gateways: string[]; gateway_fields?: GatewayFields[] }>(
        "/api/admin/partner-bots/parent-options",
      );
      setParentPanels(opts.panels ?? []);
      setParentGateways(opts.gateways ?? []);
      setParentGatewayFields(opts.gateway_fields ?? []);
      if (shopId === null) {
        // A new partner bot inherits every enabled parent gateway; the admin can untick.
        setGateways(opts.gateways ?? []);
      }
      if (shopId !== null) {
        const d = await call<PartnerDetail>(`/api/admin/partner-bots/${shopId}`);
        setDetail(d);
        setCommissionMode(d.config.commission_mode);
        setCommissionPercent(d.config.commission_percent);
        setMinGb(d.config.min_price_per_gb);
        setMinDay(d.config.min_price_per_day);
        setAllowUnlimGb(d.config.allow_unlimited_gb);
        setMinUnlimGb(d.config.min_unlimited_gb_price);
        setAllowUnlimDays(d.config.allow_unlimited_days);
        setMinUnlimDays(d.config.min_unlimited_days_price);
        setGateways(d.config.allowed_gateways ?? []);
        setGatewayOverrides(d.config.gateway_overrides ?? {});
        setAllowTrials(d.config.allow_trials);
        setTrialMaxGb(d.config.trial_max_gb);
        setTrialMaxDays(d.config.trial_max_days);
        setTrialMaxDaily(d.config.trial_max_daily);
        setAllowDiscounts(d.config.allow_discounts);
        setMaxActiveServices(d.config.max_active_services);
        setDailyGbCap(d.config.daily_gb_cap);
        setHoldSales(d.config.hold_sales);
      }
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setLoading(false);
    }
  }, [shopId, toast, errorText]);

  useEffect(() => {
    void load();
  }, [load]);

  // While a creation is in flight, read the server's checklist until it finishes.
  useEffect(() => {
    const id = install?.id;
    if (!id || install?.status !== "running") return;
    let live = true;
    const timer = window.setInterval(() => {
      call<InstallStatus>(`/api/admin/partner-bots/installs/${id}`)
        .then((data) => {
          if (live) setInstall(data);
        })
        .catch(() => {
          /* the POST reports its own error; keep the last good progress */
        });
    }, 800);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, [install?.id, install?.status]);

  const toggleGateway = (gw: string) => {
    setGateways((prev) => (prev.includes(gw) ? prev.filter((x) => x !== gw) : [...prev, gw]));
  };

  const setGatewayField = (gateway: string, key: string, value: string) => {
    setGatewayOverrides((prev) => ({
      ...prev,
      [gateway]: { ...(prev[gateway] ?? {}), [key]: value },
    }));
  };

  const selectedAddPanel = parentPanels.find((p) => p.id === addPanelId) ?? null;

  const pushPanelDraft = () => {
    if (!addPanelId) return;
    if (panelDrafts.some((d) => d.parent_panel_id === addPanelId)) return;
    setPanelDrafts((prev) => [
      ...prev,
      {
        parent_panel_id: addPanelId,
        role_id: addRoleId,
        allowed_group_ids: addGroups,
        min_price_per_gb_override: addMinGbOv,
        min_price_per_day_override: addMinDayOv,
        max_users: addMaxUsers,
      },
    ]);
    setAddPanelId(null);
    setAddRoleId(null);
    setAddGroups([]);
    setAddMinGbOv(null);
    setAddMinDayOv(null);
    setAddMaxUsers(null);
  };

  const handleCreate = async () => {
    if (!customerId || !token.trim()) return;
    const track = installId();
    setInstall({ id: track, status: "running", steps: {}, percent: 0, error: null });
    setBusy(true);
    try {
      await call("/api/admin/partner-bots", {
        method: "POST",
        body: {
          customer_id: customerId,
          token: token.trim(),
          title: title.trim(),
          install_id: track,
          commission_mode: commissionMode,
          commission_percent: commissionPercent ?? 20,
          min_price_per_gb: minGb ?? 0,
          min_price_per_day: minDay ?? 0,
          allow_unlimited_gb: allowUnlimGb,
          min_unlimited_gb_price: minUnlimGb ?? 0,
          allow_unlimited_days: allowUnlimDays,
          min_unlimited_days_price: minUnlimDays ?? 0,
          allowed_gateways: gateways,
          gateway_overrides: gatewayOverrides,
          allow_trials: allowTrials,
          trial_max_gb: trialMaxGb ?? 1,
          trial_max_days: trialMaxDays ?? 1,
          trial_max_daily: trialMaxDaily ?? 10,
          allow_discounts: allowDiscounts,
          max_active_services: maxActiveServices ?? 0,
          daily_gb_cap: dailyGbCap ?? 0,
          panels: panelDrafts,
        },
      });
      toast(isFa ? "ربات همکاری با موفقیت ساخته شد" : "Partner bot created", "ok");
      onSaved();
    } catch (err) {
      const message = errorText(err);
      setInstall((prev) => (prev ? { ...prev, status: "failed", error: message } : prev));
      toast(message, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleClonePlans = async () => {
    if (!shopId) return;
    setBusy(true);
    try {
      const res = await call<{ cloned: number }>(`/api/admin/partner-bots/${shopId}/clone-plans`, {
        method: "POST",
        body: { markup_pct: 20, limit: 25 },
      });
      toast(isFa ? `${res.cloned} پلن آماده برای این همکار ساخته شد.` : `Cloned ${res.cloned} starter plans.`);
      onSaved();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const handleOffboard = async () => {
    if (!shopId) return;
    setBusy(true);
    try {
      const res = await call<{ migrated_services: number; migrated_customers: number; disabled_bindings: number }>(
        `/api/admin/partner-bots/${shopId}/offboard`,
        { method: "POST", body: { disable_panel_admins: true } },
      );
      toast(
        isFa
          ? `همکاری متوقف شد و ${res.migrated_services} سرویس فعال به ربات اصلی منتقل شد.`
          : `Offboarded: migrated ${res.migrated_services} active services to parent shop.`,
      );
      onSaved();
      onClose();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const handleUpdate = async () => {
    if (shopId === null) return;
    setBusy(true);
    try {
      const res = await call<{ paused_plans: number }>(`/api/admin/partner-bots/${shopId}`, {
        method: "PATCH",
        body: {
          commission_mode: commissionMode,
          commission_percent: commissionPercent ?? 20,
          min_price_per_gb: minGb ?? 0,
          min_price_per_day: minDay ?? 0,
          allow_unlimited_gb: allowUnlimGb,
          min_unlimited_gb_price: minUnlimGb ?? 0,
          allow_unlimited_days: allowUnlimDays,
          min_unlimited_days_price: minUnlimDays ?? 0,
          allowed_gateways: gateways,
          gateway_overrides: gatewayOverrides,
          allow_trials: allowTrials,
          trial_max_gb: trialMaxGb ?? 1,
          trial_max_days: trialMaxDays ?? 1,
          trial_max_daily: trialMaxDaily ?? 10,
          allow_discounts: allowDiscounts,
          max_active_services: maxActiveServices ?? 0,
          daily_gb_cap: dailyGbCap ?? 0,
          hold_sales: holdSales,
        },
      });
      toast(
        isFa
          ? `تنظیمات ذخیره شد${res.paused_plans ? ` (${res.paused_plans} پلن زیر کف قیمت متوقف شد)` : ""}`
          : `Saved${res.paused_plans ? ` (${res.paused_plans} below-floor plans paused)` : ""}`,
        "ok",
      );
      onSaved();
      await load();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const handleBindPanelToExisting = async () => {
    if (shopId === null || !addPanelId) return;
    setBusy(true);
    try {
      await call(`/api/admin/partner-bots/${shopId}/panels`, {
        method: "POST",
        body: {
          parent_panel_id: addPanelId,
          role_id: addRoleId,
          allowed_group_ids: addGroups,
          min_price_per_gb_override: addMinGbOv,
          min_price_per_day_override: addMinDayOv,
          max_users: addMaxUsers,
          auto_provision: true,
        },
      });
      setAddPanelId(null);
      setAddRoleId(null);
      setAddGroups([]);
      toast(isFa ? "پنل جدید با ساخت خودکار ادمین متصل شد" : "Panel bound", "ok");
      onSaved();
      await load();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const handleRecordPayout = async () => {
    if (shopId === null || !payoutAmount || payoutAmount <= 0) return;
    setBusy(true);
    try {
      await call(`/api/admin/partner-bots/${shopId}/payouts`, {
        method: "POST",
        body: { amount: payoutAmount, reference: payoutRef, note: payoutNote },
      });
      setPayoutAmount(null);
      setPayoutRef("");
      setPayoutNote("");
      toast(isFa ? "تسویه دستی ثبت شد" : "Manual payout recorded", "ok");
      onSaved();
      await load();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Sheet
      open
      title={
        shopId === null
          ? isFa
            ? "ساخت ربات همکاری (پنل خودکار + درگاه شما)"
            : "Create Partner Bot"
          : isFa
            ? `مدیریت ربات همکاری ${detail?.bot_username ? `@${detail.bot_username}` : `#${shopId}`}`
            : `Partner Bot #${shopId}`
      }
      onClose={onClose}
    >
      {loading ? (
        <Loading />
      ) : (
        <div className="space-y-5">
          {shopId === null && install && (
            <InstallProgress
              title={isFa ? "نصب ربات همکاری" : "Partner bot installation"}
              steps={INSTALL_STEPS.map((step) => ({
                key: step.key,
                label: isFa ? step.fa : step.en,
                state: (install.steps[step.key] ?? "pending") as InstallStepState,
              }))}
              percent={install.percent}
              error={install.error}
              hint={
                install.status === "running"
                  ? isFa
                    ? "این پنجره را نبندید؛ مراحل به‌صورت زنده به‌روز می‌شوند."
                    : "Keep this open; the steps update live."
                  : undefined
              }
            />
          )}
          {detail && (
            <Section title={isFa ? "گزارش مالی و پورسانت همکار" : "Financial Summary"}>
              <div className="grid grid-cols-2 gap-3 text-xs sm:grid-cols-4">
                <div className="rounded-xl bg-[var(--bg)] p-3">
                  <div className="text-[var(--hint)]">{isFa ? "سفارش / گیگ" : "Orders / GB"}</div>
                  <div className="mt-1 font-bold">
                    {detail.summary.sold_orders} / {detail.summary.sold_gb} GB
                  </div>
                </div>
                <div className="rounded-xl bg-[var(--bg)] p-3">
                  <div className="text-[var(--hint)]">{isFa ? "فروش کل" : "Gross Sales"}</div>
                  <div className="mt-1 font-bold">
                    <Money amount={detail.summary.gross_sales} />
                  </div>
                </div>
                <div className="rounded-xl bg-[var(--bg)] p-3">
                  <div className="text-[var(--hint)]">{isFa ? "کل سهم همکار" : "Earned Share"}</div>
                  <div className="mt-1 font-bold">
                    <Money amount={detail.summary.earned_share} />
                  </div>
                </div>
                <div className="rounded-xl bg-[var(--bg)] p-3">
                  <div className="text-[var(--hint)]">{isFa ? "مانده قابل تسویه" : "Remaining Balance"}</div>
                  <div className="mt-1 font-bold text-emerald-400">
                    <Money amount={detail.summary.remaining_balance} />
                  </div>
                </div>
              </div>

              <div className="mt-4 grid grid-cols-1 gap-2 sm:grid-cols-3">
                <Field label={isFa ? "مبلغ تسویه (تومان)" : "Payout Amount"}>
                  {(id) => (
                  <NumberInput id={id} value={payoutAmount} onChange={setPayoutAmount} />
                
                  )}
                </Field>
                <Field label={isFa ? "کد پیگیری" : "Reference"}>
                  {(id) => (
                  <Input id={id} value={payoutRef} onChange={(e) => setPayoutRef(e.target.value)} />
                
                  )}
                </Field>
                <Field label={isFa ? "یادداشت" : "Note"}>
                  {(id) => (
                  <Input id={id} value={payoutNote} onChange={(e) => setPayoutNote(e.target.value)} />
                
                  )}
                </Field>
              </div>
              <div className="mt-2">
                <Button tone="primary" small busy={busy} onClick={() => void handleRecordPayout()}>
                  {isFa ? "ثبت تسویه دستی" : "Record Manual Payout"}
                </Button>
              </div>
              {detail.payouts.length > 0 && (
                <div className="mt-3 space-y-1 text-xs">
                  {detail.payouts.map((p) => (
                    <div key={p.id} className="flex items-center justify-between rounded-lg bg-[var(--bg)] px-3 py-1.5">
                      <span>
                        <Money amount={p.amount} /> {p.reference ? `· ${p.reference}` : ""}
                      </span>
                      <span className="text-[var(--hint)]">{p.paid_at.slice(0, 10)}</span>
                    </div>
                  ))}
                </div>
              )}
            </Section>
          )}

          {shopId === null && (
            <Section title={isFa ? "اطلاعات پایه ربات همکار" : "Partner Bot Identity"}>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <Field label={isFa ? "آیدی مشتری (Customer ID)" : "Customer ID"}>
                  {(id) => (
                  <NumberInput id={id} value={customerId} onChange={setCustomerId} />
                
                  )}
                </Field>
                <Field label={isFa ? "توکن ربات تلگرام" : "Bot Token"}>
                  {(id) => (
                  <Input id={id} value={token} onChange={(e) => setToken(e.target.value)} placeholder="123456:ABC..." />
                
                  )}
                </Field>
                <Field label={isFa ? "عنوان نمایشی (اختیاری)" : "Title"}>
                  {(id) => (
                  <Input id={id} value={title} onChange={(e) => setTitle(e.target.value)} />
                
                  )}
                </Field>
              </div>
            </Section>
          )}

          <Section title={isFa ? "مدل سهم همکار، کف قیمت و درگاه‌های شما" : "Commission, Floor Pricing & Gateways"}>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <Field label={isFa ? "مدل سهم همکار" : "Commission Mode"}>
                  {(id) => (
                <Select id={id}
                  value={commissionMode}
                  onChange={(e) => setCommissionMode(e.target.value as "percent" | "markup")}
                >
                  <option value="percent">{isFa ? "درصد از کل فروش (%)" : "Percent of Total Sale"}</option>
                  <option value="markup">{isFa ? "سود مازاد روی کف قیمت" : "Markup Above Floor Price"}</option>
                </Select>
              
                  )}
                </Field>
              {commissionMode === "percent" && (
                <Field label={isFa ? "درصد پورسانت (%)" : "Commission (%)"}>
                  {(id) => (
                  <NumberInput id={id} value={commissionPercent} onChange={setCommissionPercent} />
                
                  )}
                </Field>
              )}
              <Field label={isFa ? "کف قیمت هر گیگ (تومان)" : "Min Price / GB"}>
                  {(id) => (
                <NumberInput id={id} value={minGb} onChange={setMinGb} />
              
                  )}
                </Field>
              <Field label={isFa ? "کف قیمت هر روز (تومان)" : "Min Price / Day"}>
                  {(id) => (
                <NumberInput id={id} value={minDay} onChange={setMinDay} />
              
                  )}
                </Field>
              <Toggle
                checked={allowUnlimGb}
                onChange={setAllowUnlimGb}
                label={isFa ? "اجازه پلن حجم نامحدود" : "Allow Unlimited GB"}
              />
              {allowUnlimGb && (
                <Field label={isFa ? "کف قیمت حجم نامحدود" : "Min Unlimited GB Price"}>
                  {(id) => (
                  <NumberInput id={id} value={minUnlimGb} onChange={setMinUnlimGb} />
                
                  )}
                </Field>
              )}
              <Toggle
                checked={allowUnlimDays}
                onChange={setAllowUnlimDays}
                label={isFa ? "اجازه پلن زمان نامحدود" : "Allow Unlimited Days"}
              />
              {allowUnlimDays && (
                <Field label={isFa ? "کف قیمت زمان نامحدود" : "Min Unlimited Days Price"}>
                  {(id) => (
                  <NumberInput id={id} value={minUnlimDays} onChange={setMinUnlimDays} />
                
                  )}
                </Field>
              )}
              <Toggle
                checked={allowTrials}
                onChange={setAllowTrials}
                label={isFa ? "اجازه اکانت تست (با سقف شما)" : "Allow Trials (Capped)"}
              />
              <Toggle
                checked={allowDiscounts}
                onChange={setAllowDiscounts}
                label={isFa ? "اجازه کد تخفیف (بالای کف قیمت)" : "Allow Discounts (Above Floor)"}
              />
              {allowTrials && (
                <>
                  <Field label={isFa ? "سقف گیگ تست" : "Trial Max GB"}>
                  {(id) => (
                    <NumberInput id={id} value={trialMaxGb} onChange={setTrialMaxGb} />
                  
                  )}
                </Field>
                  <Field label={isFa ? "سقف روز تست" : "Trial Max Days"}>
                  {(id) => (
                    <NumberInput id={id} value={trialMaxDays} onChange={setTrialMaxDays} />
                  
                  )}
                </Field>
                  <Field label={isFa ? "سقف تست روزانه" : "Trial Daily Quota"}>
                  {(id) => (
                    <NumberInput id={id} value={trialMaxDaily} onChange={setTrialMaxDaily} />
                  
                  )}
                </Field>
                </>
              )}
              <Field label={isFa ? "سقف سرویس فعال (0 = نامحدود)" : "Max Active Services"}>
                  {(id) => (
                <NumberInput id={id} value={maxActiveServices} onChange={setMaxActiveServices} />
              
                  )}
                </Field>
              <Field label={isFa ? "سقف فروش روزانه گیگ (0 = نامحدود)" : "Daily GB Cap"}>
                  {(id) => (
                <NumberInput id={id} value={dailyGbCap} onChange={setDailyGbCap} />
              
                  )}
                </Field>
              {shopId !== null && (
                <Toggle
                  checked={holdSales}
                  onChange={setHoldSales}
                  label={isFa ? "توقف فوری فروش جدید (سرویس‌های فعلی روشن می‌مانند)" : "Hold New Sales"}
                />
              )}
            </div>

            <div className="mt-4">
              <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
                <div className="text-xs font-semibold">
                  {isFa ? "درگاه‌های فعال از ربات اصلی (پول مستقیم به حساب شما میاد؛ کارت‌به‌کارت مسدود است):" : "Inherited Parent Gateways:"}
                </div>
                <div className="flex gap-2">
                  <Button small tone="quiet" type="button" onClick={() => setGateways(parentGateways)}>
                    {isFa ? "همه" : "All"}
                  </Button>
                  <Button small tone="quiet" type="button" onClick={() => setGateways([])}>
                    {isFa ? "هیچ‌کدام" : "None"}
                  </Button>
                </div>
              </div>
              <div className="flex flex-wrap gap-2">
                {parentGateways.map((gw) => {
                  const active = gateways.includes(gw);
                  return (
                    <button
                      key={gw}
                      type="button"
                      onClick={() => toggleGateway(gw)}
                      className={`rounded-lg border px-3 py-1.5 text-xs font-semibold cursor-pointer ${
                        active
                          ? "border-emerald-400 bg-emerald-500/20 text-emerald-200"
                          : "border-[var(--line)] bg-[var(--bg)] text-[var(--hint)]"
                      }`}
                    >
                      {gw}
                    </button>
                  );
                })}
              </div>
              {gateways.length === 0 && (
                <p className="mt-2 text-xs text-amber-300">
                  {isFa
                    ? "هیچ درگاهی انتخاب نشده؛ این ربات نمی‌تواند پرداخت آنلاین بگیرد."
                    : "No gateway selected; this bot cannot take online payments."}
                </p>
              )}
              {gateways.map((gw) => {
                const spec = parentGatewayFields.find((item) => item.gateway === gw);
                if (!spec || spec.fields.length === 0) return null;
                return (
                  <div key={gw} className="mt-3 rounded-lg border border-[var(--line)] p-3">
                    <p className="mb-2 text-xs font-semibold">
                      {gw} — {isFa ? "کلید اختصاصی این نماینده (اختیاری)" : "Partner-specific credentials (optional)"}
                    </p>
                    <div className="grid grid-cols-1 gap-2 md:grid-cols-2">
                      {spec.fields.map((field) => (
                        <label key={field.key} className="text-xs">
                          <span className="mb-1 block text-[var(--hint)]">{t(`setting_${field.key}`)}</span>
                          <input
                            className="w-full rounded-lg border border-[var(--line)] bg-[var(--bg)] px-3 py-2 text-sm"
                            dir="ltr"
                            type={field.secret ? "password" : "text"}
                            value={gatewayOverrides[gw]?.[field.key] ?? ""}
                            placeholder={isFa ? "خالی = کلید والد" : "Empty = parent credential"}
                            onChange={(event) => setGatewayField(gw, field.key, event.target.value)}
                            autoComplete="off"
                          />
                        </label>
                      ))}
                    </div>
                  </div>
                );
              })}
            </div>
          </Section>

          <Section title={isFa ? "پنل‌های متصل (ساخت خودکار ادمین مخفی + انتخاب گروه‌های مجاز)" : "Bound Panels (Auto-Admin & Allowed Groups)"}>
            {detail && detail.panels.length > 0 && (
              <div className="mb-3 space-y-2 text-xs">
                {detail.panels.map((b) => (
                  <div key={b.id} className="flex flex-wrap items-center justify-between gap-2 rounded-xl bg-[var(--bg)] p-3">
                    <div>
                      <div className="font-bold">
                        {b.panel_name} ({b.provision_mode}) {!b.is_active && "— غیرفعال"}
                      </div>
                      <div className="text-[var(--hint)]">
                        groups: {b.allowed_group_ids.length ? b.allowed_group_ids.join(", ") : "ALL"}
                        {b.panel_admin_username ? ` · admin: ${b.panel_admin_username}` : ""}
                      </div>
                    </div>
                    {b.is_active && (
                      <Button
                        small
                        tone="danger"
                        busy={busy}
                        onClick={async () => {
                          await call(`/api/admin/partner-bots/${detail.shop_id}/panels/${b.id}`, { method: "DELETE" });
                          await load();
                        }}
                      >
                        {isFa ? "غیرفعال کردن پنل" : "Disable Panel"}
                      </Button>
                    )}
                  </div>
                ))}
              </div>
            )}

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <Field label={isFa ? "انتخاب پنل" : "Select Panel"}>
                  {(id) => (
                <Select id={id}
                  value={addPanelId ?? ""}
                  onChange={(e) => {
                    const id = e.target.value ? Number(e.target.value) : null;
                    setAddPanelId(id);
                    setAddRoleId(null);
                    setAddGroups([]);
                  }}
                >
                  <option value="">{isFa ? "انتخاب کنید..." : "Choose..."}</option>
                  {parentPanels.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name} ({p.kind}) {p.supports_auto_admin ? "★ Auto-Admin" : ""}
                    </option>
                  ))}
                </Select>
              
                  )}
                </Field>
              {selectedAddPanel && selectedAddPanel.roles.length > 0 && (
                <Field label={isFa ? "نقش ادمین پاسارگارد (Role)" : "PasarGuard Role"}>
                  {(id) => (
                  <Select id={id}
                    value={addRoleId ?? ""}
                    onChange={(e) => setAddRoleId(e.target.value ? Number(e.target.value) : null)}
                  >
                    <option value="">{isFa ? "انتخاب نقش..." : "Choose role..."}</option>
                    {selectedAddPanel.roles.map((r) => (
                      <option key={r.id} value={r.id}>
                        {r.name} (#{r.id})
                      </option>
                    ))}
                  </Select>
                
                  )}
                </Field>
              )}
              <Field label={isFa ? "کف قیمت هر گیگ اختصاصی این پنل (اختیاری)" : "Per-Panel Min/GB Override"}>
                  {(id) => (
                <NumberInput id={id} value={addMinGbOv} onChange={setAddMinGbOv} />
              
                  )}
                </Field>
              <Field label={isFa ? "کف قیمت هر روز اختصاصی این پنل (اختیاری)" : "Per-Panel Min/Day Override"}>
                  {(id) => (
                <NumberInput id={id} value={addMinDayOv} onChange={setAddMinDayOv} />
              
                  )}
                </Field>
              <Field label={isFa ? "سقف تعداد کاربر روی پنل (اختیاری)" : "Panel Max Users"}>
                  {(id) => (
                <NumberInput id={id} value={addMaxUsers} onChange={setAddMaxUsers} />
              
                  )}
                </Field>
            </div>

            {selectedAddPanel && selectedAddPanel.groups.length > 0 && (
              <div className="mt-3">
                <div className="mb-1.5 text-xs font-semibold">
                  {isFa ? "گروه‌ها / اینباندهای مجاز برای این همکار روی این پنل:" : "Allowed Groups / Inbounds:"}
                </div>
                <div className="flex flex-wrap gap-2">
                  {selectedAddPanel.groups.map((g) => {
                    const picked = addGroups.includes(g.id);
                    return (
                      <button
                        key={g.id}
                        type="button"
                        onClick={() =>
                          setAddGroups((prev) =>
                            prev.includes(g.id) ? prev.filter((x) => x !== g.id) : [...prev, g.id],
                          )
                        }
                        className={`rounded-lg border px-2.5 py-1 text-xs cursor-pointer ${
                          picked
                            ? "border-violet-400 bg-violet-500/20 text-violet-200"
                            : "border-[var(--line)] bg-[var(--bg)] text-[var(--hint)]"
                        }`}
                      >
                        {g.title}
                      </button>
                    );
                  })}
                </div>
              </div>
            )}

            <div className="mt-3">
              {shopId === null ? (
                <Button small onClick={pushPanelDraft} disabled={!addPanelId}>
                  {isFa ? "افزودن به لیست پنل‌ها" : "Add Panel to List"}
                </Button>
              ) : (
                <Button small tone="primary" busy={busy} onClick={() => void handleBindPanelToExisting()} disabled={!addPanelId}>
                  {isFa ? "ساخت خودکار ادمین و اتصال پنل" : "Provision & Bind Panel"}
                </Button>
              )}
            </div>

            {shopId === null && panelDrafts.length > 0 && (
              <div className="mt-3 space-y-1 text-xs">
                {panelDrafts.map((d) => (
                  <div key={d.parent_panel_id} className="flex items-center justify-between rounded-lg bg-[var(--bg)] px-3 py-1.5">
                    <span>
                      Panel #{d.parent_panel_id} {d.role_id ? `(role #${d.role_id})` : ""} · groups: {d.allowed_group_ids.join(", ") || "ALL"}
                    </span>
                    <button
                      type="button"
                      onClick={() => setPanelDrafts((prev) => prev.filter((x) => x.parent_panel_id !== d.parent_panel_id))}
                      className="text-rose-400 cursor-pointer"
                    >
                      ×
                    </button>
                  </div>
                ))}
              </div>
            )}
          </Section>

          {shopId !== null && detail && (
            <Section title={isFa ? "ابزارهای سریع همکار (کپی پلن و انتقال امن)" : "Partner Quick Actions"}>
              <div className="flex flex-wrap items-center gap-2">
                <Button small tone="quiet" disabled={busy} onClick={() => void handleClonePlans()}>
                  {isFa ? "کپی یک‌کلیکه پلن‌های آماده (+۲۰٪)" : "Clone starter plans (+20%)"}
                </Button>
                <Button small tone="danger" disabled={busy} onClick={() => void handleOffboard()}>
                  {isFa ? "قطع همکاری و انتقال امن سرویس‌ها به ربات اصلی" : "Offboard & migrate active services"}
                </Button>
              </div>
            </Section>
          )}

          <div className="flex justify-end gap-2">
            <Button tone="quiet" onClick={onClose}>
              {isFa ? "بستن" : "Close"}
            </Button>
            {shopId === null ? (
              <Button tone="primary" busy={busy} onClick={() => void handleCreate()}>
                {isFa ? "ساخت ربات همکاری" : "Create Partner Bot"}
              </Button>
            ) : (
              <Button tone="primary" busy={busy} onClick={() => void handleUpdate()}>
                {isFa ? "ذخیره تنظیمات" : "Save Changes"}
              </Button>
            )}
          </div>
        </div>
      )}
    </Sheet>
  );
}

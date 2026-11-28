// Foxima Full-Parity Extension Pack — 8-tab Admin control center.
import { useCallback, useEffect, useState } from "react";
import { call } from "../api";
import { useSession } from "../session";
import {
  Button,
  Field,
  Input,
  Loading,
  NumberInput,
  Page,
  Section,
  Select,
  Textarea,
  Toggle,
} from "../ui";

type TabId =
  | "gateways"
  | "panels"
  | "pricing"
  | "delivery"
  | "ux"
  | "security"
  | "disputes"
  | "logs"
  | "deposits"
  | "telemetry";

const TABS: { id: TabId; labelFa: string; labelEn: string }[] = [
  { id: "gateways", labelFa: "۱. درگاه‌ها و کریپتو", labelEn: "1. Gateways & Crypto" },
  { id: "panels", labelFa: "۲. پنل‌ها و تست", labelEn: "2. Panels & Trials" },
  { id: "pricing", labelFa: "۳. قیمت‌گذاری و FX", labelEn: "3. Pricing & FX" },
  { id: "delivery", labelFa: "۴. فایل و قفسه نت‌ملی", labelEn: "4. Config Files & Shelves" },
  { id: "ux", labelFa: "۵. جدول غنی و مدیا", labelEn: "5. Rich UX & Media" },
  { id: "security", labelFa: "۶. ضداسپم، کارت و پراکسی", labelEn: "6. Security, Card & Proxy" },
  { id: "disputes", labelFa: "۷. قطعی و دیسپیوت", labelEn: "7. Disputes" },
  { id: "logs", labelFa: "۸. لاگ وب و اعتماد", labelEn: "8. Web Logs & Trust" },
  { id: "deposits", labelFa: "۹. واریزهای بی‌نام", labelEn: "9. Unmatched Deposits" },
  { id: "telemetry", labelFa: "۱۰. تلمتری مینی‌اپ", labelEn: "10. Mini App Telemetry" },
];

interface JsonMap {
  [key: string]: unknown;
}

export function FoximaPack() {
  const { locale, toast } = useSession();
  const isFa = locale === "fa";
  const [tab, setTab] = useState<TabId>("gateways");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [cfg, setCfg] = useState<JsonMap>({});

  // Sub-resources
  const [fileRules, setFileRules] = useState<JsonMap[]>([]);
  const [shelves, setShelves] = useState<JsonMap[]>([]);
  const [testOverrides, setTestOverrides] = useState<JsonMap[]>([]);
  const [sectionMedia, setSectionMedia] = useState<JsonMap[]>([]);
  const [cardRules, setCardRules] = useState<JsonMap[]>([]);
  const [tempTexts, setTempTexts] = useState<JsonMap[]>([]);
  const [disputes, setDisputes] = useState<JsonMap[]>([]);
  const [tronadoDisputes, setTronadoDisputes] = useState<JsonMap[]>([]);
  const [trustQueue, setTrustQueue] = useState<JsonMap[]>([]);
  const [logFiles, setLogFiles] = useState<JsonMap[]>([]);
  const [cardDeposits, setCardDeposits] = useState<JsonMap[]>([]);
  const [telemetry, setTelemetry] = useState<JsonMap[]>([]);
  const [selectedLog, setSelectedLog] = useState("");
  const [logContent, setLogContent] = useState("");

  // Quick-add form states
  const [ruleFilename, setRuleFilename] = useState("config.txt");
  const [ruleTemplate, setRuleTemplate] = useState("{sub_url}");
  const [shelfName, setShelfName] = useState("");
  const [shelfItemsRaw, setShelfItemsRaw] = useState("");
  const [shelfTargetId, setShelfTargetId] = useState<number | null>(null);
  const [overrideUserId, setOverrideUserId] = useState<number | null>(null);
  const [overrideLimit, setOverrideLimit] = useState<number | null>(3);
  const [mediaSection, setMediaSection] = useState("start");
  const [mediaFileId, setMediaFileId] = useState("");
  const [mediaCaption, setMediaCaption] = useState("");
  const [cardRuleKind, setCardRuleKind] = useState("whitelist");
  const [cardRuleUserId, setCardRuleUserId] = useState<number | null>(null);
  const [cardRuleCard, setCardRuleCard] = useState("");
  const [tempKey, setTempKey] = useState("welcome");
  const [tempText, setTempText] = useState("");
  const [tempMinutes, setTempMinutes] = useState<number | null>(60);
  const [bulkMode, setBulkMode] = useState("percent");
  const [bulkValue, setBulkValue] = useState<number | null>(10);
  const [bulkPreview, setBulkPreview] = useState<JsonMap | null>(null);
  const [richPreview, setRichPreview] = useState("");

  const loadAll = useCallback(async () => {
    setLoading(true);
    try {
      const [
        sRes,
        frRes,
        shRes,
        toRes,
        smRes,
        crRes,
        ttRes,
        dpRes,
        tdRes,
        tqRes,
        lgRes,
        cdRes,
        tlRes,
      ] = await Promise.all([
        call<{ values: JsonMap }>("/api/admin/foxima/settings"),
        call<{ items: JsonMap[] }>("/api/admin/foxima/file-rules").catch(() => ({ items: [] })),
        call<{ shelves: JsonMap[] }>("/api/admin/foxima/shelves").catch(() => ({ shelves: [] })),
        call<{ items: JsonMap[] }>("/api/admin/foxima/test-overrides").catch(() => ({ items: [] })),
        call<{ items: Record<string, JsonMap> }>("/api/admin/foxima/section-media").catch(() => ({ items: {} })),
        call<{ items: JsonMap[] }>("/api/admin/foxima/card-rules").catch(() => ({ items: [] })),
        call<{ items: JsonMap[] }>("/api/admin/foxima/temp-texts").catch(() => ({ items: [] })),
        call<{ items: JsonMap[] }>("/api/admin/foxima/disputes").catch(() => ({ items: [] })),
        call<{ items: JsonMap[] }>("/api/admin/foxima/tronado-disputes").catch(() => ({ items: [] })),
        call<{ items: JsonMap[] }>("/api/admin/foxima/trust-queue").catch(() => ({ items: [] })),
        call<{ files: JsonMap[] }>("/api/admin/foxima/logs").catch(() => ({ files: [] })),
        call<{ items: JsonMap[] }>("/api/admin/foxima/card-deposits").catch(() => ({ items: [] })),
        call<{ items: JsonMap[] }>("/api/admin/foxima/telemetry").catch(() => ({ items: [] })),
      ]);
      setCfg(sRes.values ?? {});
      setFileRules(frRes.items ?? []);
      setShelves(shRes.shelves ?? []);
      setTestOverrides(toRes.items ?? []);
      setSectionMedia(Object.values(smRes.items ?? {}));
      setCardRules(crRes.items ?? []);
      setTempTexts(ttRes.items ?? []);
      setDisputes(dpRes.items ?? []);
      setTronadoDisputes(tdRes.items ?? []);
      setTrustQueue(tqRes.items ?? []);
      setLogFiles(lgRes.files ?? []);
      setCardDeposits(cdRes.items ?? []);
      setTelemetry(tlRes.items ?? []);
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setLoading(false);
    }
  }, [toast]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const setVal = (key: string, val: unknown) => {
    setCfg((prev) => ({ ...prev, [key]: val }));
  };

  const saveKeys = async (keys: string[]) => {
    setSaving(true);
    try {
      const payload: JsonMap = {};
      for (const k of keys) {
        if (k in cfg) payload[k] = cfg[k];
      }
      await call("/api/admin/foxima/settings", {
        method: "PATCH",
        body: { values: payload },
      });
      toast(isFa ? "تنظیمات ذخیره شد" : "Settings saved", "ok");
    } catch (e) {
      toast(String(e), "error");
    } finally {
      setSaving(false);
    }
  };

  if (loading) return <Loading />;

  const boolVal = (k: string) => Boolean(cfg[k]);
  const numVal = (k: string, fallback = 0) =>
    typeof cfg[k] === "number" ? (cfg[k] as number) : fallback;
  const strVal = (k: string) => (typeof cfg[k] === "string" ? (cfg[k] as string) : "");

  return (
    <Page
      title={isFa ? "بسته تکمیلی فاکسیما (Foxima Pack)" : "Foxima Full-Parity Pack"}
      wide
    >
      <div className="mb-4 flex flex-wrap gap-2">
        {TABS.map((tItem) => (
          <Button
            key={tItem.id}
            small
            tone={tab === tItem.id ? "primary" : "quiet"}
            onClick={() => setTab(tItem.id)}
          >
            {isFa ? tItem.labelFa : tItem.labelEn}
          </Button>
        ))}
      </div>

      {tab === "gateways" && (
        <Section
          title={isFa ? "درگاه‌های ریالیت، تترامیناتور، اطلس‌پی و کریپتو" : "Rialit, Tetraminator, AtlasPay & Crypto"}
          actions={
            <Button
              tone="primary"
              busy={saving}
              onClick={() =>
                void saveKeys([
                  "rialit_enabled",
                  "rialit_api_key",
                  "tetraminator_enabled",
                  "tetraminator_api_key",
                  "atlaspay_payment_mode",
                  "atlaspay_webhook_secret",
                  "crypto_manual_hash_enabled",
                  "crypto_amount_tolerance_pct",
                  "crypto_overpay_tolerance_pct",
                  "crypto_iranian_tolerance_pct",
                  "crypto_iranian_threshold",
                  "crypto_iranian_ttl_seconds",
                ])
              }
            >
              {isFa ? "ذخیره" : "Save"}
            </Button>
          }
        >
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            <Toggle
              checked={boolVal("rialit_enabled")}
              onChange={(v) => setVal("rialit_enabled", v)}
              label={isFa ? "فعال‌سازی درگاه Rialit" : "Enable Rialit Gateway"}
            />
            <Field label="Rialit API Key">
              {(id) => (
                <Input
                  id={id}
                  type="password"
                  value={strVal("rialit_api_key")}
                  onChange={(e) => setVal("rialit_api_key", e.target.value)}
                  placeholder="secret..."
                />
              )}
            </Field>
            <Toggle
              checked={boolVal("tetraminator_enabled")}
              onChange={(v) => setVal("tetraminator_enabled", v)}
              label={isFa ? "فعال‌سازی درگاه Tetraminator" : "Enable Tetraminator Gateway"}
            />
            <Field label="Tetraminator API Key">
              {(id) => (
                <Input
                  id={id}
                  type="password"
                  value={strVal("tetraminator_api_key")}
                  onChange={(e) => setVal("tetraminator_api_key", e.target.value)}
                  placeholder="secret..."
                />
              )}
            </Field>
            <Field label={isFa ? "حالت پرداخت AtlasPay" : "AtlasPay Payment Mode"}>
              {(id) => (
                <Select
                  id={id}
                  value={strVal("atlaspay_payment_mode") || "gateway"}
                  onChange={(e) => setVal("atlaspay_payment_mode", e.target.value)}
                >
                  <option value="gateway">gateway</option>
                  <option value="custom_card">custom_card</option>
                  <option value="both">both</option>
                </Select>
              )}
            </Field>
            <Field label="AtlasPay Webhook Secret">
              {(id) => (
                <Input
                  id={id}
                  type="password"
                  value={strVal("atlaspay_webhook_secret")}
                  onChange={(e) => setVal("atlaspay_webhook_secret", e.target.value)}
                />
              )}
            </Field>
            <Toggle
              checked={boolVal("crypto_manual_hash_enabled")}
              onChange={(v) => setVal("crypto_manual_hash_enabled", v)}
              label={isFa ? "تأیید دستی هش/لینک تراکنش کریپتو (TxID / Tronscan / Tonviewer)" : "Allow Manual Crypto TxID / Explorer Link"}
            />
            <Field label={isFa ? "تلرانس کم‌پرداخت کریپتو (%)" : "Crypto Underpay Tolerance (%)"}>
              {(id) => (
                <NumberInput
                  id={id}
                  value={numVal("crypto_amount_tolerance_pct", 1)}
                  onChange={(v) => setVal("crypto_amount_tolerance_pct", v ?? 1)}
                />
              )}
            </Field>
            <Field label={isFa ? "تلرانس بیش‌پرداخت کریپتو (%)" : "Crypto Overpay Tolerance (%)"}>
              {(id) => (
                <NumberInput
                  id={id}
                  value={numVal("crypto_overpay_tolerance_pct", 5)}
                  onChange={(v) => setVal("crypto_overpay_tolerance_pct", v ?? 5)}
                />
              )}
            </Field>
            <Field label={isFa ? "تلرانس صرافی ایرانی (%)" : "Iranian Exchange Tolerance (%)"}>
              {(id) => (
                <NumberInput
                  id={id}
                  value={numVal("crypto_iranian_tolerance_pct", 2.5)}
                  onChange={(v) => setVal("crypto_iranian_tolerance_pct", v ?? 2.5)}
                />
              )}
            </Field>
          </div>
        </Section>
      )}

      {tab === "panels" && (
        <Section
          title={isFa ? "پنل‌ها، محدودیت تغییر لوکیشن و سقف تست هر کاربر" : "Panels, Location Limits & Per-User Trial Overrides"}
          actions={
            <Button
              tone="primary"
              busy={saving}
              onClick={() =>
                void saveKeys([
                  "subscription_link_button",
                  "limit_change_location_max",
                  "debt_settlement_enabled",
                  "symbolic_limit_enabled",
                  "show_reseller_badge",
                  "manual_note_notify",
                ])
              }
            >
              {isFa ? "ذخیره" : "Save"}
            </Button>
          }
        >
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            <Toggle
              checked={boolVal("subscription_link_button")}
              onChange={(v) => setVal("subscription_link_button", v)}
              label={isFa ? "دکمه لینک مستقیم اشتراک" : "Subscription Link Button"}
            />
            <Toggle
              checked={boolVal("debt_settlement_enabled")}
              onChange={(v) => setVal("debt_settlement_enabled", v)}
              label={isFa ? "تسویه خودکار بدهی سرویس" : "Auto Debt Settlement"}
            />
            <Toggle
              checked={boolVal("symbolic_limit_enabled")}
              onChange={(v) => setVal("symbolic_limit_enabled", v)}
              label={isFa ? "نمایش حجم/روز نامحدود به‌صورت نمادین" : "Symbolic Unlimited Display"}
            />
            <Field label={isFa ? "سقف تغییر لوکیشن (0 = نامحدود)" : "Max Location Changes (0 = unlimited)"}>
              {(id) => (
                <NumberInput
                  id={id}
                  value={numVal("limit_change_location_max", 0)}
                  onChange={(v) => setVal("limit_change_location_max", v ?? 0)}
                />
              )}
            </Field>
          </div>
          <div className="mt-6 border-t border-[var(--border)] pt-4">
            <h3 className="mb-3 text-sm font-semibold">
              {isFa ? "استثنای تعداد اکانت تست برای کاربر خاص" : "Per-User Trial Overrides"}
            </h3>
            <div className="flex flex-wrap items-end gap-2">
              <Field label={isFa ? "آیدی کاربر (Customer ID)" : "Customer ID"}>
                {(id) => (
                  <NumberInput value={overrideUserId} onChange={setOverrideUserId} id={id} />
                )}
              </Field>
              <Field label={isFa ? "سقف تست" : "Max Trials"}>
                {(id) => (
                  <NumberInput value={overrideLimit} onChange={setOverrideLimit} id={id} />
                )}
              </Field>
              <Button
                tone="primary"
                onClick={async () => {
                  if (!overrideUserId) return;
                  await call("/api/admin/foxima/test-overrides", {
                    method: "POST",
                    body: { customer_id: overrideUserId, max_trials: overrideLimit ?? 1 },
                  });
                  toast(isFa ? "ثبت شد" : "Saved", "ok");
                  void loadAll();
                }}
              >
                {isFa ? "افزودن" : "Add"}
              </Button>
            </div>
            <div className="mt-3 space-y-1 text-xs">
              {testOverrides.map((row) => (
                <div key={String(row.id)} className="flex items-center justify-between rounded-lg bg-[var(--bg)] px-3 py-2">
                  <span>
                    #{String(row.customer_id)} — max={String(row.max_trials)}
                  </span>
                  <Button
                    small
                    tone="danger"
                    onClick={async () => {
                      await call(`/api/admin/foxima/test-overrides/${String(row.id)}`, { method: "DELETE" });
                      void loadAll();
                    }}
                  >
                    {isFa ? "حذف" : "Delete"}
                  </Button>
                </div>
              ))}
            </div>
          </div>
        </Section>
      )}

      {tab === "pricing" && (
        <Section
          title={isFa ? "تغییر گروهی قیمت پلن‌ها (با پیش‌نمایش Dry-Run)" : "Bulk Plan Price Adjuster"}
        >
          <div className="flex flex-wrap items-end gap-3">
            <Field label={isFa ? "نوع تغییر" : "Mode"}>
              {(id) => (
                <Select value={bulkMode} onChange={(e) => setBulkMode(e.target.value)}>
                  id={id}
                  <option value="percent">{isFa ? "درصدی (%)" : "Percent (%)"}</option>
                  <option value="fixed">{isFa ? "مبلغ ثابت (تومان)" : "Fixed (Toman)"}</option>
                </Select>
              )}
            </Field>
            <Field label={isFa ? "مقدار" : "Value"}>
              {(id) => (
                <NumberInput value={bulkValue} onChange={setBulkValue} id={id} />
              )}
            </Field>
            <Button
              onClick={async () => {
                const res = await call<JsonMap>("/api/admin/foxima/bulk-price", {
                  method: "POST",
                  body: { mode: bulkMode, delta: bulkValue ?? 0, dry_run: true },
                });
                setBulkPreview(res);
              }}
            >
              {isFa ? "پیش‌نمایش" : "Dry Run"}
            </Button>
            <Button
              tone="primary"
              onClick={async () => {
                const res = await call<JsonMap>("/api/admin/foxima/bulk-price", {
                  method: "POST",
                  body: { mode: bulkMode, delta: bulkValue ?? 0, dry_run: false },
                });
                setBulkPreview(res);
                toast(isFa ? "قیمت‌ها بروزرسانی شدند" : "Prices updated", "ok");
              }}
            >
              {isFa ? "اعمال نهایی" : "Apply"}
            </Button>
          </div>
          {bulkPreview && (
            <pre dir="ltr" className="mt-4 max-h-64 overflow-auto rounded-lg bg-[var(--bg)] p-3 text-xs">
              {JSON.stringify(bulkPreview, null, 2)}
            </pre>
          )}
        </Section>
      )}

      {tab === "delivery" && (
        <div className="space-y-4">
          <Section
            title={isFa ? "قوانین تحویل خودکار فایل کانفیگ" : "Auto Config File Delivery Rules"}
            actions={
              <Button
                tone="primary"
                busy={saving}
                onClick={() => void saveKeys(["auto_file_delivery_enabled", "config_file_custom_status"])}
              >
                {isFa ? "ذخیره" : "Save"}
              </Button>
            }
          >
            <div className="mb-4 flex flex-wrap gap-4">
              <Toggle
                checked={boolVal("auto_file_delivery_enabled")}
                onChange={(v) => setVal("auto_file_delivery_enabled", v)}
                label={isFa ? "تحویل خودکار فایل کانفیگ پس از خرید" : "Enable Auto File Delivery"}
              />
              <Toggle
                checked={boolVal("config_file_custom_status")}
                onChange={(v) => setVal("config_file_custom_status", v)}
                label={isFa ? "تحویل فایل سفارشی" : "Custom Config File Mode"}
              />
            </div>
            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              <Field label={isFa ? "نام فایل خروجی" : "Filename"}>
                {(id) => (
                  <Input value={ruleFilename} onChange={(e) => setRuleFilename(e.target.value)} id={id} />
                )}
              </Field>
              <Field label={isFa ? "قالب محتوا" : "Template"}>
                {(id) => (
                  <Textarea value={ruleTemplate} onChange={(e) => setRuleTemplate(e.target.value)} id={id} />
                )}
              </Field>
            </div>
            <div className="mt-3">
              <Button
                tone="primary"
                onClick={async () => {
                  await call("/api/admin/foxima/file-rules", {
                    method: "POST",
                    body: { filename_template: ruleFilename, extension: ".txt", caption_template: ruleTemplate },
                  });
                  toast(isFa ? "قانون اضافه شد" : "Rule created", "ok");
                  void loadAll();
                }}
              >
                {isFa ? "افزودن قانون فایل" : "Add File Rule"}
              </Button>
            </div>
            <div className="mt-4 space-y-1 text-xs">
              {fileRules.map((r) => (
                <div key={String(r.id)} className="flex items-center justify-between rounded-lg bg-[var(--bg)] px-3 py-2">
                  <span>{String(r.filename_template ?? r.id)}{String(r.extension ?? "")}</span>
                  <Button
                    small
                    tone="danger"
                    onClick={async () => {
                      await call(`/api/admin/foxima/file-rules/${String(r.id)}`, { method: "DELETE" });
                      void loadAll();
                    }}
                  >
                    {isFa ? "حذف" : "Delete"}
                  </Button>
                </div>
              ))}
            </div>
          </Section>

          <Section title={isFa ? "قفسه‌های کانفیگ نت‌ملی (National Network Shelves)" : "National Network Shelves"}>
            <div className="flex flex-wrap items-end gap-2">
              <Field label={isFa ? "نام قفسه" : "Shelf Name"}>
                {(id) => (
                  <Input value={shelfName} onChange={(e) => setShelfName(e.target.value)} id={id} />
                )}
              </Field>
              <Button
                tone="primary"
                onClick={async () => {
                  if (!shelfName.trim()) return;
                  await call("/api/admin/foxima/shelves", {
                    method: "POST",
                    body: { name: shelfName.trim() },
                  });
                  setShelfName("");
                  void loadAll();
                }}
              >
                {isFa ? "ساخت قفسه" : "Create Shelf"}
              </Button>
            </div>
            <div className="mt-4 grid grid-cols-1 gap-3 md:grid-cols-2">
              <Field label={isFa ? "آیدی قفسه برای شارژ" : "Shelf ID"}>
                {(id) => (
                  <NumberInput value={shelfTargetId} onChange={setShelfTargetId} id={id} />
                )}
              </Field>
              <Field label={isFa ? "کانفیگ‌ها (هر خط یک مورد)" : "Payloads (one per line)"}>
                {(id) => (
                  <Textarea value={shelfItemsRaw} onChange={(e) => setShelfItemsRaw(e.target.value)} id={id} />
                )}
              </Field>
            </div>
            <div className="mt-2">
              <Button
                onClick={async () => {
                  if (!shelfTargetId || !shelfItemsRaw.trim()) return;
                  const payloads = shelfItemsRaw
                    .split("\n")
                    .map((s) => s.trim())
                    .filter(Boolean);
                  await call(`/api/admin/foxima/shelves/${shelfTargetId}/items`, {
                    method: "POST",
                    body: { payloads },
                  });
                  setShelfItemsRaw("");
                  toast(isFa ? "موجودی قفسه اضافه شد" : "Shelf stocked", "ok");
                  void loadAll();
                }}
              >
                {isFa ? "افزودن به قفسه" : "Stock Items"}
              </Button>
            </div>
            <div className="mt-3 space-y-1 text-xs">
              {shelves.map((s) => (
                <div key={String(s.id)} className="rounded-lg bg-[var(--bg)] px-3 py-2">
                  #{String(s.id)} {String(s.name)} — available: {String(s.available ?? 0)}
                </div>
              ))}
            </div>
          </Section>
        </div>
      )}

      {tab === "ux" && (
        <div className="space-y-4">
          <Section
            title={isFa ? "جدول غنی، حالت اجباری مینی‌اپ و مدیای ۱۰ بخش" : "Rich Tables, Forced Mini App & Section Media"}
            actions={
              <Button
                tone="primary"
                busy={saving}
                onClick={() =>
                  void saveKeys([
                    "rich_tables_enabled",
                    "rich_buttons_enabled",
                    "forced_miniapp_mode",
                    "auto_remove_reply_keyboard",
                    "wheel_resellers_enabled",
                    "lottery_resellers_enabled",
                    "first_wheel_free",
                    "score_system_enabled",
                  ])
                }
              >
                {isFa ? "ذخیره" : "Save"}
              </Button>
            }
          >
            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              <Toggle
                checked={boolVal("rich_tables_enabled")}
                onChange={(v) => setVal("rich_tables_enabled", v)}
                label={isFa ? "جدول غنی تلگرام (بدون نیاز به پرمیوم)" : "Rich HTML Tables (No Premium Needed)"}
              />
              <Toggle
                checked={boolVal("rich_buttons_enabled")}
                onChange={(v) => setVal("rich_buttons_enabled", v)}
                label={isFa ? "دکمه‌های شیشه‌ای غنی" : "Rich Buttons"}
              />
              <Toggle
                checked={boolVal("forced_miniapp_mode")}
                onChange={(v) => setVal("forced_miniapp_mode", v)}
                label={isFa ? "حالت اجباری مینی‌اپ" : "Forced Mini App Mode"}
              />
              <Toggle
                checked={boolVal("auto_remove_reply_keyboard")}
                onChange={(v) => setVal("auto_remove_reply_keyboard", v)}
                label={isFa ? "حذف خودکار کیبورد متنی" : "Auto Remove Reply Keyboard"}
              />
            </div>
            <div className="mt-4">
              <Button
                onClick={async () => {
                  const res = await call<{ html: string }>("/api/admin/foxima/rich-table/preview", {
                    method: "POST",
                    body: {
                      title: isFa ? "وضعیت سرویس نمونه" : "Sample Service",
                      rows: [
                        { label: isFa ? "وضعیت" : "Status", value: isFa ? "فعال" : "Active" },
                        { label: isFa ? "حجم" : "Traffic", value: "12.4 / 50 GB" },
                      ],
                    },
                  });
                  setRichPreview(res.html ?? "");
                }}
              >
                {isFa ? "پیش‌نمایش جدول غنی" : "Preview Rich Table"}
              </Button>
              {richPreview && (
                <pre dir="ltr" className="mt-2 overflow-auto rounded-lg bg-[var(--bg)] p-3 text-xs">
                  {richPreview}
                </pre>
              )}
            </div>
            <div className="mt-5 grid grid-cols-1 gap-3 border-t border-[var(--border)] pt-4 md:grid-cols-3">
              <Field label={isFa ? "بخش" : "Section"}>
                {(id) => (
                  <Input value={mediaSection} onChange={(e) => setMediaSection(e.target.value)} id={id} />
                )}
              </Field>
              <Field label="Telegram file_id / URL">
                {(id) => (
                  <Input value={mediaFileId} onChange={(e) => setMediaFileId(e.target.value)} id={id} />
                )}
              </Field>
              <Field label={isFa ? "کپشن" : "Caption"}>
                {(id) => (
                  <Input value={mediaCaption} onChange={(e) => setMediaCaption(e.target.value)} id={id} />
                )}
              </Field>
            </div>
            <div className="mt-2">
              <Button
                tone="primary"
                onClick={async () => {
                  if (!mediaSection.trim() || !mediaFileId.trim()) return;
                  await call(`/api/admin/foxima/section-media/${encodeURIComponent(mediaSection.trim())}`, {
                    method: "PUT",
                    body: { media_type: "photo", file_id: mediaFileId.trim(), caption: mediaCaption },
                  });
                  toast(isFa ? "مدیای بخش ذخیره شد" : "Media saved", "ok");
                  void loadAll();
                }}
              >
                {isFa ? "ذخیره مدیا" : "Save Section Media"}
              </Button>
            </div>
            <div className="mt-3 space-y-1 text-xs">
              {sectionMedia.map((m) => (
                <div key={String(m.section_id)} className="flex items-center justify-between rounded-lg bg-[var(--bg)] px-3 py-2">
                  <span>{String(m.section_id)} ({String(m.media_type)})</span>
                  <Button
                    small
                    tone="danger"
                    onClick={async () => {
                      await call(`/api/admin/foxima/section-media/${encodeURIComponent(String(m.section_id))}`, { method: "DELETE" });
                      void loadAll();
                    }}
                  >
                    {isFa ? "حذف" : "Delete"}
                  </Button>
                </div>
              ))}
            </div>
          </Section>

          <Section title={isFa ? "متن‌های موقت ربات (بازگشت خودکار ۱ دقیقه تا ۷۲ ساعت)" : "Temporary Bot Texts (Auto-Revert)"}>
            <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
              <Field label={isFa ? "کلید متن" : "Text Key"}>
                {(id) => (
                  <Input value={tempKey} onChange={(e) => setTempKey(e.target.value)} id={id} />
                )}
              </Field>
              <Field label={isFa ? "مدت (دقیقه)" : "Duration (min)"}>
                {(id) => (
                  <NumberInput value={tempMinutes} onChange={setTempMinutes} id={id} />
                )}
              </Field>
              <Field label={isFa ? "متن موقت" : "Temporary Content"}>
                {(id) => (
                  <Input value={tempText} onChange={(e) => setTempText(e.target.value)} id={id} />
                )}
              </Field>
            </div>
            <div className="mt-2">
              <Button
                tone="primary"
                onClick={async () => {
                  if (!tempKey.trim() || !tempText.trim()) return;
                  await call("/api/admin/foxima/temp-texts", {
                    method: "POST",
                    body: { lang: isFa ? "fa" : "en", text_key: tempKey.trim(), temporary_value: tempText, ttl_minutes: tempMinutes ?? 60 },
                  });
                  setTempText("");
                  void loadAll();
                }}
              >
                {isFa ? "اعمال متن موقت" : "Activate Temporary Text"}
              </Button>
            </div>
            <div className="mt-3 space-y-1 text-xs">
              {tempTexts.map((item) => (
                <div key={String(item.id)} className="flex items-center justify-between rounded-lg bg-[var(--bg)] px-3 py-2">
                  <span>{String(item.text_key)} — expires: {String(item.expires_at)}</span>
                  <Button
                    small
                    onClick={async () => {
                      await call(`/api/admin/foxima/temp-texts/${String(item.id)}/revert`, { method: "POST" });
                      void loadAll();
                    }}
                  >
                    {isFa ? "بازگردانی فوری" : "Revert Now"}
                  </Button>
                </div>
              ))}
            </div>
          </Section>
        </div>
      )}

      {tab === "security" && (
        <Section
          title={isFa ? "ضداسپم، پراکسی تلگرام/پنل و قوانین کارت‌به‌کارت" : "Anti-Spam, Proxies & Card Access Rules"}
          actions={
            <Button
              tone="primary"
              busy={saving}
              onClick={() =>
                void saveKeys([
                  "antispam_enabled",
                  "antispam_max_messages",
                  "antispam_window_seconds",
                  "antispam_mute_seconds",
                  "proxy_telegram_enabled",
                  "proxy_telegram_url",
                  "proxy_panel_enabled",
                  "proxy_panel_url",
                  "card_verify_scope",
                  "card_unverified_expire_minutes",
                  "card_sbv_enabled",
                  "auth_scope",
                  "verify_by_user_code",
                ])
              }
            >
              {isFa ? "ذخیره" : "Save"}
            </Button>
          }
        >
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            <Toggle
              checked={boolVal("antispam_enabled")}
              onChange={(v) => setVal("antispam_enabled", v)}
              label={isFa ? "فعال‌سازی ضداسپم (میوت موقت)" : "Enable Anti-Spam"}
            />
            <Field label={isFa ? "سقف پیام در پنجره زمانی" : "Max Messages"}>
              {(id) => (
                <NumberInput value={numVal("antispam_max_messages", 8)} onChange={(v) => setVal("antispam_max_messages", v ?? 8)} id={id} />
              )}
            </Field>
            <Field label={isFa ? "پنجره زمانی (ثانیه)" : "Window (sec)"}>
              {(id) => (
                <NumberInput value={numVal("antispam_window_seconds", 10)} onChange={(v) => setVal("antispam_window_seconds", v ?? 10)} id={id} />
              )}
            </Field>
            <Field label={isFa ? "مدت میوت (ثانیه)" : "Mute (sec)"}>
              {(id) => (
                <NumberInput value={numVal("antispam_mute_seconds", 30)} onChange={(v) => setVal("antispam_mute_seconds", v ?? 30)} id={id} />
              )}
            </Field>
            <Toggle
              checked={boolVal("proxy_telegram_enabled")}
              onChange={(v) => setVal("proxy_telegram_enabled", v)}
              label={isFa ? "پراکسی اتصال به تلگرام" : "Telegram Proxy"}
            />
            <Field label="Telegram Proxy URL (http/https/socks5)">
              {(id) => (
                <Input value={strVal("proxy_telegram_url")} onChange={(e) => setVal("proxy_telegram_url", e.target.value)} id={id} />
              )}
            </Field>
            <Toggle
              checked={boolVal("proxy_panel_enabled")}
              onChange={(v) => setVal("proxy_panel_enabled", v)}
              label={isFa ? "پراکسی اتصال به پنل‌ها" : "Panel Proxy"}
            />
            <Field label="Panel Proxy URL">
              {(id) => (
                <Input value={strVal("proxy_panel_url")} onChange={(e) => setVal("proxy_panel_url", e.target.value)} id={id} />
              )}
            </Field>
            <Field label={isFa ? "انقضای سفارش کارت احرازنشده (دقیقه)" : "Unverified Card Expire (min)"}>
              {(id) => (
                <NumberInput
                  id={id}
                  value={numVal("card_unverified_expire_minutes", 0)}
                  onChange={(v) => setVal("card_unverified_expire_minutes", v ?? 0)}
                />
              )}
            </Field>
            <Toggle
              checked={boolVal("verify_by_user_code")}
              onChange={(v) => setVal("verify_by_user_code", v)}
              label={isFa ? "احراز هویت با کد اختصاصی کاربر" : "Verify by User Code"}
            />
          </div>

          <div className="mt-6 border-t border-[var(--border)] pt-4">
            <h3 className="mb-3 text-sm font-semibold">
              {isFa ? "لیست سفید / مسدودسازی کارت برای کاربر" : "Card Access Rules"}
            </h3>
            <div className="flex flex-wrap items-end gap-2">
              <Field label={isFa ? "نوع قانون" : "Kind"}>
                {(id) => (
                  <Select value={cardRuleKind} onChange={(e) => setCardRuleKind(e.target.value)}>
                    id={id}
                    <option value="whitelist">whitelist</option>
                    <option value="block_user">block_user</option>
                    <option value="auto_approve">auto_approve</option>
                  </Select>
                )}
              </Field>
              <Field label={isFa ? "آیدی کاربر" : "Customer ID"}>
                {(id) => (
                  <NumberInput value={cardRuleUserId} onChange={setCardRuleUserId} id={id} />
                )}
              </Field>
              <Field label={isFa ? "شماره کارت (اختیاری)" : "Card Number"}>
                {(id) => (
                  <Input value={cardRuleCard} onChange={(e) => setCardRuleCard(e.target.value)} id={id} />
                )}
              </Field>
              <Button
                tone="primary"
                onClick={async () => {
                  await call("/api/admin/foxima/card-rules", {
                    method: "POST",
                    body: { rule_kind: cardRuleKind, customer_id: cardRuleUserId, card_number: cardRuleCard },
                  });
                  void loadAll();
                }}
              >
                {isFa ? "افزودن" : "Add"}
              </Button>
            </div>
            <div className="mt-3 space-y-1 text-xs">
              {cardRules.map((r) => (
                <div key={String(r.id)} className="flex items-center justify-between rounded-lg bg-[var(--bg)] px-3 py-2">
                  <span>{String(r.rule_kind)} — user={String(r.customer_id ?? "*")} card={String(r.card_number ?? "*")}</span>
                  <Button
                    small
                    tone="danger"
                    onClick={async () => {
                      await call(`/api/admin/foxima/card-rules/${String(r.id)}`, { method: "DELETE" });
                      void loadAll();
                    }}
                  >
                    {isFa ? "حذف" : "Delete"}
                  </Button>
                </div>
              ))}
            </div>
          </div>
        </Section>
      )}

      {tab === "disputes" && (
        <div className="space-y-4">
          <Section title={isFa ? "گزارش قطعی سرویس‌ها (Service Disputes)" : "Service Outage Disputes"}>
            <div className="space-y-2 text-xs">
              {disputes.length === 0 && <p className="text-[var(--muted)]">{isFa ? "موردی ثبت نشده است." : "No disputes."}</p>}
              {disputes.map((d) => (
                <div key={String(d.id)} className="flex items-center justify-between rounded-lg bg-[var(--bg)] p-3">
                  <div>
                    <div className="font-semibold">
                      #{String(d.id)} — service #{String(d.service_id)} ({String(d.status)})
                    </div>
                    <div className="text-[var(--muted)]">{String(d.reason ?? "")}</div>
                  </div>
                  {d.status === "open" && (
                    <Button
                      small
                      tone="primary"
                      onClick={async () => {
                        await call(`/api/admin/foxima/disputes/${String(d.id)}/resolve`, {
                          method: "POST",
                          body: { status: "resolved", reply: "Resolved by admin" },
                        });
                        void loadAll();
                      }}
                    >
                      {isFa ? "بستن گزارش" : "Resolve"}
                    </Button>
                  )}
                </div>
              ))}
            </div>
          </Section>
          <Section title={isFa ? "رویدادهای دیسپیوت ترونادو (Tronado)" : "Tronado Dispute Events"}>
            <div className="space-y-1 text-xs">
              {tronadoDisputes.length === 0 && <p className="text-[var(--muted)]">{isFa ? "رویدادی ثبت نشده است." : "No events."}</p>}
              {tronadoDisputes.map((ev) => (
                <div key={String(ev.id)} className="rounded-lg bg-[var(--bg)] px-3 py-2">
                  #{String(ev.id)} — {String(ev.event_id)} ({String(ev.status)})
                </div>
              ))}
            </div>
          </Section>
        </div>
      )}

      {tab === "logs" && (
        <div className="space-y-4">
          <Section title={isFa ? "مشاهده امن لاگ‌های وب (با سانسور خودکار اسرار)" : "Masked Web Log Viewer"}>
            <div className="flex flex-wrap items-center gap-2">
              <Select value={selectedLog} onChange={(e) => setSelectedLog(e.target.value)}>
                <option value="">{isFa ? "انتخاب فایل لاگ..." : "Select log file..."}</option>
                {logFiles.map((f) => (
                  <option key={String(f.name)} value={String(f.name)}>
                    {String(f.name)} ({String(f.size ?? 0)} B)
                  </option>
                ))}
              </Select>
              <Button
                tone="primary"
                onClick={async () => {
                  if (!selectedLog) return;
                  const res = await call<{ lines: string[] }>(
                    `/api/admin/foxima/logs/read?filename=${encodeURIComponent(selectedLog)}&tail=200`,
                  );
                  setLogContent((res.lines ?? []).join("\n"));
                }}
              >
                {isFa ? "خواندن لاگ" : "Read Tail"}
              </Button>
            </div>
            {logContent && (
              <pre dir="ltr" className="mt-3 max-h-96 overflow-auto rounded-lg bg-[var(--bg)] p-3 font-mono text-xs">
                {logContent}
              </pre>
            )}
          </Section>

          <Section
            title={isFa ? "صف کانال اعتماد (Public Trust Channel)" : "Public Trust Channel Queue"}
            actions={
              <Button
                tone="primary"
                busy={saving}
                onClick={() => void saveKeys(["trust_channel_cta_label"])}
              >
                {isFa ? "ذخیره" : "Save"}
              </Button>
            }
          >
            <Field label={isFa ? "متن دکمه CTA زیر پیام‌های کانال اعتماد" : "Trust Channel CTA Label"}>
              {(id) => (
                <Input
                  id={id}
                  value={strVal("trust_channel_cta_label")}
                  onChange={(e) => setVal("trust_channel_cta_label", e.target.value)}
                />
              )}
            </Field>
            <div className="mt-3 space-y-1 text-xs">
              {trustQueue.length === 0 && <p className="text-[var(--muted)]">{isFa ? "صف خالی است." : "Queue is empty."}</p>}
              {trustQueue.map((q) => (
                <div key={String(q.id)} className="rounded-lg bg-[var(--bg)] px-3 py-2">
                  #{String(q.id)} [{String(q.event_kind)}] — {String(q.status)}
                </div>
              ))}
            </div>
          </Section>
        </div>
      )}
      {tab === "deposits" && (
        <Section
          title={isFa ? "واریزهای بانکی بی‌نام (Forapp)" : "Unmatched Bank Deposits (Forapp)"}
          actions={
            <Button tone="quiet" onClick={() => void loadAll()}>
              {isFa ? "به‌روزرسانی" : "Refresh"}
            </Button>
          }
        >
          <div className="space-y-2 text-xs">
            {cardDeposits.length === 0 && (
              <p className="text-[var(--muted)]">
                {isFa ? "واریز بی‌نامی در انتظار نیست." : "No unmatched deposits waiting."}
              </p>
            )}
            {cardDeposits.map((row) => (
              <DepositRow key={String(row.id)} row={row} isFa={isFa} onDone={() => void loadAll()} />
            ))}
          </div>
        </Section>
      )}

      {tab === "telemetry" && (
        <Section
          title={isFa ? "تلمتری مینی‌اپ (آخرین ۱۰۰ رویداد)" : "Mini App Telemetry (last 100 events)"}
        >
          <div className="space-y-1 text-xs">
            {telemetry.length === 0 && (
              <p className="text-[var(--muted)]">{isFa ? "رویدادی ثبت نشده." : "No events yet."}</p>
            )}
            {telemetry.map((row) => (
              <div key={String(row.id)} className="rounded-lg bg-[var(--bg)] px-3 py-2">
                <div className="font-semibold">
                  [{String(row.kind)}] {String(row.action)} — {String(row.screen)}
                </div>
                <div className="text-[var(--muted)]">
                  user={String(row.customer_id ?? "—")} · {String(row.created_at ?? "")}
                </div>
              </div>
            ))}
          </div>
        </Section>
      )}
    </Page>
  );
}

function DepositRow({ row, isFa, onDone }: { row: JsonMap; isFa: boolean; onDone: () => void }) {
  const [paymentId, setPaymentId] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const toman = Math.floor(Number(row.amount_rial ?? 0) / 10);
  const run = async (path: string, body?: JsonMap) => {
    setBusy(true);
    try {
      await call(path, { method: "POST", body });
      onDone();
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="rounded-lg bg-[var(--bg)] p-3">
      <div className="font-semibold">
        #{String(row.id)} — {toman.toLocaleString("en-US")} {isFa ? "تومان" : "Toman"}
      </div>
      <div className="mt-1 break-all text-[var(--muted)]">{String(row.text ?? "")}</div>
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <div className="w-40">
          <NumberInput
            value={paymentId}
            onChange={setPaymentId}
            placeholder={isFa ? "شناسه پرداخت" : "Payment id"}
          />
        </div>
        <Button
          small
          tone="primary"
          busy={busy}
          disabled={!paymentId}
          onClick={() =>
            void run(`/api/admin/foxima/card-deposits/${String(row.id)}/attach`, {
              payment_id: paymentId,
            })
          }
        >
          {isFa ? "وصل به پرداخت" : "Attach"}
        </Button>
        <Button
          small
          tone="quiet"
          busy={busy}
          onClick={() => void run(`/api/admin/foxima/card-deposits/${String(row.id)}/ignore`)}
        >
          {isFa ? "نادیده بگیر" : "Ignore"}
        </Button>
      </div>
    </div>
  );
}

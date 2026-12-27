// Operational tools: panels and tests, delivery files, media, card rules, disputes, logs,
// unmatched deposits and Mini App events. Every setting these screens used to duplicate now
// lives on its own settings page.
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
  { id: "panels", labelFa: "استثنای تست کاربران", labelEn: "Per-user trial overrides" },
  { id: "delivery", labelFa: "قوانین و قفسه‌های فایل", labelEn: "File rules & shelves" },
  { id: "ux", labelFa: "حساب و رسانه‌ها", labelEn: "Account & media" },
  { id: "security", labelFa: "قوانین کارت و متن‌های موقت", labelEn: "Card rules & temporary texts" },
  { id: "disputes", labelFa: "قطعی و دیسپیوت", labelEn: "Disputes" },
  { id: "logs", labelFa: "لاگ وب و اعتماد", labelEn: "Web Logs & Trust" },
  { id: "deposits", labelFa: "واریزهای بی‌نام", labelEn: "Unmatched Deposits" },
  { id: "telemetry", labelFa: "تلمتری مینی‌اپ", labelEn: "Mini App Telemetry" },
];

interface JsonMap {
  [key: string]: unknown;
}

function OutageTags({ rows }: { rows: JsonMap[] }) {
  const totals = new Map<string, number>();
  for (const row of rows) {
    const networks = Array.isArray(row.operators) ? row.operators : [];
    for (const tag of new Set([row.province, ...networks])) {
      if (typeof tag === "string" && tag) totals.set(tag, (totals.get(tag) ?? 0) + 1);
    }
  }
  if (!totals.size) return null;
  return (
    <div className="my-2 flex flex-wrap gap-2 text-xs">
      {[...totals].sort((a, b) => b[1] - a[1]).map(([label, count]) => (
        <span key={label} className={rows.some((r) => r.province === label)
          ? "rounded-full bg-sky-100 px-2 py-1 text-sky-900"
          : "rounded-full bg-amber-100 px-2 py-1 text-amber-900"}>
          <bdi>{label}</bdi>{rows.length > 1 && <strong> × {count}</strong>}
        </span>
      ))}
    </div>
  );
}

export function Operations() {
  const { locale, toast } = useSession();
  const isFa = locale === "fa";
  const [tab, setTab] = useState<TabId>("delivery");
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
  const [ruleFilename, setRuleFilename] = useState("{username}");
  const [ruleTemplate, setRuleTemplate] = useState("");
  const [ruleTarget, setRuleTarget] = useState("config");
  const [ruleExtension, setRuleExtension] = useState("txt");
  const cleanExtension = ruleExtension.trim().replace(/^\./, "").toLowerCase();
  const stem = ruleFilename.trim().toLowerCase().endsWith("." + cleanExtension)
    ? ruleFilename.trim().slice(0, -cleanExtension.length - 1) : ruleFilename.trim();
  const validFile = !!stem && stem.length <= 160 && /^[a-z0-9]{1,12}$/.test(cleanExtension) && ruleTemplate.length <= 1024;
  const [shelfName, setShelfName] = useState("");
  const [shelfItemsRaw, setShelfItemsRaw] = useState("");
  const [shelfTargetId, setShelfTargetId] = useState<number | null>(null);
  const [overrideUserId, setOverrideUserId] = useState<number | null>(null);
  const [overrideLimit, setOverrideLimit] = useState<number | null>(3);
  const [mediaSection, setMediaSection] = useState("start");
  const [mediaType, setMediaType] = useState("photo");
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
        call<{ items: Record<string, JsonMap> }>("/api/admin/foxima/section-media").catch(() => ({ items: {} as Record<string, JsonMap> })),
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
      const first = smRes.items?.start;
      setMediaSection("start");
      setMediaType(String(first?.media_type ?? "photo"));
      setMediaFileId(String(first?.file_id ?? ""));
      setMediaCaption(String(first?.caption ?? ""));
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
      title={isFa ? "ابزارها و عملیات" : "Tools & Operations"}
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
          title={isFa ? "سقف تست هر کاربر" : "Per-User Trial Overrides"}
        >
          <div className="mt-0 border-t-0 pt-0">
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
          <Section title={isFa ? "ارسال خودکار فایل" : "Automatic file delivery"} actions={
            <Button tone="primary" busy={saving} onClick={() => void saveKeys(["auto_file_delivery_enabled"])}>
              {isFa ? "ذخیره" : "Save"}
            </Button>
          }>
            <Toggle checked={boolVal("auto_file_delivery_enabled")}
              onChange={(v) => setVal("auto_file_delivery_enabled", v)}
              label={isFa ? "ارسال فایل کانفیگ پس از خرید یا تست اشتراک تکی" : "Send a config file after an individual subscription purchase or trial"} />
          </Section>
          <Section title={isFa ? "قوانین فایل" : "File rules"}>
            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              <Field label={isFa ? "نوع فایل" : "File type"}>
                {(id) => <Select id={id} value={ruleTarget} onChange={e => {
                  setRuleTarget(e.target.value);
                  setRuleExtension(e.target.value === "wireguard" ? "conf" : "txt");
                }}>
                  <option value="config">{isFa ? "ارسال خودکار" : "Automatic delivery"}</option>
                  <option value="wireguard">WireGuard</option>
                  <option value="all_links">{isFa ? "همه لینک‌ها" : "All links"}</option>
                  <option value="all_configs">{isFa ? "همه کانفیگ‌ها" : "All configs"}</option>
                  <option value="*">{isFa ? "همه انواع" : "All types"}</option>
                </Select>}
              </Field>
              <Field label={isFa ? "نام فایل بدون پسوند" : "Filename without extension"}>
                {(id) => <Input value={ruleFilename} maxLength={160} onChange={e => setRuleFilename(e.target.value)} id={id} />}
              </Field>
              <Field label={isFa ? "پسوند (۱ تا ۱۲ حرف لاتین یا رقم)" : "Extension (1–12 letters or digits)"}>
                {(id) => <Input value={ruleExtension} onChange={e => setRuleExtension(e.target.value)} id={id} />}
              </Field>
              <Field label={isFa ? "توضیح زیر فایل" : "File caption"}>
                {(id) => <Textarea value={ruleTemplate} maxLength={1024} onChange={e => setRuleTemplate(e.target.value)} id={id} />}
              </Field>
            </div>
            <p className="my-3 text-sm">{isFa ? "متغیرهای نام و توضیح" : "Name and caption variables"} <bdi>{"{username} · {panel} · {plan}"}</bdi></p>
            <Button tone="primary" disabled={!validFile} busy={saving} onClick={async () => {
              setSaving(true);
              try {
                const body = { target_key: ruleTarget, filename_template: stem, extension: cleanExtension, caption_template: ruleTemplate };
                const created = await call<{ id: number }>("/api/admin/foxima/file-rules", { method: "POST", body });
                setFileRules(prev => [{ ...body, id: created.id }, ...prev]);
                toast(isFa ? "قانون اضافه شد" : "Rule created", "ok");
              } catch (e) {
                toast(String(e), "error");
              } finally {
                setSaving(false);
              }
            }}>
              {isFa ? "افزودن قانون فایل" : "Add File Rule"}
            </Button>
            <div className="mt-4 space-y-1 text-xs">
              {fileRules.map((r) => (
                <div key={String(r.id)} className="flex items-center justify-between rounded-lg bg-[var(--bg)] px-3 py-2">
                  <bdi>{String(r.target_key ?? "*")} · {String(r.filename_template ?? r.id)}.{String(r.extension ?? "")}</bdi>
                  <Button
                    small
                    tone="danger"
                    onClick={async () => {
                      try {
                        await call(`/api/admin/foxima/file-rules/${String(r.id)}`, { method: "DELETE" });
                        setFileRules(prev => prev.filter(item => item.id !== r.id));
                      } catch (e) {
                        toast(String(e), "error");
                      }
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
          {Array.isArray(cfg.account_keyboard_layout) && <Section
            title={isFa ? "چیدمان حساب و کیف پول" : "Account and wallet layout"}
            actions={<Button busy={saving} tone="primary" onClick={() => void saveKeys(["account_keyboard_layout"])}>
              {isFa ? "ذخیره چیدمان" : "Save layout"}
            </Button>}>
            <AccountLayout fa={isFa} rows={cfg.account_keyboard_layout as AccountCell[][]}
              change={rows => setVal("account_keyboard_layout", rows)} />
          </Section>}
          <Section title={isFa ? "مدیای ۱۰ بخش" : "Section Media"}>
            <div className="mt-0 grid grid-cols-1 gap-3 border-t-0 pt-0 md:grid-cols-3">
              <Field label={isFa ? "بخش" : "Section"}>
                {(id) => (
                  <Select id={id} value={mediaSection} onChange={e => {
                    const section = e.target.value;
                    const record = sectionMedia.find(item => item.section_id === section);
                    setMediaSection(section);
                    setMediaType(String(record?.media_type ?? "photo"));
                    setMediaFileId(String(record?.file_id ?? ""));
                    setMediaCaption(String(record?.caption ?? ""));
                  }}>
                    {["start", "buy", "renew", "trial", "services", "wallet", "support", "tariffs", "help", "card"].map((key, index) =>
                      <option key={key} value={key}>{isFa ? ["شروع", "خرید", "تمدید", "تست", "سرویس‌ها", "کیف پول", "پشتیبانی", "تعرفه", "آموزش", "پرداخت کارتی"][index] : key}</option>)}
                  </Select>
                )}
              </Field>
              <Field label={isFa ? "نوع رسانه" : "Media type"}>
                {(id) => (
                  <Select id={id} value={mediaType} onChange={e => setMediaType(e.target.value)}>
                    {["photo","animation","video","sticker"].map((key, i) =>
                      <option key={key} value={key}>{isFa ? ["عکس","گیف","ویدیو","استیکر"][i] : key}</option>)}
                  </Select>
                )}
              </Field>
              <Field label="Telegram file_id / URL">
                {(id) => (
                  <Input value={mediaFileId} onChange={(e) => setMediaFileId(e.target.value)} id={id} />
                )}
              </Field>
              <Field label={isFa ? "کپشن" : "Caption"}>
                {(id) => (
                  <Input disabled={mediaType === "sticker"} value={mediaCaption} onChange={(e) => setMediaCaption(e.target.value)} id={id} />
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
                    body: { media_type: mediaType, file_id: mediaFileId.trim(), caption: mediaType === "sticker" ? "" : mediaCaption },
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
        <Section title={isFa ? "قوانین کارت‌به‌کارت و متن‌های موقت" : "Card Access Rules & Temporary Texts"}>
            <h3 className="mb-3 text-sm font-semibold">
              {isFa ? "لیست سفید / مسدودسازی کارت برای کاربر" : "Card Access Rules"}
            </h3>
            <div className="flex flex-wrap items-end gap-2">
              <Field label={isFa ? "نوع قانون" : "Kind"}>
                {(id) => (
                  <Select id={id} value={cardRuleKind} onChange={(e) => setCardRuleKind(e.target.value)}>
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
        </Section>
      )}

      {tab === "disputes" && (
        <div className="space-y-4">
          <Section title={isFa ? "گزارش قطعی سرویس‌ها (Service Disputes)" : "Service Outage Disputes"}>
            <div className="space-y-2 text-xs">
              {disputes.length > 1 && (
                <>
                  <p>{isFa ? "استان و اپراتور در گزارش‌های این فهرست (حداکثر ۲۰۰ گزارش اخیر)" : "Provinces and networks in this list (up to 200 latest reports)"}</p>
                  <OutageTags rows={disputes} />
                </>
              )}
              {disputes.length === 0 && <p className="text-[var(--muted)]">{isFa ? "موردی ثبت نشده است." : "No disputes."}</p>}
              {disputes.map((d) => (
                <div key={String(d.id)} className="flex items-center justify-between rounded-lg bg-[var(--bg)] p-3">
                  <div>
                    <div className="font-semibold">
                      #{String(d.id)} — service #{String(d.service_id)} ({String(d.status)})
                    </div>
                    <OutageTags rows={[d]} />
                    <div className="whitespace-pre-wrap break-words text-[var(--muted)]" dir="auto">{String(d.message ?? "")}</div>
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

type AccountCell = { id: string; style: string };
const accountLabels: Record<string, [string, string]> = {
  pending_payments: ["پیگیری پرداخت", "Pending payments"],
  crypto_review: ["بررسی رمزارز", "Crypto review"],
  tickets: ["تیکت‌ها", "Tickets"],
  topup: ["شارژ کیف پول", "Top up"],
  wallet_transfer: ["انتقال", "Transfer"],
  gift_code: ["هدیه", "Gift code"],
  transactions: ["تراکنش‌ها", "Transactions"],
  referrals: ["دعوت دوستان", "Referrals"],
  wheel: ["گردونه", "Wheel"],
  phone_verify: ["تأیید شماره", "Verify phone"],
  codes: ["کدهای من", "My codes"],
  orders: ["سفارش‌ها", "Orders"],
  back: ["بازگشت", "Back"],
};

function AccountLayout({ fa, rows, change }: {
  fa: boolean;
  rows: AccountCell[][];
  change: (next: AccountCell[][]) => void;
}) {
  const label = (id: string) => accountLabels[id]?.[fa ? 0 : 1] ?? id;
  const apply = (next: AccountCell[][]) => change(next.filter(row => row.length));
  const used = new Set(rows.flat().map(cell => cell.id));
  const missing = Object.keys(accountLabels).filter(id => !used.has(id));
  const adjust = (index: number, position: number, target: number, slot: number) => {
    const next = rows.map(row => [...row]);
    const [cell] = next[index]!.splice(position, 1);
    if (target === next.length) next.push([]);
    next[target]!.splice(slot, 0, cell!);
    apply(next);
  };
  return <div className="space-y-3">
    <p className="text-sm text-[var(--muted)]">{fa
      ? "دکمه‌های پرداخت فقط برای پرداخت‌های در انتظار و با مینی‌اپ فعال نمایش داده می‌شوند. بازگشت همیشه در دسترس است."
      : "Payment actions appear for pending payments with the Mini App enabled. Back is always available."}</p>
    {rows.map((row, i) => <div key={i} className="space-y-2 rounded-xl bg-[var(--bg)] p-3">
      <div className="flex items-center gap-2">
        <strong>{fa ? "ردیف" : "Row"} {i + 1}</strong>
        {[ -1, 1 ].map(step => <Button key={step} small disabled={!rows[i + step]} onClick={() => {
          const next = rows.slice();
          next[i] = rows[i + step]!;
          next[i + step] = row;
          change(next);
        }}>{step < 0 ? (fa ? "بالا" : "Up") : (fa ? "پایین" : "Down")}</Button>)}
      </div>
      {row.map((cell, j) => <div key={cell.id} className="flex flex-wrap items-center gap-2">
        <span className="min-w-32">{label(cell.id)}</span>
        <Select aria-label={label(cell.id)} value={cell.style} onChange={e => change(rows.map(r =>
          r.map(c => c.id === cell.id ? { ...c, style: e.target.value } : c)))}>
          <option value="none">{fa ? "عادی" : "Default"}</option>
          <option value="primary">{fa ? "آبی" : "Blue"}</option>
          <option value="success">{fa ? "سبز" : "Green"}</option>
          <option value="danger">{fa ? "قرمز" : "Red"}</option>
        </Select>
        <Select aria-label={(fa ? "انتقال به ردیف " : "Move to row ") + label(cell.id)} value={i}
          onChange={e => adjust(i, j, Number(e.target.value), 8)}>
          {rows.map((r, k) => <option key={k} value={k} disabled={k !== i && r.length >= 8}>{fa ? "ردیف" : "Row"} {k + 1}</option>)}
          <option value={rows.length}>{fa ? "ردیف جدید" : "New row"}</option>
        </Select>
        {j > 0 && <Button small onClick={() => adjust(i, j, i, j - 1)}>{fa ? "یک جایگاه قبل" : "Move earlier"}</Button>}
        {cell.id !== "back" && <Button small tone="danger" onClick={() => apply(rows.map(r => r.filter(c => c.id !== cell.id)))}>
          {fa ? "حذف" : "Remove"}
        </Button>}
      </div>)}
    </div>)}
    <div className="flex flex-wrap gap-2">{missing.map(id => <Button key={id} small
      onClick={() => change([...rows, [{ id, style: "none" }]])}>+ {label(id)}</Button>)}</div>
  </div>;
}

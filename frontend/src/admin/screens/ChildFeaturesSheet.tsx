// Parent-controlled Child-Bot Feature Locks (v0.1.3):
// - shopId === null: edit global default features inherited by ALL child bots
// - shopId !== null: edit per-bot feature overrides (inherit default / force ON / force OFF)

import { useCallback, useEffect, useMemo, useState } from "react";
import { digits } from "@shared/format";
import { call } from "../api";
import { useSession } from "../session";
import { Badge, Button, Loading, SearchBox, Sheet, Toggle } from "../ui";

interface FeatureGroup {
  key: string;
  title_fa: string;
  title_en: string;
}

interface FeatureCatalogItem {
  key: string;
  group: string;
  default: boolean;
  title_fa: string;
  title_en: string;
  desc_fa: string;
  desc_en: string;
}

interface DefaultsResponse {
  groups: FeatureGroup[];
  catalog: FeatureCatalogItem[];
  defaults: Record<string, boolean>;
}

interface BotFeaturesResponse extends DefaultsResponse {
  shop_id: number;
  title: string;
  bot_username: string | null;
  own_mode: string | null;
  overrides: Record<string, boolean>;
  hard_locks: Record<string, string>;
  effective: Record<string, boolean>;
}

const STANDARD_SALES_KEYS = new Set([
  "trials",
  "discounts",
  "extras",
  "upgrades",
  "branded_links",
  "auto_file_delivery",
  "card_payments",
  "online_gateways",
  "referral",
  "gifts",
  "broadcasts",
  "forced_join",
  "miniapp",
  "tickets",
  "texts_and_menu",
  "manual_plans",
  "wallet_adjust",
  "customer_ban",
  "reports_export",
  "own_admins",
]);

const MINIMAL_SALES_KEYS = new Set([
  "online_gateways",
  "miniapp",
  "tickets",
  "branded_links",
  "auto_file_delivery",
  "reports_export",
]);

export function ChildFeaturesSheet({
  shopId,
  botLabel,
  onClose,
  onSaved,
}: {
  /** null => global default profile for all child bots; number => edit one specific child bot */
  shopId: number | null;
  botLabel?: string;
  onClose: () => void;
  onSaved: () => void;
}) {
  const { locale, toast, errorText } = useSession();
  const isFa = locale === "fa";
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [query, setQuery] = useState("");
  const [groups, setGroups] = useState<FeatureGroup[]>([]);
  const [catalog, setCatalog] = useState<FeatureCatalogItem[]>([]);
  const [defaults, setDefaults] = useState<Record<string, boolean>>({});
  const [overrides, setOverrides] = useState<Record<string, boolean | null>>({});
  const [hardLocks, setHardLocks] = useState<Record<string, string>>({});
  const [headerLabel, setHeaderLabel] = useState(botLabel || "");

  const load = useCallback(async () => {
    setLoading(true);
    try {
      if (shopId === null) {
        const res = await call<DefaultsResponse>("/api/admin/customer-bots/feature-defaults");
        setGroups(res.groups);
        setCatalog(res.catalog);
        setDefaults(res.defaults);
        setOverrides({});
        setHardLocks({});
      } else {
        const res = await call<BotFeaturesResponse>(`/api/admin/customer-bots/${shopId}/features`);
        setGroups(res.groups);
        setCatalog(res.catalog);
        setDefaults(res.defaults);
        setOverrides(res.overrides);
        setHardLocks(res.hard_locks || {});
        setHeaderLabel(res.bot_username ? `@${res.bot_username}` : res.title);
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

  const filteredCatalog = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return catalog;
    return catalog.filter((item) =>
      [item.key, item.title_fa, item.title_en, item.desc_fa, item.desc_en]
        .join(" ")
        .toLowerCase()
        .includes(q),
    );
  }, [catalog, query]);

  const customCount = useMemo(
    () => Object.values(overrides).filter((v) => v === true || v === false).length,
    [overrides],
  );

  const applyPreset = (mode: "all" | "standard" | "minimal" | "none") => {
    if (shopId === null) {
      const next: Record<string, boolean> = {};
      for (const item of catalog) {
        if (mode === "all") next[item.key] = true;
        else if (mode === "none") next[item.key] = false;
        else if (mode === "standard") next[item.key] = STANDARD_SALES_KEYS.has(item.key);
        else next[item.key] = MINIMAL_SALES_KEYS.has(item.key);
      }
      setDefaults(next);
    } else {
      const next: Record<string, boolean | null> = {};
      for (const item of catalog) {
        if (hardLocks[item.key]) continue;
        if (mode === "all") next[item.key] = true;
        else if (mode === "none") next[item.key] = false;
        else if (mode === "standard") next[item.key] = STANDARD_SALES_KEYS.has(item.key);
        else next[item.key] = MINIMAL_SALES_KEYS.has(item.key);
      }
      setOverrides(next);
    }
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      if (shopId === null) {
        await call("/api/admin/customer-bots/feature-defaults", {
          method: "PUT",
          body: { features: defaults },
        });
        toast(
          isFa
            ? "پیش‌فرض قابلیت‌های همه ربات‌ها ذخیره شد."
            : "Default child-bot features saved.",
        );
      } else {
        const payload: Record<string, boolean | null> = {};
        for (const item of catalog) {
          const val = overrides[item.key];
          payload[item.key] = val === true || val === false ? val : null;
        }
        await call(`/api/admin/customer-bots/${shopId}/features`, {
          method: "PUT",
          body: { overrides: payload },
        });
        toast(
          isFa
            ? "قابلیت‌های این ربات با موفقیت ذخیره شد."
            : "Bot features saved.",
        );
      }
      onSaved();
      onClose();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleReset = async () => {
    if (shopId === null) return;
    setSaving(true);
    try {
      await call(`/api/admin/customer-bots/${shopId}/features/reset`, {
        method: "POST",
      });
      setOverrides({});
      toast(
        isFa
          ? "قابلیت‌های این ربات به پیش‌فرض سراسری بازنشانی شد."
          : "Bot features reset to global defaults.",
      );
      onSaved();
    } catch (err) {
      toast(errorText(err), "error");
    } finally {
      setSaving(false);
    }
  };

  const sheetTitle =
    shopId === null
      ? isFa
        ? "پیش‌فرض قابلیت‌های همه ربات‌ها"
        : "Default features for all child bots"
      : isFa
        ? `ویرایش قابلیت‌های ربات ${headerLabel || ""}`
        : `Edit features — ${headerLabel || ""}`;

  const effectiveValue = (key: string): boolean => {
    if (hardLocks[key]) return false;
    const ov = overrides[key];
    if (ov === true || ov === false) return ov;
    return Boolean(defaults[key]);
  };

  const enabledTotal = catalog.filter((item) =>
    shopId === null ? Boolean(defaults[item.key]) : effectiveValue(item.key),
  ).length;

  return (
    <Sheet open onClose={onClose} title={sheetTitle}>
      {loading ? (
        <Loading />
      ) : (
        <div className="flex flex-col gap-4">
          <div className="rounded-2xl bg-[var(--bg)] p-3.5 text-[0.83rem] leading-6 text-[var(--hint)] ring-1 ring-[var(--line)]">
            {shopId === null
              ? isFa
                ? "هر ربات زیرمجموعه (نماینده، اختصاصی یا همکار) به‌صورت خودکار از این پیش‌فرض پیروی می‌کند؛ مگر اینکه در دکمه «ویرایش قابلیت‌ها» همان ربات، تنظیم اختصاصی ثبت کرده باشید. خاموش کردن یک قابلیت به‌صورت یک‌طرفه قفل می‌شود و صاحب ربات نمی‌تواند آن را روشن کند."
                : "Every child bot inherits these defaults unless customized individually. Disabled features are enforced server-side and cannot be re-enabled by the bot owner."
              : isFa
                ? "برای هر قابلیت می‌توانید انتخاب کنید از پیش‌فرض پیروی کند یا به‌صورت اختصاصی فقط برای همین ربات فعال/غیرفعال شود."
                : "Choose whether each feature inherits the global default, or is explicitly enabled or disabled for this bot."}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Badge tone="brand">
              {isFa
                ? `${digits(enabledTotal, locale)} از ${digits(catalog.length, locale)} قابلیت فعال`
                : `${enabledTotal} / ${catalog.length} enabled`}
            </Badge>
            {shopId !== null && (
              <Badge tone={customCount > 0 ? "wait" : "neutral"}>
                {isFa
                  ? `${digits(customCount, locale)} تغییر اختصاصی`
                  : `${customCount} custom overrides`}
              </Badge>
            )}
            <div className="ms-auto flex flex-wrap gap-1.5">
              <Button small tone="quiet" onClick={() => applyPreset("all")}>
                {isFa ? "فعال کردن همه" : "Enable all"}
              </Button>
              <Button small tone="quiet" onClick={() => applyPreset("standard")}>
                {isFa ? "حالت استاندارد" : "Standard"}
              </Button>
              <Button small tone="quiet" onClick={() => applyPreset("minimal")}>
                {isFa ? "فقط ضروری‌ها" : "Minimal"}
              </Button>
              <Button small tone="quiet" onClick={() => applyPreset("none")}>
                {isFa ? "خاموش کردن همه" : "Disable all"}
              </Button>
            </div>
          </div>

          <SearchBox
            value={query}
            onChange={setQuery}
            placeholder={isFa ? "جستجوی قابلیت (مثلاً تیکت، تست، رفرال، مینی‌اپ...)" : "Search features..."}
          />

          <div className="flex flex-col gap-5">
            {groups.map((grp) => {
              const items = filteredCatalog.filter((c) => c.group === grp.key);
              if (items.length === 0) return null;
              return (
                <section key={grp.key} className="flex flex-col gap-2">
                  <h3 className="text-[0.86rem] font-extrabold text-[var(--text)]">
                    {isFa ? grp.title_fa : grp.title_en}
                  </h3>
                  <div className="divide-y divide-[var(--line)] overflow-hidden rounded-2xl bg-[var(--surface)] ring-1 ring-[var(--line)]">
                    {items.map((item) => {
                      const lockedReason = hardLocks[item.key];
                      const defVal = Boolean(defaults[item.key]);
                      const ovVal = overrides[item.key];
                      const stateMode: "default" | "on" | "off" =
                        ovVal === true ? "on" : ovVal === false ? "off" : "default";

                      return (
                        <div
                          key={item.key}
                          className="flex flex-col gap-2.5 p-3.5 sm:flex-row sm:items-center sm:justify-between"
                        >
                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="text-[0.88rem] font-bold text-[var(--text)]">
                                {isFa ? item.title_fa : item.title_en}
                              </span>
                              {lockedReason && (
                                <Badge tone="loss">
                                  {isFa ? "قفل سیستمی (همیشه خاموش)" : "System locked OFF"}
                                </Badge>
                              )}
                              {shopId !== null && !lockedReason && stateMode !== "default" && (
                                <Badge tone="wait">{isFa ? "سفارشی" : "Custom"}</Badge>
                              )}
                            </div>
                            <p className="mt-0.5 text-[0.78rem] text-[var(--hint)]">
                              {isFa ? item.desc_fa : item.desc_en}
                            </p>
                          </div>

                          {shopId === null ? (
                            <div className="shrink-0">
                              <Toggle
                                label=""
                                checked={defVal}
                                onChange={(checked) =>
                                  setDefaults((prev) => ({ ...prev, [item.key]: checked }))
                                }
                              />
                            </div>
                          ) : lockedReason ? (
                            <span className="shrink-0 text-[0.78rem] font-semibold text-rose-500">
                              {isFa ? "غیرفعال" : "Disabled"}
                            </span>
                          ) : (
                            <div className="inline-flex shrink-0 overflow-hidden rounded-xl bg-[var(--bg)] p-0.5 ring-1 ring-[var(--line)]">
                              <button
                                type="button"
                                onClick={() =>
                                  setOverrides((prev) => {
                                    const next = { ...prev };
                                    delete next[item.key];
                                    return next;
                                  })
                                }
                                className={`rounded-lg px-2.5 py-1.5 text-[0.76rem] font-bold transition-colors ${
                                  stateMode === "default"
                                    ? "bg-[var(--surface)] text-[var(--text)] shadow-sm ring-1 ring-[var(--line)]"
                                    : "text-[var(--hint)] hover:text-[var(--text)]"
                                }`}
                              >
                                {isFa
                                  ? `پیش‌فرض (${defVal ? "فعال" : "خاموش"})`
                                  : `Default (${defVal ? "ON" : "OFF"})`}
                              </button>
                              <button
                                type="button"
                                onClick={() =>
                                  setOverrides((prev) => ({ ...prev, [item.key]: true }))
                                }
                                className={`rounded-lg px-2.5 py-1.5 text-[0.76rem] font-bold transition-colors ${
                                  stateMode === "on"
                                    ? "bg-emerald-600 text-white"
                                    : "text-[var(--hint)] hover:text-[var(--text)]"
                                }`}
                              >
                                {isFa ? "فعال" : "ON"}
                              </button>
                              <button
                                type="button"
                                onClick={() =>
                                  setOverrides((prev) => ({ ...prev, [item.key]: false }))
                                }
                                className={`rounded-lg px-2.5 py-1.5 text-[0.76rem] font-bold transition-colors ${
                                  stateMode === "off"
                                    ? "bg-rose-600 text-white"
                                    : "text-[var(--hint)] hover:text-[var(--text)]"
                                }`}
                              >
                                {isFa ? "خاموش" : "OFF"}
                              </button>
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                </section>
              );
            })}
          </div>

          <div className="sticky bottom-0 flex flex-wrap items-center justify-between gap-2 border-t border-[var(--line)] bg-[var(--surface)] pt-3">
            {shopId !== null ? (
              <Button tone="quiet" small disabled={saving || customCount === 0} onClick={() => void handleReset()}>
                {isFa ? "بازنشانی به پیش‌فرض" : "Reset to defaults"}
              </Button>
            ) : (
              <span />
            )}
            <div className="flex items-center gap-2">
              <Button tone="quiet" onClick={onClose} disabled={saving}>
                {isFa ? "بستن" : "Close"}
              </Button>
              <Button tone="primary" onClick={() => void handleSave()} disabled={saving}>
                {saving ? (isFa ? "در حال ذخیره..." : "Saving...") : isFa ? "ذخیره تغییرات" : "Save changes"}
              </Button>
            </div>
          </div>
        </div>
      )}
    </Sheet>
  );
}

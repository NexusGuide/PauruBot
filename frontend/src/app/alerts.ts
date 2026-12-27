import { money, size } from "@shared/format";
import type { Translate } from "@shared/i18n";
import type { HistoryItem, Service, ServiceAlertPolicy } from "./api";

/**
 * Client-derived notification feed.
 *
 * The backend has no notifications endpoint, so the feed is built from real data the
 * Mini App already reads: service data/expiry states and wallet history. Read state is
 * local to the device on purpose — it is a UI nicety, not a server contract.
 */
export interface AlertItem {
  id: string;
  kind: "service" | "wallet";
  tone: "red" | "orange" | "green" | "blue";
  icon: "gauge" | "clock" | "coin" | "wallet" | "gift" | "trash";
  title: string;
  body: string;
  at: string | null;
  href: string | null;
}

// One shared key used to mix every account and shop on the device (SEC-F28); it is dropped.
const LEGACY_READ_KEY = "pauru.alerts.read";
const READ_PREFIX = "pauru.alerts.read.v2:";

/**
 * Read state belongs to one customer of one shop. The customer id is unique per shop and
 * Telegram account, so another account or another shop's bot on this device keeps its own.
 */
export function readKey(customerId: number | string): string {
  return `${READ_PREFIX}${customerId}`;
}

export function readAlertIds(customerId: number | string): Set<string> {
  try {
    const raw = localStorage.getItem(readKey(customerId));
    const list: unknown = raw ? JSON.parse(raw) : [];
    return new Set(Array.isArray(list) ? list.filter((id): id is string => typeof id === "string") : []);
  } catch {
    return new Set();
  }
}

export function markAlertsRead(customerId: number | string, ids: string[]): void {
  try {
    const merged = [...new Set([...readAlertIds(customerId), ...ids])];
    localStorage.setItem(readKey(customerId), JSON.stringify(merged));
    localStorage.removeItem(LEGACY_READ_KEY);
  } catch {
    // storage can be unavailable inside some Telegram clients; read state is optional
  }
}

/**
 * The service period an alert belongs to (SEC-F28). A renewal, an add-on or a new end date
 * starts a new period, so its alert is unread again; the same state in the same period stays read.
 */
function cycle(service: Service): string {
  return `${service.expire_at ?? "-"}@${service.data_limit}`;
}

const WALLET_KINDS: Record<string, { icon: AlertItem["icon"]; tone: AlertItem["tone"]; body: string }> = {
  topup: { icon: "coin", tone: "green", body: "alert_topup_body" },
  reward: { icon: "gift", tone: "green", body: "alert_reward_body" },
  commission: { icon: "gift", tone: "green", body: "alert_reward_body" },
  refund: { icon: "wallet", tone: "green", body: "alert_refund_body" },
  charge: { icon: "wallet", tone: "blue", body: "alert_charge_body" },
};

/** Older/malformed backends do not silently reintroduce the old 3-day / 15% policy. */
export function parseAlertPolicy(value: unknown): ServiceAlertPolicy | null {
  if (!value || typeof value !== "object") return null;
  const policy = value as Record<string, unknown>;
  const timeOk = policy.warn_time_percent === undefined || Number.isSafeInteger(policy.warn_time_percent);
  const gbOk = policy.warn_remaining_gb === undefined || Number.isSafeInteger(policy.warn_remaining_gb);
  return Number.isSafeInteger(policy.warn_remaining_percent) && Number.isSafeInteger(policy.warn_days) && timeOk && gbOk
    ? value as ServiceAlertPolicy : null;
}

const GB_BYTES = 1024 ** 3;

export function lowVolumeWarning(service: Service, policy: ServiceAlertPolicy | null): boolean {
  if (service.volume_muted || !policy || service.status !== "active" || service.data_limit <= 0) return false;
  const left = Math.max(0, service.data_limit - service.used_bytes);
  if (policy.warn_remaining_percent > 0 && left * 100 <= policy.warn_remaining_percent * service.data_limit) return true;
  return (policy.warn_remaining_gb ?? 0) > 0 && left <= (policy.warn_remaining_gb ?? 0) * GB_BYTES;
}

export function expiringWarning(service: Service, policy: ServiceAlertPolicy | null, seconds: number): boolean {
  if (!policy || service.status !== "active" || !(seconds > 0)) return false;
  if (policy.warn_days > 0 && seconds <= policy.warn_days * 86400) return true;
  const pct = policy.warn_time_percent ?? 0;
  if (pct <= 0) return false;
  let total = service.plan_days && service.plan_days > 0 ? service.plan_days * 86400 : 0;
  if (!total && service.created_at && service.expire_at) {
    const span = (Date.parse(service.expire_at) - Date.parse(service.created_at)) / 1000;
    if (Number.isFinite(span) && span > 0) total = span;
  }
  return total > 0 && seconds * 100 <= pct * total;
}

export function buildAlerts(
  services: Service[], history: HistoryItem[], t: Translate, locale: string,
  policy: ServiceAlertPolicy | null = null,
): AlertItem[] {
  const units = t("units").split(",");
  const serviceAlerts: AlertItem[] = [];
  const now = Date.now();
  for (const service of services) {
    if (service.status === "deleted") continue;
    const label = service.label || service.username;
    const href = `/services/${service.id}`;
    const empty = service.data_limit > 0 && service.used_bytes >= service.data_limit;
    if (service.status === "limited" || empty) {
      serviceAlerts.push({
        id: `s${service.id}-data@${service.limited_at ?? cycle(service)}`, kind: "service", tone: "red", icon: "gauge", at: service.expire_at, href,
        title: t("alert_data_title"), body: t("alert_data_body", { label }),
      });
    } else if (lowVolumeWarning(service, policy)) {
      const left = service.data_limit - service.used_bytes;
      serviceAlerts.push({
        id: `s${service.id}-low@${cycle(service)}`, kind: "service", tone: "orange", icon: "gauge", at: service.expire_at, href,
        title: t("alert_low_data_title"), body: t("alert_low_data_body", { label, value: size(left, locale, units) }),
      });
    }
    const seconds = service.expire_at ? (Date.parse(service.expire_at) - now) / 1000 : NaN;
    if (seconds <= 0) {
      serviceAlerts.push({
        id: `s${service.id}-expired@${service.expire_at ?? "-"}`, kind: "service", tone: "red", icon: "clock", at: service.expire_at, href,
        title: t("alert_expired_title"), body: t("alert_expired_body", { label }),
      });
    } else if (expiringWarning(service, policy, seconds)) {
      const days = Math.max(1, Math.ceil(seconds / 86400));
      serviceAlerts.push({
        id: `s${service.id}-expiring@${service.expire_at ?? "-"}`, kind: "service", tone: "orange", icon: "clock", at: service.expire_at, href,
        title: t("alert_expiring_title"), body: t("alert_expiring_body", { label, days: money(days, locale) }),
      });
    }
  }
  const walletAlerts = history.slice(0, 40).map<AlertItem>((item) => {
    const kind = item.kind.startsWith("reversal:") ? "reversal" : item.kind;
    const meta = (kind === "charge" ? item.amount < 0 : item.amount > 0) ? WALLET_KINDS[kind] : undefined;
    const sign = meta ? "" : item.amount < 0 ? "−" : "+";
    const amount = `${sign}${money(Math.abs(item.amount), locale)} ${t("currency")}`;
    return {
      id: `w${item.id}`, kind: "wallet",
      tone: meta?.tone ?? "blue", icon: meta?.icon ?? "wallet",
      at: item.created_at, href: "/wallet",
      title: t(meta || kind === "transfer" || kind === "reversal" ? `tx_${kind}` : "alert_tx_title"),
      body: t(meta?.body ?? "alert_tx_body", { amount }),
    };
  });
  return [...serviceAlerts, ...walletAlerts];
}

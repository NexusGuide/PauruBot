import { useCallback, useEffect, useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { digits, money } from "@shared/format";
import { call, type Dashboard, type InboxItem, type Order, type Paged } from "../api";
import { Columns } from "../chart";
import { useAction, useLoad } from "../hooks";
import { useSession } from "../session";
import { BuildStatus } from "./BuildStatus";
import { InboxResetButton } from "./ClockTools";
import { Async, Badge, Button, Empty, Field, Icon, Money, Page, Section, Sheet, Status, Textarea, When } from "../ui";

export function compact(value: number, locale: string): string {
  return new Intl.NumberFormat(locale === "fa" ? "fa-IR" : "en-US", {
    notation: "compact",
    maximumFractionDigits: 1,
  }).format(value);
}

function Figure({ label, value, hint }: { label: string; value: ReactNode; hint?: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <span className="text-[0.78rem] text-[var(--hint)]">{label}</span>
      <span className="num text-xl font-extrabold leading-tight">{value}</span>
      {hint && <span className="text-[0.75rem] text-[var(--hint)]">{hint}</span>}
    </div>
  );
}

const TILE_TONES = {
  brand: "bg-firouzeh-100 text-firouzeh-700",
  health: "bg-pista-100 text-pista-700",
  violet: "bg-[#2a2344] text-[#cdbbff]",
  wait: "bg-saffron-100 text-saffron-700",
} as const;

/** One figure as a card: an icon, the number, what it counts; a link when it has a page. */
function Tile({
  icon,
  tone,
  value,
  label,
  to,
}: {
  icon: string;
  tone: keyof typeof TILE_TONES;
  value: ReactNode;
  label: string;
  to?: string;
}) {
  const { can } = useSession();
  const allowed = to && can(to.slice(1) + ".read");
  const body = (
    <>
      <span className={`grid h-9 w-9 place-items-center rounded-[11px] ${TILE_TONES[tone]}`}>
        <Icon name={icon} size={18} />
      </span>
      <span className="num mt-1 text-[1.45rem] font-extrabold leading-none">{value}</span>
      <span className="text-[0.78rem] text-[var(--hint)]">{label}</span>
    </>
  );
  const box = "pu-tile flex flex-col gap-1.5 rounded-[18px] bg-[var(--surface)] p-4 ring-1 ring-[var(--line)]";
  return to && allowed ? (
    <Link to={to} className={`${box} transition-colors hover:bg-[var(--surface-2)]`}>
      {body}
    </Link>
  ) : (
    <div className={box}>{body}</div>
  );
}

function ResellerOverview({ data }: { data: Dashboard }) {
  const { t, locale, can } = useSession();
  const n = (value: number | undefined) => money(value ?? 0, locale);
  const r = data.reseller;
  return (
    <div className="flex flex-col gap-4">
      {r?.suspended && (
        <div role="alert" className="rounded-2xl bg-anar-100 px-4 py-3 text-[0.9rem] font-semibold text-anar-700">
          {t("reseller_suspended_banner", { debt: n(r.debt) })}
        </div>
      )}
      <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-3">
        <Tile icon="services" tone="violet" value={n(data.active_services)} label={t("dash_active_services")} to="/services" />
        <Tile icon="orders" tone="brand" value={n(data.orders_month)} label={t("dash_orders_month")} />
        <Tile icon="wallet" tone="wait" value={<Money amount={data.spent_month ?? 0} />} label={t("dash_spent_month")} />
      </div>
      {r && (
        <Section
          title={t("my_reseller_account")}
          actions={
            <div className="flex gap-3">
              {r.billing_mode !== "prepaid" && (
                <Link className="text-[0.85rem] font-semibold text-firouzeh-700" to="/billing">
                  {t("billing_history")}
                </Link>
              )}
              {r.level === 1 && can("resellers.sub") && (
                <Link className="text-[0.85rem] font-semibold text-firouzeh-700" to="/sub-resellers">
                  {t("nav_sub_resellers")}
                </Link>
              )}
            </div>
          }
        >
          <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">
            <Figure label={t("balance")} value={<Money amount={r.balance} />} />
            <Figure label={t("discount")} value={`${n(r.discount_percent)}٪`} />
            <Figure
              label={t("billing_mode")}
              value={<span className="text-base">{t(`billing_mode_${r.billing_mode}`)}</span>}
              hint={r.debt > 0 ? t("debt_hint", { debt: n(r.debt) }) : undefined}
            />
            <Figure
              label={t("reseller_expires")}
              value={<span className="text-base">{r.expires_at ? <When iso={r.expires_at} /> : t("never")}</span>}
              hint={r.level === 1 && r.sub_resellers > 0 ? t("sub_count", { n: n(r.sub_resellers) }) : undefined}
            />
          </div>
        </Section>
      )}
    </div>
  );
}

type Overview = Dashboard & { previous_revenue?: number };

function Revenue({ data }: { data: Overview }) {
  const { t, locale, can } = useSession();
  const values = (data.range_series ?? []).map((p) => p.revenue);
  const peak = Math.max(1, ...values);
  const sum = values.reduce((a, b) => a + b, 0);
  const prior = data.previous_revenue ?? 0;
  const delta = prior > 0 ? (sum - prior) / prior : null;
  const points = values.map((value, i) => {
    const x = (320 * i) / Math.max(1, values.length - 1);
    return `${x},${92 - (value / peak) * 82}`;
  }).join(" ");
  return (
    <section className="pu-hero">
      <div className="flex items-center justify-between gap-2">
        <span className="flex items-center gap-2"><Icon name="wallet" />{t("dash_range_title")}</span>
        {can("reports.read") && <Link to="/reports"><Icon name="reports" />{t("nav_reports")}</Link>}
      </div>
      <strong aria-live="polite"><Money amount={sum} /></strong>
      <div className="pu-comparison">
        {delta !== null ? (
          <>
            <bdi dir="ltr">{new Intl.NumberFormat(locale === "fa" ? "fa-IR" : "en-US", {
              style: "percent", signDisplay: "exceptZero", maximumFractionDigits: 1,
            }).format(delta)}</bdi>{" "}
            {locale === "fa" ? "نسبت به دورهٔ قبل" : "vs previous period"}
          </>
        ) : t(`dash_range_${data.range ?? "7d"}`)}
      </div>
      <svg key={data.range} className="pu-wave" viewBox="0 0 320 100" preserveAspectRatio="none" aria-hidden="true">
        <defs>
          <linearGradient id="pu-water" x2="0" y2="1">
            <stop stopColor="#92ffe7" stopOpacity=".4" />
            <stop offset="1" stopColor="#92ffe7" stopOpacity="0" />
          </linearGradient>
        </defs>
        <polygon points={`0,100 ${points} 320,100`} fill="url(#pu-water)" />
        <polyline points={points} fill="none" stroke="#adffef" strokeWidth="2.5" strokeLinejoin="round" pathLength="1" />
      </svg>
    </section>
  );
}

function RecentOrders() {
  const { t, locale } = useSession();
  const { data, error, reload } = useLoad<Paged<Order>>("/api/admin/orders?limit=4");
  return (
    <Section flush title={locale === "fa" ? "آخرین سفارش‌ها" : "Recent orders"}
      actions={<Link className="pu-link" to="/orders">{t("nav_orders")} <Icon name="external" size={14} /></Link>}>
      <Async data={data} error={error} reload={reload}>
        {({ items }) => items.length ? items.map((order) => (
          <Link className="pu-order" key={order.id} to={`/orders?id=${order.id}`}>
            <span className="pu-person"><Icon name="account" /></span>
            <span className="min-w-0">
              <strong className="block truncate">{order.customer}</strong>
              <small className="block truncate"><bdi>#{order.id}</bdi> · {order.plan || order.kind}</small>
            </span>
            <Money amount={order.amount} />
            <Status value={order.status} />
          </Link>
        )) : <Empty title={locale === "fa" ? "هنوز سفارشی ثبت نشده است." : "No orders yet."} />}
      </Async>
    </Section>
  );
}

function Tiles({ data }: { data: Dashboard }) {
  const { t, locale } = useSession();
  const n = (value: number | undefined) => money(value ?? 0, locale);
  return (
    <div className="grid grid-cols-2 gap-2.5 lg:grid-cols-4">
      <Tile icon="orders" tone="brand" value={n(data.orders_month)} label={t("dash_orders_month")} to="/orders" />
      <Tile
        icon="users"
        tone="health"
        value={n(data.customers_today)}
        label={t("dash_customers_new", { total: n(data.customers) })}
        to="/customers"
      />
      <Tile icon="services" tone="violet" value={n(data.active_services)} label={t("dash_active_services")} to="/services" />
      <Tile icon="tickets" tone="wait" value={n(data.open_tickets)} label={t("dash_open_tickets")} to="/tickets" />
    </div>
  );
}

function MonthChart({ data }: { data: Dashboard }) {
  const { t, locale } = useSession();
  const series = (data.series ?? []).map((point) => ({
    key: point.day,
    label: new Intl.DateTimeFormat(locale === "fa" ? "fa-IR-u-ca-persian" : "en-GB", {
      day: "numeric",
      month: "short",
    }).format(new Date(point.day)),
    value: point.revenue,
    detail: t("dash_orders_n", { n: money(point.orders, locale) }),
  }));
  if (series.length === 0) return null;
  return (
    <section className="pu-section rounded-2xl bg-[var(--surface)] p-4 ring-1 ring-[var(--line)]">
      <Columns
        title={t("dash_chart_title")}
        data={series}
        format={(value) => `${money(value, locale)} ${t("currency")}`}
        axisFormat={(value) => compact(value, locale)}
      />
    </section>
  );
}

function HostHealth({ data }: { data: Dashboard }) {
  const { t, locale } = useSession();
  const host = data.host;
  if (!host) return null;
  const rows = [
    { key: "cpu", label: t("dash_host_cpu"), value: host.cpu_percent },
    { key: "ram", label: t("dash_host_ram"), value: host.ram_percent },
    { key: "disk", label: t("dash_host_disk"), value: host.disk_percent },
  ].filter((item): item is { key: string; label: string; value: number } => typeof item.value === "number");
  if (rows.length === 0) return null;
  return (
    <Section title={t("dash_host")}>
      <div className="flex flex-col gap-3">
        {rows.map((row) => {
          const pct = Math.max(0, Math.min(100, Math.round(row.value)));
          const barTone = pct >= 85 ? "bg-anar-500" : pct >= 70 ? "bg-saffron-500" : "bg-pista-700";
          return (
            <div key={row.key} className="flex flex-col gap-1">
              <div className="flex items-center justify-between text-[0.84rem]">
                <span className="text-[var(--hint)]">{row.label}</span>
                <span className="num font-semibold">{digits(pct, locale)}%</span>
              </div>
              <div className="h-2 w-full overflow-hidden rounded-full bg-[var(--surface-2)]">
                <div className={`h-full rounded-full ${barTone}`} style={{ width: `${pct}%` }} />
              </div>
            </div>
          );
        })}
      </div>
    </Section>
  );
}

function PanelHealth({ data }: { data: Dashboard }) {
  const { t } = useSession();
  if (!data.panels || data.panels.length === 0) return null;
  return (
    <Section
      title={t("dash_panels")}
      actions={
        <Link className="text-[0.82rem] font-semibold text-firouzeh-700" to="/panels">
          {t("manage")}
        </Link>
      }
    >
      <ul className="flex flex-col gap-1">
        {data.panels.map((panel) => (
          <li key={panel.id}>
            <Link to="/panels" className="flex min-h-11 items-center gap-3 rounded-xl px-2 hover:bg-[var(--surface-2)]">
              <span
                className={`h-2.5 w-2.5 shrink-0 rounded-full ${
                  !panel.active ? "bg-[var(--hint)]" : panel.healthy ? "bg-pista-700" : "bg-anar-500"
                }`}
              />
              <span className="min-w-0 flex-1 truncate text-[0.9rem] font-semibold">{panel.name}</span>
              <Badge tone={!panel.active ? "neutral" : panel.healthy ? "health" : "loss"}>
                {!panel.active ? t("panel_off") : panel.healthy ? t("panel_ok") : t("panel_down")}
              </Badge>
            </Link>
          </li>
        ))}
      </ul>
    </Section>
  );
}

const TYPE_LOOK = {
  payment: { icon: "payments", tint: "bg-saffron-100 text-saffron-700" },
  ticket: { icon: "tickets", tint: "bg-firouzeh-100 text-firouzeh-700" },
  order: { icon: "alert", tint: "bg-anar-100 text-anar-700" },
  job: { icon: "alert", tint: "bg-anar-100 text-anar-700" },
  application: { icon: "resellers", tint: "bg-[#2a2344] text-[#cdbbff]" },
  cancellation: { icon: "alert", tint: "bg-saffron-100 text-saffron-700" },
} as const;

function InboxRow({
  item,
  active,
  onFocus,
  onApprove,
  onReject,
  onRetry,
  onDismiss,
  busy,
}: {
  item: InboxItem;
  active: boolean;
  onFocus: () => void;
  onApprove: () => void;
  onReject: () => void;
  onRetry: () => void;
  onDismiss: () => void;
  busy: boolean;
}) {
  const { t } = useSession();
  const [showReceipt, setShowReceipt] = useState(false);
  const look = TYPE_LOOK[item.type];

  return (
    <li
      className={`transition-colors ${active ? "bg-[var(--surface-2)]" : ""}`}
      onClick={onFocus}
      onFocus={onFocus}
    >
      <div className="flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center md:px-5">
        <div className="flex min-w-0 flex-1 items-start gap-3">
        <span className={`grid h-10 w-10 shrink-0 place-items-center rounded-xl ${look.tint}`}>
          <Icon name={look.icon} size={19} />
        </span>
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[0.78rem] font-bold text-[var(--hint)]">{t(`inbox_${item.type}`)}</span>
            <span className="text-[0.75rem] text-[var(--hint)]">
              <When iso={item.at} time />
            </span>
            {item.duplicate_of && <Badge tone="loss">{t("inbox_duplicate", { id: item.duplicate_of })}</Badge>}
          </div>
          <p className="text-[0.92rem] font-semibold">
            {item.type === "payment" && (
              <>
                <Money amount={item.amount ?? 0} /> <bdi className="text-[var(--hint)]">{item.customer}</bdi>
              </>
            )}
            {item.type === "ticket" && item.subject}
            {item.type === "order" && (
              <>
                {t("inbox_order_title", { id: item.id })} <Money amount={item.amount ?? 0} />
              </>
            )}
            {item.type === "job" && <span dir="ltr">{item.kind}</span>}
            {item.type === "application" && t("inbox_application_title", { id: item.id })}
            {item.type === "cancellation" && (
              <>
                <bdi>{item.subject}</bdi>{" "}
                <bdi className="text-[var(--hint)]">{item.customer}</bdi>
                {item.amount ? (
                  <>
                    {" · "}
                    <Money amount={item.amount} />
                  </>
                ) : null}
              </>
            )}
          </p>
          {item.error && <p className="line-clamp-2 text-[0.8rem] text-anar-700" dir="auto">{item.error}</p>}
        </div>
        </div>
        <div className="flex flex-wrap items-center gap-2 ps-[3.25rem] sm:ps-0">
          {item.type === "payment" && (
            <>
              <Button small tone="ghost" onClick={() => setShowReceipt((v) => !v)}>
                {showReceipt ? t("hide_receipt") : t("show_receipt")}
              </Button>
              <Button small tone="danger" busy={busy} onClick={onReject}>
                {t("reject")}
              </Button>
              <Button small tone="approve" icon="check" busy={busy} onClick={onApprove} className="min-w-24">
                {t("approve")}
              </Button>
            </>
          )}
          {item.type === "ticket" && (
            <Link className="text-[0.85rem] font-semibold text-firouzeh-700" to={`/tickets/${item.id}`}>
              {t("open")}
            </Link>
          )}
          {item.type === "order" && (
            <Link className="text-[0.85rem] font-semibold text-firouzeh-700" to={`/orders?id=${item.id}`}>
              {t("open")}
            </Link>
          )}
          {item.type === "application" && (
            <Link className="text-[0.85rem] font-semibold text-firouzeh-700" to="/resellers">
              {t("review")}
            </Link>
          )}
          {item.type === "cancellation" && (
            <Link className="text-[0.85rem] font-semibold text-firouzeh-700" to="/services">
              {t("review")}
            </Link>
          )}
          {item.type === "job" && (
            <Button small busy={busy} icon="refresh" onClick={onRetry}>
              {t("retry")}
            </Button>
          )}
          <Button small tone="ghost" icon="close" onClick={onDismiss} aria-label={t("dismiss")} title={t("dismiss")} />
        </div>
      </div>
      {item.type === "payment" && showReceipt && (
        <div className="px-4 pb-4 md:px-5">
          <img
            src={`/api/admin/payments/${item.id}/receipt`}
            alt={t("receipt_alt", { id: item.id })}
            className="max-h-[28rem] rounded-xl ring-1 ring-[var(--line)]"
            loading="lazy"
          />
        </div>
      )}
    </li>
  );
}

function Inbox() {
  const { t, toast, errorText } = useSession();
  const { data, error, reload, setData } = useLoad<{ items: InboxItem[] }>("/api/admin/inbox");
  const [busy, run] = useAction();
  const [cursor, setCursor] = useState(0);
  const [rejecting, setRejecting] = useState<InboxItem | null>(null);
  const [reason, setReason] = useState("");

  const items = data?.items ?? [];
  const drop = useCallback(
    (item: InboxItem) => {
      setData((prev) =>
        prev ? { items: prev.items.filter((x) => !(x.type === item.type && x.id === item.id)) } : prev,
      );
    },
    [setData],
  );

  const approve = useCallback(
    async (item: InboxItem) => {
      try {
        const result = await run(() =>
          call<{ order_settled: boolean }>(`/api/admin/payments/${item.id}/approve`, { method: "POST" }),
        );
        drop(item);
        toast(result?.order_settled ? t("approved_and_delivered") : t("approved"));
      } catch (err) {
        toast(errorText(err), "error");
      }
    },
    [run, drop, toast, t, errorText],
  );

  const confirmReject = async () => {
    if (!rejecting) return;
    try {
      await run(() =>
        call(`/api/admin/payments/${rejecting.id}/reject`, { method: "POST", body: { reason: reason.trim() } }),
      );
      drop(rejecting);
      toast(t("rejected"));
      setRejecting(null);
      setReason("");
    } catch (err) {
      toast(errorText(err), "error");
    }
  };

  const retry = async (item: InboxItem) => {
    try {
      await run(() => call(`/api/admin/jobs/${item.id}/retry`, { method: "POST" }));
      drop(item);
      toast(t("job_requeued"));
    } catch (err) {
      toast(errorText(err), "error");
    }
  };

  const dismiss = useCallback(
    async (item: InboxItem) => {
      drop(item);
      try {
        await call("/api/admin/inbox/dismiss", { method: "POST", body: { type: item.type, id: item.id } });
      } catch (err) {
        toast(errorText(err), "error");
        void reload();
      }
    },
    [drop, toast, errorText, reload],
  );

  // Keyboard review: J/K move, A approves, R rejects, D dismisses.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement;
      if (target.closest("input, textarea, select, [role=dialog]") || event.metaKey || event.ctrlKey) return;
      const item = items[cursor];
      const key = event.key.toLowerCase();
      if (key === "j") setCursor((c) => Math.min(items.length - 1, c + 1));
      else if (key === "k") setCursor((c) => Math.max(0, c - 1));
      else if (!item) return;
      else if (key === "a" && item.type === "payment") void approve(item);
      else if (key === "r" && item.type === "payment") setRejecting(item);
      else if (key === "d") void dismiss(item);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [items, cursor, approve, dismiss]);

  useEffect(() => {
    if (cursor >= items.length) setCursor(Math.max(0, items.length - 1));
  }, [items.length, cursor]);

  return (
    <Section
      flush
      title={t("inbox_title")}
      actions={
        <>
          <InboxResetButton onDone={() => void reload()} />
          <Button small tone="ghost" icon="refresh" onClick={() => void reload()}>
            {t("refresh")}
          </Button>
        </>
      }
    >
      <Async data={data} error={error} reload={reload}>
        {() =>
          items.length === 0 ? (
            <Empty title={t("inbox_empty")} hint={t("inbox_empty_hint")} />
          ) : (
            <>
              <ul className="divide-y divide-[var(--line)]">
                {items.map((item, index) => (
                  <InboxRow
                    key={`${item.type}:${item.id}`}
                    item={item}
                    active={index === cursor}
                    onFocus={() => setCursor(index)}
                    onApprove={() => void approve(item)}
                    onReject={() => setRejecting(item)}
                    onRetry={() => void retry(item)}
                    onDismiss={() => void dismiss(item)}
                    busy={busy}
                  />
                ))}
              </ul>
              <p className="hidden border-t border-[var(--line)] px-4 py-2 text-[0.75rem] text-[var(--hint)] md:block">
                {t("inbox_keys")}
              </p>
            </>
          )
        }
      </Async>
      <Sheet
        open={rejecting !== null}
        onClose={() => setRejecting(null)}
        title={t("reject_title")}
        footer={
          <>
            <Button onClick={() => setRejecting(null)}>{t("cancel")}</Button>
            <Button tone="danger" busy={busy} onClick={() => void confirmReject()}>
              {t("reject")}
            </Button>
          </>
        }
      >
        <Field label={t("reject_reason")} hint={t("reject_reason_hint")}>
          {(id) => (
            <Textarea id={id} value={reason} maxLength={200} onChange={(event) => setReason(event.target.value)} />
          )}
        </Field>
      </Sheet>
    </Section>
  );
}

export function Home() {
  const { t, can, me, locale } = useSession();
  const [range, setRange] = useState<RangeKey>("7d");
  const { data, error, reload, loading } = useLoad<Overview>(`/api/admin/dashboard?range=${range}`);
  const name = me?.display_name || me?.username || "";
  const today = new Intl.DateTimeFormat(locale === "fa" ? "fa-IR-u-ca-persian" : "en-GB", {
    weekday: "long",
    day: "numeric",
    month: "long",
  }).format(new Date());
  const inbox = can("payments.read") || can("tickets.read") || can("orders.read") || can("services.read");
  const acting = me?.acting_shop;
  const actingLabel = acting ? (acting.bot_username ? `@${acting.bot_username}` : acting.title) : "";
  return (
    <Page title={acting ? t("home_acting", { bot: actingLabel }) : t("home_hello", { name })} wide
      actions={data?.revenue_today !== undefined && (
        <select className="pu-period" aria-label={t("dash_range_title")} value={range}
          onChange={(event) => setRange(event.target.value as RangeKey)}>
          {RANGE_KEYS.map((key) => <option key={key} value={key}>{t(`dash_range_${key}`)}</option>)}
        </select>
      )}>
      <p className="-mt-4 text-[0.85rem] text-[var(--hint)] md:-mt-5">
        {today}
        {acting ? ` · ${t("home_acting_hint")}` : ""}
      </p>
      <Async data={data} error={error} reload={reload}>
        {(value) =>
          value.revenue_today === undefined ? (
            <>
              <ResellerOverview data={value} />
              {inbox && <Inbox />}
            </>
          ) : (
            <>
              {error != null ? (
                <Button onClick={() => void reload()} icon="refresh">{t("dash_range_failed")}</Button>
              ) : loading && value.range !== range ? (
                <div className="pu-skeleton" aria-busy="true" />
              ) : <Revenue data={value} />}
              <Tiles data={value} />
              {inbox && <Inbox />}
              {can("orders.read") && <RecentOrders />}
              <details className="pu-details">
                <summary>{t("dash_chart_title")}</summary>
                <div className="pu-inner">
                  <div className="grid grid-cols-3 gap-3">
                    <Figure label={t("dash_revenue_today")} value={<Money amount={value.revenue_today} />} />
                    <Figure label={t("dash_revenue_week")} value={<Money amount={value.revenue_week ?? 0} />} />
                    <Figure label={t("dash_revenue_month")} value={<Money amount={value.revenue_month ?? 0} />} />
                  </div>
                  {value.range === range && <RangeCard data={value} />}
                  {range !== "30d" && <MonthChart data={value} />}
                </div>
              </details>
              <details className="pu-details">
                <summary>{t("nav_health")}</summary>
                <div className="pu-inner">
                  <ReadinessCard />
                  <PanelHealth data={value} />
                  <HostHealth data={value} />
                  <BuildStatus />
                </div>
              </details>
            </>
          )
        }
      </Async>
    </Page>
  );
}

const RANGE_KEYS = ["24h", "7d", "30d", "90d"] as const;
type RangeKey = (typeof RANGE_KEYS)[number];

/** Revenue for the selected window (hourly or daily) and the category split as a donut. */
function RangeCard({ data }: { data: Dashboard }) {
  const { t } = useSession();
  const points = data?.range_series ?? [];
  const top = Math.max(1, ...points.map((point) => point.revenue));
  const cats = (data?.categories ?? []).filter((row) => row.revenue > 0);
  const total = cats.reduce((sum, row) => sum + row.revenue, 0);
  const colors = ["#2563eb", "#f59e0b", "#10b981", "#ef4444", "#8b5cf6", "#06b6d4"];
  let acc = 0;
  const gradient = total
    ? cats
        .map((row, index) => {
          const from = (acc / total) * 100;
          acc += row.revenue;
          const to = (acc / total) * 100;
          return `${colors[index % colors.length]} ${from}% ${to}%`;
        })
        .join(", ")
    : "var(--surface-2) 0 100%";
  return (
    <Section title={t(`dash_range_${data.range ?? "7d"}`)}>
      <div className="grid grid-cols-1 gap-6 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
        <div className="flex h-32 items-end gap-0.5" aria-hidden="true">
          {points.map((point) => (
            <div
              key={point.bucket}
              className="flex-1 rounded-[4px] bg-[var(--accent)]"
              style={{ height: `${Math.max(3, (point.revenue / top) * 100)}%` }}
              title={`${point.bucket}: ${point.revenue}`}
            />
          ))}
        </div>
        <div className="flex items-center gap-4">
          <div
            className="h-28 w-28 shrink-0 rounded-full"
            style={{ background: `conic-gradient(${gradient})` }}
            aria-hidden="true"
          />
          <div className="flex min-w-0 flex-col gap-1 text-xs">
            {cats.slice(0, 6).map((row, index) => (
              <span key={row.name} className="flex items-center gap-2">
                <span
                  className="inline-block h-2.5 w-2.5 rounded-full"
                  style={{ background: colors[index % colors.length] }}
                />
                <span className="truncate">{row.name}</span>
                <b className="num ms-auto">{Math.round((row.revenue / total) * 100)}٪</b>
              </span>
            ))}
            {!total && <span className="text-[var(--hint)]">{t("dash_no_sales")}</span>}
          </div>
        </div>
      </div>
    </Section>
  );
}
interface Readiness {
  ready: boolean;
  checks: { key: string; ok: boolean; to: string; unverified?: boolean }[];
}

/** What still stops this shop from selling: bot, panels, plans, payments, support, terms. */
function ReadinessCard() {
  const { t, locale } = useSession();
  const { data } = useLoad<Readiness>("/api/admin/readiness");
  if (!data) return null;
  return (
    <Section
      title={t("ready_title")}
      actions={<Badge tone={data.ready ? "health" : "wait"}>{t(data.ready ? "ready_done" : "ready_pending")}</Badge>}
    >
      <ul className="flex flex-col gap-2 text-sm">
        {data.checks.map((check) => (
          <li key={check.key} className="flex items-center gap-2">
            <span aria-hidden="true">{check.ok ? "✅" : "⬜"}</span>
            <Link to={check.to} className="hover:underline">
              {t(`ready_${check.key}`)}
              {check.unverified && (locale === "fa" ? " · نیازمند بررسی درگاه" : " · Verify gateway availability")}
            </Link>
          </li>
        ))}
      </ul>
    </Section>
  );
}
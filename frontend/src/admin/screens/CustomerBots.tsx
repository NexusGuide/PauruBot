import { useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { daysLeft, digits } from "@shared/format";
import { call } from "../api";
import { useAction, useLoad } from "../hooks";
import { useSession } from "../session";
import { Async, Badge, Button, Empty, Icon, Money, Page, SearchBox, Sheet, When, useConfirm } from "../ui";
import { BotLogsSheet } from "./BotLogsSheet";
import { ChildFeaturesSheet } from "./ChildFeaturesSheet";
import { PartnerBotSheet } from "./PartnerBotsSheet";
import { PartnerNetworkSheet } from "./PartnerNetworkSheet";
import { WebhookHealth } from "./MyBot";

/** One bot run by a customer of this shop, as `GET /api/admin/customer-bots` reports it. */
export interface CustomerBot {
  shop_id: number;
  /** reseller: sells this shop's plans (TEN-04); own: sells from the customer's own panel (OPB). */
  kind: "reseller" | "own" | "partner";
  title: string;
  bot_username: string | null;
  state: BotState;
  paused: string;
  expires_at: string | null;
  owner: { id: number; name: string; username: string | null } | null;
  profile_id: number | null;
  account: { id: number; username: string; status: string } | null;
  customers: number;
  active_services: number;
  orders_month: number;
  revenue_month: number;
  custom_features_count?: number;
  created_at: string;
}

export type BotState = "selling" | "paused" | "held" | "stopped" | "blocked";
export type BotFilter = "all" | "reseller" | "own" | "partner" | "attention";

const STATE_TONE: Record<BotState, "health" | "wait" | "loss" | "neutral"> = {
  selling: "health",
  paused: "wait",
  held: "wait",
  stopped: "neutral",
  blocked: "loss",
};

/** Which bots a filter keeps; "attention" is every bot not selling right now. */
export function filterBots(items: CustomerBot[], filter: BotFilter, query: string): CustomerBot[] {
  const q = query.trim().toLowerCase().replace(/^@/, "");
  return items.filter((bot) => {
    if (filter === "attention" && bot.state === "selling") return false;
    if ((filter === "reseller" || filter === "own" || filter === "partner") && bot.kind !== filter) return false;
    if (!q) return true;
    return [bot.title, bot.bot_username, bot.owner?.name, bot.owner?.username]
      .filter(Boolean)
      .some((text) => String(text).toLowerCase().includes(q));
  });
}

export function CustomerBots() {
  const { t, locale } = useSession();
  const { data, error, reload } = useLoad<{ items: CustomerBot[] }>("/api/admin/customer-bots");
  const [filter, setFilter] = useState<BotFilter>("all");
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState<CustomerBot | null>(null);
  const [partnerSheetId, setPartnerSheetId] = useState<number | null | undefined>(undefined);
  const [featuresTarget, setFeaturesTarget] = useState<null | "defaults" | { shopId: number; label: string }>(null);
  const [networkHubOpen, setNetworkHubOpen] = useState(false);

  return (
    <Page
      title={t("nav_customer_bots")}
      wide
      actions={
        <div className="flex flex-wrap items-center gap-2">
          <Button tone="quiet" small onClick={() => setNetworkHubOpen(true)}>
            {t("cbots_network_hub")}
          </Button>
          <Button tone="quiet" small onClick={() => setFeaturesTarget("defaults")}>
            {t("cbots_feature_defaults")}
          </Button>
          <Button tone="primary" small onClick={() => setPartnerSheetId(null)}>
            {t("cbots_new_partner")}
          </Button>
          <Button tone="quiet" small icon="refresh" onClick={() => void reload()}>
            {t("refresh")}
          </Button>
        </div>
      }
    >
      <Async data={data} error={error} reload={() => void reload()}>
        {({ items }) => {
          const shown = filterBots(items, filter, query);
          const count = (f: BotFilter) => filterBots(items, f, "").length;
          const revenue = items.reduce((sum, bot) => sum + bot.revenue_month, 0);
          const selling = count("all") - count("attention");
          return (
            <div className="space-y-4">
              <div className="flex flex-wrap items-center gap-x-5 gap-y-2 rounded-xl bg-[var(--surface)] px-4 py-3 ring-1 ring-[var(--line)]">
                <MiniStat label={t("cbots_total")} value={digits(items.length, locale)} />
                <MiniStat label={t("cbots_selling")} value={digits(selling, locale)} />
                <MiniStat label={t("cbots_attention")} value={digits(count("attention"), locale)} warn={count("attention") > 0} />
                <MiniStat label={t("cbots_revenue_month")} value={<Money amount={revenue} />} />
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <div className="flex flex-wrap gap-1.5">
                  {(["all", "reseller", "own", "partner", "attention"] as BotFilter[]).map((f) => (
                    <button
                      key={f}
                      type="button"
                      aria-pressed={filter === f}
                      onClick={() => setFilter(f)}
                      className={`min-h-8 rounded-lg px-2.5 text-[0.8rem] font-semibold ring-1 transition-colors ${
                        filter === f
                          ? "bg-firouzeh-600 text-white ring-firouzeh-600"
                          : "bg-[var(--surface)] text-[var(--text)] ring-[var(--line)] hover:bg-[var(--bg)]"
                      }`}
                    >
                      {t(`cbots_filter_${f}`)} · {digits(count(f), locale)}
                    </button>
                  ))}
                </div>
                <div className="ms-auto w-full md:w-72">
                  <SearchBox value={query} onChange={setQuery} placeholder={t("cbots_search")} />
                </div>
              </div>

              {shown.length === 0 ? (
                <Empty
                  title={items.length === 0 ? t("cbots_none") : t("empty_list")}
                  hint={items.length === 0 ? t("cbots_none_hint") : undefined}
                />
              ) : (
                <ul className="divide-y divide-[var(--line)] overflow-hidden rounded-xl bg-[var(--surface)] ring-1 ring-[var(--line)]">
                  {shown.map((bot) => (
                    <BotLine key={bot.shop_id} bot={bot} onOpen={() => setOpen(bot)} />
                  ))}
                </ul>
              )}
            </div>
          );
        }}
      </Async>

      {open && (
        <BotControlSheet
          bot={open}
          onClose={() => setOpen(null)}
          onChanged={() => void reload()}
          onOpenPartner={() => {
            setOpen(null);
            setPartnerSheetId(open.shop_id);
          }}
          onEditFeatures={() => {
            const target = { shopId: open.shop_id, label: open.bot_username ? `@${open.bot_username}` : open.title };
            setOpen(null);
            setFeaturesTarget(target);
          }}
        />
      )}
      {partnerSheetId !== undefined && (
        <PartnerBotSheet
          shopId={partnerSheetId}
          onClose={() => setPartnerSheetId(undefined)}
          onSaved={() => void reload()}
        />
      )}
      {featuresTarget !== null && (
        <ChildFeaturesSheet
          shopId={featuresTarget === "defaults" ? null : featuresTarget.shopId}
          botLabel={featuresTarget === "defaults" ? undefined : featuresTarget.label}
          onClose={() => setFeaturesTarget(null)}
          onSaved={() => void reload()}
        />
      )}
      {networkHubOpen && (
        <PartnerNetworkSheet onClose={() => setNetworkHubOpen(false)} onChanged={() => void reload()} />
      )}
    </Page>
  );
}

function MiniStat({ label, value, warn }: { label: string; value: ReactNode; warn?: boolean }) {
  return (
    <div className="flex items-baseline gap-2">
      <span className="text-[0.75rem] text-[var(--hint)]">{label}</span>
      <span className={`text-sm font-bold ${warn ? "text-saffron-700" : ""}`}>{value}</span>
    </div>
  );
}

function BotLine({ bot, onOpen }: { bot: CustomerBot; onOpen: () => void }) {
  const { t, locale } = useSession();
  const stateText =
    bot.state === "paused" && bot.paused ? t(`own_bot_status_paused_${bot.paused}`) : t(`cbots_state_${bot.state}`);
  return (
    <li className="flex flex-wrap items-center gap-x-4 gap-y-2 px-3 py-2.5 transition-colors hover:bg-[var(--bg)] md:flex-nowrap">
      <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-firouzeh-100 text-firouzeh-700">
        <Icon name="bot" size={16} />
      </span>
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-bold">{bot.title}</p>
        <p className="truncate text-[0.75rem] text-[var(--hint)]" dir="ltr" style={{ textAlign: "start" }}>
          {bot.bot_username ? `@${bot.bot_username}` : "—"}
        </p>
      </div>
      <div className="flex items-center gap-1.5">
        <Badge tone="brand">{t(`cbots_kind_${bot.kind}`)}</Badge>
        <Badge tone={STATE_TONE[bot.state]}>{stateText}</Badge>
      </div>
      <div className="hidden w-44 text-[0.75rem] text-[var(--hint)] lg:block">
        {bot.owner ? (
          <Link to={`/customers/${bot.owner.id}`} className="truncate font-semibold text-firouzeh-700 hover:underline">
            {bot.owner.name}
          </Link>
        ) : (
          "—"
        )}
      </div>
      <div className="hidden w-56 grid-cols-3 gap-2 text-[0.75rem] text-[var(--hint)] md:grid">
        <span>
          {t("cbots_customers")}: <b className="text-[var(--text)]">{digits(bot.customers, locale)}</b>
        </span>
        <span>
          {t("cbots_active")}: <b className="text-[var(--text)]">{digits(bot.active_services, locale)}</b>
        </span>
        <span>
          {t("cbots_orders_month")}: <b className="text-[var(--text)]">{digits(bot.orders_month, locale)}</b>
        </span>
      </div>
      <div className="w-24 text-end text-sm font-bold">
        <Money amount={bot.revenue_month} />
      </div>
      <Button small tone="quiet" onClick={onOpen}>
        {t("cbots_manage_bot")}
      </Button>
    </li>
  );
}

function BotControlSheet({
  bot,
  onClose,
  onChanged,
  onOpenPartner,
  onEditFeatures,
}: {
  bot: CustomerBot;
  onClose: () => void;
  onChanged: () => void;
  onOpenPartner: () => void;
  onEditFeatures: () => void;
}) {
  const { t, locale, toast, errorText, switchShop } = useSession();
  const confirm = useConfirm();
  const [busy, run] = useAction();
  const [logsOpen, setLogsOpen] = useState(false);
  const ownPath = bot.owner ? `/api/admin/customers/${bot.owner.id}/own-bot` : null;
  const partnerPath = bot.kind === "partner" ? `/api/admin/partner-bots/${bot.shop_id}` : null;
  const resellerPath = bot.kind === "reseller" && bot.profile_id ? `/api/admin/resellers/${bot.profile_id}/bot` : null;
  const webhookPath = bot.kind === "own" ? ownPath : partnerPath ?? resellerPath;
  const left = bot.expires_at ? daysLeft(bot.expires_at) : null;
  const stateText =
    bot.state === "paused" && bot.paused ? t(`own_bot_status_paused_${bot.paused}`) : t(`cbots_state_${bot.state}`);
  const link = bot.bot_username ? `https://t.me/${bot.bot_username}` : null;

  const act = async (path: string, body: unknown, done: string, method: "POST" | "PATCH" | "DELETE" = "POST") => {
    try {
      await run(() => call(path, { method, body }));
      toast(t(done));
      onChanged();
    } catch (err) {
      toast(errorText(err), "error");
    }
  };

  const copyLink = async () => {
    if (!link) return;
    try {
      await navigator.clipboard.writeText(link);
      toast(t("cbots_copied"));
    } catch {
      toast(link);
    }
  };

  return (
    <Sheet open title={bot.bot_username ? `@${bot.bot_username}` : bot.title} onClose={onClose}>
      <div className="space-y-4">
        <div className="rounded-xl bg-[var(--bg)] p-3">
          <div className="flex flex-wrap items-center gap-2">
            <Badge tone="brand">{t(`cbots_kind_${bot.kind}`)}</Badge>
            <Badge tone={STATE_TONE[bot.state]}>{stateText}</Badge>
            {bot.owner && (
              <Link to={`/customers/${bot.owner.id}`} className="ms-auto text-[0.8rem] font-semibold text-firouzeh-700 hover:underline">
                {bot.owner.name}
              </Link>
            )}
          </div>
          <dl className="mt-3 grid grid-cols-2 gap-2 text-[0.8rem] sm:grid-cols-4">
            <Fig label={t("cbots_customers")} value={digits(bot.customers, locale)} />
            <Fig label={t("cbots_active")} value={digits(bot.active_services, locale)} />
            <Fig label={t("cbots_orders_month")} value={digits(bot.orders_month, locale)} />
            <Fig label={t("cbots_revenue_month")} value={<Money amount={bot.revenue_month} />} />
          </dl>
          <div className="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-[0.75rem] text-[var(--hint)]">
            <span>
              {t("cbots_since")}: <When iso={bot.created_at} />
            </span>
            {bot.kind === "own" && (
              <span>
                {t("cbots_valid")}:{" "}
                {bot.expires_at ? (
                  <>
                    <When iso={bot.expires_at} />{" "}
                    {left !== null && left >= 0 ? `(${t("own_bot_days", { days: digits(left, locale) })})` : ""}
                  </>
                ) : (
                  t("cbots_no_end")
                )}
              </span>
            )}
            {bot.account && (
              <span>
                {t("cbots_account")}: <b dir="ltr">{bot.account.username}</b>
              </span>
            )}
          </div>
        </div>

        <section className="rounded-xl bg-[var(--surface)] p-3 ring-1 ring-[var(--line)]">
          <h3 className="mb-2 text-sm font-bold">{t("cbots_controls")}</h3>
          <div className="flex flex-wrap gap-2">
            <Button
              small
              tone="primary"
              disabled={busy}
              onClick={async () => {
                try {
                  await switchShop(bot.shop_id);
                } catch (err) {
                  toast(errorText(err), "error");
                }
              }}
            >
              {t("cbots_enter_panel")}
            </Button>
            {link && (
              <>
                <Button small tone="quiet" onClick={() => window.open(link, "_blank", "noopener")}>
                  {t("cbots_open_bot")}
                </Button>
                <Button small tone="quiet" onClick={() => void copyLink()}>
                  {t("cbots_copy_link")}
                </Button>
              </>
            )}
            <Button small tone="quiet" onClick={onEditFeatures}>
              {t("cbots_edit_features")}
              {(bot.custom_features_count ?? 0) > 0 && ` (${digits(bot.custom_features_count ?? 0, locale)})`}
            </Button>
            <Button small tone="quiet" onClick={() => setLogsOpen(true)}>
              {t("bot_logs_open")}
            </Button>
            {bot.kind === "partner" && (
              <Button small tone="quiet" onClick={onOpenPartner}>
                {t("cbots_partner_manage")}
              </Button>
            )}
            {bot.kind === "own" && ownPath && bot.state !== "stopped" && (
              <>
                <Button
                  small
                  tone="quiet"
                  disabled={busy}
                  onClick={() =>
                    void act(
                      `${ownPath}/hold`,
                      { hold: bot.state !== "held" },
                      bot.state === "held" ? "own_bot_hold_off" : "own_bot_hold_on",
                    )
                  }
                >
                  {bot.state === "held" ? t("cbots_resume") : t("own_bot_hold")}
                </Button>
                <Button small tone="quiet" disabled={busy} onClick={() => void act(`${ownPath}/expiry`, { days: 30 }, "own_bot_expiry_saved")}>
                  {t("cbots_extend_30")}
                </Button>
              </>
            )}
            {bot.kind === "partner" && partnerPath && (
              <Button
                small
                tone="quiet"
                disabled={busy}
                onClick={() =>
                  void act(
                    partnerPath,
                    { hold_sales: bot.state !== "held" },
                    bot.state === "held" ? "own_bot_hold_off" : "own_bot_hold_on",
                    "PATCH",
                  )
                }
              >
                {bot.state === "held" ? t("cbots_resume") : t("own_bot_hold")}
              </Button>
            )}
            {bot.kind === "reseller" && resellerPath && bot.state === "blocked" && (
              <Button small tone="quiet" disabled={busy} onClick={() => void act(`${resellerPath}/allow`, undefined, "cbots_allowed")}>
                {t("cbots_allow")}
              </Button>
            )}
            {bot.kind === "reseller" && resellerPath && bot.state !== "blocked" && bot.state !== "stopped" && (
              <Button
                small
                tone="danger"
                disabled={busy}
                onClick={async () => {
                  const ok = await confirm({
                    title: t("cbots_stop_title"),
                    body: t("cbots_stop_body"),
                    confirm: t("own_bot_stop"),
                    danger: true,
                  });
                  if (ok) await act(`${resellerPath}/stop`, undefined, "own_bot_stopped");
                }}
              >
                {t("own_bot_stop")}
              </Button>
            )}
          </div>
        </section>

        {webhookPath && bot.state !== "stopped" && bot.state !== "blocked" && (
          <section className="rounded-xl bg-[var(--surface)] p-3 ring-1 ring-[var(--line)]">
            <h3 className="mb-2 text-sm font-bold">{t("cbots_webhook")}</h3>
            <WebhookHealth compact basePath={webhookPath} />
          </section>
        )}

        {bot.kind === "own" && ownPath && (
          <section className="rounded-xl bg-[var(--surface)] p-3 ring-1 ring-[var(--line)]">
            <h3 className="mb-2 text-sm font-bold text-[var(--loss)]">{t("cbots_danger")}</h3>
            <Button
              small
              tone="danger"
              disabled={busy}
              onClick={async () => {
                const ok = await confirm({
                  title: t("cbots_disconnect"),
                  body: t("cbots_disconnect_body"),
                  confirm: t("cbots_disconnect"),
                  danger: true,
                });
                if (ok) await act(ownPath, undefined, "own_bot_stopped", "DELETE");
              }}
            >
              {t("cbots_disconnect")}
            </Button>
          </section>
        )}
      </div>
      {logsOpen && (
        <BotLogsSheet
          basePath={`/api/admin/customer-bots/${bot.shop_id}/logs`}
          title={bot.bot_username ? `@${bot.bot_username}` : bot.title}
          onClose={() => setLogsOpen(false)}
        />
      )}
    </Sheet>
  );
}

function Fig({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="flex flex-col">
      <dt className="text-[0.72rem] text-[var(--hint)]">{label}</dt>
      <dd className="font-bold">{value}</dd>
    </div>
  );
}

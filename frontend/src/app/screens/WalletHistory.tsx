import { dateTime, money } from "@shared/format";
import { useRef, useState } from "react";
import { api, type HistoryItem } from "../api";
import { Icon } from "../icons";
import { useApp } from "../state";
import { ReadFailure } from "../ui";
import { useResource } from "../useResource";

/** A failed read is not an empty ledger. Retries never perform a financial action. */
export function WalletHistory() {
  const { t, locale } = useApp();
  const { data, error, loading, retry } = useResource(api.history);
  const [older, setOlder] = useState<HistoryItem[]>([]);
  const [done, setDone] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);
  const guard = useRef(false);
  const items = [...(data?.items ?? []), ...older];
  async function more() {
    if (guard.current || done || !items.length) return;
    guard.current = true;
    setBusy(true);
    setFailure(null);
    try {
      const page = await api.history(items[items.length - 1]!.id);
      setOlder(previous => [...previous, ...page.items]);
      setDone(page.items.length < 20);
    } catch (reason) {
      setFailure(reason);
    } finally {
      guard.current = false;
      setBusy(false);
    }
  }
  return (
    <section className="app-card" aria-label={t("transactions")} aria-busy={loading}>
      {loading ? <div className="app-empty" role="status">{t("ui_loading")}</div> : error ? (
        <ReadFailure error={error} retry={retry} />
      ) : !data?.items.length ? (
        <div className="app-empty">{t("no_transactions")}</div>
      ) : (
        items.map((item) => (
          <div key={item.id} className="app-row flex items-center gap-3 px-4">
            <span className="app-ico" data-tone={item.amount > 0 ? "green" : undefined}>
              <Icon name={item.amount > 0 ? "coin" : "wallet"} size={21} />
            </span>
            <span className="app-grow">
              <b className="block text-[0.93rem] font-bold leading-7">{t(`tx_${item.kind}`)}</b>
              <small className="num mt-0.5 block text-[0.75rem] font-medium text-[var(--hint)]">
                {dateTime(item.created_at, locale)}
              </small>
            </span>
            <b className={`num text-[0.93rem] font-bold ${item.amount > 0 ? "text-pista-700" : ""}`} dir="ltr">
              {item.amount > 0 ? "+" : "−"}{money(Math.abs(item.amount), locale)}
            </b>
          </div>
        ))
      )}
      {failure ? <ReadFailure error={failure} retry={more} /> : !done && items.length >= 20 && (
        <button type="button" className="app-chip" disabled={busy} onClick={more}>
          {t(busy ? "ui_loading" : "older_transactions")}
        </button>
      )}
    </section>
  );
}

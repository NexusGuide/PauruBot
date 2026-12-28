import { useState } from "react";
import { Link } from "react-router-dom";
import { useSession } from "../session";
import { AccountBlock, useCounts, useGroups } from "../layout";
import { hubLabel, NAV_COUNTS, nextOpen, remainingGroups, type NavItem } from "../nav";
import { matchesQuery } from "../settings-layout";
import { Empty, Icon } from "../ui";

export function More() {
  const { t, locale } = useSession();
  const groups = useGroups();
  const counts = useCounts();
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const format = new Intl.NumberFormat(locale === "fa" ? "fa-IR" : "en-US");
  const search = query.trim();
  // Search includes pinned pages even when the default directory skips them.
  const visible = search ? groups : remainingGroups(groups);
  const shown = visible.map((group) => ({
    ...group,
    hubs: group.hubs.map((hub) => ({
      ...hub,
      tabs: hub.tabs.filter((page) => !search || matchesQuery(search, t(page.key), page.to, t(hubLabel(hub)))),
    })).filter((hub) => hub.tabs.length > 0),
  })).filter((group) => group.hubs.length > 0);

  function entry(page: NavItem) {
    const field = NAV_COUNTS[page.to];
    const count = field ? counts[field] : 0;
    return (
      <Link key={page.to} className="pu-entry" to={page.to}>
        <span className="pu-symbol"><Icon name={page.icon} /></span>
        <span className="min-w-0 flex-1">{t(page.key)}</span>
        {count ? <b className="pu-count">{format.format(count)}</b> : null}
        <Icon name="chevron" size={15} className="rtl:rotate-180" />
      </Link>
    );
  }

  return (
    <div className="pu-directory mx-auto w-full max-w-3xl px-4 pb-28 pt-4">
      <label className="pu-search">
        <Icon name="search" />
        <input type="search" value={query} aria-label={t("more_search")} placeholder={t("more_search")}
          onChange={(event) => setQuery(event.target.value)} />
      </label>
      {shown.map((group) => (
        <section key={group.key}>
          <h2>{t(group.key)}</h2>
          <div className="pu-stack">
            {group.hubs.map((hub) => {
              const first = hub.tabs[0];
              if (!first) return null;
              if (search) return hub.tabs.map(entry);
              if (hub.tabs.length === 1) return entry(first);
              const expanded = open === hub.key;
              return (
                <div className="pu-branch" key={hub.key}>
                  <button type="button" className="pu-entry" aria-expanded={expanded}
                    aria-controls={hub.key} onClick={() => setOpen((key) => nextOpen(key, hub.key))}>
                    <span className="pu-symbol"><Icon name={hub.icon} /></span>
                    <span className="min-w-0 flex-1 text-start">{t(hubLabel(hub))}</span>
                    <small>{format.format(hub.tabs.length)}</small>
                    <Icon name="chevron" size={15} />
                  </button>
                  <div className="pu-fold" id={hub.key} inert={!expanded}>
                    <div><div className="pu-leaves">{hub.tabs.map(entry)}</div></div>
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      ))}
      {!shown.length && <Empty title={t("more_none")} />}
      <div className="pu-stack p-3"><AccountBlock /></div>
    </div>
  );
}

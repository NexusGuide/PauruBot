import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { InstallProgress, type InstallStepState } from "@shared/InstallProgress";
import { ApiError } from "@shared/http";
import { api, type PartnerApplication, type PartnerInstallStatus } from "../api";
import { Icon } from "../icons";
import { errorText, useApp } from "../state";
import { tg } from "../telegram";
import { ActionBar, Button, Screen, Spinner } from "../ui";

/**
 * Approval-first partner onboarding (0.1.3): the customer applies without a bot token, the shop
 * approves, and only then can the token be sent and the bot created. The token never comes back.
 */
export function Partner() {
  const { t, me, toast } = useApp();
  const [app, setApp] = useState<PartnerApplication | null | undefined>(undefined);
  const [error, setError] = useState<unknown>(null);
  const [form, setForm] = useState({
    contact_info: "",
    channel_or_brand: "",
    expected_monthly_sales: "",
    note: "",
  });
  const [token, setToken] = useState("");
  const [title, setTitle] = useState("");
  const [saving, setSaving] = useState(false);
  const [writeError, setWriteError] = useState<string | null>(null);
  const [install, setInstall] = useState<(PartnerInstallStatus & { id: string }) | null>(null);
  const [created, setCreated] = useState<{ bot_username: string | null; title: string } | null>(null);
  const [reapply, setReapply] = useState(false);
  const live = useRef(true);
  const guard = useRef(false);

  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  const load = useCallback(async () => {
    setError(null);
    try {
      const result = await api.partnerApplication();
      if (live.current) setApp(result.application);
    } catch (err) {
      if (live.current) setError(err);
    }
  }, []);

  useEffect(() => {
    if (me?.partner_apply === false) return;
    void load();
  }, [load, me?.partner_apply]);

  useEffect(() => {
    const id = install?.id;
    if (!id || install?.status !== "running") return;
    let live = true;
    const timer = window.setInterval(() => {
      api
        .partnerInstall(id)
        .then((data) => {
          if (live) setInstall({ ...data, id });
        })
        .catch(() => {
          /* the submit reports its own error */
        });
    }, 800);
    return () => {
      live = false;
      window.clearInterval(timer);
    };
  }, [install?.id, install?.status]);

  const failure = (err: unknown) => {
    if (err instanceof ApiError && err.status < 500) return errorText(t, err);
    return t("partner_uncertain");
  };

  const submitApply = async (event: FormEvent) => {
    event.preventDefault();
    if (guard.current || saving) return;
    if (!form.contact_info.trim() || !form.channel_or_brand.trim() || !form.expected_monthly_sales.trim()) return;
    guard.current = true;
    setSaving(true);
    setWriteError(null);
    try {
      await api.applyPartner({
        contact_info: form.contact_info.trim(),
        channel_or_brand: form.channel_or_brand.trim(),
        expected_monthly_sales: form.expected_monthly_sales.trim(),
        note: form.note.trim(),
      });
      if (!live.current) return;
      toast(t("partner_sent"));
      setReapply(false);
      await load();
    } catch (err) {
      if (live.current) setWriteError(failure(err));
    } finally {
      guard.current = false;
      if (live.current) setSaving(false);
    }
  };

  const submitComplete = async (event: FormEvent) => {
    event.preventDefault();
    if (guard.current || saving || token.trim().length < 20) return;
    guard.current = true;
    setSaving(true);
    setWriteError(null);
    const track =
      typeof crypto !== "undefined" && "randomUUID" in crypto
        ? crypto.randomUUID()
        : `${Date.now()}-${Math.random().toString(16).slice(2)}`;
    setInstall({ id: track, status: "running", steps: {}, percent: 0, error: null, shop_id: null, bot_username: null });
    try {
      const result = await api.completePartner({ token: token.trim(), title: title.trim(), install_id: track });
      if (!live.current) return;
      setToken("");
      setInstall(null);
      setCreated({ bot_username: result.bot_username, title: result.title });
      toast(t("partner_created"));
    } catch (err) {
      if (live.current) {
        const message = failure(err);
        setWriteError(message);
        setInstall((prev) => (prev ? { ...prev, status: "failed", error: message } : prev));
      }
    } finally {
      guard.current = false;
      if (live.current) setSaving(false);
    }
  };

  if (me?.partner_apply === false) {
    return (
      <Screen title={t("partner_title")}>
        <div className="app-note">{t("partner_unavailable")}</div>
      </Screen>
    );
  }

  if (error) {
    return (
      <Screen title={t("partner_title")}>
        <div className="app-note" data-tone="danger">
          {t("partner_read_failed")}
        </div>
        <Button onClick={() => void load()}>{t("retry")}</Button>
      </Screen>
    );
  }

  if (app === undefined) {
    return (
      <Screen title={t("partner_title")}>
        <Spinner />
      </Screen>
    );
  }

  if (created) {
    return (
      <Screen title={t("partner_title")}>
        <div className="app-note" data-tone="ok">
          {t("partner_done", { bot: created.bot_username ? `@${created.bot_username}` : created.title })}
        </div>
        {created.bot_username && (
          <Button onClick={() => tg?.openTelegramLink(`https://t.me/${created.bot_username}`)}>
            {t("partner_open_bot")}
          </Button>
        )}
      </Screen>
    );
  }

  if (app === null || reapply) {
    return (
      <Screen title={t("partner_title")}>
        <div className="app-note">
          <Icon name="panel" size={20} />
          <span>{t("partner_intro")}</span>
        </div>
        <form onSubmit={(event) => void submitApply(event)}>
          <fieldset disabled={saving} className="min-w-0">
            <p className="app-lbl">{t("partner_contact")}</p>
            <input
              aria-label={t("partner_contact")}
              value={form.contact_info}
              maxLength={160}
              required
              placeholder={t("partner_contact_hint")}
              onChange={(event) => setForm({ ...form, contact_info: event.target.value })}
            />
            <p className="app-lbl mt-4">{t("partner_channel")}</p>
            <input
              aria-label={t("partner_channel")}
              value={form.channel_or_brand}
              maxLength={160}
              required
              placeholder={t("partner_channel_hint")}
              onChange={(event) => setForm({ ...form, channel_or_brand: event.target.value })}
            />
            <p className="app-lbl mt-4">{t("partner_expected")}</p>
            <input
              aria-label={t("partner_expected")}
              value={form.expected_monthly_sales}
              maxLength={96}
              required
              placeholder={t("partner_expected_hint")}
              onChange={(event) => setForm({ ...form, expected_monthly_sales: event.target.value })}
            />
            <p className="app-lbl mt-4">{t("partner_note")}</p>
            <textarea
              aria-label={t("partner_note")}
              value={form.note}
              rows={4}
              maxLength={2000}
              onChange={(event) => setForm({ ...form, note: event.target.value })}
            />
          </fieldset>
          {writeError && (
            <p role="alert" className="app-note mt-4" data-tone="danger">
              {writeError}
            </p>
          )}
          <ActionBar
            action={t(saving ? "partner_sending" : "partner_send")}
            submit
            busy={saving}
            disabled={
              saving ||
              !form.contact_info.trim() ||
              !form.channel_or_brand.trim() ||
              !form.expected_monthly_sales.trim()
            }
          />
        </form>
      </Screen>
    );
  }

  if (app.status === "rejected" && !reapply) {
    return (
      <Screen title={t("partner_title")}>
        <div className="app-note" data-tone="danger">
          {t("partner_rejected")}
        </div>
        {app.admin_note && (
          <div className="app-card p-4">
            <p className="app-lbl">{t("partner_admin_note")}</p>
            <p className="text-sm leading-7">{app.admin_note}</p>
          </div>
        )}
        <Button onClick={() => setReapply(true)}>{t("partner_reapply")}</Button>
      </Screen>
    );
  }

  if (app.created_shop_id != null) {
    const botName = app.bot_username ? `@${app.bot_username}` : app.bot_title;
    return (
      <Screen title={t("partner_title")}>
        <div className="app-note" data-tone="ok">
          {t("partner_live")}
        </div>
        {botName && (
          <div className="app-card p-4">
            <p className="app-lbl">{t("partner_bot_title")}</p>
            <p className="text-sm leading-7" dir="ltr">
              {botName}
            </p>
          </div>
        )}
        {app.bot_username && (
          <Button onClick={() => tg?.openTelegramLink(`https://t.me/${app.bot_username}`)}>
            {t("partner_open_bot")}
          </Button>
        )}
      </Screen>
    );
  }

  if (app.status === "approved") {
    return (
      <Screen title={t("partner_title")}>
        <div className="app-note" data-tone="ok">
          {t("partner_approved")}
        </div>
        <p className="app-hint px-1 text-xs">{t("partner_token_hint")}</p>
        {install && (
          <InstallProgress
            title={t("partner_install_title")}
            steps={[
              { key: "token", label: t("partner_install_token"), state: (install.steps.token ?? "pending") as InstallStepState },
              { key: "shop", label: t("partner_install_shop"), state: (install.steps.shop ?? "pending") as InstallStepState },
              { key: "panels", label: t("partner_install_panels"), state: (install.steps.panels ?? "pending") as InstallStepState },
              { key: "plans", label: t("partner_install_plans"), state: (install.steps.plans ?? "pending") as InstallStepState },
              { key: "webhook", label: t("partner_install_webhook"), state: (install.steps.webhook ?? "pending") as InstallStepState },
            ]}
            percent={install.percent}
            error={install.error}
            hint={install.status === "running" ? t("partner_install_hint") : undefined}
          />
        )}
        <form onSubmit={(event) => void submitComplete(event)}>
          <fieldset disabled={saving} className="min-w-0">
            <p className="app-lbl">{t("partner_token")}</p>
            <input
              aria-label={t("partner_token")}
              value={token}
              maxLength={128}
              required
              dir="ltr"
              autoComplete="off"
              placeholder="123456789:AA..."
              onChange={(event) => setToken(event.target.value)}
            />
            <p className="app-lbl mt-4">{t("partner_bot_title")}</p>
            <input
              aria-label={t("partner_bot_title")}
              value={title}
              maxLength={96}
              onChange={(event) => setTitle(event.target.value)}
            />
          </fieldset>
          {writeError && (
            <p role="alert" className="app-note mt-4" data-tone="danger">
              {writeError}
            </p>
          )}
          <ActionBar
            action={t(saving ? "partner_completing" : "partner_complete")}
            submit
            busy={saving}
            disabled={saving || token.trim().length < 20}
          />
        </form>
      </Screen>
    );
  }

  return (
    <Screen title={t("partner_title")}>
      <div className="app-note">{t("partner_pending")}</div>
    </Screen>
  );
}

import { useCallback, useState } from "react";
import { date } from "@shared/format";
import { api, type PartnerTicketThread } from "../api";
import { Icon } from "../icons";
import { errorText, useApp } from "../state";
import { Button, Empty, Item, Loading, ReadFailure, Screen } from "../ui";
import { useResource } from "../useResource";

const PRIORITIES = ["normal", "high", "urgent"] as const;

/** Direct priority support from a partner bot to the main shop (0.1.3). */
export function PartnerTickets() {
  const { t, toast, locale } = useApp();
  const load = useCallback(() => api.ownPartnerTickets(), []);
  const { data, error, loading, retry } = useResource(load);
  const [thread, setThread] = useState<PartnerTicketThread | null>(null);
  const [openId, setOpenId] = useState<number | null>(null);
  const [subject, setSubject] = useState("");
  const [body, setBody] = useState("");
  const [priority, setPriority] = useState<string>("high");
  const [reply, setReply] = useState("");
  const [saving, setSaving] = useState(false);
  const [writeError, setWriteError] = useState<string | null>(null);

  const openThread = async (id: number) => {
    setOpenId(id);
    setThread(null);
    setWriteError(null);
    try {
      setThread(await api.ownPartnerTicket(id));
    } catch (err) {
      setOpenId(null);
      toast(errorText(t, err), "error");
    }
  };

  const send = async () => {
    if (!subject.trim() || !body.trim()) return;
    setSaving(true);
    setWriteError(null);
    try {
      const created = await api.ownOpenPartnerTicket({
        subject: subject.trim(),
        body: body.trim(),
        priority,
      });
      toast(t("partner_ticket_sent"));
      setSubject("");
      setBody("");
      retry();
      await openThread(created.id);
    } catch (err) {
      setWriteError(errorText(t, err));
    } finally {
      setSaving(false);
    }
  };

  const sendReply = async () => {
    if (!thread || !reply.trim()) return;
    setSaving(true);
    setWriteError(null);
    try {
      await api.ownReplyPartnerTicket(thread.ticket.id, reply.trim());
      setReply("");
      setThread(await api.ownPartnerTicket(thread.ticket.id));
    } catch (err) {
      setWriteError(errorText(t, err));
    } finally {
      setSaving(false);
    }
  };

  if (error) {
    return (
      <Screen title={t("partner_support")}>
        <ReadFailure error={error} retry={retry} />
      </Screen>
    );
  }
  if (loading || !data) return <Loading />;

  return (
    <Screen title={t("partner_support")}>
      <div className="app-note">{t("partner_support_intro")}</div>
      {openId !== null && (
        <div className="app-card p-4">
          <div className="mb-3 flex items-center justify-between gap-2">
            <b className="min-w-0 truncate">{thread?.ticket.subject ?? t("partner_tickets")}</b>
            <Button onClick={() => { setOpenId(null); setThread(null); }}>{t("partner_ticket_close")}</Button>
          </div>
          {!thread ? (
            <Loading />
          ) : (
            <div className="flex flex-col gap-3">
              {thread.messages.map((message) => (
                <div
                  key={message.id}
                  className={`rounded-2xl px-3 py-2 text-sm leading-7 ${message.author_type === "partner" ? "bg-[var(--bg)]" : "bg-[color-mix(in_srgb,var(--accent)_10%,transparent)]"}`}
                >
                  <p className="mb-1 text-xs font-bold text-[var(--hint)]">
                    {t(message.author_type === "partner" ? "partner_ticket_you" : "partner_ticket_staff")} · {date(message.created_at, locale)}
                  </p>
                  <p className="whitespace-pre-wrap">{message.body}</p>
                </div>
              ))}
              {thread.ticket.status !== "closed" && (
                <>
                  <textarea
                    aria-label={t("partner_ticket_reply")}
                    value={reply}
                    rows={3}
                    maxLength={4000}
                    placeholder={t("partner_ticket_reply")}
                    onChange={(event) => setReply(event.target.value)}
                  />
                  <Button onClick={() => void sendReply()} disabled={saving || !reply.trim()}>
                    {t("partner_ticket_reply_send")}
                  </Button>
                </>
              )}
            </div>
          )}
        </div>
      )}
      <p className="app-lbl">{t("partner_tickets")}</p>
      <div className="app-card">
        {data.items.length === 0 ? (
          <Empty title={t("partner_tickets_empty")} />
        ) : (
          data.items.map((row) => (
            <Item
              key={row.id}
              icon={<Icon name="headset" />}
              title={row.subject}
              sub={`${t(`partner_priority_${row.priority}`)} · ${t(`partner_ticket_status_${row.status}`)} · ${date(row.updated_at, locale)}`}
              onClick={() => void openThread(row.id)}
            />
          ))
        )}
      </div>
      <p className="app-lbl mt-4">{t("partner_ticket_new")}</p>
      <div className="app-card p-4">
        <label className="flex flex-col gap-1.5">
          <span className="text-sm font-semibold">{t("partner_ticket_subject")}</span>
          <input value={subject} maxLength={140} onChange={(event) => setSubject(event.target.value)} />
        </label>
        <label className="mt-3 flex flex-col gap-1.5">
          <span className="text-sm font-semibold">{t("partner_ticket_priority")}</span>
          <select value={priority} onChange={(event) => setPriority(event.target.value)}>
            {PRIORITIES.map((value) => (
              <option key={value} value={value}>{t(`partner_priority_${value}`)}</option>
            ))}
          </select>
        </label>
        <label className="mt-3 flex flex-col gap-1.5">
          <span className="text-sm font-semibold">{t("partner_ticket_body")}</span>
          <textarea value={body} rows={4} maxLength={4000} onChange={(event) => setBody(event.target.value)} />
        </label>
        {writeError && <p role="alert" className="app-note mt-3" data-tone="danger">{writeError}</p>}
        <Button onClick={() => void send()} disabled={saving || !subject.trim() || !body.trim()}>
          {t("partner_ticket_send")}
        </Button>
      </div>
    </Screen>
  );
}

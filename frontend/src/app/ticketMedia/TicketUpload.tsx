import { useEffect, useRef, useState } from "react";
import { useApp } from "../state";
import { initData } from "../telegram";
import { fileMime, validFile } from "./model";

export function TicketUpload({ id, maxMb, disabled, onSaved, onBusy }: { id: number; maxMb: number; disabled: boolean; onSaved: () => void; onBusy: (busy: boolean) => void }) {
  const { t } = useApp();
  const [draft, setDraft] = useState<{ file: File; key: string } | null>(null);
  const [progress, setProgress] = useState<number | null>(null), [error, setError] = useState("");
  const xhr = useRef<XMLHttpRequest | null>(null);
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; const current = xhr.current; xhr.current = null; current?.abort(); }; }, []);
  const send = () => {
    if (!draft || disabled || xhr.current) return;
    if (draft.file.size > maxMb * 1024 ** 2) { setError(t("err_ticket_file_too_large")); return; }
    const current = new XMLHttpRequest(); xhr.current = current;
    setError(""); setProgress(0); onBusy(true);
    current.open("POST", `/api/webapp/tickets/${id}/attachments`);
    current.timeout = 60000;
    current.setRequestHeader("X-Telegram-Init-Data", initData());
    current.setRequestHeader("X-Ticket-Request-Key", draft.key);
    current.setRequestHeader("Content-Type", fileMime(draft.file));
    current.upload.onprogress = e => { if (e.lengthComputable) setProgress(Math.round(e.loaded / e.total * 100)); };
    const finish = (ok: boolean, reason = "tickets_file_uncertain") => {
      if (!live.current || xhr.current !== current) return;
      xhr.current = null; setProgress(null); onBusy(false);
      if (ok) { setDraft(null); onSaved(); }
      else setError(t(reason));
    };
    current.onload = () => {
      let confirmed = false;
      let reason = "tickets_file_uncertain";
      try { const body = JSON.parse(current.responseText); confirmed = current.status === 200 && body.ticket?.id === id && Number.isSafeInteger(body.message_id);
        if (current.status >= 400 && current.status < 500) {
          switch (body.error) {
            case "ticket_file_quota": reason = "tickets_file_quota"; break;
            case "ticket_request_conflict": reason = "tickets_file_conflict"; break;
            case "ticket_files_disabled":
            case "ticket_rate_limited":
            case "ticket_closed":
            case "ticket_file_too_large": reason = "err_" + body.error; break;
            default: reason = "tickets_file_rejected";
          }
        } } catch { /* unknown response: keep replay key */ }
      finish(confirmed, reason);
    };
    current.onerror = current.ontimeout = current.onabort = () => finish(false);
    current.send(draft.file);
  };
  return <section className="app-card p-4" aria-label={t("tickets_file")}>
    <p className="app-hint text-sm">{t("tickets_file_hint", { max: maxMb })}</p>
    <input aria-label={t("tickets_file")} type="file" accept="image/png,image/jpeg,text/plain,.txt,.log" disabled={disabled || progress !== null || !!draft} onChange={e => {
      const file = e.target.files?.[0]; e.target.value = "";
      if (!file) return;
      if (file.size > maxMb * 1024 ** 2) { setError(t("err_ticket_file_too_large")); return; }
      if (!validFile(file)) { setError(t("tickets_file_invalid")); return; }
      setDraft({ file, key: crypto.randomUUID() }); setError("");
    }} />
    {draft && <p dir="auto" className="break-words">{draft.file.name}</p>}
    {progress !== null && <><progress max={100} value={progress} aria-label={t("tickets_sending")} /><p role="status">{progress}% — {t("tickets_file_wait")}</p><button type="button" onClick={() => xhr.current?.abort()}>{t("tickets_cancel")}</button></>}
    {draft && progress === null && <><button type="button" className="min-h-11 underline" disabled={disabled} onClick={send}>{t("tickets_file_send")}</button><button type="button" className="min-h-11 mx-3" disabled={disabled} onClick={() => { setDraft(null); setError(""); }}>{t("tickets_file_discard")}</button></>}
    {error && <p role="alert">{error}</p>}
  </section>;
}

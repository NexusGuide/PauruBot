import { useState } from "react";
import { call } from "../api";
import { useSession } from "../session";
import { Button, useConfirm } from "../ui";

type TextRow = { locale: string; key: string; value: string };
type Pack = { format: string; version: number; settings: Record<string, unknown>; texts: TextRow[] };
type Row = { key: string; text?: TextRow; before: unknown; after: unknown; checked: boolean };
const keys = ["button_styles", "button_looks", "menu_layout", "menu_mode", "menu_cleanup", "premium_emoji_enabled", "premium_emojis"];

export function CompareLook({ reload }: { reload: () => void }) {
  const { locale, toast, t, errorText, can } = useSession();
  const confirm = useConfirm();
  const fa = locale === "fa";
  const [rows, setRows] = useState<Row[]>([]);
  const [busy, setBusy] = useState(false);
  async function preview(file: File) {
    setRows([]);
    setBusy(true);
    try {
      if (file.size > 10485760) throw new SyntaxError();
      const pack: Pack = JSON.parse(await file.text());
      if (pack?.format !== "paurubot-settings" || pack.version !== 1 || !Array.isArray(pack.texts) || !pack.settings) throw new SyntaxError();
      const current = await call<Pack>("/api/admin/settings/export");
      const changes: Row[] = [];
      for (const key of keys) {
        if (Object.hasOwn(pack.settings, key) && JSON.stringify(pack.settings[key]) !== JSON.stringify(current.settings[key]))
          changes.push({ key, before: current.settings[key], after: pack.settings[key], checked: false });
      }
      const texts = new Map(current.texts.map(r => [r.locale + "/" + r.key, r.value]));
      const seen = new Set<string>();
      if (can("texts.write")) for (const text of pack.texts) {
        if (!text || typeof text.value !== "string" || typeof text.locale !== "string" || typeof text.key !== "string") throw new SyntaxError();
        const key = text.locale + "/" + text.key;
        if (seen.has(key)) throw new SyntaxError();
        seen.add(key);
        if (texts.get(key) !== text.value) changes.push({ key, text, before: texts.get(key), after: text.value, checked: false });
      }
      setRows(changes);
      if (!changes.length) toast(fa ? "تغییر قابل اعمالی در ظاهر یا متن‌ها نیست" : "No applicable appearance or text changes");
    } catch (e) { toast(e instanceof SyntaxError ? t("err_settings_file_invalid") : errorText(e), "error"); }
    finally { setBusy(false); }
  }
  const picked = rows.filter(r => r.checked);
  async function apply() {
    if (!await confirm({ title: t("settings_import"), body: (fa ? "تعداد ردیف‌های انتخاب‌شده " : "Selected changes ") + picked.length, confirm: t("settings_import"), danger: true })) return;
    setBusy(true);
    try {
      const body = { format: "paurubot-settings", version: 1, settings: Object.fromEntries(picked.filter(r => !r.text).map(r => [r.key, r.after])), texts: picked.flatMap(r => r.text ? [r.text] : []) };
      const done = await call<{settings:number; texts:number; skipped:number}>("/api/admin/settings/import", { method:"POST", body });
      toast(t("settings_imported", { ...done }));
      setRows([]);
      reload();
    } catch (e) { toast(errorText(e), "error"); }
    finally { setBusy(false); }
  }
  return <div className="min-w-0">
    <label className="cursor-pointer text-sm">{fa ? "مقایسه و ورود انتخابی ظاهر" : "Compare and import appearance"}
      <input type="file" className="hidden" disabled={busy} accept=".json" onChange={e => {
        const file = e.target.files?.[0]; e.target.value = ""; if (file) void preview(file);
      }} />
    </label>
    {!!rows.length && <fieldset disabled={busy} className="grid gap-2">
      <div className="max-h-96 overflow-auto">
        {rows.map(r => <label key={r.key} className="block border-b py-2">
          <input type="checkbox" checked={r.checked} onChange={() => setRows(rows.map(x => x === r ? {...x, checked: !x.checked} : x))} /> {r.text ? r.key : t("setting_" + r.key)}
          <div className="break-all">{fa ? "فعلی " : "Current "}{JSON.stringify(r.before) ?? "—"}</div>
          <div className="break-all">{fa ? "فایل " : "File "}{JSON.stringify(r.after)}</div>
        </label>)}
      </div>
      <Button onClick={() => setRows(rows.map(r => ({ ...r, checked: picked.length !== rows.length })))}>{fa ? "انتخاب یا لغو همه" : "Toggle all"}</Button>
      <Button disabled={!picked.length} onClick={() => void apply()}>{t("settings_import")} ({picked.length})</Button>
      <Button onClick={() => setRows([])}>{t("cancel")}</Button>
    </fieldset>}
  </div>;
}

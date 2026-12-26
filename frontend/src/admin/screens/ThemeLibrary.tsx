import { useState } from "react";
import { activateWithCopy, readTheme, type Library, type NamedTheme } from "@shared/shopTheme";
import { useSession } from "../session";

const initial: NamedTheme = {
  name: "", radius: 18, opacity: 14,
  light: { bg: "#f5f8fd", surface: "#ffffff", text: "#0f172a", accent: "#256fb6" },
  dark: { bg: "#0b1220", surface: "#172438", text: "#eef4ff", accent: "#7bbaff" },
};

export function ThemeLibrary({ value, change }: { value: unknown; change: (v: Library) => void }) {
  const { locale } = useSession();
  const label = (fa: string, en: string) => locale === "fa" ? fa : en;
  const { themes = [], active = -1 } = (value || {}) as Library;
  const [error, setError] = useState(false);
  const update = (index: number, patch: Partial<NamedTheme>) =>
    change({ active, themes: themes.map((v, i) => i === index ? { ...v, ...patch } : v) });
  function add(item: NamedTheme) {
    if (themes.length >= 20) return;
    let name = item.name || label("تم", "Theme");
    let n = 1;
    while (themes.some(t => t.name.trim() === name)) name = (item.name || label("تم", "Theme")).slice(0, 40) + " " + n++;
    change({ active, themes: [...themes, { ...item, name }] });
  }
  const action = "rounded-xl border px-3 py-2 text-sm disabled:opacity-50";
  return <div className="flex flex-col gap-3">
    <strong>{label("کتابخانهٔ تم‌های مینی‌اپ", "Mini App themes")}</strong>
    <p>{label("تم فعال جای رنگ اصلی را می‌گیرد. برای اعمال تغییرات، ذخیره را بزنید.", "An active theme overrides the accent. Save changes to publish.")}</p>
    <label><input type="radio" name="active-theme" checked={active === -1} onChange={() => change({ themes, active: -1 })} /> {label("ظاهر پیش‌فرض", "Default appearance")}</label>
    {themes.map((item, i) => <div key={i} className="grid gap-3 rounded-xl border p-3">
      <label><input type="radio" name="active-theme" checked={i === active} onChange={() => change({ themes, active: i })} /> {label("فعال", "Active")} · {item.name}</label>
      <details>
        <summary className="cursor-pointer">{label("ویرایش و پیش‌نمایش", "Edit and preview")}</summary>
        <label>{label("نام", "Name")} <input className="max-w-full rounded border bg-transparent p-2" maxLength={48} value={item.name} onChange={e => update(i, { name: e.target.value })} /></label>
        {(["light","dark"] as const).map(mode => {
          const p = item[mode];
          return <div key={mode} className="my-3 p-3" style={{ background: p.bg, color: p.text }}>
            <div className="p-3" style={{ background: p.surface, borderRadius: item.radius, border: "1px solid " + p.text + Math.round(item.opacity * 2.55).toString(16).padStart(2,"0") }}>
              <b style={{ color: p.accent }}>{mode === "light" ? label("روشن","Light") : label("تاریک","Dark")}</b>
              <div className="flex flex-wrap gap-3">{(["bg","surface","text","accent"] as const).map((k,j) =>
                <label key={k} className="grid">{label(["زمینه","کارت","متن","اصلی"][j] ?? k, ["Background","Card","Text","Accent"][j] ?? k)}
                  <input type="color" value={p[k]} onChange={e => update(i, { [mode]: { ...p, [k]: e.target.value } })} />
                </label>)}</div>
            </div>
          </div>;
        })}
        {(["radius","opacity"] as const).map(k => <label key={k} className="grid">
          {k === "radius" ? label("شعاع گوشه‌ها","Corner radius") : label("کدری حاشیه","Border opacity")} {item[k]}{k === "radius" ? "px" : "%"}
          <input type="range" min={0} max={k === "radius" ? 40 : 100} value={item[k]} onChange={e => update(i, { [k]: Number(e.target.value) })} />
        </label>)}
      </details>
      <div className="flex flex-wrap gap-2">
        {active >= 0 && active !== i && <button type="button" className={action} disabled={themes.length >= 20}
          onClick={() => change(activateWithCopy({ themes, active }, i))}>
          {label("فعال‌سازی با ذخیره نسخه تم فعلی", "Activate and save a copy of current theme")}
        </button>}
        <button type="button" className={action} disabled={themes.length >= 20} onClick={() => add(item)}>{label("ساخت کپی","Duplicate")}</button>
        <a className={action} download="miniapp-theme.json" href={"data:application/json;charset=utf-8," + encodeURIComponent(JSON.stringify(item))}>{label("خروجی فایل","Export")}</a>
        <button type="button" className={action} onClick={() => change({ themes: themes.filter((_, j) => j !== i), active: active === i ? -1 : active > i ? active - 1 : active })}>{label("حذف","Remove")}</button>
      </div>
    </div>)}
    <button className={action} type="button" disabled={themes.length >= 20} onClick={() => add(initial)}>{label("تم جدید","New theme")} ({themes.length}/20)</button>
    <label>{label("ورود فایل تم","Import theme")}
      <input type="file" className="block w-full" accept=".json" disabled={themes.length >= 20} onChange={async e => {
        const file = e.target.files?.[0];
        e.target.value = "";
        if (!file) return;
        try {
          const parsed = file.size <= 16384 && readTheme(JSON.parse(await file.text()));
          if (!parsed) throw new Error();
          add(parsed);
          setError(false);
        } catch { setError(true); }
      }} />
    </label>
    {error && <p role="alert">{label("فایل تم معتبر نیست یا بیش از ۱۶ کیلوبایت است.","Invalid theme or file larger than 16 KB.")}</p>}
  </div>;
}

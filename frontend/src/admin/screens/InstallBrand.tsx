import { useState } from "react";
import { call } from "../api";
import { useLoad } from "../hooks";
import { useSession } from "../session";
import { Button, Section } from "../ui";

type Brand = { name: string; custom: boolean; revision: string; available: boolean };

export function InstallBrand({ target }: { target: "app" | "admin" }) {
  const { locale, toast, t, errorText } = useSession();
  const text = (fa: string, en: string) => locale === "fa" ? fa : en;
  const path = "/api/admin/install-brand/" + target;
  const { data, setData, error, reload } = useLoad<Brand>(path);
  const [busy, setBusy] = useState(false);
  if (error) return <button type="button" onClick={() => void reload()}>{errorText(error)} ↻</button>;
  if (!data?.available) return null;
  const admin = target === "admin";
  return (
    <Section title={admin ? text("نصب پنل مدیریت", "Admin installation") : text("نصب مینی‌اپ", "Mini App installation")}>
      <form key={data.revision} className="grid gap-3" onSubmit={async e => {
        e.preventDefault();
        const form = new FormData(e.currentTarget);
        const file = form.get("image");
        if (!(file instanceof File) || !file.name) form.delete("image");
        else if (file.size > 2097152) {
          toast(text("حداکثر حجم تصویر ۲ مگابایت است.", "Maximum image size is 2 MB."), "error");
          return;
        }
        setBusy(true);
        try {
          const saved = await call<Omit<Brand, "available">>(path, { form });
          setData({ ...saved, available: true });
          toast(t("saved"));
        } catch (err) {
          toast(errorText(err), "error");
        } finally { setBusy(false); }
      }}>
        <p className="text-sm text-[var(--hint)]">{text("برای همهٔ فروشگاه‌های این وب‌سایت. نمایش تغییرات در نصب‌های قبلی به مرورگر بستگی دارد.", "Applies across this site. Existing installations may update later depending on the browser.")}</p>
        <fieldset disabled={busy} className="grid min-w-0 gap-3">
          <label className="grid gap-1">{text("نام نصب، خالی برای پیش‌فرض", "Installed name, blank for default")}
            <input name="name" className="rounded-xl border bg-transparent p-2" maxLength={60} defaultValue={data.name} placeholder={admin ? "Pauru Admin" : "Pauru"} />
          </label>
          <div className="flex items-center gap-3">
            <img className="size-14 rounded-xl" src={`/${target}/icon-192.png?v=${data.revision}`} alt="" />
            <label className="grid min-w-0 gap-1">{text("آیکن جدید", "New icon")} · PNG / JPEG / WebP · 2 MB
              <input className="w-full" name="image" type="file" accept="image/png,image/jpeg,image/webp" />
            </label>
          </div>
          {data.custom && <label><input type="checkbox" name="reset_icon" value="true" /> {text("بازگشت به آیکن پیش‌فرض در صورت انتخاب نکردن تصویر جدید", "Restore default icon if no new file is selected")}</label>}
          <Button type="submit" busy={busy}>{text("ذخیرهٔ تنظیمات نصب", "Save installation settings")}</Button>
        </fieldset>
      </form>
    </Section>
  );
}

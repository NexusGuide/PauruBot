import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { direction, makeT, type Translate } from "@shared/i18n";
import { api, type GateInfo, type JoinChannel, type Me } from "./api";
import { allowThemeMode } from "./telegram";
import en from "./locales/en.json";
import fa from "./locales/fa.json";

const DICTS: Record<string, Record<string, string>> = { fa, en };

/** The shop's accent colour (REF-08): a preset palette, or a free #rrggbb with a readable ink. */
const ACCENTS = new Set(["green", "purple", "orange", "rose", "teal"]);
const HEX = /^#[0-9a-f]{6}$/i;

export function savedPalette(me: Me): string {
  if (!me.shop.allow_palette) return "";
  try {
    const key = localStorage.getItem("pauru.palette." + me.id) ?? "";
    return ACCENTS.has(key) ? key : "";
  } catch {
    return "";
  }
}

export function choosePalette(me: Me, key: string): void {
  if (!me.shop.allow_palette || (key && !ACCENTS.has(key))) return;
  try {
    localStorage.setItem("pauru.palette." + me.id, key);
  } catch {
    // The current session can still display the palette.
  }
  const brand = me.shop.brand;
  applyBrand(key || brand?.accent || null, key ? null : brand?.hex);
}

function inkFor(hex: string): string {
  const red = parseInt(hex.slice(1, 3), 16);
  const green = parseInt(hex.slice(3, 5), 16);
  const blue = parseInt(hex.slice(5, 7), 16);
  return 0.299 * red + 0.587 * green + 0.114 * blue > 150 ? "#0b1220" : "#ffffff";
}

export function applyBrand(accent: string | null, hex?: string | null): void {
  const root = document.documentElement;
  if (hex && HEX.test(hex)) {
    delete root.dataset.accent;
    root.style.setProperty("--accent", hex);
    root.style.setProperty("--accent-ink", inkFor(hex));
    return;
  }
  root.style.removeProperty("--accent");
  root.style.removeProperty("--accent-ink");
  if (accent && ACCENTS.has(accent)) root.dataset.accent = accent;
  else delete root.dataset.accent;
}

interface AppState {
  me: Me | null;
  error: string | null;
  /** Set while the API holds the customer at the join gate; null once they are in (GRW-07). */
  join: { channels: JoinChannel[] } | null;
  /** Set while the API holds the customer at the phone/terms gate (SEC-F11). */
  gate: GateInfo | null;
  locale: string;
  t: Translate;
  reload: () => Promise<void>;
  checkJoin: () => Promise<boolean>;
  /** Ask again what the gate still needs; true once it lets the customer in. */
  checkGate: (next?: GateInfo) => Promise<boolean>;
  setLocale: (locale: string) => Promise<void>;
  setMarketing: (optOut: boolean) => Promise<void>;
  setAlerts: (muted: boolean) => Promise<void>;
  toast: (message: string, tone?: "ok" | "error") => void;
  toastMessage: { text: string; tone: "ok" | "error" } | null;
}

export function choiceKey(profile: Me) {
  return "shop-theme:" + profile.id + ":" + (profile.shop.bot_username ?? profile.shop.title);
}

export function selectedTheme(profile: Me) {
  const options = profile.shop.brand?.choices;
  if (!options?.length) return "";
  try {
    const value = localStorage.getItem(choiceKey(profile));
    return options.find(item => item.name === value)?.name ?? "";
  } catch { return ""; }
}

const Ctx = createContext<AppState | null>(null);

export function AppProvider({ children }: { children: ReactNode }) {
  const [me, setMe] = useState<Me | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [join, setJoin] = useState<{ channels: JoinChannel[] } | null>(null);
  const [gate, setGate] = useState<GateInfo | null>(null);
  const [toastMessage, setToast] = useState<{ text: string; tone: "ok" | "error" } | null>(null);

  const revision = useRef(0);
  const reloadId = useRef(0);

  const reload = useCallback(async () => {
    const initialRevision = revision.current;
    const requestId = ++reloadId.current;
    try {
      const profile = await api.me();
      if (revision.current !== initialRevision || reloadId.current !== requestId) return;
      setMe(profile);
      allowThemeMode(profile.shop.allow_mode !== false);
      const palette = savedPalette(profile);
      const brand = profile.shop.brand;
      const selected = selectedTheme(profile);
      const theme = brand?.choices?.find(item => item.name === selected) ?? brand?.theme;
      const root = document.documentElement;
      if (theme && !palette) {
        applyBrand(null);
        root.dataset.shopTheme = "active";
        root.style.setProperty("--shop-radius", theme.radius + "px");
        root.style.setProperty("--shop-opacity", theme.opacity + "%");
        for (const mode of ["light", "dark"] as const) {
          const palette = theme[mode];
          for (const [key, color] of Object.entries(palette)) root.style.setProperty(`--shop-${mode}-${key}`, color);
          root.style.setProperty(`--shop-${mode}-ink`, inkFor(palette.accent));
        }
      } else {
        delete root.dataset.shopTheme;
        applyBrand(palette || brand?.accent || null, palette ? null : brand?.hex);
      }
      setError(null);
      setJoin(null);
      setGate(null);
    } catch (err) {
      if (revision.current === initialRevision && reloadId.current === requestId) {
        const code = err instanceof Error ? err.message : "error";
        setError(code);
        if (code === "phone_required" || code === "terms_required") {
          // /gate is the one route the phone/terms gate leaves open.
          try {
            setGate(await api.gate());
          } catch {
            setGate({ requirement: code, bot_username: null });
          }
          return;
        }
        if (code !== "join_required") return;
        // The join screen still needs the channel list, and /join is the one ungated route.
        try {
          setJoin({ channels: (await api.join()).channels });
        } catch {
          setJoin({ channels: [] });
        }
      }
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload]);

  const checkJoin = useCallback(async () => {
    const answer = await api.checkJoin();
    if (answer.ok) {
      setJoin(null);
      await reload();
      return true;
    }
    setJoin({ channels: answer.channels });
    return false;
  }, [reload]);

  const checkGate = useCallback(async (next?: GateInfo) => {
    const answer = next ?? (await api.gate());
    if (answer.requirement === null) {
      setGate(null);
      await reload();
      return true;
    }
    setGate(answer);
    return false;
  }, [reload]);

  const locale = me?.locale && DICTS[me.locale] ? me.locale : "fa";
  const t = useMemo(() => makeT(DICTS[locale] ?? fa, fa), [locale]);

  useEffect(() => {
    document.documentElement.lang = locale;
    document.documentElement.dir = direction(locale);
  }, [locale]);

  const setLocale = useCallback(async (next: string) => {
    const confirmed = await api.setLocale(next);
    revision.current += 1;
    setMe(current => current ? { ...current, locale: confirmed.locale } : current);
  }, []);

  const setMarketing = useCallback(async (optOut: boolean) => {
    const preferences = await api.setMarketing(optOut);
    revision.current += 1;
    setMe(current => current ? { ...current, preferences } : current);
  }, []);

  const setAlerts = useCallback(async (muted: boolean) => {
    const confirmed = await api.setAlerts(muted);
    revision.current += 1;
    setMe(current => current ? { ...current, alerts_muted: confirmed.alerts_muted } : current);
  }, []);

  const toastTimer = useRef<number | undefined>(undefined);
  // Each toast gets its own full 2.6s: a new toast extends the timer instead of
  // being cut short by the previous toast's one.
  const toast = useCallback((text: string, tone: "ok" | "error" = "ok") => {
    if (toastTimer.current !== undefined) window.clearTimeout(toastTimer.current);
    setToast({ text, tone });
    toastTimer.current = window.setTimeout(() => {
      toastTimer.current = undefined;
      setToast(null);
    }, 2600);
  }, []);

  const value = useMemo(
    () => ({ me, error, join, gate, locale, t, reload, checkJoin, checkGate, setLocale, setMarketing, setAlerts, toast, toastMessage }),
    [me, error, join, gate, locale, t, reload, checkJoin, checkGate, setLocale, setMarketing, setAlerts, toast, toastMessage],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useApp(): AppState {
  const value = useContext(Ctx);
  if (!value) throw new Error("useApp outside provider");
  return value;
}

/** A payment method's name: the shop's own (as in the bot) where it renamed it, else the app's. */
export function methodName(t: Translate, me: { payment_labels?: Record<string, string> } | null | undefined, method: string): string {
  return me?.payment_labels?.[method] ?? t(`method_${method}`);
}

export function errorText(t: Translate, err: unknown): string {
  const code = err instanceof Error ? err.message : "error";
  const text = t(`err_${code}`);
  return text === `err_${code}` ? t("err_generic") : text;
}

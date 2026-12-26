export type Palette = Record<"bg" | "surface" | "text" | "accent", string>;
export type ShopTheme = { light: Palette; dark: Palette; radius: number; opacity: number };
export type NamedTheme = ShopTheme & { name: string };
export type Library = { themes: NamedTheme[]; active: number };

export function readTheme(input: unknown): NamedTheme | null {
  if (!input || typeof input !== "object") return null;
  const { name, light, dark, radius, opacity } = input as NamedTheme;
  if (typeof name !== "string" || !name.trim() || name.length > 48 ||
      !Number.isInteger(radius) || radius < 0 || radius > 40 ||
      !Number.isInteger(opacity) || opacity < 0 || opacity > 100) return null;
  for (const palette of [light, dark]) {
    if (!palette || Object.keys(palette).length !== 4 ||
      ![palette.bg, palette.surface, palette.text, palette.accent].every(c => typeof c === "string" && /^#[0-9a-f]{6}$/i.test(c))) return null;
  }
  return { name: name.trim(), light, dark, radius, opacity };
}


export function activateWithCopy({ themes, active }: Library, next: number): Library {
  if (!themes[active] || next === active || themes.length >= 20 || !themes[next]) return { themes, active };
  const source = themes[active];
  let n = 1;
  let name: string;
  do { name = Array.from(source.name.trim()).slice(0, 20).join("") + " #" + n++; }
  while (themes.some(item => item.name.trim() === name));
  return { active: next, themes: [...themes, { ...source, name, light: { ...source.light }, dark: { ...source.dark } }] };
}


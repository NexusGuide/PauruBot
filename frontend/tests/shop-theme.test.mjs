import test from "node:test";
import assert from "node:assert/strict";
import { readTheme } from "../src/shared/shopTheme.ts";

const palette = { bg: "#eeeeee", surface: "#ffffff", text: "#121212", accent: "#345abc" };
const theme = { name: "دریا", light: palette, dark: { ...palette, bg: "#222222" }, radius: 0, opacity: 100 };

test("single theme JSON round trip keeps both palettes", () => {
  assert.deepEqual(readTheme(JSON.parse(JSON.stringify(theme))), theme);
});
test("invalid files cannot replace a theme", () => {
  for (const patch of [{ name: " " }, { radius: -1 }, { opacity: 101 }, { dark: null },
    { light: { ...palette, text: "red" } }, { dark: { ...palette, bg: "#123" } }]) {
    assert.equal(readTheme({ ...theme, ...patch }), null);
  }
});

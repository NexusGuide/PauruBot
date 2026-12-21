import assert from "node:assert/strict";
import test from "node:test";
import { screenHarness } from "./helpers/rename-screen.mjs";

test("revoking mode follows Telegram even with a stored preference", () => {
  const dataset = {};
  globalThis.document = { documentElement: { dataset } };
  globalThis.window = { Telegram: { WebApp: { colorScheme: "light" } } };
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: () => "dark" } });
  const api = screenHarness().compile(new URL("../src/app/telegram.ts", import.meta.url), {});
  assert.equal(api.themePref(), "dark");
  api.allowThemeMode(false);
  api.setThemePref("dark");
  assert.equal(api.themePref(), "auto");
  assert.equal(dataset.theme, "light");
  api.allowThemeMode(true);
  assert.equal(dataset.theme, "dark");
});

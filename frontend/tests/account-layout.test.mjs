import assert from "node:assert/strict";
import test from "node:test";
import { nodes, screenHarness, tick } from "./helpers/rename-screen.mjs";

test("account editor moves tickets and saves only the layout with back intact", async () => {
  const h = screenHarness();
  const writes = [];
  const session = { locale: "en", toast() {} };
  const layout = ["orders", "back"].map(id => [{ id, style: "none" }]);
  const { Operations } = h.compile(new URL("../src/admin/screens/Operations.tsx", import.meta.url), {
    "../session": { useSession: () => session },
    "../ui": new Proxy({}, { get: (_, name) => name }),
    "../api": { async call(path, options) {
      if (options) writes.push([path, options.body]);
      return { values: { account_keyboard_layout: layout, wheel_enabled: true }, items: [] };
    } },
  });
  const render = () => h.render(Operations, {});
  render();
  await tick();
  nodes(render(), n => n.key === "ux")[0].props.onClick();
  const editor = () => {
    const node = nodes(render(), n => n.type?.name === "AccountLayout")[0];
    return node.type(node.props);
  };
  nodes(editor(), n => n.props?.children?.[1] === "Tickets")[0].props.onClick();
  nodes(editor(), n => n.props?.["aria-label"] === "Move to row Tickets")[0].props.onChange({target:{value:"0"}});
  nodes(editor(), n => n.props?.["aria-label"] === "Tickets")[0].props.onChange({target:{value:"success"}});
  nodes(render(), n => n.props?.title === "Account and wallet layout")[0].props.actions.props.onClick();
  await tick();
  assert.deepEqual(writes, [["/api/admin/foxima/settings", {values: {
    account_keyboard_layout: [[...layout[0], {id:"tickets", style:"success"}], layout[1]],
  }}]]);
  h.unmount();
});

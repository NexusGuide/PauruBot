import assert from "node:assert/strict";
import test from "node:test";
import { nodes, screenHarness, tick } from "./helpers/rename-screen.mjs";

test("file delivery opt-in is independent from the filename and caption rule", async () => {
  const h = screenHarness();
  const writes = [];
  const session = { locale: "en", toast() {} };
  const { Operations } = h.compile(new URL("../src/admin/screens/Operations.tsx", import.meta.url), {
    "../session": { useSession: () => session },
    "../ui": new Proxy({}, { get: (_, name) => name }),
    "../api": { async call(path, options) {
      if (options) writes.push([path, options.body]);
      return { values: { auto_file_delivery_enabled: false }, items: [], id: 7 };
    } },
  });
  const render = () => h.render(Operations, {});
  render();
  await tick();
  const find = predicate => nodes(render(), predicate)[0].props;
  find(n => n.type === "Toggle").onChange(true);
  const field = find(n => n.props?.label === "Filename without extension");
  field.children("filename").props.onChange({ target: { value: "config.TXT" } });
  await find(n => n.props?.children === "Add File Rule").onClick();
  assert.deepEqual(writes[0], ["/api/admin/foxima/file-rules", {
    target_key: "config", filename_template: "config", extension: "txt", caption_template: "",
  }]);
  find(n => n.props?.title === "Automatic file delivery").actions.props.onClick();
  await tick();
  assert.deepEqual(writes[1], ["/api/admin/foxima/settings", { values: { auto_file_delivery_enabled: true } }]);
  h.unmount();
});

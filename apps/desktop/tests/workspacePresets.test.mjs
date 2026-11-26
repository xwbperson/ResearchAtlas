import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "vite";

let server;
let workspacePresetKey, readPresets, changePreset;
before(async () => {
  server = await createServer({ appType: "custom", optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, watch: null, ws: false } });
  ({ workspacePresetKey, readPresets, changePreset } = await server.ssrLoadModule("/src/WorkspacePresets.tsx"));
});
after(async () => { await server?.close(); });

test("presets reopen by workspace identity and feature", () => {
  const rows = [{ name: "选题比较", value: { filters: { scope: "topic" }, comparison: ["a", "b"] } }];
  const saved = new Map([[workspacePresetKey("original", "evaluation"), JSON.stringify(rows)]]);
  const storage = { getItem: key => saved.get(key) ?? null };
  assert.deepEqual(readPresets(storage, workspacePresetKey("original", "evaluation")), rows);
  assert.deepEqual(readPresets(storage, workspacePresetKey("original", "export")), []);
  assert.deepEqual(readPresets(storage, workspacePresetKey("clone", "evaluation")), []);
  saved.set(workspacePresetKey("original", "evaluation"), '{"name":"损坏的数据"}');
  assert.throws(() => readPresets(storage, workspacePresetKey("original", "evaluation")), /格式无效/);
});

test("a new preset cannot overwrite a matching name and updates can rename explicitly", () => {
  const rows = changePreset([], "  ＡＩ 调研  ", { roots: ["first"] });
  assert.equal(rows[0].name, "ＡＩ 调研");
  assert.throws(() => changePreset(rows, "ai 调研", { roots: ["second"] }), /已存在/);
  const renamed = changePreset(rows, "报告", { roots: ["first", "second"] }, "ＡＩ 调研");
  assert.deepEqual(renamed, [{ name: "报告", value: { roots: ["first", "second"] } }]);
  assert.deepEqual(rows[0].value.roots, ["first"]);
});

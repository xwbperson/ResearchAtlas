import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "vite";

let server;
let treePathLabels;
before(async () => {
  server = await createServer({ appType: "custom", optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, watch: null, ws: false } });
  ({ treePathLabels } = await server.ssrLoadModule("/src/treePaths.ts"));
});
after(async () => { await server?.close(); });

const node = (id, parent, title) => ({depth:0, record:{id, scope_id:parent, fields:{title}}});

test("distinguishes identically named directions and works with unordered input", () => {
  const tree = [node("d2", "b", "同名方向"), node("a", null, "甲领域"),
    node("d1", "a", "同名方向"), node("b", null, "乙领域")];
  const paths = treePathLabels(tree);
  assert.equal(paths.get("d1"), "甲领域 / 同名方向");
  assert.equal(paths.get("d2"), "乙领域 / 同名方向");
});

test("keeps a readable local path if an ancestor is missing", () => {
  const paths = treePathLabels([node("d", "missing", "方向"), node("t", "d", "选题")]);
  assert.equal(paths.get("t"), "方向 / 选题");
});

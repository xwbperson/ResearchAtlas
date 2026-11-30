import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "vite";

let server;
let treePathLabels;
let visibleResearchTree;
before(async () => {
  server = await createServer({ appType: "custom", optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, watch: null, ws: false } });
  ({ treePathLabels, visibleResearchTree } = await server.ssrLoadModule("/src/treePaths.ts"));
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

test("hides descendants of archived and deleted classifications even when they appear first", () => {
  const active = node("active", null, "活动分类");
  const visible = node("visible", "active", "活动方向");
  const archived = node("archived", "active", "已归档分类");
  archived.record.archived_at = "2026-11-30";
  const removed = node("removed", null, "已删除分类");
  removed.record.deleted_at = "2026-11-30";
  const hidden = node("hidden", "archived", "归档方向");
  const hiddenTopic = node("hidden-topic", "hidden", "下属选题");
  const removedChild = node("removed-child", "removed", "下属方向");

  assert.deepEqual(visibleResearchTree([hiddenTopic, removedChild, visible, hidden, archived, removed, active]),
    [visible, active]);
});

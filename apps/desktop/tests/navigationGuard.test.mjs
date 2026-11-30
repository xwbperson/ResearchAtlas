import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "vite";

let server;
let NavigationGuard;

before(async () => {
  server = await createServer({ appType: "custom", optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, watch: null, ws: false } });
  ({ NavigationGuard } = await server.ssrLoadModule("/src/NavigationGuard.ts"));
});

after(async () => { await server?.close(); });

test("closing a nested editor preserves the main editor's navigation check", async () => {
  const guard = new NavigationGuard();
  const calls = [];
  const closeMain = guard.register(async () => { calls.push("main"); return false; });
  const closeDialog = guard.register(async () => { calls.push("dialog"); return true; });
  assert.equal(await guard.check(), false);
  assert.deepEqual(calls, ["dialog", "main"]);

  closeDialog();
  calls.length = 0;
  assert.equal(await guard.check(), false);
  assert.deepEqual(calls, ["main"]);

  closeMain();
  assert.equal(guard.hasEditors, false);
  assert.equal(await guard.check(), true);
});

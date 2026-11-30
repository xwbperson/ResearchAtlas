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
  const closeMain = guard.register({ container: () => null, save: () => {},
    check: async () => { calls.push("main"); return false; } });
  const closeDialog = guard.register({ container: () => null, save: () => {},
    check: async () => { calls.push("dialog"); return true; } });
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

test("save shortcuts use the focused editor within the current dialog", () => {
  const guard = new NavigationGuard();
  const saves = [];
  const editorDialog = {};
  const referenceDialog = {};
  const mainInput = { closest: () => null };
  const dialogInput = { closest: () => editorDialog };
  const dialogToolbar = { closest: () => editorDialog };
  const referenceButton = { closest: () => referenceDialog };
  guard.register({
    container: () => ({ closest: () => null, contains: target => target === mainInput || target === referenceButton }),
    save: () => saves.push("main"), check: async () => true,
  });
  const closeDialog = guard.register({
    container: () => ({ closest: () => editorDialog, contains: target => target === dialogInput }),
    save: () => saves.push("dialog"), check: async () => true,
  });

  guard.saveFocused(mainInput);
  guard.saveFocused(referenceButton);
  guard.saveFocused(dialogInput);
  guard.saveFocused(dialogToolbar);
  closeDialog();
  guard.saveFocused(mainInput);
  assert.deepEqual(saves, ["main", "dialog", "dialog", "main"]);
});

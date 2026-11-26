import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "vite";

let server;
let filterEvaluations;
before(async () => {
  server = await createServer({ appType: "custom", optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, watch: null, ws: false } });
  ({ filterEvaluations } = await server.ssrLoadModule("/src/evaluationFilters.ts"));
});
after(async () => { await server?.close(); });

const node = (id, parent, kind, fields, overrides = {}) => ({
  depth: 0,
  record: { id, kind, fields, scope_id: parent, archived_at: null, deleted_at: null,
    updated_at: "2026-11-20T12:00:00Z", ...overrides },
});
const branch = node("branch", null, "category", { role: "branch", title: "领域" });
const direction = node("direction", "branch", "category", { role: "direction", title: "方向" });
const archived = node("archived", "branch", "category", { role: "direction", title: "归档方向" }, { archived_at: "2026-11-24" });
const topic = (id, parent = "direction", overrides = {}, fields = {}) => node(id, parent, "topic", {
  title: id, keywords: ["边缘 ＡＩ"], research_status: "researching", decision_status: "prioritized", attention: "high", ...fields,
}, overrides);
const score = (id, value, key = "one", verification_status = "verified") => ({
  id, summary: { score: value }, template_key: key, template_title: key, template_version: 1, verification_status,
});
const filters = { scope: "topic", query: "", rating: "all", category: "", status: "", decision: "", attention: "",
  verification: "", template: "", minimum: "", maximum: "", updatedAfter: "", includeArchived: false, order: "title" };
const ids = result => result.rows.map(({ record }) => record.id);

test("combines category, status, keywords, dates and inclusive score bounds", () => {
  const records = [branch, direction, topic("top"), topic("lower"), topic("below"), topic("unverified"),
    topic("old", "direction", {updated_at:"2026-11-09T12:00:00Z"}), topic("other-status", "direction", {}, {decision_status:"candidate"}),
    topic("other-category", "archived"), archived];
  const evaluations = [score("top", 8.000000000000002), score("lower", 6), score("below", 4), score("unverified", 8, "one", "unverified"),
    score("old", 8), score("other-status", 8), score("other-category", 8)];
  const result = filterEvaluations(records, evaluations, { ...filters, query: "边缘 ai", category: "direction", status: "researching",
    decision: "prioritized", attention: "high", verification: "verified", updatedAfter: "2026-11-15", minimum: "6", maximum: "8", order: "score" });
  assert.deepEqual(ids(result), ["top", "lower"]);
  assert.deepEqual(result.rows[0].path, ["领域", "方向"]);
  assert.equal(result.invalidRange, false);
});

test("excludes archived branches, shows missing scores and gates mixed-template rankings", () => {
  const records = [branch, direction, archived, topic("a"), topic("b"), topic("missing"), topic("archived-topic", "archived")];
  const evaluations = [score("a", 4), score("b", 8, "two"), score("archived-topic", 4)];
  const mixed = filterEvaluations(records, evaluations, { ...filters, minimum: "7", order: "score" });
  assert.deepEqual(ids(mixed), ["a", "b", "missing"]);
  assert.equal(mixed.comparable, false);
  assert.deepEqual(ids(filterEvaluations(records, evaluations, { ...filters, template: "two", minimum: "7" })), ["b"]);
  assert.deepEqual(ids(filterEvaluations(records, evaluations.concat(score("missing", null)), { ...filters, rating: "partial" })), ["missing"]);
  assert.deepEqual(ids(filterEvaluations(records, evaluations, { ...filters, rating: "empty" })), ["missing"]);
  assert.deepEqual(ids(filterEvaluations(records, evaluations, { ...filters, includeArchived: true, category: "archived" })), ["archived-topic"]);
  assert.equal(filterEvaluations(records, evaluations, { ...filters, minimum: "9", maximum: "3" }).invalidRange, false);
  assert.equal(filterEvaluations(records, evaluations, { ...filters, template: "one", minimum: "9", maximum: "3" }).invalidRange, true);
});

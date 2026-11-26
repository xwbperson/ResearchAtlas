import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer } from "vite";

let server;
let mapSvg;
let mapEdgePath;
before(async () => {
  server = await createServer({ appType: "custom", optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, watch: null, ws: false } });
  ({ mapSvg, mapEdgePath } = await server.ssrLoadModule("/src/mapImage.ts"));
});
after(async () => { await server?.close(); });

test("exports only positioned nodes, their edges, and the corresponding legend", () => {
  const node = (id, kind, title, fields = {}) => ({ record: { id, kind, fields: { title, ...fields } }, depth: 0 });
  const view = {
    nodes: [node("a", "category", "已选择的方向", { role: "direction" }), node("b", "topic", "候选题 <与> & 比较"),
      node("outside", "resource", "不在画面里的数据集")],
    edges: [{ from: "a", to: "b", note: "合成 <关系>" }, { from: "a", to: "outside", note: "不在画面里的关联" }],
    hidden: 1,
  };
  const layout = { width: 500, height: 94, positions: new Map([["a", {x: 24, y: 20}], ["b", {x: 272, y: 20}]]) };
  const { svg, width, height } = mapSvg(view, layout, "默认图谱 & 范围");
  assert.equal(width, 500);
  assert.ok(height > layout.height);
  assert.match(svg, /2 个节点 · 1 条关系 · 1 个未纳入节点/);
  assert.match(svg, /选题方向/);
  assert.match(svg, /具体选题/);
  assert.match(svg, /候选题 &lt;与&gt; &amp; 比较/);
  assert.match(svg, /合成 &lt;关系&gt;/);
  assert.doesNotMatch(svg, /科研资源|不在画面里|<关系>/);
  assert.match(svg, /<path d="M 208 38 C 240 38 240 38 272 38">/);
});

test("uses the same curve for either endpoint order and routes same-column links", () => {
  const a = {x: 100, y: 20};
  const b = {x: 300, y: 40};
  assert.equal(mapEdgePath(a, b), mapEdgePath(b, a));
  assert.equal(mapEdgePath(a, {x: 100, y: 90}), "M 284 38 C 306 38 306 108 284 108");
});

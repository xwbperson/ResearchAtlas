import { itemType, label, type Item, type ResearchGraph } from "./api";

export const MAP_NODE_WIDTH = 184;
export const MAP_NODE_HEIGHT = 36;
type Point = { x: number; y: number };
type Layout = { width: number; height: number; positions: Map<string, Point> };
type MapView = Pick<ResearchGraph, "nodes" | "edges" | "hidden">;

const COLORS: Readonly<Record<string, string>> = {
  普通分类: "#475569", 选题方向: "#0f766e", 具体选题: "#1d4ed8", 参考文献: "#6d28d9",
  科研资源: "#9a3412", 附件: "#93334e", 调研板块: "#334155",
};

export function mapEdgePath(source: Point, target: Point) {
  const [left, right] = source.x <= target.x ? [source, target] : [target, source];
  const start = left.x + MAP_NODE_WIDTH;
  const end = right.x;
  const middle = Math.max(12, (end - start) / 2);
  const y1 = left.y + MAP_NODE_HEIGHT / 2;
  const y2 = right.y + MAP_NODE_HEIGHT / 2;
  return left.x === right.x
    ? `M ${start} ${y1} C ${start + 22} ${y1} ${start + 22} ${y2} ${start} ${y2}`
    : `M ${start} ${y1} C ${start + middle} ${y1} ${end - middle} ${y2} ${end} ${y2}`;
}

function xml(text: string) {
  return text.replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\uFFFE\uFFFF]/gu, "\uFFFD")
    .replace(/[&<>"']/g, char => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&apos;" })[char] ?? char);
}

function clipped(text: string) {
  const characters = Array.from(text.replace(/\s+/g, " ").trim());
  let length = 0;
  const end = characters.findIndex(char => {
    length += char.codePointAt(0)! <= 0xff ? 0.55 : 1;
    return length > 11;
  });
  return end < 0 ? characters.join("") : characters.slice(0, end).join("") + "…";
}

function hue(record: Item) { return COLORS[itemType(record)] ?? "#475569"; }

export function mapSvg(view: MapView, layout: Layout, title: string) {
  const nodes = view.nodes.flatMap(({ record }) => {
    const position = layout.positions.get(record.id);
    return position ? [{ record, position }] : [];
  });
  const legend = [...new Set(nodes.map(({ record }) => itemType(record)))];
  const visible = new Set(nodes.map(({ record }) => record.id));
  const width = Math.max(280, layout.width);
  const legendsPerRow = Math.max(1, Math.floor((width - 32) / 112));
  const top = 72 + Math.ceil(legend.length / legendsPerRow) * 23;
  const height = layout.height + top;
  const edges = view.edges.flatMap(edge => {
    if (!visible.has(edge.from) || !visible.has(edge.to)) return [];
    const source = layout.positions.get(edge.from);
    const target = layout.positions.get(edge.to);
    if (!source || !target) return [];
    const tooltip = edge.note ? `<title>${xml(edge.note)}</title>` : "";
    return [`<path d="${mapEdgePath(source, target)}">${tooltip}</path>`];
  });
  const legendItems = legend.map((kind, i) => {
    const x = 24 + (i % legendsPerRow) * 112;
    const y = 76 + Math.floor(i / legendsPerRow) * 23;
    return `<circle cx="${x + 5}" cy="${y - 4}" r="5" fill="${COLORS[kind] ?? "#475569"}"/><text x="${x + 16}" y="${y}">${xml(kind)}</text>`;
  });
  const cards = nodes.map(({ record, position: { x, y } }) => {
    const text = label(record);
    return `<g transform="translate(${x} ${y})"><title>${xml(text)}</title>`
      + `<rect width="${MAP_NODE_WIDTH}" height="${MAP_NODE_HEIGHT}" rx="7" fill="#fff" stroke="#cbd5e1"/>`
      + `<circle cx="14" cy="18" r="4" fill="${hue(record)}"/><text x="25" y="23">${xml(clipped(text))}</text></g>`;
  });
  const counts = `${nodes.length} 个节点 · ${edges.length} 条关系` + (view.hidden ? ` · ${view.hidden} 个未纳入节点` : "");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">`
    + `<title>${xml(title)}</title><rect width="100%" height="100%" fill="#f8fafc"/>`
    + `<g font-family="'Microsoft YaHei UI', 'Microsoft YaHei', sans-serif" font-size="14" fill="#152637">`
    + `<text x="24" y="30" font-size="20" font-weight="600">${xml(title)}</text><text x="24" y="55">${counts}</text>`
    + legendItems.join("")
    + `<g transform="translate(0 ${top})"><g fill="none" stroke="#94a3b8" stroke-width="1.5">${edges.join("")}</g>`
    + `${cards.join("")}</g></g></svg>`;
  return { svg, width, height };
}

export async function mapImage(view: MapView, layout: Layout, title: string, format: "svg" | "png") {
  const { svg, width, height } = mapSvg(view, layout, title);
  const source = new Blob([svg], { type: "image/svg+xml;charset=utf-8" });
  if (format === "svg") return source;
  const url = URL.createObjectURL(source);
  try {
    const image = new Image();
    image.src = url;
    await image.decode();
    const factor = Math.min(2, 8192 / width, 8192 / height, Math.sqrt(16_000_000 / (width * height)));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.floor(width * factor));
    canvas.height = Math.max(1, Math.floor(height * factor));
    const context = canvas.getContext("2d");
    if (!context) throw new Error("无法生成科研地图 PNG");
    context.drawImage(image, 0, 0, canvas.width, canvas.height);
    return await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob(blob => blob ? resolve(blob) : reject(new Error("无法编码科研地图 PNG")), "image/png");
    });
  } finally { URL.revokeObjectURL(url); }
}

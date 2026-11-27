import { useEffect, useRef, useState } from "react";
import { errorText, label, request } from "./api";
import type { ComparisonRow, Dimension } from "./Evaluation";

interface ChartProps { items: ComparisonRow[]; dimensions: Dimension[] }

const formatScore = (score: number | null | undefined) => score == null ? "—" : score.toFixed(2);
const seriesColor = (index: number) => `--chart-series-${index % 6 + 1}`;

export function ComparisonBars({items, dimensions}: ChartProps) {
  const [axis, setAxis] = useState("");
  const dimension = dimensions.find(row => row.key === axis);
  return <section aria-label="评分条形图" className="comparison-chart">
    <label>评分指标<select value={axis} onChange={event => setAxis(event.target.value)}>
      <option value="">综合分</option>
      {dimensions.map(row => <option key={row.key} value={row.key}>{row.title}</option>)}
    </select></label>
    {dimension && <p className="muted">原始范围 {dimension.min}–{dimension.max} · {dimension.direction === "lower_better" ? "数值越低越有利" : "数值越高越有利"}</p>}
    <div className="chart-bars">
      {items.map((item, index) => {
        const name = label(item.owner);
        const point = dimension && item.chart_dimensions[dimension.key];
        const normalized = dimension ? (point || null)?.normalized : item.summary?.score;
        return <div className="chart-bar-row" key={item.owner.id}>
          <span className="chart-bar-name">{name}</span>
          {normalized == null ? <span className="chart-bar-empty">{dimension ? "未填写" : item.evaluation ? "未完成评分" : "尚未选择当前评估"}</span>
            : <>
              <div className="chart-bar-track" role="meter" aria-label={`${name} ${dimension?.title ?? "综合分"}`}
                aria-valuemin={0} aria-valuemax={10} aria-valuenow={normalized}>
                <span style={{width:`${normalized * 10}%`, background:`var(${seriesColor(index)})`}}/>
              </div>
              <span className="chart-bar-score">{formatScore(normalized)} / 10{point && ` · 原始分 ${point.raw}`}</span>
            </>}
        </div>;
      })}
    </div>
  </section>;
}

export function ComparisonRadar({items, dimensions}: ChartProps) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [selected, setSelected] = useState(() => new Set(items.filter(item => Object.keys(item.chart_dimensions).length > 0)
    .slice(0, 5).map(item => item.owner.id)));
  useEffect(() => {
    const element = canvas.current;
    if (!element) return;
    const draw = () => drawRadar(element, items, dimensions, selected);
    const observer = new ResizeObserver(draw);
    observer.observe(element);
    const palette = window.matchMedia("(prefers-color-scheme: dark)");
    palette.addEventListener("change", draw);
    draw();
    return () => {observer.disconnect();palette.removeEventListener("change", draw);};
  }, [items, dimensions, selected]);
  if (dimensions.length < 3) return <p className="muted">雷达图需要至少 3 个评分维度。可在条形图中查看此模板的评分。</p>;
  return <section aria-label="评分雷达图" className="comparison-chart">
    <p className="muted">各维度归一到 0–10，向外表示越有利。缺失的维度留空。</p>
    <div className="radar-legend" aria-label="显示的研究对象">
      {items.map((item, index) => <label className="check-field" key={item.owner.id}>
        <input type="checkbox" checked={selected.has(item.owner.id)}
          disabled={!Object.keys(item.chart_dimensions).length}
          onChange={event => {
            const next = new Set(selected);
            if (event.target.checked) next.add(item.owner.id); else next.delete(item.owner.id);
            setSelected(next);
          }}/>
        <span className="radar-swatch" style={{borderColor:`var(${seriesColor(index)})`,
          borderStyle:index < 6 ? "solid" : "dashed"}} aria-hidden="true"/>
        {label(item.owner)}
      </label>)}
    </div>
    {selected.size > 0 ? <canvas ref={canvas} className="radar-canvas" role="img"
      aria-label="归一化评分雷达图，原始分与依据见并列表格"/>
      : <p className="muted">选择有评分的对象后即可显示图形。</p>}
    {dimensions.length > 10 && selected.size > 0 && <ol className="radar-axes">
      {dimensions.map(dimension => <li key={dimension.key}>{dimension.title}</li>)}
    </ol>}
  </section>;
}

function drawRadar(canvas: HTMLCanvasElement, items: ComparisonRow[], dimensions: Dimension[], selected: Set<string>) {
  const {width, height} = canvas.getBoundingClientRect();
  const ctx = canvas.getContext("2d");
  if (!ctx || width === 0 || height === 0) return;
  const dpr = window.devicePixelRatio || 1;
  canvas.width = Math.round(width * dpr);
  canvas.height = Math.round(height * dpr);
  ctx.scale(dpr, dpr);
  const style = getComputedStyle(canvas);
  const color = (property: string) => style.getPropertyValue(property).trim();
  const radius = Math.max(12, Math.min(width / 2 - 94, height / 2 - 29));
  const radians = (index: number) => index * Math.PI * 2 / dimensions.length - Math.PI / 2;
  const point = (index: number, value: number): [number, number] => [
    width / 2 + Math.cos(radians(index)) * radius * value / 10,
    height / 2 + Math.sin(radians(index)) * radius * value / 10,
  ];
  const polygon = (points: [number, number][]) => {
    ctx.beginPath();
    points.forEach(([x, y], index) => { if (index === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y); });
    ctx.closePath();
  };
  ctx.strokeStyle = color("--line");
  ctx.fillStyle = color("--muted");
  ctx.font = `12px ${style.fontFamily}`;
  for (const level of [2, 4, 6, 8, 10]) {
    polygon(dimensions.map((_, index) => point(index, level)));
    ctx.stroke();
    const [x, y] = point(0, level);
    ctx.textAlign = "left";
    ctx.textBaseline = "middle";
    ctx.fillText(String(level), x + 5, y + 2);
  }
  dimensions.forEach((dimension, index) => {
    ctx.beginPath();
    ctx.moveTo(width / 2, height / 2);
    ctx.lineTo(...point(index, 10));
    ctx.stroke();
    const [x, y] = point(index, 11);
    const angle = radians(index);
    ctx.textAlign = Math.abs(Math.cos(angle)) < 0.18 ? "center" : Math.cos(angle) > 0 ? "left" : "right";
    ctx.textBaseline = "middle";
    ctx.fillText(dimensions.length > 10 ? String(index + 1) : dimension.title, x, y, 85);
  });
  items.forEach((item, index) => {
    if (!selected.has(item.owner.id)) return;
    const values = dimensions.map(axis => item.chart_dimensions[axis.key]?.normalized);
    const points = values.map((value, index) => value === undefined ? null : point(index, value));
    const stroke = color(seriesColor(index));
    ctx.strokeStyle = stroke;
    ctx.fillStyle = stroke;
    ctx.lineWidth = 2;
    ctx.setLineDash(index < 6 ? [] : [4 + Math.floor(index / 6) * 2, 4]);
    if (points.every((value): value is [number, number] => value !== null)) {
      polygon(points);
      ctx.globalAlpha = 0.1;
      ctx.fill();
      ctx.globalAlpha = 1;
    }
    points.forEach((start, index) => {
      const end = points[(index + 1) % points.length];
      if (start && end) {ctx.beginPath();ctx.moveTo(...start);ctx.lineTo(...end);ctx.stroke();}
    });
    points.forEach(point => {
      if (point) {ctx.beginPath();ctx.arc(...point, 3, 0, Math.PI * 2);ctx.fill();}
    });
  });
}

interface RankEvent { revision: number; changed_at: string }
interface RankRow {
  owner_id: string; before_score: number | null; current_score: number | null;
  before_rank: number | null; current_rank: number | null;
}
interface RankReport {
  comparable: boolean; cohort_size: number; events: RankEvent[]; baseline: number | null; rows: RankRow[];
}

export function RankChanges({token, ids, items, revision}: {
  token:string; ids:string[]; items:ComparisonRow[]; revision:number;
}) {
  const [report, setReport] = useState<RankReport | null>(null);
  const [baseline, setBaseline] = useState<number | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void request<RankReport>(token, "evaluation rank-changes", {ids, baseline, expect_workspace_revision:revision})
      .then(result => {if (active) setReport(result);})
      .catch(error => {if (active) setError(errorText(error));});
    return () => {active = false;};
  }, [baseline, ids, revision, token]);
  if (error) return <p className="form-error" role="alert">{error}</p>;
  if (!report) return <p className="muted" role="status">正在读取当前评分选择的历史</p>;
  if (!report.comparable) return <p className="muted">需要相同版本的评分模板才能比较排名。</p>;
  if (!report.events.length) return <p className="muted">当前对象暂无可比较的评分选择历史。</p>;
  const loading = baseline !== null && report.baseline !== baseline;
  const names = new Map(items.map(item => [item.owner.id, label(item.owner)]));
  return <section aria-label="当前评分排名变化" className="comparison-chart">
    <label>历史基线<select value={baseline ?? report.baseline ?? ""} onChange={event => setBaseline(Number(event.target.value))}>
      {report.events.map(event => <option key={event.revision} value={event.revision}>
        修订 {event.revision} 前 · {new Date(event.changed_at).toLocaleString()}
      </option>)}
    </select></label>
    <p className="muted">按基线与现在均有完整同模板评分的对象排名。当前修订 {revision}。</p>
    {loading ? <p className="muted" role="status">正在计算所选基线的排名</p> : <>
      {report.cohort_size < 2 ? <p className="muted">双方都有完整同模板评分的对象不足 2 个。</p>
        : <p className="muted">参与排名的对象 · {report.cohort_size} 项</p>}
      <div className="compare-table"><table className="data-table chart-ranks">
        <thead><tr><th scope="col">研究对象</th><th scope="col">基线分数</th><th scope="col">当前分数</th>
          <th scope="col">基线名次</th><th scope="col">当前名次</th><th scope="col">变化</th></tr></thead>
        <tbody>{report.rows.map(row => {
          const delta = row.before_rank === null || row.current_rank === null || report.cohort_size < 2
            ? null : row.before_rank - row.current_rank;
          return <tr key={row.owner_id}><th scope="row">{names.get(row.owner_id)}</th>
            <td>{formatScore(row.before_score)}</td><td>{formatScore(row.current_score)}</td>
            <td>{delta === null ? "—" : row.before_rank}</td><td>{delta === null ? "—" : row.current_rank}</td>
            <td>{delta === null ? "未参与" : delta === 0 ? "持平" : delta > 0 ? `上升 ${delta}` : `下降 ${-delta}`}</td>
          </tr>;
        })}</tbody>
      </table></div>
    </>}
  </section>;
}

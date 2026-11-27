import { useEffect, useState } from "react";
import { Check, Download, GitCompareArrows, Plus, Target } from "lucide-react";
import { errorText, exportResearch, field, label, request, type BatchResult, type Item, type List, type SearchHit, type Template } from "./api";
import { Button, Empty, Modal, Status } from "./components";
import { ComparisonBars, ComparisonRadar, RankChanges } from "./EvaluationCharts";

interface Summary { score: number | null; partial_score: number | null; coverage: number; missing_dimensions: string[] }
export interface Dimension { key: string; title: string; min: number; max: number; weight: number; direction: string; anchors: Record<string,string> }
export interface ComparisonRow {
  owner: Item; evaluation: Item | null; summary: Summary | null; path: string[];
  chart_dimensions: Record<string, {raw: number; normalized: number}>;
  evidence_references: Record<string, string>; sections: {id: string; key: string; excerpt: string}[];
}
interface Comparison { comparable: boolean; workspace_revision: number; items: ComparisonRow[] }
export interface EvaluationOverview { id: string; summary: Summary; template_key: string; template_title: string; template_version: number; verification_status: string }

export function displayScore(summary: Summary | null | undefined) {
  if (summary?.score != null) return summary.score.toFixed(2);
  if (summary?.partial_score != null) return "部分评分 " + summary.partial_score.toFixed(2) + " · " + Math.round(summary.coverage * 100) + "%";
  return "未完成评分";
}

export function EvaluationHistory({ token, owner, epoch, onChanged }: {
  token: string; owner: Item; epoch: number; onChanged: () => void;
}) {
  const [records, setRecords] = useState<{record: Item; summary: Summary}[] | null>(null);
  const [failure, setFailure] = useState("");
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let active = true;
    void request<List<Item>>(token,"evaluation list",{scope_id:owner.id,limit:250})
      .then(page => Promise.all(page.items.map(record =>
        request<Summary>(token,"evaluation score",{id:record.id}).then(summary => ({record,summary})),
      )))
      .then(items => {
        if (active) setRecords(items.sort((left,right) => right.record.updated_at.localeCompare(left.record.updated_at)));
      }).catch(error => { if (active) setFailure(errorText(error)); });
    return () => { active = false; };
  }, [token, owner.id, epoch]);
  async function select(evaluationId: string | null) {
    setBusy(true); setFailure("");
    try {
      const target = await request<Item>(token,"record get",{id:owner.id});
      await request(token,"evaluation set-current",{owner_id:owner.id,expect_revision:target.revision,evaluation_id:evaluationId});
      onChanged();
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(false); }
  }
  const current = records?.find(item => item.record.id === owner.fields.current_evaluation_id);
  return <section>
    <div className="section-title"><h2>评估记录</h2>
      <div className="page-actions">
        {current && <Button onClick={() => void select(null)} disabled={busy}>清空当前选择</Button>}
        <Button icon={Plus} variant="primary" onClick={() => setEditing(true)}>新增评估</Button>
      </div>
    </div>
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {current && <div className="score-highlight"><Target size={19}/><strong>{displayScore(current.summary)}</strong><span>当前评估</span></div>}
    {records?.length ? <div className="record-list">{records.map(({record,summary}) => <div className="score-row" key={record.id}>
      <div><strong>{displayScore(summary)}</strong>
        <p>{field(record,"conclusion","候选评估")}</p>
        <small>{new Date(field(record,"evaluated_at",record.updated_at)).toLocaleString()}</small>
      </div>
      {current?.record.id === record.id ? <Status>当前评估</Status> :
        <Button icon={Check} onClick={() => void select(record.id)} disabled={busy}>设为当前</Button>}
    </div>)}</div> : <Empty icon={Target} title={records ? "还没有评分记录" : "正在读取评估记录"}/>}
    {editing && <NewEvaluation token={token} owner={owner} onClose={() => setEditing(false)}
      onSaved={() => {setEditing(false); onChanged();}}/>}
  </section>;
}

function dimensionsOf(value: unknown): Dimension[] {
  if (!value || typeof value !== "object" || !("dimensions" in value) || !Array.isArray(value.dimensions)) return [];
  return value.dimensions.filter((entry): entry is Dimension =>
    entry && typeof entry === "object" && typeof entry.key === "string" && typeof entry.title === "string"
      && typeof entry.min === "number" && typeof entry.max === "number",
  );
}

function NewEvaluation({token,owner,onClose,onSaved}: {token:string;owner:Item;onClose:()=>void;onSaved:()=>void}) {
  const [templates,setTemplates] = useState<Template[]>([]);
  const [templateKey,setTemplateKey] = useState("");
  const [scores,setScores] = useState<Record<string,{value?: string; reason?: string}>>({});
  const [conclusion,setConclusion] = useState("");
  const [verification, setVerification] = useState("unverified");
  const [researchDate, setResearchDate] = useState(field(owner, "research_as_of"));
  const [evidenceQuery, setEvidenceQuery] = useState("");
  const [evidenceMatches, setEvidenceMatches] = useState<Item[]>([]);
  const [evidence, setEvidence] = useState<Record<string, Item[]>>({});
  const [failure,setFailure] = useState("");
  const [busy,setBusy] = useState(false);
  const role = field(owner,"role",owner.kind);
  useEffect(() => {
    let active = true;
    void request<Template[]>(token,"template list").then(list => {
      if (!active) return;
      const options = list.filter(template => template.kind === "score" && template.applicable_to.includes(role));
      setTemplates(options); setTemplateKey(options[0] ? options[0].id + "/" + options[0].version : "");
    }).catch(error => {if (active) setFailure(errorText(error));});
    return () => {active = false;};
  }, [role,token]);
  useEffect(() => {
    let current = true;
    const query = evidenceQuery.trim();
    setEvidenceMatches([]);
    if (!query) return;
    const debounce = window.setTimeout(() => {
      void request<List<SearchHit>>(token, "search query", {query, kind: "reference", limit: 30})
        .then(page => { if (current) setEvidenceMatches(page.items.map(hit => hit.record)); })
        .catch(error => { if (current) setFailure(errorText(error)); });
    }, 200);
    return () => { current = false; window.clearTimeout(debounce); };
  }, [evidenceQuery, token]);
  const template = templates.find(template => template.id + "/" + template.version === templateKey);
  const dimensions = dimensionsOf(template?.definition);
  async function save() {
    if (!template) return;
    setBusy(true); setFailure("");
    try {
      const result = await request<BatchResult>(token,"evaluation add",{fields:{
        owner_id:owner.id,owner_type:owner.kind,owner_role_at_evaluation:role,
        template_id:template.id,template_version:template.version,
        template_snapshot:{template_id:template.id,title:template.title,version:template.version,dimensions:template.definition.dimensions},
        scores:dimensions.map(dimension => ({
          dimension_key:dimension.key,value:scores[dimension.key]?.value ? Number(scores[dimension.key]?.value) : null,
          reason:scores[dimension.key]?.reason || null,evidence_reference_ids:(evidence[dimension.key] ?? []).map(reference => reference.id),
        })),
        conclusion:conclusion.trim() || null,evaluated_at:new Date().toISOString(),evaluator:"manual",
        verification_status:verification,research_as_of:researchDate || null,
      }});
      if (result.data.results.length) onSaved();
    } catch (error) {setFailure(errorText(error));} finally {setBusy(false);}
  }
  return <Modal title="新增评估" wide onClose={onClose}>
    <form onSubmit={event => {event.preventDefault(); void save();}}>
      <label>评分模板<select value={templateKey} onChange={event => {setTemplateKey(event.target.value);setScores({});setEvidence({});}}>
        {templates.map(item => <option key={item.id + "/" + item.version} value={item.id + "/" + item.version}>{item.title} · v{item.version}</option>)}
      </select></label>
      <div className="form-columns">
        <label>评估核验<select value={verification} onChange={event => setVerification(event.target.value)}>
          <option value="unverified">未核验</option><option value="partially_verified">部分核验</option><option value="verified">已核验</option>
        </select></label>
        <label>调研日期<input type="date" value={researchDate} onChange={event => setResearchDate(event.target.value)}/></label>
      </div>
      <label>搜索作为评分依据的文献<input value={evidenceQuery} onChange={event => setEvidenceQuery(event.target.value)} placeholder="文献标题、关键词或 DOI"/></label>
      <div className="score-fields">{dimensions.map(dimension =>
        <div key={dimension.key} className="score-input-row">
          <label>{dimension.title}<small>{dimension.min}–{dimension.max} · 权重 {dimension.weight}
            {dimension.direction === "lower_better" ? " · 越低越好" : ""}</small>
            <input type="number" min={dimension.min} max={dimension.max} step="any" value={scores[dimension.key]?.value ?? ""}
              placeholder="未评分" onChange={event => setScores(current => ({
                ...current,[dimension.key]:{...current[dimension.key],value:event.target.value},
              }))}/>
          </label>
          <label>评分依据<input value={scores[dimension.key]?.reason ?? ""} onChange={event => setScores(current => ({
            ...current,[dimension.key]:{...current[dimension.key],reason:event.target.value},
          }))}/></label>
          {(evidenceMatches.length > 0 || (evidence[dimension.key]?.length ?? 0) > 0) && <div className="score-evidence">
            {evidenceMatches.length > 0 && <label>文献依据<select value="" onChange={event => {
              const reference = evidenceMatches.find(item => item.id === event.target.value);
              if (reference) setEvidence(current => ({...current, [dimension.key]: [...(current[dimension.key] ?? []), reference]}));
            }}><option value="">添加文献</option>{evidenceMatches.filter(item => !evidence[dimension.key]?.some(selected => selected.id === item.id))
              .map(item => <option key={item.id} value={item.id}>{label(item)}</option>)}</select></label>}
            {(evidence[dimension.key] ?? []).map(item => <Button key={item.id}
              onClick={() => setEvidence(current => ({...current, [dimension.key]: (current[dimension.key] ?? []).filter(reference => reference.id !== item.id)}))}>移除 {label(item)}</Button>)}
          </div>}
        </div>)}</div>
      <label>综合结论<textarea value={conclusion} rows={3} onChange={event => setConclusion(event.target.value)}/></label>
      {failure && <p role="alert" className="form-error">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose}>取消</Button>
        <Button variant="primary" type="submit" disabled={busy || !template}>保存候选评估</Button></div>
    </form>
  </Modal>;
}

export function ComparisonDialog({token,ids,onSelect,onClose}: {token:string;ids:string[];onSelect:(record:Item)=>void;onClose:()=>void}) {
  const [comparison,setComparison] = useState<Comparison | null>(null);
  const [failure,setFailure] = useState("");
  const [exporting, setExporting] = useState(false);
  const [notice, setNotice] = useState("");
  const [view,setView] = useState<"details" | "bars" | "radar" | "ranks">("details");
  useEffect(() => {
    let active = true;
    void request<Comparison>(token,"evaluation compare",{ids}).then(result => {if (active) setComparison(result);})
      .catch(error => {if (active) setFailure(errorText(error));});
    return () => {active = false;};
  }, [ids,token]);
  const dimensionTitles = new Map(comparison?.items.flatMap(item =>
    dimensionsOf(item.evaluation?.fields.template_snapshot).map(dimension => [dimension.key,dimension.title] as const),
  ));
  const dimensions = dimensionsOf(comparison?.items.find(item => item.evaluation)?.evaluation?.fields.template_snapshot);
  function dimensionScore(item: ComparisonRow, key: string) {
    const values = item.evaluation?.fields.scores;
    const score = Array.isArray(values) ? values.find(value => value?.dimension_key === key) : undefined;
    const evidence = Array.isArray(score?.evidence_reference_ids) ? score.evidence_reference_ids.flatMap((id: unknown) =>
      typeof id === "string" && item.evidence_references[id] ? [item.evidence_references[id]] : []) : [];
    return <>{typeof score?.value === "number" ? score.value : "—"}
      {typeof score?.reason === "string" && score.reason && <small>{score.reason}</small>}
      {!!evidence.length && <small>依据 · {evidence.join("、")}</small>}</>;
  }
  async function saveReport(format: "markdown" | "csv") {
    setExporting(true); setFailure(""); setNotice("");
    try {
      const result = await exportResearch(token, format, { roots: ids, title: "科研评估比较", descendants: false, sections: false,
        references: true, resources: false, attachments: false, asset_bytes: false, prompts: false, evaluation_details: true }, null);
      if (result) setNotice("已保存到 " + result.path);
    } catch (error) { setFailure(errorText(error)); }
    finally { setExporting(false); }
  }
  return <Modal title="并列比较当前评估" wide onClose={onClose}>
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {comparison ? <>
      {!comparison.comparable && <p className="inline-alert">评分模板版本不同。采用同一版本重新评分后可查看综合分、图表和排名变化。</p>}
      <div className="segmented comparison-views" role="group" aria-label="比较视图">
        {([["details","并列表格"],["bars","条形图"],["radar","雷达图"],["ranks","排名变化"]] as const).map(([key,title]) =>
          <button key={key} type="button" aria-pressed={view === key} onClick={() => setView(key)}>{title}</button>)}
      </div>
      {view === "details" && <div className="compare-table evaluation-comparison"><table className="data-table">
        <thead><tr><th scope="col">评估维度</th>{comparison.items.map(item => <th key={item.owner.id} scope="col">
          <button type="button" onClick={() => onSelect(item.owner)}>{label(item.owner)}</button></th>)}</tr></thead>
        <tbody>
          <tr><th scope="row">简介</th>{comparison.items.map(item => <td key={item.owner.id}>{field(item.owner,"summary","—")}</td>)}</tr>
          <tr><th scope="row">分类</th>{comparison.items.map(item => <td key={item.owner.id}>{item.path.slice(0, -1).join(" / ") || "根目录"}</td>)}</tr>
          {(comparison.comparable || !dimensionTitles.size) && <tr><th scope="row">综合分</th>{comparison.items.map(item => <td key={item.owner.id}>{displayScore(item.summary)}</td>)}</tr>}
          {comparison.comparable ? Array.from(dimensionTitles).map(([key,title]) => <tr key={key}><th scope="row">{title}</th>
            {comparison.items.map(item => <td key={item.owner.id}>{dimensionScore(item, key)}</td>)}</tr>) :
            <tr><th scope="row">各自模板的维度</th>{comparison.items.map(item => {
              const snapshot = item.evaluation?.fields.template_snapshot;
              const dimensions = dimensionsOf(snapshot);
              return <td key={item.owner.id}>{dimensions.length ? <ul>{dimensions.map(dimension => <li key={dimension.key}>
                <strong>{dimension.title}（{dimension.min}–{dimension.max}）</strong> {dimensionScore(item, dimension.key)}</li>)}</ul> : "—"}</td>;
            })}</tr>}
          {([["研究条件", ["requirements", "feasibility"]], ["研究缺口", ["gaps"]], ["风险", ["risks"]]] as const).map(([title, keys]) =>
            <tr key={title}><th scope="row">{title}</th>{comparison.items.map(item => <td key={item.owner.id} className="comparison-excerpt">
              {item.sections.find(section => keys.some(key => key === section.key))?.excerpt ?? "—"}</td>)}</tr>)}
          <tr><th scope="row">调研日期</th>{comparison.items.map(item => <td key={item.owner.id}>
            {(item.evaluation && field(item.evaluation, "research_as_of")) || field(item.owner, "research_as_of", "—")}</td>)}</tr>
          <tr><th scope="row">综合结论</th>{comparison.items.map(item => <td key={item.owner.id}>{item.evaluation ? field(item.evaluation,"conclusion","—") : "—"}</td>)}</tr>
        </tbody>
      </table></div>}
      {comparison.comparable && <>
        {view === "bars" && <ComparisonBars items={comparison.items} dimensions={dimensions}/>}
        {view === "radar" && <ComparisonRadar items={comparison.items} dimensions={dimensions}/>}
        {view === "ranks" && <RankChanges token={token} ids={ids} items={comparison.items} revision={comparison.workspace_revision}/>}
      </>}
    </> : !failure && <Empty icon={GitCompareArrows} title="正在读取评分和模板"/>}
    {notice && <p className="muted" role="status">{notice}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={exporting}>关闭</Button>
      <Button icon={Download} disabled={!comparison || exporting} onClick={() => void saveReport("markdown")}>导出 Markdown</Button>
      <Button icon={Download} disabled={!comparison || exporting} onClick={() => void saveReport("csv")}>导出 CSV</Button></div>
  </Modal>;
}

import { useEffect, useState } from "react";
import { Check, Download, GitCompareArrows, Plus, Target } from "lucide-react";
import { errorText, exportResearch, field, label, request, type BatchResult, type Item, type List, type Template } from "./api";
import { Button, Empty, Modal, Status } from "./components";

interface Summary { score: number | null; partial_score: number | null; coverage: number; missing_dimensions: string[] }
interface Dimension { key: string; title: string; min: number; max: number; weight: number; direction: string; anchors: Record<string,string> }
interface ComparisonRow { owner: Item; evaluation: Item | null; summary: Summary | null }
interface Comparison { comparable: boolean; items: ComparisonRow[] }
export interface EvaluationOverview { id: string; summary: Summary; template_key: string; template_title: string; template_version: number }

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
          reason:scores[dimension.key]?.reason || null,evidence_reference_ids:[],
        })),
        conclusion:conclusion.trim() || null,evaluated_at:new Date().toISOString(),evaluator:"manual",
      }});
      if (result.data.results.length) onSaved();
    } catch (error) {setFailure(errorText(error));} finally {setBusy(false);}
  }
  return <Modal title="新增评估" wide onClose={onClose}>
    <form onSubmit={event => {event.preventDefault(); void save();}}>
      <label>评分模板<select value={templateKey} onChange={event => {setTemplateKey(event.target.value);setScores({});}}>
        {templates.map(item => <option key={item.id + "/" + item.version} value={item.id + "/" + item.version}>{item.title} · v{item.version}</option>)}
      </select></label>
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
        </div>)}</div>
      <label>综合结论<textarea value={conclusion} rows={3} onChange={event => setConclusion(event.target.value)}/></label>
      {failure && <p role="alert" className="form-error">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose}>取消</Button>
        <Button variant="primary" type="submit" disabled={busy || !template}>保存候选评估</Button></div>
    </form>
  </Modal>;
}

export function ComparisonDialog({token,ids,onClose}: {token:string;ids:string[];onClose:()=>void}) {
  const [comparison,setComparison] = useState<Comparison | null>(null);
  const [failure,setFailure] = useState("");
  const [exporting, setExporting] = useState(false);
  const [notice, setNotice] = useState("");
  useEffect(() => {
    let active = true;
    void request<Comparison>(token,"evaluation compare",{ids}).then(result => {if (active) setComparison(result);})
      .catch(error => {if (active) setFailure(errorText(error));});
    return () => {active = false;};
  }, [ids,token]);
  const dimensionTitles = new Map(comparison?.items.flatMap(item =>
    dimensionsOf(item.evaluation?.fields.template_snapshot).map(dimension => [dimension.key,dimension.title] as const),
  ));
  async function saveReport(format: "markdown" | "csv") {
    setExporting(true); setFailure(""); setNotice("");
    try {
      const result = await exportResearch(token, format, { roots: ids, title: "科研评估比较", descendants: false, sections: false,
        references: false, resources: false, attachments: false, asset_bytes: false, prompts: false }, null);
      if (result) setNotice("已保存到 " + result.path);
    } catch (error) { setFailure(errorText(error)); }
    finally { setExporting(false); }
  }
  return <Modal title="并列比较当前评估" wide onClose={onClose}>
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {comparison ? <>
      {!comparison.comparable && <p className="inline-alert">评分模板版本不同。采用同一模板重新评分后即可比较综合分。</p>}
      <div className="compare-table"><table className="data-table">
        <thead><tr><th>评估维度</th>{comparison.items.map(item => <th key={item.owner.id}>{label(item.owner)}</th>)}</tr></thead>
        <tbody>
          {(comparison.comparable || !dimensionTitles.size) && <tr><th>综合分</th>{comparison.items.map(item => <td key={item.owner.id}>{displayScore(item.summary)}</td>)}</tr>}
          {Array.from(dimensionTitles).map(([key,title]) => <tr key={key}><th>{title}</th>{comparison.items.map(item => {
            const values = item.evaluation?.fields.scores;
            const score = Array.isArray(values) ? values.find(value => value?.dimension_key === key) : undefined;
            return <td key={item.owner.id}>{typeof score?.value === "number" ? score.value : "—"}
              {typeof score?.reason === "string" && score.reason && <small>{score.reason}</small>}</td>;
          })}</tr>)}
          <tr><th>综合结论</th>{comparison.items.map(item => <td key={item.owner.id}>{item.evaluation ? field(item.evaluation,"conclusion","—") : "—"}</td>)}</tr>
        </tbody>
      </table></div>
    </> : !failure && <Empty icon={GitCompareArrows} title="正在读取评分和模板"/>}
    {notice && <p className="muted" role="status">{notice}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={exporting}>关闭</Button>
      <Button icon={Download} disabled={!comparison || exporting} onClick={() => void saveReport("markdown")}>导出 Markdown</Button>
      <Button icon={Download} disabled={!comparison || exporting} onClick={() => void saveReport("csv")}>导出 CSV</Button></div>
  </Modal>;
}

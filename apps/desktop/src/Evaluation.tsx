import { lazy, Suspense, useEffect, useMemo, useState } from "react";
import { BookOpen, Check, Copy, Download, GitCompareArrows, Plus, Settings2, Target } from "lucide-react";
import { errorText, exportResearch, field, label, request, words, type BatchResult, type Item, type List, type Template, type TreeEntry } from "./api";
import { Button, Empty, Modal, Status } from "./components";
import { ComparisonBars, ComparisonRadar, RankChanges } from "./EvaluationCharts";
import { EditTemplateVersion, TemplateVersionDetails } from "./TemplateTools";
import { treePathLabels } from "./treePaths";

const MarkdownView = lazy(() => import("./Editor").then(module => ({default:module.MarkdownView})));

interface Summary { score: number | null; partial_score: number | null; coverage: number; missing_dimensions: string[] }
export interface Dimension { key: string; title: string; min: number; max: number; weight: number; direction: string; anchors: Record<string,string> }
export interface ComparisonRow {
  owner: Item; evaluation: Item | null; summary: Summary | null; path: string[];
  chart_dimensions: Record<string, {raw: number; normalized: number}>;
  evidence_references: Record<string, string>; sections: {id: string; key: string; excerpt: string}[];
}
interface Comparison { comparable: boolean; workspace_revision: number; items: ComparisonRow[] }
export interface EvaluationOverview { id: string; summary: Summary; template_key: string; template_title: string; template_version: number; verification_status: string }
interface HistoryRow {record:Item; summary:Summary}
interface HistoryPage extends List<HistoryRow> {current:HistoryRow|null}
interface EvaluationDetail extends HistoryRow {evidence_references:Record<string,string>}
interface DimensionScore {dimension_key:string; value:number|null; reason?:string|null; evidence_reference_ids?:string[]}
interface DimensionDraft {value?:string; reason?:string; evidence?:EvidenceChoice[]}
const verificationNames:Record<string,string>={unverified:"待核验",partially_verified:"部分核验",verified:"已核验"};

function scoresOf(record:Item|null|undefined):DimensionScore[] {
  const scores=record?.fields.scores;
  return Array.isArray(scores)?scores.filter((score):score is DimensionScore=>
    score&&typeof score==="object"&&typeof score.dimension_key==="string"):[];
}

function snapshotOf(record:Item|null|undefined) {
  const snapshot=record?.fields.template_snapshot;
  return snapshot&&typeof snapshot==="object"&&!Array.isArray(snapshot)?snapshot as Record<string,unknown>:null;
}

function templateLabel(record:Item) {
  const snapshot=snapshotOf(record);
  return snapshot?`${String(snapshot.title)} · v${String(snapshot.version)}`:"模板快照";
}

function assessmentDate(record:Item) {
  return new Date(field(record,"evaluated_at",record.created_at)).toLocaleString();
}

async function readEvaluationObject(token:string,id:string,kind:"reference"|"section"){
  const record=await request<Item>(token,"record get",{id});
  if(record.kind!==kind||record.deleted_at)throw new Error("关联的文献或板块当前不可用。");
  return record;
}

export function displayScore(summary: Summary | null | undefined) {
  if (summary?.score != null) return summary.score.toFixed(2);
  if (summary?.partial_score != null) return "部分评分 " + summary.partial_score.toFixed(2) + " · " + Math.round(summary.coverage * 100) + "%";
  return "未完成评分";
}

export function EvaluationHistory({ token, owner, epoch, onChanged, onOpen, onCompare }: {
  token: string; owner: Item; epoch: number; onChanged: () => void; onOpen: (item:Item)=>void; onCompare: ()=>void;
}) {
  const [page, setPage] = useState<HistoryPage | null>(null);
  const [pages,setPages]=useState<(string|null)[]>([null]);
  const [failure, setFailure] = useState("");
  const [mutationError, setMutationError] = useState("");
  const [retry,setRetry]=useState(0);
  const [editing, setEditing] = useState<"new"|EvaluationDetail|null>(null);
  const [details,setDetails]=useState<string|null>(null);
  const [templates,setTemplates]=useState(false);
  const [busy, setBusy] = useState(false);
  const cursor=pages.at(-1)??null;
  const role=field(owner,"role",owner.kind);
  const canAssess=role==="direction"||role==="topic";
  useEffect(() => {
    let active = true;
    setFailure("");
    void request<HistoryPage>(token,"evaluation history",{owner_id:owner.id,cursor,limit:25})
      .then(result=>{if(active)setPage(result);}).catch(error=>{if(active)setFailure(errorText(error));});
    return () => { active = false; };
  }, [token, owner.id, epoch, cursor, retry]);
  async function select(evaluationId: string | null) {
    if(busy)return;
    setBusy(true); setMutationError("");
    try {
      const target = await request<Item>(token,"record get",{id:owner.id});
      await request(token,"evaluation set-current",{owner_id:owner.id,expect_revision:target.revision,evaluation_id:evaluationId});
      onChanged();
    } catch (error) { setMutationError(errorText(error)); } finally { setBusy(false); }
  }
  function changePage(next:(string|null)[]){
    setPage(null);setPages(next);
  }
  const current = page?.current;
  return <section>
    <div className="section-title"><h2>{canAssess?"评估记录":"历史评估"}</h2>
      {canAssess&&<div className="page-actions">
        {current && <Button onClick={() => void select(null)} disabled={busy}>清空当前选择</Button>}
        <Button icon={GitCompareArrows} onClick={onCompare}>比较此对象</Button>
        <Button icon={Settings2} onClick={()=>setTemplates(true)}>评分模板</Button>
        <Button icon={Plus} variant="primary" onClick={() => setEditing("new")}>新增评估</Button>
      </div>}
    </div>
    {failure && <div className="inline-alert" role="alert"><p>{failure}</p><Button onClick={()=>{changePage([null]);setRetry(count=>count+1);}}>重试读取</Button></div>}
    {mutationError&&<p className="form-error" role="alert">{mutationError}</p>}
    {current && <div className="score-highlight"><Target size={19}/><strong>{displayScore(current.summary)}</strong>
      <span>当前评估 · {templateLabel(current.record)}</span>
      <Button onClick={()=>setDetails(current.record.id)}>查看当前评估</Button>
    </div>}
    {canAssess&&page&&!current&&<p className="muted">尚未选择当前评估</p>}
    {page?.items.length ? <div className="record-list">{page.items.map(({record,summary}) => <div className="score-row" key={record.id}>
      <div><strong>{displayScore(summary)}</strong>
        <p>{field(record,"conclusion")||"未填写综合结论"}</p>
        <small>{assessmentDate(record)} · {templateLabel(record)} · {verificationNames[field(record,"verification_status")]??"待核验"}</small>
      </div>
      <div className="page-actions"><Button onClick={()=>setDetails(record.id)}>查看依据</Button>
        {current?.record.id === record.id ? <Status>当前评估</Status> :
          canAssess&&<Button icon={Check} onClick={() => void select(record.id)} disabled={busy}>设为当前</Button>}</div>
    </div>)}</div> : !failure&&<Empty icon={Target} title={page ? cursor?"此页没有评估记录":"还没有评分记录" : "正在读取评估记录"}/>}
    {page&&(pages.length>1||page.next_cursor)&&<div className="evaluation-controls">
      <Button disabled={pages.length===1} onClick={()=>changePage(pages.slice(0,-1))}>上一页</Button>
      <Button disabled={!page.next_cursor} onClick={()=>changePage([...pages,page.next_cursor])}>下一页</Button>
    </div>}
    {details&&<EvaluationRecord token={token} id={details} isCurrent={details===current?.record.id}
      onClose={()=>setDetails(null)} onOpen={item=>{setDetails(null);onOpen(item);}} onChanged={onChanged}
      onRepeat={canAssess?record=>{setDetails(null);setEditing(record);}:undefined}/>}
    {editing && <NewEvaluation token={token} owner={owner} source={editing==="new"?undefined:editing} onClose={() => setEditing(null)}
      onSaved={() => {setEditing(null);changePage([null]);onChanged();}}/>}
    {templates&&<ScoringTemplates token={token} role={role} onClose={()=>setTemplates(false)} onChanged={onChanged}/>}
  </section>;
}

function dimensionsOf(value: unknown): Dimension[] {
  if (!value || typeof value !== "object" || !("dimensions" in value) || !Array.isArray(value.dimensions)) return [];
  return value.dimensions.filter((entry): entry is Dimension =>
    entry && typeof entry === "object" && typeof entry.key === "string" && typeof entry.title === "string"
      && typeof entry.min === "number" && typeof entry.max === "number",
  );
}

function EvaluationRecord({token,id,isCurrent,onClose,onOpen,onChanged,onRepeat}:{
  token:string;id:string;isCurrent:boolean;onClose:()=>void;onOpen:(item:Item)=>void;onChanged:()=>void;
  onRepeat?:(record:EvaluationDetail)=>void;
}){
  const [data,setData]=useState<EvaluationDetail|null>(null);
  const [failure,setFailure]=useState("");
  const [attempt,setAttempt]=useState(0);
  useEffect(()=>{
    let active=true;setFailure("");
    void request<EvaluationDetail>(token,"evaluation detail",{id})
      .then(row=>{if(active)setData(row);}).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[token,id,attempt]);
  async function openReference(referenceId:string){
    setFailure("");
    try{
      onOpen(await readEvaluationObject(token,referenceId,"reference"));
    }catch(error){setFailure(errorText(error));}
  }
  const scores=new Map(scoresOf(data?.record).map(score=>[score.dimension_key,score]));
  const snapshot=snapshotOf(data?.record);
  const dimensions=dimensionsOf(snapshot);
  return <Modal title="评分及依据" wide onClose={onClose}>
    {failure&&<div className="inline-alert" role="alert"><p>{failure}</p>
      {!data&&<Button onClick={()=>setAttempt(value=>value+1)}>重新读取</Button>}</div>}
    {!data&&!failure&&<p className="muted" role="status">正在读取评估快照</p>}
    {data&&<>
      <div className="score-highlight"><Target size={19}/><strong>{displayScore(data.summary)}</strong>
        <span>{isCurrent?"当前评估":"历史评估"} · {templateLabel(data.record)}</span></div>
      <dl className="metadata-grid">
        <div><dt>评估时间</dt><dd>{assessmentDate(data.record)}</dd></div>
        <div><dt>调研截止日期</dt><dd>{field(data.record,"research_as_of")||"未填写"}</dd></div>
        <div><dt>核验</dt><dd>{verificationNames[field(data.record,"verification_status")]??"待核验"}</dd></div>
        <div><dt>评估者</dt><dd>{field(data.record,"evaluator")==="manual"?"手动":field(data.record,"evaluator")||"未填写"}</dd></div>
        <div><dt>本地评分模板</dt><dd>{data.record.fields.template_version?"v"+String(data.record.fields.template_version):"未绑定"}</dd></div>
        <div><dt>评分覆盖率</dt><dd>{Math.round(data.summary.coverage*100)}%</dd></div>
      </dl>
      {field(data.record,"source_note")&&<p className="quiet-note">{field(data.record,"source_note")}</p>}
      <div className="compare-table"><table className="data-table">
        <thead><tr><th scope="col">维度</th><th scope="col">原始值</th><th scope="col">量程与权重</th><th scope="col">依据及证据</th></tr></thead>
        <tbody>{dimensions.map(dimension=>{
          const score=scores.get(dimension.key);
          return <tr key={dimension.key}><th scope="row">{dimension.title}</th><td>{score?.value??"未评分"}</td>
            <td>{dimension.min}–{dimension.max}<small>{dimension.direction==="lower_better"?"越低越好":"越高越好"} · 权重 {dimension.weight}</small>
              {Object.keys(dimension.anchors).length>0&&<details><summary>评分锚点</summary>
                <ul>{Object.entries(dimension.anchors).map(([key,value])=><li key={key}>{key} · {value}</li>)}</ul></details>}</td>
            <td>{score?.reason&&<Suspense fallback={<small>{score.reason}</small>}>
              <MarkdownView text={score.reason} token={token} onChanged={onChanged}/>
            </Suspense>}
              {score?.evidence_reference_ids?.map(id=>data.evidence_references[id]
                ? <Button key={id} onClick={()=>void openReference(id)}>{data.evidence_references[id]}</Button>
                : <small key={id}>文献不可用 · {id}</small>)}
              {!score?.reason&&!score?.evidence_reference_ids?.length&&"未填写"}</td></tr>;
        })}</tbody>
      </table></div>
      {field(data.record,"conclusion")&&<section><h3>综合结论</h3>
        <Suspense fallback={<p>{field(data.record,"conclusion")}</p>}><MarkdownView text={field(data.record,"conclusion")}
          token={token} onChanged={onChanged}/></Suspense></section>}
    </>}
    <div className="modal-actions"><Button onClick={onClose}>关闭</Button>
      {data&&onRepeat&&<Button icon={Copy} onClick={()=>onRepeat(data)}>基于此记录新增候选</Button>}</div>
  </Modal>;
}

function ScoringTemplates({token,role,onClose,onChanged}:{token:string;role:string;onClose:()=>void;onChanged:()=>void}){
  const [templates,setTemplates]=useState<Template[]|null>(null);
  const [source,setSource]=useState<Template|null>(null);
  const [details,setDetails]=useState<Template|null>(null);
  const [failure,setFailure]=useState("");
  const [attempt,setAttempt]=useState(0);
  useEffect(()=>{
    let active=true;setFailure("");
    void request<Template[]>(token,"template list").then(rows=>{
      if(active)setTemplates(rows.filter(template=>template.kind==="score"&&template.applicable_to.includes(role)));
    }).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[token,role,attempt]);
  return <Modal title="评分模板" wide onClose={onClose}>
    {!templates&&!failure&&<p className="muted" role="status">正在读取评分模板</p>}
    {templates?.length===0&&<Empty icon={Target} title="没有适用于此对象的评分模板"/>}
    {failure&&<div className="inline-alert" role="alert"><p>{failure}</p><Button onClick={()=>setAttempt(value=>value+1)}>重试</Button></div>}
    {templates?.map(template=><div className="record-row static" key={template.id+"/"+template.version}>
      <span>{template.title} · v{template.version}</span>
      <Button onClick={()=>setDetails(template)}>查看与导出</Button>
    </div>)}
    {details&&<TemplateVersionDetails token={token} template={details} onClose={()=>setDetails(null)}
      onEdit={()=>{setSource(details);setDetails(null);}}/>}
    {source&&<EditTemplateVersion token={token} source={source}
      nextVersion={Math.max(source.version,...(templates??[]).filter(item=>item.id===source.id).map(item=>item.version))+1}
      onClose={()=>setSource(null)} onSaved={()=>{setSource(null);setAttempt(value=>value+1);onChanged();}}/>}
  </Modal>;
}

interface EvidenceChoice {id:string; title:string; unavailable?:boolean}

export function EvaluationScopeDialog({tree,role,current,onClose,onApply}:{
  tree:TreeEntry[];role:"direction"|"topic";current:string[];onClose:()=>void;onApply:(ids:string[])=>void;
}){
  const [chosen,setChosen]=useState(()=>new Set(current));
  const [query,setQuery]=useState("");
  const [page,setPage]=useState(0);
  const paths=useMemo(()=>treePathLabels(tree),[tree]);
  const term=query.trim().normalize("NFKC").toLocaleLowerCase();
  const matches=tree.filter(({record})=>(role==="topic"?record.kind==="topic":record.fields.role==="direction")&&
    (!term||[paths.get(record.id)??label(record),...words(record,"keywords")].some(value=>value.normalize("NFKC").toLocaleLowerCase().includes(term))));
  const count=Math.max(1,Math.ceil(matches.length/40));
  const index=Math.min(page,count-1);
  const visibleIds=new Set(tree.map(({record})=>record.id));
  const missing=[...chosen].filter(id=>!visibleIds.has(id));
  return <Modal title="指定评估对象" wide onClose={onClose}>
    <label>查找{role==="direction"?"方向":"选题"}<input type="search" value={query} autoFocus
      onChange={event=>{setQuery(event.target.value);setPage(0);}}/></label>
    {missing.length>0&&<p className="muted">{missing.length} 个已选对象在当前工作区视图中不可见。</p>}
    <p className="muted">{chosen.size} 项已选 · {matches.length} 项匹配</p>
    {matches.length===0&&<Empty icon={Target} title="没有匹配的研究对象"/>}
    <div className="export-choices">{matches.slice(index*40,(index+1)*40).map(({record})=>
      <label key={record.id} className="check-field"><input type="checkbox" checked={chosen.has(record.id)}
        onChange={event=>{
          const selected=event.target.checked;
          setChosen(previous=>new Set(selected?[...previous,record.id]:[...previous].filter(id=>id!==record.id)));
        }}/>{paths.get(record.id)??label(record)}{record.archived_at?"（已归档）":""}</label>)}</div>
    {count>1&&<div className="evaluation-controls">
      <Button disabled={index===0} onClick={()=>setPage(index-1)}>上一页</Button>
      <span className="muted">第 {index+1} 页 / {count} 页</span>
      <Button disabled={index+1===count} onClick={()=>setPage(index+1)}>下一页</Button>
    </div>}
    <div className="modal-actions"><Button onClick={()=>setChosen(new Set())} disabled={!chosen.size}>清空指定范围</Button>
      <Button onClick={onClose}>取消</Button><Button variant="primary" onClick={()=>onApply([...chosen])}>
        {chosen.size?"应用所选范围":"使用全部对象"}</Button></div>
  </Modal>;
}

function NewEvaluation({token,owner,source,onClose,onSaved}: {
  token:string;owner:Item;source?:EvaluationDetail;onClose:()=>void;onSaved:()=>void;
}) {
  const [templates,setTemplates] = useState<Template[]>([]);
  const sourceSnapshot=snapshotOf(source?.record);
  const [templateKey,setTemplateKey] = useState(sourceSnapshot?"snapshot":"");
  const [drafts,setDrafts] = useState<Record<string,Record<string,DimensionDraft>>>(() => ({
    snapshot:Object.fromEntries(scoresOf(source?.record).map(score=>[score.dimension_key,{
      value:score.value==null ? "" : String(score.value), reason:score.reason??"",
      evidence:(score.evidence_reference_ids??[]).map(id=>({
        id, title:source?.evidence_references[id]??id, unavailable:!source?.evidence_references[id],
      })),
    }]))
  }));
  const [choosingEvidence,setChoosingEvidence] = useState<Dimension|null>(null);
  const [conclusion,setConclusion] = useState(source?field(source.record,"conclusion"):"");
  const [sourceNote,setSourceNote] = useState("");
  const [verification, setVerification] = useState("unverified");
  const [researchDate, setResearchDate] = useState(source?field(source.record,"research_as_of"):field(owner, "research_as_of"));
  const [failure,setFailure] = useState("");
  const [busy,setBusy] = useState(false);
  const role = field(owner,"role",owner.kind);
  useEffect(() => {
    let active = true;
    void request<Template[]>(token,"template list").then(list => {
      if (!active) return;
      const options = list.filter(template => template.kind === "score" && template.applicable_to.includes(role));
      setTemplates(options); setTemplateKey(current=>current||(options[0]?options[0].id+"/"+options[0].version:""));
    }).catch(error => {if (active) setFailure(errorText(error));});
    return () => {active = false;};
  }, [role,token]);
  const template = templates.find(template => template.id + "/" + template.version === templateKey);
  const usingSnapshot=templateKey==="snapshot"&&sourceSnapshot&&source;
  const snapshot=usingSnapshot?sourceSnapshot:template?{
    template_id:template.id,title:template.title,version:template.version,dimensions:template.definition.dimensions,
  }:null;
  const dimensions = dimensionsOf(snapshot);
  const scores = drafts[templateKey] ?? {};

  function updateDimension(key:string, change:Partial<DimensionDraft>) {
    setDrafts(current => {
      const draft = current[templateKey];
      return {...current,[templateKey]:{...draft,[key]:{...draft?.[key],...change}}};
    });
  }

  function removeEvidence(key:string, id:string) {
    updateDimension(key,{evidence:(scores[key]?.evidence??[]).filter(record=>record.id!==id)});
  }

  async function save() {
    if (!snapshot||busy) return;
    setBusy(true); setFailure("");
    try {
      if(dimensions.some(({key})=>scores[key]?.evidence?.some(reference=>reference.unavailable)))
        throw new Error("请移除已不可用的文献依据后保存。");
      const result = await request<BatchResult>(token,"evaluation add",{fields:{
        owner_id:owner.id,owner_type:owner.kind,owner_role_at_evaluation:role,
        template_id:usingSnapshot?usingSnapshot.record.fields.template_id??null:template?.id??null,
        template_version:usingSnapshot?usingSnapshot.record.fields.template_version??null:template?.version??null,
        template_snapshot:snapshot,supersedes_id:source?.record.id??null,
        scores:dimensions.map(dimension => ({
          dimension_key:dimension.key,value:scores[dimension.key]?.value ? Number(scores[dimension.key]?.value) : null,
          reason:scores[dimension.key]?.reason || null,
          evidence_reference_ids:(scores[dimension.key]?.evidence ?? []).map(reference => reference.id),
        })),
        conclusion:conclusion.trim() || null,source_note:sourceNote.trim()||null,evaluated_at:new Date().toISOString(),evaluator:"manual",
        verification_status:verification,research_as_of:researchDate || null,
      }});
      if (result.data.results.length) onSaved();
    } catch (error) {setFailure(errorText(error));} finally {setBusy(false);}
  }
  return <><Modal title={source?"基于历史评估新增候选":"新增评估"} wide onClose={()=>{if(!busy)onClose();}}>
    <form onSubmit={event => {event.preventDefault(); void save();}}>
      {source&&<p className="muted">来源评估 · {assessmentDate(source.record)} · {templateLabel(source.record)}</p>}
      <label>评分模板<select value={templateKey} disabled={busy} onChange={event => {setTemplateKey(event.target.value);setFailure("");}}>
        {sourceSnapshot&&source&&<option value="snapshot">使用来源快照 · {templateLabel(source.record)}</option>}
        {templates.map(item => <option key={item.id + "/" + item.version} value={item.id + "/" + item.version}>{item.title} · v{item.version}</option>)}
      </select></label>
      <div className="form-columns">
        <label>评估核验<select value={verification} disabled={busy} onChange={event => setVerification(event.target.value)}>
          <option value="unverified">未核验</option><option value="partially_verified">部分核验</option><option value="verified">已核验</option>
        </select></label>
        <label>调研日期<input type="date" value={researchDate} disabled={busy} onChange={event => setResearchDate(event.target.value)}/></label>
      </div>
      <div className="score-fields">{dimensions.map(dimension =>
        <div key={dimension.key} className="score-input-row">
          <label>{dimension.title}<small>{dimension.min}–{dimension.max} · 权重 {dimension.weight}
            {dimension.direction === "lower_better" ? " · 越低越好" : ""}</small>
            <input type="number" min={dimension.min} max={dimension.max} step="any" value={scores[dimension.key]?.value ?? ""} disabled={busy}
              placeholder="未评分" onChange={event => updateDimension(dimension.key,{value:event.target.value})}/>
          </label>
          <label>评分依据<textarea rows={2} value={scores[dimension.key]?.reason ?? ""} disabled={busy}
            onChange={event=>updateDimension(dimension.key,{reason:event.target.value})}/></label>
          <div className="score-evidence">
            <Button icon={BookOpen} disabled={busy} aria-label={`${dimension.title}，选择文献依据`}
              onClick={()=>setChoosingEvidence(dimension)}>选择文献依据</Button>
            {(scores[dimension.key]?.evidence ?? []).map(item => <Button key={item.id} disabled={busy}
              onClick={()=>removeEvidence(dimension.key,item.id)}>
              移除 {item.unavailable?"不可用文献 · ":""}{item.title}</Button>)}
          </div>
          {Object.keys(dimension.anchors).length>0&&<details className="score-evidence"><summary>{dimension.title}的评分锚点</summary>
            <ul>{Object.entries(dimension.anchors).map(([key,value])=><li key={key}>{key} · {value}</li>)}</ul>
          </details>}
        </div>)}</div>
      <label>综合结论<textarea value={conclusion} rows={3} disabled={busy} onChange={event => setConclusion(event.target.value)}/></label>
      <label>来源或评估说明<textarea value={sourceNote} rows={2} disabled={busy} onChange={event=>setSourceNote(event.target.value)}/></label>
      {failure && <p role="alert" className="form-error">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
        <Button variant="primary" type="submit" disabled={busy || !snapshot}>保存候选评估</Button></div>
    </form>
  </Modal>
    {choosingEvidence && <EvaluationEvidencePicker token={token} owner={owner} dimension={choosingEvidence.title}
      selected={scores[choosingEvidence.key]?.evidence??[]} onClose={()=>setChoosingEvidence(null)}
      onChange={evidence=>updateDimension(choosingEvidence.key,{evidence})}/>}
  </>;
}

function EvaluationEvidencePicker({token,owner,dimension,selected,onClose,onChange}: {
  token:string; owner:Item; dimension:string; selected:EvidenceChoice[];
  onClose:()=>void; onChange:(selection:EvidenceChoice[])=>void;
}) {
  const [related,setRelated] = useState(true);
  const [query,setQuery] = useState("");
  const [cursors,setCursors] = useState<(string|null)[]>([null]);
  const [page,setPage] = useState<List<Item>|null>(null);
  const [failure,setFailure] = useState("");
  const [attempt,setAttempt] = useState(0);
  const cursor = cursors.at(-1) ?? null;

  useEffect(() => {
    let active = true;
    setPage(null);
    setFailure("");
    const timer = window.setTimeout(() => {
      void request<List<Item>>(token,"reference catalogue",{
        query, cursor, limit:25, owner_id:related ? owner.id : null, include_related:related,
      }).then(result=>{if(active)setPage(result);}).catch(error=>{if(active)setFailure(errorText(error));});
    },query.trim() ? 180 : 0);
    return ()=>{active=false;window.clearTimeout(timer);};
  },[token,owner.id,related,query,cursor,attempt]);

  return <Modal title="选择文献依据" wide onClose={onClose}>
    <p className="quiet-note">{label(owner)} · {dimension}</p>
    <div className="segmented" role="group" aria-label="文献范围">
      <button type="button" aria-pressed={related} onClick={()=>{setRelated(true);setCursors([null]);}}>关联文献</button>
      <button type="button" aria-pressed={!related} onClick={()=>{setRelated(false);setCursors([null]);}}>整个文献库</button>
    </div>
    <label>搜索文献<input type="search" autoFocus placeholder="题名、作者、关键词或 DOI"
      value={query} onChange={event=>{setQuery(event.target.value);setCursors([null]);}}/></label>
    {failure ? <div className="inline-alert" role="alert"><p>{failure}</p><Button onClick={()=>setAttempt(value=>value+1)}>重试</Button></div>
      : !page ? <p role="status" className="muted">正在读取文献</p>
      : page.items.length === 0 ? <Empty icon={BookOpen} title={query.trim()?"没有匹配的文献":related?"暂无关联文献":"文献库为空"}/>
      : <div className="record-list">{page.items.map(reference=>{
        const checked=selected.some(entry=>entry.id===reference.id);
        const details=[words(reference,"authors").join("、"),reference.fields.year,field(reference,"doi")].filter(Boolean).join(" · ");
        return <label key={reference.id} className="check-field record-row static">
          <input type="checkbox" checked={checked} onChange={event=>onChange(event.target.checked
            ? [...selected,{id:reference.id,title:label(reference)}] : selected.filter(entry=>entry.id!==reference.id))}/>
          <span>{label(reference)}{details&&<small className="muted"> · {details}</small>}</span>
        </label>;
      })}</div>}
    {page && (cursors.length>1 || page.next_cursor) && <nav className="pagination" aria-label="文献依据分页">
      <Button disabled={cursors.length===1} onClick={()=>setCursors(cursors.slice(0,-1))}>上一页</Button>
      <span className="muted">第 {cursors.length} 页</span>
      <Button disabled={!page.next_cursor} onClick={()=>setCursors([...cursors,page.next_cursor])}>下一页</Button>
    </nav>}
    <div className="modal-actions"><span className="muted" role="status">已选 {selected.length} 篇</span>
      <Button variant="primary" onClick={onClose}>完成</Button></div>
  </Modal>;
}

export function ComparisonDialog({token,ids,onSelect,onClose}: {token:string;ids:string[];onSelect:(record:Item)=>void;onClose:()=>void}) {
  const [comparison,setComparison] = useState<Comparison | null>(null);
  const [failure,setFailure] = useState("");
  const [exporting, setExporting] = useState(false);
  const [notice, setNotice] = useState("");
  const [retry,setRetry]=useState(0);
  const [view,setView] = useState<"details" | "bars" | "radar" | "ranks">("details");
  useEffect(() => {
    let active = true;
    setFailure("");
    void request<Comparison>(token,"evaluation compare",{ids}).then(result => {if (active) setComparison(result);})
      .catch(error => {if (active) setFailure(errorText(error));});
    return () => {active = false;};
  }, [ids,token,retry]);
  const dimensionTitles = new Map(comparison?.items.flatMap(item =>
    dimensionsOf(item.evaluation?.fields.template_snapshot).map(dimension => [dimension.key,dimension.title] as const),
  ));
  const dimensions = dimensionsOf(comparison?.items.find(item => item.evaluation)?.evaluation?.fields.template_snapshot);
  async function openObject(id:string,kind:"reference"|"section"){
    setFailure("");
    try {onSelect(await readEvaluationObject(token,id,kind));}
    catch(error){setFailure(errorText(error));}
  }
  function dimensionScore(item: ComparisonRow, key: string) {
    const score=scoresOf(item.evaluation).find(value=>value.dimension_key===key);
    const evidence=score?.evidence_reference_ids??[];
    return <>{typeof score?.value === "number" ? score.value : "—"}
      {typeof score?.reason === "string" && score.reason && <small>{score.reason}</small>}
      {evidence.map(id=>item.evidence_references[id]
        ?<small key={id}><button type="button" onClick={()=>void openObject(id,"reference")}>{item.evidence_references[id]}</button></small>
        :<small key={id}>文献不可用 · {id}</small>)}</>;
  }
  async function saveReport(format: "markdown" | "csv") {
    setExporting(true); setFailure(""); setNotice("");
    try {
      const result = await exportResearch(token, format, { roots: ids, title: "科研评估比较", descendants: false, sections: false,
        references: true, resources: false, attachments: false, asset_bytes: false, prompts: false,
        archived:true, evaluation_details: true }, null);
      if (result) setNotice("已保存到 " + result.path);
    } catch (error) { setFailure(errorText(error)); }
    finally { setExporting(false); }
  }
  return <Modal title="并列比较当前评估" wide onClose={()=>{if(!exporting)onClose();}}>
    {failure && <div className="inline-alert" role="alert"><p>{failure}</p>
      {!comparison&&<Button onClick={()=>setRetry(value=>value+1)}>重试比较</Button>}</div>}
    {comparison ? <>
      {!comparison.comparable && <p className="inline-alert">评分模板版本不同。采用同一版本重新评分后可查看综合分、图表和排名变化。</p>}
      <div className="segmented comparison-views" role="group" aria-label="比较视图">
        {([["details","并列表格"],["bars","条形图"],["radar","雷达图"],["ranks","排名变化"]] as const).map(([key,title]) =>
          <button key={key} type="button" aria-pressed={view === key} disabled={!comparison.comparable&&key!=="details"}
            onClick={() => setView(key)}>{title}</button>)}
      </div>
      {view === "details" && <div className="compare-table evaluation-comparison"><table className="data-table">
        <thead><tr><th scope="col">评估维度</th>{comparison.items.map(item => <th key={item.owner.id} scope="col">
          <button type="button" onClick={() => onSelect(item.owner)}>{label(item.owner)}</button></th>)}</tr></thead>
        <tbody>
          <tr><th scope="row">简介</th>{comparison.items.map(item => <td key={item.owner.id}>{field(item.owner,"summary","—")}</td>)}</tr>
          <tr><th scope="row">分类</th>{comparison.items.map(item => <td key={item.owner.id}>{item.path.slice(0, -1).join(" / ") || "根目录"}</td>)}</tr>
          <tr><th scope="row">评分模板</th>{comparison.items.map(item=><td key={item.owner.id}>
            {item.evaluation?templateLabel(item.evaluation):"未选择评估"}</td>)}</tr>
          {(comparison.comparable || !dimensionTitles.size) && <tr><th scope="row">综合分</th>{comparison.items.map(item =>
            <td key={item.owner.id}>{item.evaluation?displayScore(item.summary):"未选择评估"}</td>)}</tr>}
          <tr><th scope="row">核验</th>{comparison.items.map(item=><td key={item.owner.id}>
            {item.evaluation?verificationNames[field(item.evaluation,"verification_status")]??"待核验":"—"}</td>)}</tr>
          {comparison.comparable ? Array.from(dimensionTitles).map(([key,title]) => <tr key={key}><th scope="row">{title}</th>
            {comparison.items.map(item => <td key={item.owner.id}>{dimensionScore(item, key)}</td>)}</tr>) :
            <tr><th scope="row">各自模板的维度</th>{comparison.items.map(item => {
              const snapshot = item.evaluation?.fields.template_snapshot;
              const dimensions = dimensionsOf(snapshot);
              return <td key={item.owner.id}>{dimensions.length ? <ul>{dimensions.map(dimension => <li key={dimension.key}>
                <strong>{dimension.title}（{dimension.min}–{dimension.max}）</strong> {dimensionScore(item, dimension.key)}</li>)}</ul> : "—"}</td>;
            })}</tr>}
          {([["研究条件", ["requirements", "feasibility"]], ["研究缺口", ["gaps"]], ["风险", ["risks"]]] as const).map(([title, keys]) =>
            <tr key={title}><th scope="row">{title}</th>{comparison.items.map(item => {
              const section=item.sections.find(section=>keys.some(key=>key===section.key));
              return <td key={item.owner.id} className="comparison-excerpt">{section?<>{section.excerpt}
                <small><button type="button" onClick={()=>void openObject(section.id,"section")}>查看板块</button></small></>:"—"}</td>;
            })}</tr>)}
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

import { useEffect, useMemo, useState } from "react";
import { ArrowRight, FileArchive, RotateCcw } from "lucide-react";
import { errorCode, errorText, request, type SearchHit } from "./api";
import { Button, Empty, Modal } from "./components";
import type { BatchPreview } from "./RecordManagement";

export const OUTCOMES: Record<string,string> = {
  create:"新增",reuse:"复用本地记录",update:"更新",merge:"快照合并",already_applied:"已导入",already_modified:"已导入，后续已修改",skip:"跳过",
};
const KINDS:Record<string,string>={
  category:"分类或方向",topic:"选题",section:"板块",reference:"文献",reference_evidence:"文献证据",
  resource:"科研资源",attachment:"附件",attachment_folder:"附件文件夹",template:"模板",
  evaluation:"评估",prompt:"提示词",relation:"关联",
};
const FIELDS:Record<string,string>={
  title:"名称",title_en:"英文名称",summary:"简介",keywords:"关键词",tags:"标签",research_status:"调研状态",
  decision_status:"决策状态",attention:"关注度",research_as_of:"调研截止日期",body:"Markdown 正文",
  content_template_id:"内容模板 ID",content_template_version:"内容模板版本",verification_status:"核验状态",
  reading_status:"阅读状态",authors:"作者",year:"年份",venue:"刊物或会议",publisher:"出版机构",
  abstract:"摘要",note:"备注",role:"角色",source_note:"来源说明",locator:"定位",purpose:"用途",
};
const REASONS:Record<string,string>={outside_selection:"选区之外",cross_scope_relation:"跨出所选范围的关系",
  reference_conflict_skipped:"按文献处理选项排除",
  excluded_by_selection:"因选区排除",explicitly_excluded:"手动排除",not_exported:"来源包未提供"};
const OPENABLE=new Set(["category","topic","section","reference","resource","attachment","prompt"]);

export function importResultCanOpen(kind:string) {
  return OPENABLE.has(kind);
}

export async function locateImportResult(token:string, id:string) {
  const location = await request<Pick<SearchHit,"record"|"path"|"archived">>(token,"record location",{id});
  if (location.record.deleted_at) throw new Error("该对象当前在回收站中。");
  return location;
}

export interface ImportOutcome {
  record_key:string;kind:string;action:string;target:{id:string;version:number|null}|null;
  role?:string;source_title?:string;root?:boolean;
  differences:string[];selectable_fields:string[];
}
export interface ImportReport {
  intent:string; records:ImportOutcome[]; asset_changes:string[];
  root_count?:number;
  omitted:unknown[]; inferred_links:unknown[]; additional_changes:BatchPreview["changes"];
}
export interface ImportResult {
  operation_id:string;workspace_revision:number;changed:boolean;
  data:{package_id:string;package_title:string;report:ImportReport};
}
interface TextSample {text:string;truncated:boolean}
interface FieldReview {
  field:string;local:TextSample|null;incoming:TextSample|null;uses_source:boolean;
  local_hash?:string|null;incoming_hash?:string|null;
}
interface ScoreReview {
  state?:"selected"|"clear"|"omitted";evaluated_at?:string|null;template?:string|null;version?:number|null;
  summary?:{score:number|null;partial_score:number|null;coverage:number}|null;
}
interface RecordReview {
  title:string;target_id:string;fields:FieldReview[];body:FieldReview|null;
  assessment:{local:ScoreReview|null;incoming:ScoreReview;uses_source:boolean}|null;
}

function normal(text:string) {
  return text.trim().normalize("NFKC").toLocaleLowerCase();
}

export function importOutcomeKind(row:Pick<ImportOutcome,"kind"|"role">) {
  if(row.kind==="category"){
    if(row.role==="branch")return "普通分类";
    if(row.role==="direction")return "选题方向";
  }
  return KINDS[row.kind]??row.kind;
}

function listImpact(item:unknown) {
  if(typeof item==="string")return item;
  if(!item||typeof item!=="object")return String(item);
  const value=item as Record<string,unknown>;
  const reason=typeof value.reason==="string"?REASONS[value.reason]??value.reason:"";
  return [value.title??value.record_key??value.id??value.from_id,reason,value.to_id??value.path]
    .filter(part=>typeof part==="string"&&part.length).join(" · ")||JSON.stringify(value);
}

export function ImportReportView({report,titles,onReview,onOpen}:{
  report:ImportReport;titles:ReadonlyMap<string,string|null>;onReview?:(row:ImportOutcome)=>void;onOpen?:(id:string)=>void;
}){
  const [search,setSearch]=useState("");
  const [action,setAction]=useState("");
  const [kind,setKind]=useState("");
  const [page,setPage]=useState(0);
  const rootCount=report.root_count??0;
  const [rootsOnly,setRootsOnly]=useState(()=>rootCount>0&&rootCount<report.records.length&&report.records.length>25);
  const term=normal(search);
  const counts=useMemo(()=>{
    const result=new Map<string,number>();
    for(const record of report.records)result.set(record.action,(result.get(record.action)??0)+1);
    return result;
  },[report.records]);
  const kinds=useMemo(()=>[...new Set(report.records.map(importOutcomeKind))],[report.records]);
  const visible=useMemo(()=>report.records.filter(row=>(!rootsOnly||row.root)&&(!action||row.action===action)
    &&(!kind||importOutcomeKind(row)===kind)&&(!term||
      [row.source_title??titles.get(row.record_key)??"",row.record_key,row.target?.id??"",importOutcomeKind(row)]
        .some(value=>normal(value).includes(term)))),
  [action,kind,report.records,rootsOnly,term,titles]);
  const size=25;
  const pages=Math.max(1,Math.ceil(visible.length/size));
  const index=Math.min(page,pages-1);
  const extras=[
    {title:"正文中补齐的引用",rows:report.inferred_links.map(listImpact)},
    {title:"登记或补齐的附件资产",rows:report.asset_changes},
    {title:"未带入的记录与依赖",rows:report.omitted.map(listImpact)},
  ];
  return <>
    <div className="import-counts">
      {[...counts].map(([key,count])=><span className="tag" key={key}>{OUTCOMES[key]??key} {count.toLocaleString()}</span>)}
      <span className="tag">实际受影响 {report.additional_changes.length.toLocaleString()} 项</span>
    </div>
    {(counts.get("already_modified")??0)>0&&<p className="quiet-note">部分已导入对象后来发生过修改，已保留当前内容。</p>}
    <div className="evaluation-controls">
      <label className="toolbar-label">查找记录<input type="search" value={search} onChange={event=>{setSearch(event.target.value);setPage(0);}}/></label>
      <label className="toolbar-label">处理结果<select value={action} onChange={event=>{setAction(event.target.value);setPage(0);}}>
        <option value="">全部</option>{[...counts].map(([key,count])=><option key={key} value={key}>{OUTCOMES[key]??key} · {count}</option>)}
      </select></label>
      {kinds.length>1&&<label className="toolbar-label">对象类型<select value={kind} onChange={event=>{
        setKind(event.target.value);setPage(0);
      }}><option value="">全部</option>{kinds.map(value=><option key={value}>{value}</option>)}</select></label>}
      {rootCount>0&&<label className="check-field"><input type="checkbox" checked={rootsOnly} onChange={event=>{
        setRootsOnly(event.target.checked);setPage(0);
      }}/>仅看包内根对象（{rootCount.toLocaleString()}）</label>}
    </div>
    {visible.length!==report.records.length&&<p className="muted" role="status">符合条件 {visible.length.toLocaleString()} 项</p>}
    {visible.length===0&&<Empty icon={FileArchive} title={report.records.length?"没有符合条件的记录":"此范围没有处理结果"}/>}
    <ul>{visible.slice(index*size,(index+1)*size).map(row=><li key={row.record_key}>
      <strong>{row.source_title||titles.get(row.record_key)||row.record_key}</strong>
      <span>{importOutcomeKind(row)} · {OUTCOMES[row.action]??row.action}{row.root?" · 包内根对象":""}</span>
      {row.differences.length>0&&<small>差异 · {row.differences.map(field=>FIELDS[field]??field).join("、")}</small>}
      {row.target?.version!=null&&<small>本地绑定版本 · v{row.target.version}</small>}
      <div className="page-actions">
        {onReview&&(row.differences.length>0||row.action==="merge")&&
          <Button onClick={()=>onReview(row)}>核对本地与来源</Button>}
        {onOpen&&importResultCanOpen(row.kind)&&row.target&&<Button icon={ArrowRight} onClick={()=>onOpen(row.target!.id)}>打开对象</Button>}
      </div>
    </li>)}</ul>
    {pages>1&&<div className="evaluation-controls">
      <Button disabled={index===0} onClick={()=>setPage(index-1)}>上一页</Button>
      <span className="muted">第 {index+1} 页 / {pages} 页</span>
      <Button disabled={index+1>=pages} onClick={()=>setPage(index+1)}>下一页</Button>
    </div>}
    {extras.filter(({rows})=>rows.length).map(({title,rows})=><details key={title} className="import-effect-list">
      <summary>{title} · {rows.length.toLocaleString()} 项</summary>
      <ImpactRows rows={rows}/>
    </details>)}
    {report.additional_changes.length>0&&<details className="import-effect-list">
      <summary>实际新增与修订 · {report.additional_changes.length.toLocaleString()} 项</summary>
      <ImpactRows rows={report.additional_changes.map(change=>[change.title||change.id,KINDS[change.kind]??change.kind,
        change.previous_revision===null?"新增":`修订 ${change.previous_revision} → ${change.revision}`].join(" · "))}/>
    </details>}
  </>;
}

function ImpactRows({rows}:{rows:string[]}) {
  const [count,setCount]=useState(30);
  return <>
    <ol>{rows.slice(0,count).map((row,index)=><li key={index}>{row}</li>)}</ol>
    {rows.length>count&&<Button onClick={()=>setCount(value=>value+30)}>加载更多</Button>}
  </>;
}

function Sample({title,sample,hash}:{title:string;sample:TextSample|null;hash?:string|null}) {
  return <div><strong>{title}</strong>
    {sample?<><pre>{sample.text||"（空文本）"}</pre>{sample.truncated&&<small>此处显示片段</small>}</>:<p className="muted">无已读到的值</p>}
    {hash&&<small>SHA-256 · {hash}</small>}
  </div>;
}

function ScoreChoice({score}:{score:ScoreReview|null}){
  if(!score||score.state==="clear") return <>未选评估</>;
  if(score.state==="omitted") return <>来源省略当前评估</>;
  const summary=score.summary;
  return <>{summary?.score!=null ? summary.score.toFixed(2):summary?.partial_score!=null?
    `部分评分 ${summary.partial_score.toFixed(2)} · ${Math.round(summary.coverage*100)}%`:"已选评估"}
    {score.template&&<small>{score.template}{score.version?" · v"+score.version:""}</small>}
    {score.evaluated_at&&<small>{new Date(score.evaluated_at).toLocaleString()}</small>}</>;
}

export function ImportReviewDialog({token,keyToReview,options,plan,onClose,onStale}:{
  token:string;keyToReview:string;options:Record<string,unknown>;plan:string;onClose:()=>void;onStale:(code:string)=>void;
}){
  const [result,setResult]=useState<{review:RecordReview|null}|null>(null);
  const [failure,setFailure]=useState("");
  const [stale,setStale]=useState<string|null>(null);
  const [attempt,setAttempt]=useState(0);
  useEffect(()=>{
    let active=true;setFailure("");
    void request<{review:RecordReview|null}>(token,"import preview",{...options,plan,review:keyToReview})
      .then(data=>{if(active)setResult(data);})
      .catch(error=>{if(active){setFailure(errorText(error));const code=errorCode(error);
        setStale(["PLAN_STALE","SOURCE_CHANGED"].includes(code)?code:null);}});
    return()=>{active=false;};
  },[token,keyToReview,options,plan,attempt]);
  const review=result?.review;
  const fields=[...(review?.fields??[]),...(review?.body?[review.body]:[])];
  return <Modal title="核对本地与来源" wide onClose={()=>stale?onStale(stale):onClose()}>
    {!result&&!failure&&<p className="muted" role="status">正在读取字段和正文差异</p>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    {result&&!review&&<Empty icon={FileArchive} title="此记录没有可审阅的本地基线"/>}
    {review&&<><h3>{review.title}</h3><p className="muted">工作区对象 · {review.target_id}</p>
      {fields.length===0&&!review.assessment&&<p>没有需核对的字段差异。</p>}
      {fields.map(part=><details className="import-field-review" key={part.field} open>
        <summary>{FIELDS[part.field]??part.field} · {part.uses_source?"计划采用来源":"保留本地"}</summary>
        <div className="form-columns">
          <Sample title="本地" sample={part.local} hash={part.local_hash}/>
          <Sample title="来源" sample={part.incoming} hash={part.incoming_hash}/>
        </div>
      </details>)}
      {review.assessment&&<details className="import-field-review" open>
        <summary>当前评估 · {review.assessment.uses_source?"计划采用来源":"保留本地"}</summary>
        <div className="form-columns">
          <div><strong>本地</strong><p><ScoreChoice score={review.assessment.local}/></p></div>
          <div><strong>来源</strong><p><ScoreChoice score={review.assessment.incoming}/></p></div>
        </div>
      </details>}
    </>}
    <div className="modal-actions">
      {failure&&!stale&&<Button onClick={()=>setAttempt(value=>value+1)}>重新读取</Button>}
      <Button onClick={()=>stale?onStale(stale):onClose()}>{stale?"返回导入":"关闭"}</Button>
    </div>
  </Modal>;
}

export function ImportUndo({token,batchId,onClose,onDone}:{
  token:string;batchId:string;onClose:()=>void;onDone:()=>void;
}){
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  async function undo(){
    if(busy)return;
    setBusy(true);setFailure("");
    const operation=crypto.randomUUID();
    try {
      const checked=await request<BatchPreview>(token,"history preview-undo",{batch_id:batchId});
      await request(token,"history undo",{batch_id:batchId,operation_id:operation,
        expect_workspace_revision:checked.workspace_revision,confirmed:true});
      onDone();
    }catch(error){
      const alreadyReverted=errorCode(error)==="BATCH_ALREADY_REVERTED";
      const applied=alreadyReverted||await request<unknown>(token,"batch status",{operation_id:operation}).catch(()=>null);
      if(applied)onDone();
      else setFailure(errorText(error));
    }finally{setBusy(false);}
  }
  return <Modal title="撤销导入批次" wide onClose={()=>{if(!busy)onClose();}}>
    <p className="muted">批次 {batchId}</p>
    <p>撤销此批次导入的变更。程序会检查记录是否有后续修改或依赖。</p>
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={busy}>取消</Button>
      <Button icon={RotateCcw} variant="danger" disabled={busy} onClick={()=>void undo()}>撤销导入</Button>
    </div>
  </Modal>;
}

import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { ArrowDownRight, Download, FileText, FolderTree, Plus, Upload } from "lucide-react";
import { decisionStatus, errorText, field, itemType, label, request, researchStatus, words, type Item, type TreeEntry } from "./api";
import { Button, Empty, Modal } from "./components";
import { ComparisonDialog, displayScore, type EvaluationOverview } from "./Evaluation";
import { filterEvaluations } from "./evaluationFilters";

interface ChildScore extends EvaluationOverview {
  dimensions: {key: string; title: string; value: number | null}[];
}

interface Overview {
  directions:number;topics:number;references:number;reference_total:number;resources:number;attachments:number;
  current:Omit<EvaluationOverview,"id">|null;child_scores:ChildScore[];
  child_reference_counts:Record<string,number>;
  has_evaluation_history:boolean;
  summaries:{id:string;title:string;state:string;excerpt:string;verification_status:string}[];
}

export function useResearchOverview(token:string,id:string,archived:boolean,epoch:number){
  const [data,setData]=useState<Overview|null>(null);
  const [failure,setFailure]=useState("");
  const [attempt,setAttempt]=useState(0);
  useEffect(()=>{
    let active=true;
    setData(null);setFailure("");
    void request<Overview>(token,"workspace research-overview",{id,include_archived:archived})
      .then(result=>{if(active)setData(result);}).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[token,id,archived,epoch,attempt]);
  return {data,failure,retry:()=>setAttempt(value=>value+1)};
}

const verification:Record<string,string>={unverified:"待核验",partially_verified:"部分核验",verified:"已核验"};
const attentionNames:Record<string,string>={low:"低",normal:"普通",high:"高"};

export function ResearchSnapshot({item,branch,children,data,failure,retry,onSection,onReferences}: {
  item:Item;branch:boolean;children:Item[];data:Overview|null;failure:string;retry:()=>void;
  onSection:(id:string)=>void;
  onReferences:(summary:boolean)=>void;
}){
  return <>
    {failure&&<div><p role="alert" className="form-error">{failure}</p><Button onClick={retry}>重试概览</Button></div>}
    {!data&&!failure&&<p className="muted" role="status">正在读取概览</p>}
    {data&&<>
      <dl className="metadata-grid research-metrics">
        {branch&&<><div><dt>直接子分类</dt><dd>{children.length}</dd></div>
          <div><dt>后代方向</dt><dd>{data.directions}</dd></div></>}
        {item.kind==="category"&&<div><dt>{branch?"后代选题":"直属选题"}</dt><dd>{data.topics}</dd></div>}
        {item.kind==="category"&&<div><dt>直接关联文献</dt><dd><button type="button" className="record-detail-button"
          aria-label={`查看直接关联文献，共 ${data.references} 篇`} onClick={()=>onReferences(false)}>{data.references}</button></dd></div>}
        {!branch&&<div><dt>{item.kind==="topic"?"关联文献（含板块）":"关联文献（含选题与板块）"}</dt><dd>
          <button type="button" className="record-detail-button" aria-label={`查看文献汇总，共 ${data.reference_total} 篇`}
            onClick={()=>onReferences(true)}>{data.reference_total}</button>
        </dd></div>}
        <div><dt>直接关联资源</dt><dd>{data.resources}</dd></div>
        <div><dt>直接关联附件</dt><dd>{data.attachments}</dd></div>
        {!branch&&<div><dt>当前评分</dt><dd>{data.current?displayScore(data.current.summary):"未评分"}</dd>
          {data.current&&<small>{verification[data.current.verification_status]??"待核验"}</small>}</div>}
        <div><dt>调研截止日期</dt><dd>{field(item,"research_as_of")||"未填写"}</dd></div>
        <div><dt>当前修订</dt><dd>{item.revision}</dd></div>
        <div><dt>上次更新</dt><dd>{new Date(item.updated_at).toLocaleString()}</dd></div>
      </dl>
      {!!data.summaries.length&&<section className="research-summary"><h2>调研摘要</h2>
        {data.summaries.map(section=><article key={section.id}>
          <div className="section-title"><h3>{section.title}</h3>
            <Button icon={ArrowDownRight} onClick={()=>onSection(section.id)}>打开板块</Button></div>
          <small className="muted">{section.state==="external_edit"?"磁盘上有未登记的改动":verification[section.verification_status]??"待核验"}</small>
          <p>{section.excerpt||(section.state==="missing"?"正文文件缺失":section.state==="invalid_utf8"||section.state==="unreadable"?"正文无法读取":"尚未填写")}</p>
        </article>)}
      </section>}
    </>}
  </>;
}

const TOPIC_COLUMNS=[["score","当前评分"],["status","调研状态"],["decision","决策状态"],
  ["attention","关注度"],["keywords","关键词"],["references","文献数（含板块）"],["asOf","调研截止日期"],["updated","更新时间"]] as const;
const CLASS_COLUMNS=[["type","类型"],["attention","关注度"],["updated","更新时间"]] as const;
const PAGE_SIZE=30;

interface ChildListView {
  query: string;
  status: string;
  decision: string;
  type: string;
  template: string;
  order: string;
  layout: "table" | "list" | "tree";
  columns: string[];
  expanded: string[];
  selected: string[];
  page: number;
}

export interface ChildListMemory {
  view?: ChildListView;
  scrollTop?: number;
  resume?: boolean;
}

export function ResearchChildren({token,branch,items,tree,data,loading,memory,onOpen,onMove,onCreateBranch,onImport,onExport,onChanged}: {
  token:string;branch:boolean;items:Item[];tree:TreeEntry[];data:Overview|null;loading:boolean;memory:ChildListMemory;
  onOpen:(item:Item)=>void;onMove:(items:Item[])=>void;onCreateBranch:()=>void;
  onImport:()=>void;onExport:(items:Item[])=>void;onChanged:()=>void;
}){
  const [view, setView] = useState<ChildListView>(() => memory.view ?? {
    query: "", status: "", decision: "", type: "", template: "", order: "manual", layout: "table",
    columns: branch ? ["type", "attention", "updated"] : ["score", "status", "decision", "keywords", "updated"],
    selected: [], expanded: [], page: 0,
  });
  const {query, status, decision, type, template, order, layout, columns, selected, page} = view;
  const [compare,setCompare]=useState<string[]|null>(null);
  const [editing,setEditing]=useState<Item[]|null>(null);
  const list = useRef<HTMLElement>(null);
  const ready = branch || !loading;

  useLayoutEffect(() => { memory.view = view; }, [memory, view]);
  useLayoutEffect(() => {
    const viewport = list.current?.closest<HTMLElement>(".work-area");
    if (!viewport) return;
    if (!ready) {
      viewport.scrollTop = 0;
      return;
    }
    viewport.scrollTop = memory.scrollTop ?? 0;
    const rememberScroll = () => { memory.scrollTop = viewport.scrollTop; };
    viewport.addEventListener("scroll", rememberScroll);
    return () => viewport.removeEventListener("scroll", rememberScroll);
  }, [memory, ready]);

  function configure(changes: Partial<ChildListView>) {
    setView(previous => ({...previous, page: 0, ...changes}));
  }

  const search=query.trim().normalize("NFKC").toLocaleLowerCase();
  const shortlist=items.filter(record=>!search||[label(record),field(record,"title_en"),field(record,"summary"),...words(record,"keywords")]
    .some(text=>text.normalize("NFKC").toLocaleLowerCase().includes(search)));
  const evaluations=filterEvaluations(shortlist.map(record=>({record,depth:0})),data?.child_scores??[],{
    scope:"topic",query:"",category:"",rating:"all",status,decision,attention:"",verification:"",template,
    minimum:"",maximum:"",updatedAfter:"",includeArchived:true,order,
  });
  const classes=branch?shortlist.filter(record=>!type||type===field(record,"role")).sort((left,right)=>{
    const title=label(left).localeCompare(label(right),"zh-CN");
    const weights:Record<string,number>={high:3,normal:2,low:1};
    if(order==="type")return field(left,"role").localeCompare(field(right,"role"))||title;
    if(order==="attention")return (weights[field(right,"attention")]??0)-(weights[field(left,"attention")]??0)||title;
    if(order==="updated")return right.updated_at.localeCompare(left.updated_at)||title;
    return order==="title"?title:0;
  }):[];
  const rows=branch?classes:evaluations.rows.map(({record})=>record);
  const scores=new Map((data?.child_scores??[]).map(evaluation=>[evaluation.id,evaluation]));
  const selectedIds=new Set(selected);
  const chosen=rows.filter(record=>selectedIds.has(record.id));
  const allSelected=rows.length>0&&chosen.length===rows.length;
  const pageCount=Math.max(1,Math.ceil(rows.length/PAGE_SIZE));
  const index=Math.min(page,pageCount-1);
  const visible=rows.slice(index*PAGE_SIZE,(index+1)*PAGE_SIZE);
  const dimensionColumns = new Map<string,{key:string;template:string;title:string}>();
  for (const evaluation of scores.values()) {
    for (const dimension of evaluation.dimensions) {
      dimensionColumns.set(`dimension:${evaluation.template_key}:${dimension.key}`, {
        key: dimension.key, template: evaluation.template_key,
        title: evaluations.templates.size>1 ? `${dimension.title}（${evaluations.templates.get(evaluation.template_key)}）` : dimension.title,
      });
    }
  }
  const columnOptions: ReadonlyArray<readonly [string,string]> = branch ? CLASS_COLUMNS : [
    ...TOPIC_COLUMNS,...[...dimensionColumns].map(([key,dimension])=>[key,dimension.title] as const),
  ];
  const shownColumns=columnOptions.filter(([name])=>columns.includes(name));
  const scoreText=(record:Item)=>{
    const current=scores.get(record.id);
    return current?displayScore(current.summary):!data&&field(record,"current_evaluation_id")?"—":"未评分";
  };
  function value(record:Item,fieldName:string){
    switch(fieldName){
      case "score":return scoreText(record);
      case "status":return researchStatus[field(record,"research_status")]??"未调研";
      case "decision":return decisionStatus[field(record,"decision_status")]??"候选";
      case "attention":return attentionNames[field(record,"attention")]??"—";
      case "keywords":return words(record,"keywords").join("、")||"—";
      case "updated":return new Date(record.updated_at).toLocaleDateString();
      case "type":return itemType(record);
      case "references":return data ? data.child_reference_counts[record.id] ?? 0 : "—";
      case "asOf":return field(record,"research_as_of")||"—";
      default: {
        const column = dimensionColumns.get(fieldName);
        const evaluation = scores.get(record.id);
        return column && evaluation?.template_key===column.template
          ? evaluation.dimensions.find(dimension=>dimension.key===column.key)?.value ?? "—" : "—";
      }
    }
  }
  const check=(record:Item)=><input type="checkbox" aria-label={"选择 "+label(record)} checked={selectedIds.has(record.id)}
    onChange={event=>{
      const checked = event.target.checked;
      setView(previous=>({...previous,selected:checked?[...previous.selected,record.id]:previous.selected.filter(id=>id!==record.id)}));
    }}/>;
  return <section ref={list} aria-label={branch?"子分类列表":"具体选题列表"}>
    <div className="section-title"><h2>{branch?"子分类":"具体选题"}</h2>
      <div className="page-actions">
        {branch&&<Button icon={Plus} onClick={onCreateBranch}>添加普通分类</Button>}
        <Button icon={Upload} onClick={onImport}>{branch?"导入领域或方向":"导入选题"}</Button>
      </div></div>
    <div className="attachment-controls">
      <input type="search" aria-label={branch?"搜索子分类":"搜索具体选题"} placeholder="搜索名称、简介或关键词" value={query}
        onChange={event=>configure({query:event.target.value})}/>
      <label className="toolbar-label">排序<select value={order} onChange={event=>configure({order:event.target.value})}>
        <option value="manual">当前顺序</option><option value="title">名称</option><option value="updated">更新时间</option>
        {branch?<><option value="type">类型</option><option value="attention">关注度</option></>:
          <><option value="score" disabled={!evaluations.comparable||!data}>当前评分</option>
            <option value="status">调研状态</option><option value="decision">决策状态</option></>}
      </select></label>
      <div className="segmented" role="group" aria-label="子项布局">
        <button type="button" aria-pressed={layout==="table"} onClick={()=>setView(previous=>({...previous,layout:"table"}))}>表格</button>
        <button type="button" aria-pressed={layout==="list"} onClick={()=>setView(previous=>({...previous,layout:"list"}))}>列表</button>
        {branch&&<button type="button" aria-pressed={layout==="tree"}
          onClick={()=>setView(previous=>({...previous,layout:"tree"}))}>树形</button>}
      </div>
    </div>
    <div className="evaluation-controls">
      {branch?<label className="toolbar-label">分类类型<select value={type} onChange={event=>configure({type:event.target.value})}>
        <option value="">全部</option><option value="branch">普通分类</option><option value="direction">选题方向</option>
      </select></label>:<>
        <label className="toolbar-label">调研状态<select value={status} onChange={event=>configure({status:event.target.value})}>
          <option value="">全部</option>{Object.entries(researchStatus).map(([key,title])=><option key={key} value={key}>{title}</option>)}
        </select></label>
        <label className="toolbar-label">决策状态<select value={decision} onChange={event=>configure({decision:event.target.value})}>
          <option value="">全部</option>{Object.entries(decisionStatus).map(([key,title])=><option key={key} value={key}>{title}</option>)}
        </select></label>
        {(evaluations.templates.size>1||template)&&<label className="toolbar-label">评分模板<select value={template} onChange={event=>configure({template:event.target.value})}>
          <option value="">全部</option>{[...evaluations.templates].map(([key,title])=><option key={key} value={key}>{title}</option>)}
          {template&&!evaluations.templates.has(template)&&<option value={template}>原评分模板</option>}
        </select></label>}
      </>}
      <Button disabled={!rows.length} aria-pressed={allSelected} onClick={()=>{
        const matching=new Set(rows.map(record=>record.id));
        setView(previous=>({...previous,selected:allSelected
          ?previous.selected.filter(id=>!matching.has(id))
          :[...new Set([...previous.selected,...matching])]}));
      }}>{allSelected?"取消全选":"全选筛选结果"}</Button>
      <Button disabled={!chosen.length} onClick={()=>onMove(chosen)}>移动已选</Button>
      <Button disabled={!chosen.length} onClick={()=>setEditing(chosen)}>批量修改{chosen.length>0?` ${chosen.length} 项`:""}</Button>
      <Button icon={Download} disabled={!chosen.length} onClick={()=>onExport(chosen)}>导出已选</Button>
      {!branch&&<Button disabled={chosen.length<2||chosen.length>50} onClick={()=>setCompare(chosen.map(record=>record.id))}>比较已选 {chosen.length} 项</Button>}
    </div>
    {!branch&&!evaluations.comparable&&<p className="muted">筛选同一评分模板后可按当前评分排序。</p>}
    {layout==="table"&&<details className="research-columns"><summary>显示列</summary>
      <div className="evaluation-controls">{columnOptions.map(([name,title])=><label key={name}>
        <input type="checkbox" checked={columns.includes(name)} onChange={event=>{
          const checked = event.target.checked;
          setView(previous=>({...previous,columns:checked?[...previous.columns,name]:previous.columns.filter(value=>value!==name)}));
        }}/>{title}</label>)}</div>
    </details>}
    {!rows.length?<Empty icon={FolderTree} title={items.length?"没有匹配的记录":branch?"还没有子分类":"还没有具体选题"}/>:
      layout==="tree"?<ChildClassificationTree roots={visible} tree={tree} expanded={view.expanded} checked={check}
        onOpen={onOpen} onToggle={id=>setView(previous=>({...previous,expanded:previous.expanded.includes(id)
          ?previous.expanded.filter(value=>value!==id):[...previous.expanded,id]}))}/>:
      layout==="table"?<div className="compare-table"><table className="data-table"><thead><tr><th>选择</th><th>名称</th>
        {shownColumns.map(([name,title])=><th key={name}>{title}</th>)}</tr></thead><tbody>{visible.map(record=><tr key={record.id}>
          <td>{check(record)}</td><td><button type="button" onClick={()=>onOpen(record)}>{label(record)}</button></td>
          {shownColumns.map(([name])=><td key={name}>{value(record,name)}</td>)}
        </tr>)}</tbody></table></div>:<div className="record-list">{visible.map(record=><div className="record-row static" key={record.id}>
          {check(record)}<button type="button" className="record-detail-button" onClick={()=>onOpen(record)}>{label(record)}</button>
          <small>{branch?itemType(record):`${value(record,"status")} · ${scoreText(record)}`}</small>
        </div>)}</div>}
    {pageCount>1&&<div className="evaluation-controls"><Button disabled={index===0} onClick={()=>configure({page:index-1})}>上一页</Button>
      <span className="muted">第 {index+1} 页 / {pageCount} 页</span>
      <Button disabled={index===pageCount-1} onClick={()=>configure({page:index+1})}>下一页</Button></div>}
    {compare&&<ComparisonDialog token={token} ids={compare} onClose={()=>setCompare(null)}
      onSelect={record=>{setCompare(null);onOpen(record);}}/>}
    {editing&&<BatchResearchEdit token={token} records={editing} onClose={()=>setEditing(null)} onChanged={()=>{
      const updated=new Set(editing.map(record=>record.id));
      setView(previous=>({...previous,selected:previous.selected.filter(id=>!updated.has(id))}));
      setEditing(null);onChanged();
    }}/>}
  </section>;
}

function BatchResearchEdit({token,records,onClose,onChanged}: {
  token:string;records:Item[];onClose:()=>void;onChanged:()=>void;
}){
  const [status,setStatus]=useState("");
  const [decision,setDecision]=useState("");
  const [attention,setAttention]=useState("");
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  const topics=records.every(record=>record.kind==="topic");
  const changed=Boolean(status||decision||attention);

  async function apply(){
    if(!changed||busy)return;
    setBusy(true);setFailure("");
    const fields:Record<string,string|null>={};
    if(status)fields.research_status=status;
    if(decision)fields.decision_status=decision;
    if(attention)fields.attention=attention==="clear"?null:attention;
    const operation=crypto.randomUUID();
    try{
      try{
        await request(token,"batch apply",{operation_id:operation,operations:records.map(record=>({
          action:"update",id:record.id,expect_revision:record.revision,fields,
        }))});
      }catch(error){
        const completed=await request<unknown>(token,"batch status",{operation_id:operation}).catch(()=>null);
        if(!completed)throw error;
      }
      onChanged();
    }catch(error){setFailure(errorText(error));}
    finally{setBusy(false);}
  }

  return <Modal title={`批量修改 · ${records.length} 项`} onClose={()=>{if(!busy)onClose();}}>
    <p className="quiet-note">修改所选{topics?"具体选题":"分类和方向"}的属性。</p>
    <label>调研状态<select value={status} disabled={busy} onChange={event=>setStatus(event.target.value)}>
      <option value="">保持各自原值</option>
      {Object.entries(researchStatus).map(([value,title])=><option key={value} value={value}>{title}</option>)}
    </select></label>
    {topics&&<label>决策状态<select value={decision} disabled={busy} onChange={event=>setDecision(event.target.value)}>
      <option value="">保持各自原值</option>
      {Object.entries(decisionStatus).map(([value,title])=><option key={value} value={value}>{title}</option>)}
    </select></label>}
    <label>关注度<select value={attention} disabled={busy} onChange={event=>setAttention(event.target.value)}>
      <option value="">保持各自原值</option><option value="clear">清空</option>
      {Object.entries(attentionNames).map(([value,title])=><option key={value} value={value}>{title}</option>)}
    </select></label>
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
      <Button variant="primary" onClick={()=>void apply()} disabled={busy||!changed}>{busy?"正在保存":"保存修改"}</Button>
    </div>
  </Modal>;
}

function ChildClassificationTree({roots,tree,expanded,checked,onOpen,onToggle}: {
  roots:Item[];tree:TreeEntry[];expanded:string[];checked:(record:Item)=>ReactNode;
  onOpen:(record:Item)=>void;onToggle:(id:string)=>void;
}){
  const children = new Map<string, Item[]>();
  const openNodes = new Set(expanded);
  for (const {record} of tree) {
    if (record.kind !== "category" || !record.scope_id) continue;
    const siblings = children.get(record.scope_id) ?? [];
    siblings.push(record);
    children.set(record.scope_id, siblings);
  }
  const render = (records:Item[], root=false) => <ul>{records.map(record=>{
    const descendants = children.get(record.id);
    const open = openNodes.has(record.id);
    return <li key={record.id}><div className="record-row static">
      {root&&checked(record)}
      {descendants&&<Button variant="ghost" aria-expanded={open}
        aria-label={(open?"收起 ":"展开 ")+label(record)} onClick={()=>onToggle(record.id)}>{open?"▾":"▸"}</Button>}
      <button type="button" className="record-detail-button" onClick={()=>onOpen(record)}>{label(record)}</button>
      <small>{itemType(record)}</small>
    </div>{open&&descendants&&render(descendants)}</li>;
  })}</ul>;
  return <div className="child-classification-tree">{render(roots,true)}</div>;
}

export function ImportantTopics({items,data,onOpen}: {items:Item[];data:Overview|null;onOpen:(item:Item)=>void}){
  const scores=new Map((data?.child_scores??[]).map(evaluation=>[evaluation.id,evaluation]));
  return <div className="record-list">{items.map(record=>{
    const current=scores.get(record.id);
    return <button type="button" className="recent-row" key={record.id} onClick={()=>onOpen(record)}>
      <FileText size={17}/><span><strong>{label(record)}</strong><small>{[researchStatus[field(record,"research_status")]??"未调研",
        ...words(record,"keywords")].join(" · ")}</small></span>
      <small>{current?displayScore(current.summary):"未评分"}</small>
    </button>;
  })}</div>;
}

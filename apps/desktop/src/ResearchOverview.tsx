import { useEffect, useState } from "react";
import { ArrowDownRight, FileText, FolderTree, Plus } from "lucide-react";
import { decisionStatus, errorText, field, itemType, label, request, researchStatus, words, type Item } from "./api";
import { Button, Empty } from "./components";
import { ComparisonDialog, displayScore, type EvaluationOverview } from "./Evaluation";
import { filterEvaluations } from "./evaluationFilters";

interface Overview {
  directions:number;topics:number;references:number;resources:number;attachments:number;
  current:Omit<EvaluationOverview,"id">|null;child_scores:EvaluationOverview[];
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

export function ResearchSnapshot({item,branch,children,data,failure,retry,onSection}: {
  item:Item;branch:boolean;children:Item[];data:Overview|null;failure:string;retry:()=>void;
  onSection:(id:string)=>void;
}){
  return <>
    {failure&&<div><p role="alert" className="form-error">{failure}</p><Button onClick={retry}>重试概览</Button></div>}
    {!data&&!failure&&<p className="muted" role="status">正在读取概览</p>}
    {data&&<>
      <dl className="metadata-grid research-metrics">
        {branch&&<><div><dt>直接子分类</dt><dd>{children.length}</dd></div>
          <div><dt>后代方向</dt><dd>{data.directions}</dd></div></>}
        {item.kind==="category"&&<div><dt>{branch?"后代选题":"直属选题"}</dt><dd>{data.topics}</dd></div>}
        <div><dt>直接关联文献</dt><dd>{data.references}</dd></div>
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
  ["attention","关注度"],["keywords","关键词"],["updated","更新时间"]] as const;
const CLASS_COLUMNS=[["type","类型"],["attention","关注度"],["updated","更新时间"]] as const;
const PAGE_SIZE=30;

export function ResearchChildren({token,branch,items,data,onOpen,onMove,onCreateBranch}: {
  token:string;branch:boolean;items:Item[];data:Overview|null;onOpen:(item:Item)=>void;
  onMove:(items:Item[])=>void;onCreateBranch:()=>void;
}){
  const [query,setQuery]=useState("");
  const [status,setStatus]=useState("");
  const [decision,setDecision]=useState("");
  const [type,setType]=useState("");
  const [template,setTemplate]=useState("");
  const [order,setOrder]=useState("manual");
  const [layout,setLayout]=useState<"table"|"list">("table");
  const [columns,setColumns]=useState<string[]>(branch?["type","attention","updated"]:["score","status","decision","updated"]);
  const [selected,setSelected]=useState<string[]>([]);
  const [compare,setCompare]=useState<string[]|null>(null);
  const [page,setPage]=useState(0);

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
  const chosen=rows.filter(record=>selected.includes(record.id));
  const pageCount=Math.max(1,Math.ceil(rows.length/PAGE_SIZE));
  const index=Math.min(page,pageCount-1);
  const visible=rows.slice(index*PAGE_SIZE,(index+1)*PAGE_SIZE);
  const columnOptions=branch?CLASS_COLUMNS:TOPIC_COLUMNS;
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
    }
  }
  const check=(record:Item)=><input type="checkbox" aria-label={"选择 "+label(record)} checked={selected.includes(record.id)}
    onChange={event=>setSelected(ids=>event.target.checked?[...ids,record.id]:ids.filter(id=>id!==record.id))}/>;
  return <section aria-label={branch?"子分类列表":"具体选题列表"}>
    <div className="section-title"><h2>{branch?"子分类":"具体选题"}</h2>
      {branch&&<Button icon={Plus} onClick={onCreateBranch}>添加普通分类</Button>}</div>
    <div className="attachment-controls">
      <input type="search" aria-label={branch?"搜索子分类":"搜索具体选题"} placeholder="搜索名称、简介或关键词" value={query}
        onChange={event=>{setQuery(event.target.value);setPage(0);}}/>
      <label className="toolbar-label">排序<select value={order} onChange={event=>{setOrder(event.target.value);setPage(0);}}>
        <option value="manual">当前顺序</option><option value="title">名称</option><option value="updated">更新时间</option>
        {branch?<><option value="type">类型</option><option value="attention">关注度</option></>:
          <option value="score" disabled={!evaluations.comparable||!data}>当前评分</option>}
      </select></label>
      <div className="segmented" role="group" aria-label="子项布局">
        <button type="button" aria-pressed={layout==="table"} onClick={()=>setLayout("table")}>表格</button>
        <button type="button" aria-pressed={layout==="list"} onClick={()=>setLayout("list")}>列表</button>
      </div>
    </div>
    <div className="evaluation-controls">
      {branch?<label className="toolbar-label">分类类型<select value={type} onChange={event=>{setType(event.target.value);setPage(0);}}>
        <option value="">全部</option><option value="branch">普通分类</option><option value="direction">选题方向</option>
      </select></label>:<>
        <label className="toolbar-label">调研状态<select value={status} onChange={event=>{setStatus(event.target.value);setPage(0);}}>
          <option value="">全部</option>{Object.entries(researchStatus).map(([key,title])=><option key={key} value={key}>{title}</option>)}
        </select></label>
        <label className="toolbar-label">决策状态<select value={decision} onChange={event=>{setDecision(event.target.value);setPage(0);}}>
          <option value="">全部</option>{Object.entries(decisionStatus).map(([key,title])=><option key={key} value={key}>{title}</option>)}
        </select></label>
        {evaluations.templates.size>1&&<label className="toolbar-label">评分模板<select value={template} onChange={event=>{setTemplate(event.target.value);setPage(0);}}>
          <option value="">全部</option>{[...evaluations.templates].map(([key,title])=><option key={key} value={key}>{title}</option>)}
        </select></label>}
      </>}
      <Button disabled={!chosen.length} onClick={()=>onMove(chosen)}>移动已选</Button>
      {!branch&&<Button disabled={chosen.length<2||chosen.length>50} onClick={()=>setCompare(chosen.map(record=>record.id))}>比较已选 {chosen.length} 项</Button>}
    </div>
    {!branch&&!evaluations.comparable&&<p className="muted">筛选同一评分模板后可按当前评分排序。</p>}
    {layout==="table"&&<details className="research-columns"><summary>显示列</summary>
      <div className="evaluation-controls">{columnOptions.map(([name,title])=><label key={name}>
        <input type="checkbox" checked={columns.includes(name)} onChange={event=>setColumns(current=>
          event.target.checked?[...current,name]:current.filter(value=>value!==name))}/>{title}</label>)}</div>
    </details>}
    {!rows.length?<Empty icon={FolderTree} title={items.length?"没有匹配的记录":branch?"还没有子分类":"还没有具体选题"}/>:
      layout==="table"?<div className="compare-table"><table className="data-table"><thead><tr><th>选择</th><th>名称</th>
        {shownColumns.map(([name,title])=><th key={name}>{title}</th>)}</tr></thead><tbody>{visible.map(record=><tr key={record.id}>
          <td>{check(record)}</td><td><button type="button" onClick={()=>onOpen(record)}>{label(record)}</button></td>
          {shownColumns.map(([name])=><td key={name}>{value(record,name)}</td>)}
        </tr>)}</tbody></table></div>:<div className="record-list">{visible.map(record=><div className="record-row static" key={record.id}>
          {check(record)}<button type="button" className="record-detail-button" onClick={()=>onOpen(record)}>{label(record)}</button>
          <small>{branch?itemType(record):`${value(record,"status")} · ${scoreText(record)}`}</small>
        </div>)}</div>}
    {pageCount>1&&<div className="evaluation-controls"><Button disabled={index===0} onClick={()=>setPage(index-1)}>上一页</Button>
      <span className="muted">第 {index+1} 页 / {pageCount} 页</span>
      <Button disabled={index===pageCount-1} onClick={()=>setPage(index+1)}>下一页</Button></div>}
    {compare&&<ComparisonDialog token={token} ids={compare} onClose={()=>setCompare(null)}
      onSelect={record=>{setCompare(null);onOpen(record);}}/>}
  </section>;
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

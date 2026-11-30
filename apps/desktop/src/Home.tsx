import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowDownToLine, ArrowRight, BookOpen, Compass, FileText, Folder, GitFork, Plus, Sparkles, Target } from "lucide-react";
import { errorText, field, itemType, label, request, type ActiveWorkspace, type Item, type TreeEntry } from "./api";
import { Button, Empty } from "./components";
import type { CreateKind } from "./Library";

const BUCKETS={branch:"普通分类",direction:"选题方向",topic:"具体选题",unresearched:"未调研",needs_update:"待更新",attention:"关注与优先"} as const;
type Bucket=keyof typeof BUCKETS;
type ActivityRow={record:Item;path:string[]};
type Activity={modified:ActivityRow[];visited:ActivityRow[];reference_count:number};
const PAGE_SIZE=20;

export function visibleResearchTree(tree:TreeEntry[]) {
  const known=new Map(tree.map(row=>[row.record.id,row.record]));
  const hidden=new Set<string>();
  for(const {record} of tree){
    if(record.archived_at||record.deleted_at)hidden.add(record.id);
  }
  return tree.filter(({record})=>{
    const seen=new Set<string>();
    let current:Item|undefined=record;
    while(current&&!seen.has(current.id)){
      if(hidden.has(current.id)){hidden.add(record.id);return false;}
      seen.add(current.id);
      current=current.scope_id?known.get(current.scope_id):undefined;
    }
    return true;
  });
}

export function Home({workspace,tree,visitedIds,epoch,loading,onLibrary,onReferences,onSelect,onCreate,onImport,onMap,onPrompts,onSample}: {
  workspace:ActiveWorkspace;tree:TreeEntry[];visitedIds:string[];epoch:number;loading:boolean;
  onLibrary:()=>void;onReferences:()=>void;onSelect:(item:Item)=>void;onCreate:(kind:CreateKind)=>void;
  onImport:()=>void;onMap:()=>void;onPrompts:()=>void;
  onSample:()=>void;
}) {
  const [activity,setActivity]=useState<Activity|null>(null);
  const [failure,setFailure]=useState("");
  const [attempt,setAttempt]=useState(0);
  const [activityMode,setActivityMode]=useState<"modified"|"visited">("modified");
  const [bucket,setBucket]=useState<Bucket|null>(null);
  const [query,setQuery]=useState("");
  const [shown,setShown]=useState(PAGE_SIZE);
  const list=useRef<HTMLElement>(null);
  const token=workspace.token;

  useEffect(()=>{
    let active=true;
    setFailure("");
    void request<Activity>(token,"workspace home-activity",{visited_ids:visitedIds})
      .then(result=>{if(active)setActivity(result);})
      .catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[attempt,epoch,token,visitedIds]);

  useEffect(()=>{if(bucket)list.current?.scrollIntoView({block:"nearest"});},[bucket]);

  const {buckets,byId}=useMemo(()=>{
    const visible=visibleResearchTree(tree);
    const buckets:Record<Bucket,Item[]>={branch:[],direction:[],topic:[],unresearched:[],needs_update:[],attention:[]};
    for(const {record} of visible){
      if(record.kind==="category"&&field(record,"role")==="branch"){
        buckets.branch.push(record);
        continue;
      }
      if(record.kind!=="topic"&&(record.kind!=="category"||field(record,"role")!=="direction"))continue;
      buckets[record.kind==="topic"?"topic":"direction"].push(record);
      const status=field(record,"research_status","unresearched");
      if(status==="unresearched"||status==="needs_update")buckets[status].push(record);
      if(field(record,"attention")==="high"||["watching","prioritized"].includes(field(record,"decision_status"))) {
        buckets.attention.push(record);
      }
    }
    return {buckets,byId:new Map(visible.map(({record})=>[record.id,record]))};
  },[tree]);

  function pickBucket(key:Bucket){setBucket(key);setQuery("");setShown(PAGE_SIZE);}
  const term=query.trim().normalize("NFKC").toLocaleLowerCase();
  const filtered=bucket?buckets[bucket].filter(record=>!term||[label(record),field(record,"summary")]
    .some(value=>value.normalize("NFKC").toLocaleLowerCase().includes(term))):[];
  function row(record:Item):ActivityRow {
    const seen=new Set<string>();
    const path:string[]=[];
    let current:Item|undefined=record;
    while(current&&!seen.has(current.id)){
      path.push(label(current));seen.add(current.id);
      current=current.scope_id?byId.get(current.scope_id):undefined;
    }
    return {record,path:path.reverse()};
  }

  return <main className="general-page home-page">
    <header className="home-header"><h1>{workspace.info.name}</h1>
      <Button variant="primary" icon={Compass} onClick={onLibrary}>打开选题库</Button></header>
    <div className="page-actions home-actions" role="group" aria-label="首页快捷入口">
      <Button icon={Plus} onClick={()=>onCreate("branch")}>新建分类</Button>
      <Button icon={Plus} onClick={()=>onCreate("direction")}>新建方向</Button>
      <Button icon={Plus} onClick={()=>onCreate("topic")}>新建选题</Button>
      <Button icon={ArrowDownToLine} onClick={onImport}>导入数据包</Button>
      <Button icon={GitFork} onClick={onMap}>科研地图</Button>
      <Button icon={Sparkles} onClick={onPrompts}>提示词库</Button>
      {!loading && tree.length === 0 && activity?.reference_count === 0 &&
        <Button icon={BookOpen} onClick={onSample}>创建示例工作区</Button>}
    </div>
    <div className="stat-grid home-stats">
      {([["branch",Folder],["direction",Target],["topic",FileText]] as const).map(([key,Icon])=>
        <button type="button" key={key} aria-pressed={bucket===key} onClick={()=>pickBucket(key)}>
          <span><Icon size={19}/>{BUCKETS[key]}</span><strong>{loading&&!tree.length?"…":buckets[key].length.toLocaleString()}</strong>
          <ArrowRight size={17}/>
        </button>)}
      <button type="button" onClick={onReferences}><span><BookOpen size={19}/>参考文献</span>
        <strong>{activity?.reference_count.toLocaleString()??"…"}</strong><ArrowRight size={17}/></button>
    </div>
    <div className="home-grid">
      <section className="surface">
        <div className="section-title"><h2>调研待办</h2></div>
        {(["unresearched","needs_update","attention"] as const).map(key=><button type="button" key={key}
          className={"recent-row"+(bucket===key?" selected":"")} aria-pressed={bucket===key} onClick={()=>pickBucket(key)}>
          <Target size={17}/><span>{BUCKETS[key]}</span><strong>{loading&&!tree.length?"…":buckets[key].length.toLocaleString()}</strong><ArrowRight size={15}/>
        </button>)}
      </section>
      <section className="surface">
        <div className="section-title"><h2>工作区活动</h2>
          <div className="segmented" role="group" aria-label="工作区活动范围">
            <button type="button" aria-pressed={activityMode==="modified"} onClick={()=>setActivityMode("modified")}>最近修改</button>
            <button type="button" aria-pressed={activityMode==="visited"} onClick={()=>setActivityMode("visited")}>最近访问</button>
          </div>
        </div>
        {failure?<div><p className="form-error" role="alert">{failure}</p><Button onClick={()=>setAttempt(value=>value+1)}>重试活动列表</Button></div>
          :activity?.[activityMode].length?<HomeRows rows={activity[activityMode]} onSelect={onSelect}/>
          :<Empty icon={FileText} title={activity?(activityMode==="visited"?"暂无访问记录":"暂无修改记录"):"正在读取活动"}/>}
      </section>
    </div>
    {bucket&&<section ref={list} className="surface home-filtered" aria-label={BUCKETS[bucket]+"列表"}>
      <div className="section-title"><h2>{BUCKETS[bucket]}</h2><Button onClick={()=>setBucket(null)}>关闭列表</Button></div>
      <div className="attachment-controls">
        <input type="search" aria-label="搜索筛选结果" placeholder="搜索名称或简介" value={query}
          onChange={event=>{setQuery(event.target.value);setShown(PAGE_SIZE);}}/>
        <small className="muted">{filtered.length.toLocaleString()} 条记录</small>
      </div>
      {filtered.length?<HomeRows rows={filtered.slice(0,shown).map(row)} onSelect={onSelect}/>
        :<Empty icon={FileText} title={term?"没有匹配的记录":"此范围暂无记录"}/>}
      {shown<filtered.length&&<Button onClick={()=>setShown(value=>value+PAGE_SIZE)}>加载更多</Button>}
    </section>}
  </main>;
}

function HomeRows({rows,onSelect}:{rows:ActivityRow[];onSelect:(item:Item)=>void}) {
  return <div className="record-list">{rows.map(({record,path})=><button type="button" className="recent-row" key={record.id}
    onClick={()=>onSelect(record)}>
    <FileText size={17}/><span><strong>{label(record)}</strong>
      <small>{[itemType(record),...path.slice(0,-1)].join(" · ")}</small></span><ArrowRight size={16}/>
  </button>)}</div>;
}

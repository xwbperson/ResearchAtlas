import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type PointerEvent } from "react";
import { BookOpen, ChevronDown, ChevronRight, Download, FileText, Folder, GitFork, Hash, LocateFixed, Maximize2, Paperclip, Search, Target, ZoomIn, ZoomOut } from "lucide-react";
import { errorCode, errorText, field, label, readTreeSnapshot, request, researchStatus, saveMapImage, type GraphEdge, type ResearchGraph,
  type Item, type List, type SearchHit, type TreeEntry } from "./api";
import { Button, Empty, Modal, Pagination } from "./components";
import type { EvaluationOverview } from "./Evaluation";
import { layoutScene, projectTree, projectKeywords, topicTotals, treeNodeExpanded } from "./mapScene";
import { MAP_NODE_HEIGHT, MAP_NODE_WIDTH, isMapItem, mapEdgePath, mapImage, mapNodeColor, mapNodeTitle, mapNodeType,
  type MapDirection, type MapRecord, type MapView } from "./mapImage";
import { treePathLabels } from "./treePaths";

const LIMITS = [50,100,200,500,1000];
const LEVELS = [1,2,3,4,8,20];
const NODE_PAGE_SIZE = 25;
const RELATIONS:Record<string,string> = {
  related_to:"相关研究",secondary_direction:"交叉方向",secondary_category:"交叉分类",
  reference_link:"引用文献",resource_link:"关联科研资源",depends_on:"研究依赖",attachment_link:"附件引用",
};
const NODE_KINDS = [["category","分类及方向"],["topic","具体选题"],["section","调研板块"],
  ["reference","参考文献"],["resource","科研资源"],["attachment","附件"]] as const;
const DEFAULT_NODES = NODE_KINDS.map(([key])=>key).filter(key=>key!=="attachment");
interface MapPreferences {
  mode:"tree"|"graph";root:string;levels:number;hops:number;limit:number;relation:string;includeAttachments:boolean;
  direction:MapDirection;includeArchived:boolean;badges:boolean;counts:boolean;keywords:boolean;nodeKinds:string[];
}
const EMPTY_VIEW:MapView={nodes:[],edges:[],hidden:0};
const NO_TREE:TreeEntry[]=[];
const NO_POSITIONS=new Map<string,{x:number;y:number}>();
type NodeDrag={id:string;pointer:number;x:number;y:number;origin:{x:number;y:number};moved:boolean};

function readMapPreferences(workspaceId: string) {
  const defaults:MapPreferences={mode:"tree",root:"",levels:3,hops:2,limit:200,relation:"",includeAttachments:false,
    direction:"horizontal",includeArchived:false,badges:false,counts:false,keywords:false,nodeKinds:DEFAULT_NODES};
  try {
    const raw = localStorage.getItem(`researchatlas.map.${workspaceId}`);
    if (!raw) return defaults;
    const value: unknown = JSON.parse(raw);
    if (!value || typeof value !== "object") return defaults;
    const settings = value as Partial<typeof defaults>;
    const includeAttachments = settings.includeAttachments === true;
    const relation = typeof settings.relation === "string" && Object.hasOwn(RELATIONS,settings.relation) &&
      (settings.relation !== "attachment_link" || includeAttachments) ? settings.relation : defaults.relation;
    return {
      mode: settings.mode === "graph" ? "graph" as const : defaults.mode,
      root: typeof settings.root === "string" ? settings.root : defaults.root,
      levels: LEVELS.find(value => value === settings.levels) ?? defaults.levels,
      hops: [1,2,3].find(value => value === settings.hops) ?? defaults.hops,
      limit: LIMITS.find(value => value === settings.limit) ?? defaults.limit,
      relation, includeAttachments,
      direction:settings.direction==="vertical"?"vertical":"horizontal",
      includeArchived:settings.includeArchived===true,badges:settings.badges===true,
      counts:settings.counts===true,keywords:settings.keywords===true,
      nodeKinds:Array.isArray(settings.nodeKinds)?DEFAULT_NODES.filter(kind=>settings.nodeKinds!.includes(kind)):DEFAULT_NODES,
    } satisfies MapPreferences;
  } catch { return defaults; }
}

export function ResearchMap({token,workspaceId,workspaceName,epoch,initialRoot,initialArchived,onSelect}: {
  token:string;workspaceId:string;workspaceName:string;epoch:number;initialRoot:Item|null;initialArchived:boolean;
  onSelect:(item:Item,revealArchived:boolean)=>void;
}) {
  const [initial]=useState(()=>readMapPreferences(workspaceId));
  const [mode,setMode]=useState(initialRoot?"graph":initial.mode);
  const [selectedRoot,setSelectedRoot]=useState(initialRoot?.id??initial.root);
  const [levels,setLevels]=useState(initial.levels);
  const [overviewLevels,setOverviewLevels]=useState(1);
  const [hops,setHops]=useState(initial.hops);
  const [scale,setScale]=useState(1);
  const [zoom,setZoom]=useState<number|"fit"|"readable">(initialRoot||initial.mode==="graph"?1:"readable");
  const [query,setQuery]=useState("");
  const [pickingNode,setPickingNode]=useState(false);
  const [searchCursors,setSearchCursors]=useState<(string|null)[]>([null]);
  const [searchPage,setSearchPage]=useState<{key:string;data?:List<SearchHit>;error?:string}|null>(null);
  const [relation,setRelation]=useState(initial.relation);
  const [limit,setLimit]=useState(initial.limit);
  const [includeAttachments,setIncludeAttachments]=useState(initial.includeAttachments);
  const [direction,setDirection]=useState(initial.direction);
  const [includeArchived,setIncludeArchived]=useState(initialArchived||initial.includeArchived||!!initialRoot?.archived_at);
  const [nodeKinds,setNodeKinds]=useState(initial.nodeKinds);
  const [badges,setBadges]=useState(initial.badges);
  const [counts,setCounts]=useState(initial.counts);
  const [keywords,setKeywords]=useState(initial.keywords);
  const [treeData,setTreeData]=useState<{archived:boolean;items:TreeEntry[]}|null>(null);
  const treeStamp=useRef<{token:string;stamp:string}|null>(null);
  const [treeFailure,setTreeFailure]=useState("");
  const [retry,setRetry]=useState(0);
  const [scores,setScores]=useState<{key:string;items:EvaluationOverview[];error?:string}|null>(null);
  const [graph,setGraph]=useState<{key:string;data:ResearchGraph}|null>(null);
  const [graphFailure,setGraphFailure]=useState("");
  const [failure,setFailure]=useState("");
  const [notice,setNotice]=useState("");
  const [saving,setSaving]=useState(false);
  const [imageFormat,setImageFormat]=useState<"svg"|"png">("svg");
  const [focusedId,setFocusedId]=useState<string|null>(null);
  const [edgeId,setEdgeId]=useState<string|null>(null);
  const [manualPositions,setManualPositions]=useState(()=>new Map<string, Map<string,{x:number;y:number}>>());
  const [expanded,setExpanded]=useState(()=>new Map<string,boolean>());
  const [locating,setLocating]=useState<string|null>(null);
  const canvas=useRef<HTMLDivElement>(null);
  const dragging=useRef<number|null>(null);
  const nodeDrag=useRef<NodeDrag|null>(null);
  const suppressClick=useRef<string|null>(null);
  const tree=treeData?.archived===includeArchived?treeData.items:NO_TREE;
  const paths=useMemo(()=>treePathLabels(tree),[tree]);
  const treeRecords=useMemo(()=>new Map(tree.map(({record})=>[record.id,record])),[tree]);
  const chosenRoot=treeRecords.get(selectedRoot);
  const root=mode==="graph" ? selectedRoot || tree.find(({record})=>record.fields.role==="direction")?.record.id || tree[0]?.record.id || "" : chosenRoot?.id??"";
  const depthLimit=root?levels:overviewLevels;
  const workspaceRoot="workspace:"+workspaceId;
  const graphKey=JSON.stringify([root,hops,limit,includeAttachments,relation,includeArchived,nodeKinds,epoch]);
  const layoutKey=JSON.stringify([mode,root,direction]);
  const treeBranches=useMemo(()=>{
    const groups=new Map<string|null,TreeEntry[]>();
    for(const node of tree){
      const list=groups.get(node.record.scope_id)??[];
      list.push(node);groups.set(node.record.scope_id,list);
    }
    return groups;
  },[tree]);
  useEffect(()=>{
    try { localStorage.setItem(`researchatlas.map.${workspaceId}`,JSON.stringify({
      mode,root:selectedRoot,levels,hops,limit,relation,includeAttachments,direction,includeArchived,badges,counts,keywords,nodeKinds,
    })); }
    catch { /* The map remains usable when application preferences cannot be written. */ }
  },[workspaceId,mode,selectedRoot,levels,hops,limit,relation,includeAttachments,direction,includeArchived,badges,counts,keywords,nodeKinds]);
  useEffect(()=>{
    let active=true;setTreeFailure("");
    void readTreeSnapshot(token,includeArchived,treeStamp.current?.token===token?treeStamp.current.stamp:null).then(snapshot=>{
      if(active&&snapshot.items){
        treeStamp.current={token,stamp:snapshot.stamp};
        setTreeData({archived:includeArchived,items:snapshot.items});
      }
    }).catch(error=>{if(active)setTreeFailure(errorText(error));});
    return()=>{active=false;};
  },[token,epoch,includeArchived,retry]);
  useEffect(()=>{
    if(mode!=="graph"||!root)return;
    let active=true;
    setGraph(null);setGraphFailure("");
    void request<ResearchGraph>(token,"relation graph",{root,hops,limit,include_attachments:includeAttachments,
      include_archived:includeArchived,node_types:includeAttachments?[...nodeKinds,"attachment"]:nodeKinds,
      relation_types:relation?[relation]:[]}).then(data=>{
      if(active)setGraph({key:graphKey,data});
    }).catch(error=>{
      if(!active)return;
      if(selectedRoot===root&&["RECORD_NOT_FOUND","INVALID_INPUT"].includes(errorCode(error))){
        setSelectedRoot("");setFocusedId(null);setEdgeId(null);setLocating(null);
        setFailure("原中心节点当前不可显示，已返回默认范围。");
      }else setGraphFailure(errorText(error));
    });
    return()=>{active=false;};
  },[graphKey,hops,includeAttachments,includeArchived,nodeKinds,limit,mode,relation,root,selectedRoot,token,retry]);

  const term=query.trim();
  const searchCursor=searchCursors.at(-1)??null;
  const searchKey=JSON.stringify([token,epoch,term,searchCursor,includeArchived,includeAttachments,retry]);
  const matchesPage=searchPage?.key===searchKey?searchPage:null;
  const nextSearchCursor=matchesPage?.data?.next_cursor??null;
  useEffect(()=>{
    if(mode!=="graph"||!term)return;
    let active=true;
    const timer=window.setTimeout(()=>{
      void request<List<SearchHit>>(token,"search query",{
        query:term, kinds:includeAttachments?[...DEFAULT_NODES,"attachment"]:DEFAULT_NODES,
        cursor:searchCursor, limit:25, include_archived:includeArchived,
      }).then(data=>{if(active)setSearchPage({key:searchKey,data});})
        .catch(error=>{if(active)setSearchPage({key:searchKey,error:errorText(error)});});
    },180);
    return()=>{active=false;window.clearTimeout(timer);};
  },[mode,term,token,searchCursor,includeArchived,includeAttachments,searchKey]);

  const view=useMemo<MapView>(()=>{
    if(mode==="graph"){
      if(graph?.key!==graphKey)return EMPTY_VIEW;
      return keywords?projectKeywords(graph.data,limit):graph.data;
    }
    return projectTree(treeBranches,chosenRoot,{id:workspaceRoot,title:workspaceName},depthLimit,limit,expanded);
  },[expanded,graph,graphKey,depthLimit,limit,mode,chosenRoot,treeBranches,keywords,workspaceRoot,workspaceName]);
  const positions=manualPositions.get(layoutKey)??NO_POSITIONS;
  const layout=useMemo(()=>layoutScene(view,direction,positions),[view,direction,positions]);
  useLayoutEffect(()=>{
    if(typeof zoom==="number"){setScale(zoom);return;}
    const viewport=canvas.current;
    if(!viewport||!layout.width||!layout.height)return;
    const adjust=()=>{
      const fit=Math.min(Math.max(1,viewport.clientWidth-36)/layout.width,Math.max(1,viewport.clientHeight-36)/layout.height);
      setScale(Math.min(1,zoom==="fit"?fit:Math.max(.72,fit)));
    };
    adjust();
    const observer=new ResizeObserver(adjust);
    observer.observe(viewport);
    return()=>observer.disconnect();
  },[layout.width,layout.height,zoom]);
  const totals=useMemo(()=>counts&&mode==="tree"?topicTotals(tree):new Map<string,number>(),[counts,mode,tree]);
  const scoredOwners=useMemo(()=>{
    const owners={direction:[] as string[],topic:[] as string[]};
    if(badges)for(const {record} of view.nodes){
      if(!isMapItem(record)||!record.fields.current_evaluation_id)continue;
      if(record.kind==="category"&&record.fields.role==="direction")owners.direction.push(record.id);
      if(record.kind==="topic")owners.topic.push(record.id);
    }
    return owners;
  },[badges,view]);
  const scoreKey=JSON.stringify([token,epoch,retry,scoredOwners]);
  useEffect(()=>{
    const scopes=Object.entries(scoredOwners).filter(([,ids])=>ids.length>0);
    if(!scopes.length)return;
    let active=true;
    void Promise.all(scopes.map(([role,owner_ids])=>request<EvaluationOverview[]>(token,"evaluation overview",{role,owner_ids})))
      .then(lists=>{if(active)setScores({key:scoreKey,items:lists.flat()});})
      .catch(error=>{if(active)setScores({key:scoreKey,items:[],error:errorText(error)});});
    return()=>{active=false;};
  },[scoredOwners,scoreKey,token]);
  const currentScores=scores?.key===scoreKey?scores:null;
  const scoreFailure=currentScores?.error??"";
  const scoreById=useMemo(()=>new Map(currentScores?.items.map(score=>[score.id,score.summary])),[currentScores]);
  const nodeLabels=useMemo(()=>{
    const result=new Map<string,string[]>();
    for(const {record} of view.nodes){
      if(!isMapItem(record))continue;
      const score=scoreById.get(record.id);
      const tags=[
        counts&&mode==="tree"&&record.kind==="category"?`${totals.get(record.id)??0} 个选题`:"",
        badges&&(record.kind==="category"||record.kind==="topic")?researchStatus[field(record,"research_status")]??"未调研":"",
        badges&&score?.score!=null?score.score.toFixed(2):badges&&score?.partial_score!=null?"部分评分":"",
      ].filter(Boolean);
      if(tags.length)result.set(record.id,tags);
    }
    return result;
  },[view,counts,mode,totals,badges,scoreById]);
  const records=useMemo(()=>new Map(view.nodes.map(({record})=>[record.id,record])),[view.nodes]);
  const rootRecord=records.get(root)??treeRecords.get(root);
  const currentFocus=focusedId?records.get(focusedId)??null:null;
  const activeEdge=edgeId?view.edges.find(edge=>edge.id===edgeId)??null:null;
  const neighbors=useMemo(()=>{
    if(activeEdge)return new Set([activeEdge.from,activeEdge.to]);
    if(mode!=="graph"||!currentFocus)return null;
    const ids=new Set([currentFocus.id]);
    for(const edge of view.edges){
      if(edge.from===currentFocus.id)ids.add(edge.to);
      if(edge.to===currentFocus.id)ids.add(edge.from);
    }
    return ids;
  },[activeEdge,currentFocus,mode,view.edges]);

  useEffect(()=>{
    if(!locating)return;
    const position=layout.positions.get(locating);
    const found=view.nodes.find(({record})=>record.id===locating);
    if(position&&found){
      canvas.current?.scrollTo({left:Math.max(0,position.x*scale-30),top:Math.max(0,position.y*scale-30),behavior:"instant"});
      setFocusedId(found.record.id);setEdgeId(null);
      setLocating(null);
    }
  },[layout,locating,scale,view.nodes]);

  function locate() {
    setFailure("");
    const match=view.nodes.find(({record})=>normalizeMapText(mapNodeTitle(record)).includes(normalizeMapText(query)));
    if(match){setLocating(match.record.id);return;}
    const target=matchesPage?.data?.items[0];
    if(target)locateGraphNode(target.record.id);
    else if(matchesPage?.data)setFailure("未找到匹配节点");
  }

  function locateGraphNode(id:string) {
    setFailure("");
    if(!records.has(id))chooseRoot(id);
    setLocating(id);
  }

  async function exportImage(){
    if(!view.nodes.length||saving)return;
    setSaving(true);setFailure("");setNotice("");
    try {
      const title=mode==="tree"?"分类思维导图":"科研关系图谱";
      const image=await mapImage(view,{...layout,labels:nodeLabels},title,imageFormat);
      if(await saveMapImage(token,imageFormat,image))setNotice("已导出科研地图图片");
    }catch(error){setFailure(errorText(error));}
    finally{setSaving(false);}
  }

  function chooseRoot(id:string) {
    setSelectedRoot(id);setFocusedId(null);setEdgeId(null);setLocating(null);setFailure("");
    if(mode==="tree"){
      setExpanded(new Map());setZoom("readable");
      if(!id)setOverviewLevels(1);
      canvas.current?.scrollTo(0,0);
    }
  }

  function switchMode(next:"tree"|"graph") {
    if(mode===next)return;
    setSearchCursors([null]);
    setMode(next);setFocusedId(null);setEdgeId(null);setLocating(null);setFailure("");
    setExpanded(new Map());setZoom(next==="tree"?"readable":1);
    canvas.current?.scrollTo(0,0);
  }

  function returnToRoot() {
    const target=root||workspaceRoot;
    if(records.has(target)){setLocating(target);return;}
    canvas.current?.scrollTo({left:0,top:0,behavior:"instant"});
    setFocusedId(null);setEdgeId(null);
  }

  function openRecord(record:MapRecord) {
    if(isMapItem(record))onSelect(record,includeArchived);
  }

  function startNodeDrag(event:PointerEvent<HTMLButtonElement>,id:string) {
    if(event.button!==0)return;
    const origin=layout.positions.get(id);
    if(!origin)return;
    suppressClick.current=null;
    event.currentTarget.setPointerCapture(event.pointerId);
    nodeDrag.current={id,pointer:event.pointerId,x:event.clientX,y:event.clientY,origin,moved:false};
  }

  function moveNode(event:PointerEvent<HTMLButtonElement>) {
    const drag=nodeDrag.current;
    if(!drag||drag.pointer!==event.pointerId)return;
    const dx=event.clientX-drag.x,dy=event.clientY-drag.y;
    if(!drag.moved&&Math.hypot(dx,dy)<5)return;
    event.preventDefault();
    drag.moved=true;
    const position={x:Math.max(8,drag.origin.x+dx/scale),y:Math.max(8,drag.origin.y+dy/scale)};
    setManualPositions(previous=>{
      const next=new Map(previous);
      const placed=new Map(next.get(layoutKey));
      placed.set(drag.id,position);next.set(layoutKey,placed);
      return next;
    });
  }

  function endNodeDrag(event:PointerEvent<HTMLButtonElement>) {
    if(nodeDrag.current?.pointer!==event.pointerId)return;
    if(nodeDrag.current.moved)suppressClick.current=nodeDrag.current.id;
    nodeDrag.current=null;
  }

  const hasCurrentTree=treeData?.archived===includeArchived;
  const pendingGraph=mode==="graph"&&!!root&&graph?.key!==graphKey&&!graphFailure;
  const connected=currentFocus?view.edges.filter(edge=>edge.from===currentFocus.id||edge.to===currentFocus.id):[];

  return <main className="general-page">
    <header className="page-header"><div><h1>科研地图</h1></div>
      <div className="segmented">
        <button type="button" aria-pressed={mode==="tree"} onClick={()=>switchMode("tree")}>分类思维导图</button>
        <button type="button" aria-pressed={mode==="graph"} onClick={()=>switchMode("graph")}>科研关系图谱</button>
      </div>
    </header>
    <div className="map-navigation">
      {mode==="tree"?<MapBreadcrumbs root={root} records={treeRecords} home="工作区总览" onNavigate={chooseRoot}/>:
        <div className="map-graph-center"><span className="muted">中心节点</span> {rootRecord?mapNodeTitle(rootRecord):"—"}</div>}
      <Button icon={Search} disabled={!tree.length} onClick={()=>setPickingNode(true)}>{mode==="tree"?"浏览或搜索节点":"选择中心节点"}</Button>
    </div>
    {pickingNode&&<MapNodePicker tree={tree} branches={treeBranches} records={treeRecords} paths={paths} root={chosenRoot?.id??""}
      onClose={()=>setPickingNode(false)} onChoose={id=>{chooseRoot(id);setPickingNode(false);}}/>}
    <div className="evaluation-controls">
      {mode==="graph"&&<form className="toolbar" onSubmit={event=>{event.preventDefault();locate();}}>
        <Search size={17}/><input value={query} placeholder="查找文献、资源或科研对象" aria-label="查找图中节点" onChange={event=>{
          setQuery(event.target.value);setSearchCursors([null]);setFailure("");
        }}/>
        <Button type="submit" disabled={!query.trim()}>定位</Button>
      </form>}
      {mode==="tree" ? <label className="toolbar-label">展开层级<select value={depthLimit} onChange={event=>{
        const depth=Number(event.target.value);
        if(root)setLevels(depth);else setOverviewLevels(depth);
        setExpanded(new Map());
      }}>
        {LEVELS.map(depth=><option key={depth}>{depth}</option>)}
      </select></label> : <>
        <label className="toolbar-label">跳数<select value={hops} onChange={event=>setHops(Number(event.target.value))}>
          {[1,2,3].map(depth=><option key={depth}>{depth}</option>)}
        </select></label>
        <label className="toolbar-label">关联类型<select value={relation} onChange={event=>setRelation(event.target.value)}>
          <option value="">全部</option>
          {Object.entries(RELATIONS).filter(([key])=>includeAttachments||key!=="attachment_link")
            .map(([key,title])=><option value={key} key={key}>{title}</option>)}
        </select></label>
        <label className="check-field"><input type="checkbox" checked={includeAttachments} onChange={event=>{
          setIncludeAttachments(event.target.checked);setSearchCursors([null]);
          if(!event.target.checked&&relation==="attachment_link")setRelation("");
        }}/>显示附件</label>
      </>}
      <label className="toolbar-label">节点上限<select value={limit} onChange={event=>setLimit(Number(event.target.value))}>
        {LIMITS.map(value=><option key={value}>{value}</option>)}
      </select></label>
      <label className="toolbar-label">布局<select value={direction}
        onChange={event=>{setDirection(event.target.value==="vertical"?"vertical":"horizontal");canvas.current?.scrollTo(0,0);}}>
        <option value="horizontal">横向</option><option value="vertical">纵向</option></select></label>
      <label className="check-field"><input type="checkbox" checked={includeArchived} onChange={event=>{
        setIncludeArchived(event.target.checked);setSearchCursors([null]);setLocating(null);setFailure("");
      }}/>包含归档</label>
      <div className="map-zoom" role="group" aria-label="画布缩放">
        <Button icon={ZoomOut} aria-label="缩小" onClick={()=>setZoom(scale/1.2)} disabled={!view.nodes.length||scale<=.001}/>
        <Button aria-label="实际大小" title="恢复实际大小" onClick={()=>setZoom(1)} disabled={!view.nodes.length}>
          {scale<.01?"<1%":`${Math.round(scale*100)}%`}
        </Button>
        <Button icon={ZoomIn} aria-label="放大" onClick={()=>setZoom(Math.min(2,scale*1.2))} disabled={!view.nodes.length||scale>=2}/>
      </div>
      <Button icon={Maximize2} disabled={!view.nodes.length} onClick={()=>{
        setZoom("fit");
        canvas.current?.scrollTo(0,0);
      }}>适应画布</Button>
      <Button icon={LocateFixed} aria-label="定位中心节点" title="定位中心节点" disabled={!view.nodes.length} onClick={returnToRoot}/>
      {!!positions.size&&<Button onClick={()=>setManualPositions(previous=>{
        const next=new Map(previous);next.delete(layoutKey);return next;
      })}>重置节点位置</Button>}
      <label className="toolbar-label">图片格式<select value={imageFormat} disabled={saving} onChange={event=>setImageFormat(event.target.value==="png"?"png":"svg")}>
        <option value="svg">SVG</option><option value="png">PNG</option>
      </select></label>
      <Button icon={Download} disabled={saving||!view.nodes.length} onClick={()=>void exportImage()}>{saving?"正在生成图片":"导出当前范围"}</Button>
    </div>
    {mode==="graph"&&term&&<section className="surface map-search-results" aria-label="工作区图谱搜索结果">
      {matchesPage?.error?<div className="inline-alert" role="alert"><p>{matchesPage.error}</p>
        <Button onClick={()=>setRetry(count=>count+1)}>重试搜索</Button></div>
        : !matchesPage?.data?<p className="muted" role="status">正在搜索工作区</p>
        : matchesPage.data.items.length===0?<p className="muted" role="status">工作区中没有匹配的图谱对象</p>
        : <div className="map-search-list">{matchesPage.data.items.map(({record,path,archived})=>
          <button type="button" key={record.id} className="recent-row" onClick={()=>locateGraphNode(record.id)}>
            <Search size={16}/><span><strong>{mapNodeTitle(record)}</strong>
              <small>{[mapNodeType(record),path.slice(0,-1).join(" / "),archived?"已归档":""].filter(Boolean).join(" · ")}</small></span>
          </button>)}</div>}
      {matchesPage?.data&&(searchCursors.length>1||nextSearchCursor)&&<nav className="pagination" aria-label="图谱搜索分页">
        <Button disabled={searchCursors.length===1} onClick={()=>setSearchCursors(searchCursors.slice(0,-1))}>上一页</Button>
        <span className="muted">第 {searchCursors.length} 页</span>
        <Button disabled={!nextSearchCursor} onClick={()=>{if(nextSearchCursor)setSearchCursors([...searchCursors,nextSearchCursor]);}}>下一页</Button>
      </nav>}
    </section>}
    <details className="map-options"><summary>可见节点与标签</summary>
      <div className="evaluation-controls">
        {mode==="graph"&&NODE_KINDS.filter(([key])=>key!=="attachment").map(([key,title])=>
          <label className="check-field" key={key}><input type="checkbox" checked={nodeKinds.includes(key)}
            onChange={event=>{
              const enabled=event.target.checked;
              setNodeKinds(previous=>enabled?[...previous,key]:previous.filter(kind=>kind!==key));
            }}/>{title}</label>)}
        {mode==="graph"&&<label className="check-field"><input type="checkbox" checked={keywords}
          onChange={event=>setKeywords(event.target.checked)}/>显示可见节点的共同关键词</label>}
        {mode==="tree"&&<label className="check-field"><input type="checkbox" checked={counts}
          onChange={event=>setCounts(event.target.checked)}/>显示下属选题数量</label>}
        <label className="check-field"><input type="checkbox" checked={badges}
          onChange={event=>setBadges(event.target.checked)}/>显示调研状态与评分</label>
      </div>
    </details>
    {(treeFailure||mode==="graph"&&graphFailure||scoreFailure&&badges)&&<div className="inline-alert" role="alert">
      <p>{treeFailure||(mode==="graph"?graphFailure:"")||scoreFailure}</p><Button onClick={()=>setRetry(value=>value+1)}>重新读取</Button>
    </div>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    {notice&&<p className="quiet-note" role="status">{notice}</p>}
    {view.nodes.length>0&&<p className="map-node-count muted" role="status">
      显示 {view.nodes.filter(({record})=>record.kind!=="workspace").length.toLocaleString()} 个节点
      {view.hidden>0&&` · ${view.hidden.toLocaleString()} 个${mode==="graph"?"或更多":""}节点因上限未显示。${mode==="tree"?"可浏览或搜索节点，单独查看分支。":""}`}
    </p>}
    <div className={"map-workspace"+(activeEdge||currentFocus?" with-inspector":"")}>
    {view.nodes.length ? <div ref={canvas} className="map-canvas research-canvas" tabIndex={0} aria-label="科研地图画布"
      onPointerDown={event=>{
        if(event.button!==0||!(event.target instanceof Element)||event.target.closest("button,[data-map-edge]"))return;
        event.currentTarget.setPointerCapture(event.pointerId);dragging.current=event.pointerId;
      }}
      onPointerMove={event=>{
        if(dragging.current===event.pointerId){event.currentTarget.scrollLeft-=event.movementX;event.currentTarget.scrollTop-=event.movementY;}
      }}
      onPointerUp={()=>{dragging.current=null;}} onPointerCancel={()=>{dragging.current=null;}} onLostPointerCapture={()=>{dragging.current=null;}}>
      <div className="map-scene" style={{width:layout.width,height:layout.height,zoom:scale}}>
        <svg className="map-edges" aria-hidden="true" width={layout.width} height={layout.height}>
          {view.edges.map(edge=>{
            const source=layout.positions.get(edge.from),target=layout.positions.get(edge.to);
            if(!source||!target)return null;
            const related=activeEdge?edge.id===activeEdge.id:edge.from===currentFocus?.id||edge.to===currentFocus?.id;
            const emphasis=neighbors?(related?"map-emphasis":"map-dim"):"";
            const geometry=mapEdgePath(source,target,direction);
            return <g key={edge.id} className={emphasis} data-map-edge onClick={()=>setEdgeId(current=>current===edge.id?null:edge.id)}>
              <title>{edge.note||edgeLabel(edge)}</title>
              <path d={geometry} className={"map-edge-line"+(edge.kind==="keyword"?" map-derived-edge":"")}/>
              <path d={geometry} className="map-edge-hit"/>
            </g>;
          })}
        </svg>
        {view.nodes.map(({record,depth})=>{
          const place=layout.positions.get(record.id);
          if(!place)return null;
          const Icon=record.kind==="keyword"?Hash:record.kind==="reference"?BookOpen:record.kind==="attachment"?Paperclip:
            record.kind==="topic"||record.kind==="section"?FileText:isMapItem(record)&&record.fields.role==="direction"?Target:Folder;
          const canExpand=mode==="tree"&&Boolean(treeBranches.get(record.id)?.length);
          const isExpanded=canExpand&&treeNodeExpanded(depth,depthLimit,expanded.get(record.id));
          const tags=nodeLabels.get(record.id)??[];
          const title=mapNodeTitle(record);
          return <div key={record.id} className={"map-node-positioned"+(neighbors&&!neighbors.has(record.id)?" map-dim":"")}
            style={{left:place.x,top:place.y,width:MAP_NODE_WIDTH,height:MAP_NODE_HEIGHT,"--map-node-color":mapNodeColor(record)} as CSSProperties}>
            <button type="button" className={"map-node" + (focusedId===record.id?" selected":"")}
              title={[title,...tags].join(" · ")} aria-pressed={focusedId===record.id}
              onPointerDown={event=>startNodeDrag(event,record.id)} onPointerMove={moveNode}
              onPointerUp={endNodeDrag} onPointerCancel={endNodeDrag} onLostPointerCapture={endNodeDrag}
              onClick={event=>{
                if(event.detail&&suppressClick.current===record.id){suppressClick.current=null;return;}
                setEdgeId(null);setFocusedId(current=>current===record.id?null:record.id);
              }} onDoubleClick={()=>{if(suppressClick.current!==record.id)openRecord(record);}}>
              <Icon size={15}/><span className="map-node-text"><span>{title}</span>{tags.length>0&&<small>{tags.join(" · ")}</small>}</span>
            </button>
            {canExpand&&<button type="button" className="map-expand" aria-expanded={isExpanded}
              aria-label={(isExpanded?"折叠 ":"展开 ")+title} onClick={()=>setExpanded(current=>new Map(current).set(record.id,!isExpanded))}>
              {isExpanded?<ChevronDown size={14}/>:<ChevronRight size={14}/>}</button>}
          </div>;
        })}
      </div>
    </div> : <Empty icon={GitFork} title={!hasCurrentTree&&!treeFailure||pendingGraph?"正在读取地图":
      treeFailure||mode==="graph"&&graphFailure?"无法显示当前地图":"建好分类后即可浏览地图"}/>}
    {activeEdge?<MapEdgeDetails edge={activeEdge} records={records} onClose={()=>setEdgeId(null)} onOpen={openRecord}
      onFocus={id=>{setEdgeId(null);setLocating(id);}}/>:currentFocus&&<section className="surface map-detail" aria-label="节点详情">
      <div className="section-title"><div><h2>{mapNodeTitle(currentFocus)}</h2>
        <p className="muted">{mapNodeType(currentFocus)}{isMapItem(currentFocus)&&currentFocus.archived_at?" · 已归档":""}</p></div>
        <div className="page-actions">
          {mode==="tree"&&isMapItem(currentFocus)&&currentFocus.id!==root&&
            <Button icon={LocateFixed} variant="primary" onClick={()=>chooseRoot(currentFocus.id)}>设为中心</Button>}
          {isMapItem(currentFocus)&&<Button onClick={()=>openRecord(currentFocus)}>打开详情</Button>}
          {mode==="graph"&&isMapItem(currentFocus)&&currentFocus.id!==root&&
            <Button onClick={()=>{chooseRoot(currentFocus.id);setLocating(currentFocus.id);}}>设为中心</Button>}
        </div>
      </div>
      {currentFocus.kind==="keyword"?<p className="muted">由当前可见对象的共同关键词生成。</p>:
        isMapItem(currentFocus)&&field(currentFocus,"summary",field(currentFocus,"abstract"))&&
        <p>{field(currentFocus,"summary",field(currentFocus,"abstract"))}</p>}
      {connected.length>0&&<div className="map-connection-list">{connected.map(edge=>{
        const other=records.get(edge.from===currentFocus.id?edge.to:edge.from);
        return <Button key={edge.id} onClick={()=>setEdgeId(edge.id)}>{edgeLabel(edge)} · {other?mapNodeTitle(other):"关联节点"}</Button>;
      })}</div>}
    </section>}
    </div>
  </main>;
}

function normalizeMapText(value:string) {
  return value.trim().normalize("NFKC").toLocaleLowerCase();
}

function MapBreadcrumbs({root,records,home,onNavigate}:{
  root:string;records:ReadonlyMap<string,Item>;home:string;onNavigate:(id:string)=>void;
}) {
  const chain:Item[]=[];
  const visited=new Set<string>();
  let current=records.get(root);
  while(current&&!visited.has(current.id)){
    chain.push(current);visited.add(current.id);
    current=records.get(current.scope_id??"");
  }
  return <nav className="map-breadcrumbs" aria-label="地图分类路径">
    <Button aria-current={root?undefined:"location"} onClick={()=>onNavigate("")}>{home}</Button>
    {chain.reverse().map(record=><span key={record.id} className="map-crumb">
      <ChevronRight aria-hidden="true" size={14}/>
      {record.id===root?<strong aria-current="location">{label(record)}</strong>:
        <Button variant="ghost" onClick={()=>onNavigate(record.id)}>{label(record)}</Button>}
    </span>)}
  </nav>;
}

function MapNodePicker({tree,branches,records,paths,root,onChoose,onClose}:{
  tree:TreeEntry[];branches:ReadonlyMap<string|null,TreeEntry[]>;records:ReadonlyMap<string,Item>;
  paths:ReadonlyMap<string,string>;root:string;onChoose:(id:string)=>void;onClose:()=>void;
}) {
  const [branch,setBranch]=useState(root);
  const [query,setQuery]=useState("");
  const [page,setPage]=useState(0);
  const term=normalizeMapText(query);
  const matches=useMemo(()=>term
    ?tree.filter(({record})=>normalizeMapText(paths.get(record.id)??label(record)).includes(term))
    :branches.get(branch||null)??[],[term,tree,paths,branches,branch]);
  const pages=Math.ceil(matches.length/NODE_PAGE_SIZE);
  const index=Math.min(page,Math.max(0,pages-1));
  const list=useRef<HTMLDivElement>(null);
  function browse(id:string) {
    setBranch(id);setQuery("");setPage(0);list.current?.scrollTo(0,0);
  }
  return <Modal title="选择地图节点" onClose={onClose} wide>
    <label>在工作区搜索<input type="search" autoFocus value={query} placeholder="节点名称或完整分类路径" onChange={event=>{
      setQuery(event.target.value);setPage(0);list.current?.scrollTo(0,0);
    }}/></label>
    <MapBreadcrumbs root={branch} records={records} home="顶层分类" onNavigate={browse}/>
    <p className="muted map-node-count" role="status">{term?`匹配 ${matches.length.toLocaleString()} 个节点`:
      branch?`${matches.length.toLocaleString()} 个直接下级`:`${matches.length.toLocaleString()} 个顶层节点`}</p>
    <div className="map-picker-list" ref={list}>
      {matches.slice(index*NODE_PAGE_SIZE,(index+1)*NODE_PAGE_SIZE).map(({record})=>{
        const name=label(record);
        const Icon=record.kind==="topic"?FileText:record.fields.role==="direction"?Target:Folder;
        return <div className="map-picker-row" key={record.id}>
          <button type="button" className="recent-row" onClick={()=>onChoose(record.id)}>
            <Icon aria-hidden="true" size={16}/><span><strong>{name}</strong>
              <small>{term?paths.get(record.id)??mapNodeType(record):mapNodeType(record)}</small></span>
          </button>
          {!!branches.get(record.id)?.length&&<Button icon={ChevronRight} variant="ghost"
            aria-label={`浏览 ${name} 的下级`} title="浏览下级" onClick={()=>browse(record.id)}/>}
        </div>;
      })}
      {!matches.length&&<p className="muted">{term?"没有匹配的节点。":"这里没有下级节点。"}</p>}
    </div>
    <Pagination label="地图节点分页" page={index} pages={pages} onChange={next=>{setPage(next);list.current?.scrollTo(0,0);}}/>
  </Modal>;
}

function edgeLabel(edge:GraphEdge) {
  if(edge.kind==="parent")return "主归属";
  if(edge.kind==="keyword")return "共同关键词";
  return RELATIONS[edge.kind]??"关联";
}

function MapEdgeDetails({edge,records,onClose,onOpen,onFocus}:{
  edge:GraphEdge;records:ReadonlyMap<string,MapRecord>;onClose:()=>void;onOpen:(item:MapRecord)=>void;onFocus:(id:string)=>void;
}) {
  return <section className="surface map-detail" aria-label="连线详情">
    <div className="section-title"><div><h2>{edgeLabel(edge)}</h2></div><Button onClick={onClose}>关闭连线</Button></div>
    <dl className="metadata-grid">
      {[edge.from,edge.to].map((id,index)=>{
        const record=records.get(id);
        return <div key={id}><dt>{edge.kind==="related_to"||edge.kind==="keyword"?"关联端点 "+(index+1):index===0?"起点":"终点"}</dt>
          <dd>{record?<><button className="record-detail-button" type="button" onClick={()=>onFocus(id)}>{mapNodeTitle(record)}</button>
            {isMapItem(record)&&<Button variant="ghost" onClick={()=>onOpen(record)}>详情</Button>}</>:"—"}</dd></div>;
      })}
      <div><dt>来源</dt><dd>{edge.kind==="keyword"?"当前节点的关键词":edge.kind==="parent"?"分类主树":
        edge.source==="manual"?"手动创建":edge.source||"工作区关联"}</dd></div>
      {edge.updated_at&&<div><dt>更新于</dt><dd>{new Date(edge.updated_at).toLocaleString()}</dd></div>}
      {edge.revision!==undefined&&<div><dt>关联修订</dt><dd>{edge.revision}</dd></div>}
    </dl>
    {edge.note&&<p className="quiet-note">{edge.note}</p>}
    {edge.source_note&&<p className="muted">{edge.source_note}</p>}
    {edge.archived_at&&<p className="muted">此关联已归档。</p>}
  </section>;
}

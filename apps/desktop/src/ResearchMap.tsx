import { useEffect, useMemo, useRef, useState } from "react";
import { BookOpen, ChevronDown, ChevronRight, FileText, Folder, GitFork, Maximize2, Search, Target, ZoomIn, ZoomOut } from "lucide-react";
import { errorText, field, label, request, type GraphEdge, type ResearchGraph, type Item, type TreeEntry } from "./api";
import { Button, Empty } from "./components";

const NODE_WIDTH = 184;
const NODE_HEIGHT = 36;
const LEVEL_WIDTH = 248;
const ROW_HEIGHT = 56;
const LIMIT = 200;

export function ResearchMap({token,tree,onSelect}: {token:string;tree:TreeEntry[];onSelect:(item:Item)=>void}) {
  const [mode,setMode]=useState<"tree"|"graph">("tree");
  const [selectedRoot,setSelectedRoot]=useState("");
  const [levels,setLevels]=useState(3);
  const [hops,setHops]=useState(2);
  const [scale,setScale]=useState(1);
  const [query,setQuery]=useState("");
  const [relation,setRelation]=useState("");
  const [graph,setGraph]=useState<ResearchGraph|null>(null);
  const [failure,setFailure]=useState("");
  const [focusedNode,setFocusedNode]=useState<Item|null>(null);
  const [expanded,setExpanded]=useState<Record<string, boolean>>({});
  const [locating,setLocating]=useState<string|null>(null);
  const canvas=useRef<HTMLDivElement>(null);
  const dragging=useRef<number|null>(null);
  const root=mode==="graph"
    ? selectedRoot || tree.find(({record})=>record.fields.role==="direction")?.record.id || tree[0]?.record.id || ""
    : selectedRoot;
  const treeBranches=useMemo(()=>{
    const groups=new Map<string|null,TreeEntry[]>();
    for(const node of tree){
      const list=groups.get(node.record.scope_id)??[];
      list.push(node);groups.set(node.record.scope_id,list);
    }
    return groups;
  },[tree]);
  useEffect(()=>{
    if(mode!=="graph"||!root)return;
    let active=true;
    setGraph(null);setFailure("");
    void request<ResearchGraph>(token,"relation graph",{root,hops,limit:LIMIT,relation_types:relation?[relation]:[]}).then(data=>{
      if(active)setGraph(data);
    }).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[hops,mode,relation,root,token,tree]);

  const view=useMemo(()=>{
    if(mode==="graph") return graph??{nodes:[],edges:[],hidden:0};
    const origin=tree.find(({record})=>record.id===root);
    const roots=origin ? [{record:origin.record,depth:0}] : (treeBranches.get(null)??[]).map(({record})=>({record,depth:0}));
    const visible=[...roots];
    const assembled:TreeEntry[]=[];
    const visited=new Set<string>();
    for(let index=0;index<visible.length;index++){
      const node=visible[index];
      if(!node)break;
      if(assembled.length>=LIMIT)break;
      if(visited.has(node.record.id))continue;
      visited.add(node.record.id);
      assembled.push(node);
      if(expanded[node.record.id] ?? node.depth<levels)for(const child of treeBranches.get(node.record.id)??[])visible.push({record:child.record,depth:node.depth+1});
    }
    const ids=new Set(assembled.map(node=>node.record.id));
    const edges:GraphEdge[]=assembled.flatMap(({record})=>record.scope_id&&ids.has(record.scope_id)
      ?[{id:record.id,from:record.scope_id,to:record.id,kind:"parent",note:null}]:[]);
    return {nodes:assembled,edges,hidden:Math.max(0,visible.length-assembled.length)};
  },[expanded,graph,levels,mode,root,tree,treeBranches]);
  const layout=useMemo(()=>{
    const counts=new Map<number,number>();
    const positions=new Map<string,{x:number;y:number}>();
    const scene=[...view.nodes].sort((left,right)=>left.depth-right.depth||label(left.record).localeCompare(label(right.record)));
    let width=0,height=0;
    for(const node of scene){
      const row=counts.get(node.depth)??0;
      counts.set(node.depth,row+1);
      const x=24+node.depth*LEVEL_WIDTH;
      const y=20+row*ROW_HEIGHT;
      positions.set(node.record.id,{x,y});
      width=Math.max(width,x+NODE_WIDTH+28);height=Math.max(height,y+NODE_HEIGHT+28);
    }
    return {width,height,positions};
  },[view.nodes]);
  const normalizedQuery=query.trim().normalize("NFKC").toLocaleLowerCase();
  const matches=(record:Item)=>label(record).normalize("NFKC").toLocaleLowerCase().includes(normalizedQuery);
  const filteredChoices=(normalizedQuery ? tree.filter(({record})=>matches(record)):tree).slice(0,1000);
  const rootRecord=tree.find(({record})=>record.id===root)?.record;

  useEffect(()=>{
    if(!locating)return;
    const position=layout.positions.get(locating);
    const found=view.nodes.find(({record})=>record.id===locating);
    if(position&&found){
      canvas.current?.scrollTo({left:Math.max(0,position.x*scale-30),top:Math.max(0,position.y*scale-30),behavior:"instant"});
      setFocusedNode(found.record);
      setLocating(null);
    }
  },[layout,locating,scale,view.nodes]);

  function locate() {
    setFailure("");
    const match=view.nodes.find(({record})=>matches(record));
    if(match){setLocating(match.record.id);return;}
    const target=filteredChoices[0];
    if(!target){setFailure("未找到匹配节点");return;}
    if(mode==="graph"){
      setSelectedRoot(target.record.id);setLocating(target.record.id);return;
    }
    const nodes=new Map(tree.map(node=>[node.record.id,node]));
    const ancestors=new Set<string>();
    let parent=target.record.scope_id;
    while(parent&&!ancestors.has(parent)){
      ancestors.add(parent);parent=nodes.get(parent)?.record.scope_id??null;
    }
    const localRoot=target.record.scope_id;
    const siblings=treeBranches.get(localRoot)??[];
    const tooWide=siblings.findIndex(({record})=>record.id===target.record.id)>=LIMIT-1;
    setSelectedRoot(tooWide ? target.record.id : (localRoot??target.record.id));
    setExpanded(current=>({...current,...Object.fromEntries([...ancestors].map(id=>[id,true]))}));
    setLocating(target.record.id);
  }

  return <main className="general-page">
    <header className="page-header"><div><h1>科研地图</h1></div>
      <div className="segmented">
        <button type="button" aria-pressed={mode==="tree"} onClick={()=>{setMode("tree");setFocusedNode(null);setLocating(null);setFailure("");}}>分类思维导图</button>
        <button type="button" aria-pressed={mode==="graph"} onClick={()=>{setMode("graph");setFocusedNode(null);setLocating(null);setFailure("");}}>科研关系图谱</button>
      </div>
    </header>
    <div className="evaluation-controls">
      <form className="toolbar" onSubmit={event=>{event.preventDefault();locate();}}>
        <Search size={17}/><input value={query} placeholder="查找图中节点" aria-label="查找图中节点" onChange={event=>setQuery(event.target.value)}/>
        <Button type="submit" disabled={!query.trim()}>定位</Button>
      </form>
      <label className="toolbar-label">{mode==="tree"?"范围":"中心节点"}<select value={root} onChange={event=>{setSelectedRoot(event.target.value);setFocusedNode(null);setLocating(null);setFailure("");}}>
        {mode==="tree"&&<option value="">整个工作区</option>}
        {root&&!filteredChoices.some(({record})=>record.id===root)&&<option value={root}>{rootRecord?label(rootRecord):root}</option>}
        {filteredChoices.map(({record,depth})=><option key={record.id} value={record.id}>{"　".repeat(Math.min(depth,6))}{label(record)}</option>)}
      </select></label>
      {mode==="tree" ? <label className="toolbar-label">层级<select value={levels} onChange={event=>{setLevels(Number(event.target.value));setExpanded({});}}>
        {[1,2,3,4,8,20].map(depth=><option key={depth}>{depth}</option>)}
      </select></label> : <>
        <label className="toolbar-label">跳数<select value={hops} onChange={event=>setHops(Number(event.target.value))}>
          {[1,2,3].map(depth=><option key={depth}>{depth}</option>)}
        </select></label>
        <label className="toolbar-label">关联类型<select value={relation} onChange={event=>setRelation(event.target.value)}>
          <option value="">全部</option><option value="related_to">相关研究</option>
          <option value="secondary_direction">交叉方向</option><option value="secondary_category">交叉分类</option>
          <option value="reference_link">共同文献</option><option value="resource_link">科研资源</option><option value="depends_on">研究依赖</option>
        </select></label>
      </>}
      <Button icon={ZoomOut} aria-label="缩小" onClick={()=>setScale(current=>Math.max(.45,current-.12))}/>
      <Button icon={ZoomIn} aria-label="放大" onClick={()=>setScale(current=>Math.min(1.5,current+.12))}/>
      <Button icon={Maximize2} aria-label="适应画布" onClick={()=>{
        if(canvas.current&&layout.width>0&&layout.height>0)setScale(Math.min(1,
          Math.max(.45,Math.min(canvas.current.clientWidth/layout.width,canvas.current.clientHeight/layout.height))));
      }}/>
    </div>
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    {view.nodes.length ? <div ref={canvas} className="map-canvas research-canvas" aria-label="科研地图画布"
      onPointerDown={event=>{
        if(event.button!==0||!(event.target instanceof Element)||event.target.closest("button"))return;
        event.currentTarget.setPointerCapture(event.pointerId);dragging.current=event.pointerId;
      }}
      onPointerMove={event=>{
        if(dragging.current===event.pointerId){event.currentTarget.scrollLeft-=event.movementX;event.currentTarget.scrollTop-=event.movementY;}
      }}
      onPointerUp={()=>{dragging.current=null;}} onPointerCancel={()=>{dragging.current=null;}}>
      <div className="map-scene" style={{width:layout.width,height:layout.height,zoom:scale}}>
        <svg className="map-edges" aria-hidden="true" width={layout.width} height={layout.height}>
          {view.edges.map(edge=>{
            const source=layout.positions.get(edge.from),target=layout.positions.get(edge.to);
            if(!source||!target)return null;
            const left=source.x<=target.x?source:target,right=source.x<=target.x?target:source;
            const start=left.x+NODE_WIDTH,end=right.x,delta=Math.max(12,(end-start)/2);
            const geometry=left.x===right.x
              ? ["M",start,left.y+18,"C",start+22,left.y+18,start+22,right.y+18,start,right.y+18]
              : ["M",start,left.y+18,"C",start+delta,left.y+18,end-delta,right.y+18,end,right.y+18];
            return <path key={edge.id} d={geometry.join(" ")}>
              {edge.note&&<title>{edge.note}</title>}
            </path>;
          })}
        </svg>
        {view.nodes.map(({record,depth})=>{
          const place=layout.positions.get(record.id);
          if(!place)return null;
          const Icon=record.kind==="reference"?BookOpen:record.kind==="topic"||record.kind==="section"?FileText:
            record.fields.role==="direction"?Target:Folder;
          const canExpand=mode==="tree"&&Boolean(treeBranches.get(record.id)?.length);
          const isExpanded=canExpand&&(expanded[record.id]??depth<levels);
          return <div key={record.id} className="map-node-positioned" style={{left:place.x,top:place.y,width:NODE_WIDTH,height:NODE_HEIGHT}}>
            <button type="button" className={"map-node" + (focusedNode?.id===record.id?" selected":"")}
              title={label(record)} onClick={()=>setFocusedNode(record)} onDoubleClick={()=>onSelect(record)}>
              <Icon size={15}/><span>{label(record)}</span>
            </button>
            {canExpand&&<button type="button" className="map-expand" aria-expanded={isExpanded}
              aria-label={(isExpanded?"折叠 ":"展开 ")+label(record)} onClick={()=>setExpanded(current=>({...current,[record.id]:!isExpanded}))}>
              {isExpanded?<ChevronDown size={14}/>:<ChevronRight size={14}/>}</button>}
          </div>;
        })}
      </div>
    </div> : <Empty icon={GitFork} title={mode==="graph"&&root&&!failure?"正在读取图谱":"建好分类后即可浏览地图"}/>}
    {view.hidden>0&&<p className="muted">当前画布达到节点显示上限。可收窄范围以查看其余节点。</p>}
    {focusedNode&&<div className="surface map-detail">
      <div><h2>{label(focusedNode)}</h2><p className="muted">{field(focusedNode,"summary",field(focusedNode,"abstract"))}</p></div>
      {["category","topic","section","reference","resource","attachment"].includes(focusedNode.kind)&&<Button onClick={()=>onSelect(focusedNode)}>打开详情</Button>}
    </div>}
  </main>;
}

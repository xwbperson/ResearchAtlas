import { useEffect, useMemo, useRef, useState } from "react";
import { Search } from "lucide-react";
import { errorCode, errorText, itemType, label, readTreeSnapshot, rebuildSearchIndex, request, type List, type RecordKind, type SearchHit, type TreeEntry } from "./api";
import { Button, Empty, Modal } from "./components";
import { LocationPicker } from "./LocationPicker";
import { treeLocationChoices, treePathLabels, visibleResearchTree } from "./treePaths";

const types: {id:string; title:string; kind?:RecordKind; role?:string}[] = [
  {id:"all",title:"全部类型"},
  {id:"branch",title:"普通分类",kind:"category",role:"branch"},
  {id:"direction",title:"选题方向",kind:"category",role:"direction"},
  {id:"topic",title:"具体选题",kind:"topic"},
  {id:"section",title:"调研板块",kind:"section"},
  {id:"reference",title:"参考文献",kind:"reference"},
  {id:"resource",title:"科研资源",kind:"resource"},
  {id:"attachment",title:"附件",kind:"attachment"},
  {id:"prompt",title:"提示词",kind:"prompt"},
];
const searchableKinds = [...new Set(types.flatMap(({kind})=>kind?[kind]:[]))];

interface SearchState {
  key:string;
  items:SearchHit[];
  cursor:string|null;
  loading:boolean;
  error:string;
  indexUnavailable?:boolean;
}

export function GlobalSearch({token, epoch, tree, treeIncludesArchived, onClose, onSelect, onChanged}: {
  token:string; epoch:number; tree:TreeEntry[]; treeIncludesArchived:boolean;
  onClose:()=>void; onSelect:(hit:SearchHit)=>void; onChanged:()=>void;
}) {
  const [query,setQuery] = useState("");
  const [type,setType] = useState("all");
  const [scope,setScope] = useState("");
  const [archived,setArchived] = useState(false);
  const [retry,setRetry] = useState(0);
  const [state,setState] = useState<SearchState|null>(null);
  const [rebuilding,setRebuilding] = useState(false);
  const [repairError,setRepairError] = useState("");
  const [notice,setNotice] = useState("");
  const [archivedTree,setArchivedTree] = useState<{epoch:number;items:TreeEntry[]}|null>(null);
  const [scopeError,setScopeError] = useState("");
  const [scopeRetry,setScopeRetry] = useState(0);
  const generation=useRef(0);
  const term=query.trim();
  const {kind,role}=types.find(row=>row.id===type)??{};
  const kinds=kind?undefined:searchableKinds;
  const key=JSON.stringify([token,epoch,term,type,scope,archived,retry]);
  const view=state?.key===key ? state : null;
  const needsArchivedTree = archived && !treeIncludesArchived && archivedTree?.epoch !== epoch;
  const scopeTree = archived && !treeIncludesArchived && !needsArchivedTree ? archivedTree?.items ?? tree : tree;
  const scopes=useMemo(()=>{
    const categories = scopeTree.filter(({record}) => record.kind === "category");
    const visible = !archived && treeIncludesArchived ? visibleResearchTree(categories) : categories;
    return treeLocationChoices(visible, treePathLabels(visible));
  },[archived, scopeTree, treeIncludesArchived]);

  useEffect(() => {
    if (!needsArchivedTree) return;
    let active = true;
    setScopeError("");
    void readTreeSnapshot(token, true, null).then(snapshot => {
      if (active && snapshot.items) setArchivedTree({epoch, items: snapshot.items});
    }).catch(error => { if (active) setScopeError(errorText(error)); });
    return () => { active = false; };
  }, [epoch, needsArchivedTree, scopeRetry, token]);

  useEffect(()=>{
    const active=++generation.current;
    if(!term)return;
    const timer=window.setTimeout(()=>{
      void request<List<SearchHit>>(token,"search query",{query:term,kind,kinds,role,scope_id:scope||null,include_archived:archived,limit:50})
        .then(page=>{
          if(generation.current===active)setState({key,items:page.items,cursor:page.next_cursor,error:"",loading:false});
        }).catch(error=>{
          if(generation.current===active)setState({key,items:[],cursor:null,error:errorText(error),loading:false,
            indexUnavailable:errorCode(error)==="INDEX_UNAVAILABLE"});
        });
    },180);
    return ()=>{generation.current++;window.clearTimeout(timer);};
  },[archived,key,kind,kinds,role,scope,term,token]);

  async function more() {
    if(!view?.cursor||view.loading)return;
    const active=generation.current;
    setState({...view,error:"",indexUnavailable:false,loading:true});
    try {
      const page=await request<List<SearchHit>>(token,"search query",{query:term,kind,kinds,role,scope_id:scope||null,
        include_archived:archived,limit:50,cursor:view.cursor});
      if(generation.current===active)setState({...view,items:[...view.items,...page.items],cursor:page.next_cursor,error:"",loading:false});
    } catch(error) {
      if(generation.current===active)setState({...view,error:errorText(error),loading:false,
        indexUnavailable:errorCode(error)==="INDEX_UNAVAILABLE"});
    }
  }

  async function rebuild() {
    if (rebuilding) return;
    setRebuilding(true);
    setRepairError("");
    setNotice("");
    try {
      const result = await rebuildSearchIndex(token);
      setNotice(result.unavailable_bodies.length
        ? `索引已重建，${result.unavailable_bodies.length} 份正文无法索引。请在设置中诊断工作区。`
        : "搜索索引已重建。");
      onChanged();
    } catch(error) {
      setRepairError(errorText(error));
    } finally {
      setRebuilding(false);
    }
  }

  return <Modal title="搜索工作区" wide onClose={onClose}>
    <div className="toolbar"><Search size={19}/><input autoFocus aria-label="搜索关键词" placeholder="搜索名称、关键词和 Markdown 正文"
      value={query} onChange={event=>setQuery(event.target.value)}
      onKeyDown={event=>{
        const first=view?.items[0];
        if(event.key==="Enter"&&first){event.preventDefault();onSelect(first);}
      }}/></div>
    <div className="search-controls">
      <label>对象类型<select value={type} onChange={event=>setType(event.target.value)}>
        {types.map(option=><option key={option.id} value={option.id}>{option.title}</option>)}
      </select></label>
      <label className="check-field"><input type="checkbox" checked={archived} onChange={event=>setArchived(event.target.checked)}/>包含归档</label>
    </div>
    <LocationPicker name="分类范围" choices={scopes} value={scope} onChange={setScope}>
      <option value="">整个工作区</option>
      {scope&&!scopes.some(option=>option.id===scope)&&<option value={scope}>当前所选分类暂不可见</option>}
    </LocationPicker>
    {needsArchivedTree && (scopeError ? <div className="inline-alert" role="alert">
      <p>{scopeError}</p><Button onClick={()=>setScopeRetry(value=>value+1)}>重试读取归档分类</Button>
    </div> : <p className="muted" role="status">正在读取归档分类</p>)}
    {rebuilding&&<p className="muted" role="status">正在重建搜索索引</p>}
    {!rebuilding&&notice&&<p className="muted" role="status">{notice}</p>}
    {repairError&&<p className="form-error" role="alert">{repairError}</p>}
    <div className="search-results" aria-busy={rebuilding || Boolean(term&&(!view||view.loading))}>
      {term&&!view&&!rebuilding && <p className="muted" role="status">正在搜索</p>}
      {view?.error && <div>
        <p className="form-error" role="alert">{view.indexUnavailable?"搜索索引待更新。重建后会重新执行当前搜索。":view.error}</p>
        {view.indexUnavailable
          ? <Button disabled={rebuilding} onClick={()=>void rebuild()}>重建搜索索引</Button>
          : !view.cursor && <Button onClick={()=>setRetry(value=>value+1)}>重试搜索</Button>}
      </div>}
      {view && !view.error && !view.items.length && <Empty icon={Search} title="未找到匹配记录"/>}
      {view?.items.map(hit=><button key={hit.record.id} type="button" className="recent-row" onClick={()=>onSelect(hit)}>
        <Search size={15}/><span><strong>{label(hit.record)} <small>{itemType(hit.record)}{hit.archived?" · 已归档":""}</small></strong>
          <small>{hit.path.join(" / ")}</small>{hit.excerpt&&<small>{hit.excerpt}</small>}</span>
      </button>)}
    </div>
    {view?.cursor && !view.indexUnavailable && <div className="modal-actions">
      <Button disabled={view.loading} onClick={()=>void more()}>{view.loading?"正在加载":view.error?"重试加载更多":"加载更多"}</Button>
    </div>}
  </Modal>;
}

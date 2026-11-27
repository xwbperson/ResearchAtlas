import { useEffect, useMemo, useRef, useState } from "react";
import { Search } from "lucide-react";
import { errorText, itemType, label, request, type List, type RecordKind, type SearchHit, type TreeEntry } from "./api";
import { Button, Empty, Modal } from "./components";
import { ancestorIds } from "./TreeOperations";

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

interface SearchState {
  key:string;
  items:SearchHit[];
  cursor:string|null;
  loading:boolean;
  error:string;
}

export function GlobalSearch({token, epoch, tree, onClose, onSelect}: {
  token:string; epoch:number; tree:TreeEntry[]; onClose:()=>void; onSelect:(hit:SearchHit)=>void;
}) {
  const [query,setQuery] = useState("");
  const [type,setType] = useState("all");
  const [scope,setScope] = useState("");
  const [archived,setArchived] = useState(false);
  const [retry,setRetry] = useState(0);
  const [state,setState] = useState<SearchState|null>(null);
  const generation=useRef(0);
  const term=query.trim();
  const {kind,role}=types.find(row=>row.id===type)??{};
  const key=JSON.stringify([token,epoch,term,type,scope,archived,retry]);
  const view=state?.key===key ? state : null;
  const scopes=useMemo(()=>{
    const known=new Map(tree.map(({record})=>[record.id,record]));
    return tree.flatMap(({record})=>{
      if(record.kind!=="category")return [];
      const path=ancestorIds(record.id,known).reverse().flatMap(id=>{
        const ancestor=known.get(id);
        return ancestor?[label(ancestor)]:[];
      });
      return [{id:record.id,title:[...path,label(record)].join(" / ")}];
    });
  },[tree]);

  useEffect(()=>{
    const active=++generation.current;
    if(!term)return;
    const timer=window.setTimeout(()=>{
      void request<List<SearchHit>>(token,"search query",{query:term,kind,role,scope_id:scope||null,include_archived:archived,limit:50})
        .then(page=>{
          if(generation.current===active)setState({key,items:page.items,cursor:page.next_cursor,error:"",loading:false});
        }).catch(error=>{
          if(generation.current===active)setState({key,items:[],cursor:null,error:errorText(error),loading:false});
        });
    },180);
    return ()=>{generation.current++;window.clearTimeout(timer);};
  },[archived,key,kind,role,scope,term,token]);

  async function more() {
    if(!view?.cursor||view.loading)return;
    const active=generation.current;
    setState({...view,error:"",loading:true});
    try {
      const page=await request<List<SearchHit>>(token,"search query",{query:term,kind,role,scope_id:scope||null,
        include_archived:archived,limit:50,cursor:view.cursor});
      if(generation.current===active)setState({...view,items:[...view.items,...page.items],cursor:page.next_cursor,error:"",loading:false});
    } catch(error) {
      if(generation.current===active)setState({...view,error:errorText(error),loading:false});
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
      <label>分类范围<select value={scope} onChange={event=>setScope(event.target.value)}>
        <option value="">整个工作区</option>
        {scope&&!scopes.some(option=>option.id===scope)&&<option value={scope}>当前所选分类暂不可见</option>}
        {scopes.map(option=><option key={option.id} value={option.id}>{option.title}</option>)}
      </select></label>
      <label className="check-field"><input type="checkbox" checked={archived} onChange={event=>setArchived(event.target.checked)}/>包含归档</label>
    </div>
    <div className="search-results" aria-busy={Boolean(term&&(!view||view.loading))}>
      {term&&!view && <p className="muted" role="status">正在搜索</p>}
      {view?.error && <div>
        <p className="form-error" role="alert">{view.error}</p>
        {!view.cursor && <Button onClick={()=>setRetry(value=>value+1)}>重试搜索</Button>}
      </div>}
      {view && !view.error && !view.items.length && <Empty icon={Search} title="未找到匹配记录"/>}
      {view?.items.map(hit=><button key={hit.record.id} type="button" className="recent-row" onClick={()=>onSelect(hit)}>
        <Search size={15}/><span><strong>{label(hit.record)} <small>{itemType(hit.record)}{hit.archived?" · 已归档":""}</small></strong>
          <small>{hit.path.join(" / ")}</small>{hit.excerpt&&<small>{hit.excerpt}</small>}</span>
      </button>)}
    </div>
    {view?.cursor && <div className="modal-actions">
      <Button disabled={view.loading} onClick={()=>void more()}>{view.loading?"正在加载":view.error?"重试加载更多":"加载更多"}</Button>
    </div>}
  </Modal>;
}

import { useEffect, useMemo, useState } from "react";
import { errorText, itemType, label, request, type Item, type List, type SearchHit, type TreeEntry } from "./api";
import { Button } from "./components";
import { treePathLabels } from "./treePaths";

const UPDATE_KINDS = [["section","调研板块"],["resource","科研资源说明"],["prompt","自定义提示词"]] as const;
const EXPORT_KINDS = [["category","分类或方向"],["topic","选题"],["section","调研板块"],
  ["reference","参考文献"],["resource","科研资源"],["attachment","附件"],["prompt","提示词"]] as const;

export function UpdateTargets({token,tree,initialOwner,initialKind,selected,includePersonal,includeArchived=false,mode="update",
  disabled,onChange}: {
  token:string; tree:TreeEntry[]; initialOwner?:string; initialKind?:string; selected:string[];
  includePersonal:boolean; includeArchived?:boolean; mode?:"update"|"export";
  disabled:boolean; onChange:(ids:string[])=>void;
}) {
  const kinds=mode==="update"?UPDATE_KINDS:EXPORT_KINDS;
  const [kind,setKind]=useState<string>(kinds.find(([value])=>value===initialKind)?.[0]??kinds[0][0]);
  const [owner,setOwner]=useState(initialOwner??"");
  const [query,setQuery]=useState("");
  const [pages,setPages]=useState<(string|null)[]>([null]);
  const [page,setPage]=useState<List<Item>|null>(null);
  const [known,setKnown]=useState<Record<string,Item|null>>(()=>Object.fromEntries(tree.map(({record})=>[record.id,record])));
  const paths=useMemo(()=>treePathLabels(tree),[tree]);
  const [failure,setFailure]=useState("");
  const [loading,setLoading]=useState(false);
  const [retry,setRetry]=useState(0);
  const scope=kind==="section"&&owner?owner:null;
  const cursor=pages.at(-1)??null;

  useEffect(()=>{
    let active=true;
    setPage(null);setFailure("");setLoading(true);
    const search=query.trim();
    const options={kind,scope_id:scope,cursor,limit:40,include_archived:includeArchived};
    const timer=window.setTimeout(()=>{
      const read=search
        ?request<List<SearchHit>>(token,"search query",{...options,query:search})
          .then(result=>({items:result.items.map(hit=>hit.record),next_cursor:result.next_cursor}))
        :request<List<Item>>(token,"record list",options);
      void read.then(result=>{
        if(!active)return;
        setPage(result);
        setKnown(previous=>({...previous,...Object.fromEntries(result.items.map(item=>[item.id,item]))}));
      }).catch(error=>{if(active)setFailure(errorText(error));})
        .finally(()=>{if(active)setLoading(false);});
    },search?160:0);
    return()=>{active=false;window.clearTimeout(timer);};
  },[token,kind,scope,includeArchived,query,cursor,retry]);

  useEffect(()=>{
    const unresolved=selected.filter(id=>!(id in known)).slice(0,20);
    if(!unresolved.length)return;
    let active=true;
    void Promise.all(unresolved.map(id=>request<Item>(token,"record get",{id}).catch(()=>null))).then(items=>{
      if(active)setKnown(previous=>({...previous,...Object.fromEntries(unresolved.map((id,index)=>[id,items[index]??null]))}));
    });
    return()=>{active=false;};
  },[token,known,selected]);

  function changePage(next:(string|null)[]){
    setPage(null);setPages(next);
  }

  const items=page?.items.filter(item=>!selected.includes(item.id)&&
    (mode==="export"||item.source!=="builtin")&&(!scope||item.scope_id===scope))??[];
  return <fieldset disabled={disabled} className="import-options">
    <legend>{mode==="update"?"更新目标":"导出对象"}</legend>
    <div className="form-columns">
      <label>{mode==="update"?"正文类型":"对象类型"}<select value={kind} onChange={event=>{setKind(event.target.value);changePage([null]);}}>
        {kinds.map(([value,title])=><option value={value} key={value}>{title}</option>)}
      </select></label>
      {kind==="section"&&<label>板块所属对象<select value={owner} onChange={event=>{setOwner(event.target.value);changePage([null]);}}>
        <option value="">全部所属对象</option>
        {owner&&!tree.some(({record})=>record.id===owner)&&<option value={owner}>{known[owner]?label(known[owner]):owner}</option>}
        {tree.map(({record})=><option key={record.id} value={record.id}>
          {paths.get(record.id)??label(record)}
        </option>)}
      </select></label>}
      <label>查找对象<input type="search" value={query} onChange={event=>{setQuery(event.target.value);changePage([null]);}}/></label>
    </div>
    {selected.length>0&&<details open><summary>已选 {selected.length} 项</summary>
      <div className="export-choices">{selected.map(id=>{
        const item=known[id];
        return <label key={id} className="check-field">
          <input type="checkbox" checked onChange={()=>onChange(selected.filter(value=>value!==id))}/>
          {item?label(item):id}{item?.fields.personal===true?"（个人）":""}
          {item?.deleted_at||item===null?" · 当前不可用":item?.archived_at?" · 已归档":""}
        </label>;
      })}</div>
    </details>}
    <div className="export-choices">{items.map(item=>{
      const personal=item.fields.personal===true;
      return <label key={item.id} className="check-field">
        <input type="checkbox" checked={false} disabled={personal&&!includePersonal}
          onChange={()=>onChange([...selected,item.id])}/>
        {label(item)} · {itemType(item)}{personal?"（个人）":""}{item.archived_at?"（已归档）":""}
      </label>;
    })}</div>
    {loading&&<p className="muted" role="status">正在读取候选对象</p>}
    {!loading&&!failure&&page&&items.length===0&&<p className="muted">此页没有其他可选对象</p>}
    {failure&&<><p className="form-error" role="alert">{failure}</p>
      <Button onClick={()=>setRetry(value=>value+1)}>重试读取</Button></>}
    {page&&(pages.length>1||page.next_cursor)&&<div className="evaluation-controls">
      <Button disabled={loading||pages.length===1} onClick={()=>changePage(pages.slice(0,-1))}>上一页</Button>
      <span className="muted">第 {pages.length} 页</span>
      <Button disabled={loading||!page.next_cursor} onClick={()=>changePage([...pages,page.next_cursor])}>下一页</Button>
    </div>}
  </fieldset>;
}

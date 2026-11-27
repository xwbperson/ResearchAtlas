import { useEffect, useState } from "react";
import { errorText, label, request, type Item, type List, type TreeEntry } from "./api";
import { Button } from "./components";

type TargetKind = "section" | "resource" | "prompt";

export function UpdateTargets({token,tree,initialOwner,selected,includePersonal,disabled,onChange}: {
  token:string; tree:TreeEntry[]; initialOwner?:string; selected:string[];
  includePersonal:boolean; disabled:boolean; onChange:(ids:string[])=>void;
}) {
  const [kind,setKind]=useState<TargetKind>("section");
  const [owner,setOwner]=useState(initialOwner ?? "");
  const [page,setPage]=useState<List<Item>|null>(null);
  const [labels,setLabels]=useState<Record<string,string>>({});
  const [failure,setFailure]=useState("");
  const [loading,setLoading]=useState(false);
  const [retry,setRetry]=useState(0);
  const scope=kind==="section" && owner ? owner : null;

  useEffect(()=>{
    let active=true;
    setPage(null); setFailure(""); setLoading(true);
    void request<List<Item>>(token,"record list",{kind,scope_id:scope,limit:50}).then(result=>{
      if (!active) return;
      setPage(result);
      setLabels(current=>({...current,...Object.fromEntries(result.items.map(item=>[item.id,label(item)]))}));
    }).catch(error=>{if(active)setFailure(errorText(error));})
      .finally(()=>{if(active)setLoading(false);});
    return ()=>{active=false;};
  },[token,kind,scope,retry]);

  async function more() {
    if (!page?.next_cursor) return;
    setLoading(true); setFailure("");
    try {
      const next=await request<List<Item>>(token,"record list",{kind,scope_id:scope,cursor:page.next_cursor,limit:50});
      setPage({items:[...page.items,...next.items],next_cursor:next.next_cursor});
      setLabels(current=>({...current,...Object.fromEntries(next.items.map(item=>[item.id,label(item)]))}));
    } catch(error) { setFailure(errorText(error)); }
    finally { setLoading(false); }
  }

  const items=page?.items.filter(item=>item.source!=="builtin")??[];
  return <fieldset disabled={disabled} className="import-options">
    <legend>更新目标</legend>
    <div className="form-columns">
      <label>正文类型<select value={kind} disabled={loading} onChange={event=>setKind(event.target.value as TargetKind)}>
        <option value="section">调研板块</option><option value="resource">科研资源说明</option><option value="prompt">自定义提示词</option>
      </select></label>
      {kind==="section"&&<label>板块所属对象<select value={owner} disabled={loading} onChange={event=>setOwner(event.target.value)}>
        <option value="">全部所属对象</option>
        {tree.map(({record,depth})=><option key={record.id} value={record.id}>
          {"　".repeat(Math.min(depth,6))}{label(record)}
        </option>)}
      </select></label>}
    </div>
    {selected.length>0&&<details open><summary>已选 {selected.length} 项</summary>
      <div className="export-choices">{selected.map(id=><label key={id} className="check-field">
        <input type="checkbox" checked onChange={()=>onChange(selected.filter(value=>value!==id))}/>
        {labels[id]??id}
      </label>)}</div>
    </details>}
    <div className="export-choices">{items.filter(item=>!selected.includes(item.id)).map(item=>{
      const personal=item.fields.personal===true;
      return <label key={item.id} className="check-field">
        <input type="checkbox" checked={false} disabled={personal&&!includePersonal}
          onChange={()=>onChange([...selected,item.id])}/>
        {label(item)}{personal?"（个人）":""}
      </label>;
    })}</div>
    {loading&&<p className="muted" role="status">正在读取候选正文</p>}
    {!loading&&!failure&&page&&items.length===0&&<p className="muted">此页没有可选正文</p>}
    {failure&&<><p className="form-error" role="alert">{failure}</p>
      {page===null&&<Button onClick={()=>setRetry(value=>value+1)}>重试读取</Button>}</>}
    {page?.next_cursor&&<Button onClick={()=>void more()} disabled={loading}>加载更多正文</Button>}
  </fieldset>;
}

import { useEffect, useState } from "react";
import { Archive, ArrowLeftRight, FolderTree, History, RotateCcw, Trash2 } from "lucide-react";
import { errorText, itemType, label, request, type Item, type List, type TreeEntry } from "./api";
import { Button, Empty, Modal } from "./components";

interface Change { id:string; title:string; kind:string; previous_revision:number|null; revision:number; deleted:boolean }
interface BatchPreview { workspace_revision:number; changes:Change[] }
interface HistorySummary { operation_id:string; committed_at:string; records_changed:number }
interface HistoryEntry { before:Item|null; after:Item; before_body_path:string|null }
type Mode="move"|"convert"|"archive"|"delete";

export function RecordManagement({token,item,tree,onClose,onChanged,initialMode="move",initialParent}:{
  token:string;item:Item;tree:TreeEntry[];onClose:()=>void;onChanged:()=>void;initialMode?:Mode;initialParent?:string;
}) {
  const [mode,setMode]=useState<Mode>(initialMode);
  const [parent,setParent]=useState(initialParent??item.scope_id??"");
  const [newDirection,setNewDirection]=useState(label(item)+"方向");
  const [order,setOrder]=useState(String(item.fields.sort_order??0));
  const [preview,setPreview]=useState<BatchPreview|null>(null);
  const [planned,setPlanned]=useState<Record<string,unknown>|null>(null);
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  const branch=item.kind==="category"&&item.fields.role==="branch";
  const directTopics=tree.some(({record})=>record.kind==="topic"&&record.scope_id===item.id);
  const parents=tree.filter(({record})=>record.id!==item.id&&record.kind==="category"&&
    record.fields.role===(item.kind==="topic"?"direction":"branch"));

  function invalidate(){setPreview(null);setPlanned(null);setFailure("");}
  async function prepare(){
    setBusy(true);invalidate();
    try {
      const current=await request<Item>(token,"record get",{id:item.id});
      const baseline={action:mode,id:item.id,expect_revision:current.revision};
      const action=mode==="move" ? {...baseline,parent_id:parent||null,sort_order:Number(order)}
        :mode==="convert" ? {...baseline,role:branch?"direction":"branch",
          new_direction_title:!branch&&newDirection.trim()?newDirection.trim():null}
        :mode==="archive"?{...baseline,archived:current.archived_at===null}:baseline;
      const response=await request<BatchPreview>(token,"batch preview",{operations:[action]});
      setPreview(response);setPlanned(action);
    } catch (error) {setFailure(errorText(error));} finally {setBusy(false);}
  }
  async function apply(){
    if(!planned||!preview)return;
    setBusy(true);setFailure("");
    try {
      const needsApproval=mode==="convert"||mode==="delete";
      await request(token,"batch apply",{expect_workspace_revision:preview.workspace_revision,operations:[
        needsApproval?{...planned,confirmed:true}:planned,
      ]});
      onChanged();onClose();
    } catch (error) {setFailure(errorText(error));setPreview(null);} finally {setBusy(false);}
  }
  return <Modal title={"管理" + itemType(item) + " · " + label(item)} wide onClose={()=>{if(!busy)onClose();}}>
    <div className="segmented">
      {([
        ["move","移动",FolderTree],["convert","转换角色",ArrowLeftRight],
        ["archive",item.archived_at?"取消归档":"归档",Archive],["delete","移到回收站",Trash2],
      ] as const).filter(([value])=>value!=="convert"||item.kind==="category").map(([value,title,Icon])=>
        <button type="button" key={value} aria-pressed={mode===value} onClick={()=>{setMode(value);invalidate();}}>
          <Icon size={15}/>{title}
        </button>)}
    </div>
    {mode==="move"&&<div className="form-columns">
      <label>{item.kind==="topic"?"目标主方向":"上级分类"}<select value={parent} onChange={event=>{setParent(event.target.value);invalidate();}}>
        <option value="">{item.kind==="topic"?"请选择主方向":"工作区根目录"}</option>
        {parents.map(({record,depth})=><option value={record.id} key={record.id}>{"　".repeat(Math.min(depth,7))}{label(record)}</option>)}
      </select></label>
      <label>排序值<input type="number" step="1" value={order} onChange={event=>{setOrder(event.target.value);invalidate();}}/></label>
    </div>}
    {mode==="convert"&&<>
      <p className="quiet-note">目标角色为{branch?"选题方向":"普通分类"}。预览会列出板块、交叉关联和选题归属变化。</p>
      {!branch&&<label>{directTopics?"承接直属选题的新方向":"用于承接可恢复选题的新方向（可选）"}
        <input value={newDirection} onChange={event=>{setNewDirection(event.target.value);invalidate();}}/></label>}
    </>}
    {mode==="delete"&&<p className="quiet-note">此操作会把主树子项一并移到回收站。</p>}
    {mode==="archive"&&<p className="quiet-note">{item.archived_at?"取消归档后，对象会重新出现在默认列表。":"归档项目可通过筛选查看。"}</p>}
    {preview&&<Changes items={preview.changes}/>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
      <Button onClick={()=>void prepare()} disabled={busy || (mode==="move"&&item.kind==="topic"&&!parent)}>预览影响</Button>
      <Button variant={mode==="delete"?"danger":"primary"} onClick={()=>void apply()} disabled={!preview||busy}>确认执行</Button>
    </div>
  </Modal>;
}

function Changes({items}:{items:Change[]}) {
  return <section className="changes">
    <h3>影响 {items.length.toLocaleString()} 项</h3>
    {items.slice(0,150).map(item=><div className="diagnostic-row" key={item.id}>
      <strong>{item.title||item.kind}</strong>
      <small>{item.deleted?"移到回收站":item.previous_revision===null?"新增":"修订 "+item.revision}</small>
    </div>)}
  </section>;
}

export function RecordHistory({token,record,onClose,onChanged}:{
  token:string;record:Item;onClose:()=>void;onChanged:()=>void;
}) {
  const [history,setHistory]=useState<HistorySummary[]|null>(null);
  const [batch,setBatch]=useState<string|null>(null);
  const [entry,setEntry]=useState<HistoryEntry|null>(null);
  const [beforeBody,setBeforeBody]=useState<string|null>(null);
  const [preview,setPreview]=useState<BatchPreview|null>(null);
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  const [refresh,setRefresh]=useState(0);
  useEffect(()=>{
    let active=true;
    void request<List<HistorySummary>>(token,"history list",{record_id:record.id,limit:100}).then(result=>{
      if(active)setHistory(result.items);
    }).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[record.id,refresh,token]);
  async function read(operation:string){
    setBusy(true);setFailure("");setPreview(null);setBatch(operation);
    try{
      const result=await request<{entry:HistoryEntry;body:string|null}>(token,"history body",{operation_id:operation,record_id:record.id});
      setEntry(result.entry);setBeforeBody(result.body);
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  async function undo(apply:boolean){
    if(!batch)return;
    setBusy(true);setFailure("");
    try{
      if(apply&&preview){
        await request(token,"history undo",{batch_id:batch,expect_workspace_revision:preview.workspace_revision,confirmed:true});
        setPreview(null);setEntry(null);setBatch(null);setRefresh(current=>current+1);onChanged();
      }else setPreview(await request(token,"history preview-undo",{batch_id:batch}));
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  const previous=entry?.before?.fields??{};
  const changes=entry?Object.entries(entry.after.fields).filter(([key,value])=>JSON.stringify(value)!==JSON.stringify(previous[key])):[];
  return <Modal title={"历史记录 · "+label(record)} wide onClose={onClose}>
    {history?.length ? <div className="task-list">{history.map(item=><button className={"recent-row"+(batch===item.operation_id?" selected":"")} key={item.operation_id}
      type="button" onClick={()=>void read(item.operation_id)}>
      <History size={16}/><span><strong>{new Date(item.committed_at).toLocaleString()}</strong>
        <small>{item.operation_id}</small></span>
    </button>)}</div> : <Empty icon={History} title={history?"暂无历史记录":"正在读取历史"}/>}
    {entry&&<div className="output-result">
      <h3>{entry.before?"修订 "+entry.before.revision+" → "+entry.after.revision:"新建对象"}</h3>
      {changes.length>0&&<p className="muted">变更字段 {changes.map(([key])=>key).join("、")}</p>}
      {beforeBody!==null&&<textarea className="prompt-preview" readOnly aria-label="旧正文" value={beforeBody}/>}
    </div>}
    {preview&&<Changes items={preview.changes}/>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose}>关闭</Button>
      {batch&&<Button icon={RotateCcw} onClick={()=>void undo(false)} disabled={busy}>预览撤销批次</Button>}
      {preview&&<Button variant="primary" onClick={()=>void undo(true)} disabled={busy}>确认撤销</Button>}
    </div>
  </Modal>;
}

export function TrashDialog({token,onClose,onChanged}:{token:string;onClose:()=>void;onChanged:()=>void}) {
  const [rows,setRows]=useState<Item[]>([]);
  const [cursor,setCursor]=useState<string|null>(null);
  const [selected,setSelected]=useState<Item|null>(null);
  const [descendants,setDescendants]=useState(true);
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  const [version,setVersion]=useState(0);
  useEffect(()=>{
    let active=true;
    void request<List<Item>>(token,"record list",{deleted_only:true,include_archived:true,limit:300}).then(result=>{
      if(active){setRows(result.items);setCursor(result.next_cursor);}
    }).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[token,version]);
  async function more(){
    if(!cursor)return;
    try{
      const result=await request<List<Item>>(token,"record list",{deleted_only:true,include_archived:true,limit:300,cursor});
      setRows(previous=>[...previous,...result.items]);setCursor(result.next_cursor);
    }catch(error){setFailure(errorText(error));}
  }
  async function restore(){
    if(!selected)return;
    setBusy(true);setFailure("");
    try{
      await request(token,"batch apply",{operations:[{action:"restore",id:selected.id,expect_revision:selected.revision,descendants}]});
      setSelected(null);setVersion(index=>index+1);onChanged();
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  const ordered=[...rows].sort((left,right)=>(right.deleted_at??"").localeCompare(left.deleted_at??""));
  return <Modal title="工作区回收站" wide onClose={onClose}>
    <div className="task-list">{ordered.map(item=><button type="button" key={item.id}
      className={"recent-row"+(selected?.id===item.id?" selected":"")} onClick={()=>{setSelected(item);setFailure("");}}>
      <Trash2 size={16}/><span><strong>{label(item)}</strong><small>{itemType(item)} · {item.deleted_at?new Date(item.deleted_at).toLocaleString():""}</small></span>
    </button>)}</div>
    {!ordered.length&&<Empty icon={Trash2} title="回收站为空"/>}
    {cursor&&<Button onClick={()=>void more()}>加载更多</Button>}
    {selected&&<label className="check-field"><input type="checkbox" checked={descendants} onChange={event=>setDescendants(event.target.checked)}/>
      一并恢复同批下属项目</label>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose}>关闭</Button>
      <Button variant="primary" icon={RotateCcw} onClick={()=>void restore()} disabled={!selected||busy}>恢复所选项目</Button></div>
  </Modal>;
}

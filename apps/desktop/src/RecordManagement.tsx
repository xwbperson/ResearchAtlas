import { useEffect, useState } from "react";
import { Archive, ArrowLeftRight, FolderTree, History, RotateCcw, Trash2 } from "lucide-react";
import { applyTrashPurge, errorCode, errorText, field, itemType, label, previewTrashPurge, request,
  type BatchResult, type Item, type List, type Markdown, type TrashPurgePreview, type TreeEntry } from "./api";
import { Button, Empty, Modal } from "./components";
import { ancestorIds } from "./TreeOperations";

interface Change { id:string; title:string; kind:string; previous_revision:number|null; revision:number; deleted:boolean }
export interface BatchPreview { workspace_revision:number; changes:Change[] }
interface HistorySummary { operation_id:string; committed_at:string; records_changed:number }
interface HistoryEntry { before:Item|null; after:Item; before_body_path:string|null }
type HistoryDetail = {entry:HistoryEntry;body:string|null};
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
      ] as const).filter(([value])=>value==="move"?item.kind==="category"||item.kind==="topic":
        value!=="convert"||item.kind==="category").map(([value,title,Icon])=>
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
    {mode==="delete"&&<p className="quiet-note">{item.kind==="reference"
      ?"预览将列出随文献移到回收站的阅读笔记、关联和证据。":"此操作会把主树子项一并移到回收站。"}</p>}
    {mode==="archive"&&<p className="quiet-note">{item.archived_at?"取消归档后，对象会重新出现在默认列表。":"归档项目可通过筛选查看。"}</p>}
    {preview&&<Changes items={preview.changes}/>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
      <Button onClick={()=>void prepare()} disabled={busy || (mode==="move"&&item.kind==="topic"&&!parent)}>预览影响</Button>
      <Button variant={mode==="delete"?"danger":"primary"} onClick={()=>void apply()} disabled={!preview||busy}>确认执行</Button>
    </div>
  </Modal>;
}

export function Changes({items}:{items:Change[]}) {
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
  const [history,setHistory]=useState<List<HistorySummary>|null>(null);
  const [batch,setBatch]=useState<string|null>(null);
  const [detail,setDetail]=useState<HistoryDetail|null>(null);
  const [undoPlan,setUndoPlan]=useState<{preview:BatchPreview;operation:string}|null>(null);
  const [bodyPlan,setBodyPlan]=useState<{current:Markdown;operation:string}|null>(null);
  const [listFailure,setListFailure]=useState("");
  const [failure,setFailure]=useState("");
  const [notice,setNotice]=useState("");
  const [busy,setBusy]=useState(false);
  const [refresh,setRefresh]=useState(0);
  const selected=history?.items.find(item=>item.operation_id===batch);
  const group=record.kind==="section"||record.kind==="resource"||record.kind==="prompt" ? record.kind : null;
  const {entry,body:beforeBody}=detail??{entry:null,body:null};
  const canRestore=group&&record.source!=="builtin"&&!record.deleted_at&&beforeBody!==null;
  useEffect(()=>{
    let active=true;
    setListFailure("");
    void request<List<HistorySummary>>(token,"history list",{record_id:record.id,limit:30}).then(result=>{
      if(active)setHistory(result);
    }).catch(error=>{if(active)setListFailure(errorText(error));});
    return()=>{active=false;};
  },[record.id,refresh,token]);
  async function more(){
    if(!history?.next_cursor)return;
    setBusy(true);setListFailure("");
    try{
      const next=await request<List<HistorySummary>>(token,"history list",{
        record_id:record.id,before_operation:history.next_cursor,limit:30,
      });
      setHistory({items:[...history.items,...next.items],next_cursor:next.next_cursor});
    }catch(error){setListFailure(errorText(error));}finally{setBusy(false);}
  }
  async function read(operation:string){
    setBusy(true);setFailure("");setNotice("");setUndoPlan(null);setBodyPlan(null);setDetail(null);setBatch(operation);
    try{
      setDetail(await request<HistoryDetail>(token,"history body",{operation_id:operation,record_id:record.id}));
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  function finish(message:string){
    setUndoPlan(null);setBodyPlan(null);setDetail(null);setBatch(null);
    setHistory(null);setRefresh(current=>current+1);setNotice(message);onChanged();
  }
  async function undo(apply:boolean){
    if(!batch)return;
    setBusy(true);setFailure("");setNotice("");setBodyPlan(null);
    try{
      if(apply&&undoPlan){
        await request(token,"history undo",{
          batch_id:batch,expect_workspace_revision:undoPlan.preview.workspace_revision,
          operation_id:undoPlan.operation,confirmed:true,
        });
        finish("已撤销批次");
      }else{
        setUndoPlan(null);
        const preview=await request<BatchPreview>(token,"history preview-undo",{batch_id:batch});
        setUndoPlan({preview,operation:crypto.randomUUID()});
      }
    }catch(error){
      setFailure(errorText(error));
      if(["REVISION_CONFLICT","PLAN_STALE"].includes(errorCode(error)))setUndoPlan(null);
    }finally{setBusy(false);}
  }
  async function reviewBody(){
    if(!group||!canRestore)return;
    setBusy(true);setFailure("");setNotice("");setUndoPlan(null);setBodyPlan(null);
    try{
      const current=await request<Markdown>(token,group+" get",{id:record.id});
      if(current.record.deleted_at||!["available","unregistered"].includes(current.state)){
        setFailure("当前正文需要先在编辑器中同步或通过诊断修复。");
      }else if(current.body===beforeBody){
        setNotice("当前正文已与所选历史正文一致。");
      }else setBodyPlan({current,operation:crypto.randomUUID()});
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  async function restoreBody(){
    if(!group||!bodyPlan||beforeBody===null)return;
    setBusy(true);setFailure("");
    try{
      const result=await request<BatchResult>(token,group+" set-content",{
        id:record.id,expect_revision:bodyPlan.current.record.revision,
        expect_body_hash:bodyPlan.current.record.body_hash,body:beforeBody,operation_id:bodyPlan.operation,
      });
      const saved=result.data.results[0];
      finish(saved?"已恢复正文 · 修订 "+saved.revision:"已恢复正文");
    }catch(error){
      setFailure(errorText(error));
      if(["REVISION_CONFLICT","BODY_CONFLICT","PLAN_STALE"].includes(errorCode(error)))setBodyPlan(null);
    }finally{setBusy(false);}
  }
  const previous=entry?.before?.fields??{};
  const current=entry?.after.fields??{};
  const fields=[...new Set([...Object.keys(previous),...Object.keys(current)])]
    .filter(key=>JSON.stringify(previous[key])!==JSON.stringify(current[key]));
  const valueText=(value:unknown)=>value===undefined?"（无）":typeof value==="string"?value:JSON.stringify(value);
  return <Modal title={"历史记录 · "+label(record)} wide onClose={()=>{if(!busy)onClose();}}>
    {history?.items.length ? <div className="task-list">{history.items.map(item=><button className={"recent-row"+(batch===item.operation_id?" selected":"")} key={item.operation_id}
      type="button" disabled={busy} onClick={()=>void read(item.operation_id)}>
      <History size={16}/><span><strong>{new Date(item.committed_at).toLocaleString()}</strong>
        <small>{item.operation_id}</small></span>
    </button>)}</div> : !listFailure&&<Empty icon={History} title={history?"暂无历史记录":"正在读取历史"}/>}
    {listFailure&&<div className="inline-actions">
      <span role="alert" className="form-error">{listFailure}</span>
      <Button disabled={busy} onClick={()=>setRefresh(value=>value+1)}>重新读取</Button>
    </div>}
    {history?.next_cursor&&<Button disabled={busy} onClick={()=>void more()}>加载更早记录</Button>}
    {entry&&<div className="output-result">
      <h3>{entry.before?"修订 "+entry.before.revision+" → "+entry.after.revision:"新建对象"}</h3>
      <p className="muted">记录来源 {entry.after.source}{selected&&" · "+new Date(selected.committed_at).toLocaleString()}</p>
      {entry.before&&entry.before.scope_id!==entry.after.scope_id&&
        <p>所属范围 {entry.before.scope_id??"根目录"} → {entry.after.scope_id??"根目录"}</p>}
      {entry.before&&entry.before.deleted_at!==entry.after.deleted_at&&
        <p>{entry.after.deleted_at?"移到回收站":"从回收站恢复"}</p>}
      {entry.before&&entry.before.archived_at!==entry.after.archived_at&&
        <p>{entry.after.archived_at?"归档":"取消归档"}</p>}
      {fields.length>0&&<details>
        <summary>变更字段（{fields.length}）</summary>
        {fields.map(key=><section key={key} className="history-field">
          <h4>{key}</h4><div className="form-columns">
            <div><small>改动前</small><pre>{valueText(previous[key])}</pre></div>
            <div><small>改动后</small><pre>{valueText(current[key])}</pre></div>
          </div>
        </section>)}
      </details>}
      {beforeBody!==null&&<label>历史正文 · 修订 {entry.before?.revision}
        <textarea className="prompt-preview" readOnly value={beforeBody}/>
      </label>}
    </div>}
    {bodyPlan&&<div className="output-result">
      <h3>恢复正文为新修订</h3>
      <p>确认后将用上方历史正文生成新修订。当前正文和历史操作可继续在历史中查看。</p>
      <label>当前正文 · 修订 {bodyPlan.current.record.revision}
        <textarea className="prompt-preview" readOnly value={bodyPlan.current.body??""}/>
      </label>
    </div>}
    {undoPlan&&<Changes items={undoPlan.preview.changes}/>}
    {notice&&<p role="status">{notice}</p>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>关闭</Button>
      {batch&&!bodyPlan&&<Button icon={RotateCcw} onClick={()=>void undo(false)} disabled={busy}>预览撤销批次</Button>}
      {canRestore&&!undoPlan&&!bodyPlan&&<Button onClick={()=>void reviewBody()} disabled={busy}>预览恢复正文</Button>}
      {bodyPlan&&<>
        <Button onClick={()=>setBodyPlan(null)} disabled={busy}>取消恢复</Button>
        <Button variant="primary" onClick={()=>void restoreBody()} disabled={busy}>确认恢复正文</Button>
      </>}
      {undoPlan&&<>
        <Button onClick={()=>setUndoPlan(null)} disabled={busy}>取消撤销</Button>
        <Button variant="primary" onClick={()=>void undo(true)} disabled={busy}>确认撤销批次</Button>
      </>}
    </div>
  </Modal>;
}

interface RestoreLocation {
  id:string;
  title:string;
}

function hasRestoreLocation(item: Item) {
  return item.kind === "category" || item.kind === "topic" || item.kind === "attachment_folder";
}

async function restoreLocations(token: string, item: Item): Promise<RestoreLocation[]> {
  if (!hasRestoreLocation(item)) return [];
  const folders = item.kind === "attachment_folder";
  const records = folders
    ? await request<Item[]>(token, "attachment folders", {owner_id:field(item,"owner_id")})
    : (await request<TreeEntry[]>(token, "category tree", {include_archived:true})).map(({record})=>record);
  const known = new Map(records.map(record=>[record.id,record]));
  const role = item.kind === "topic" ? "direction" : "branch";
  return records.filter(record=>record.id!==item.id && !record.deleted_at &&
    (folders || (record.kind==="category" && record.fields.role===role))).map(record=>{
    const path = ancestorIds(record.id,known).reverse().map(id=>known.get(id)).filter((parent): parent is Item=>!!parent);
    return {id:record.id,title:[...path,record].map(label).join(" / ")+(record.archived_at?"（已归档）":"")};
  }).sort((left,right)=>left.title.localeCompare(right.title,"zh-CN"));
}

function trashPage(token:string, showBatchChildren:boolean, cursor?:string) {
  return request<List<Item>>(token,"record list",{
    deleted_only:true,include_archived:true,trash_roots_only:!showBatchChildren,limit:300,cursor,
  });
}

export function TrashDialog({token,onClose,onChanged}:{token:string;onClose:()=>void;onChanged:()=>void}) {
  const [rows,setRows]=useState<Item[]>([]);
  const [cursor,setCursor]=useState<string|null>(null);
  const [selected,setSelected]=useState<Item|null>(null);
  const [showBatchChildren,setShowBatchChildren]=useState(false);
  const [descendants,setDescendants]=useState(true);
  const [failure,setFailure]=useState("");
  const [loading,setLoading]=useState(true);
  const [busy,setBusy]=useState(false);
  const [version,setVersion]=useState(0);
  const [purge,setPurge]=useState<{preview:TrashPurgePreview;operation:string}|null>(null);
  const [confirmation,setConfirmation]=useState("");
  const [notice,setNotice]=useState("");
  const [destination,setDestination]=useState("original");
  const [originalParent,setOriginalParent]=useState<Item|null>(null);
  const [locations,setLocations]=useState<RestoreLocation[]|null>(null);
  const [locationsFailure,setLocationsFailure]=useState("");
  const [locationAttempt,setLocationAttempt]=useState(0);
  const [restorePlan,setRestorePlan]=useState<{preview:BatchPreview;mutation:Record<string,unknown>;operation:string}|null>(null);
  const parentId = selected?.scope_id || (selected?.kind==="attachment_folder" ? field(selected,"owner_id") : null);
  useEffect(()=>{
    let active=true;
    setLoading(true);
    void trashPage(token,showBatchChildren).then(result=>{
      if(active){setRows(result.items);setCursor(result.next_cursor);}
    }).catch(error=>{if(active)setFailure(errorText(error));})
      .finally(()=>{if(active)setLoading(false);});
    return()=>{active=false;};
  },[token,version,showBatchChildren]);
  useEffect(()=>{
    setOriginalParent(null);setLocations(null);setLocationsFailure("");
    if (!selected) return;
    let active=true;
    if (parentId) {
      void request<Item>(token,"record get",{id:parentId}).then(parent=>{if(active)setOriginalParent(parent);}).catch(()=>{});
    }
    void restoreLocations(token,selected).then(result=>{if(active)setLocations(result);})
      .catch(error=>{if(active)setLocationsFailure(errorText(error));});
    return ()=>{active=false;};
  },[token,selected,parentId,locationAttempt]);

  function resetRestore() {
    setRestorePlan(null);setFailure("");setNotice("");
  }

  async function more(){
    if(!cursor||loading||busy)return;
    setBusy(true);
    setFailure("");
    try{
      const result=await trashPage(token,showBatchChildren,cursor);
      setRows(previous=>[...previous,...result.items]);setCursor(result.next_cursor);
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  async function reviewRestore(){
    if(!selected)return;
    setBusy(true);setFailure("");
    setRestorePlan(null);
    try{
      const mutation={action:"restore",id:selected.id,expect_revision:selected.revision,descendants,
        ...(destination==="root"?{to_root:true}:destination==="original"?{}:{parent_id:destination})};
      const preview=await request<BatchPreview>(token,"batch preview",{operations:[mutation]});
      setRestorePlan({preview,mutation,operation:crypto.randomUUID()});
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  async function confirmRestore(){
    if(!restorePlan)return;
    setBusy(true);setFailure("");
    try{
      const result=await request<BatchResult<Item[]>>(token,"batch apply",{
        operation_id:restorePlan.operation,expect_workspace_revision:restorePlan.preview.workspace_revision,
        operations:[restorePlan.mutation],
      });
      const restored=new Set((result.data.results[0]??[]).map(item=>item.id));
      setRows(current=>current.filter(item=>!restored.has(item.id)));
      setSelected(null);setDestination("original");setRestorePlan(null);
      setVersion(index=>index+1);setNotice("已恢复所选项目");onChanged();
    }catch(error){
      setFailure(errorText(error));
      if (["REVISION_CONFLICT","PLAN_STALE"].includes(errorCode(error))) setRestorePlan(null);
    }finally{setBusy(false);}
  }
  async function reviewPurge() {
    if (!selected?.delete_batch_id) return;
    setBusy(true);
    setFailure("");
    setRestorePlan(null);
    setConfirmation("");
    try {
      const preview = await previewTrashPurge(token, selected.delete_batch_id);
      setPurge({preview, operation:crypto.randomUUID()});
    } catch (error) { setFailure(errorText(error)); }
    finally { setBusy(false); }
  }
  async function confirmPurge() {
    if (!purge || purge.preview.blockers.length || confirmation !== "永久清理") return;
    setBusy(true);
    setFailure("");
    try {
      const result = await applyTrashPurge(token, purge.operation, purge.preview, confirmation);
      setRows(previous => previous.filter(item => item.delete_batch_id !== purge.preview.batch_id));
      setPurge(null);
      setSelected(null);
      setConfirmation("");
      setVersion(index => index + 1);
      setNotice(`已永久清理 ${result.data.purged_records} 个对象`);
      onChanged();
    } catch (error) { setFailure(errorText(error)); }
    finally { setBusy(false); }
  }
  const ordered=[...rows].sort((left,right)=>(right.deleted_at??"").localeCompare(left.deleted_at??""));
  return <Modal title="工作区回收站" wide onClose={()=>{if (!busy) onClose();}}>
    {notice&&<p role="status">{notice}</p>}
    <label className="check-field"><input type="checkbox" checked={showBatchChildren} disabled={loading||busy||!!purge}
      onChange={event=>{
        setShowBatchChildren(event.target.checked);setRows([]);setCursor(null);setLoading(true);
        setSelected(null);setDestination("original");resetRestore();
      }}/>显示同批下属项目</label>
    {loading&&<p role="status">正在读取回收站</p>}
    {!loading&&<div className="task-list">{ordered.map(item=><button type="button" key={item.id}
      className={"recent-row"+(selected?.id===item.id?" selected":"")} disabled={busy||!!purge}
      onClick={()=>{setSelected(item);setDestination("original");resetRestore();}}>
      <Trash2 size={16}/><span><strong>{label(item)}</strong><small>{itemType(item)} · {item.deleted_at?new Date(item.deleted_at).toLocaleString():""}</small></span>
    </button>)}</div>}
    {!loading&&!ordered.length&&!failure&&<Empty icon={Trash2} title="回收站为空"/>}
    {!loading&&cursor&&<Button disabled={busy||!!purge} onClick={()=>void more()}>加载更多</Button>}
    {selected&&!purge&&<>
      <p className="muted">原位置 {originalParent ? label(originalParent)+(originalParent.deleted_at?"（已删除）":"")
        : parentId ?? "工作区根目录"}{selected.delete_batch_id && ` · 删除批次 ${selected.delete_batch_id}`}</p>
      {hasRestoreLocation(selected)&&<label>恢复位置<select value={destination} disabled={busy}
        onChange={event=>{setDestination(event.target.value);resetRestore();}}>
        <option value="original">原位置</option>
        {selected.kind==="category"&&<option value="root">工作区根目录</option>}
        {selected.kind==="attachment_folder"&&locations&&<option value="root">所属对象的附件根目录</option>}
        {locations?.filter(location=>location.id!==selected.scope_id).map(location=>
          <option value={location.id} key={location.id}>{location.title}</option>)}
      </select></label>}
      {hasRestoreLocation(selected) && locationsFailure && <div className="inline-actions">
        <span role="alert" className="form-error">{locationsFailure}</span>
        <Button disabled={busy} onClick={()=>setLocationAttempt(value=>value+1)}>重试读取恢复位置</Button>
      </div>}
      {hasRestoreLocation(selected) && !locations && !locationsFailure && <p role="status" className="muted">正在读取可选上级</p>}
      <label className="check-field"><input type="checkbox" checked={descendants} disabled={busy}
        onChange={event=>{setDescendants(event.target.checked);resetRestore();}}/>一并恢复同批下属项目</label>
      {restorePlan && <Changes items={restorePlan.preview.changes}/>}
    </>}
    {purge&&<section aria-label="永久清理预览">
      <h3>清理此批次的 {purge.preview.items.length} 个对象</h3>
      <p className="muted">删除批次 {purge.preview.batch_id}
        {purge.preview.items[0]?.deleted_at && <> · {new Date(purge.preview.items[0].deleted_at).toLocaleString()}</>}
      </p>
      <ul className="task-list">
        {purge.preview.items.map(item=><li key={item.id}>
          <strong>{item.title||item.id}</strong> <span className="muted">· 原位置 {item.parent??"工作区根目录"}</span>
        </li>)}
      </ul>
      {purge.preview.blockers.length>0 ? <ul className="form-error">
        {purge.preview.blockers.map(blocker=><li key={blocker.reason+blocker.related_id}>
          {blocker.reason}（{blocker.related_id}）
        </li>)}
      </ul> : <>
        <p>清理后无法从此工作区恢复这些对象及其历史正文。共享附件文件会保留。</p>
        <label>输入“永久清理”确认
          <input value={confirmation} onChange={event=>setConfirmation(event.target.value)} disabled={busy}/>
        </label>
      </>}
    </section>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    <div className="modal-actions">
      {purge ? <>
        <Button disabled={busy} onClick={()=>{setPurge(null);setConfirmation("");setFailure("");}}>返回</Button>
        <Button disabled={busy} onClick={()=>void reviewPurge()}>重新预览</Button>
        <Button variant="danger" icon={Trash2} onClick={()=>void confirmPurge()}
          disabled={busy||purge.preview.blockers.length>0||confirmation!=="永久清理"}>确认永久清理</Button>
      </> : <>
        <Button onClick={onClose} disabled={busy}>关闭</Button>
        <Button onClick={()=>void reviewPurge()} disabled={!selected?.delete_batch_id||busy}>预览永久清理</Button>
        <Button icon={RotateCcw} onClick={()=>void reviewRestore()} disabled={!selected||busy}>预览恢复</Button>
        {restorePlan&&<Button variant="primary" onClick={()=>void confirmRestore()} disabled={busy}>确认恢复</Button>}
      </>}
    </div>
  </Modal>;
}

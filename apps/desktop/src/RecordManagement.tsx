import { useEffect, useMemo, useState } from "react";
import { Archive, ArrowLeftRight, FolderTree, History, RotateCcw, Trash2 } from "lucide-react";
import { applyTrashPurge, errorCode, errorText, field, itemType, label, previewTrashPurge, request,
  type BatchResult, type Item, type List, type Markdown, type SearchHit, type TrashPurgePreview, type TreeEntry } from "./api";
import { Button, Empty, Modal } from "./components";
import { ancestorIds, isUnclassifiedRoot, UNCLASSIFIED_PARENT } from "./TreeOperations";
import { LocationPicker } from "./LocationPicker";
import { treeLocationChoices, treePathLabels, visibleResearchTree } from "./treePaths";

interface Change { id:string; title:string; kind:string; previous_revision:number|null; revision:number; deleted:boolean }
export interface BatchPreview { workspace_revision:number; changes:Change[] }
interface HistorySummary { operation_id:string; committed_at:string; records_changed:number; operation_source:string|null }
interface HistoryEntry { before:Item|null; after:Item; before_body_path:string|null }
type HistoryDetail = {entry:HistoryEntry;body:string|null};
const operationSources:Record<string,string> = {
  manual:"手动操作",import:"数据包导入",ai:"调研任务回写或 AI 包导入",
  external_edit:"外部文件编辑",undo:"撤销操作",repair:"数据修复",
};
function operationSource(source:string|null|undefined) {
  return source ? operationSources[source] ?? source : "早期记录未登记";
}
type Mode="move"|"convert"|"archive"|"delete";

export function RecordManagement({token,item,tree,onClose,onChanged,initialMode="move",initialParent}:{
  token:string;item:Item;tree:TreeEntry[];onClose:()=>void;onChanged:()=>void;initialMode?:Mode;initialParent?:string;
}) {
  const [mode,setMode]=useState<Mode>(initialMode);
  const [parent,setParent]=useState(initialParent??item.scope_id??"");
  const [newDirection,setNewDirection]=useState(label(item)+"方向");
  const [order,setOrder]=useState(String(item.fields.sort_order??0));
  const [keepChildren,setKeepChildren]=useState(false);
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  const branch=item.kind==="category"&&item.fields.role==="branch";
  const directTopics=tree.some(({record})=>record.kind==="topic"&&record.scope_id===item.id);
  const known = useMemo(()=>new Map(tree.map(({record})=>[record.id,record])),[tree]);
  const paths = useMemo(()=>treePathLabels(tree),[tree]);
  const locations = useMemo(() => treeLocationChoices(tree.filter(({record})=>record.id!==item.id&&record.kind==="category"&&
    record.fields.role===(item.kind==="topic"?"direction":"branch")&&!ancestorIds(record.id,known).includes(item.id)), paths),
    [item.id, item.kind, known, paths, tree]);

  const actionTitle = {
    move:"移动",convert:"转换角色",archive:item.archived_at?"取消归档":"归档",delete:"移到回收站",
  }[mode];
  async function apply(){
    if(busy)return;
    setBusy(true);setFailure("");
    try {
      const current=await request<Item>(token,"record get",{id:item.id});
      const baseline={action:mode,id:item.id,expect_revision:current.revision};
      const action=mode==="move" ? (parent===UNCLASSIFIED_PARENT
        ? {...baseline,unclassified:true,sort_order:Number(order)}
        : {...baseline,parent_id:parent||null,sort_order:Number(order)})
        :mode==="convert" ? {...baseline,role:branch?"direction":"branch",
          new_direction_title:!branch&&newDirection.trim()?newDirection.trim():null}
        :mode==="archive"?{...baseline,archived:!item.archived_at}
        :keepChildren?{...baseline,keep_children_unclassified:true}:baseline;
      if(mode==="convert"||mode==="delete"){
        const checked=await request<BatchPreview>(token,"batch preview",{operations:[action]});
        await request(token,"batch apply",{expect_workspace_revision:checked.workspace_revision,
          operations:[{...action,confirmed:true}]});
      }else{
        await request(token,"batch apply",{operations:[action]});
      }
      onChanged();onClose();
    } catch (error) {setFailure(errorText(error));} finally {setBusy(false);}
  }
  return <Modal title={"管理" + itemType(item) + " · " + label(item)} wide onClose={()=>{if(!busy)onClose();}}>
    <div className="segmented">
      {([
        ["move","移动",FolderTree],["convert","转换角色",ArrowLeftRight],
        ["archive",item.archived_at?"取消归档":"归档",Archive],["delete","移到回收站",Trash2],
      ] as const).filter(([value])=>value==="move"?item.kind==="category"||item.kind==="topic":
        value!=="convert"||item.kind==="category").map(([value,title,Icon])=>
        <button type="button" key={value} disabled={busy} aria-pressed={mode===value} onClick={()=>{setMode(value);setFailure("");}}>
          <Icon size={15}/>{title}
        </button>)}
    </div>
    {mode==="move"&&<>
      <LocationPicker name={item.kind==="topic"?"目标主方向":"上级分类"} choices={locations} value={parent}
        disabled={busy} onChange={id=>{setParent(id);setFailure("");}}>
        <option value="">{item.kind==="topic"?"请选择主方向":"工作区根目录"}</option>
        <option value={UNCLASSIFIED_PARENT}>未分类</option>
      </LocationPicker>
      <label>排序值<input type="number" step="1" value={order} disabled={busy} onChange={event=>{setOrder(event.target.value);setFailure("");}}/></label>
      {parent && parent!==UNCLASSIFIED_PARENT && <p className="quiet-note path-hint">目标位置 · {paths.get(parent)??parent}</p>}
    </>}
    {mode==="convert"&&<>
      <p className="quiet-note">将转换为{branch?"选题方向":"普通分类"}，并按新角色调整板块、交叉关联和选题归属。</p>
      {!branch&&<label>{directTopics?"承接直属选题的新方向":"用于承接可恢复选题的新方向（可选）"}
        <input value={newDirection} disabled={busy} onChange={event=>{setNewDirection(event.target.value);setFailure("");}}/></label>}
    </>}
    {mode==="delete"&&<>
      {item.kind==="category"&&<label className="check-field">
        <input type="checkbox" checked={keepChildren} disabled={busy}
          onChange={event=>{setKeepChildren(event.target.checked);setFailure("");}}/>
        保留下属节点并移到未分类
      </label>}
      <p className="quiet-note">{keepChildren
        ? "只删除当前节点及其自身内容，下属节点会连同各自的内容转到「未分类」。"
        : item.kind==="topic" ? "选题、调研板块和正文将一起移到回收站。" : "此对象及其下属内容将一起移到回收站。"}</p>
    </>}
    {mode==="archive"&&<p className="quiet-note">{item.archived_at?"取消归档后，对象会重新出现在默认列表。":"归档项目可通过筛选查看。"}</p>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
      <Button variant={mode==="delete"?"danger":"primary"} onClick={()=>void apply()}
        disabled={busy || (mode==="move"&&item.kind==="topic"&&!parent)}>{actionTitle}</Button>
    </div>
  </Modal>;
}

export function RecordHistory({token,record,onClose,onChanged}:{
  token:string;record:Item;onClose:()=>void;onChanged:()=>void;
}) {
  const [history,setHistory]=useState<List<HistorySummary>|null>(null);
  const [batch,setBatch]=useState<string|null>(null);
  const [detail,setDetail]=useState<HistoryDetail|null>(null);
  const [listFailure,setListFailure]=useState("");
  const [failure,setFailure]=useState("");
  const [notice,setNotice]=useState("");
  const [busy,setBusy]=useState(false);
  const [refresh,setRefresh]=useState(0);
  const [bodyBaseline,setBodyBaseline]=useState<string|null>(()=>record.body_hash);
  const [restoreConflict,setRestoreConflict]=useState<Markdown|null>(null);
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
    setBusy(true);setFailure("");setNotice("");setRestoreConflict(null);setDetail(null);setBatch(operation);
    try{
      setDetail(await request<HistoryDetail>(token,"history body",{operation_id:operation,record_id:record.id}));
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  function finish(message:string){
    setDetail(null);setBatch(null);setRestoreConflict(null);
    setHistory(null);setRefresh(current=>current+1);setNotice(message);onChanged();
  }
  async function undo(){
    if(!batch||busy)return;
    setBusy(true);setFailure("");setNotice("");
    try{
      const checked=await request<BatchPreview>(token,"history preview-undo",{batch_id:batch});
      await request(token,"history undo",{
        batch_id:batch,expect_workspace_revision:checked.workspace_revision,
        operation_id:crypto.randomUUID(),confirmed:true,
      });
      finish("已撤销批次");
    }catch(error){
      setFailure(errorText(error));
    }finally{setBusy(false);}
  }
  async function restoreBody(){
    if(!group||!batch||!canRestore||busy||restoreConflict)return;
    setBusy(true);setFailure("");setNotice("");
    try{
      const result=await request<{changed:boolean;data:{record:Item}}>(token,"history restore-body",{
        record_id:record.id,batch_id:batch,expect_body_hash:bodyBaseline,operation_id:crypto.randomUUID(),
      });
      const saved=result.data.record;
      setBodyBaseline(saved.body_hash);
      if(result.changed) finish("已恢复正文 · 修订 "+saved.revision);
      else { setNotice("当前正文已与所选历史正文一致。");onChanged(); }
    }catch(error){
      if(errorCode(error)!=="BODY_CONFLICT") {
        setFailure(errorText(error));
        return;
      }
      try {
        const current=await request<Markdown>(token,group+" get",{id:record.id});
        if(current.record.deleted_at||!["available","unregistered"].includes(current.state)){
          throw new Error("当前正文需要先在编辑器中同步或通过诊断修复。");
        }
        setRestoreConflict(current);
        setFailure("当前正文已变化，尚未恢复历史版本。请先核对当前内容。");
      } catch (readError) {
        setFailure(errorText(readError));
      }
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
        <small>{operationSource(item.operation_source)} · {item.operation_id}</small></span>
    </button>)}</div> : !listFailure&&<Empty icon={History} title={history?"暂无历史记录":"正在读取历史"}/>}
    {listFailure&&<div className="inline-actions">
      <span role="alert" className="form-error">{listFailure}</span>
      <Button disabled={busy} onClick={()=>setRefresh(value=>value+1)}>重新读取</Button>
    </div>}
    {history?.next_cursor&&<Button disabled={busy} onClick={()=>void more()}>加载更早记录</Button>}
    {entry&&<div className="output-result">
      <h3>{entry.before?"修订 "+entry.before.revision+" → "+entry.after.revision:"新建对象"}</h3>
      <p className="muted">操作来源 {operationSource(selected?.operation_source)}{selected&&" · "+new Date(selected.committed_at).toLocaleString()}</p>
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
    {notice&&<p role="status">{notice}</p>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    {restoreConflict&&<div className="inline-alert">
      <p>当前正文已在打开历史记录后发生变化。确认前不会覆盖这份内容。</p>
      {restoreConflict.body===null ? <p>当前尚无已登记正文。</p> :
        <label>当前正文<textarea className="prompt-preview" readOnly value={restoreConflict.body}/></label>}
      <div className="inline-actions">
        <Button disabled={busy} onClick={()=>{
          setBodyBaseline(restoreConflict.record.body_hash);setRestoreConflict(null);setFailure("");
          setNotice("已确认当前正文，请再次点击恢复此正文。");
        }}>确认以当前正文为基线</Button>
        <Button disabled={busy} onClick={()=>{setRestoreConflict(null);setFailure("");setNotice("已保留当前正文。");}}>保留当前正文</Button>
      </div>
    </div>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>关闭</Button>
      {batch&&<Button icon={RotateCcw} onClick={()=>void undo()} disabled={busy}>撤销批次</Button>}
      {canRestore&&<Button variant="primary" onClick={()=>void restoreBody()} disabled={busy||!!restoreConflict}>恢复此正文</Button>}
    </div>
  </Modal>;
}

interface RestoreLocation {
  id:string;
  title:string;
}

type LocatedRecord = Pick<SearchHit,"record"|"path"|"archived">;
type RestoreOrigin = {
  path: string;
  issue?: string;
  archived?: boolean;
  ownerUnavailable?: boolean;
};

function hasRestoreLocation(item: Item) {
  return item.kind === "category" || item.kind === "topic" || item.kind === "attachment_folder";
}

async function restoreOrigin(token:string, item:Item): Promise<RestoreOrigin> {
  async function locate(id:string) {
    return request<LocatedRecord>(token,"record location",{id}).catch(error=>{
      if(errorCode(error)==="RECORD_NOT_FOUND")return null;
      throw error;
    });
  }
  const folder=item.kind==="attachment_folder";
  const owner=folder?await locate(field(item,"owner_id")):null;
  if(folder&&(!owner||owner.record.deleted_at)){
    return {path:owner?.path.join(" / ")??"所属对象",
      issue:owner?"请先恢复所属对象。":"所属对象已不可用。",ownerUnavailable:true};
  }
  if(!item.scope_id)return {path:owner?[...owner.path,"附件根目录"].join(" / "):"工作区根目录",
    archived:owner?.archived};
  const parent=await locate(item.scope_id);
  const path=[...(owner?.path??[]),...(parent?.path??[item.scope_id])].join(" / ");
  if(!parent)return {path,issue:"原上级已不可用。"};
  if(parent.record.deleted_at)return {path,issue:"原上级在回收站中。"};
  if((item.kind==="category"||item.kind==="topic")&&
      (parent.record.kind!=="category"||parent.record.fields.role!==(item.kind==="topic"?"direction":"branch"))){
    return {path,issue:"原上级的类型已改变。"};
  }
  return {path,archived:parent.archived||owner?.archived};
}

async function restoreLocations(token: string, item: Item): Promise<RestoreLocation[]> {
  if (!hasRestoreLocation(item)) return [];
  const folders = item.kind === "attachment_folder";
  const records = folders
    ? await request<Item[]>(token, "attachment folders", {owner_id:field(item,"owner_id")})
    : (await request<TreeEntry[]>(token, "category tree", {include_archived:true})).map(({record})=>record);
  const tree=records.map(record=>({record,depth:0}));
  const paths=treePathLabels(tree);
  const active=new Set(visibleResearchTree(tree).map(({record})=>record.id));
  const role = item.kind === "topic" ? "direction" : "branch";
  return records.filter(record=>record.id!==item.id && !record.deleted_at &&
    (folders || (record.kind==="category" && record.fields.role===role))).map(record=>({
    id:record.id,title:(paths.get(record.id)??label(record))+(active.has(record.id)?"":"（已归档）"),
  })).sort((left,right)=>left.title.localeCompare(right.title,"zh-CN"));
}

function trashPage(token:string, cursor?:string) {
  return request<List<Item>>(token,"record list",{
    deleted_only:true,include_archived:true,trash_roots_only:true,limit:300,cursor,
  });
}

export function TrashDialog({token,onClose,onChanged}:{token:string;onClose:()=>void;onChanged:()=>void}) {
  const [rows,setRows]=useState<Item[]>([]);
  const [cursor,setCursor]=useState<string|null>(null);
  const [selected,setSelected]=useState<Item|null>(null);
  const [failure,setFailure]=useState("");
  const [loading,setLoading]=useState(true);
  const [busy,setBusy]=useState(false);
  const [version,setVersion]=useState(0);
  const [purge,setPurge]=useState<{preview:TrashPurgePreview;operation:string}|null>(null);
  const [confirmation,setConfirmation]=useState("");
  const [notice,setNotice]=useState("");
  const [destination,setDestination]=useState("original");
  const [conflictingRelation,setConflictingRelation]=useState<string|null>(null);
  const [locationData,setLocationData]=useState<{
    key:string; origin:RestoreOrigin|null; locations:RestoreLocation[]|null; failure:string;
  }|null>(null);
  const [locationAttempt,setLocationAttempt]=useState(0);
  const locationKey=JSON.stringify([token,selected?.id,selected?.revision,locationAttempt]);
  const currentLocations=locationData?.key===locationKey?locationData:null;
  const origin=currentLocations?.origin??null;
  const locations=currentLocations?.locations??null;
  const locationsFailure=currentLocations?.failure??"";
  useEffect(()=>{
    let active=true;
    setLoading(true);
    void trashPage(token).then(result=>{
      if(active){setRows(result.items);setCursor(result.next_cursor);}
    }).catch(error=>{if(active)setFailure(errorText(error));})
      .finally(()=>{if(active)setLoading(false);});
    return()=>{active=false;};
  },[token,version]);
  useEffect(()=>{
    if (!selected) return;
    let active=true;
    void (async()=>{
      const source=await restoreOrigin(token,selected);
      if(!active)return;
      setLocationData({key:locationKey,origin:source,locations:null,failure:""});
      const choices=source.ownerUnavailable?[]:await restoreLocations(token,selected);
      if(active)setLocationData({key:locationKey,origin:source,locations:choices,failure:""});
    })().catch(error=>{
      if(active)setLocationData(current=>({key:locationKey,
        origin:current?.key===locationKey?current.origin:null,locations:null,failure:errorText(error)}));
    });
    return ()=>{active=false;};
  },[token,selected,locationKey]);

  async function more(){
    if(!cursor||loading||busy)return;
    setBusy(true);
    setFailure("");
    try{
      const result=await trashPage(token,cursor);
      setRows(previous=>{
        const seen=new Set(previous.map(item=>item.id));
        return [...previous,...result.items.filter(item=>!seen.has(item.id))];
      });
      setCursor(result.next_cursor);
    }catch(error){
      if(errorCode(error)==="PLAN_STALE"){
        setSelected(null);
        setRows([]);
        setCursor(null);
        setVersion(index=>index+1);
        setNotice("回收站已有变化，已重置分页。");
      }else setFailure(errorText(error));
    }finally{setBusy(false);}
  }
  const destinationBlocked=!origin||Boolean(origin.ownerUnavailable)||(destination==="original"
    ? Boolean(origin.issue)
    : destination!=="root"&&destination!==UNCLASSIFIED_PARENT&&!locations?.some(location=>location.id===destination));
  async function restore(){
    if(!selected||busy||destinationBlocked)return;
    setBusy(true);setFailure("");
    try{
      const target=destination==="original"?{}:destination==="root"?{to_root:true}
        :destination===UNCLASSIFIED_PARENT?{unclassified:true}:{parent_id:destination};
      const mutation={action:"restore",id:selected.id,expect_revision:selected.revision,descendants:true,...target,
        ...(conflictingRelation ? {keep_in_trash_relation_id:conflictingRelation} : {})};
      const result=await request<BatchResult<Item[]>>(token,"batch apply",{
        operations:[mutation],
      });
      const restored=new Set((result.data.results[0]??[]).map(item=>item.id));
      setRows(current=>current.filter(item=>!restored.has(item.id)));
      setSelected(null);setDestination("original");setConflictingRelation(null);
      setVersion(index=>index+1);
      setNotice(conflictingRelation ? "已恢复选题。与新主方向重复的交叉关联仍在回收站。" : "已恢复所选项目");
      onChanged();
    }catch(error){
      setFailure(errorText(error));
      setConflictingRelation(null);
      if (errorCode(error) === "RESTORE_DIRECTION_CONFLICT" && error && typeof error === "object" &&
        "details" in error && error.details && typeof error.details === "object" &&
        "relation_id" in error.details && typeof error.details.relation_id === "string") {
        setConflictingRelation(error.details.relation_id);
      }
      if(errorCode(error)==="REVISION_CONFLICT"){setSelected(null);setVersion(index=>index+1);}
      if(errorCode(error)==="INVALID_PARENT")setLocationAttempt(index=>index+1);
    }finally{setBusy(false);}
  }
  async function reviewPurge() {
    if (!selected?.delete_batch_id) return;
    setBusy(true);
    setFailure("");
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
  const purgeRoots=purge?.preview.items.filter(item=>item.is_root)??[];
  const choices=useMemo(() => locations?.filter(location=>location.id!==selected?.scope_id)??[], [locations, selected?.scope_id]);
  const canRestoreUnclassified=!!selected&&(selected.kind==="category"||selected.kind==="topic")&&!isUnclassifiedRoot(selected);
  return <Modal title="工作区回收站" wide onClose={()=>{if (!busy) onClose();}}>
    {notice&&<p role="status">{notice}</p>}
    {loading&&<p role="status">正在读取回收站</p>}
    {!loading&&<div className="task-list">{rows.map(item=><button type="button" key={item.id}
      className={"recent-row"+(selected?.id===item.id?" selected":"")} disabled={busy||!!purge}
      onClick={()=>{setSelected(item);setDestination("original");setConflictingRelation(null);setFailure("");setNotice("");}}>
      <Trash2 size={16}/><span><strong>{label(item)}</strong><small>{itemType(item)} · {item.deleted_at?new Date(item.deleted_at).toLocaleString():""}</small></span>
    </button>)}</div>}
    {!loading&&!rows.length&&!failure&&<Empty icon={Trash2} title="回收站为空"/>}
    {!loading&&cursor&&<Button disabled={busy||!!purge} onClick={()=>void more()}>加载更多</Button>}
    {selected&&!purge&&<>
      {origin&&<p className="muted">原位置 {origin.path}{origin.archived?"（已归档）":""}</p>}
      {origin?.issue&&<p className="quiet-note">{origin.issue}{hasRestoreLocation(selected)&&!origin.ownerUnavailable&&" 请选择其他恢复位置。"}</p>}
      {hasRestoreLocation(selected)&&<LocationPicker key={selected.id} name="恢复位置" choices={choices} value={destination}
        disabled={busy||!origin||origin.ownerUnavailable} onChange={id=>{setDestination(id);setConflictingRelation(null);setFailure("");}}>
        <option value="original" disabled={Boolean(origin?.issue)}>原位置{origin?.issue?"（不可用）":""}</option>
        {selected.kind==="category"&&<option value="root">工作区根目录</option>}
        {selected.kind==="attachment_folder"&&locations&&<option value="root">所属对象的附件根目录</option>}
        {canRestoreUnclassified&&<option value={UNCLASSIFIED_PARENT}>{selected.kind==="topic"?"未分类 / 待归类选题":"未分类"}</option>}
      </LocationPicker>}
      {locationsFailure && <div className="inline-actions">
        <span role="alert" className="form-error">{locationsFailure}</span>
        <Button disabled={busy} onClick={()=>setLocationAttempt(value=>value+1)}>重试读取恢复位置</Button>
      </div>}
      {!locations && !locationsFailure && <p role="status" className="muted">正在核对恢复位置</p>}
    </>}
    {purge&&<section aria-label="永久清理预览">
      <h3>清理此批次的 {purge.preview.items.length} 个对象</h3>
      <ul className="task-list" aria-label="本批清理的上层对象">
        {purgeRoots.map(item=><li key={item.id}>{item.title || item.id}{item.parent && ` · 原位置 ${item.parent}`}</li>)}
      </ul>
      <p className="muted">删除批次 {purge.preview.batch_id}
        {purge.preview.items[0]?.deleted_at && <> · {new Date(purge.preview.items[0].deleted_at).toLocaleString()}</>}
      </p>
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
          disabled={busy||purge.preview.blockers.length>0||confirmation!=="永久清理"}>确认清理此批次</Button>
      </> : <>
        <Button onClick={onClose} disabled={busy}>关闭</Button>
        <Button onClick={()=>void reviewPurge()} disabled={!selected?.delete_batch_id||busy}>永久清理此批次</Button>
        <Button icon={RotateCcw} variant="primary" onClick={()=>void restore()}
          disabled={!selected||busy||destinationBlocked}>
          {selected && conflictingRelation ? "关联留在回收站，恢复选题" : "恢复"}</Button>
      </>}
    </div>
  </Modal>;
}

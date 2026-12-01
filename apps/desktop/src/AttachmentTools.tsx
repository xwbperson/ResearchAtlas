import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { FileUp, FolderPlus, Save, Trash2 } from "lucide-react";
import { acceptAttachmentDrop, chooseAttachmentVersion, errorCode, errorText, field, label, request, revealAttachment, saveAttachmentLinks, setAttachmentDropTarget, words, type BatchResult, type Item } from "./api";
import { Button, Modal } from "./components";
import { ancestorIds } from "./TreeOperations";

type FolderDisposition = "move_to_parent" | "unlink";
type FolderDeleteMutation = {
  action:"delete"; id:string; expect_revision:number; attachment_disposition:FolderDisposition;
};

type UsageOwner = {id:string;path:string[];archived:boolean;in_trash:boolean};
type AttachmentUsagePreview = {
  workspace_revision:number;
  attachment_usage_token:string;
  attachment_usage:{
    attachment_revision:number;
    structured:{id:string;owner:UsageOwner;name:string;in_trash:boolean}[];
    markdown:{owner:UsageOwner;path:string;draft:boolean;lines:number[]}[];
    warnings:{path:string;line:number|null;message:string}[];
  };
};

type ReclaimPreview = {
  plan:{workspace_id:string;workspace_revision:number;files:{sha256:string;path:string;size_bytes:number;revision:number}[]};
  reclaimable_bytes:number;
  retained_assets:number;
  issues:{sha256:string;path:string;message:string}[];
};

export function AttachmentReclaimDialog({token,onClose,onChanged}: {
  token:string;onClose:()=>void;onChanged:()=>void;
}) {
  const [preview,setPreview]=useState<ReclaimPreview|null>(null);
  const [selection,setSelection]=useState<string[]>([]);
  const [confirmation,setConfirmation]=useState("");
  const [refresh,setRefresh]=useState(0);
  const [operationId,setOperationId]=useState(()=>crypto.randomUUID());
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const [notice,setNotice]=useState("");
  useEffect(()=>{
    let active=true;
    setPreview(null);setFailure("");setConfirmation("");setNotice("");setSelection([]);
    setOperationId(crypto.randomUUID());
    void request<ReclaimPreview>(token,"attachment reclaim-preview")
      .then(result=>{if(active)setPreview(result);}).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[refresh,token]);

  const chosen=new Set(selection);
  const files=preview?.plan.files??[];
  const bytes=files.reduce((total,file)=>total+(chosen.has(file.sha256)?file.size_bytes:0),0);
  function select(next:string[]){setSelection(next);setOperationId(crypto.randomUUID());}
  const close=()=>{if(!busy)onClose();};
  async function reclaim(){
    if(!preview||!selection.length||confirmation!=="释放空间"||busy)return;
    setBusy(true);setFailure("");
    try{
      const result=await request<{data:{reclaimed_files:number;reclaimed_bytes:number}}>(token,"attachment reclaim-apply",{
        plan:preview.plan,selected:selection,confirmation,operation_id:operationId,
      });
      setNotice(`已清理 ${result.data.reclaimed_files} 个文件，释放 ${result.data.reclaimed_bytes.toLocaleString()} 字节。`);
      setPreview(null);setSelection([]);setConfirmation("");onChanged();
    }catch(error){
      if(["PLAN_STALE","FILE_CHANGED","BODY_CONFLICT"].includes(errorCode(error)))setPreview(null);
      setFailure(errorText(error));
    }finally{setBusy(false);}
  }

  return <Modal title="清理未引用的附件文件" wide onClose={close}>
    {preview&&<>
      <p role="status">{files.length?`可清理 ${files.length} 个文件，合计 ${preview.reclaimable_bytes.toLocaleString()} 字节。`:"没有可清理的文件。"}
        {preview.retained_assets>0&&` ${preview.retained_assets} 个文件仍有记录或历史依赖。`}</p>
      {files.length>0&&<>
        <div className="page-actions"><Button disabled={busy} onClick={()=>select(files.map(file=>file.sha256))}>全选</Button>
          <Button disabled={busy||!selection.length} onClick={()=>select([])}>清除选择</Button></div>
        <ul className="task-list">{files.map(file=><li key={file.sha256}>
          <label className="check-field"><input type="checkbox" checked={chosen.has(file.sha256)} disabled={busy}
            onChange={event=>select(event.target.checked?[...selection,file.sha256]:selection.filter(hash=>hash!==file.sha256))}/>
            <span title={file.path}>SHA-256 {file.sha256.slice(0,16)}… · {file.size_bytes.toLocaleString()} 字节</span>
          </label>
        </li>)}</ul>
        <p>已选 {selection.length} 个文件，共 {bytes.toLocaleString()} 字节。清理需要暂存等量的恢复副本。</p>
        <label>输入“释放空间”确认<input value={confirmation} onChange={event=>setConfirmation(event.target.value)} disabled={busy}/></label>
      </>}
      {preview.issues.length>0&&<details>
        <summary>{preview.issues.length} 个文件需先诊断</summary>
        <ul className="task-list">{preview.issues.map(issue=><li key={issue.sha256}>{issue.path} · {issue.message}</li>)}</ul>
      </details>}
    </>}
    {!preview&&!notice&&!failure&&<p className="muted" role="status">正在检查依赖并核对文件散列</p>}
    {notice&&<p role="status">{notice}</p>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={close} disabled={busy}>关闭</Button>
      {(!preview&&(notice||failure)||preview&&files.length===0)&&<Button onClick={()=>setRefresh(value=>value+1)}>重新扫描</Button>}
      {files.length>0&&<Button icon={Trash2} variant="danger" onClick={()=>void reclaim()}
        disabled={busy||!selection.length||confirmation!=="释放空间"}>确认释放空间</Button>}
    </div>
  </Modal>;
}

function usageLabel(owner:UsageOwner){
  return owner.path.join(" / ")+(owner.in_trash?"（在回收站）":owner.archived?"（已归档）":"");
}

function AttachmentUses({usage}: {usage:AttachmentUsagePreview["attachment_usage"]}) {
  const markdownCount=usage.markdown.reduce((count,row)=>count+row.lines.length,0);
  return <>
    <p role="status">{usage.structured.length+markdownCount} 处引用，含 {usage.structured.length} 处结构化关联和 {markdownCount} 处 Markdown 引用。</p>
    {usage.structured.length>0&&<details open>
      <summary>结构化关联</summary>
      <ul className="task-list">{usage.structured.map(row=><li key={row.id}>
        {usageLabel(row.owner)} · {row.name}{row.in_trash&&"（关联在回收站）"}
      </li>)}</ul>
    </details>}
    {usage.markdown.length>0&&<details open>
      <summary>Markdown 引用</summary>
      <ul className="task-list">{usage.markdown.map(row=><li key={row.path}>
        {usageLabel(row.owner)} · {row.draft?"草稿":"正文"} · 第 {row.lines.join("、")} 行
      </li>)}</ul>
    </details>}
    {usage.warnings.length>0&&<details>
      <summary>有 {usage.warnings.length} 处无法确认，请核对</summary>
      <ul className="task-list">{usage.warnings.map((warning,index)=><li key={index}>
        {warning.path}{warning.line&&` · 第 ${warning.line} 行`} · {warning.message}
      </li>)}</ul>
    </details>}
  </>;
}

type VersionContent={name:string;size_bytes:number;sha256:string};
type AttachmentVersionPreview={
  plan:{incoming:VersionContent};current:Omit<VersionContent,"name">;current_name:string|null;
  attachment_usage:AttachmentUsagePreview["attachment_usage"];
};

export function AttachmentVersionDialog({token,item,onClose,onSaved}: {
  token:string;item:Item;onClose:()=>void;onSaved:(item:Item)=>void;
}) {
  const [selection,setSelection]=useState<{ticket:string;preview:AttachmentVersionPreview;operationId:string}|null>(null);
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const close=()=>{if(!busy)onClose();};
  async function choose(){
    setBusy(true);setFailure("");
    try{
      const source=await chooseAttachmentVersion(token);
      if(!source)return;
      setSelection(null);
      const preview=await request<AttachmentVersionPreview>(token,"attachment version-preview",{id:item.id,ticket:source.ticket});
      setSelection({ticket:source.ticket,preview,operationId:crypto.randomUUID()});
    }catch(error){setFailure(errorText(error));}
    finally{setBusy(false);}
  }
  async function apply(){
    if(!selection||busy)return;
    setBusy(true);setFailure("");
    try{
      const result=await request<{data:{record:Item}}>(token,"attachment version-apply",{
        ticket:selection.ticket,plan:selection.preview.plan,operation_id:selection.operationId,confirmed:true,
      });
      onSaved(result.data.record);
    }catch(error){
      if(["PLAN_STALE","ASSET_HASH_MISMATCH","FILE_CHANGED","BODY_CONFLICT","FILE_MISSING","ASSET_UNAVAILABLE","ASSET_FAULT"]
        .includes(errorCode(error)))setSelection(null);
      setFailure(errorText(error));
    }finally{setBusy(false);}
  }
  const preview=selection?.preview;
  return <Modal title={"导入新版本 · "+label(item)} wide onClose={close}>
    <p className="muted">现有关联及正文引用将使用新内容。旧内容可通过版本历史恢复。</p>
    {preview&&<>
      <div className="form-columns">
        {[{title:"当前文件",name:preview.current_name??label(item),...preview.current},
          {title:"新版本文件",...preview.plan.incoming}].map(file=><div key={file.title}>
          <h3>{file.title}</h3><dl className="attachment-metadata">
            <div><dt>文件名</dt><dd>{file.name}</dd></div>
            <div><dt>大小</dt><dd>{file.size_bytes.toLocaleString()} 字节</dd></div>
            <div><dt>SHA-256</dt><dd>{file.sha256}</dd></div>
          </dl>
        </div>)}
      </div>
      <AttachmentUses usage={preview.attachment_usage}/>
    </>}
    {busy&&!preview&&<p className="muted" role="status">正在选择文件或扫描引用</p>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={close} disabled={busy}>关闭</Button>
      <Button icon={FileUp} onClick={()=>void choose()} disabled={busy}>{preview?"重新选择文件":"选择新版本文件"}</Button>
      {preview&&<Button variant="primary" onClick={()=>void apply()} disabled={busy}>确认导入新版本</Button>}
    </div>
  </Modal>;
}

export function AttachmentUsageDialog({token,item,onClose,onDeleted}: {
  token:string;item:Item;onClose:()=>void;onDeleted:()=>void;
}) {
  const [plan,setPlan]=useState<{preview:AttachmentUsagePreview;operationId:string}|null>(null);
  const [refresh,setRefresh]=useState(0);
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  useEffect(()=>{
    let active=true;
    setPlan(null);setFailure("");
    void request<AttachmentUsagePreview>(token,"attachment references",{id:item.id})
      .then(preview=>{if(active)setPlan({preview,operationId:crypto.randomUUID()});})
      .catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[item.id,refresh,token]);

  async function remove(){
    if(!plan||busy)return;
    setBusy(true);setFailure("");
    try{
      await request(token,"batch apply",{
        operation_id:plan.operationId,expect_workspace_revision:plan.preview.workspace_revision,
        operations:[{action:"delete",id:item.id,expect_revision:plan.preview.attachment_usage.attachment_revision,
          attachment_usage_token:plan.preview.attachment_usage_token,confirmed:true}],
      });
      onDeleted();
    }catch(error){
      if(["PLAN_STALE","FILE_CHANGED","BODY_CONFLICT","REVISION_CONFLICT"].includes(errorCode(error)))setPlan(null);
      setFailure(errorText(error));
    }finally{setBusy(false);}
  }

  const usage=plan?.preview.attachment_usage;
  const close=()=>{if(!busy)onClose();};
  return <Modal title={"附件引用 · "+label(item)} wide onClose={close}>
    {usage?<>
      <AttachmentUses usage={usage}/>
      <p className="muted">移到回收站后，这个附件将暂时无法访问。文件字节保留在工作区，恢复后可通过现有引用继续访问。</p>
    </>:!failure&&<p className="muted" role="status">正在扫描关联、正文和草稿</p>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={close} disabled={busy}>关闭</Button>
      {!usage&&failure&&<Button onClick={()=>setRefresh(value=>value+1)}>重新扫描</Button>}
      {usage&&<Button icon={Trash2} variant="danger" onClick={()=>void remove()} disabled={busy}>确认移到回收站</Button>}
    </div>
  </Modal>;
}

export function useAttachmentDropTarget(token:string, owner:string|null, folder:string|null,
  enabled:boolean, onError:(error:unknown)=>void, onAdded?:(count:number)=>void) {
  const [registration]=useState(()=>crypto.randomUUID());
  const area=useRef<HTMLElement>(null);
  useEffect(()=>{
    if(!enabled)return;
    return()=>{void setAttachmentDropTarget(token,registration,null,null,true).catch(()=>{});};
  },[enabled,registration,token]);
  useEffect(()=>{
    if(!enabled)return;
    let active=true;
    void setAttachmentDropTarget(token,registration,owner,folder).catch(error=>{if(active)onError(error);});
    return()=>{active=false;};
  },[enabled,folder,onError,owner,registration,token]);
  useEffect(()=>{
    if(!enabled||!owner)return;
    let active=true;
    let stop:(()=>void)|undefined;
    void listen<{
      token:string; registration:string; ticket:string; owner:string; folder:string|null; x:number; y:number;
    }>("researchatlas-attachment-drop", ({payload})=>{
      const panel=area.current;
      if(!active||!panel?.isConnected||payload.token!==token||payload.registration!==registration
        ||payload.owner!==panel.dataset.dropOwner||(payload.folder??"")!==panel.dataset.dropFolder) return;
      const hit=document.elementFromPoint(payload.x/window.devicePixelRatio,payload.y/window.devicePixelRatio);
      if(!hit||!panel.contains(hit)||hit.closest("dialog")!==panel.closest("dialog"))return;
      void acceptAttachmentDrop(token,registration,payload.ticket).catch(error=>{if(active)onError(error);});
    }).then(unlisten=>{if(active)stop=unlisten;else unlisten();})
      .catch(error=>{if(active)onError(error);});
    return()=>{active=false;stop?.();};
  },[enabled,onError,owner,registration,token]);
  useEffect(()=>{
    if(!enabled||!owner||!onAdded)return;
    let active=true;
    let stop:(()=>void)|undefined;
    void listen<{token:string;owner:string;count?:number;error?:unknown}>("researchatlas-attachments",({payload})=>{
      if(!active||payload.token!==token||payload.owner!==owner)return;
      if(payload.error)onError(payload.error);
      else onAdded(payload.count??0);
    }).then(unlisten=>{if(active)stop=unlisten;else unlisten();})
      .catch(error=>{if(active)onError(error);});
    return()=>{active=false;stop?.();};
  },[enabled,onAdded,onError,owner,token]);
  return area;
}

export function AttachmentRecordForm({token,item,onClose,onSaved}: {
  token:string;item:Item;onClose:()=>void;onSaved:(item:Item)=>void;
}) {
  const original={name:label(item),description:field(item,"description"),source:field(item,"source_note"),tags:words(item,"tags").join("\n")};
  const [name,setName]=useState(original.name);
  const [description,setDescription]=useState(original.description);
  const [source,setSource]=useState(original.source);
  const [tags,setTags]=useState(original.tags);
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const nameChanged=name!==original.name;
  const changed=nameChanged||description!==original.description||source!==original.source||tags!==original.tags;

  async function save(){
    if(!name.trim()||!changed||busy)return;
    setBusy(true);setFailure("");
    try{
      const receipt=await request<BatchResult>(token,"batch apply",{operations:[{
        action:"update",id:item.id,expect_revision:item.revision,fields:{
          ...(nameChanged?{display_name:name.trim()}:{}),
          ...(description!==original.description?{description:description.trim()||null}:{}),
          ...(source!==original.source?{source_note:source.trim()||null}:{}),
          ...(tags!==original.tags?{tags:[...new Set(tags.split(/\r?\n/).map(tag=>tag.trim()).filter(Boolean))]}:{}),
        },
      }]});
      const [saved]=receipt.data.results;
      if(!saved)throw new Error("未收到已保存的附件资料");
      onSaved(saved);
    }catch(error){setFailure(errorText(error));}
    finally{setBusy(false);}
  }

  const close=()=>{if(!busy)onClose();};
  return <Modal title="编辑附件资料" onClose={close}>
    <p className="muted">这些资料会显示在引用此附件的所有位置。</p>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      <label>附件通用名称<input required value={name} onChange={event=>setName(event.target.value)} disabled={busy}/></label>
      <label>附件说明<textarea rows={3} value={description} onChange={event=>setDescription(event.target.value)} disabled={busy}/></label>
      <label>来源说明<textarea rows={2} value={source} onChange={event=>setSource(event.target.value)} disabled={busy}/></label>
      <label>标签（每行一个）<textarea rows={3} value={tags} onChange={event=>setTags(event.target.value)} disabled={busy}/></label>
      {failure&&<p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={close} disabled={busy}>取消</Button>
        <Button icon={Save} type="submit" variant="primary" disabled={busy||!name.trim()||!changed}>保存附件资料</Button>
      </div>
    </form>
  </Modal>;
}

export function AttachmentLocationDialog({token,id,onClose}: {token:string;id:string;onClose:()=>void}) {
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const close=()=>{if(!busy)onClose();};
  async function open(){
    setBusy(true);setFailure("");
    try{await revealAttachment(token,id);onClose();}
    catch(error){setFailure(errorText(error));}
    finally{setBusy(false);}
  }
  return <Modal title="打开存储位置" onClose={close}>
    <p>这是工作区管理的附件原件。请仅查看或复制。需要修改文件内容时，请先另存，编辑完成后再导入新文件。</p>
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={close} disabled={busy}>取消</Button>
      <Button variant="primary" onClick={()=>void open()} disabled={busy}>在资源管理器中显示</Button>
    </div>
  </Modal>;
}

export function AttachmentFolderSelect({folders, value, onChange, disabled, labelText, exclude}: {
  folders:Item[]; value:string; onChange:(value:string)=>void; disabled?:boolean;
  labelText:string; exclude?:string;
}) {
  const known = new Map(folders.map(folder=>[folder.id,folder]));
  const choices = folders.flatMap(folder=>{
    const ancestors=ancestorIds(folder.id,known);
    if (exclude && (folder.id===exclude || ancestors.includes(exclude))) return [];
    const path=ancestors.reverse().map(id=>known.get(id)).filter((item):item is Item=>!!item);
    return [{id:folder.id,title:[...path,folder].map(label).join(" / ")}];
  }).sort((left,right)=>left.title.localeCompare(right.title,"zh-CN"));
  return <label>{labelText}<select value={value} onChange={event=>onChange(event.target.value)} disabled={disabled}>
    <option value="">附件根目录</option>
    {choices.map(folder=><option key={folder.id} value={folder.id}>{folder.title}</option>)}
  </select></label>;
}

export function AttachmentFolderDialog({token,owner,folders,folder,currentFolder,onClose,onSaved}: {
  token:string;owner:Item;folders:Item[];folder:Item|null;currentFolder:string;
  onClose:()=>void;onSaved:(message:string)=>void;
}) {
  const [mode,setMode]=useState<"rename"|"move"|"delete">("rename");
  const [title,setTitle]=useState(folder ? label(folder) : "");
  const originalParent=folder ? field(folder,"parent_folder_id") : currentFolder;
  const [parent,setParent]=useState(originalParent);
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const [disposition,setDisposition]=useState<FolderDisposition>("move_to_parent");
  const moving=!!folder&&mode==="move";
  const deleting=!!folder&&mode==="delete";

  function chooseMode(next:typeof mode) {
    setMode(next);setFailure("");
  }

  async function deleteFolder() {
    if (!folder||busy) return;
    setBusy(true);setFailure("");
    const mutation:FolderDeleteMutation={
      action:"delete",id:folder.id,expect_revision:folder.revision,attachment_disposition:disposition,
    };
    try {
      const checked=await request<{workspace_revision:number}>(token,"batch preview",{operations:[mutation]});
      await request(token,"batch apply",{
        expect_workspace_revision:checked.workspace_revision,
        operations:[{...mutation,confirmed:true}],
      });
      onSaved("已将文件夹移到回收站");
    } catch(error) {setFailure(errorText(error));}
    finally {setBusy(false);}
  }

  async function save() {
    if ((!moving && !title.trim()) || (moving && parent===originalParent)) return;
    setBusy(true);setFailure("");
    try {
      const mutation=folder ? (moving
        ? {action:"move",id:folder.id,expect_revision:folder.revision,parent_id:parent||null}
        : {action:"update",id:folder.id,expect_revision:folder.revision,fields:{title:title.trim()}})
        : {action:"create",kind:"attachment_folder",fields:{
          title:title.trim(),owner_id:owner.id,owner_type:owner.kind,parent_folder_id:parent||null,
        }};
      await request(token,"batch apply",{operations:[mutation]});
      onSaved(folder ? (moving?"已移动文件夹":"已重命名文件夹") : "已新建文件夹");
    } catch(error) {setFailure(errorText(error));}
    finally {setBusy(false);}
  }

  return <Modal title={folder ? "管理文件夹 · "+label(folder) : "新建附件文件夹"} onClose={()=>{if(!busy)onClose();}}>
    {folder&&<div className="segmented" aria-label="文件夹操作">
      <button type="button" aria-pressed={mode==="rename"} disabled={busy}
        onClick={()=>chooseMode("rename")}>重命名</button>
      <button type="button" aria-pressed={mode==="move"} disabled={busy}
        onClick={()=>chooseMode("move")}>移动</button>
      <button type="button" aria-pressed={mode==="delete"} disabled={busy}
        onClick={()=>chooseMode("delete")}>移到回收站</button>
    </div>}
    {!moving&&!deleting&&<label>文件夹名称<input value={title} disabled={busy} onChange={event=>setTitle(event.target.value)}/></label>}
    {(!folder||moving)&&<AttachmentFolderSelect folders={folders} value={parent} onChange={setParent}
      disabled={busy} labelText="上级文件夹" exclude={folder?.id}/>}
    {deleting&&<>
      <p>所选文件夹及其子文件夹会进入回收站，附件原件仍保留。</p>
      <label>文件夹内的附件<select value={disposition} disabled={busy} onChange={event=>{
        setDisposition(event.target.value==="unlink"?"unlink":"move_to_parent");
        setFailure("");
      }}>
        <option value="move_to_parent">移到上级文件夹</option>
        <option value="unlink">解除本处关联</option>
      </select></label>
    </>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={busy}>取消</Button>
      {deleting?<Button icon={Trash2} variant="danger" disabled={busy} onClick={()=>void deleteFolder()}>
        移到回收站
      </Button>:<Button icon={folder?Save:FolderPlus} variant="primary" onClick={()=>void save()}
        disabled={busy||(moving ? parent===originalParent : !title.trim())}>
        {folder?(moving?"确认移动":"保存名称"):"创建文件夹"}
      </Button>}
    </div>
  </Modal>;
}

export function AttachmentDirectoryExportDialog({token,owner,links,onClose,onSaved}: {
  token:string;owner:string;links:string[];onClose:()=>void;onSaved:(message:string)=>void;
}) {
  const [name,setName]=useState("科研附件");
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");

  async function save() {
    setBusy(true);setFailure("");
    try {
      const result=await saveAttachmentLinks(token,owner,links,name.trim());
      if (result) onSaved(`已另存 ${result.records} 个附件到 ${result.path}`);
    } catch(error) {setFailure(errorText(error));}
    finally {setBusy(false);}
  }

  return <Modal title="批量另存附件" onClose={()=>{if(!busy)onClose();}}>
    <p>已选 {links.length} 个附件，将写入新目录。</p>
    <label>新目录名称<input value={name} disabled={busy} onChange={event=>setName(event.target.value)}/></label>
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={busy}>取消</Button>
      <Button variant="primary" onClick={()=>void save()} disabled={busy||!name.trim()}>选择位置并另存</Button>
    </div>
  </Modal>;
}

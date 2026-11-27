import { useState } from "react";
import { FolderPlus, Save, Trash2 } from "lucide-react";
import { errorText, field, label, request, saveAttachmentLinks, type Item } from "./api";
import { Button, Modal } from "./components";
import { ancestorIds } from "./TreeOperations";

type FolderDisposition = "move_to_parent" | "unlink";
type FolderDeleteMutation = {
  action:"delete"; id:string; expect_revision:number; attachment_disposition:FolderDisposition;
};
type FolderDeletePreview = {
  folder_count:number;
  destination:{id:string;title:string}|null;
  attachments:{link_id:string;title:string;attachment_in_trash:boolean}[];
};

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
  const [deletePlan,setDeletePlan]=useState<{
    revision:number; operationId:string; mutation:FolderDeleteMutation; summary:FolderDeletePreview;
  }|null>(null);
  const moving=!!folder&&mode==="move";
  const deleting=!!folder&&mode==="delete";

  function chooseMode(next:typeof mode) {
    setMode(next);setDeletePlan(null);setFailure("");
  }

  async function reviewDelete() {
    if (!folder) return;
    setBusy(true);setFailure("");
    const mutation:FolderDeleteMutation={
      action:"delete",id:folder.id,expect_revision:folder.revision,attachment_disposition:disposition,
    };
    try {
      const preview=await request<{workspace_revision:number;results:FolderDeletePreview[]}>(
        token,"batch preview",{operations:[mutation]},
      );
      const [summary]=preview.results;
      if (!summary) throw new Error("未收到文件夹删除预览");
      setDeletePlan({revision:preview.workspace_revision,operationId:crypto.randomUUID(),mutation,summary});
    } catch(error) {setFailure(errorText(error));}
    finally {setBusy(false);}
  }

  async function confirmDelete() {
    if (!deletePlan) return;
    setBusy(true);setFailure("");
    try {
      await request(token,"batch apply",{
        operation_id:deletePlan.operationId,expect_workspace_revision:deletePlan.revision,
        operations:[{...deletePlan.mutation,confirmed:true}],
      });
      onSaved("已将文件夹移到回收站");
    } catch(error) {setDeletePlan(null);setFailure(errorText(error));}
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
        setDeletePlan(null);setFailure("");
      }}>
        <option value="move_to_parent">移到上级文件夹</option>
        <option value="unlink">解除本处关联</option>
      </select></label>
      {deletePlan&&<div className="task-list" role="status">
        <p>{deletePlan.summary.folder_count} 个文件夹将进入回收站。
          {disposition==="move_to_parent"
            ?` ${deletePlan.summary.attachments.length} 个附件将移到「${deletePlan.summary.destination?.title??"附件根目录"}」。`
            :` 将解除 ${deletePlan.summary.attachments.length} 处附件关联。`}</p>
        {deletePlan.summary.attachments.length>0&&<details>
          <summary>查看受影响的附件</summary>
          <ul>{deletePlan.summary.attachments.map(attachment=><li key={attachment.link_id}>
            {attachment.title}{attachment.attachment_in_trash&&"（附件已在回收站）"}
          </li>)}</ul>
        </details>}
      </div>}
    </>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={busy}>取消</Button>
      {deleting?<Button icon={Trash2} variant="primary" disabled={busy}
        onClick={()=>void (deletePlan?confirmDelete():reviewDelete())}>
        {deletePlan?"确认移到回收站":"预览删除"}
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

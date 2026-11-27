import { useState } from "react";
import { FolderPlus, Save } from "lucide-react";
import { errorText, field, label, request, saveAttachmentLinks, type Item } from "./api";
import { Button, Modal } from "./components";
import { ancestorIds } from "./TreeOperations";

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
  const [mode,setMode]=useState<"rename"|"move">("rename");
  const [title,setTitle]=useState(folder ? label(folder) : "");
  const originalParent=folder ? field(folder,"parent_folder_id") : currentFolder;
  const [parent,setParent]=useState(originalParent);
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const moving=!!folder&&mode==="move";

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
        onClick={()=>{setMode("rename");setFailure("");}}>重命名</button>
      <button type="button" aria-pressed={mode==="move"} disabled={busy}
        onClick={()=>{setMode("move");setFailure("");}}>移动</button>
    </div>}
    {!moving&&<label>文件夹名称<input value={title} disabled={busy} onChange={event=>setTitle(event.target.value)}/></label>}
    {(!folder||moving)&&<AttachmentFolderSelect folders={folders} value={parent} onChange={setParent}
      disabled={busy} labelText="上级文件夹" exclude={folder?.id}/>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={busy}>取消</Button>
      <Button icon={folder?Save:FolderPlus} variant="primary" onClick={()=>void save()}
        disabled={busy||(moving ? parent===originalParent : !title.trim())}>
        {folder?(moving?"确认移动":"保存名称"):"创建文件夹"}
      </Button>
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

import { useState } from "react";
import { ArchiveRestore, FileArchive, FolderOpen } from "lucide-react";
import { chooseRestoreDestination, errorCode, errorText, inspectRestoreBackup, type RestoreDestination, type RestoreSource } from "./api";
import { Button, Modal } from "./components";
import { BackupProgress, useBackupProgress } from "./BackupProgress";

export function RestoreWorkspace({token,onClose,onRestore}: {token:string|null;onClose:()=>void;onRestore:(ticket:string,job:string)=>Promise<void>}) {
  const [source,setSource]=useState<RestoreSource|null>(null);
  const [destination,setDestination]=useState<RestoreDestination|null>(null);
  const [name,setName]=useState("");
  const [busy,setBusy]=useState("");
  const [failure,setFailure]=useState("");
  const [notice,setNotice]=useState("");
  const operation=useBackupProgress(token,"restore");
  const preview=source?.preview;

  async function chooseBackup(){
    if(busy)return;
    setBusy("请选择完整备份");setFailure("");setNotice("");
    try{
      const selected=await operation.run(inspectRestoreBackup);
      if(selected){setSource(selected);setDestination(null);}
    }catch(error){
      if(errorCode(error)==="RESTORE_CANCELLED")setNotice("已取消检查备份。");
      else setFailure(errorText(error));
    }
    finally{setBusy("");}
  }

  async function chooseDestination(){
    if(!source||!name.trim()||busy)return;
    setBusy("正在检查恢复位置");setFailure("");setNotice("");
    try{
      const selected=await chooseRestoreDestination(source.ticket,name.trim());
      if(selected)setDestination(selected);
    }catch(error){setFailure(errorText(error));}
    finally{setBusy("");}
  }

  async function restore(){
    if(!source||!destination||busy)return;
    setBusy("正在准备恢复");setFailure("");setNotice("");
    try{await operation.run(job=>onRestore(source.ticket,job));}
    catch(error){
      if(errorCode(error)==="RESTORE_CANCELLED")setNotice("恢复已取消，未发布工作区。");
      else setFailure(errorText(error));
      if(["PLAN_STALE","INPUT_SELECTION_REQUIRED","SESSION_CHANGED"].includes(errorCode(error))){
        setSource(null);setDestination(null);
      }else if(errorCode(error)==="OUTPUT_EXISTS")setDestination(null);
    }finally{setBusy("");}
  }

  return <Modal title="从完整备份恢复" wide onClose={()=>{if(!busy)onClose();}}>
    <Button icon={FileArchive} onClick={()=>void chooseBackup()} disabled={!!busy}>{source?"更换备份":"选择完整备份"}</Button>
    {source&&preview&&<>
      <p className="quiet-note">{source.path}</p>
      <dl className="metadata-grid">
        <div><dt>工作区名称</dt><dd>{preview.name}</dd></div>
        <div><dt>工作区 ID</dt><dd>{preview.workspace_id}</dd></div>
        <div><dt>备份时间</dt><dd>{new Date(preview.created_at).toLocaleString()}</dd></div>
        <div><dt>数据版本</dt><dd>{preview.workspace_schema_version}</dd></div>
        <div><dt>工作区修订</dt><dd>{preview.workspace_revision}</dd></div>
        <div><dt>文件数与解压体积</dt><dd>{preview.files.toLocaleString()} 份 · {(preview.bytes/1024**2).toLocaleString(undefined,{maximumFractionDigits:2})} MiB</dd></div>
        <div><dt>正文及提示词</dt><dd>{preview.body_files.toLocaleString()} 份</dd></div>
        <div><dt>附件字节</dt><dd>{preview.asset_files.toLocaleString()} 份</dd></div>
        <div><dt>历史正文</dt><dd>{preview.history_files.toLocaleString()} 份</dd></div>
        <div><dt>已落盘草稿</dt><dd>{preview.draft_files.toLocaleString()} 份</dd></div>
      </dl>
      <label>目标目录名称<input value={name} disabled={!!busy} placeholder={preview.name+"-恢复"}
        onChange={event=>{setName(event.target.value);setDestination(null);}}/></label>
      <Button icon={FolderOpen} disabled={!!busy||!name.trim()} onClick={()=>void chooseDestination()}>
        {destination?"更换恢复位置":"选择恢复位置"}</Button>
    </>}
    {destination&&<div className="output-result">
      <strong>{destination.existing_empty?"恢复到现有空目录":"在该位置新建工作区目录"}</strong>
      <p>{destination.path}</p>
      <p className="muted">恢复时会复核文件散列和数据库，保留备份中的工作区 ID。</p>
    </div>}
    {busy&&<BackupProgress operation={operation} fallback={busy}/>}
    {notice&&<p role="status" className="quiet-note">{notice}</p>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={!!busy}>关闭</Button>
      {destination&&<Button icon={ArchiveRestore} variant="primary" onClick={()=>void restore()} disabled={!!busy}>恢复工作区</Button>}
    </div>
  </Modal>;
}

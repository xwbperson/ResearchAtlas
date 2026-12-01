import { useState } from "react";
import { ArchiveRestore, FileArchive, FolderOpen } from "lucide-react";
import { chooseRestoreDestination, errorCode, errorText, inspectRestoreBackup, type RestoreDestination, type RestoreSource } from "./api";
import { Button, Modal, Pagination } from "./components";
import { BackupProgress, useBackupProgress } from "./BackupProgress";

type RestoreIssue = {message: string; path?: string; recordId?: string};
const issuePageSize = 20;

export function RestoreWorkspace({token,onClose,onRestore,onReopen}: {
  token:string|null;onClose:()=>void;onRestore:(ticket:string,job:string,independent:boolean)=>Promise<void>;
  onReopen:(ticket:string)=>Promise<void>;
}) {
  const [source,setSource]=useState<RestoreSource|null>(null);
  const [destination,setDestination]=useState<RestoreDestination|null>(null);
  const [name,setName]=useState("");
  const [independent,setIndependent]=useState(false);
  const [busy,setBusy]=useState("");
  const [failure,setFailure]=useState("");
  const [notice,setNotice]=useState("");
  const [issues,setIssues]=useState<RestoreIssue[]>([]);
  const [issuePage,setIssuePage]=useState(0);
  const [published,setPublished]=useState<{path:string; ticket:string; error:string}|null>(null);
  const operation=useBackupProgress(token,"restore");
  const preview=source?.preview;

  async function chooseBackup(){
    if(busy)return;
    setBusy("请选择完整备份");setFailure("");setNotice("");setIssues([]);
    try{
      const selected=await operation.run(inspectRestoreBackup);
      if(selected){setSource(selected);setDestination(null);setPublished(null);}
    }catch(error){
      if(errorCode(error)==="RESTORE_CANCELLED")setNotice("已取消检查备份。");
      else {setSource(null);setDestination(null);setFailure(errorText(error));}
    }
    finally{setBusy("");}
  }

  async function chooseDestination(){
    if(!source||!name.trim()||busy)return;
    setBusy("正在检查恢复位置");setFailure("");setNotice("");setIssues([]);
    try{
      const selected=await chooseRestoreDestination(source.ticket,name.trim());
      if(selected)setDestination(selected);
    }catch(error){setFailure(errorText(error));}
    finally{setBusy("");}
  }

  async function restore(){
    if(!source||!destination||busy)return;
    setBusy("正在准备恢复");setFailure("");setNotice("");setIssues([]);setIssuePage(0);
    try{await operation.run(job=>onRestore(source.ticket,job,independent));}
    catch(error){
      const code = errorCode(error);
      const details = error && typeof error === "object" && "details" in error && error.details && typeof error.details === "object"
        ? error.details : null;
      if (code === "RESTORE_OPEN_FAILED") {
        setPublished({path:details && "path" in details && typeof details.path === "string" ? details.path : destination.path,
          ticket:source.ticket,
          error:details && "open_error" in details ? errorText(details.open_error) : errorText(error)});
        setSource(null);setDestination(null);
      } else if(code==="RESTORE_CANCELLED")setNotice("恢复已取消，未发布工作区。");
      else setFailure(errorText(error));
      if (code === "BACKUP_INCONSISTENT" && details && "issues" in details && Array.isArray(details.issues)) {
        setIssues(details.issues.flatMap((issue: unknown) => {
          if (!issue || typeof issue !== "object" || !("message" in issue) || typeof issue.message !== "string") return [];
          return [{message:issue.message, path:"path" in issue && typeof issue.path === "string" ? issue.path : undefined,
            recordId:"record_id" in issue && typeof issue.record_id === "string" ? issue.record_id : undefined}];
        }));
      }
      if(["PLAN_STALE","INPUT_SELECTION_REQUIRED","SESSION_CHANGED"].includes(code)){
        setSource(null);setDestination(null);
      }else if(code==="OUTPUT_EXISTS")setDestination(null);
    }finally{setBusy("");}
  }

  async function reopen(){
    if(!published||busy)return;
    setBusy("正在打开已恢复的工作区");
    try{await onReopen(published.ticket);}
    catch(error){setPublished({...published,error:errorText(error)});}
    finally{setBusy("");}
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
      <label className="check-field"><input type="checkbox" checked={independent} disabled={!!busy}
        onChange={event=>setIndependent(event.target.checked)}/>恢复为独立副本</label>
      <p className="muted">{independent ? "独立副本使用新工作区 ID，保留科研数据和历史。原工作区的调研任务及其授权仍归原工作区。"
        : "恢复原工作区会保留工作区 ID 和调研任务。若要与原工作区并行使用，请选择独立副本。"}</p>
      <label>目标目录名称<input value={name} disabled={!!busy} placeholder={preview.name+"-恢复"}
        onChange={event=>{setName(event.target.value);setDestination(null);}}/></label>
      <Button icon={FolderOpen} disabled={!!busy||!name.trim()} onClick={()=>void chooseDestination()}>
        {destination?"更换恢复位置":"选择恢复位置"}</Button>
    </>}
    {destination&&<div className="output-result">
      <strong>{destination.existing_empty?"恢复到现有空目录":"在该位置新建工作区目录"}</strong>
      <p>{destination.path}</p>
    </div>}
    {busy&&<BackupProgress operation={operation} fallback={busy}/>}
    {notice&&<p role="status" className="quiet-note">{notice}</p>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    {issues.length > 0 && <section className="diagnostic-results" aria-label="备份校验问题">
      <h3>校验发现 {issues.length.toLocaleString()} 项问题</h3>
      {issues.slice(issuePage * issuePageSize, (issuePage + 1) * issuePageSize).map((issue, index) =>
        <div className="diagnostic-row" key={index}><div><strong>{issue.message}</strong>
          {(issue.path || issue.recordId) && <small>{issue.path || issue.recordId}</small>}
        </div></div>)}
      <Pagination page={issuePage} pages={Math.ceil(issues.length / issuePageSize)} label="校验问题分页" onChange={setIssuePage}/>
    </section>}
    {published && <div className="output-result" role="status">
      <strong>工作区已恢复到以下目录</strong><p>{published.path}</p>
      <p>自动打开失败。可以重试打开，或从「打开其他工作区」选择该目录。</p>
      <p className="muted">{published.error}</p>
    </div>}
    <div className="modal-actions"><Button onClick={onClose} disabled={!!busy}>关闭</Button>
      {published&&<Button icon={FolderOpen} variant="primary" disabled={!!busy} onClick={()=>void reopen()}>重试打开</Button>}
      {destination&&<Button icon={ArchiveRestore} variant="primary" onClick={()=>void restore()} disabled={!!busy}>
        {independent?"恢复独立副本":"恢复工作区"}</Button>}
    </div>
  </Modal>;
}

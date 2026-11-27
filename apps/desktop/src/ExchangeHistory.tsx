import { useEffect, useState } from "react";
import { Download, FileArchive, History, RotateCcw } from "lucide-react";
import { errorText, listExportHistory, request, type ExportReceipt, type List } from "./api";
import { Button, Empty, Modal } from "./components";
import { OUTCOMES } from "./ImportDialog";
import { Changes, type BatchPreview } from "./RecordManagement";

interface ImportReceipt {
  operation_id: string;
  committed_at: string;
  workspace_revision: number;
  package_id: string;
  package_title: string | null;
  source_name: string | null;
  target_parent_id: string | null;
  mounted_at_root: boolean | null;
  intent: string;
  task_id: string | null;
}

interface ImportDetails {
  items: { record_key: string; kind: string; action: string; differences: string[];
    target: { id: string; version: number | null } | null }[];
  total: number;
  changed: boolean;
  next_offset: number | null;
}

type Receipt = ImportReceipt | ExportReceipt;
type Mode = "imports" | "exports";
const INTENTS: Record<string,string> = {"portable-create":"普通新增","task-return":"调研任务回写",exchange:"快照或更新"};
const FORMATS: Record<string,string> = {zip:"ZIP 数据包",directory:"目录数据包",markdown:"Markdown",
  markdown_objects:"Markdown 目录（按对象）",markdown_sections:"Markdown 目录（按板块）",
  html:"HTML",csv:"CSV",json:"JSON",bibtex:"BibTeX",ris:"RIS",attachments:"附件批量另存"};

function loadPage(token: string, mode: Mode, before: string | null = null): Promise<List<Receipt>> {
  return mode === "imports"
    ? request<List<ImportReceipt>>(token, "history import-list", {before_operation:before})
    : listExportHistory(token, before);
}

export function ExchangeHistory({token,onClose,onChanged}:{token:string;onClose:()=>void;onChanged:()=>void}) {
  const [mode,setMode]=useState<Mode>("imports");
  return <Modal title="数据交换历史" wide onClose={onClose}>
    <div className="segmented" role="group" aria-label="历史类型">
      <button type="button" aria-pressed={mode==="imports"} onClick={()=>setMode("imports")}>导入历史</button>
      <button type="button" aria-pressed={mode==="exports"} onClick={()=>setMode("exports")}>导出历史</button>
    </div>
    <ReceiptPage key={mode+token} token={token} mode={mode} onChanged={onChanged}/>
    <div className="modal-actions"><Button onClick={onClose}>关闭</Button></div>
  </Modal>;
}

function ReceiptPage({token,mode,onChanged}:{token:string;mode:Mode;onChanged:()=>void}) {
  const [page,setPage]=useState<List<Receipt>|null>(null);
  const [selected,setSelected]=useState<ImportReceipt|null>(null);
  const [details,setDetails]=useState<ImportDetails|null>(null);
  const [preview,setPreview]=useState<BatchPreview|null>(null);
  const [operation,setOperation]=useState<string|null>(null);
  const [failure,setFailure]=useState("");
  const [notice,setNotice]=useState("");
  const [attempt,setAttempt]=useState(0);
  const [busy,setBusy]=useState(false);

  useEffect(()=>{
    let active=true;
    void loadPage(token,mode).then(result=>{if(active)setPage(result);})
      .catch(error=>{if(active)setFailure(errorText(error));});
    return ()=>{active=false;};
  },[token,mode,attempt]);

  async function more() {
    if (!page?.next_cursor) return;
    setBusy(true); setFailure("");
    try {
      const result=await loadPage(token,mode,page.next_cursor);
      setPage({items:[...page.items,...result.items],next_cursor:result.next_cursor});
    } catch(error) { setFailure(errorText(error)); }
    finally { setBusy(false); }
  }

  async function detail(row:ImportReceipt, offset=0) {
    setSelected(row); setBusy(true); setFailure("");
    if (offset===0) { setDetails(null); setPreview(null); setOperation(null); setNotice(""); }
    try {
      const result=await request<ImportDetails>(token,"history import-detail",{operation_id:row.operation_id,offset});
      setDetails({...result,items:offset&&details?[...details.items,...result.items]:result.items});
    } catch(error) { setFailure(errorText(error)); }
    finally { setBusy(false); }
  }

  async function undo(confirm:boolean) {
    if (!selected || (confirm && (!preview || !operation))) return;
    setBusy(true); setFailure("");
    try {
      if (confirm && preview && operation) {
        await request(token,"history undo",{operation_id:operation,batch_id:selected.operation_id,
          expect_workspace_revision:preview.workspace_revision,confirmed:true});
        setPreview(null); setOperation(null); setNotice("已撤销此导入批次"); onChanged();
      } else {
        setPreview(await request<BatchPreview>(token,"history preview-undo",{batch_id:selected.operation_id}));
        setOperation(crypto.randomUUID()); setNotice("");
      }
    } catch(error) { setFailure(errorText(error)); }
    finally { setBusy(false); }
  }

  return <>
    {!page && !failure && <p role="status">正在读取交换历史</p>}
    {page?.items.length===0 && <Empty icon={History} title={mode==="imports"?"暂无导入批次":"暂无本机桌面导出记录"}/>}
    <div className="task-list">
      {page?.items.map(row=>"operation_id" in row
        ? <button key={row.operation_id} type="button" disabled={busy}
            className={"recent-row"+(selected?.operation_id===row.operation_id?" selected":"")} onClick={()=>void detail(row)}>
            <FileArchive size={16}/><span><strong>{row.package_title||row.source_name||row.package_id}</strong>
              <small>{new Date(row.committed_at).toLocaleString()} · {INTENTS[row.intent]??row.intent}</small></span>
          </button>
        : <article className="output-result" key={row.id}>
            <strong><Download size={14}/> {FORMATS[row.format]??row.format}</strong>
            <p>{row.path}</p>
            <small>{new Date(row.exported_at).toLocaleString()}{row.records==null?"":` · ${row.records.toLocaleString()} 条`}</small>
            {row.package_id&&<p className="muted">来源包编号 {row.package_id}</p>}
          </article>)}
    </div>
    {page?.next_cursor && <Button onClick={()=>void more()} disabled={busy}>加载更多批次</Button>}
    {selected && <section className="output-result">
      <h3>{selected.package_title||"导入批次详情"}</h3>
      <dl>
        <dt>包编号</dt><dd>{selected.package_id}</dd>
        <dt>批次</dt><dd>{selected.operation_id} · 工作区修订 {selected.workspace_revision}</dd>
        {selected.source_name&&<><dt>来源文件</dt><dd>{selected.source_name}</dd></>}
        {(selected.target_parent_id||selected.mounted_at_root)&&<><dt>导入目标</dt><dd>{selected.target_parent_id||"工作区根目录"}</dd></>}
        {selected.task_id&&<><dt>回写任务</dt><dd>{selected.task_id}</dd></>}
      </dl>
      {details&&<>
        <p>{details.total.toLocaleString()} 条处理结果 · {details.changed?"已更新工作区":"本次无需写入业务变更"}</p>
        <div className="task-list">{details.items.map(row=><div className="diagnostic-row" key={row.record_key}>
          <strong>{row.record_key} · {OUTCOMES[row.action]??row.action}</strong>
          {row.target&&<small>目标 {row.target.id}{row.target.version==null?"":` · 版本 ${row.target.version}`}</small>}
          {row.differences.length>0&&<small>差异 {row.differences.join("、")}</small>}
        </div>)}</div>
        {details.next_offset!==null&&<Button disabled={busy} onClick={()=>void detail(selected,details.next_offset??0)}>加载更多记录</Button>}
        {details.changed&&!notice&&<Button icon={RotateCcw} onClick={()=>void undo(false)} disabled={busy}>预览撤销批次</Button>}
      </>}
      {preview&&<><Changes items={preview.changes}/><Button variant="danger" onClick={()=>void undo(true)} disabled={busy}>确认撤销导入</Button></>}
    </section>}
    {notice&&<p role="status">{notice}</p>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    {!page && failure && <Button onClick={()=>{setFailure("");setAttempt(value=>value+1);}}>重试读取</Button>}
  </>;
}

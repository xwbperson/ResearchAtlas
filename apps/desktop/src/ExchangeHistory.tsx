import { useEffect, useState } from "react";
import { ArrowRight, Download, FileArchive, History, RotateCcw } from "lucide-react";
import { errorText, listExportHistory, request, type ExportReceipt, type Item, type List } from "./api";
import { Button, Empty, Modal, Pagination } from "./components";
import { ImportUndo, importOutcomeKind, importResultCanOpen, locateImportResult, OUTCOMES, type ImportOutcome } from "./ImportResults";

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
  purged_history: boolean;
}

interface ImportDetails {
  receipt: ImportReceipt;
  items: ImportOutcome[];
  total: number;
  matched_total?: number;
  root_count?: number;
  roots_only?: boolean;
  changed: boolean;
  offset: number;
  page_size: number;
  purged_history: boolean;
  targets: Record<string, {title:string; path:string[]; archived:boolean; deleted:boolean}>;
  reverted: {operation_id:string; committed_at:string} | null;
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

function loadImportDetails(token: string, operationId: string, offset=0, rootsOnly=false) {
  return request<ImportDetails>(token,"history import-detail",{operation_id:operationId,offset,roots_only:rootsOnly});
}

interface HistoryProps {
  token:string; onClose:()=>void; onChanged:()=>void;
  onOpenItem:(item:Item, revealArchived?:boolean)=>Promise<boolean>;
}

export function ExchangeHistory({token,onClose,onChanged,onOpenItem}:HistoryProps) {
  const [mode,setMode]=useState<Mode>("imports");
  return <Modal title="数据交换历史" wide onClose={onClose}>
    <div className="segmented" role="group" aria-label="历史类型">
      <button type="button" aria-pressed={mode==="imports"} onClick={()=>setMode("imports")}>导入历史</button>
      <button type="button" aria-pressed={mode==="exports"} onClick={()=>setMode("exports")}>导出历史</button>
    </div>
    <ReceiptPage key={mode+token} token={token} mode={mode} onChanged={onChanged} onClose={onClose} onOpenItem={onOpenItem}/>
    <div className="modal-actions"><Button onClick={onClose}>关闭</Button></div>
  </Modal>;
}

export function ImportBatchHistory({operationId, onOpenItem, ...props}:HistoryProps&{operationId:string}) {
  return <Modal title="调研回写批次" wide onClose={props.onClose}>
    <ReceiptPage key={operationId} mode="imports" operationId={operationId} onOpenItem={onOpenItem} {...props}/>
    <div className="modal-actions"><Button onClick={props.onClose}>关闭</Button></div>
  </Modal>;
}

function ReceiptPage({token,mode,onChanged,onClose,onOpenItem,operationId}:HistoryProps&{mode:Mode;operationId?:string}) {
  const [page,setPage]=useState<List<Receipt>|null>(null);
  const [selected,setSelected]=useState<ImportReceipt|null>(null);
  const [details,setDetails]=useState<ImportDetails|null>(null);
  const [undo,setUndo]=useState(false);
  const [failure,setFailure]=useState("");
  const [attempt,setAttempt]=useState(0);
  const [busy,setBusy]=useState(false);

  useEffect(()=>{
    let active=true;
    if (operationId) {
      void loadImportDetails(token,operationId).then(result=>{
        if(active){setSelected(result.receipt);setDetails(result);}
      }).catch(error=>{if(active)setFailure(errorText(error));});
    } else {
      void loadPage(token,mode).then(result=>{if(active)setPage(result);})
        .catch(error=>{if(active)setFailure(errorText(error));});
    }
    return ()=>{active=false;};
  },[token,mode,operationId,attempt]);

  async function more() {
    if (!page?.next_cursor) return;
    setBusy(true); setFailure("");
    try {
      const result=await loadPage(token,mode,page.next_cursor);
      setPage({items:[...page.items,...result.items],next_cursor:result.next_cursor});
    } catch(error) { setFailure(errorText(error)); }
    finally { setBusy(false); }
  }

  async function detail(row:ImportReceipt, offset=0, rootsOnly=false) {
    setSelected(row); setBusy(true); setFailure("");
    if (row.operation_id!==selected?.operation_id) setDetails(null);
    try {
      const result=await loadImportDetails(token,row.operation_id,offset,rootsOnly);
      setSelected(result.receipt);
      setDetails(result);
    } catch(error) { setFailure(errorText(error)); }
    finally { setBusy(false); }
  }

  async function open(id:string) {
    if(busy)return;
    setBusy(true);setFailure("");
    try {
      const {record,archived}=await locateImportResult(token,id);
      if(await onOpenItem(record,archived))onClose();
    } catch(error){setFailure(errorText(error));}
    finally{setBusy(false);}
  }

  const parent=selected?.target_parent_id?details?.targets[selected.target_parent_id]:null;

  return <>
    {!(operationId ? selected : page) && !failure && <p role="status">{operationId?"正在读取批次详情":"正在读取交换历史"}</p>}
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
        {(selected.target_parent_id||selected.mounted_at_root)&&<><dt>导入目标</dt><dd>
          {parent?.path.join(" / ")||selected.target_parent_id||"工作区根目录"}
          {parent?.deleted?" · 回收站":parent?.archived?" · 已归档":""}
          {parent&&!parent.deleted&&selected.target_parent_id&&<Button icon={ArrowRight} disabled={busy}
            onClick={()=>void open(selected.target_parent_id!)}>打开导入位置</Button>}
        </dd></>}
        {selected.task_id&&<><dt>回写任务</dt><dd>{selected.task_id}</dd></>}
      </dl>
      {!details&&busy&&<p role="status" className="muted">正在读取批次详情</p>}
      {details&&<>
        <p>{details.total.toLocaleString()} 条处理结果 · {details.changed?"已更新工作区":"本次无需写入业务变更"}</p>
        {(details.root_count??0)>0&&<label className="check-field">
          <input type="checkbox" checked={!!details.roots_only} disabled={busy}
            onChange={event=>void detail(selected,0,event.target.checked)}/>
          仅看包内根对象（{details.root_count?.toLocaleString()}）
        </label>}
        {details.purged_history&&<p className="quiet-note">已有对象永久清理。可查看剩余结果。</p>}
        {details.reverted&&<p className="quiet-note" role="status">
          此批次已撤销 · {new Date(details.reverted.committed_at).toLocaleString()}
        </p>}
        <div className="task-list">{details.items.map(row=>{
          const id=row.target?.id;
          const target=id?details.targets[id]:null;
          const state=target?.deleted?"回收站":target?.archived?"已归档":id&&!target&&importResultCanOpen(row.kind)?"对象不可用":"";
          return <div className="diagnostic-row" key={row.record_key}>
            <div><strong>{target?.title||row.source_title||row.record_key} · {OUTCOMES[row.action]??row.action}{state?` · ${state}`:""}</strong>
              <small>{importOutcomeKind(row)}{row.root?" · 包内根对象":""}</small>
              {target&&<small>{target.path.join(" / ")}</small>}
              {target&&<small>包内键名 {row.record_key}</small>}
              {row.target?.version!=null&&<small>版本 {row.target.version}</small>}
              {row.differences.length>0&&<small>差异 {row.differences.join("、")}</small>}
            </div>
            {id&&target&&!target.deleted&&importResultCanOpen(row.kind)&&<Button icon={ArrowRight} disabled={busy}
              onClick={()=>void open(id)}>打开对象</Button>}
          </div>;
        })}</div>
        <Pagination page={Math.floor(details.offset/details.page_size)} pages={Math.ceil((details.matched_total??details.total)/details.page_size)}
          label="导入结果分页" disabled={busy} onChange={index=>void detail(selected,index*details.page_size,details.roots_only)}/>
        {details.changed&&!details.purged_history&&!details.reverted&&<Button icon={RotateCcw} onClick={()=>setUndo(true)} disabled={busy}>撤销导入</Button>}
      </>}
    </section>}
    {undo&&selected&&<ImportUndo token={token} batchId={selected.operation_id} onClose={()=>setUndo(false)}
      onDone={()=>{setUndo(false);setDetails(null);onChanged();void detail(selected,details?.offset??0,details?.roots_only);}}/>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    {!(operationId ? selected : page) && failure && <Button onClick={()=>{setFailure("");setAttempt(value=>value+1);}}>重试读取</Button>}
    {failure && selected && !details && <Button onClick={()=>void detail(selected)} disabled={busy}>重试读取批次</Button>}
  </>;
}

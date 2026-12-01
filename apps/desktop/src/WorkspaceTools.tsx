import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ArchiveRestore, ClipboardCheck, Copy, Download, HardDrive, RefreshCw, ScanLine } from "lucide-react";
import { applyRepair, backupWorkspace, beginExchangeJob, cancelExchangeJob, chooseRepair, DEFAULT_PACKAGE_LIMITS, endExchangeJob, errorCode, errorText, exportResearch, previewExport, rebuildSearchIndex, request, type ActiveWorkspace, type DoctorReport, type ExportFormat, type ExportProgressEvent, type PackageLimits, type RepairPlan, type TreeEntry } from "./api";
import { Button, Modal, Pagination, Status } from "./components";
import { WorkspacePresets } from "./WorkspacePresets";
import { UpdateTargets } from "./UpdateTargets";
import { BackupProgress, useBackupProgress } from "./BackupProgress";

const FORMATS: Array<[ExportFormat, string]> = [
  ["zip", "标准 ZIP 数据包"], ["directory", "标准目录包"], ["markdown", "Markdown 报告"],
  ["markdown_objects", "Markdown 目录（按对象）"], ["markdown_sections", "Markdown 目录（按板块）"],
  ["html", "离线 HTML 报告"], ["json", "JSON 记录"], ["csv", "CSV 清单"],
];

const EXPORT_FLAGS = [
  ["descendants", "下属分类与选题", true],
  ["sections", "Markdown 正文", true],
  ["references", "文献及证据", true],
  ["resources", "科研资源", true],
  ["attachments", "附件记录", true],
  ["asset_bytes", "附件实际文件", true],
  ["evaluations", "评估和选择记录", true],
  ["evaluation_details", "报告中的评分理由与依据", false],
  ["archived", "已归档内容", true],
  ["prompts", "提示词", true],
  ["personal", "个人笔记", false],
] as const;

const PACKAGE_EXTRAS = [
  ["history", "修订记录及历史正文", false],
  ["specifications", "AI 接口说明与 Schema", false],
] as const;
const DEFAULT_EXPORT_FLAGS = Object.fromEntries([...EXPORT_FLAGS,...PACKAGE_EXTRAS].map(([key, , checked]) => [key, checked]));
const BUILT_IN_EXPORTS = [
  {name: "完整数据包", format: "zip", flags: {...DEFAULT_EXPORT_FLAGS, personal: true}},
  {name: "AI 调研包", format: "zip", flags: {...DEFAULT_EXPORT_FLAGS, asset_bytes: false, specifications: true}},
  {name: "AI 增量更新包", format: "zip", flags: {...DEFAULT_EXPORT_FLAGS}, incremental: true},
  {name: "科研调研报告", format: "markdown", flags: {...DEFAULT_EXPORT_FLAGS, asset_bytes: false, evaluation_details: true, prompts: false}},
  {name: "参考文献包", format: "zip", flags: {...DEFAULT_EXPORT_FLAGS, sections: false, resources: false,
    attachments: false, asset_bytes: false, evaluations: false, prompts: false}},
  {name: "附件资料包", format: "zip", flags: {...DEFAULT_EXPORT_FLAGS, sections: false, references: false,
    resources: false, evaluations: false, prompts: false}},
] as const;

type ExportPreview = {plan:string;format:ExportFormat;records: number; entries: number; bytes: number; largest_file_bytes: number;
  omitted:unknown[];includes_personal_notes: boolean; default_limits_supported?:boolean; approximate?:boolean;
  report_files?: number; attachment_files: number;attachment_bytes:number;files:{path:string;size_bytes:number}[];
  history?: {changes:number; body_versions:number; omitted:number};
  includes_specifications?: boolean;
  update_targets?: Array<{id:string;title:string;owner_title:string|null;expect_revision:number;expect_body_hash:string|null}>;
};

type ExportRange = "selected" | "workspace" | "multiple";
interface ExportPreset {
  format: ExportFormat;
  range: Exclude<ExportRange, "selected">;
  roots: string[];
  flags: Record<string, boolean>;
  limits: PackageLimits;
  directory: string;
  incremental?: boolean;
}

export function ExportDialog({token, workspaceId, item, tree, initialRoots, onClose}: {
  token: string; workspaceId: string; item?: { id: string; name: string; kind?: string; scopeId?: string | null }; tree: TreeEntry[];
  initialRoots?: string[]; onClose: () => void;
}) {
  const promptTemplate = item?.kind === "prompt" ? item : null;
  const [format, setFormat] = useState<ExportFormat>("zip");
  const [flags, setFlags] = useState(DEFAULT_EXPORT_FLAGS);
  const [range, setRange] = useState<ExportRange>(initialRoots?.length ? "multiple" : item ? "selected" : "workspace");
  const [roots, setRoots] = useState<string[]>(initialRoots ?? []);
  const [limits, setLimits] = useState(DEFAULT_PACKAGE_LIMITS);
  const [directory, setDirectory] = useState(promptTemplate ? "提示词模板包" : "科研数据包");
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<ExportProgressEvent | null>(null);
  const [cancelPending, setCancelPending] = useState(false);
  const [notice, setNotice] = useState("");
  const activeJob = useRef<string | null>(null);
  const [output, setOutput] = useState<Awaited<ReturnType<typeof exportResearch>>>(null);
  const [preview, setPreview] = useState<ExportPreview | null>(null);
  const [incremental, setIncremental] = useState(false);
  const exchange = format === "zip" || format === "directory";
  const splitMarkdown = format === "markdown_objects" || format === "markdown_sections";
  const directoryOutput = format === "directory" || splitMarkdown;
  const supportsAssetBytes=format!=="csv"&&format!=="json";
  const scope = promptTemplate ? {roots:[promptTemplate.id],title:promptTemplate.name,prompts:true,archived:true,
    descendants:false,sections:false,references:false,resources:false,attachments:false,evaluations:false}
    : incremental ? {roots,update_bodies:true,personal:flags.personal,archived:false}
    : {...flags,history:exchange&&flags.history===true,specifications:exchange&&flags.specifications===true,
      asset_bytes:supportsAssetBytes&&flags.attachments===true&&flags.asset_bytes===true,
      roots:range === "selected" && item ? [item.id] : range === "multiple" ? roots : []};
  const validLimits = validPackageLimits(limits);
  const exportLimits=exchange?limits:DEFAULT_PACKAGE_LIMITS;
  const validRange = (!incremental && range === "workspace") || scope.roots.length > 0;
  const canPreview=validRange&&(!exchange||validLimits);
  const invalidate = () => { setPreview(null); setOutput(null); setNotice(""); };

  function capturePreset(): ExportPreset {
    return {format, flags, range: range === "workspace" ? "workspace" : "multiple", roots: scope.roots,
      limits: validLimits ? limits : DEFAULT_PACKAGE_LIMITS, directory, incremental};
  }

  function applyPreset(preset: ExportPreset) {
    if (!FORMATS.some(([value]) => value === preset.format) || !["workspace", "multiple"].includes(preset.range)
      || !Array.isArray(preset.roots) || preset.roots.some(id => typeof id !== "string")
      || typeof preset.directory !== "string" || !preset.flags || !preset.limits
      || EXPORT_FLAGS.some(([key]) => typeof preset.flags[key] !== "boolean") || !validPackageLimits(preset.limits)
      || PACKAGE_EXTRAS.some(([key]) => key in preset.flags && typeof preset.flags[key] !== "boolean")
      || (preset.incremental === true && (!["zip","directory"].includes(preset.format) || preset.range !== "multiple"))) {
      throw new Error("导出预设格式无效");
    }
    setFormat(preset.format); setRange(preset.range); setRoots(preset.roots);
    setIncremental(preset.incremental === true);
    setFlags(Object.fromEntries([...EXPORT_FLAGS,...PACKAGE_EXTRAS].map(([key]) => [key, preset.flags[key] === true])));
    setLimits(preset.limits); setDirectory(preset.directory);
    setFailure(""); invalidate();
  }

  async function perform(write: boolean) {
    if (!canPreview || busy || activeJob.current) return;
    const job = crypto.randomUUID();
    activeJob.current = job;
    setBusy(true); setFailure(""); setNotice("");
    let registered = false;
    let stop: (() => void) | undefined;
    try {
      stop = await listen<ExportProgressEvent>("researchatlas-export-progress", ({payload}) => {
        if (activeJob.current === job && payload.job === job && payload.token === token) setProgress(payload);
      });
      await beginExchangeJob(token, job, "export");
      registered = true;
      if (write) {
        const result = await exportResearch(token, format, scope, directoryOutput ? directory : null, exportLimits, preview?.plan, job);
        if (result) setOutput(result);
      } else {
        setPreview(null);
        setPreview(await previewExport<ExportPreview>(token, { scope, limits:exportLimits, format }, job));
      }
      setNotice("");
    } catch (error) {
      if(errorCode(error)==="EXPORT_CANCELLED") setNotice(write ? "导出已取消，未发布文件。" : "已取消导出预览。");
      else setFailure(errorText(error));
      if(["PLAN_STALE","FILE_CHANGED","BODY_CONFLICT"].includes(errorCode(error)))setPreview(null);
    } finally {
      activeJob.current = null;
      stop?.();
      if(registered) await endExchangeJob(token, job).catch(() => {});
      setBusy(false); setProgress(null); setCancelPending(false);
    }
  }

  async function cancel() {
    const job = activeJob.current;
    if (!job || !progress?.cancellable || cancelPending) return;
    setCancelPending(true);
    try {
      const accepted = await cancelExchangeJob(token, job);
      if (activeJob.current === job) {
        setNotice(accepted ? "正在取消，等待当前步骤结束。" : "文件正在发布。");
      }
    } catch(error) {
      if (activeJob.current === job) {setFailure(errorText(error));setCancelPending(false);}
    }
  }
  return <Modal title={promptTemplate ? "导出提示词模板" : "导出科研资料"} wide onClose={() => { if (!busy) onClose(); }}>
    {promptTemplate ? <p className="quiet-note">{promptTemplate.name}</p> : <>
    <label>内置导出配置<select value="" disabled={busy} onChange={event => {
      const preset = BUILT_IN_EXPORTS.find(entry => entry.name === event.target.value);
      if (!preset) return;
      const update = "incremental" in preset;
      if (incremental !== update) {
        setRange(update || initialRoots?.length ? "multiple" : item ? "selected" : "workspace");
        setRoots(update ? item?.kind==="section" ? [item.id] : [] : initialRoots ?? []);
        setDirectory(update ? "AI 增量更新包" : "科研数据包");
      }
      setIncremental(update);
      setFormat(preset.format); setFlags(preset.flags); setFailure(""); invalidate();
    }}>
      <option value="">选择一项以填入格式和内容</option>
      {BUILT_IN_EXPORTS.map(preset => <option key={preset.name}>{preset.name}</option>)}
    </select></label>
    <WorkspacePresets workspaceId={workspaceId} kind="export" title="导出预设" disabled={busy}
      canSave={validRange && (!exchange || validLimits)}
      capture={capturePreset} apply={applyPreset}/>
    {incremental ? <>
      <p className="quiet-note">导出所选正文及基线，按包内说明生成结果，再导回原工作区。</p>
      <label className="check-field"><input type="checkbox" checked={flags.personal===true} disabled={busy}
        onChange={event=>{setFlags(previous=>({...previous,personal:event.target.checked}));invalidate();}}/>允许导出所选个人板块</label>
      <UpdateTargets token={token} tree={tree} initialOwner={item?.kind==="section"?item.scopeId??undefined:item?.id}
        selected={roots} includePersonal={flags.personal===true} initialKind={item?.kind}
        disabled={busy} onChange={ids=>{setRoots(ids);invalidate();}}/>
    </> : <>
    <label>范围<select value={range} disabled={busy} onChange={event => {
      setRange(event.target.value as ExportRange); invalidate();
    }}>
      {item && <option value="selected">{item.name}</option>}<option value="workspace">整个工作区</option>
      <option value="multiple">选择多个对象</option>
    </select></label>
    {range==="multiple"&&<UpdateTargets token={token} tree={tree} mode="export" initialKind={item?.kind}
      selected={roots} includePersonal={flags.personal===true} includeArchived={flags.archived===true}
      disabled={busy} onChange={ids=>{setRoots(ids);invalidate();}}/>}
    </>}
    </>}
    <label>格式<select value={format} disabled={busy} onChange={event => {
      const next = event.target.value as ExportFormat;
      if ((next === "markdown_objects" || next === "markdown_sections") && directory === "科研数据包") {
        setDirectory("科研 Markdown 报告");
      } else if (next === "directory" && directory === "科研 Markdown 报告") {
        setDirectory("科研数据包");
      }
      setFormat(next); invalidate();
    }}>
      {FORMATS.filter(([value])=>!(incremental||promptTemplate)||value==="zip"||value==="directory").map(([value, name]) => <option key={value} value={value}>{name}</option>)}
    </select></label>
    {directoryOutput && <label>新目录名称<input value={directory} disabled={busy} onChange={event => setDirectory(event.target.value)}/></label>}
    {!incremental&&!promptTemplate&&<div className="export-options">{(exchange?[...EXPORT_FLAGS,...PACKAGE_EXTRAS]:EXPORT_FLAGS).map(([key, title]) => (
      <label className="check-field" key={key}><input type="checkbox" checked={flags[key]&&(key!=="asset_bytes"||supportsAssetBytes&&flags.attachments)}
        disabled={busy || (key === "asset_bytes" && (!flags.attachments||!supportsAssetBytes))
          || (key === "evaluation_details" && (!flags.evaluations
            || (!splitMarkdown && format !== "markdown" && format !== "html" && format !== "csv")))}
        onChange={event => { setFlags(previous => ({...previous, [key]:event.target.checked})); invalidate(); }}/>{title}</label>
    ))}</div>}
    {exchange && <PackageLimitFields limits={limits} disabled={busy} onChange={value => { setLimits(value); invalidate(); }}/>}
    {preview&&<ExportPreviewDetails preview={preview} exchange={exchange} splitMarkdown={splitMarkdown}/>}
    {preview?.history && <p className="quiet-note">
      {preview.history.changes.toLocaleString()} 条修订 · {preview.history.body_versions.toLocaleString()} 份历史正文
      {preview.history.omitted>0 && ` · 排除 ${preview.history.omitted.toLocaleString()} 项历史内容`}
    </p>}
    {preview?.includes_specifications && <p className="muted">包内附带接口说明与 Schema。</p>}
    {exchange && preview?.default_limits_supported===false && <p className="inline-alert">此范围超过默认导入限额。可缩小范围或分批导出。保持当前范围时，导入需显式设置相应限额。</p>}
    {preview?.update_targets&&<div className="export-choices">{preview.update_targets.map(target=><div className="diagnostic-row" key={target.id}>
      <strong>{[target.owner_title,target.title].filter(Boolean).join(" / ")}</strong>
      <small>修订 {target.expect_revision} · {target.expect_body_hash ?? "首次登记正文"}</small>
    </div>)}</div>}
    {busy && <div className="quiet-note exchange-progress">
      <p role="status">{progress ? exportProgressText(progress) : "正在准备导出"}</p>
      {progress && progress.total > 0 && <progress aria-label="当前导出阶段进度" value={progress.processed} max={progress.total}/>}
    </div>}
    {notice && <p className="muted" role="status">{notice}</p>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {output && <div className="output-result"><Status>已完成导出</Status><p>{output.path}</p>
      {output.index_path && <p>目录索引 {output.index_path} · {output.report_files} 份 Markdown</p>}
      {output.attachment_directory && <p>随行附件 {output.attachment_files} 项 · {output.attachment_directory}</p>}</div>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>{output ? "完成" : "关闭"}</Button>
      {busy && progress?.cancellable && <Button disabled={cancelPending} onClick={() => void cancel()}>取消操作</Button>}
      {!output && <>
        <Button onClick={() => void perform(false)} disabled={busy || !canPreview}>预览范围</Button>
        <Button icon={Download} variant="primary" onClick={() => void perform(true)}
          disabled={busy || !canPreview || (directoryOutput && !directory.trim())}>选择位置并导出</Button>
      </>}
    </div>
  </Modal>;
}

function exportProgressText({stage,processed,total}:ExportProgressEvent) {
  const count = processed.toLocaleString();
  switch (stage) {
    case "reading": return `正在读取工作区记录 · ${count} 项`;
    case "selecting": return "正在筛选导出范围及其依赖";
    case "gathering": return `正在核对导出记录 · ${count} / ${total.toLocaleString()} 项`;
    case "history": return `正在整理修订历史 · 已读取 ${count} 个对象`;
    case "rendering": return "正在生成数据包清单或报告";
    case "writing": return `正在写入文件 · ${exportSize(processed)} / ${exportSize(total)}`;
    case "finalizing": return "正在整理输出";
    case "publishing": return "正在发布导出文件";
  }
}

function exportSize(bytes:number) {
  if(bytes<1024)return bytes.toLocaleString()+" 字节";
  const units=["KiB","MiB","GiB"];
  const step=Math.min(units.length,Math.floor(Math.log(bytes)/Math.log(1024)));
  return (bytes/1024**step).toLocaleString(undefined,{maximumFractionDigits:2})+" "+units[step-1];
}

function exportOmission(entry:unknown) {
  if(!entry||typeof entry!=="object")return String(entry);
  const item=entry as {object?:{id?:string};kind?:string;field?:string;reason?:string;sha256?:string;target_id?:string};
  const fields:Record<string,string>={sections:"板块集合",current_evaluation:"当前评估",asset_bytes:"附件字节",
    details:item.kind==="attachment"?"附件详细资料及字节":"文献详细资料",body_link:"正文链接"};
  const reasons:Record<string,string>={partial_selection:"选区仅包含部分内容",excluded_by_selection:"被选区或内容选项排除",
    dependency_outside_scope:"必要的关联对象位于导出范围之外",pending:"工作区的附件字节待补齐",
    metadata_required_by_body:"为正文链接保留最少识别信息"};
  return [item.object?.id,item.field?fields[item.field]??item.field:item.kind,item.reason?reasons[item.reason]??item.reason:"",item.target_id,item.sha256]
    .filter(Boolean).join(" · ")||JSON.stringify(item);
}

function ExportPreviewDetails({preview,exchange,splitMarkdown}:{
  preview:ExportPreview;exchange:boolean;splitMarkdown:boolean;
}){
  const [omissionLimit,setOmissionLimit]=useState(30);
  const [fileLimit,setFileLimit]=useState(20);
  return <section className="export-preview-detail" aria-label="导出预览">
    <h3>导出预览</h3>
    <dl className="metadata-grid">
      <div><dt>记录数</dt><dd>{preview.records.toLocaleString()}</dd></div>
      <div><dt>{exchange?"包条目":splitMarkdown?"Markdown 文件":"报告文件"}</dt>
        <dd>{(exchange?preview.entries:preview.report_files??1).toLocaleString()}</dd></div>
      <div><dt>{exchange?"解压总量":preview.approximate?"总量上限估算":"输出总量"}</dt><dd>{exportSize(preview.bytes)}</dd></div>
      <div><dt>最大单文件</dt><dd>{exportSize(preview.largest_file_bytes)}</dd></div>
      <div><dt>附件文件</dt><dd>{preview.attachment_files.toLocaleString()} 份 · {exportSize(preview.attachment_bytes)}</dd></div>
      <div><dt>个人笔记</dt><dd>{preview.includes_personal_notes?"包含":"未纳入"}</dd></div>
    </dl>
    {preview.approximate&&<p className="muted">报告内的附件链接会使用实际文件名，主文件体积按最长文件名估算。</p>}
    {preview.omitted.length>0&&<details className="export-preview-list">
      <summary>排除及遗漏 · {preview.omitted.length.toLocaleString()} 项</summary>
      <ol>{preview.omitted.slice(0,omissionLimit).map((entry,index)=><li key={index}>{exportOmission(entry)}</li>)}</ol>
      {preview.omitted.length>omissionLimit&&<Button onClick={()=>setOmissionLimit(value=>value+30)}>更多遗漏项</Button>}
    </details>}
    {preview.files.length>0&&<details className="export-preview-list">
      <summary>文件清单预览</summary>
      <ol>{preview.files.slice(0,fileLimit).map(file=><li key={file.path}>{file.path} · {exportSize(file.size_bytes)}</li>)}</ol>
      {preview.files.length>fileLimit&&<Button onClick={()=>setFileLimit(value=>value+20)}>更多文件</Button>}
      {preview.files.length===100&&<p className="muted">文件清单预览最多显示 100 项，体积和条目数覆盖实际范围。</p>}
    </details>}
  </section>;
}

const LIMIT_FIELDS: Array<[keyof PackageLimits, string, number, number]> = [
  ["entries", "包条目数", 1, 1_000_000], ["records", "结构记录数", 1, 1_000_000],
  ["single_bytes", "单文件上限（MiB）", 1024 ** 2, 32 * 1024], ["total_bytes", "解压总量（MiB）", 1024 ** 2, 100 * 1024],
  ["compression_ratio", "压缩比上限", 1, 20_000],
];

function validPackageLimits(limits: PackageLimits) {
  return LIMIT_FIELDS.every(([key, , unit, max]) => Number.isSafeInteger(limits[key])
    && limits[key] >= unit && limits[key] <= max * unit);
}

export function PackageLimitFields({limits, disabled, onChange}: {limits: PackageLimits; disabled: boolean; onChange: (limits: PackageLimits) => void}) {
  return <details><summary>本次数据包限额</summary>
    <fieldset className="export-options import-options" disabled={disabled}>
      {LIMIT_FIELDS.map(([key, title, unit, maximum]) => <label key={key}>{title}
        <input type="number" min="1" max={maximum} step="1" value={limits[key] / unit || ""}
          onChange={event => onChange({...limits, [key]: (event.target.valueAsNumber || 0) * unit})}/>
      </label>)}
      <Button onClick={() => onChange(DEFAULT_PACKAGE_LIMITS)}>使用默认限额</Button>
    </fieldset>
  </details>;
}

interface SpecificationStatus {
  files: {path:string;status:"current"|"missing"|"outdated"|"modified"}[];
  managed_state: "present"|"missing"|"invalid";
  missing_preserved: string[];
}
interface SpecificationRefresh {
  changed: boolean;
  data: {updated_files:string[];preserved_files:string[]};
}

export function WorkspaceSpecifications({token, disabled, onChanged}: {
  token:string;disabled:boolean;onChanged:()=>void;
}) {
  const [status,setStatus]=useState<SpecificationStatus|null>(null);
  const [failure,setFailure]=useState("");
  const [notice,setNotice]=useState("");
  const [preserved,setPreserved]=useState<string[]>([]);
  const [busy,setBusy]=useState(false);
  const [attempt,setAttempt]=useState(0);
  useEffect(()=>{
    if(disabled){setStatus(null);return;}
    let active=true;
    setStatus(null);setFailure("");
    void request<SpecificationStatus>(token,"workspace specifications-status")
      .then(result=>{if(active)setStatus(result);})
      .catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[token,disabled,attempt]);
  async function refresh(){
    if(busy||disabled)return;
    setBusy(true);setFailure("");setNotice("");setPreserved([]);
    const operation=crypto.randomUUID();
    try{
      let result:SpecificationRefresh;
      try{
        result=await request<SpecificationRefresh>(token,"workspace refresh-specifications",{operation_id:operation});
      }catch(error){
        const committed=await request<SpecificationRefresh|null>(token,"batch status",{operation_id:operation}).catch(()=>null);
        if(!committed)throw error;
        result=committed;
      }
      setPreserved(result.data.preserved_files);
      setNotice(result.changed ? `已更新 ${result.data.updated_files.length} 个规范文件。` : "工作区 AI 规范已是当前版本。");
      setAttempt(value=>value+1);if(result.changed)onChanged();
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  const pending=status?.files.filter(file=>file.status!=="current")??[];
  const modified=pending.filter(file=>file.status==="modified").length;
  return <div className="workspace-specifications">
    <div className="inline-actions"><Button onClick={()=>void refresh()} disabled={busy||disabled}>
      {busy?"正在更新规范":"更新工作区 AI 规范"}</Button>
      <Button onClick={()=>setAttempt(value=>value+1)} disabled={busy||disabled}>检查规范</Button></div>
    <p className="quiet-note">更新会保留已修改或无法识别的原文件；工作区的 AGENTS.local.md 不会被覆盖。</p>
    {!disabled&&!status&&!failure&&<p className="muted" role="status">正在检查工作区 AI 规范</p>}
    {status&&<p className="muted" role="status">{pending.length
      ? `有 ${pending.length} 个规范文件需要更新或补齐${modified?`，其中 ${modified} 个原文件会保留`:""}。`
      : status.managed_state!=="present" ? "规范文件内容一致，更新后可登记管理状态。"
      : "工作区 AI 规范与当前程序一致。"}</p>}
    {status?.managed_state==="invalid"&&<p className="form-error" role="alert">规范管理记录无法读取，更新时会保留原记录。</p>}
    {!!status?.missing_preserved.length&&<p className="form-error" role="alert">部分已保留的原说明缺失：{status.missing_preserved.join("、")}</p>}
    {pending.length>0&&<details><summary>查看需要更新的文件</summary><ul>{pending.map(file=><li key={file.path}>
      {file.path} · {file.status==="missing"?"缺失":file.status==="outdated"?"有新版本":"已修改或版本未知"}</li>)}</ul></details>}
    {notice&&<p className="quiet-note" role="status">{notice}</p>}
    {preserved.length>0&&<details><summary>查看已保留的原文件</summary><ul>{preserved.map(path=><li key={path}>{path}</li>)}</ul></details>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
  </div>;
}

export function WorkspaceMaintenance({workspace, onRestore, onClone, onChanged}: {
  workspace: ActiveWorkspace; onRestore: () => void; onClone: () => void; onChanged: () => void;
}) {
  const [report, setReport] = useState<DoctorReport | null>(null);
  const [plan, setPlan] = useState<RepairPlan | null>(null);
  const [stalePlan, setStalePlan] = useState(false);
  const [confirmSchemaRepair, setConfirmSchemaRepair] = useState(false);
  const [busy, setBusy] = useState("");
  const [failure, setFailure] = useState("");
  const [notice, setNotice] = useState("");
  const token = workspace.token;
  const backupProgress = useBackupProgress(token,"backup");
  const backupLabel = "请选择备份保存位置";

  const diagnose = useCallback(async () => {
    setBusy("正在检查工作区"); setFailure("");
    try {
      const result = await request<DoctorReport>(token, "workspace doctor");
      setReport(result);
      if (workspace.recovery_required && result.healthy && !result.recovery_check_pending) onChanged();
    } catch (error) {
      setFailure(errorText(error));
    } finally { setBusy(""); }
  }, [onChanged, token, workspace.recovery_required]);

  useEffect(() => {
    if (workspace.recovery_required) void diagnose();
  }, [diagnose, workspace.recovery_required]);

  async function backup() {
    if (busy) return;
    setBusy(backupLabel); setFailure(""); setNotice("");
    try {
      const result = await backupProgress.run(job=>backupWorkspace(token,job));
      if (result) {
        setNotice(`完整备份已保存到 ${result.path}，包含 ${result.draft_files.toLocaleString()} 份草稿。`);
        onChanged();
      }
    } catch (error) {
      if (errorCode(error)==="BACKUP_CANCELLED") setNotice("备份已取消，未发布备份文件。");
      else setFailure(errorText(error));
    } finally { setBusy(""); }
  }

  async function rebuild() {
    if (busy) return;
    setBusy("正在重建搜索索引"); setFailure(""); setNotice("");
    try {
      const result = await rebuildSearchIndex(token);
      setReport(previous => previous && {...previous, search_index_needs_rebuild:false});
      setNotice(`已重建 ${result.indexed.toLocaleString()} 个对象的索引`
        + (result.unavailable_bodies.length ? `，${result.unavailable_bodies.length} 份正文无法索引。` : "。"));
      onChanged();
    } catch (error) { setFailure(errorText(error)); }
    finally { setBusy(""); }
  }

  async function prepare(id: string | null, hash: string | null) {
    setBusy("正在保全故障现场"); setFailure("");
    try {
      const result = await chooseRepair(token, id, hash);
      if (result) { setPlan(result); setStalePlan(false); }
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(""); }
  }

  async function repair() {
    if (!plan || stalePlan || busy) return;
    setBusy("正在修复工作区"); setFailure(""); setNotice("");
    try {
      const result = await applyRepair(token, plan.recovery_id);
      setReport(result.doctor); setPlan(null);
      if (result.backup.status === "complete") setNotice("修复完成。完整备份已保存到 " + (result.backup.result?.path ?? ""));
      else if (result.backup.status === "failed") setNotice("修复已提交。完整备份未生成，" + (result.backup.error?.message ?? "请检查输出位置"));
      else setNotice("修复已提交。诊断仍有待处理项目。");
      onChanged();
    } catch (error) {
      setFailure(errorText(error));
      setStalePlan(errorCode(error) === "PLAN_STALE");
    } finally { setBusy(""); }
  }

  async function repairSchema() {
    setBusy("正在保全数据库并补齐设置表"); setFailure(""); setNotice("");
    try {
      const result = await request<{repaired:boolean;database_backup:string|null;database_backup_sha256:string|null}>(token, "workspace repair-schema", {confirmed:true});
      setConfirmSchemaRepair(false);
      setNotice(result.repaired ? `已补齐数据库设置表。已校验的修复前副本保存在 ${result.database_backup}（SHA-256 ${result.database_backup_sha256}）。` : "数据库表结构完整");
      onChanged();
      setReport(await request<DoctorReport>(token, "workspace doctor"));
    } catch (error) { setFailure(errorText(error)); }
    finally { setBusy(""); }
  }

  async function verifyRecovery() {
    if (busy) return;
    setBusy("正在复查工作区完整性"); setFailure(""); setNotice("");
    try {
      const result = await request<DoctorReport>(token, "workspace verify-recovery");
      setReport(result);
      setNotice(result.healthy ? "完整性复查通过，已恢复普通操作。" : "仍有故障，请根据诊断结果继续处理。");
      onChanged();
    } catch (error) { setFailure(errorText(error)); }
    finally { setBusy(""); }
  }

  const schemaIssue = report?.issues.find(issue => issue.code === "WORKSPACE_SCHEMA_INCOMPLETE");
  const schemaBlocked = workspace.schema_repair_required || Boolean(schemaIssue);
  const followUpPending = report?.recovery_check_pending ??
    ("recovery_check_pending" in workspace.info && workspace.info.recovery_check_pending);
  const journalBlocked = !schemaBlocked && (report
    ? report.active_journals.length > 0 || report.issues.some(issue => issue.code === "RECOVERY_REQUIRED")
    : workspace.recovery_required && !followUpPending);
  const blocked = schemaBlocked || journalBlocked || followUpPending;
  return <section id="workspace-diagnostics" className="surface settings-section">
    <div className="section-title"><h2><HardDrive size={18}/>备份与诊断</h2></div>
    <div className="maintenance-actions">
      <Button icon={ScanLine} onClick={() => void diagnose()} disabled={Boolean(busy)}>诊断工作区</Button>
      <Button icon={RefreshCw} onClick={() => void rebuild()} disabled={Boolean(busy) || blocked}>重建搜索索引</Button>
      <Button icon={Download} onClick={() => void backup()} disabled={Boolean(busy) || blocked}>完整备份</Button>
      <Button icon={ArchiveRestore} onClick={onRestore} disabled={Boolean(busy)}>从备份恢复</Button>
      <Button icon={Copy} onClick={onClone} disabled={Boolean(busy) || blocked}>克隆独立副本</Button>
      {journalBlocked && <Button variant="primary" icon={ClipboardCheck} onClick={() => void prepare(null, null)} disabled={Boolean(busy)}>保全现场并预览处置</Button>}
      {followUpPending && !schemaBlocked && !journalBlocked && <Button icon={ClipboardCheck}
        onClick={()=>void verifyRecovery()} disabled={Boolean(busy)}>复查并恢复写入</Button>}
    </div>
    <p className="quiet-note">完整备份会保存已落盘的草稿。仅在内存中的编辑内容需先保存或另存。</p>
    {followUpPending && !schemaBlocked && !journalBlocked && <p className="quiet-note" role="status">
      原事务已处置。请修复诊断列出的文件，完整性复查通过后恢复普通写入。
    </p>}
    {busy === backupLabel ? <BackupProgress operation={backupProgress} fallback={backupLabel}/>
      : busy && <p className="quiet-note" role="status">{busy}</p>}
    {notice && <p className="quiet-note" role="status">{notice}</p>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {report && <div className="diagnostic-results">
      <Status state={report.healthy ? "" : "warning"}>{report.healthy ? "完整性检查通过" : report.issues.length + " 项需要处理"}</Status>
      {!schemaIssue && <p className="muted">已登记正文 {report.registered_bodies.toLocaleString()} · 待补齐附件资产 {report.pending_assets.toLocaleString()}</p>}
      {schemaIssue && schemaIssue.details?.repairable !== true && <p className="quiet-note">可通过「从备份恢复」将可用的完整备份还原到另一个文件夹。</p>}
      {report.search_index_needs_rebuild && <p className="form-error" role="status">搜索或文献标识索引待更新。点击「重建搜索索引」补齐。</p>}
      {report.issues.map((issue, index) => <div className="diagnostic-row" key={issue.code + index}>
        <div><strong>{issue.message}</strong>{issue.path && <small>{issue.path}</small>}</div>
        {issue.code === "WORKSPACE_SCHEMA_INCOMPLETE" && issue.details?.repairable === true &&
          <Button onClick={() => { setFailure(""); setConfirmSchemaRepair(true); }} disabled={Boolean(busy)}>补齐设置表</Button>}
        {!schemaBlocked && !journalBlocked && ["BODY_MISSING", "BODY_HASH_MISMATCH"].includes(issue.code) && issue.record_id && issue.path && !issue.path.startsWith("history/")
          && <Button onClick={() => void prepare(issue.record_id, null)} disabled={Boolean(busy)}>从历史修复</Button>}
        {!schemaBlocked && !journalBlocked && issue.code === "ASSET_FAULT" && typeof issue.details?.expected_sha256 === "string"
          && <Button onClick={() => void prepare(null, String(issue.details?.expected_sha256))} disabled={Boolean(busy)}>选择恢复文件</Button>}
      </div>)}
    </div>}
    {confirmSchemaRepair && <Modal title="补齐数据库设置表" onClose={() => { if (!busy) setConfirmSchemaRepair(false); }}>
      <p>程序会先在工作区的 .workspace 目录保留数据库副本，再补建缺失的设置表。</p>
      {busy && <p role="status">{busy}</p>}
      {failure && <p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions">
        <Button onClick={() => setConfirmSchemaRepair(false)} disabled={Boolean(busy)}>取消</Button>
        <Button variant="primary" onClick={() => void repairSchema()} disabled={Boolean(busy)}>备份并修复</Button>
      </div>
    </Modal>}
    {plan && <Modal title="确认工作区修复" wide onClose={() => { if (!busy) setPlan(null); }}>
      <RepairReview plan={plan} disabled={Boolean(busy)}/>
      {busy && <p role="status">{busy}</p>}
      {failure && <p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={() => setPlan(null)} disabled={Boolean(busy)}>取消</Button>
        {stalePlan ? <Button variant="primary" disabled={Boolean(busy)} onClick={() => {
          const request = plan.repair;
          setPlan(null);
          void prepare(request.kind === "body" ? request.id : null, request.kind === "asset" ? request.sha256 : null);
        }}>重新保全并预览</Button> :
          <Button variant="primary" onClick={() => void repair()} disabled={Boolean(busy)}>确认修复</Button>}</div>
    </Modal>}
  </section>;
}

function RepairReview({plan, disabled}: {plan: RepairPlan; disabled: boolean}) {
  const [page, setPage] = useState(0);
  const repair = plan.repair;
  const paths = repair.kind === "blocked_journal" ? repair.paths : [repair.target];
  const originals = useMemo(() => new Map(repair.kind === "blocked_journal"
    ? repair.original.entries.map(entry => [entry.path, entry]) : []), [repair]);
  const pageSize = 30;
  const changed = paths.filter(path => path.current !== path.target).length;
  return <>
    <dl className="output-result">
      {repair.kind === "blocked_journal" && <>
        <dt>原操作 ID</dt><dd>{repair.original.operation_id}</dd>
        <dt>数据库提交状态</dt><dd>{repair.committed ? "已提交" : "未提交"}</dd>
        <dt>恢复目标</dt><dd>{repair.committed ? "原事务提交后的文件状态" : "原事务开始前的文件状态"}</dd>
      </>}
      {repair.kind !== "blocked_journal" && <>
        <dt>{repair.kind === "body" ? "历史正文来源" : "恢复文件来源"}</dt><dd>{repair.source}</dd>
      </>}
      <dt>故障现场副本</dt><dd>{plan.capture}</dd>
      <dt>现场副本 SHA-256</dt><dd>{plan.capture_sha256}</dd>
      <dt>完整清单</dt><dd>现场 ZIP 内的 capture.json</dd>
      <dt>诊断通过后生成的备份</dt><dd>{plan.backup}</dd>
    </dl>
    <p className="muted">检查 {paths.length.toLocaleString()} 个路径，需要调整 {changed.toLocaleString()} 个。</p>
    <div className="repair-paths">{paths.slice(page * pageSize, (page + 1) * pageSize).map(path => {
      const original = originals.get(path.path);
      const outside = original && path.current !== null && path.current !== original.before && path.current !== original.after;
      return <div className="diagnostic-row" key={path.path}>
        <div><strong>{path.path}</strong>
          <small>当前 SHA-256 · {path.current ?? "文件缺失"}{outside && "（原事务记录之外的版本）"}</small>
          <small>目标状态 · {path.target ?? "该路径应无文件"}</small>
          <small>现场副本 · {path.current === null ? "清单已记录缺失" : "现有文件已保全"}</small>
          {repair.kind === "blocked_journal" && <small>恢复材料 · {path.current === path.target ? "已符合目标状态"
            : path.target === null ? "事务日志记录的无文件状态" : repair.committed ? "暂存的提交后版本" : "暂存的操作前版本"}</small>}
        </div>
      </div>;
    })}</div>
    <Pagination page={page} pages={Math.ceil(paths.length / pageSize)} label="修复路径分页" onChange={setPage} disabled={disabled}/>
  </>;
}

const CONSTRAINTS = [
  ["goal","科研目标"],["background","知识基础"],["equipment","可用设备"],["compute","可用算力"],
  ["budget","经费"],["time","可用时间"],["interest","个人兴趣"],["restrictions","实验限制"],
] as const;
export function ResearchPreferences({token, onChanged}: {token: string; onChanged: () => void}) {
  const [values, setValues] = useState<Record<string, string> | null>(null);
  const [saved, setSaved] = useState("");
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let active = true;
    void request<Record<string, string>>(token, "workspace constraints")
      .then(result => {if (active) setValues(result);}).catch(error => {if (active) setFailure(errorText(error));});
    return () => {active = false;};
  }, [token]);
  async function save() {
    if (!values) return;
    setBusy(true); setFailure(""); setSaved("");
    try {
      await request(token, "workspace save-constraints", {settings: values});
      setSaved("已保存到当前工作区"); onChanged();
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(false); }
  }
  return <section className="surface settings-section"><div className="section-title"><h2>个人科研约束</h2></div>
    {values && <form onSubmit={event => { event.preventDefault(); void save(); }}>
      <div className="export-options preferences">{CONSTRAINTS.map(([key,title]) => <label key={key}>{title}
        <input value={values[key] ?? ""} onChange={event => {
          setValues(current => ({...current, [key]:event.target.value})); setSaved("");
        }}/></label>)}</div>
      <Button type="submit" variant="primary" disabled={busy}>保存科研约束</Button>
      {saved && <span className="settings-result muted" role="status">{saved}</span>}
    </form>}
    {failure && <p role="alert" className="form-error">{failure}</p>}
  </section>;
}

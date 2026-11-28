import { useCallback, useEffect, useState } from "react";
import { ArchiveRestore, ClipboardCheck, Copy, Download, HardDrive, ScanLine } from "lucide-react";
import { applyRepair, backupWorkspace, chooseRepair, DEFAULT_PACKAGE_LIMITS, errorText, exportResearch, label, request, type ActiveWorkspace, type DoctorReport, type ExportFormat, type PackageLimits, type RepairPlan, type TreeEntry } from "./api";
import { Button, Modal, Status } from "./components";
import { WorkspacePresets } from "./WorkspacePresets";
import { UpdateTargets } from "./UpdateTargets";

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

type ExportPreview = {records: number; entries: number; bytes: number; largest_file_bytes: number; omitted: unknown[];
  includes_personal_notes: boolean; default_limits_supported: boolean;
  report_files?: number; attachment_files?: number;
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
  const [format, setFormat] = useState<ExportFormat>("zip");
  const [flags, setFlags] = useState(DEFAULT_EXPORT_FLAGS);
  const [range, setRange] = useState<ExportRange>(initialRoots?.length ? "multiple" : item ? "selected" : "workspace");
  const [roots, setRoots] = useState<string[]>(initialRoots ?? []);
  const [query, setQuery] = useState("");
  const [limits, setLimits] = useState(DEFAULT_PACKAGE_LIMITS);
  const [directory, setDirectory] = useState("科研数据包");
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  const [output, setOutput] = useState<Awaited<ReturnType<typeof exportResearch>>>(null);
  const [preview, setPreview] = useState<ExportPreview | null>(null);
  const [incremental, setIncremental] = useState(false);
  const exchange = format === "zip" || format === "directory";
  const splitMarkdown = format === "markdown_objects" || format === "markdown_sections";
  const directoryOutput = format === "directory" || splitMarkdown;
  const scope = incremental ? {roots,update_bodies:true,personal:flags.personal,archived:false}
    : {...flags,history:exchange&&flags.history===true,specifications:exchange&&flags.specifications===true,
      roots:range === "selected" && item ? [item.id] : range === "multiple" ? roots : []};
  const validLimits = validPackageLimits(limits);
  const selectedRoots = new Set(roots);
  const knownRoots = range === "multiple" && !incremental ? new Set(tree.map(({record}) => record.id)) : null;
  const missingRoots = knownRoots ? roots.filter(id => !knownRoots.has(id)) : [];
  const validRange = (!incremental && range === "workspace") || (scope.roots.length > 0 && !missingRoots.length);
  const search = query.trim().toLowerCase();
  const choiceList = range === "multiple" ? [
    ...tree.filter(({record}) => selectedRoots.has(record.id)),
    ...tree.filter(({record}) => !selectedRoots.has(record.id) && label(record).toLowerCase().includes(search)).slice(0, 150),
  ] : [];
  const invalidate = () => { setPreview(null); setOutput(null); };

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
    setFormat(preset.format); setRange(preset.range); setRoots(preset.roots); setQuery("");
    setIncremental(preset.incremental === true);
    setFlags(Object.fromEntries([...EXPORT_FLAGS,...PACKAGE_EXTRAS].map(([key]) => [key, preset.flags[key] === true])));
    setLimits(preset.limits); setDirectory(preset.directory);
    setFailure(""); invalidate();
  }

  async function perform(write: boolean) {
    if (!validRange) return;
    setBusy(true); setFailure("");
    try {
      if (write) {
        const result = await exportResearch(token, format, scope, directoryOutput ? directory : null, limits);
        if (result) setOutput(result);
      } else {
        setPreview(await request(token, "export preview", { scope, limits, ...(splitMarkdown ? {format} : {}) }));
      }
    } catch (error) {
      setFailure(errorText(error));
    } finally { setBusy(false); }
  }
  return <Modal title="导出科研资料" wide onClose={() => { if (!busy) onClose(); }}>
    <label>内置导出配置<select value="" disabled={busy} onChange={event => {
      const preset = BUILT_IN_EXPORTS.find(entry => entry.name === event.target.value);
      if (!preset) return;
      const update = "incremental" in preset;
      if (incremental !== update) {
        setRange(update || initialRoots?.length ? "multiple" : item ? "selected" : "workspace");
        setRoots(update ? item?.kind==="section" ? [item.id] : [] : initialRoots ?? []);
        setQuery(""); setDirectory(update ? "AI 增量更新包" : "科研数据包");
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
        selected={roots} includePersonal={flags.personal===true}
        disabled={busy} onChange={ids=>{setRoots(ids);invalidate();}}/>
    </> : <>
    <label>范围<select value={range} disabled={busy} onChange={event => {
      setRange(event.target.value as ExportRange); invalidate();
    }}>
      {item && <option value="selected">{item.name}</option>}<option value="workspace">整个工作区</option>
      <option value="multiple">选择多个分类、方向或选题</option>
    </select></label>
    {range === "multiple" && <fieldset disabled={busy} className="import-options">
      <label>查找对象<input value={query} onChange={event => setQuery(event.target.value)}/></label>
      <p className="muted">已选 {roots.length} 项</p>
      {!!missingRoots.length && <div>
        <p className="form-error" role="alert">{missingRoots.length} 个预设对象当前不可用。请移除这些对象或重新选择范围。</p>
        <Button onClick={() => {setRoots(roots.filter(id => knownRoots?.has(id))); invalidate();}}>移除不可用对象</Button>
      </div>}
      <div className="export-choices">{choiceList.map(({record}) => <label key={record.id} className="check-field">
        <input type="checkbox" checked={roots.includes(record.id)} onChange={event => {
          setRoots(current => event.target.checked ? [...current, record.id] : current.filter(id => id !== record.id)); invalidate();
        }}/>{label(record)}</label>)}</div>
    </fieldset>}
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
      {FORMATS.filter(([value])=>!incremental||value==="zip"||value==="directory").map(([value, name]) => <option key={value} value={value}>{name}</option>)}
    </select></label>
    {directoryOutput && <label>新目录名称<input value={directory} disabled={busy} onChange={event => setDirectory(event.target.value)}/></label>}
    {!incremental&&<div className="export-options">{(exchange?[...EXPORT_FLAGS,...PACKAGE_EXTRAS]:EXPORT_FLAGS).map(([key, title]) => (
      <label className="check-field" key={key}><input type="checkbox" checked={flags[key]}
        disabled={busy || (key === "asset_bytes" && !flags.attachments)
          || (key === "evaluation_details" && (!flags.evaluations
            || (!splitMarkdown && format !== "markdown" && format !== "html" && format !== "csv")))}
        onChange={event => { setFlags(previous => ({...previous, [key]:event.target.checked})); invalidate(); }}/>{title}</label>
    ))}</div>}
    {exchange && <PackageLimitFields limits={limits} disabled={busy} onChange={value => { setLimits(value); invalidate(); }}/>}
    {preview && <p className="quiet-note">
      {preview.records.toLocaleString()} 条记录 · {splitMarkdown
        ? `${preview.report_files ?? 0} 份 Markdown · ${preview.attachment_files ?? 0} 份附件`
        : `${preview.entries.toLocaleString()} 个包条目`} · {(preview.bytes / 1024).toLocaleString(undefined, { maximumFractionDigits: 1 })} KiB
      {preview.omitted.length > 0 && " · " + preview.omitted.length.toLocaleString() + " 项省略记录"}
      {preview.includes_personal_notes && " · 包含个人笔记"}
      {exchange && ` · 最大单文件 ${(preview.largest_file_bytes / 1024 ** 2).toFixed(2)} MiB`}
    </p>}
    {preview?.history && <p className="quiet-note">
      {preview.history.changes.toLocaleString()} 条修订 · {preview.history.body_versions.toLocaleString()} 份历史正文
      {preview.history.omitted>0 && ` · 排除 ${preview.history.omitted.toLocaleString()} 项历史内容`}
    </p>}
    {preview?.includes_specifications && <p className="muted">包内附带接口说明与 Schema。</p>}
    {exchange && preview && !preview.default_limits_supported && <p className="inline-alert">此范围超过默认导入限额。再次导入时需要显式设置相应限额。</p>}
    {preview?.update_targets&&<div className="export-choices">{preview.update_targets.map(target=><div className="diagnostic-row" key={target.id}>
      <strong>{[target.owner_title,target.title].filter(Boolean).join(" / ")}</strong>
      <small>修订 {target.expect_revision} · {target.expect_body_hash ?? "首次登记正文"}</small>
    </div>)}</div>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {output && <div className="output-result"><Status>已完成导出</Status><p>{output.path}</p>
      {output.index_path && <p>目录索引 {output.index_path} · {output.report_files} 份 Markdown</p>}
      {output.attachment_directory && <p>随行附件 {output.attachment_files} 项 · {output.attachment_directory}</p>}</div>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>{output ? "完成" : "关闭"}</Button>
      {!output && <>
        <Button onClick={() => void perform(false)} disabled={busy || !validRange}>预览范围</Button>
        <Button icon={Download} variant="primary" onClick={() => void perform(true)}
          disabled={busy || !validRange || !preview || (directoryOutput && !directory.trim())}>选择位置并导出</Button>
      </>}
    </div>
  </Modal>;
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

export function WorkspaceMaintenance({workspace, onRestore, onClone, onChanged}: {
  workspace: ActiveWorkspace; onRestore: () => void; onClone: () => void; onChanged: () => void;
}) {
  const [report, setReport] = useState<DoctorReport | null>(null);
  const [plan, setPlan] = useState<RepairPlan | null>(null);
  const [busy, setBusy] = useState("");
  const [failure, setFailure] = useState("");
  const [notice, setNotice] = useState("");
  const token = workspace.token;

  const diagnose = useCallback(async () => {
    setBusy("正在检查工作区"); setFailure("");
    try {
      setReport(await request<DoctorReport>(token, "workspace doctor"));
    } catch (error) {
      setFailure(errorText(error));
    } finally { setBusy(""); }
  }, [token]);

  useEffect(() => {
    if (workspace.recovery_required) void diagnose();
  }, [diagnose, workspace.recovery_required]);

  async function backup() {
    setBusy("正在检查和保存备份"); setFailure(""); setNotice("");
    try {
      const result = await backupWorkspace(token);
      if (result) { setNotice("完整备份已保存到 " + result.path); onChanged(); }
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(""); }
  }

  async function prepare(id: string | null, hash: string | null) {
    setBusy("正在保全故障现场"); setFailure("");
    try {
      const result = await chooseRepair(token, id, hash);
      if (result) setPlan(result);
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(""); }
  }

  async function repair() {
    if (!plan) return;
    setBusy("正在修复工作区"); setFailure(""); setNotice("");
    try {
      const result = await applyRepair(token, plan.recovery_id);
      setReport(result.doctor); setPlan(null);
      if (result.backup.status === "complete") setNotice("修复完成。完整备份已保存到 " + (result.backup.result?.path ?? ""));
      else if (result.backup.status === "failed") setNotice("修复已提交。完整备份未生成，" + (result.backup.error?.message ?? "请检查输出位置"));
      else setNotice("修复已提交。诊断仍有待处理项目。");
      onChanged();
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(""); }
  }

  const journalBlocked = workspace.recovery_required || Boolean(report?.active_journals.length);
  return <section id="workspace-diagnostics" className="surface settings-section">
    <div className="section-title"><h2><HardDrive size={18}/>备份与诊断</h2></div>
    <div className="maintenance-actions">
      <Button icon={ScanLine} onClick={() => void diagnose()} disabled={Boolean(busy)}>诊断工作区</Button>
      <Button icon={Download} onClick={() => void backup()} disabled={Boolean(busy) || journalBlocked}>完整备份</Button>
      <Button icon={ArchiveRestore} onClick={onRestore} disabled={Boolean(busy)}>从备份恢复</Button>
      <Button icon={Copy} onClick={onClone} disabled={Boolean(busy) || journalBlocked}>克隆独立副本</Button>
      {journalBlocked && <Button variant="primary" icon={ClipboardCheck} onClick={() => void prepare(null, null)} disabled={Boolean(busy)}>保全现场并预览处置</Button>}
    </div>
    {busy && <p className="quiet-note" role="status">{busy}</p>}
    {notice && <p className="quiet-note" role="status">{notice}</p>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {report && <div className="diagnostic-results">
      <Status state={report.healthy ? "" : "warning"}>{report.healthy ? "完整性检查通过" : report.issues.length + " 项需要处理"}</Status>
      <p className="muted">已登记正文 {report.registered_bodies.toLocaleString()} · 待补齐附件资产 {report.pending_assets.toLocaleString()}</p>
      {report.issues.map((issue, index) => <div className="diagnostic-row" key={issue.code + index}>
        <div><strong>{issue.message}</strong>{issue.path && <small>{issue.path}</small>}</div>
        {!journalBlocked && ["BODY_MISSING", "BODY_HASH_MISMATCH"].includes(issue.code) && issue.record_id && issue.path && !issue.path.startsWith("history/")
          && <Button onClick={() => void prepare(issue.record_id, null)} disabled={Boolean(busy)}>从历史修复</Button>}
        {!journalBlocked && issue.code === "ASSET_FAULT" && typeof issue.details?.expected_sha256 === "string"
          && <Button onClick={() => void prepare(null, String(issue.details?.expected_sha256))} disabled={Boolean(busy)}>选择恢复文件</Button>}
      </div>)}
    </div>}
    {plan && <Modal title="确认工作区修复" wide onClose={() => { if (!busy) setPlan(null); }}>
      <p className="muted">故障现场副本已保存。点确认后，应用将恢复下列文件，并在诊断通过后生成完整备份。</p>
      <dl className="output-result"><dt>故障现场副本</dt><dd>{plan.capture}</dd><dt>修复后备份</dt><dd>{plan.backup}</dd></dl>
      <div className="repair-paths">{(plan.repair.paths ?? (plan.repair.target ? [plan.repair.target] : [])).map(path => <div className="diagnostic-row" key={path.path}>
        <div><strong>{path.path}</strong><small>当前版本 {path.current ?? "缺失"}</small>
          <small>恢复目标 {path.target ?? "移除本次事务临时文件"}</small></div>
      </div>)}</div>
      {failure && <p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={() => setPlan(null)} disabled={Boolean(busy)}>取消</Button>
        <Button variant="primary" onClick={() => void repair()} disabled={Boolean(busy)}>确认修复</Button></div>
    </Modal>}
  </section>;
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

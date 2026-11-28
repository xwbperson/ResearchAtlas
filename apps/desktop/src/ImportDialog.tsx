import { useState } from "react";
import { Check, FileArchive, FolderOpen } from "lucide-react";
import { chooseImport, DEFAULT_PACKAGE_LIMITS, errorCode, errorText, label, request, type Item, type List, type ResearchTask, type Template, type TreeEntry } from "./api";
import { Button, Modal, Status } from "./components";
import { PackageLimitFields } from "./WorkspaceTools";

type Source = { ticket: string; name: string };
type WireRoot = { local: string } | { id: string };
type PackageRecord = { key: string; id: string | null; kind: string; title: string | null; role: string | null; operation: string;
  current_evaluation_state: "clear" | "selected" | "omitted" };
type PackageDetails = {
  manifest: { title: string; package_type: string; source: {kind: string; task_id?: string}; roots: WireRoot[]; source_workspace_id: string | null };
  records: PackageRecord[];
  only_create: boolean;
  total_bytes: number;
};
type ImportOutcome = {record_key: string; kind: string; action: string; differences: string[]; selectable_fields: string[]};
type Preview = { plan: string; report: {intent: string; records: ImportOutcome[]; omitted: unknown[]; asset_changes: string[]; inferred_links: unknown[]; additional_changes: unknown[]} };
type TemplateMapping = {id: string; version: number};
function mountRole(details: PackageDetails): "direction" | "branch" | null {
  const {package_type, roots} = details.manifest;
  if (package_type === "topic") return "direction";
  if (package_type === "direction" && roots.some(root => "id" in root && !details.records.some(row=>row.id===root.id))) {
    return "direction";
  }
  if (package_type === "selection") {
    const byKey = new Map(details.records.map(row=>[row.key,row]));
    const byId = new Map(details.records.filter(row=>row.id).map(row=>[row.id,row]));
    const kinds = new Set(roots.map(root=>("local" in root ? byKey.get(root.local) : byId.get(root.id))?.kind));
    if (kinds.has("topic")) return kinds.has("category") || kinds.has(undefined) ? null : "direction";
  }
  return package_type === "update" ? null : "branch";
}

export const OUTCOMES: Record<string, string> = {
  create: "新增", reuse: "保留并复用本地记录", update: "更新", merge: "快照合并", already_applied: "已导入", skip: "跳过",
};

export function ImportDialog({token, tree, expectedTaskId, context, onClose, onChanged}: {
  token: string; tree: TreeEntry[]; expectedTaskId?: string; context?: Item;
  onClose: () => void; onChanged: () => void;
}) {
  const [source, setSource] = useState<Source | null>(null);
  const [details, setDetails] = useState<PackageDetails | null>(null);
  const [parent, setParent] = useState("");
  const [portable, setPortable] = useState(false);
  const [selectedRoots, setSelectedRoots] = useState<string[]>([]);
  const [adoptTemplate, setAdoptTemplate] = useState(false);
  const [adoptEvaluation, setAdoptEvaluation] = useState(false);
  const [ready, setReady] = useState<{ plan: Preview; options: Record<string, unknown> } | null>(null);
  const [summary, setSummary] = useState<Preview["report"] | null>(null);
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState("");
  const [mapping, setMapping] = useState<Record<string, string>>({});
  const [missing, setMissing] = useState<string | null>(null);
  const [externalItems, setExternalItems] = useState<Item[]>([]);
  const [limits, setLimits] = useState(DEFAULT_PACKAGE_LIMITS);
  const [task, setTask] = useState<ResearchTask | null>(null);
  const [taskError, setTaskError] = useState("");
  const [skip, setSkip] = useState<string[]>([]);
  const [skipQuery, setSkipQuery] = useState("");
  const [rename, setRename] = useState<Record<string, string>>({});
  const [merge, setMerge] = useState<Record<string, string[]>>({});
  const [decisions, setDecisions] = useState<ImportOutcome[]>([]);
  const [templateMap, setTemplateMap] = useState<Record<string, TemplateMapping>>({});
  const [templateConflict, setTemplateConflict] = useState<{key: string; templates: Template[]} | null>(null);
  const [personal, setPersonal] = useState<string[]>([]);
  const [personalConflict, setPersonalConflict] = useState<string | null>(null);
  const recordByKey = new Map(details?.records.map(record => [record.key, record]));
  const internalIds = new Set(details?.records.map(record => record.id));
  const externalRoots = details?.manifest.roots.flatMap(root => "id" in root && !internalIds.has(root.id) ? [root.id] : []) ?? [];
  const type = details?.manifest.package_type;
  const sourceTask = Boolean(details?.manifest.source.task_id);
  const sourceSnapshot = details?.records.some(record => record.operation === "snapshot");
  const parentRole = details && mountRole(details);
  const topicScope = parentRole === "direction";
  const allPlaces = tree.filter(({ record }) => record.kind === "category");
  const candidates = allPlaces.filter(({record}) => record.fields.role === parentRole);
  const returning = sourceTask && !portable;
  const scopeRows = details?.records.filter(record => record.role === "direction" || record.kind === "topic") ?? [];
  const clearChoices = scopeRows.filter(record => record.operation === "snapshot" && record.current_evaluation_state === "clear").length;
  const omittedChoices = scopeRows.filter(record => record.operation === "snapshot" && record.current_evaluation_state === "omitted").length;

  async function choose(directory?: boolean) {
    setBusy("正在读取数据包");
    setFailure("");
    try {
      const selected = directory === undefined ? source : await chooseImport(token, directory);
      if (!selected) return;
      setSource(selected); setDetails(null); setReady(null); setSummary(null);
      setSelectedRoots([]); setPortable(false); setParent(""); setMapping({}); setMissing(null);
      setAdoptTemplate(false); setAdoptEvaluation(false);
      setSkip([]); setSkipQuery(""); setRename({}); setMerge({}); setDecisions([]); setTemplateMap({}); setTemplateConflict(null);
      setPersonal([]); setPersonalConflict(null); setTask(null); setTaskError(""); setExternalItems([]);
      const result = await request<PackageDetails>(token, "import inspect", { ticket: selected.ticket, limits });
      if (expectedTaskId && result.manifest.source.task_id !== expectedTaskId) {
        setFailure("所选结果包与当前任务 ID 不匹配。"); return;
      }
      if (context && context.kind!=="section" && result.manifest.package_type !== "workspace_exchange") {
        const role = mountRole(result);
        const place = [context.id, context.scope_id].find(id=>allPlaces.some(({record})=>record.id===id && record.fields.role===role));
        if (place) setParent(place);
      }
      setDetails(result);
      if (result.manifest.source.task_id) {
        try { setTask(await request<ResearchTask>(token, "task get", {id: result.manifest.source.task_id})); }
        catch (error) { setTaskError(errorText(error)); }
      }
    } catch (error) {
      setFailure(errorText(error));
    } finally {
      setBusy("");
    }
  }

  async function preview() {
    if (!source || !details) return;
    setBusy("正在生成导入预览");
    setFailure(""); setReady(null);
    try {
      const links = returning ? {} : Object.fromEntries(Object.entries(mapping).filter(([, value]) => value));
      if (!returning && parent) for (const root of externalRoots) if (!links[root]) links[root] = parent;
      const options = {
        ticket: source.ticket,
        intent: portable ? "portable-create" : null,
        target_parent_id: returning || externalRoots.length > 0 ? null : parent || null,
        external_map: links,
        selected_roots: selectedRoots.length ? selectedRoots : null,
        adopt_content_template: !returning && adoptTemplate,
        adopt_current_evaluation: !returning && adoptEvaluation,
        skip_records: skip,
        rename: returning ? {} : Object.fromEntries(Object.entries(rename).filter(([, title]) => title.trim())),
        snapshot_fields: returning ? {} : merge,
        template_map: returning ? {} : templateMap,
        allow_personal_updates: returning ? [] : personal,
        limits,
      };
      const plan = await request<Preview>(token, "import preview", options);
      setReady({plan, options});
      setDecisions(plan.report.records.filter(record => record.selectable_fields.length > 0 || (record.action === "reuse" && details.only_create)));
      setMissing(null);
      setTemplateConflict(null); setPersonalConflict(null);
    } catch (error) {
      setFailure(errorText(error));
      if (error && typeof error === "object" && "details" in error && error.details && typeof error.details === "object") {
        const detail = error.details;
        if (errorCode(error) === "TARGET_MAPPING_REQUIRED" && "source_id" in detail) {
          setMissing(String(detail.source_id));
          try {
            const kinds = ["reference", "resource", "section", "attachment"];
            const rows = await Promise.all(kinds.map(kind => request<List<Item>>(token, "record list", {kind, limit: 500})));
            setExternalItems(rows.flatMap(row => row.items));
          } catch { setExternalItems([]); }
        }
        if (errorCode(error) === "TEMPLATE_CONFLICT" && "record_key" in detail) {
          try { setTemplateConflict({key: String(detail.record_key), templates: await request<Template[]>(token, "template list")}); }
          catch (failure) { setFailure(errorText(failure)); }
        }
        if (errorCode(error) === "PERSONAL_UPDATE_REQUIRED" && "id" in detail) setPersonalConflict(String(detail.id));
      }
    } finally {
      setBusy("");
    }
  }

  async function apply() {
    if (!ready) return;
    setBusy("正在提交导入"); setFailure("");
    try {
      const result = await request<{data: {report: Preview["report"]}}>(token, "import apply", {
        ...ready.options, plan: ready.plan.plan, operation_id: crypto.randomUUID(),
      });
      setSummary(result.data.report); setReady(null); onChanged();
    } catch (error) {
      setFailure(errorText(error)); setReady(null);
    } finally { setBusy(""); }
  }

  const shown = summary ?? ready?.plan.report;
  const allowedParent = parentRole !== null && (!sourceTask || portable);
  return <Modal title="导入科研数据" wide onClose={() => { if (!busy) onClose(); }}>
    {context&&<p className="muted">从「{label(context)}」打开导入</p>}
    <div className="import-files">
      <Button icon={FileArchive} onClick={() => void choose(false)} disabled={!!busy}>选择 ZIP</Button>
      <Button icon={FolderOpen} onClick={() => void choose(true)} disabled={!!busy}>选择目录包</Button>
      {source && <span className="muted">{source.name}</span>}
      {source && !details && <Button onClick={() => void choose()} disabled={!!busy}>按当前限额读取</Button>}
    </div>
    {!summary && <PackageLimitFields limits={limits} disabled={!!busy} onChange={value => {
      setLimits(value); setDetails(null); setReady(null);
    }}/>}
    {details && <div className="import-details">
      <h3>{details.manifest.title}</h3>
      <p className="muted">{details.records.length.toLocaleString()} 条记录 · {(details.total_bytes / 1024).toLocaleString(undefined, { maximumFractionDigits: 1 })} KiB</p>
      {!summary && <fieldset disabled={!!busy} className="import-options">
        {sourceTask && details.only_create && !expectedTaskId && (
          <label className="check-field"><input type="checkbox" checked={portable} onChange={event => {
            setPortable(event.target.checked); setReady(null);
          }}/> 作为普通新增包导入</label>
        )}
        {returning && <div className="output-result">
          <strong>原任务 {details.manifest.source.task_id}</strong>
          <p>来源工作区 {details.manifest.source_workspace_id ?? "未声明"}</p>
          {task && <p>{task.payload.target.title} · 可新增 {task.payload.scope.create_rules.map(rule => rule.kind).join("、") || "无"}
            {task.payload.scope.topic_limit !== null && ` · 选题上限 ${task.payload.scope.topic_limit}`}
            {` · 授权更新 ${Object.keys(task.payload.scope.update_rules).length} 个板块`}
            {task.status !== "open" && " · 任务已关闭或取消"}</p>}
          {taskError && <p className="form-error">{taskError}</p>}
        </div>}
        {allowedParent && <label>{topicScope ? "目标方向" : "挂载到普通分类"}<select value={parent} onChange={event => {
          setParent(event.target.value); setReady(null);
        }}>
          <option value="">{topicScope ? "依据包内容或显式映射" : "保留包内层级，根记录可直接挂在工作区"}</option>
          {candidates.map(({record, depth}) => <option key={record.id} value={record.id}>{"　".repeat(Math.min(depth, 6))}{label(record)}</option>)}
        </select></label>}
        {missing && !returning && <label>为来源 ID {missing} 选择本地记录<select value={mapping[missing] ?? ""}
          onChange={event => { setMapping(previous => ({ ...previous, [missing]: event.target.value })); setReady(null); }}>
          <option value="">请选择本地目标</option>
          {allPlaces.map(({record}) => <option key={record.id} value={record.id}>{label(record)}</option>)}
          {tree.filter(({record}) => record.kind === "topic").map(({record}) => <option key={record.id} value={record.id}>{label(record)} · 选题</option>)}
          {externalItems.map(record => <option key={record.id} value={record.id}>{label(record)} · {record.kind}</option>)}
        </select></label>}
        {type === "field" && <details><summary>选择部分方向</summary>
          {details.records.filter(record => record.role === "direction").map(record =>
            <label key={record.key} className="check-field"><input type="checkbox" checked={selectedRoots.includes(record.key)}
              onChange={event => {
                setSelectedRoots(current => event.target.checked ? [...current, record.key] : current.filter(key => key !== record.key));
                setReady(null);
              }}/>{record.title ?? record.key}</label>)}</details>}
        {sourceSnapshot && !returning && <>
          <label className="check-field"><input type="checkbox" checked={adoptTemplate} onChange={event => {
            setAdoptTemplate(event.target.checked); setReady(null);
          }}/> 采用来源内容模板</label>
          <label className="check-field"><input type="checkbox" checked={adoptEvaluation} onChange={event => {
            setAdoptEvaluation(event.target.checked); setReady(null);
          }}/> 采用来源的当前评估选择</label>
          {(clearChoices > 0 || omittedChoices > 0) && <p className="muted">来源明确清空 {clearChoices} 项 · 来源省略当前选择 {omittedChoices} 项</p>}
        </>}
        {templateConflict && !returning && <label>来源模板 {templateConflict.key} 映射到本地等价版本
          <select value={templateMap[templateConflict.key] ? `${templateMap[templateConflict.key]?.id}/${templateMap[templateConflict.key]?.version}` : ""}
            onChange={event => {
              const selected = templateConflict.templates.find(template => `${template.id}/${template.version}` === event.target.value);
              if (selected) setTemplateMap(current => ({...current, [templateConflict.key]: {id: selected.id, version: selected.version}}));
              setReady(null);
            }}>
            <option value="">请选择</option>{templateConflict.templates.map(template => <option key={`${template.id}/${template.version}`} value={`${template.id}/${template.version}`}>{template.title} v{template.version}</option>)}
          </select></label>}
        {personalConflict && !returning && <label className="check-field"><input type="checkbox" checked={personal.includes(personalConflict)}
          onChange={event => { setPersonal(current => event.target.checked ? [...current, personalConflict] : current.filter(id => id !== personalConflict)); setReady(null); }}/>允许更新此个人板块 {personalConflict}</label>}
        <details><summary>排除指定记录{skip.length ? `（${skip.length}）` : ""}</summary>
          <label>查找记录<input value={skipQuery} onChange={event => setSkipQuery(event.target.value)}/></label>
          <div className="export-choices">{details.records.filter(record => skip.includes(record.key) ||
            `${record.key} ${record.title ?? ""}`.toLowerCase().includes(skipQuery.trim().toLowerCase())).slice(0, 100).map(record =>
            <label key={record.key} className="check-field"><input type="checkbox" checked={skip.includes(record.key)}
              onChange={event => {setSkip(current => event.target.checked ? [...current, record.key] : current.filter(key => key !== record.key)); setReady(null);}}/>
              {record.title || record.key} · {record.kind}</label>)}</div>
        </details>
        {!returning && decisions.length > 0 && <details><summary>处理预览中的差异</summary>
          {decisions.slice(0, 100).map(record => <div key={record.record_key} className="output-result">
            <strong>{recordByKey.get(record.record_key)?.title ?? record.record_key}</strong>
            {record.selectable_fields.map(field => <label key={field} className="check-field"><input type="checkbox" checked={Boolean(merge[record.record_key]?.includes(field))}
              onChange={event => {setMerge(current => ({...current, [record.record_key]: event.target.checked ? [...(current[record.record_key] ?? []), field] : (current[record.record_key] ?? []).filter(value => value !== field)})); setReady(null);}}/>采用来源 {field}</label>)}
            {details.only_create && ["category", "topic", "reference", "resource"].includes(record.kind) &&
              <label>新名称（另建）<input value={rename[record.record_key] ?? ""} onChange={event => {setRename(current => ({...current, [record.record_key]: event.target.value})); setReady(null);}}/></label>}
          </div>)}
        </details>}
      </fieldset>}
    </div>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {busy && <p role="status" className="quiet-note">{busy}</p>}
    {shown && <section className="import-preview" aria-label="导入影响">
      <h3>{summary ? "导入已提交" : "变更预览"}</h3>
      <div className="import-counts">
        {Object.entries(OUTCOMES).map(([key, name]) => {
          const count = shown.records.filter(record => record.action === key).length;
          return count ? <span className="tag" key={key}>{name} {count.toLocaleString()}</span> : null;
        })}
        {shown.asset_changes.length > 0 && <span className="tag">资产登记或补齐 {shown.asset_changes.length}</span>}
        {shown.inferred_links.length > 0 && <span className="tag">补齐正文引用关系 {shown.inferred_links.length}</span>}
        {shown.omitted.length > 0 && <span className="tag">未带入 {shown.omitted.length}</span>}
      </div>
      <ul>{shown.records.slice(0, 100).map(record => <li key={record.record_key}>
        <strong>{recordByKey.get(record.record_key)?.title ?? record.record_key}</strong>
        <span>{OUTCOMES[record.action] ?? record.action}</span>
        {record.differences.length > 0 && <small>差异字段 {record.differences.join("、")}</small>}
      </li>)}</ul>
      {shown.records.length > 100 && <p className="muted">这里显示前 100 条记录。</p>}
      {summary && <Status>当前工作区已更新</Status>}
    </section>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={!!busy}>{summary ? "完成" : "关闭"}</Button>
      {details && !summary && <Button onClick={() => void preview()} disabled={!!busy}>预览变更</Button>}
      {ready && <Button icon={Check} variant="primary" onClick={() => void apply()} disabled={!!busy}>确认导入</Button>}
    </div>
  </Modal>;
}

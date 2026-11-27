import { lazy, Suspense, useEffect, useMemo, useState } from "react";
import { ArchiveRestore, ArrowRight, BookOpen, CircleDot, Clipboard, Compass, Copy, Database, FileText, Folder, FolderOpen, GitFork, HardDrive, History, Layers, Plus, RefreshCw, Search, Sparkles, Target } from "lucide-react";
import { decisionStatus, errorText, exportResearch, field, itemType, label, openResearchLink, request, researchStatus, words, type ActiveWorkspace, type BatchResult, type Item, type List, type Markdown, type RecentWorkspace, type SearchHit, type Template, type TreeEntry } from "./api";
import { Button, Empty, Modal } from "./components";
import { Links, Sections } from "./Library";
import type { NavigationGuard } from "./Editor";
import { ResearchPreferences, WorkspaceMaintenance } from "./WorkspaceTools";
import { PromptPreview, TaskHistory } from "./ResearchActions";
import { ComparisonDialog, displayScore, type EvaluationOverview } from "./Evaluation";
import { filterEvaluations, type EvaluationFilters } from "./evaluationFilters";
import { TrashDialog } from "./RecordManagement";
import { AttachmentReclaimDialog } from "./AttachmentTools";
import { EditTemplateVersion } from "./TemplateTools";
import { WorkspacePresets } from "./WorkspacePresets";
import { BibliographyExport, BibliographyImport } from "./BibliographyDialogs";
import { ExchangeHistory } from "./ExchangeHistory";
import { InterfaceSettings } from "./InterfacePreferences";
import { About } from "./About";

const Editor = lazy(() => import("./Editor").then(module => ({ default: module.Editor })));

export function Welcome({ rows, onOpen, onRecent, onCreate, onRestore }: {
  rows: RecentWorkspace[]; onOpen: () => void; onRecent: (path: string) => void; onCreate: () => void; onRestore: () => void;
}) {
  return <main className="welcome">
    <div className="welcome-content">
      <span className="welcome-mark"><Compass size={47} strokeWidth={1.25}/></span>
      <h1>个人科研选题库</h1>
      <p>把科研方向、候选选题和调研证据保存在一个本地工作区。</p>
      <div className="welcome-actions">
        <Button variant="primary" icon={Plus} onClick={onCreate}>新建工作区</Button>
        <Button icon={FolderOpen} onClick={onOpen}>打开工作区</Button>
        <Button icon={ArchiveRestore} variant="ghost" onClick={onRestore}>从备份恢复</Button>
      </div>
      {rows.length > 0 && <section className="recent">
        <h2>最近工作区</h2>
        {rows.map(row => <button type="button" className="recent-row" key={row.path} onClick={() => onRecent(row.path)}>
          <Folder size={18}/><span><strong>{row.name}</strong><small title={row.path}>{row.path.replace(/^\\\\\?\\/, "")}</small></span>
          <ArrowRight size={17}/>
        </button>)}
      </section>}
    </div>
    <div className="welcome-side" aria-hidden="true">
      <span className="atlas-orbit atlas-orbit-outer" /><span className="atlas-orbit atlas-orbit-inner" />
      <span className="atlas-axis atlas-axis-horizontal" /><span className="atlas-axis atlas-axis-vertical" />
      <span className="atlas-point atlas-point-center" /><span className="atlas-point atlas-point-north" />
      <span className="atlas-point atlas-point-east" /><span className="atlas-point atlas-point-west" />
    </div>
  </main>;
}

export function Home({ workspace, tree, onLibrary, onReferences, onSelect, onMap }: {
  workspace: ActiveWorkspace; tree: TreeEntry[]; onLibrary: () => void; onReferences: () => void;
  onSelect: (item: Item) => void; onMap: () => void;
}) {
  const directions = tree.filter(({ record }) => record.fields.role === "direction");
  const recent = tree.map(({ record }) => record).sort((left, right) => right.updated_at.localeCompare(left.updated_at)).slice(0, 6);
  const priorities = tree.filter(({ record }) => record.fields.decision_status === "prioritized");
  return <main className="general-page home-page">
    <div className="home-header">
      <div><div className="type-label">工作区首页</div><h1>{workspace.info.name}</h1>
        <p>从研究方向入手，用证据和可行性判断推进具体选题。</p></div>
      <Button variant="primary" icon={Compass} onClick={onLibrary}>打开选题库</Button>
    </div>
    <div className="stat-grid">
      <button type="button" onClick={onLibrary}><span><Target size={19}/> 选题方向</span><strong>{directions.length.toLocaleString()}</strong><ArrowRight size={17}/></button>
      <button type="button" onClick={onLibrary}><span><FileText size={19}/> 具体选题</span><strong>{workspace.info.topic_count.toLocaleString()}</strong><ArrowRight size={17}/></button>
      <button type="button" onClick={onReferences}><span><BookOpen size={19}/> 参考文献</span><strong>{workspace.info.reference_count.toLocaleString()}</strong><ArrowRight size={17}/></button>
    </div>
    <div className="home-grid">
      <section className="surface">
        <div className="section-title"><h2>最近更新</h2><CircleDot size={16}/></div>
        {recent.length ? recent.map(item => <button type="button" className="recent-row" key={item.id} onClick={() => onSelect(item)}>
          <FileText size={17}/><span><strong>{label(item)}</strong><small>{itemType(item)}</small></span>
          <ArrowRight size={16}/>
        </button>) : <Empty icon={Compass} title="还没有调研记录"
          action={<Button variant="primary" icon={Plus} onClick={onLibrary}>建立分类</Button>}>
          添加一个普通分类，再创建该领域下的选题方向。
        </Empty>}
      </section>
      <section className="surface">
        <div className="section-title"><h2>优先选题</h2><Target size={17}/></div>
        {priorities.length ? priorities.slice(0, 6).map(({record}) => <button type="button" className="recent-row" key={record.id} onClick={() => onSelect(record)}>
          <Target size={17}/><span><strong>{label(record)}</strong><small>优先研究</small></span><ArrowRight size={16}/>
        </button>) : <p className="quiet-note">在具体选题的属性中将决策状态设为「优先研究」，即可在这里查看。</p>}
        <Button icon={GitFork} variant="ghost" onClick={onMap}>浏览科研地图</Button>
      </section>
    </div>
  </main>;
}

export function Catalogue({ token, group, selected, sectionId, epoch, guard, tree, onError, onChanged }: {
  token: string; group: "reference" | "prompt"; selected: string | null; sectionId: string | null; epoch: number; guard: NavigationGuard; tree: TreeEntry[];
  onError: (error: unknown) => void; onChanged: () => void;
}) {
  const [records, setRecords] = useState<Item[] | null>(null);
  const [cursor, setCursor] = useState<string | null>(null);
  const [active, setActive] = useState<Item | null>(null);
  const [adding, setAdding] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const [history, setHistory] = useState(false);
  const [query, setQuery] = useState("");
  const [editing, setEditing] = useState(false);
  const [attachments, setAttachments] = useState(false);
  const [bibliography, setBibliography] = useState<"import" | "export" | null>(null);
  const Icon = group === "reference" ? BookOpen : Sparkles;
  const name = group === "reference" ? "参考文献" : "提示词";
  useEffect(() => { if (sectionId) setAttachments(false); }, [sectionId]);
  useEffect(() => {
    let running = true;
    const timer = window.setTimeout(() => { void readCatalogue(token, group, query).then(page => {
      if (!running) return;
      setRecords(page.items); setCursor(page.next_cursor);
      setActive(previous => page.items.find(record => record.id === (selected ?? previous?.id)) ?? previous);
    }).catch(error => { if (running) onError(error); }); }, query.trim() ? 160 : 0);
    return () => { running = false;window.clearTimeout(timer); };
  }, [token, group, query, epoch, selected, onError]);
  useEffect(() => {
    if (!selected) return;
    let running = true;
    void request<Item>(token, "record get", { id: selected }).then(item => {
      if (running && item.kind === group) setActive(item);
    }).catch(error => { if (running) onError(error); });
    return () => { running = false; };
  }, [token, selected, group, onError]);

  async function more() {
    if (!cursor) return;
    try {
      const page = await readCatalogue(token, group, query, cursor);
      setRecords(previous => [...previous ?? [], ...page.items]); setCursor(page.next_cursor);
    } catch (error) { onError(error); }
  }

  async function duplicatePrompt(item: Item) {
    if (guard.current && !await guard.current()) return;
    try {
      const source = await request<Markdown>(token, "prompt get", {id: item.id});
      if (source.body === null) throw new Error("原提示词无法读取");
      const result = await request<BatchResult>(token, "prompt create", {
        fields: {...source.record.fields, title: label(source.record) + "（副本）", group: "自定义"}, body: source.body,
      });
      const created = result.data.results[0];
      if (created) { setActive(created); onChanged(); }
    } catch (error) { onError(error); }
  }

  async function openBibliography(mode: "import" | "export") {
    if (!guard.current || await guard.current()) setBibliography(mode);
  }

  return <main className="general-page catalogue">
    <header className="page-header"><div><h1>{name}库</h1></div>
      <div className="page-actions">
        {group === "prompt" && <Button icon={History} onClick={() => setHistory(true)}>调研任务历史</Button>}
        {group === "reference" && <>
          <Button onClick={() => void openBibliography("import")}>批量导入文献</Button>
          <Button onClick={() => void openBibliography("export")}>导出文献</Button>
        </>}
        <Button icon={Plus} variant="primary" onClick={() => setAdding(true)}>新建{name}</Button>
      </div>
    </header>
    <div className="catalogue-grid">
      <div className="surface catalogue-list">
        <div className="toolbar"><Search size={16}/><input aria-label={"搜索" + name} placeholder={group === "reference" ? "标题、作者、DOI 或年份" : "搜索提示词"}
          value={query} onChange={event => {setQuery(event.target.value);setCursor(null);}}/></div>
        {records?.map(item => <button type="button" className={"recent-row" + (active?.id === item.id ? " selected" : "")}
          key={item.id} onClick={() => { void (async () => {
            if (!guard.current || await guard.current()) {setActive(item);setAttachments(false);}
          })(); }}>
          <Icon size={17}/><span><strong>{label(item)}</strong><small>{group === "reference" ? field(item, "doi", "未登记 DOI") : field(item, "group", "提示词")}</small></span>
          <ArrowRight size={15}/>
        </button>)}
        {records?.length === 0 && <Empty icon={Icon} title={query ? "未找到匹配记录" : "还没有" + name} />}
        {cursor && <Button onClick={() => void more()}>加载更多</Button>}
      </div>
      <div className="surface catalogue-detail">
        {active ? group === "reference" ? <>
          <div className="section-title"><h2>{label(active)}</h2>
            <Button onClick={() => void (async () => {if (!guard.current || await guard.current()) setEditing(true);})()}>编辑文献属性</Button></div>
          <dl className="metadata-grid">
            <div><dt>作者</dt><dd>{words(active,"authors").join("、") || "未填写"}</dd></div>
            <div><dt>出版年份</dt><dd>{String(active.fields.year ?? "未填写")}</dd></div>
            <div><dt>DOI</dt><dd>{field(active, "doi", "未填写")}</dd></div>
          </dl>
          {field(active, "abstract") && <p className="quiet-note">{field(active, "abstract")}</p>}
          {field(active, "url") && <Button icon={ArrowRight} onClick={() => void openResearchLink(field(active, "url")).catch(onError)}>打开来源</Button>}
          <Button onClick={() => void (async () => {if (!guard.current || await guard.current()) setAttachments(value => !value);})()}>
            {attachments ? "返回阅读笔记" : "文献附件"}</Button>
          {attachments ? <Links key={active.id} token={token} owner={active} types={["attachment"]} epoch={epoch} guard={guard}
            onChanged={onChanged} onError={onError}/>
            : <Sections key={active.id} token={token} owner={active} chosen={selected === active.id ? sectionId : null} epoch={epoch} guard={guard}
              onChanged={onChanged} onError={onError}/>}
        </> : <>
          <div className="page-actions catalogue-actions">
            {active.source === "builtin" && <Button icon={Copy} onClick={() => void duplicatePrompt(active)}>复制为自定义模板</Button>}
            <Button icon={Clipboard} onClick={() => setPreviewing(true)}>预览和复制提示词</Button>
          </div>
          <Suspense fallback={<div className="muted">正在加载编辑器</div>}>
            <Editor key={active.id} token={token} item={active} guard={guard} onSaved={onChanged} />
          </Suspense>
        </> : <Empty icon={Icon} title={records ? "选择一条记录" : "正在读取记录"} />}
      </div>
    </div>
    {adding && <AddCatalogue token={token} group={group} onClose={() => setAdding(false)}
      onCreated={item => { setAdding(false); setActive(item); onChanged(); }}/>}
    {editing && active?.kind === "reference" && <EditReference token={token} item={active}
      onClose={() => setEditing(false)} onSave={item => {setActive(item);setEditing(false);onChanged();}}/>}
    {previewing && active && group === "prompt" && <PromptPreview token={token} prompt={active} onClose={() => setPreviewing(false)}/>}
    {history && <TaskHistory token={token} tree={tree} onClose={() => setHistory(false)} onChanged={onChanged}/>}
    {bibliography === "import" && <BibliographyImport token={token} onClose={() => setBibliography(null)} onChanged={onChanged}/>}
    {bibliography === "export" && <BibliographyExport token={token} rows={records ?? []} active={active} onClose={() => setBibliography(null)}/>}
  </main>;
}

async function readCatalogue(token: string, group: "reference" | "prompt", query: string, cursor?: string): Promise<List<Item>> {
  if (!query.trim()) return request<List<Item>>(token, group + " list", {limit: 100, cursor});
  const result = await request<List<SearchHit>>(token, "search query", {kind: group, query, limit: 100, cursor});
  return {items: result.items.map(hit => hit.record), next_cursor: result.next_cursor};
}

function EditReference({token, item, onClose, onSave}: {token: string; item: Item; onClose: () => void; onSave: (record: Item) => void}) {
  const [fields, setFields] = useState({title: label(item), authors: words(item, "authors").join("\n"), year: String(item.fields.year ?? ""),
    doi: field(item,"doi"), url: field(item,"url"), abstract: field(item,"abstract"), reading_status: field(item,"reading_status","unread"),
    verification_status: field(item,"verification_status","unverified")});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const change = (key: keyof typeof fields, value: string) => setFields(current => ({...current,[key]:value}));
  async function save() {
    setBusy(true);setError("");
    try {
      const result = await request<BatchResult>(token,"reference update", {id:item.id,expect_revision:item.revision,
        fields:{...fields,title:fields.title.trim(),authors:fields.authors.split(/\r?\n/).map(text=>text.trim()).filter(Boolean),
          year:fields.year ? Number(fields.year) : null,doi:fields.doi.trim() || null,url:fields.url.trim() || null,abstract:fields.abstract.trim() || null}});
      const saved = result.data.results[0];
      if (!saved) throw new Error("更新结果缺少文献");
      onSave(saved);
    } catch (failure) { setError(errorText(failure)); }
    finally { setBusy(false); }
  }
  return <Modal title="编辑文献属性" wide onClose={() => {if (!busy) onClose();}}>
    <form onSubmit={event => {event.preventDefault();void save();}}>
      <label>标题<input required value={fields.title} onChange={event => change("title",event.target.value)} autoFocus/></label>
      <div className="form-columns">
        <label>作者（每行一人）<textarea rows={3} value={fields.authors} onChange={event => change("authors",event.target.value)}/></label>
        <label>出版年份<input type="number" min={1} max={9999} value={fields.year} onChange={event => change("year",event.target.value)}/></label>
        <label>DOI<input value={fields.doi} onChange={event => change("doi",event.target.value)}/></label>
        <label>来源网址<input type="url" value={fields.url} onChange={event => change("url",event.target.value)}/></label>
        <label>阅读状态<select value={fields.reading_status} onChange={event => change("reading_status",event.target.value)}>
          <option value="unread">未读</option><option value="reading">阅读中</option><option value="read">已读</option></select></label>
        <label>核验状态<select value={fields.verification_status} onChange={event => change("verification_status",event.target.value)}>
          <option value="unverified">待核验</option><option value="partially_verified">部分核验</option><option value="verified">已核验</option></select></label>
      </div>
      <label>摘要<textarea value={fields.abstract} onChange={event => change("abstract",event.target.value)} rows={4}/></label>
      {error && <p className="form-error" role="alert">{error}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
        <Button variant="primary" type="submit" disabled={busy || !fields.title.trim()}>保存文献</Button></div>
    </form>
  </Modal>;
}

function AddCatalogue({ token, group, onClose, onCreated }: {token: string; group: "reference" | "prompt";
  onClose: () => void; onCreated: (item: Item) => void;
}) {
  const [title, setTitle] = useState("");
  const [extra, setExtra] = useState("");
  const [type, setType] = useState("article");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const [duplicate,setDuplicate]=useState<Item|null>(null);
  const reference = group === "reference";
  async function create() {
    setBusy(true); setFailure("");
    try {
      const fields = reference ? { title, doi: extra.trim() || null, type }
        : { title, applicable_to: ["direction", "topic"], output_mode: "markdown", group: "自定义", variables: [] };
      if(reference&&extra.trim()){
        const existing=await request<Item|null>(token,"reference duplicate",{fields});
        if(existing){setDuplicate(existing);return;}
      }
      const result = await request<BatchResult>(token, group + " create", { fields, body: reference ? null : extra });
      const record = result.data.results[0];
      if (!record) throw new Error("创建结果缺少对象");
      onCreated(record);
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(false); }
  }
  return <Modal title={reference ? "新建参考文献" : "新建提示词"} onClose={onClose}>
    <form onSubmit={event => { event.preventDefault(); void create(); }}>
      <label>标题<input value={title} onChange={event => setTitle(event.target.value)} autoFocus required/></label>
      {reference ? <>
        <label>类型<select value={type} onChange={event => setType(event.target.value)}>
          <option value="article">期刊论文</option><option value="conference">会议论文</option>
          <option value="preprint">预印本</option><option value="book">书籍</option>
          <option value="standard">标准</option><option value="thesis">学位论文</option>
          <option value="report">报告</option><option value="other">其他</option>
        </select></label>
        <label>DOI<input value={extra} onChange={event => {setExtra(event.target.value);setDuplicate(null);}} /></label>
        {duplicate&&<div className="output-result"><p>工作区已有同 DOI 文献。</p>
          <Button onClick={()=>onCreated(duplicate)}>复用 {label(duplicate)}</Button></div>}
      </> : <label>提示词 Markdown<textarea rows={6} value={extra} onChange={event => setExtra(event.target.value)} required /></label>}
      {failure && <p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose}>取消</Button><Button type="submit" variant="primary" disabled={busy}>创建</Button></div>
    </form>
  </Modal>;
}

export function Evaluations({token, workspaceId, tree, epoch, onSelect}: {
  token: string; workspaceId: string; tree: TreeEntry[]; epoch: number; onSelect: (item: Item) => void;
}) {
  const [scope, setScope] = useState<"direction" | "topic">("direction");
  const [query, setQuery] = useState("");
  const [rating, setRating] = useState("all");
  const [category, setCategory] = useState("");
  const [status, setStatus] = useState("");
  const [decision, setDecision] = useState("");
  const [attention, setAttention] = useState("");
  const [verification, setVerification] = useState("");
  const [template, setTemplate] = useState("");
  const [minimum, setMinimum] = useState("");
  const [maximum, setMaximum] = useState("");
  const [updatedAfter, setUpdatedAfter] = useState("");
  const [includeArchived, setIncludeArchived] = useState(false);
  const [archivedTree, setArchivedTree] = useState<TreeEntry[] | null>(null);
  const [columns, setColumns] = useState<string[]>(["category", "status", "updated"]);
  const [nameWidth, setNameWidth] = useState(235);
  const [order, setOrder] = useState("title");
  const [overview, setOverview] = useState<EvaluationOverview[]>([]);
  const [failure, setFailure] = useState("");
  const [loading, setLoading] = useState(false);
  const [chosen, setChosen] = useState<string[]>([]);
  const [saveComparison, setSaveComparison] = useState(false);
  const [compare, setCompare] = useState<string[] | null>(null);
  const [page, setPage] = useState(0);
  const [exporting, setExporting] = useState(false);
  const [exportNote, setExportNote] = useState("");
  useEffect(() => {
    let active = true;
    setLoading(true); setFailure("");
    void request<EvaluationOverview[]>(token, "evaluation overview", {role: scope}).then(rows => { if (active) setOverview(rows); })
      .catch(error => { if (active) setFailure(errorText(error)); }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [epoch, scope, token]);
  useEffect(() => {
    setArchivedTree(null);
    if (!includeArchived) return;
    let current = true;
    void request<TreeEntry[]>(token, "category tree", { include_archived: true }).then(rows => { if (current) setArchivedTree(rows); })
      .catch(error => { if (current) { setFailure(errorText(error)); setIncludeArchived(false); } });
    return () => { current = false; };
  }, [token, epoch, includeArchived]);
  const sourceTree = includeArchived && archivedTree ? archivedTree : tree;
  const filters = useMemo<EvaluationFilters>(() => ({
    scope, query, rating, category, status, decision, attention, verification, template, minimum, maximum, updatedAfter, includeArchived, order,
  }), [scope, query, rating, category, status, decision, attention, verification, template, minimum, maximum, updatedAfter, includeArchived, order]);
  const {rows: choices, templates, comparable, invalidRange} = useMemo(
    () => filterEvaluations(sourceTree, overview, filters), [sourceTree, overview, filters]);
  const visible = new Set(choices.map(({record}) => record.id));
  const selected = chosen.filter(id => visible.has(id));
  const dataLoading = loading || (includeArchived && !archivedTree);
  const columnOptions = [["category", "分类"], ["status", "调研状态"], ["attention", "关注度"], ["updated", "最近更新"]] as const;
  function applyPreset(preset: {filters: EvaluationFilters; comparison: string[]}) {
    const next = preset.filters;
    if (!next || (next.scope !== "direction" && next.scope !== "topic") || !Array.isArray(preset.comparison)
      || Object.entries(filters).some(([key, value]) => typeof next[key as keyof EvaluationFilters] !== typeof value)) {
      throw new Error("评估预设格式无效");
    }
    setScope(next.scope); setQuery(next.query); setRating(next.rating); setCategory(next.category);
    setStatus(next.status); setDecision(next.decision); setAttention(next.attention); setVerification(next.verification);
    setTemplate(next.template); setMinimum(next.minimum); setMaximum(next.maximum); setUpdatedAfter(next.updatedAfter);
    setIncludeArchived(next.includeArchived); setOrder(next.order); setPage(0);
    setChosen(preset.comparison); setSaveComparison(preset.comparison.length >= 2);
    setExportNote("");
  }
  async function exportList(format: "markdown" | "csv") {
    const roots = selected.length ? selected : choices.map(({record}) => record.id);
    if (!roots.length) return;
    setExporting(true); setFailure(""); setExportNote("");
    try {
      const result = await exportResearch(token, format, {roots, title: "科研评估清单", descendants: false, sections: false,
        references: false, resources: false, attachments: false, asset_bytes: false, prompts: false, archived: includeArchived, evaluation_details: true}, null);
      if (result) setExportNote("已保存到 " + result.path);
    } catch (error) { setFailure(errorText(error)); } finally { setExporting(false); }
  }
  const pageSize = 35;
  const currentPage = Math.min(page,Math.max(0,Math.ceil(choices.length / pageSize) - 1));
  return <main className="general-page">
    <header className="page-header"><div><h1>选题评估</h1><p>查看方向和具体选题的评估记录</p></div>
      <div className="segmented">{([["direction", "方向"], ["topic", "具体选题"]] as const).map(([value, name]) =>
        <button type="button" key={value} aria-pressed={scope === value} onClick={() => {setScope(value);setChosen([]);setPage(0);setTemplate("");}}>{name}</button>)}</div>
    </header>
    <div className="evaluation-controls">
      <div className="toolbar"><Search size={17}/><input value={query} onChange={event => {setQuery(event.target.value);setPage(0);}}
        placeholder="查找研究对象" aria-label="查找研究对象"/></div>
      <label className="toolbar-label">评估状态<select value={rating} onChange={event => {setRating(event.target.value);setPage(0);}}>
        <option value="all">全部</option><option value="scored">已有评估</option><option value="partial">评估未完成</option><option value="empty">尚未选择</option>
      </select></label>
      <Button variant="primary" disabled={selected.length < 2 || dataLoading} onClick={() => setCompare(selected)}>比较已选 {selected.length} 项</Button>
      <Button disabled={!choices.length || dataLoading || exporting} onClick={() => void exportList("csv")}>导出 CSV</Button>
      <Button disabled={!choices.length || dataLoading || exporting} onClick={() => void exportList("markdown")}>导出 Markdown</Button>
    </div>
    <div className="evaluation-controls">
      <label className="toolbar-label">调研状态<select value={status} onChange={event => {setStatus(event.target.value);setPage(0);}}>
        <option value="">全部</option>{Object.entries(researchStatus).map(([value, name]) => <option key={value} value={value}>{name}</option>)}
      </select></label>
      <label className="toolbar-label">分类<select value={category} onChange={event => {setCategory(event.target.value);setPage(0);}}>
        <option value="">全部</option>{sourceTree.filter(({record}) => record.kind === "category").map(({record, depth}) =>
          <option key={record.id} value={record.id}>{"　".repeat(Math.min(depth, 6))}{label(record)}</option>)}
      </select></label>
      <label className="toolbar-label">评分模板<select value={template} onChange={event => {setTemplate(event.target.value);setPage(0);}}>
        <option value="">全部</option>{Array.from(templates).map(([key, name]) => <option key={key} value={key}>{name}</option>)}
      </select></label>
      <label className="toolbar-label">最低综合分<input type="number" min="0" max="10" step="0.1" value={minimum} disabled={!comparable}
        onChange={event => {setMinimum(event.target.value);setPage(0);}}/></label>
      <label className="toolbar-label">最高综合分<input type="number" min="0" max="10" step="0.1" value={maximum} disabled={!comparable}
        onChange={event => {setMaximum(event.target.value);setPage(0);}}/></label>
      <label className="toolbar-label">排序<select value={order === "score" && !comparable ? "title" : order} onChange={event => {setOrder(event.target.value);setPage(0);}}>
        <option value="title">名称</option><option value="updated">最近更新</option><option value="score" disabled={!comparable}>综合分从高到低</option>
      </select></label>
    </div>
    <details><summary>更多筛选与表格设置</summary>
      <div className="evaluation-controls">
        {scope === "topic" && <label className="toolbar-label">决策状态<select value={decision} onChange={event => {setDecision(event.target.value);setPage(0);}}>
          <option value="">全部</option>{Object.entries(decisionStatus).map(([value, name]) => <option key={value} value={value}>{name}</option>)}
        </select></label>}
        <label className="toolbar-label">关注度<select value={attention} onChange={event => {setAttention(event.target.value);setPage(0);}}>
          <option value="">全部</option><option value="low">低</option><option value="normal">普通</option><option value="high">高</option>
        </select></label>
        <label className="toolbar-label">评估核验<select value={verification} onChange={event => {setVerification(event.target.value);setPage(0);}}>
          <option value="">全部</option><option value="unverified">未核验</option><option value="partially_verified">部分核验</option><option value="verified">已核验</option>
        </select></label>
        <label className="toolbar-label">更新起始日期<input type="date" value={updatedAfter} onChange={event => {setUpdatedAfter(event.target.value);setPage(0);}}/></label>
        <label className="check-field"><input type="checkbox" checked={includeArchived} onChange={event => {setIncludeArchived(event.target.checked);setPage(0);}}/>包含归档</label>
      </div>
      <div className="evaluation-controls">
        {columnOptions.map(([key, title]) => <label className="check-field" key={key}><input type="checkbox" checked={columns.includes(key)}
          onChange={event => setColumns(current => event.target.checked ? [...current, key] : current.filter(value => value !== key))}/>显示{title}</label>)}
        <label className="toolbar-label">对象列宽<input type="range" min="120" max="480" step="10" value={nameWidth} onChange={event => setNameWidth(Number(event.target.value))}/></label>
      </div>
    </details>
    <WorkspacePresets workspaceId={workspaceId} kind="evaluation" title="评估筛选与比较预设"
      canSave={!dataLoading && !invalidRange && (!saveComparison || selected.length >= 2)}
      capture={() => ({filters, comparison: saveComparison ? selected : []})} apply={applyPreset}>
      <label className="check-field"><input type="checkbox" checked={saveComparison}
        disabled={!saveComparison && selected.length < 2} onChange={event => setSaveComparison(event.target.checked)} />同时保存已选比较对象</label>
    </WorkspacePresets>
    {!dataLoading && saveComparison && selected.length < chosen.length &&
      <p className="muted" role="status">{chosen.length - selected.length} 个已选对象当前不可见</p>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {exportNote && <p className="muted" role="status">{exportNote}</p>}
    {invalidRange && <p className="form-error" role="alert">请输入 0 到 10 之间的评分区间。</p>}
    {!comparable && <p className="muted">选择同一评分模板版本后可按综合分筛选与排序。</p>}
    {dataLoading && <p className="muted" role="status">正在读取评估列表</p>}
    {choices.length ? <div className="compare-table"><table className="data-table"><thead><tr><th>选择</th><th style={{minWidth:nameWidth,width:nameWidth}}>研究对象</th><th>当前评估</th>
      {columnOptions.filter(([key]) => columns.includes(key)).map(([key, title]) => <th key={key}>{title}</th>)}</tr></thead>
      <tbody>{choices.slice(currentPage*pageSize,(currentPage+1)*pageSize).map(({record, evaluation, path}) => <tr key={record.id}>
        <td><input type="checkbox" checked={selected.includes(record.id)} disabled={!selected.includes(record.id) && selected.length>=50}
          aria-label={"比较 " + label(record)} onChange={event => setChosen(event.target.checked ? [...selected,record.id] : selected.filter(id=>id!==record.id))}/></td>
        <td><button type="button" onClick={() => onSelect(record)}>{label(record)}</button></td>
        <td>{evaluation ? displayScore(evaluation.summary) : record.fields.current_evaluation_id && loading ? "正在读取" : "未评分"}</td>
        {columns.includes("category") && <td>{path.join(" / ") || "根目录"}</td>}
        {columns.includes("status") && <td>{researchStatus[field(record,"research_status")] ?? "—"}</td>}
        {columns.includes("attention") && <td>{{low:"低",normal:"普通",high:"高"}[field(record,"attention")] ?? "—"}</td>}
        {columns.includes("updated") && <td>{new Date(record.updated_at).toLocaleDateString()}</td>}</tr>)}</tbody></table></div>
      : <Empty icon={Target} title="当前范围没有可评估对象"/>}
    {choices.length > pageSize && <div className="evaluation-controls">
      <Button onClick={() => setPage(currentPage-1)} disabled={currentPage===0}>上一页</Button>
      <span className="muted">第 {currentPage+1} 页 / {Math.ceil(choices.length/pageSize)} 页</span>
      <Button onClick={() => setPage(currentPage+1)} disabled={(currentPage+1)*pageSize>=choices.length}>下一页</Button>
    </div>}
    {compare && <ComparisonDialog token={token} ids={compare} onSelect={item => {setCompare(null);onSelect(item);}} onClose={() => setCompare(null)}/>}
  </main>;
}

export function Settings({workspace, onOpen, onRestore, onClone, onImport, onExport, onChanged, onError}: {
  workspace: ActiveWorkspace; onOpen: () => void;
  onRestore: () => void; onClone: () => void; onImport: () => void; onExport: () => void;
  onChanged: () => void; onError: (error: unknown) => void;
}) {
  const [templates, setTemplates] = useState<Template[]>([]);
  const [rebuilding, setRebuilding] = useState(false);
  const [status, setStatus] = useState("");
  const [details, setDetails] = useState<Template | null>(null);
  const [trash,setTrash]=useState(false);
  const [reclaim,setReclaim]=useState(false);
  const [exchangeHistory,setExchangeHistory]=useState(false);
  const [exchangeHelp,setExchangeHelp]=useState(false);
  const [editingTemplate,setEditingTemplate]=useState<Template|null>(null);
  const [templateEpoch,setTemplateEpoch]=useState(0);
  useEffect(() => {
    if (workspace.recovery_required) return;
    let active = true;
    void request<Template[]>(workspace.token, "template list").then(result => {
      if (active) setTemplates(result);
    }).catch(error => { if (active) onError(error); });
    return () => { active = false; };
  }, [workspace.token, workspace.recovery_required, onError,templateEpoch]);
  async function rebuild() {
    setRebuilding(true);
    try {
      const result = await request<{ data: { indexed: number; unavailable_bodies: string[] } }>(workspace.token, "workspace rebuild-index");
      setStatus("已索引 " + result.data.indexed.toLocaleString() + " 个对象"
        + (result.data.unavailable_bodies.length ? "，部分正文不可读" : ""));
      onChanged();
    } catch (error) { onError(error); } finally { setRebuilding(false); }
  }
  return <main className="general-page settings">
    <header className="page-header"><div><h1>设置</h1><p>工作区、模板与界面</p></div></header>
    <section className="surface settings-section">
      <div className="section-title"><h2><HardDrive size={18}/> 工作区</h2><Button icon={FolderOpen} onClick={onOpen}>切换工作区</Button></div>
      <dl className="metadata-grid"><div><dt>显示名称</dt><dd>{workspace.info.name}</dd></div><div><dt>数据版本</dt><dd>{workspace.info.schema_version}</dd></div>
        <div className="path-field"><dt>本地位置</dt><dd>{workspace.path.replace(/^\\\\\?\\/, "")}</dd></div></dl>
      <Button icon={RefreshCw} onClick={() => void rebuild()} disabled={rebuilding || workspace.recovery_required}>{rebuilding ? "正在重建" : "重建搜索索引"}</Button>
      <Button disabled={workspace.recovery_required} onClick={()=>setTrash(true)}>打开回收站</Button>
      <Button disabled={workspace.recovery_required} onClick={()=>setReclaim(true)}>清理附件空间</Button>
      {status && <span className="muted settings-result" role="status">{status}</span>}
    </section>
    <WorkspaceMaintenance workspace={workspace} onRestore={onRestore} onClone={onClone} onChanged={onChanged} />
    {!workspace.recovery_required && <ResearchPreferences token={workspace.token} onChanged={onChanged}/>}
    <section className="surface settings-section">
      <div className="section-title"><h2><Layers size={18}/> 内容与评分模板</h2></div>
      <div className="template-list">{templates.map(template => <button type="button" className="recent-row" key={template.id + template.version}
        onClick={() => setDetails(template)}><Database size={16}/><span><strong>{template.title}</strong>
          <small>{template.kind === "content" ? "内容模板" : "评分模板"} · 版本 {template.version}</small></span><ArrowRight size={15}/></button>)}</div>
    </section>
    <section className="surface settings-section">
      <div className="section-title"><h2><ArrowRight size={18}/> 数据交换</h2></div>
      <Button onClick={onImport} disabled={workspace.recovery_required}>导入数据包</Button>
      <Button onClick={onExport} disabled={workspace.recovery_required}>导出资料</Button>
      <Button icon={History} onClick={()=>setExchangeHistory(true)} disabled={workspace.recovery_required}>查看交换历史</Button>
      <Button onClick={()=>setExchangeHelp(true)}>格式与 CLI 帮助</Button>
    </section>
    <InterfaceSettings/>
    <About workspace={workspace}/>
    {details && <Modal title={details.title} wide onClose={() => setDetails(null)}>
      <pre className="template-json">{JSON.stringify(details.definition, null, 2)}</pre>
      <div className="modal-actions"><Button icon={Clipboard} onClick={() => void navigator.clipboard.writeText(JSON.stringify(details.definition, null, 2)).catch(onError)}>复制定义</Button>
        <Button variant="primary" onClick={()=>{setEditingTemplate(details);setDetails(null);}}>
          {details.builtin?"复制并修改":"创建新版本"}</Button></div>
    </Modal>}
    {editingTemplate&&<EditTemplateVersion token={workspace.token} source={editingTemplate}
      nextVersion={Math.max(editingTemplate.version,...templates.filter(template=>template.id===editingTemplate.id).map(template=>template.version))+1}
      onClose={()=>setEditingTemplate(null)} onSaved={()=>{setEditingTemplate(null);setTemplateEpoch(value=>value+1);onChanged();}}/>}
    {trash&&<TrashDialog token={workspace.token} onClose={()=>setTrash(false)} onChanged={onChanged}/>}
    {reclaim&&<AttachmentReclaimDialog token={workspace.token} onClose={()=>setReclaim(false)} onChanged={onChanged}/>}
    {exchangeHistory&&<ExchangeHistory key={workspace.token} token={workspace.token} onClose={()=>setExchangeHistory(false)} onChanged={onChanged}/>}
    {exchangeHelp&&<Modal title="数据交换格式与命令行" onClose={()=>setExchangeHelp(false)}>
      <dl className="output-result">
        <dt>ZIP 或目录包</dt><dd>导入、回写调研或转移选中的科研记录及依赖。</dd>
        <dt>Markdown 和 HTML</dt><dd>阅读报告，可连同附带资源目录一起移动。Markdown 多文件报告从 index.md 阅读。</dd>
        <dt>CSV 和 JSON</dt><dd>清单与元数据，便于表格处理或程序读取。</dd>
        <dt>BibTeX 和 RIS</dt><dd>在文献库交换文献题录。</dd>
      </dl>
      <p>在安装目录运行 <code>research-cli.exe --help</code>。查询导入批次时指定工作区。</p>
      <pre className="output-result">research-cli.exe --workspace "工作区目录" --json history import-list</pre>
      <div className="modal-actions"><Button onClick={()=>setExchangeHelp(false)}>关闭</Button></div>
    </Modal>}
  </main>;
}

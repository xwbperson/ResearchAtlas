import { lazy, Suspense, useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ArrowDownRight, BookOpen, ChevronDown, ChevronRight, Clipboard, Compass, Download, Ellipsis, FileText, Folder, FolderOpen, History, Link2, List, Paperclip, Plus, SlidersHorizontal, Sparkles, Target } from "lucide-react";
import { chooseAttachments, errorText, field, itemType, label, request, researchStatus, decisionStatus, saveAttachment, setAttachmentDropTarget, words, type BatchResult, type GraphEdge, type Item, type List as Page, type ResearchGraph, type TreeEntry } from "./api";
import { Button, Empty, Modal, Status } from "./components";
import type { NavigationGuard } from "./Editor";
import { PromptPreview, TaskDialog } from "./ResearchActions";
import { EvaluationHistory } from "./Evaluation";
import { RecordHistory, RecordManagement } from "./RecordManagement";
import { AttachmentPreview, ReferenceView, ResourceForm, UnlinkDialog } from "./Materials";
import { ApplyContentTemplate, ContentProgress } from "./TemplateTools";

const Editor = lazy(() => import("./Editor").then(module => ({ default: module.Editor })));
type CreateKind = "branch" | "direction" | "topic";
type DetailTab = "overview" | "content" | "children" | "resources" | "evaluation" | "attachments";

const TAB_NAMES: Record<DetailTab, string> = {
  overview: "概览", content: "调研", children: "具体选题", resources: "科研资源", evaluation: "评估", attachments: "附件",
};

export function Library({ token, tree, selected, sectionId, epoch, guard, archived, onArchiveToggle, onSelect, onChanged, onError }: {
  token: string;
  tree: TreeEntry[];
  selected: string | null;
  sectionId: string | null;
  epoch: number;
  guard: NavigationGuard;
  archived: boolean;
  onArchiveToggle: () => void;
  onSelect: (item: Item) => void;
  onChanged: () => void;
  onError: (error: unknown) => void;
}) {
  const [create, setCreate] = useState<{ kind: CreateKind; parent: Item | null } | null>(null);
  const [pendingMove,setPendingMove]=useState<{item:Item;parent:string}|null>(null);
  const active = tree.find(({ record }) => record.id === selected)?.record;
  return <div className="library-layout">
    <TreePanel tree={tree} selected={selected} onSelect={onSelect} archived={archived} onArchiveToggle={onArchiveToggle}
      onMove={(item,parent)=>{void (async()=>{if(!guard.current||await guard.current())setPendingMove({item,parent});})();}}
      onCreate={() => setCreate({ kind: "branch", parent: null })} />
    <section className="work-area">
      {active ? <Detail key={active.id} token={token} item={active} tree={tree} sectionId={sectionId} epoch={epoch}
        guard={guard} onSelect={onSelect} onChanged={onChanged} onError={onError}
        onCreate={(kind) => setCreate({ kind, parent: active })} />
        : <Empty icon={Compass} title="选择一个分类、方向或选题"
          action={<Button variant="primary" icon={Plus} onClick={() => setCreate({ kind: "branch", parent: null })}>新建分类</Button>}>
          可以从宽泛的科研领域开始，再逐层细分到可调研的方向。
        </Empty>}
    </section>
    {create && <CreateForm token={token} initial={create.kind} parent={create.parent} tree={tree}
      onCancel={() => setCreate(null)} onCreated={item => {
        setCreate(null); onChanged(); onSelect(item);
      }} />}
    {pendingMove&&<RecordManagement token={token} item={pendingMove.item} tree={tree} initialParent={pendingMove.parent}
      onClose={()=>setPendingMove(null)} onChanged={onChanged}/>}
  </div>;
}

function iconFor(item: Item) {
  if (item.kind === "topic") return FileText;
  if (item.fields.role === "direction") return Target;
  return Folder;
}

function byParent(tree: TreeEntry[]) {
  const result = new Map<string | null, Item[]>();
  for (const { record } of tree) {
    const siblings = result.get(record.scope_id) ?? [];
    siblings.push(record);
    result.set(record.scope_id, siblings);
  }
  return result;
}

function TreePanel({ tree, selected, onSelect, onCreate, archived, onArchiveToggle, onMove }: {
  tree: TreeEntry[]; selected: string | null; onSelect: (item: Item) => void; onCreate: () => void;
  archived: boolean; onArchiveToggle: () => void; onMove: (item:Item,parent:string) => void;
}) {
  const [expanded, setExpanded] = useState(new Set<string>());
  const [query, setQuery] = useState("");
  const children = useMemo(() => byParent(tree), [tree]);
  const known = useMemo(() => new Map(tree.map(({ record }) => [record.id, record])), [tree]);
  const ancestors = new Set<string>();
  let ancestor = selected ? known.get(selected)?.scope_id : null;
  while (ancestor && !ancestors.has(ancestor)) {
    ancestors.add(ancestor);
    ancestor = known.get(ancestor)?.scope_id;
  }
  const normalized = query.trim().toLowerCase();
  const visible: TreeEntry[] = [];
  if (normalized) {
    visible.push(...tree.filter(({ record }) => label(record).toLowerCase().includes(normalized)).slice(0, 200));
  } else {
    const pending: TreeEntry[] = [...(children.get(null) ?? [])].reverse()
      .map(record => ({ record, depth: 0 }));
    while (pending.length) {
      const next = pending.pop();
      if (!next) break;
      visible.push(next);
      if (expanded.has(next.record.id) || ancestors.has(next.record.id)) {
        for (const child of [...(children.get(next.record.id) ?? [])].reverse()) {
          pending.push({ record: child, depth: next.depth + 1 });
        }
      }
    }
  }
  return <aside className="tree-panel" aria-label="科研分类">
    <header className="tree-heading"><h2>科研分类</h2><Button icon={Plus} variant="ghost" onClick={onCreate} aria-label="新建分类" /></header>
    <input className="tree-search" placeholder="筛选节点" aria-label="筛选分类树" value={query} onChange={event => setQuery(event.target.value)} />
    <label className="tree-filter"><input type="checkbox" checked={archived} onChange={onArchiveToggle}/>显示已归档</label>
    <div className="tree-list">
      {visible.length === 0 && <div className="tree-empty">{normalized ? "没有匹配节点" : "工作区尚无分类"}</div>}
      {visible.map(({ record, depth }) => {
        const open = expanded.has(record.id) || ancestors.has(record.id);
        const count = children.get(record.id)?.length ?? 0;
        const Icon = iconFor(record);
        const acceptsParent=record.kind==="category";
        return <div key={record.id} className={"tree-row" + (selected === record.id ? " active" : "")}
          onDragOver={event=>{if(acceptsParent&&event.dataTransfer.types.includes("application/x-researchatlas-node")){
            event.preventDefault();event.dataTransfer.dropEffect="move";
          }}}
          onDrop={event=>{
            if(!acceptsParent)return;
            const source=known.get(event.dataTransfer.getData("application/x-researchatlas-node"));
            if(!source||source.id===record.id)return;
            event.preventDefault();
            if((source.kind==="topic"&&record.fields.role==="direction")||(source.kind==="category"&&record.fields.role==="branch"))onMove(source,record.id);
          }}
          style={{ paddingInlineStart: normalized ? 4 : Math.min(depth, 10) * 14 + 4 }}>
          {count > 0 && !normalized ? <button type="button" className="tree-toggle" aria-label={open ? "折叠下级" : "展开下级"} aria-expanded={open}
            onClick={() => setExpanded(current => {
              const next = new Set(current);
              if (next.has(record.id)) next.delete(record.id); else next.add(record.id);
              return next;
            })}>{open ? <ChevronDown size={14}/> : <ChevronRight size={14}/>}</button> : <span className="tree-toggle" />}
          <button type="button" className="tree-node" title={label(record)} onClick={() => onSelect(record)} draggable
            onDragStart={event=>{event.dataTransfer.setData("application/x-researchatlas-node",record.id);event.dataTransfer.effectAllowed="move";}}>
            <Icon size={16} className={record.kind === "topic" ? "topic-icon" : ""} />
            <span>{label(record)}</span>
          </button>
        </div>;
      })}
    </div>
  </aside>;
}

function Detail({ token, item, tree, sectionId, epoch, guard, onSelect, onChanged, onError, onCreate }: {
  token: string; item: Item; tree: TreeEntry[]; sectionId: string | null; epoch: number; guard: NavigationGuard;
  onSelect: (item: Item) => void; onChanged: () => void; onError: (error: unknown) => void;
  onCreate: (kind: CreateKind) => void;
}) {
  const [tab, setTab] = useState<DetailTab>(sectionId ? "content" : "overview");
  const [edit, setEdit] = useState(false);
  const [prompt, setPrompt] = useState(false);
  const [task, setTask] = useState(false);
  const [management,setManagement]=useState(false);
  const [history,setHistory]=useState(false);
  const [template,setTemplate]=useState(false);
  const direction = item.kind === "category" && item.fields.role === "direction";
  const branch = item.kind === "category" && !direction;
  const tabs: DetailTab[] = branch
    ? ["overview", "children", "content", "resources", "attachments"]
    : direction ? ["overview", "content", "children", "resources", "evaluation", "attachments"]
    : ["overview", "content", "resources", "evaluation", "attachments"];
  const directChildren = tree.filter(({ record }) => record.scope_id === item.id).map(({ record }) => record);
  const path = useMemo(() => {
    const indexed = new Map(tree.map(({ record }) => [record.id, record]));
    const items: Item[] = [];
    let current = item.scope_id ? indexed.get(item.scope_id) : undefined;
    while (current && !items.some(parent => parent.id === current?.id)) {
      items.push(current);
      current = current.scope_id ? indexed.get(current.scope_id) : undefined;
    }
    return items.reverse();
  }, [item.scope_id, tree]);

  useEffect(() => { if (sectionId) setTab("content"); }, [sectionId]);

  async function changeTab(next: DetailTab) {
    if (next === tab || (guard.current && !await guard.current())) return;
    setTab(next);
  }

  return <>
    <div className="detail-top">
      <nav className="breadcrumbs" aria-label="分类路径">
        <span>科研选题库</span>{path.map(parent => <span key={parent.id}>
          <ChevronRight size={12}/><button type="button" onClick={() => onSelect(parent)}>{label(parent)}</button>
        </span>)}
      </nav>
      <div className="detail-heading">
        <div>
          <div className="type-label">{itemType(item)}</div>
          <h1>{label(item)}</h1>
          {field(item, "title_en") && <p className="detail-translation" lang="en">{field(item, "title_en")}</p>}
        </div>
        <div className="page-actions">
          <Button icon={SlidersHorizontal} onClick={() => setEdit(true)}>编辑属性</Button>
          <Button icon={Clipboard} onClick={() => setPrompt(true)}>生成提示词</Button>
          <Button icon={Sparkles} onClick={() => setTask(true)}>生成调研任务</Button>
          <Button icon={History} onClick={()=>setHistory(true)} aria-label="历史记录" title="历史记录"/>
          <Button icon={Ellipsis} onClick={()=>setManagement(true)} aria-label="更多管理操作" title="更多管理操作"/>
          {direction && <Button icon={Plus} variant="primary" onClick={() => onCreate("topic")}>新建选题</Button>}
          {branch && <Button icon={Plus} variant="primary" onClick={() => onCreate("direction")}>新建方向</Button>}
        </div>
      </div>
      <div className="detail-tags">
        <Status state={item.fields.research_status === "researching" ? "pending" : ""}>
          {researchStatus[field(item, "research_status")] ?? "未调研"}
        </Status>
        {item.kind === "topic" && <span className="tag">{decisionStatus[field(item, "decision_status")] ?? "候选"}</span>}
        {words(item, "keywords").map((keyword, index) => <span className="tag" key={keyword + index}>{keyword}</span>)}
      </div>
      <div className="detail-progress"><ContentProgress token={token} owner={item.id} epoch={epoch}/>
        <Button variant="ghost" onClick={()=>setTemplate(true)}>应用内容模板</Button></div>
    </div>
    <nav className="tabs" aria-label="详情页签">
      {tabs.map(value => <button type="button" key={value} aria-current={value === tab ? "page" : undefined}
        onClick={() => void changeTab(value)}>{value === "children" && branch ? "子分类" : TAB_NAMES[value]}</button>)}
    </nav>
    <div className="detail-body">
      {tab === "overview" && <div className="overview">
        <section className="overview-text"><h2>研究概述</h2><p>{field(item, "summary") || "尚未填写简介。"}</p></section>
        {directChildren.length > 0 && <section><div className="section-title"><h2>{branch ? "直接子分类" : "具体选题"}</h2><Button onClick={() => void changeTab("children")}>查看全部<ArrowDownRight size={15}/></Button></div>
          <RecordRows records={directChildren.slice(0, 5)} onSelect={onSelect} />
        </section>}
        <dl className="metadata-grid">
          <div><dt>调研截止日期</dt><dd>{field(item, "research_as_of", "未填写")}</dd></div>
          <div><dt>当前修订</dt><dd>{item.revision}</dd></div>
          <div><dt>上次更新</dt><dd>{new Date(item.updated_at).toLocaleString()}</dd></div>
        </dl>
        <RelatedObjects token={token} owner={item} tree={tree} epoch={epoch} onSelect={onSelect} onChanged={onChanged}/>
      </div>}
      {tab === "content" && <Sections token={token} owner={item} chosen={sectionId} epoch={epoch}
        guard={guard} onChanged={onChanged} onError={onError} />}
      {tab === "children" && <div>
        <div className="section-title"><h2>{branch ? "子分类" : "具体选题"}</h2>
          {branch && <Button icon={Plus} onClick={() => onCreate("branch")}>添加普通分类</Button>}
        </div>
        {directChildren.length ? <RecordRows records={directChildren} onSelect={onSelect} />
          : <Empty icon={List} title={branch ? "还没有子分类" : "还没有具体选题"} />}
      </div>}
      {tab === "resources" && <Links token={token} owner={item} types={["reference", "resource"]} epoch={epoch}
        guard={guard} onChanged={onChanged} onError={onError} />}
      {tab === "attachments" && <Links token={token} owner={item} types={["attachment"]} epoch={epoch}
        guard={guard} onChanged={onChanged} onError={onError} />}
      {tab === "evaluation" && <EvaluationHistory token={token} owner={item} epoch={epoch} onChanged={onChanged} />}
    </div>
    {edit && <EditItem token={token} item={item} onCancel={() => setEdit(false)} onSaved={() => { setEdit(false); onChanged(); }} />}
    {prompt && <PromptPreview token={token} target={item} onClose={() => setPrompt(false)} />}
    {task && <TaskDialog token={token} target={item} onClose={() => setTask(false)} onChanged={onChanged} />}
    {management&&<RecordManagement token={token} item={item} tree={tree} onChanged={onChanged} onClose={()=>setManagement(false)}/>}
    {history&&<RecordHistory token={token} record={item} onChanged={onChanged} onClose={()=>setHistory(false)}/>}
    {template&&<ApplyContentTemplate token={token} item={item} onChanged={onChanged} onClose={()=>setTemplate(false)}/>}
  </>;
}

const RELATIONS = { secondary_direction: "交叉方向", secondary_category: "关联分类", related_to: "相关对象", depends_on: "依赖" };

function RelatedObjects({token, owner, tree, epoch, onSelect, onChanged}: {
  token: string; owner: Item; tree: TreeEntry[]; epoch: number;
  onSelect: (item: Item) => void; onChanged: () => void;
}) {
  const [data, setData] = useState<ResearchGraph | null>(null);
  const [dialog, setDialog] = useState<"add" | GraphEdge | null>(null);
  const [unlinking, setUnlinking] = useState<Item | null>(null);
  const [action, setAction] = useState<"cross" | "related_to" | "depends_on">("cross");
  const [query, setQuery] = useState("");
  const [candidate, setCandidate] = useState("");
  const [note, setNote] = useState("");
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let active = true;
    void request<ResearchGraph>(token, "relation graph", {
      root: owner.id, hops: 1, limit: 200, include_archived: true, relation_types: Object.keys(RELATIONS),
    }).then(result => { if (active) setData(result); }).catch(error => { if (active) setFailure(errorText(error)); });
    return () => { active = false; };
  }, [epoch, owner.id, token]);
  const byId = new Map(data?.nodes.map(({record}) => [record.id, record]));
  const rows = (data?.edges ?? []).flatMap(edge => {
    if (edge.from !== owner.id && edge.to !== owner.id) return [];
    const item = byId.get(edge.from === owner.id ? edge.to : edge.from);
    return item ? [{edge, item}] : [];
  });
  const canUse = (item: Item) => item.id !== owner.id && !item.archived_at &&
    (action !== "cross" || (owner.kind === "topic"
      ? item.kind === "category" && item.id !== owner.scope_id
      : item.kind === "topic" && item.scope_id !== owner.id));
  const choices = dialog === "add" ? tree.filter(({record}) => canUse(record)
    && label(record).toLowerCase().includes(query.trim().toLowerCase())).slice(0, 150) : [];
  async function save(remove = false) {
    setBusy(true); setFailure("");
    try {
      if (dialog === "add") {
        const selected = choices.find(({record}) => record.id === candidate)?.record;
        if (!selected) throw new Error("请选择要关联的对象");
        const [from, to] = action === "cross" && owner.kind !== "topic" ? [selected, owner] : [owner, selected];
        const relation = action === "cross" ? (to.fields.role === "direction" ? "secondary_direction" : "secondary_category") : action;
        await request(token, "relation add", {fields: {from_id: from.id, from_type: from.kind, to_id: to.id, to_type: to.kind,
          relation_type: relation, note: note.trim() || null}});
      } else if (dialog) {
        const record = await request<Item>(token, "record get", {id: dialog.id});
        if (record.fields.note !== dialog.note && (record.fields.note || dialog.note)) throw new Error("关联说明已变化，请重新打开后编辑");
        if (remove) { setUnlinking(record); return; }
        await request(token, "relation update", {id: record.id, expect_revision: record.revision, fields: {note: note.trim() || null}});
      }
      setDialog(null); onChanged();
    } catch (error) { setFailure(errorText(error)); }
    finally { setBusy(false); }
  }
  return <section>
    <div className="section-title"><h2>交叉关联</h2><Button icon={Link2} disabled={Boolean(owner.archived_at)} onClick={() => {
      setDialog("add"); setAction("cross"); setQuery(""); setCandidate(""); setNote(""); setFailure("");
    }}>关联对象</Button></div>
    {rows.length ? <div className="record-list">{rows.map(({edge, item}) => <div className="record-row static" key={edge.id}>
      <Link2 size={16}/><button type="button" className="record-detail-button" onClick={() => onSelect(item)}>{label(item)}</button>
      <small>{RELATIONS[edge.kind as keyof typeof RELATIONS]}{edge.note ? " · " + edge.note : ""}</small>
      <Button onClick={() => { setDialog(edge); setNote(edge.note ?? ""); setFailure(""); }}>管理</Button>
    </div>)}</div> : <p className="muted">{data ? "暂无交叉关联" : "正在读取关联"}</p>}
    {Boolean(data?.hidden) && <p className="muted">另有 {data?.hidden} 个关联对象，可在科研地图中按类型查看。</p>}
    {!dialog && failure && <p className="form-error" role="alert">{failure}</p>}
    {dialog && <Modal title={dialog === "add" ? "关联科研对象" : "管理关联"} onClose={() => { if (!busy) setDialog(null); }}>
      <form onSubmit={event => { event.preventDefault(); void save(); }}>
        {dialog === "add" && <>
          <label>关联类型<select value={action} onChange={event => { setAction(event.target.value as typeof action); setCandidate(""); }}>
            <option value="cross">{owner.kind === "topic" ? "交叉方向或分类" : "交叉选题"}</option>
            <option value="related_to">相关对象</option><option value="depends_on">依赖</option>
          </select></label>
          <label>查找对象<input value={query} onChange={event => { setQuery(event.target.value); setCandidate(""); }} autoFocus/></label>
          <label>目标<select value={candidate} onChange={event => setCandidate(event.target.value)} required>
            <option value="">请选择</option>{choices.map(({record}) => <option key={record.id} value={record.id}>{label(record)} · {itemType(record)}</option>)}
          </select></label>
        </>}
        <label>关联说明<textarea value={note} onChange={event => setNote(event.target.value)} rows={3}/></label>
        {failure && <p className="form-error" role="alert">{failure}</p>}
        <div className="modal-actions"><Button onClick={() => setDialog(null)} disabled={busy}>取消</Button>
          {dialog !== "add" && <Button onClick={() => void save(true)} disabled={busy}>解除关联</Button>}
          <Button variant="primary" type="submit" disabled={busy || (dialog === "add" && !candidate)}>保存关联</Button></div>
      </form>
    </Modal>}
    {unlinking && <UnlinkDialog token={token} link={unlinking} onClose={() => setUnlinking(null)}
      onChanged={() => {setUnlinking(null);setDialog(null);onChanged();}}/>}
  </section>;
}

export function RecordRows({ records, onSelect }: { records: Item[]; onSelect: (item: Item) => void }) {
  return <div className="record-list">{records.map(record => {
    const Icon = iconFor(record);
    return <button type="button" className="record-row" key={record.id} onClick={() => onSelect(record)}>
      <Icon size={18}/><span>{label(record)}</span>
      <small>{researchStatus[field(record, "research_status")] ?? itemType(record)}</small>
      <ChevronRight size={15}/>
    </button>;
  })}</div>;
}

export function Sections({ token, owner, chosen, epoch, guard, onChanged, onError }: {
  token: string; owner: Item; chosen: string | null; epoch: number; guard: NavigationGuard;
  onChanged: () => void; onError: (error: unknown) => void;
}) {
  const [records, setRecords] = useState<Item[] | null>(null);
  const [current, setCurrent] = useState<string | null>(chosen);
  const [adding, setAdding] = useState(false);
  const [materials, setMaterials] = useState(false);
  const [newTitle, setNewTitle] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => { if (chosen) setCurrent(chosen); }, [chosen]);
  useEffect(() => {
    let active = true;
    void request<Page<Item>>(token, "section list", { scope_id: owner.id, limit: 1000 }).then(result => {
      if (!active) return;
      const ordered = result.items.sort((left, right) => Number(left.fields.sort_order ?? 0) - Number(right.fields.sort_order ?? 0)
        || label(left).localeCompare(label(right)));
      setRecords(ordered);
      setCurrent(previous => ordered.some(record => record.id === previous) ? previous : ordered[0]?.id ?? null);
    }).catch(failure => { if (active) onError(failure); });
    return () => { active = false; };
  }, [token, owner.id, epoch, onError]);

  async function add() {
    if (!newTitle.trim()) return;
    if (guard.current && !await guard.current()) return;
    setBusy(true); setError("");
    try {
      const key = "custom_" + crypto.randomUUID().replaceAll("-", "");
      const result = await request<BatchResult>(token, "section create", { fields: {
        title: newTitle, key, owner_id: owner.id, owner_type: owner.kind,
        sort_order: (records?.length ?? 0) * 10 + 1000,
      } });
      setCurrent(result.data.results[0]?.id ?? null);
      setAdding(false); setNewTitle(""); onChanged();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }
  const selected = records?.find(record => record.id === current) ?? records?.[0];
  return <div className="sections">
    <aside className="section-menu" aria-label="板块目录">
      <div className="section-menu-title"><h2>板块目录</h2><Button icon={Plus} variant="ghost" onClick={() => setAdding(true)} aria-label="添加板块" /></div>
      {records?.map(record => <button type="button" key={record.id} className={selected?.id === record.id ? "active" : ""}
        onClick={() => { void (async () => {
          if (selected?.id !== record.id && (!guard.current || await guard.current())) setCurrent(record.id);
        })(); }}><FileText size={15}/><span>{label(record)}</span></button>)}
    </aside>
    {selected ? <div className="section-content">
      <Suspense fallback={<div className="muted">正在加载编辑器</div>}>
        <Editor key={selected.id} token={token} item={selected} guard={guard} onSaved={onChanged} />
      </Suspense>
      <details className="section-materials" onToggle={event => setMaterials(event.currentTarget.open)}>
        <summary>本板块的文献、资源和附件</summary>
        {materials && <>
          <Links key={selected.id + "materials"} token={token} owner={selected} types={["reference", "resource"]} epoch={epoch}
            guard={guard} onChanged={onChanged} onError={onError}/>
          <Links key={selected.id + "attachments"} token={token} owner={selected} types={["attachment"]} epoch={epoch}
            guard={guard} onChanged={onChanged} onError={onError}/>
        </>}
      </details>
    </div> : <Empty icon={FileText} title={records === null ? "正在读取板块" : "还没有调研板块"} />}
    {adding && <Modal title="添加调研板块" onClose={() => setAdding(false)}>
      <form onSubmit={event => { event.preventDefault(); void add(); }}>
        <label>板块名称<input value={newTitle} onChange={event => setNewTitle(event.target.value)} required autoFocus /></label>
        {error && <p className="form-error" role="alert">{error}</p>}
        <div className="modal-actions"><Button onClick={() => setAdding(false)}>取消</Button>
          <Button variant="primary" type="submit" disabled={busy}>添加板块</Button></div>
      </form>
    </Modal>}
  </div>;
}

function CreateForm({ token, initial, parent, tree, onCancel, onCreated }: {
  token: string; initial: CreateKind; parent: Item | null; tree: TreeEntry[]; onCancel: () => void; onCreated: (item: Item) => void;
}) {
  const [kind, setKind] = useState(initial);
  const [parentId, setParentId] = useState(parent?.id ?? "");
  const [title, setTitle] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const candidates = tree.filter(({ record }) => record.kind === "category" && record.fields.role === (kind === "topic" ? "direction" : "branch"));
  const chosen = candidates.some(({ record }) => record.id === parentId) ? parentId : "";
  async function create() {
    setBusy(true); setError("");
    try {
      const group = kind === "topic" ? "topic" : "category";
      const fields = kind === "topic" ? { title, direction_id: chosen }
        : { title, role: kind, parent_id: chosen || null };
      const result = await request<BatchResult>(token, group + " create", { fields });
      const item = result.data.results[0];
      if (!item) throw new Error("创建结果缺少对象");
      onCreated(item);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }
  return <Modal title="新建科研对象" onClose={onCancel}>
    <form onSubmit={event => { event.preventDefault(); void create(); }}>
      <label>类型<select value={kind} onChange={event => setKind(event.target.value as CreateKind)}>
        <option value="branch">普通分类</option><option value="direction">选题方向</option><option value="topic">具体选题</option>
      </select></label>
      <label>名称<input required value={title} onChange={event => setTitle(event.target.value)} autoFocus /></label>
      <label>{kind === "topic" ? "主方向" : "上级分类"}<select required={kind === "topic"} value={chosen} onChange={event => setParentId(event.target.value)}>
        <option value="">{kind === "topic" ? "请选择方向" : "工作区根目录"}</option>
        {candidates.map(({ record, depth }) => <option key={record.id} value={record.id}>
          {"　".repeat(Math.min(depth, 8))}{label(record)}
        </option>)}
      </select></label>
      {error && <p className="form-error" role="alert">{error}</p>}
      <div className="modal-actions"><Button onClick={onCancel}>取消</Button>
        <Button variant="primary" type="submit" disabled={busy || !title.trim()}>创建</Button></div>
    </form>
  </Modal>;
}

function EditItem({ token, item, onCancel, onSaved }: {
  token: string; item: Item; onCancel: () => void; onSaved: () => void;
}) {
  const [title, setTitle] = useState(label(item));
  const [english, setEnglish] = useState(field(item, "title_en"));
  const [summary, setSummary] = useState(field(item, "summary"));
  const [keywords, setKeywords] = useState(words(item, "keywords").join("、"));
  const [status, setStatus] = useState(field(item, "research_status", "unresearched"));
  const [decision, setDecision] = useState(field(item, "decision_status", "candidate"));
  const [attention, setAttention] = useState(field(item, "attention"));
  const [researchDate, setResearchDate] = useState(field(item, "research_as_of"));
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  async function save() {
    setBusy(true); setFailure("");
    const fields: Record<string, unknown> = { title, title_en: english || null, summary: summary || null,
      keywords: keywords.split(/[、，,\n]/).map(word => word.trim()).filter(Boolean), research_status: status,
      research_as_of: researchDate || null, attention: attention || null };
    if (item.kind === "topic") fields.decision_status = decision;
    try {
      await request(token, item.kind + " update", { id: item.id, expect_revision: item.revision, fields });
      onSaved();
    } catch (error) {
      setFailure(errorText(error));
    } finally {
      setBusy(false);
    }
  }
  return <Modal title="编辑属性" onClose={onCancel}>
    <form onSubmit={event => { event.preventDefault(); void save(); }}>
      <label>名称<input value={title} onChange={event => setTitle(event.target.value)} required autoFocus /></label>
      <label>英文名称<input value={english} onChange={event => setEnglish(event.target.value)} /></label>
      <label>简介<textarea value={summary} onChange={event => setSummary(event.target.value)} rows={3}/></label>
      <label>关键词<input value={keywords} onChange={event => setKeywords(event.target.value)} placeholder="以逗号或顿号分隔"/></label>
      <div className="form-columns">
        <label>调研状态<select value={status} onChange={event => setStatus(event.target.value)}>
          {Object.entries(researchStatus).map(([value, name]) => <option key={value} value={value}>{name}</option>)}
        </select></label>
        <label>调研截止日期<input type="date" value={researchDate} onChange={event => setResearchDate(event.target.value)}/></label>
      </div>
      <label>关注度<select value={attention} onChange={event => setAttention(event.target.value)}>
        <option value="">未设置</option><option value="low">低</option><option value="normal">普通</option><option value="high">高</option>
      </select></label>
      {item.kind === "topic" && <label>决策状态<select value={decision} onChange={event => setDecision(event.target.value)}>
        {Object.entries(decisionStatus).map(([value, name]) => <option key={value} value={value}>{name}</option>)}
      </select></label>}
      {failure && <p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={onCancel}>取消</Button>
        <Button variant="primary" type="submit" disabled={busy}>保存属性</Button></div>
    </form>
  </Modal>;
}

export function Links({ token, owner, types, epoch, guard, onChanged, onError }: {
  token: string; owner: Item; types: ("reference" | "resource" | "attachment")[]; epoch: number;
  guard: NavigationGuard; onChanged: () => void; onError: (error: unknown) => void;
}) {
  const [rows, setRows] = useState<{link: Item; to: Item; availability?: string}[] | null>(null);
  const [choices, setChoices] = useState<Item[] | null>(null);
  const [choice, setChoice] = useState("");
  const [failure, setFailure] = useState("");
  const [working, setWorking] = useState(false);
  const [notice, setNotice] = useState("");
  const [activeItem,setActiveItem]=useState<{link:Item;to:Item}|null>(null);
  const [resourceForm,setResourceForm]=useState(false);
  const [folders, setFolders] = useState<Item[]>([]);
  const [currentFolder, setCurrentFolder] = useState("");
  const attachments = types.includes("attachment");
  const groupKey = types.join(",");
  const folder = folders.find(item => item.id === currentFolder);
  const folderId = folder?.id ?? "";
  useEffect(() => {
    if (!attachments) return;
    let active = true;
    void request<Item[]>(token, "attachment folders", {owner_id: owner.id})
      .then(items => { if (active) setFolders(items); }).catch(error => { if (active) onError(error); });
    return () => { active = false; };
  }, [attachments, epoch, onError, owner.id, token]);
  useEffect(()=>{
    if(!attachments)return;
    let active=true;
    let end:(()=>void)|undefined;
    void setAttachmentDropTarget(token,owner.id,folderId || null).catch(onError);
    void listen<{token:string;owner:string;count?:number;error?:unknown}>("researchatlas-attachments",event=>{
      if(!active||event.payload.token!==token||event.payload.owner!==owner.id)return;
      if(event.payload.error){onError(event.payload.error);return;}
      setNotice("已添加 "+(event.payload.count??0)+" 个附件");onChanged();
    }).then(stop=>{if(active)end=stop;else stop();}).catch(onError);
    return()=>{active=false;end?.();void setAttachmentDropTarget(token,null).catch(()=>{});};
  },[attachments,folderId,onChanged,onError,owner.id,token]);
  useEffect(() => {
    let active = true;
    void request<Page<Item>>(token, "relation list", { scope_id: owner.id, limit: 1000 }).then(async links =>
      Promise.all(links.items.filter(link => groupKey.split(",").includes(field(link, "to_type")))
        .map(async link => {
          const id = field(link, "to_id");
          if (field(link, "to_type") === "attachment") {
            const to = await request<Item>(token, "record get", { id });
            if (to.deleted_at !== null) return { link, to };
            const detail = await request<{record: Item; asset: {availability: string}}>(token, "attachment get", { id });
            return { link, to, availability: detail.asset.availability };
          }
          return { link, to: await request<Item>(token, "record get", { id }) };
        })),
    ).then(data => { if (active) setRows(data.filter(({to}) => to.deleted_at === null)); })
      .catch(error => { if (active) onError(error); });
    return () => { active = false; };
  }, [epoch, groupKey, onError, owner.id, token]);
  async function pick() {
    try {
      const pages = await Promise.all(types.map(kind => request<Page<Item>>(token, kind + " list", { limit: 500 })));
      const available = pages.flatMap(page => page.items).filter(item => !rows?.some(row => row.to.id === item.id));
      setChoices(available); setChoice(available[0]?.id ?? ""); setFailure("");
    } catch (error) { onError(error); }
  }
  async function link() {
    if (!choice || !choices) return;
    const item = choices.find(item => item.id === choice);
    if (!item) return;
    try {
      await request(token, "relation add", { fields: {
        from_id: owner.id, from_type: owner.kind, to_id: item.id, to_type: item.kind,
        relation_type: item.kind + "_link",
        ...(attachments && folderId ? { folder_id: folderId } : {}),
      } });
      setChoices(null); onChanged();
    } catch (error) { setFailure(errorText(error)); }
  }
  async function add(directory: boolean) {
    setWorking(true); setNotice("");
    try {
      const result = await chooseAttachments(token, owner.id, directory, folderId || null);
      if (result) {
        setNotice("已添加 " + result.data.results.length + " 个附件");
        onChanged();
      }
    } catch (error) { onError(error); } finally { setWorking(false); }
  }
  async function save(item: Item) {
    try {
      if (await saveAttachment(token, item.id)) setNotice("已另存 " + label(item));
    } catch (error) { onError(error); }
  }
  const Icon = attachments ? Paperclip : BookOpen;
  const path: Item[] = [];
  let parent = folder;
  while (parent && !path.includes(parent)) {
    path.unshift(parent);
    const parentId = field(parent, "parent_folder_id");
    parent = folders.find(item => item.id === parentId);
  }
  const subfolders = folders.filter(item => field(item, "parent_folder_id") === folderId);
  const visibleRows = attachments ? rows?.filter(({link}) => field(link, "folder_id") === folderId) : rows;
  return <section>
    <div className="section-title"><h2>{attachments ? "附件" : "关联资料"}</h2>
      <div className="page-actions">
        {attachments && <>
          <Button icon={FolderOpen} onClick={() => void add(true)} disabled={working}>添加目录</Button>
          <Button icon={Plus} variant="primary" onClick={() => void add(false)} disabled={working}>添加文件</Button>
        </>}
        {!attachments&&<Button icon={Plus} onClick={()=>setResourceForm(true)}>新建科研资源</Button>}
        <Button icon={Link2} onClick={() => void pick()}>关联已有{attachments ? "附件" : "资料"}</Button>
      </div>
    </div>
    {notice && <p className="muted" role="status">{notice}</p>}
    {attachments && folders.length > 0 && <nav className="breadcrumbs" aria-label="附件目录">
      <button type="button" onClick={() => setCurrentFolder("")}>附件根目录</button>
      {path.map(item => <span key={item.id}><ChevronRight size={12}/><button type="button" onClick={() => setCurrentFolder(item.id)}>{label(item)}</button></span>)}
    </nav>}
    {subfolders.length > 0 && <div className="record-list">{subfolders.map(item => <button key={item.id} type="button" className="record-row" onClick={() => setCurrentFolder(item.id)}>
      <Folder size={18}/><span>{label(item)}</span><ChevronRight size={15}/>
    </button>)}</div>}
    {visibleRows?.length ? <div className="record-list">{visibleRows.map(({link, to, availability}) => <div className="record-row static" key={link.id}>
      <Icon size={18}/><button type="button" className="record-detail-button" onClick={()=>setActiveItem({link,to})}>
        {field(link, "display_name_override") || label(to)}
      </button>
      <small>{field(link, "purpose") || (availability === "pending" ? "待补齐" : availability === "fault" ? "故障" : itemType(to))}</small>
      {availability === "available" && <Button icon={Download} onClick={() => void save(to)}>另存</Button>}
    </div>)}</div> : subfolders.length === 0 && <Empty icon={Icon} title={rows ? "暂无关联记录" : "正在读取关联记录"}>
      {attachments&&"可将文件或文件夹拖到附件页。"}
    </Empty>}
    {choices && <Modal title="关联已有记录" onClose={() => setChoices(null)}>
      <label>选择记录<select value={choice} onChange={event => setChoice(event.target.value)}>
        {!choices.length && <option value="">暂无可关联的记录</option>}
        {choices.map(item => <option key={item.id} value={item.id}>{label(item)}</option>)}
      </select></label>
      {failure && <p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={() => setChoices(null)}>取消</Button>
        <Button variant="primary" disabled={!choice} onClick={() => void link()}>关联</Button></div>
    </Modal>}
    {activeItem?.to.kind==="attachment"&&<AttachmentPreview token={token} item={activeItem.to} link={activeItem.link}
      onClose={()=>setActiveItem(null)} onChanged={onChanged}/>}
    {activeItem?.to.kind==="reference"&&<ReferenceView token={token} item={activeItem.to} link={activeItem.link}
      onClose={()=>setActiveItem(null)} onChanged={onChanged}/>}
    {activeItem?.to.kind==="resource"&&<ResourceForm token={token} owner={owner} item={activeItem.to} guard={guard}
      onClose={()=>setActiveItem(null)} onChanged={onChanged}/>}
    {resourceForm&&<ResourceForm token={token} owner={owner} guard={guard} onClose={()=>setResourceForm(false)} onChanged={onChanged}/>}
  </section>;
}

import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowDown, ArrowDownRight, ArrowUp, BookOpen, ChevronRight, Clipboard, Compass, Download, Ellipsis, FileText, Folder, FolderOpen, FolderPlus, GitFork, History, LayoutGrid, Link2, List, Paperclip, Plus, SlidersHorizontal, Sparkles, Upload } from "lucide-react";
import { chooseAttachments, errorText, field, itemType, label, request, researchStatus, decisionStatus, saveAttachment, words, type BatchResult, type GraphEdge, type Info, type Item, type List as Page, type ResearchGraph, type TreeEntry } from "./api";
import { Button, Empty, Modal, Pagination, Status } from "./components";
import type { NavigationGuard } from "./NavigationGuard";
import { PromptPreview, TaskDialog } from "./ResearchActions";
import { EvaluationHistory } from "./Evaluation";
import { RecordHistory, RecordManagement } from "./RecordManagement";
import { AttachmentPreview, EvidenceRows, ReferenceView, ResourceForm, UnlinkDialog, RESOURCE_TYPES, resourceType } from "./Materials";
import { AttachmentDirectoryExportDialog, AttachmentFolderDialog, useAttachmentDropTarget } from "./AttachmentTools";
import { ApplyContentTemplate, ContentProgress } from "./TemplateTools";
import { ImportantTopics, ResearchChildren, ResearchSnapshot, useResearchOverview, type ChildListMemory } from "./ResearchOverview";
import { ResearchTree, treeIcon, useTreeWidth } from "./ResearchTree";
import { isUnclassifiedRoot, TreeMoveDialog, TreeRenameDialog, UNCLASSIFIED_PARENT, type TreeDestination } from "./TreeOperations";
import { LocationPicker } from "./LocationPicker";
import { ImportDialog } from "./ImportDialog";
import { ExportDialog } from "./WorkspaceTools";
import type { MaterialKind } from "./MaterialPicker";
import { treeLocationChoices, treePathLabels } from "./treePaths";
import { SimilarTopicNotice, useSimilarTopics } from "./TopicSimilarity";
import { LinkReferences } from "./ReferenceCatalogue";

const Editor = lazy(() => import("./Editor").then(module => ({ default: module.Editor })));
const MaterialPicker = lazy(() => import("./MaterialPicker").then(module => ({default:module.MaterialPicker})));
export type CreateKind = "branch" | "direction" | "topic";
type CreateTarget = { kind: CreateKind; parent?: Item; unclassified?: boolean };
const CREATE_LABELS: Record<CreateKind, string> = {
  branch: "普通分类", direction: "选题方向", topic: "具体选题",
};
type DetailTab = "overview" | "content" | "children" | "resources" | "evaluation" | "attachments";

const TAB_NAMES: Record<DetailTab, string> = {
  overview: "概览", content: "调研", children: "具体选题", resources: "科研资源", evaluation: "评估", attachments: "附件",
};

export function Library({ token, workspaceId, tree, selected, sectionId, sectionVisit, epoch, guard, archived, onArchiveToggle, onSelect, onCompare, onMap, onVisit, onChanged, onError }: {
  token: string;
  workspaceId: string;
  tree: TreeEntry[];
  selected: string | null;
  sectionId: string | null;
  sectionVisit: number;
  epoch: number;
  guard: NavigationGuard;
  archived: boolean;
  onArchiveToggle: () => void;
  onSelect: (item: Item, revealArchived?: boolean) => Promise<boolean>;
  onCompare: (item: Item) => void;
  onMap: (item: Item) => void;
  onVisit: (item: Item) => void;
  onChanged: () => void;
  onError: (error: unknown) => void;
}) {
  const [create, setCreate] = useState<CreateTarget | "general" | null>(null);
  const [pendingMove,setPendingMove]=useState<{items:Item[];destination?:TreeDestination}|null>(null);
  const [pendingRename,setPendingRename]=useState<Item|null>(null);
  const [pendingManagement,setPendingManagement]=useState<Item|null>(null);
  const [importTarget, setImportTarget] = useState<Item | typeof UNCLASSIFIED_PARENT | null>(null);
  const [exportRoots, setExportRoots] = useState<Item[] | null>(null);
  const [childViews] = useState(() => new Map<string, ChildListMemory>());
  const {width,separator}=useTreeWidth(workspaceId);
  const active = tree.find(({ record }) => record.id === selected)?.record;
  async function afterDraft(action:()=>void|Promise<void>) {
    try {
      if (await guard.check()) await action();
    } catch(error) {onError(error);}
  }
  const openImport=(item:Item)=>void afterDraft(()=>setImportTarget(item));
  const openExport=(items:Item[])=>void afterDraft(()=>setExportRoots(items));
  const exportItem=exportRoots?.length===1?exportRoots[0]:null;
  return <div className="library-layout" style={width===null?undefined:{gridTemplateColumns:`${width}px 6px minmax(0, 1fr)`}}>
    <ResearchTree workspaceId={workspaceId} tree={tree} selected={selected} onSelect={onSelect} archived={archived}
      onArchiveToggle={()=>void afterDraft(onArchiveToggle)}
      onMove={(items,destination)=>void afterDraft(()=>setPendingMove({items,destination}))}
      onRename={item=>void afterDraft(async()=>{setPendingRename(await request<Item>(token,"record get",{id:item.id}));})}
      onManage={item=>void afterDraft(()=>setPendingManagement(item))}
      onImport={openImport} onExport={openExport}
      onCreateUnclassified={()=>void afterDraft(()=>setCreate({kind:"topic",unclassified:true}))}
      onImportUnclassified={()=>void afterDraft(()=>setImportTarget(UNCLASSIFIED_PARENT))}
      onCreate={() => setCreate("general")} />
    <div className="tree-separator" role="separator" aria-label="分类树宽度" aria-orientation="vertical" tabIndex={0}
      aria-valuemin={170} aria-valuemax={470} aria-valuenow={width??(window.innerWidth<=1150?193:240)}
      {...separator}/>
    <section className="work-area">
      {active ? <Detail key={active.id + ":" + field(active, "role")} token={token} item={active} tree={tree} sectionId={sectionId} sectionVisit={sectionVisit} epoch={epoch}
        guard={guard} archived={archived} onSelect={onSelect} onCompare={onCompare} onMap={onMap} onVisit={onVisit} onChanged={onChanged} onError={onError}
        childViews={childViews}
        onImport={openImport}
        onExport={openExport}
        onMove={items=>void afterDraft(()=>setPendingMove({items}))}
        onCreate={(kind) => setCreate(kind==="topic" && isUnclassifiedRoot(active)
          ? {kind,unclassified:true} : {kind,parent:active})} />
        : <Empty icon={Compass} title="选择一个分类、方向或选题"
          action={<Button variant="primary" icon={Plus} onClick={() => setCreate({ kind: "branch" })}>新建分类</Button>}>
          可以从宽泛的科研领域开始，再逐层细分到可调研的方向。
        </Empty>}
    </section>
    {create && <CreateForm token={token} target={create === "general" ? undefined : create} tree={tree}
      onCancel={() => setCreate(null)} onCreated={item => {
        setCreate(null); onChanged(); onSelect(item);
      }} />}
    {pendingMove&&<TreeMoveDialog token={token} items={pendingMove.items} tree={tree} initial={pendingMove.destination}
      onClose={()=>setPendingMove(null)} onChanged={onChanged}/>}
    {pendingRename&&<TreeRenameDialog token={token} item={pendingRename} onClose={()=>setPendingRename(null)} onChanged={onChanged}/>}
    {pendingManagement&&<RecordManagement token={token} item={pendingManagement} tree={tree}
      onClose={()=>setPendingManagement(null)} onChanged={onChanged}/>}
    {importTarget && <ImportDialog token={token} tree={tree} context={typeof importTarget==="string"?undefined:importTarget}
      unclassifiedContext={importTarget===UNCLASSIFIED_PARENT}
      onClose={()=>setImportTarget(null)} onChanged={onChanged} onOpen={onSelect}/>}
    {exportRoots && <ExportDialog token={token} workspaceId={workspaceId} tree={tree}
      item={exportItem?{id:exportItem.id,name:label(exportItem),kind:exportItem.kind,scopeId:exportItem.scope_id}:undefined}
      initialRoots={exportItem?undefined:exportRoots.map(record=>record.id)}
      onClose={()=>setExportRoots(null)}/>}
  </div>;
}

function Detail({ token, item, tree, sectionId, sectionVisit, epoch, guard, archived, childViews, onSelect, onCompare, onMap, onVisit, onChanged, onError,
  onMove, onCreate, onImport, onExport }: {
  token: string; item: Item; tree: TreeEntry[]; sectionId: string | null; sectionVisit:number; epoch: number; guard: NavigationGuard; archived:boolean;
  onSelect: (item: Item, revealArchived?:boolean) => void; onChanged: () => void; onError: (error: unknown) => void;
  onCompare: (item: Item) => void;
  onMap: (item: Item) => void;
  onVisit: (item: Item) => void;
  onMove: (items:Item[])=>void;
  onCreate: (kind: CreateKind) => void;
  childViews: Map<string, ChildListMemory>;
  onImport: (item: Item) => void;
  onExport: (items: Item[]) => void;
}) {
  const childViewKey = item.id + ":" + field(item, "role");
  const [childMemory] = useState<ChildListMemory>(() => childViews.get(childViewKey) ?? {});
  const [tab, setTab] = useState<DetailTab>(sectionId ? "content" : childMemory.resume ? "children" : "overview");
  const [referenceScope,setReferenceScope]=useState<"direct"|"summary"|null>(null);
  const detailBody = useRef<HTMLDivElement>(null);
  const [jumpSection,setJumpSection]=useState(sectionId);
  const [edit, setEdit] = useState(false);
  const [prompt, setPrompt] = useState(false);
  const [task, setTask] = useState(false);
  const [management,setManagement]=useState(false);
  const [history,setHistory]=useState(false);
  const [template,setTemplate]=useState<{preferredSectionKey?: string} | null>(null);
  const [linking,setLinking]=useState(false);
  const direction = item.kind === "category" && item.fields.role === "direction";
  const branch = item.kind === "category" && !direction;
  const overview=useResearchOverview(token,item.id,archived,epoch);
  const tabs: DetailTab[] = branch
    ? ["overview", "children", "content", "resources", ...(overview.data?.has_evaluation_history || tab==="evaluation" ? ["evaluation" as const] : []), "attachments"]
    : direction ? ["overview", "content", "children", "resources", "evaluation", "attachments"]
    : ["overview", "content", "resources", "evaluation", "attachments"];
  const directChildren = tree.filter(({ record }) => record.scope_id === item.id).map(({ record }) => record);
  const keyTopics=directChildren.filter(record=>field(record,"decision_status")==="prioritized"||field(record,"attention")==="high");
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

  useEffect(() => { if (sectionId) {setJumpSection(sectionId);setTab("content");} }, [sectionId,sectionVisit]);

  useLayoutEffect(() => {
    if (item.kind === "category") {
      childMemory.resume = tab === "children";
      childViews.set(childViewKey, childMemory);
    }
    if (tab !== "children") {
      const viewport = detailBody.current?.closest<HTMLElement>(".work-area");
      if (viewport) viewport.scrollTop = 0;
    }
  }, [item.kind, childMemory, childViewKey, childViews, tab]);

  async function changeTab(next: DetailTab, references: typeof referenceScope = null) {
    if (next === tab || !await guard.check()) return;
    if (next === "resources") setReferenceScope(references);
    setTab(next);
  }

  async function openSection(id:string){
    if (!await guard.check()) return;
    setJumpSection(id);setTab("content");
  }

  async function openManagement() {
    try {
      if (await guard.check()) setManagement(true);
    } catch(error) {onError(error);}
  }

  async function openContentTemplate(preferredSectionKey?: string) {
    try {
      if (await guard.check()) setTemplate({preferredSectionKey});
    } catch (error) { onError(error); }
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
          {(direction || isUnclassifiedRoot(item)) && <Button icon={Plus} variant="primary" onClick={() => onCreate("topic")}>新建选题</Button>}
          {branch && <Button icon={Plus} variant="primary" onClick={() => onCreate("direction")}>新建方向</Button>}
          <Button icon={Upload} onClick={()=>onImport(item)}>{branch?"导入领域或方向":direction?"导入具体选题":"导入选题包"}</Button>
          <Button icon={SlidersHorizontal} onClick={() => setEdit(true)}>编辑属性</Button>
          <Button icon={Clipboard} onClick={() => setPrompt(true)}>生成提示词</Button>
          <Button icon={Sparkles} onClick={() => setTask(true)}>生成调研任务</Button>
          <Button icon={Download} onClick={()=>onExport([item])}>导出</Button>
          <Button icon={GitFork} onClick={()=>onMap(item)}>查看关系图谱</Button>
          <Button icon={Link2} onClick={()=>{
            void (async()=>{try{if (await guard.check()) setLinking(true);}catch(error){onError(error);}})();
          }}>关联资料</Button>
          <Button icon={History} onClick={()=>setHistory(true)} aria-label="历史记录" title="历史记录"/>
          <Button icon={Ellipsis} onClick={()=>void openManagement()} aria-label="更多管理操作" title="更多管理操作"/>
        </div>
      </div>
      <div className="detail-tags">
        <Status state={item.fields.research_status === "researching" ? "pending" : ""}>
          {researchStatus[field(item, "research_status")] ?? "未调研"}
        </Status>
        {item.kind === "topic" && <span className="tag">{decisionStatus[field(item, "decision_status")] ?? "候选"}</span>}
        {field(item,"attention")==="high"&&<span className="tag">高关注</span>}
        {words(item, "keywords").map((keyword, index) => <span className="tag" key={keyword + index}>{keyword}</span>)}
      </div>
      <div className="detail-progress"><ContentProgress token={token} owner={item.id} epoch={epoch}/>
        <Button variant="ghost" onClick={() => void openContentTemplate()}>应用内容模板</Button></div>
    </div>
    <nav className="tabs" aria-label="详情页签">
      {tabs.map(value => <button type="button" key={value} aria-current={value === tab ? "page" : undefined}
        onClick={() => void changeTab(value)}>{value==="children"&&branch?"子分类":value==="evaluation"&&branch?"历史评估":TAB_NAMES[value]}</button>)}
    </nav>
    <div className="detail-body" ref={detailBody}>
      {tab === "overview" && <div className="overview">
        <section className="overview-text"><h2>研究概述</h2><p>{field(item, "summary") || "尚未填写简介。"}</p></section>
        <ResearchSnapshot item={item} branch={branch} children={directChildren} {...overview}
          onSection={id=>void openSection(id)} onReferences={summary=>void changeTab("resources",summary?"summary":"direct")}/>
        {directChildren.length > 0 && <section><div className="section-title"><h2>{branch ? "直接子分类" : keyTopics.length?"重点选题":"具体选题"}</h2><Button onClick={() => void changeTab("children")}>查看全部<ArrowDownRight size={15}/></Button></div>
          {branch?<RecordRows records={directChildren.slice(0,5)} onSelect={onSelect}/>:
            <ImportantTopics items={(keyTopics.length?keyTopics:directChildren).slice(0,5)} data={overview.data} onOpen={onSelect}/>}
        </section>}
        <RelatedObjects token={token} owner={item} tree={tree} epoch={epoch} onSelect={onSelect} onChanged={onChanged}/>
      </div>}
      {tab === "content" && <Sections token={token} owner={item} chosen={jumpSection} chosenVersion={sectionVisit} epoch={epoch} includeArchived={archived}
        guard={guard} onVisit={onVisit} onChanged={onChanged} onError={onError}
        onImport={onImport} onExport={section=>onExport([section])} onApplyTemplate={() => void openContentTemplate()}/>}
      {tab === "children" && <ResearchChildren token={token} branch={branch} items={directChildren} tree={tree} data={overview.data}
        loading={!overview.data&&!overview.failure} memory={childMemory}
        onOpen={onSelect} onMove={onMove} onCreateBranch={()=>onCreate("branch")}
        onImport={()=>onImport(item)} onExport={onExport} onChanged={onChanged}/>}
      {tab === "resources" && <Links token={token} owner={item} types={["reference", "resource"]} epoch={epoch}
        guard={guard} includeArchived={archived} initialSummary={referenceScope==="summary"}
        initialMaterialType={referenceScope?"reference":""}
        referenceTargets={tree}
        onOpenOwner={onSelect} onVisit={onVisit} onChanged={onChanged} onError={onError} />}
      {tab === "attachments" && <Links token={token} owner={item} types={["attachment"]} epoch={epoch}
        guard={guard} includeArchived={archived} onOpenOwner={onSelect} onVisit={onVisit} onChanged={onChanged} onError={onError} />}
      {tab === "evaluation" && <EvaluationHistory token={token} owner={item} epoch={epoch} onChanged={onChanged}
        onOpen={onSelect} onCompare={()=>onCompare(item)}/>}
    </div>
    {edit && <EditItem token={token} item={item} onCancel={() => setEdit(false)} onSaved={() => { setEdit(false); onChanged(); }} />}
    {prompt && <PromptPreview token={token} target={item} onClose={() => setPrompt(false)} />}
    {task && <TaskDialog token={token} target={item} epoch={epoch} onClose={() => setTask(false)} onChanged={onChanged}
      onApplyTemplate={sectionKey => void openContentTemplate(sectionKey)}/>}
    {management&&<RecordManagement token={token} item={item} tree={tree} onChanged={onChanged} onClose={()=>setManagement(false)}/>}
    {history&&<RecordHistory token={token} record={item} onChanged={onChanged} onClose={()=>setHistory(false)}/>}
    {template&&<ApplyContentTemplate token={token} item={item} preferredSectionKey={template.preferredSectionKey}
      onChanged={onChanged} onClose={() => setTemplate(null)}/>}
    {linking&&<Suspense fallback={<p className="muted" role="status">正在加载资料选择器</p>}>
      <MaterialPicker token={token} owner={item} types={["reference","resource","attachment"]}
        guard={guard} onClose={()=>setLinking(false)} onSaved={onChanged}/>
    </Suspense>}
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
  const [candidatePage, setCandidatePage] = useState(0);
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
  const paths = useMemo(()=>treePathLabels(tree),[tree]);
  const queryTerm = query.trim().normalize("NFKC").toLocaleLowerCase();
  const matches = dialog === "add" ? tree.filter(({record}) => canUse(record) &&
    (paths.get(record.id)??label(record)).normalize("NFKC").toLocaleLowerCase().includes(queryTerm)) : [];
  const pages = Math.max(1, Math.ceil(matches.length / 100));
  const page = Math.min(candidatePage, pages - 1);
  const choices = matches.slice(page*100,(page+1)*100);
  const selected = tree.find(({record})=>record.id===candidate)?.record;
  async function save(remove = false) {
    setBusy(true); setFailure("");
    try {
      if (dialog === "add") {
        if (!selected || !canUse(selected)) throw new Error("请选择有效的关联对象");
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
      setDialog("add"); setAction("cross"); setQuery(""); setCandidatePage(0); setCandidate(""); setNote(""); setFailure("");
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
          <label>关联类型<select value={action} onChange={event => { setAction(event.target.value as typeof action); setCandidate("");setCandidatePage(0); }}>
            <option value="cross">{owner.kind === "topic" ? "交叉方向或分类" : "交叉选题"}</option>
            <option value="related_to">相关对象</option><option value="depends_on">依赖</option>
          </select></label>
          <label>查找对象<input value={query} placeholder="输入名称或上级路径" onChange={event => {
            setQuery(event.target.value); setCandidate("");setCandidatePage(0);
          }} autoFocus/></label>
          <label>目标<select value={candidate} onChange={event => setCandidate(event.target.value)} required>
            <option value="">请选择</option>
            {selected&&!choices.some(({record})=>record.id===selected.id)&&
              <option value={selected.id}>{paths.get(selected.id)??label(selected)} · {itemType(selected)}</option>}
            {choices.map(({record}) => <option key={record.id} value={record.id}>{paths.get(record.id)??label(record)} · {itemType(record)}</option>)}
          </select></label>
          <p className="muted" role="status">匹配 {matches.length.toLocaleString()} 个对象{candidate?" · 已选择目标":""}</p>
          <Pagination page={page} pages={pages} label="关联目标分页" onChange={setCandidatePage}/>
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
    const Icon = treeIcon(record);
    return <button type="button" className="record-row" key={record.id} onClick={() => onSelect(record)}>
      <Icon size={18}/><span>{label(record)}</span>
      <small>{researchStatus[field(record, "research_status")] ?? itemType(record)}</small>
      <ChevronRight size={15}/>
    </button>;
  })}</div>;
}

async function readSections(token: string, ownerId: string, includeArchived: boolean): Promise<Item[]> {
  const records: Item[] = [];
  let cursor: string | null = null;
  do {
    const page: Page<Item> = await request(token, "section list", {scope_id: ownerId, include_archived:includeArchived, limit: 200, cursor});
    records.push(...page.items);
    cursor = page.next_cursor;
  } while (cursor);
  return records.sort((left, right) => sectionOrder(left) - sectionOrder(right) || label(left).localeCompare(label(right))
    || left.id.localeCompare(right.id));
}

function sectionOrder(record: Item | undefined): number {
  return Number(record?.fields.sort_order ?? 0);
}

export function Sections({ token, owner, chosen, chosenVersion = 0, epoch, guard, includeArchived = false, onVisit, onChanged, onError, onImport, onExport, onApplyTemplate }: {
  token: string; owner: Item; chosen: string | null; epoch: number; guard: NavigationGuard;
  chosenVersion?:number; includeArchived?:boolean;
  onVisit?: (item:Item)=>void; onChanged: () => void; onError: (error: unknown) => void;
  onImport?: (item:Item)=>void; onExport?: (item:Item)=>void;
  onApplyTemplate?: ()=>void;
}) {
  const [records, setRecords] = useState<Item[] | null>(null);
  const [current, setCurrent] = useState<string | null>(chosen);
  const [adding, setAdding] = useState(false);
  const [materials, setMaterials] = useState(false);
  const [prompt, setPrompt] = useState<Item | null>(null);
  const [newTitle, setNewTitle] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const [loadError, setLoadError] = useState("");
  const [attempt, setAttempt] = useState(0);

  useEffect(() => { if (chosen) setCurrent(chosen); }, [chosen,chosenVersion]);
  useEffect(() => {
    let active = true;
    setLoadError("");
    void readSections(token, owner.id, includeArchived).then(ordered => {
      if (!active) return;
      setRecords(ordered);
      setCurrent(previous => ordered.some(record => record.id === previous) ? previous : ordered[0]?.id ?? null);
    }).catch(failure => { if (active) setLoadError(errorText(failure)); });
    return () => { active = false; };
  }, [token, owner.id, epoch, attempt, includeArchived]);

  async function add() {
    if (busy || !newTitle.trim()) return;
    setBusy(true); setError("");
    try {
      if (!await guard.check()) return;
      const key = "custom_" + crypto.randomUUID().replaceAll("-", "");
      const result = await request<BatchResult>(token, "section create", { fields: {
        title: newTitle, key, owner_id: owner.id, owner_type: owner.kind,
        sort_order: Math.max(sectionOrder(records?.at(-1)), 0) + 10,
      } });
      const section=result.data.results[0];
      setCurrent(section?.id??null);
      if(section)onVisit?.(section);
      setAdding(false); setNewTitle(""); onChanged();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }
  const selected = records?.find(record => record.id === current) ?? records?.[0];
  const index = selected && records ? records.findIndex(record=>record.id===selected.id) : -1;

  async function moveSection(offset: -1 | 1) {
    const neighbor = records?.[index + offset];
    if (busy || !selected || !neighbor) return;
    setBusy(true); setError("");
    try {
      if (!await guard.check()) return;
      const {workspace_revision} = await request<Info>(token, "workspace info");
      const latest = await readSections(token, owner.id, includeArchived);
      const from = latest.findIndex(record=>record.id===selected.id);
      const to = from + offset;
      const first = Math.min(from, to);
      const second = first + 1;
      const upper = latest[first];
      const lower = latest[second];
      if (!upper || !lower || from < 0 || latest[to]?.id!==neighbor.id) {
        setRecords(latest);
        throw new Error("板块顺序已变化，请核对后重试。");
      }
      const firstOrder = sectionOrder(upper);
      const secondOrder = sectionOrder(lower);
      const canSwap = firstOrder < secondOrder
        && (first===0 || sectionOrder(latest[first-1])<firstOrder)
        && (second===latest.length-1 || sectionOrder(latest[second+1])>secondOrder);
      latest.splice(first,2,lower,upper);
      const changes = canSwap
        ? [{record:lower,order:firstOrder},{record:upper,order:secondOrder}]
        : latest.map((record,position)=>({record,order:position*10}));
      const operations = changes.filter(({record,order})=>sectionOrder(record)!==order).map(({record,order})=>({
        action:"update", id:record.id, expect_revision:record.revision, fields:{sort_order:order},
      }));
      const result = await request<BatchResult>(token,"batch apply",{expect_workspace_revision:workspace_revision,operations});
      const updated = new Map(result.data.results.map(record=>[record.id,record]));
      setRecords(latest.map(record=>updated.get(record.id)??record));
      onChanged();
    } catch (failure) { setError(errorText(failure)); }
    finally { setBusy(false); }
  }

  return <div className="sections">
    <aside className="section-menu" aria-label="板块目录">
      <div className="section-menu-title"><h2>板块目录</h2><Button icon={Plus} variant="ghost" onClick={() => {setError("");setAdding(true);}} aria-label="添加板块" disabled={busy || records===null} /></div>
      {!!records?.length&&<div className="section-order">
        <Button icon={ArrowUp} variant="ghost" aria-label="将当前板块上移" disabled={busy || index<=0} onClick={()=>void moveSection(-1)}/>
        <Button icon={ArrowDown} variant="ghost" aria-label="将当前板块下移" disabled={busy || index<0 || index>=records.length-1} onClick={()=>void moveSection(1)}/>
      </div>}
      {records?.map(record => <button type="button" key={record.id} className={selected?.id === record.id ? "active" : ""}
        onClick={() => { void (async () => {
          if (selected?.id === record.id || await guard.check()) {
            setCurrent(record.id);setNotice("");onVisit?.(record);
          }
        })(); }}><FileText size={15}/><span>{label(record)}{record.archived_at&&<small> · 已归档</small>}</span></button>)}
    </aside>
    <div className="section-content">
    {loadError&&<div className="inline-alert" role="alert"><p>{loadError}</p><Button onClick={()=>setAttempt(value=>value+1)}>重新读取板块</Button></div>}
    {error&&!adding&&<p className="form-error" role="alert">{error}</p>}
    {notice&&<p className="muted" role="status">{notice}</p>}
    {selected ? <>
      <div className="section-actions">
        <Button icon={Clipboard} onClick={()=>setPrompt(selected)}>复制板块提示词</Button>
        {onImport&&<Button icon={Upload} onClick={()=>onImport(selected)}>导入更新包</Button>}
        {onExport&&<Button icon={Download} onClick={()=>onExport(selected)}>导出板块数据包</Button>}
      </div>
      <Suspense fallback={<div className="muted">正在加载编辑器</div>}>
        <Editor key={selected.id} token={token} item={selected} guard={guard} onSaved={onChanged} onDeleted={deleted=>{
          setRecords(previous=>previous?.filter(record=>record.id!==deleted.id)??null);
          setCurrent(null);setNotice("已将「"+label(deleted)+"」移入回收站");onChanged();
        }}/>
      </Suspense>
      <details className="section-materials" onToggle={event => setMaterials(event.currentTarget.open)}>
        <summary>本板块的文献、资源和附件</summary>
        {materials && <>
          <Links key={selected.id + "materials"} token={token} owner={selected} types={["reference", "resource"]} epoch={epoch}
            guard={guard} onVisit={onVisit} onChanged={onChanged} onError={onError}/>
          <Links key={selected.id + "attachments"} token={token} owner={selected} types={["attachment"]} epoch={epoch}
            guard={guard} onVisit={onVisit} onChanged={onChanged} onError={onError}/>
        </>}
      </details>
    </> : !loadError&&<Empty icon={FileText} title={records === null ? "正在读取板块" : "还没有调研板块"}
      action={records && <div className="inline-actions">
        <Button icon={Plus} onClick={()=>{setError("");setAdding(true);}}>添加板块</Button>
        {onApplyTemplate && <Button onClick={onApplyTemplate}>应用内容模板</Button>}
      </div>}/>}
    </div>
    {adding && <Modal title="添加调研板块" onClose={() => setAdding(false)}>
      <form onSubmit={event => { event.preventDefault(); void add(); }}>
        <label>板块名称<input value={newTitle} onChange={event => setNewTitle(event.target.value)} required autoFocus /></label>
        {error && <p className="form-error" role="alert">{error}</p>}
        <div className="modal-actions"><Button onClick={() => setAdding(false)}>取消</Button>
          <Button variant="primary" type="submit" disabled={busy}>添加板块</Button></div>
      </form>
    </Modal>}
    {prompt&&<PromptPreview token={token} target={prompt} onClose={()=>setPrompt(null)}/>}
  </div>;
}

export function CreateForm({ token, target, tree, onCancel, onCreated }: {
  token: string; target?: CreateTarget; tree: TreeEntry[]; onCancel: () => void; onCreated: (item: Item) => void;
}) {
  const [selectedKind, setSelectedKind] = useState<CreateKind>("branch");
  const [parentId, setParentId] = useState("");
  const [title, setTitle] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const kind = target?.kind ?? selectedKind;
  const fixedParent = target?.parent;
  const unclassified = kind === "topic" && (target?.unclassified === true || !fixedParent && parentId === UNCLASSIFIED_PARENT);
  const candidates = useMemo(() => tree.filter(({ record }) => !record.deleted_at && record.kind === "category" &&
    record.fields.role === (kind === "topic" ? "direction" : "branch")), [kind, tree]);
  const chosen = candidates.find(({ record }) => record.id === (fixedParent?.id ?? parentId))?.record;
  const paths = useMemo(() => treePathLabels(tree), [tree]);
  const locations = useMemo(() => treeLocationChoices(candidates, paths), [candidates, paths]);
  const parentLabel = kind === "topic" ? "主方向" : "上级分类";
  const similar = useSimilarTopics(token, title, kind === "topic");
  const canCreate = Boolean(!busy && !similar.pending && title.trim() && (unclassified || chosen || (!fixedParent && kind !== "topic")));
  async function create() {
    if (!canCreate) return;
    setBusy(true); setError("");
    try {
      const group = kind === "topic" ? "topic" : "category";
      const fields = kind === "topic" ? { title, direction_id: chosen?.id }
        : { title, role: kind, parent_id: chosen?.id ?? null };
      const result = await request<BatchResult>(token, group + " create", {fields, ...(unclassified?{unclassified:true}:{})});
      const item = result.data.results[0];
      if (!item) throw new Error("创建结果缺少对象");
      onCreated(item);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }
  return <Modal title={target ? "新建" + CREATE_LABELS[kind] : "新建科研对象"} onClose={()=>{if(!busy)onCancel();}}>
    <form onSubmit={event => { event.preventDefault(); void create(); }}>
      {!target && <label>类型<select value={kind} disabled={busy} onChange={event => {
        setSelectedKind(event.target.value as CreateKind);setParentId("");
      }}>
        {Object.entries(CREATE_LABELS).map(([value, name]) => <option key={value} value={value}>{name}</option>)}
      </select></label>}
      <label>名称<input required value={title} disabled={busy} onChange={event => setTitle(event.target.value)} autoFocus /></label>
      <SimilarTopicNotice check={similar} directionId={chosen?.id}/>
      {fixedParent ? <label>{parentLabel}<input value={paths.get(fixedParent.id) ?? label(chosen ?? fixedParent)} readOnly /></label>
      : target?.unclassified ? <label>{parentLabel}<input value="未分类" readOnly /></label>
      : <LocationPicker key={kind} name={parentLabel} choices={locations} required={kind === "topic"}
        disabled={busy} value={unclassified ? UNCLASSIFIED_PARENT : chosen?.id ?? ""} onChange={setParentId}>
        <option value="">{kind === "topic" ? "请选择方向" : "工作区根目录"}</option>
        {kind==="topic" && <option value={UNCLASSIFIED_PARENT}>未分类</option>}
      </LocationPicker>}
      {!fixedParent && chosen && <p className="quiet-note path-hint">所选位置 · {paths.get(chosen.id) ?? label(chosen)}</p>}
      {fixedParent && !chosen && <p className="form-error" role="alert">当前{parentLabel}已不可用，请重新打开新建窗口。</p>}
      {error && <p className="form-error" role="alert">{error}</p>}
      <div className="modal-actions"><Button onClick={onCancel} disabled={busy}>取消</Button>
        <Button variant="primary" type="submit" disabled={!canCreate}>创建</Button></div>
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
  const similar = useSimilarTopics(token, title, item.kind === "topic" && title.trim() !== label(item).trim(), item.id);
  async function save() {
    if (busy || similar.pending) return;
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
      <SimilarTopicNotice check={similar} directionId={item.scope_id}/>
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
        <Button variant="primary" type="submit" disabled={busy || similar.pending}>保存属性</Button></div>
    </form>
  </Modal>;
}

interface LinkRow {link:Item;to:Item;availability?:string|null;owner?:Item;owner_path?:string[]}

function attachmentName({link,to}:LinkRow) {
  return field(link,"display_name_override") || label(to);
}

function ReferenceGroup({group,ownerId,token,includeArchived,open,onOpenChange,onOpen,onOpenOwner,onReuse}:{
  token:string;includeArchived:boolean;
  open:boolean;onOpenChange:(open:boolean)=>void;
  group:LinkRow[];ownerId:string;onOpen:(row:LinkRow)=>void;onOpenOwner?:(owner:Item)=>void;onReuse?:(item:Item)=>void;
}) {
  const [page,setPage]=useState(0);
  const [expandedEvidence,setExpandedEvidence]=useState<string|null>(null);
  const pages=Math.max(1,Math.ceil(group.length/25));
  const index=Math.min(page,pages-1);
  const reference=group[0]?.to;
  if(!reference)return null;
  return <details className="reference-group" open={open} onToggle={event=>onOpenChange(event.currentTarget.open)}>
    <summary>{label(reference)}<small className="muted">{group.length} 处关联</small></summary>
    {open&&<>
      {onReuse && !reference.archived_at && <div className="reference-group-actions">
        <Button icon={Link2} onClick={()=>onReuse(reference)}>关联到其他对象</Button>
      </div>}
      {group.slice(index*25,(index+1)*25).map(row=>{
        const linkedOwner=row.owner;
        const path=row.owner_path?.join(" / ") || (linkedOwner ? label(linkedOwner) : "");
        const expanded=expandedEvidence===row.link.id;
        return <div className="reference-group-citation" key={row.link.id}>
          <div className="record-row static">
            {onOpenOwner&&linkedOwner&&linkedOwner.id!==ownerId
              ? <button type="button" className="record-detail-button" title="打开关联位置" onClick={()=>onOpenOwner(linkedOwner)}>{path}</button>
              : <span>{path}</span>}
            {field(row.link,"note")&&<small>{field(row.link,"note")}</small>}
            <Button aria-label={`${path}的文献证据`} aria-expanded={expanded}
              onClick={()=>setExpandedEvidence(expanded?null:row.link.id)}>{expanded?"收起证据":"展开证据"}</Button>
            <Button onClick={()=>onOpen(row)}>打开文献详情</Button>
          </div>
          {expanded&&<EvidenceRows key={String(includeArchived)} token={token} ownerLink={row.link.id}
            includeArchived={includeArchived} readOnly/>}
        </div>;
      })}
      <Pagination page={index} pages={pages} label={`${label(reference)}关联分页`} onChange={setPage}/>
    </>}
  </details>;
}

export function Links({ token, owner, types, epoch, guard, includeArchived=false, initialSummary=false, initialMaterialType="", referenceTargets, onOpenOwner, onVisit, onChanged, onError }: {
  token: string; owner: Item; types: MaterialKind[]; epoch: number;
  guard: NavigationGuard; includeArchived?:boolean; initialSummary?:boolean; initialMaterialType?:string;
  referenceTargets?: TreeEntry[];
  onOpenOwner?:(item:Item,revealArchived?:boolean)=>void;
  onVisit?:(item:Item)=>void; onChanged: () => void; onError: (error: unknown) => void;
}) {
  const [summary,setSummary]=useState(initialSummary);
  const [loaded,setLoaded]=useState<{key:string;rows:LinkRow[];complete:boolean}|null>(null);
  const [loadError,setLoadError]=useState<{key:string;message:string}|null>(null);
  const [loadAttempt,setLoadAttempt]=useState(0);
  const [resultPage,setResultPage]=useState(0);
  const [picking, setPicking] = useState(false);
  const [working, setWorking] = useState(false);
  const [notice, setNotice] = useState("");
  const [activeItem,setActiveItem]=useState<LinkRow|null>(null);
  const [openReferences,setOpenReferences]=useState<ReadonlySet<string>>(()=>new Set());
  const [reuseReference,setReuseReference]=useState<Item|null>(null);
  const [resourceForm,setResourceForm]=useState(false);
  const [folderData, setFolderData] = useState<{key:string;items:Item[]}|null>(null);
  const [folderError,setFolderError]=useState<{key:string;message:string}|null>(null);
  const [folderAttempt,setFolderAttempt]=useState(0);
  const [currentFolder, setCurrentFolder] = useState("");
  const [folderDialog,setFolderDialog]=useState<{folder:Item|null}|null>(null);
  const [attachmentQuery,setAttachmentQuery]=useState("");
  const [materialType,setMaterialType]=useState(initialMaterialType);
  const [attachmentOrder,setAttachmentOrder]=useState<"name"|"size"|"updated">("name");
  const [attachmentLayout,setAttachmentLayout]=useState<"list"|"grid">("list");
  const [checkedLinks,setCheckedLinks]=useState<string[]>([]);
  const [batchSave,setBatchSave]=useState<string[]|null>(null);
  const attachments = types.includes("attachment");
  const attachmentListClass=attachments&&attachmentLayout==="grid"?"record-list attachment-grid":"record-list";
  const supportsSummary=owner.kind==="topic"||owner.kind==="category"&&owner.fields.role==="direction";
  const groupKey = types.join(",");
  const loadKey=JSON.stringify([token,owner.id,groupKey,includeArchived,summary,epoch,loadAttempt]);
  const loadFailure=loadError?.key===loadKey?loadError.message:"";
  const rows=loaded?.key===loadKey?loaded.rows:null;
  const folderKey=JSON.stringify([token,owner.id]);
  const folderRequestKey=JSON.stringify([folderKey,epoch,folderAttempt]);
  const folderFailure=folderError?.key===folderRequestKey?folderError.message:"";
  const folders=folderData?.key===folderKey?folderData.items:[];
  const folderLoading=attachments&&!summary&&folderData?.key!==folderKey&&!folderFailure;
  const loading=(!loadFailure&&(loaded?.key!==loadKey||!loaded.complete))||folderLoading;
  const folder = folders.find(item => item.id === currentFolder);
  const folderId = folder?.id ?? "";
  const resultStart=useRef<HTMLDivElement>(null);
  useEffect(()=>setResultPage(0),[token,owner.id,summary,attachmentQuery,materialType,attachmentOrder,folderId]);
  const onDropAdded=useCallback((count:number)=>{
    setNotice(`已添加 ${count} 个附件`);
    onChanged();
  },[onChanged]);
  const dropArea=useAttachmentDropTarget(token,owner.id,folderId||null,attachments&&!summary,onError,onDropAdded);
  useEffect(()=>{
    setCurrentFolder("");setAttachmentQuery("");setCheckedLinks([]);setBatchSave(null);
    setOpenReferences(new Set());
  },[owner.id,token]);
  useEffect(() => {
    if (!attachments) return;
    let active = true;
    setFolderError(null);
    void request<Item[]>(token, "attachment folders", {owner_id: owner.id})
      .then(items => { if (active) setFolderData({key:folderKey,items}); })
      .catch(error => { if (active) setFolderError({key:folderRequestKey,message:errorText(error)}); });
    return () => { active = false; };
  }, [attachments, epoch, folderKey, folderRequestKey, owner.id, token]);
  useEffect(() => {
    let active = true;
    setLoadError(null);setLoaded({key:loadKey,rows:[],complete:false});
    const all:LinkRow[]=[];
    async function load() {
      let cursor:string|null=null;
      let revision:number|null=null;
      let displayed=0;
      do {
        const result:Page<LinkRow>&{workspace_revision:number}=await request(token,"relation materials",{
          owner_id:owner.id,to_types:groupKey.split(","),include_archived:includeArchived,
          direct_only:!summary,limit:cursor?100:25,cursor,
        });
        if (!active) return;
        if(revision!==null&&result.workspace_revision!==revision){
          all.length=0;
          throw new Error("读取期间工作区发生变化，请重新读取关联资料。");
        }
        revision=result.workspace_revision;
        cursor=result.next_cursor;
        all.push(...(summary?result.items:result.items.map(row=>({...row,owner:undefined,owner_path:undefined}))));
        if(displayed===0||!cursor||all.length-displayed>=200){
          displayed=all.length;setLoaded({key:loadKey,rows:[...all],complete:!cursor});
        }
      } while (active&&cursor);
    }
    void load().catch(error=>{if(active){
      setLoaded({key:loadKey,rows:[...all],complete:false});setLoadError({key:loadKey,message:errorText(error)});
    }});
    return () => { active = false; };
  }, [loadKey,groupKey,includeArchived,owner.id,summary,token]);
  async function pick() {
    try {
      if (await guard.check()) setPicking(true);
    } catch (error) { onError(error); }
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
  const search=attachmentQuery.trim().normalize("NFKC").toLocaleLowerCase();
  const matches=(value:string)=>value.normalize("NFKC").toLocaleLowerCase().includes(search);
  const checked=new Set(checkedLinks);
  const folderIds=new Set(folders.map(item=>item.id));
  const inActiveFolder=(link:Item)=>!field(link,"folder_id")||folderIds.has(field(link,"folder_id"));
  const selectedLinks=rows?.filter(({link,availability})=>checked.has(link.id)&&availability==="available"&&inActiveFolder(link))
    .map(({link})=>link.id)??[];
  const path: Item[] = [];
  let parent = folder;
  while (parent && !path.includes(parent)) {
    path.unshift(parent);
    const parentId = field(parent, "parent_folder_id");
    parent = folders.find(item => item.id === parentId);
  }
  function openFolder(id:string) {
    setCurrentFolder(id);setAttachmentQuery("");
  }
  const subfolders=summary ? [] : folders.filter(item=>search ? matches(label(item)) : field(item,"parent_folder_id")===folderId);
  const visibleRows=attachments ? rows?.filter(row=>{
    const entryFolder=field(row.link,"folder_id");
    if (!summary&&!inActiveFolder(row.link)) return false;
    if (!search) return summary||entryFolder===folderId;
    return [attachmentName(row),label(row.to),field(row.to,"original_name"),field(row.to,"description"),field(row.to,"source_note"),
      field(row.link,"purpose"),field(row.link,"note"),...words(row.to,"tags"),...(row.owner_path??[])].some(matches);
  }).sort((left,right)=>{
    const byName=attachmentName(left).localeCompare(attachmentName(right),"zh-CN");
    if (attachmentOrder==="size") return Number(right.to.fields.size_bytes??0)-Number(left.to.fields.size_bytes??0)||byName;
    if (attachmentOrder==="updated") return right.to.updated_at.localeCompare(left.to.updated_at)||byName;
    return byName;
  }) : rows?.filter(row=>{
    const type=row.to.kind==="reference"?"reference":field(row.to,"type");
    return (!materialType||materialType===type)&&(!search||[
      label(row.to),field(row.to,"summary"),field(row.to,"url"),field(row.to,"doi"),field(row.to,"organization"),
      field(row.to,"source_note"),field(row.link,"note"),...words(row.to,"authors"),...words(row.to,"tags"),
      ...words(row.to,"keywords"),...(row.owner_path??[]),
    ].some(matches));
  });
  const referenceGroups=new Map<string,LinkRow[]>();
  const materialGroups=new Map<string,LinkRow[]>();
  for(const row of visibleRows??[]){
    if(summary&&row.to.kind==="reference"){
      if (!referenceGroups.has(row.to.id)) referenceGroups.set(row.to.id,[]);
    }else{
      const key=attachments?"":row.to.kind==="reference"?"参考文献":resourceType(row.to);
      const group=materialGroups.get(key)??[];
      group.push(row);materialGroups.set(key,group);
    }
  }
  if (referenceGroups.size) {
    for (const row of rows ?? []) {
      if (row.to.kind === "reference") referenceGroups.get(row.to.id)?.push(row);
    }
  }
  type MaterialResult = {kind:"folder";folder:Item}|{kind:"reference";id:string;group:LinkRow[]}
    |{kind:"material";category:string;row:LinkRow};
  const results:MaterialResult[]=[];
  for(const item of subfolders)results.push({kind:"folder",folder:item});
  for(const [id,group] of referenceGroups)results.push({kind:"reference",id,group});
  for(const [category,group] of materialGroups)for(const row of group)results.push({kind:"material",category,row});
  const resultPages=Math.max(1,Math.ceil(results.length/50));
  const resultIndex=Math.min(resultPage,resultPages-1);
  const pageResults=results.slice(resultIndex*50,(resultIndex+1)*50);
  const shownFolders=pageResults.flatMap(result=>result.kind==="folder"?[result.folder]:[]);
  const shownReferences=pageResults.flatMap(result=>result.kind==="reference"?[result]:[]);
  const shownMaterials=new Map<string,LinkRow[]>();
  for(const result of pageResults)if(result.kind==="material"){
    const group=shownMaterials.get(result.category)??[];
    group.push(result.row);shownMaterials.set(result.category,group);
  }
  function changeResultPage(page:number){
    setResultPage(page);resultStart.current?.scrollIntoView({block:"start"});
  }
  function changeScope(next:boolean) {
    if(next===summary)return;
    setSummary(next);setNotice("");setLoadError(null);setCheckedLinks([]);setActiveItem(null);
  }
  function openRow(row:LinkRow){setActiveItem(row);onVisit?.(row.to);}
  function changeReferenceOpen(id:string, open:boolean) {
    setOpenReferences(previous => {
      if (previous.has(id) === open) return previous;
      const next = new Set(previous);
      if (open) next.add(id);
      else next.delete(id);
      return next;
    });
  }
  return <section ref={dropArea} data-drop-owner={attachments&&!summary?owner.id:undefined}
    data-drop-folder={attachments&&!summary?folderId:undefined}>
    <div className="section-title"><h2>{attachments ? "附件" : "关联资料"}</h2>
      {supportsSummary&&<div className="segmented" role="group" aria-label={attachments?"附件范围":"科研资源范围"}>
        <button type="button" aria-pressed={!summary} onClick={()=>changeScope(false)}>直接关联</button>
        <button type="button" aria-pressed={summary} onClick={()=>changeScope(true)}>
          {attachments||owner.kind==="topic"?"汇总":"含下属选题"}
        </button>
      </div>}
      {!summary&&<div className="page-actions">
        {attachments && <>
          <Button icon={FolderPlus} onClick={()=>setFolderDialog({folder:null})} disabled={working}>新建文件夹</Button>
          <Button icon={FolderOpen} onClick={() => void add(true)} disabled={working}>添加目录</Button>
          <Button icon={Plus} variant="primary" onClick={() => void add(false)} disabled={working}>添加文件</Button>
        </>}
        {!attachments&&<Button icon={Plus} onClick={()=>setResourceForm(true)}>新建科研资源</Button>}
        <Button icon={Link2} onClick={() => void pick()}>关联已有{attachments ? "附件" : "资料"}</Button>
      </div>}
    </div>
    {attachments&&!summary&&<p className="muted">可将文件或文件夹拖到附件区域。</p>}
    {notice && <p className="muted" role="status">{notice}</p>}
    {loadFailure&&<div className="attachment-controls"><p className="form-error" role="alert">{loadFailure}
      {rows?.length?` · 仅显示已读取的 ${rows.length.toLocaleString()} 条关联`:""}</p>
      <Button onClick={()=>setLoadAttempt(value=>value+1)}>重试读取</Button></div>}
    {attachments&&!summary&&folderFailure&&<div className="attachment-controls">
      <p className="form-error" role="alert">附件文件夹读取失败：{folderFailure}
        {folderData?.key===folderKey?" · 当前显示上次读取的文件夹":""}</p>
      <Button onClick={()=>setFolderAttempt(value=>value+1)}>重试读取文件夹</Button></div>}
    {loading&&<p className="muted" role="status">正在读取关联资料 · 已载入 {(rows?.length??0).toLocaleString()} 条，搜索和数量会随加载更新。</p>}
    {!attachments&&<div className="attachment-controls">
      <input type="search" aria-label="搜索文献和科研资源" placeholder="搜索文献和科研资源" value={attachmentQuery}
        onChange={event=>setAttachmentQuery(event.target.value)}/>
      <label className="toolbar-label">资料类型<select value={materialType} onChange={event=>setMaterialType(event.target.value)}>
        <option value="">全部</option>
        {types.includes("reference")&&<option value="reference">参考文献</option>}
        {types.includes("resource")&&RESOURCE_TYPES.map(([value,title])=><option key={value} value={value}>{title}</option>)}
      </select></label>
    </div>}
    {attachments&&<div className="attachment-controls">
      <input type="search" aria-label={summary?"搜索附件或所属对象":"搜索附件和文件夹"}
        placeholder={summary?"搜索附件或所属对象":"搜索附件和文件夹"} value={attachmentQuery}
        onChange={event=>setAttachmentQuery(event.target.value)}/>
      <label className="toolbar-label">排序<select value={attachmentOrder}
        onChange={event=>setAttachmentOrder(event.target.value as typeof attachmentOrder)}>
        <option value="name">名称</option><option value="size">大小</option><option value="updated">更新时间</option>
      </select></label>
      <div className="segmented" role="group" aria-label="附件布局">
        <button type="button" aria-label="列表" title="列表" aria-pressed={attachmentLayout==="list"}
          onClick={()=>setAttachmentLayout("list")}><List size={16}/></button>
        <button type="button" aria-label="网格" title="网格" aria-pressed={attachmentLayout==="grid"}
          onClick={()=>setAttachmentLayout("grid")}><LayoutGrid size={16}/></button>
      </div>
      {!summary&&<Button icon={Download} disabled={!selectedLinks.length} onClick={()=>setBatchSave(selectedLinks)}>
        批量另存{selectedLinks.length>0&&`（${selectedLinks.length}）`}
      </Button>}
      {selectedLinks.length>0&&<Button variant="ghost" onClick={()=>setCheckedLinks([])}>清除选择</Button>}
    </div>}
    {attachments && !summary && folders.length > 0 && <nav className="breadcrumbs" aria-label="附件目录">
      <button type="button" onClick={() => openFolder("")}>附件根目录</button>
      {path.map(item => <span key={item.id}><ChevronRight size={12}/><button type="button" onClick={() => openFolder(item.id)}>{label(item)}</button></span>)}
    </nav>}
    <div ref={resultStart}/>
    {results.length>0&&<div className="attachment-controls"><span className="muted">{loading?"已加载并匹配":"匹配"} {results.length.toLocaleString()} 项</span>
      <Pagination page={resultIndex} pages={resultPages} label="关联资料分页" onChange={changeResultPage}/></div>}
    {shownFolders.length > 0 && <div className={attachmentListClass}>{shownFolders.map(item => <div key={item.id} className="record-row static">
      <Folder size={18}/><button type="button" className="record-detail-button" onClick={()=>openFolder(item.id)}>{label(item)}</button>
      <Button icon={Ellipsis} aria-label={`管理文件夹 ${label(item)}`} onClick={()=>setFolderDialog({folder:item})}/>
    </div>)}</div>}
    {shownReferences.length>0&&<section className="material-group">
      <h3>参考文献</h3>
      <div className="record-list">{shownReferences.map(({id,group})=><ReferenceGroup key={id} group={group} ownerId={owner.id}
        token={token} includeArchived={includeArchived}
        open={openReferences.has(id)} onOpenChange={open=>changeReferenceOpen(id,open)}
        onOpen={openRow} onOpenOwner={onOpenOwner ? linkedOwner=>onOpenOwner(linkedOwner,includeArchived) : undefined}
        onReuse={referenceTargets ? reference => void guard.check().then(ready => {
          if (ready) setReuseReference(reference);
        }).catch(onError) : undefined}/>)}</div>
    </section>}
    {[...shownMaterials].map(([key,group])=><section key={key} className={key?"material-group":undefined}>
      {key&&<h3>{key}</h3>}
      <div className={attachmentListClass}>{group.map(row => {
      const {link,to,availability,owner_path,owner:linkedOwner}=row;
      const purpose=field(link,"purpose")||field(link,"note");
      return <div className="record-row static" key={link.id}>
      {attachments&&!summary&&<input type="checkbox" aria-label={`选择 ${attachmentName(row)}`} checked={checked.has(link.id)}
        disabled={availability!=="available"}
        onChange={event=>{
          const selected=event.currentTarget.checked;
          setCheckedLinks(current=>selected?[...current,link.id]:current.filter(id=>id!==link.id));
        }}/>}
      <Icon size={18}/><button type="button" className="record-detail-button" onClick={()=>openRow(row)}>
        {attachmentName(row)}
        {owner_path&&<small className="material-owner" title={owner_path.join(" / ")}>{owner_path.join(" / ")}</small>}
      </button>
      {purpose&&<small>{purpose}</small>}
      {availability&&<small>{availability === "pending" ? "待补齐" : availability === "fault" ? "故障"
        : availability==="available"&&typeof to.fields.size_bytes==="number" ? `${to.fields.size_bytes.toLocaleString()} 字节` : itemType(to)}</small>}
      {onOpenOwner&&linkedOwner&&linkedOwner.id!==owner.id&&<Button onClick={()=>onOpenOwner(linkedOwner,includeArchived)}>打开关联位置</Button>}
      {availability === "available" && <Button icon={Download} onClick={() => void save(to)}>另存</Button>}
      </div>})}</div>
    </section>)}
    {resultPages>1&&<Pagination page={resultIndex} pages={resultPages} label="关联资料底部分页" onChange={changeResultPage}/>}
    {!results.length&&!loading&&!loadFailure&&!(attachments&&!summary&&folderFailure)&&<Empty icon={Icon}
      title={search||materialType?"未找到匹配的记录":"暂无关联记录"}>
      {attachments&&!summary&&!search&&"可将文件或文件夹拖到附件页。"}
    </Empty>}
    {picking && <Suspense fallback={<p className="muted" role="status">正在加载资料选择器</p>}>
      <MaterialPicker token={token} owner={owner} types={types} folderId={folderId}
        guard={guard} onClose={()=>setPicking(false)}
        onSaved={()=>{setNotice("资料关联已保存");onChanged();}}/>
    </Suspense>}
    {activeItem?.to.kind==="attachment"&&<AttachmentPreview token={token} item={activeItem.to} link={activeItem.link}
      folders={summary?undefined:folders} folderOwner={activeItem.owner?.id} ownerPath={activeItem.owner_path}
      onClose={()=>setActiveItem(null)} onChanged={onChanged}/>}
    {activeItem?.to.kind==="reference"&&<ReferenceView token={token} item={activeItem.to} link={activeItem.link}
      ownerPath={activeItem.owner_path} guard={guard} onClose={()=>setActiveItem(null)} onChanged={onChanged}/>}
    {reuseReference && referenceTargets && <LinkReferences token={token} tree={referenceTargets} items={[reuseReference]}
      onClose={()=>setReuseReference(null)} onSaved={message=>{setReuseReference(null);setNotice(message);onChanged();}}/>}
    {activeItem?.to.kind==="resource"&&<ResourceForm token={token} item={activeItem.to} link={activeItem.link}
      ownerPath={activeItem.owner_path??[label(owner)]} guard={guard} onClose={()=>setActiveItem(null)} onChanged={onChanged}>
      <Links token={token} owner={activeItem.to} types={["attachment"]} epoch={epoch}
        guard={guard} onVisit={onVisit} onChanged={onChanged} onError={onError}/>
    </ResourceForm>}
    {resourceForm&&<ResourceForm token={token} owner={owner} guard={guard} onClose={()=>setResourceForm(false)} onChanged={onChanged}/>}
    {folderDialog&&<AttachmentFolderDialog token={token} owner={owner} folders={folders} folder={folderDialog.folder}
      currentFolder={folderId} onClose={()=>setFolderDialog(null)}
      onSaved={message=>{setFolderDialog(null);setNotice(message);onChanged();}}/>}
    {batchSave&&<AttachmentDirectoryExportDialog token={token} owner={owner.id} links={batchSave}
      onClose={()=>setBatchSave(null)}
      onSaved={message=>{setBatchSave(null);setCheckedLinks([]);setNotice(message);}}/>}
  </section>;
}

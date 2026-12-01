import { lazy, Suspense, useCallback, useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import { ArrowDownToLine, BookOpen, ChevronDown, Compass, Download, FolderOpen, GitFork, HardDrive, History, Home as HomeIcon, RefreshCw, Search, Settings as SettingsIcon, Sparkles, Target, Trash2, X } from "lucide-react";
import { cloneWorkspace, displayPath, errorCode, errorText, forgetRecentWorkspace, label, openLastWorkspace, openRecent, openRestoredWorkspace, pickWorkspace, readTreeSnapshot, recentWorkspaces, request, restoreWorkspace, synchronizeWorkspace, type ActiveWorkspace, type Info, type Item, type RecentWorkspace, type TreeEntry } from "./api";
import { Button, Modal, Status } from "./components";
import type { CreateKind } from "./Library";
import { Home, Welcome } from "./Home";
import { visibleResearchTree } from "./treePaths";
import { EDITOR_STATUS, NavigationGuard } from "./NavigationGuard";
import { ImportRecoveryContext, importRecoveryKey } from "./importRecovery";

const Library = lazy(() => import("./Library").then(module => ({default:module.Library})));
const CreateForm = lazy(() => import("./Library").then(module => ({default:module.CreateForm})));
const Links = lazy(() => import("./Library").then(module => ({default:module.Links})));
const Catalogue = lazy(() => import("./Views").then(module => ({default:module.Catalogue})));
const Evaluations = lazy(() => import("./Views").then(module => ({default:module.Evaluations})));
const Settings = lazy(() => import("./Views").then(module => ({default:module.Settings})));
const ResearchMap = lazy(() => import("./ResearchMap").then(module => ({default:module.ResearchMap})));
const ImportDialog = lazy(() => import("./ImportDialog").then(module => ({default:module.ImportDialog})));
const ExportDialog = lazy(() => import("./WorkspaceTools").then(module => ({default:module.ExportDialog})));
const RestoreWorkspace = lazy(() => import("./RestoreWorkspace").then(module => ({default:module.RestoreWorkspace})));
const GlobalSearch = lazy(() => import("./GlobalSearch").then(module => ({default:module.GlobalSearch})));
const AttachmentPreview = lazy(() => import("./Materials").then(module => ({default:module.AttachmentPreview})));
const ResourceForm = lazy(() => import("./Materials").then(module => ({default:module.ResourceForm})));

type Screen = "home" | "library" | "reference" | "evaluation" | "map" | "prompt" | "settings";
const NAVIGATION = [
  ["home", "首页", HomeIcon], ["library", "选题库", Compass], ["reference", "文献库", BookOpen],
  ["evaluation", "评估", Target], ["map", "科研地图", GitFork], ["prompt", "提示词", Sparkles],
  ["settings", "设置", SettingsIcon],
] as const;

const visitStorageKey=(id:string)=>`researchatlas.visited.v1.${id}`;
function readVisits(workspaceId:string):string[] {
  try{
    const saved:unknown=JSON.parse(localStorage.getItem(visitStorageKey(workspaceId))??"[]");
    if(Array.isArray(saved))return saved.filter((id):id is string=>typeof id==="string"&&/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(id)).slice(0,40);
  }catch{ /* Local visit history is optional. */ }
  return [];
}

export function App() {
  const [workspace, setWorkspace] = useState<ActiveWorkspace | null>(null);
  const [recents, setRecents] = useState<RecentWorkspace[]>([]);
  const [screen, setScreen] = useState<Screen>("home");
  const [selected, setSelected] = useState<string | null>(null);
  const [comparisonOwner,setComparisonOwner]=useState<Item|null>(null);
  const [mapCenter,setMapCenter]=useState<Item|null>(null);
  const [sectionId, setSectionId] = useState<string | null>(null);
  const [sectionVisit, setSectionVisit] = useState(0);
  const [epoch, setEpoch] = useState(0);
  const [tree, setTree] = useState<TreeEntry[]>([]);
  const [treeIncludesArchived, setTreeIncludesArchived] = useState(false);
  const treeStamp = useRef<{token:string;stamp:string}|null>(null);
  const [includeArchived,setIncludeArchived]=useState(false);
  const [loading, setLoading] = useState(false);
  const [synchronizing, setSynchronizing] = useState(false);
  const refreshCurrent = useRef<(() => Promise<void>) | null>(null);
  const [observedWorkspace, setObservedWorkspace] = useState<{token: string; info: Info} | null>(null);
  const [error, setError] = useState("");
  const [starting, setStarting] = useState(true);
  const [opening, setOpening] = useState(false);
  const [create, setCreate] = useState<"create" | "sample" | null>(null);
  const [restore, setRestore] = useState(false);
  const [clone, setClone] = useState(false);
  const [search, setSearch] = useState(false);
  const [importing, setImporting] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [material, setMaterial] = useState<Item | null>(null);
  const [homeCreate,setHomeCreate]=useState<CreateKind|null>(null);
  const [visitedIds,setVisitedIds]=useState<string[]>([]);
  const visits=useRef<{workspaceId:string;ids:string[]}|null>(null);
  const [guard] = useState(() => new NavigationGuard());
  const transitioning = useRef(false);
  const token = workspace?.token;
  const recoveryRequired = workspace?.recovery_required;
  const pendingRecoveryCheck = workspace && "recovery_check_pending" in workspace.info && workspace.info.recovery_check_pending;
  const workspaceId=workspace?.info.workspace_id;
  const workspaceRevision=workspace?.info.workspace_revision;
  const indexesAvailable=workspace && "indexes_available" in workspace.info ? workspace.info.indexes_available : undefined;
  const workspaceUpdated = workspaceRevision != null && observedWorkspace !== null && observedWorkspace.token === token &&
    (observedWorkspace.info.workspace_revision > workspaceRevision ||
      (observedWorkspace.info.workspace_revision === workspaceRevision && (observedWorkspace.info.indexes_available !== indexesAvailable ||
        Boolean(observedWorkspace.info.recovery_check_pending) !== Boolean(pendingRecoveryCheck))));

  const changed = useCallback(() => setEpoch(current => current + 1), []);
  const report = useCallback((error: unknown) => setError(errorText(error)), []);
  const activate = useCallback((next: ActiveWorkspace) => {
    treeStamp.current = null;
    setTreeIncludesArchived(false);
    setObservedWorkspace(null);
    setTree([]); setSelected(null); setSectionId(null); setIncludeArchived(false); setScreen(next.recovery_required ? "settings" : "home");
    setComparisonOwner(null);
    setMapCenter(null);
    setWorkspace(next); setCreate(null); setRestore(false); setClone(false); setSearch(false); setImporting(false); setExporting(false); setMaterial(null);
    setHomeCreate(null);
    const ids = readVisits(next.info.workspace_id);
    visits.current = {workspaceId:next.info.workspace_id, ids}; setVisitedIds(ids);
    void recentWorkspaces().then(setRecents).catch(report);
  }, [report]);
  const rememberVisit=useCallback((item:Item)=>{
    const previous=visits.current;
    if(!workspaceId||previous?.workspaceId!==workspaceId||item.deleted_at||previous.ids[0]===item.id)return;
    const ids=[item.id,...previous.ids.filter(id=>id!==item.id)].slice(0,40);
    visits.current={workspaceId,ids};setVisitedIds(ids);
    try{localStorage.setItem(visitStorageKey(workspaceId),JSON.stringify(ids));}catch{ /* Keep the current session's visits. */ }
  },[workspaceId]);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const rows = await recentWorkspaces();
        if (active) setRecents(rows);
      } catch (error) {
        if (active) report(error);
      }
      if (!active) return;
      try {
        const next = await openLastWorkspace();
        if (active && next) activate(next);
      } catch (error) {
        if (active) setError(`无法自动打开上次使用的工作区。${errorText(error)}`);
      }
    })().finally(() => { if (active) setStarting(false); });
    return () => { active = false; };
  }, [activate, report]);

  useEffect(() => {
    if (!token) return;
    let active = true;
    setLoading(true);
    void Promise.all([
      request<Info>(token, "workspace info"),
      readTreeSnapshot(token,includeArchived,treeStamp.current?.token===token?treeStamp.current.stamp:null),
    ]).then(([info, snapshot]) => {
      if (!active) return;
      setWorkspace(current => current?.token === token ? { ...current, info, recovery_required: Boolean(info.recovery_check_pending), schema_repair_required: false } : current);
      if (info.recovery_check_pending && !guard.hasEditors) setScreen("settings");
      setObservedWorkspace(current => current?.token === token && current.info.workspace_revision <= info.workspace_revision ? null : current);
      if(snapshot.items){
        treeStamp.current={token,stamp:snapshot.stamp};
        setTree(snapshot.items);
        setTreeIncludesArchived(includeArchived);
      }
    }).catch(error => {
      if (!active) return;
      const schemaBlocked = errorCode(error) === "WORKSPACE_SCHEMA_INCOMPLETE";
      if (schemaBlocked || errorCode(error) === "RECOVERY_REQUIRED") {
        setWorkspace(current => current?.token === token ? { ...current, recovery_required: true, schema_repair_required: schemaBlocked } : current);
        if (!guard.hasEditors) setScreen("settings");
      } else {
        report(error);
      }
    })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [epoch, guard, includeArchived, report, token]);

  useEffect(() => {
    if (!token || recoveryRequired) {
      setSynchronizing(false);
      return;
    }
    let active = true;
    let scanning = false;
    let refreshRequested = false;
    let revisionCheckRequested = false;

    const reconcile = async (trigger: "open" | "focus" | "refresh") => {
      if (!active || (trigger !== "open" && transitioning.current)) return;
      refreshRequested ||= trigger === "refresh";
      revisionCheckRequested ||= trigger === "focus";
      if (scanning) return;
      scanning = true;
      setSynchronizing(true);
      try {
        const registered = await synchronizeWorkspace(token);
        if (!active) return;
        const info = !registered && !refreshRequested && revisionCheckRequested && !transitioning.current
          ? await request<Info>(token, "workspace info") : null;
        if (!active) return;
        if (registered > 0 || refreshRequested) {
          changed();
        } else if (info && !transitioning.current) {
          setObservedWorkspace({token, info});
        }
      } catch (error) {
        if (active && (refreshRequested || errorCode(error) !== "WORKSPACE_LOCKED")) report(error);
        if (active && refreshRequested) changed();
      } finally {
        scanning = false;
        refreshRequested = false;
        revisionCheckRequested = false;
        if (active) setSynchronizing(false);
      }
    };

    const onFocus = () => void reconcile("focus");
    refreshCurrent.current = () => reconcile("refresh");
    window.addEventListener("focus", onFocus);
    void reconcile("open");
    return () => {
      active = false;
      refreshCurrent.current = null;
      window.removeEventListener("focus", onFocus);
    };
  }, [changed, recoveryRequired, report, token]);

  useEffect(() => {
    if (!token || recoveryRequired) return;
    function keyboard(event: KeyboardEvent) {
      if (transitioning.current || !(event.ctrlKey || event.metaKey) || event.isComposing) return;
      const key = event.key.toLowerCase();
      if (key === "k") {
        event.preventDefault();
        setSearch(true);
      } else if (key === "s") {
        event.preventDefault();
        guard.saveFocused(event.target instanceof Element ? event.target : document.activeElement);
      }
    }
    window.addEventListener("keydown", keyboard);
    return () => window.removeEventListener("keydown", keyboard);
  }, [guard, token, recoveryRequired]);
  useEffect(()=>{
    if(!token)return;
    let active=true;
    let stop:(()=>void)|undefined;
    void listen<{token:string}>("researchatlas-markdown",event=>{
      if(active&&event.payload.token===token)changed();
    }).then(unlisten=>{if(active)stop=unlisten;else unlisten();}).catch(report);
    return()=>{active=false;stop?.();};
  },[changed,report,token]);
  useEffect(() => {
    if (!token) return;
    let active = true;
    let stop: (() => void) | undefined;
    void listen<{token:string;message:string}>("researchatlas-export-history-warning", event => {
      if (active && event.payload.token === token) setError(event.payload.message);
    }).then(unlisten => { if (active) stop = unlisten; else unlisten(); }).catch(report);
    return () => { active = false; stop?.(); };
  }, [report, token]);

  useEffect(() => {
    let active = true;
    let release: (() => void) | undefined;
    const window = getCurrentWindow();
    void window.onCloseRequested(async event => {
      if (!transitioning.current && !guard.hasEditors) return;
      event.preventDefault();
      if (!transitioning.current && await guard.check() && !transitioning.current) await window.destroy();
    }).then(unlisten => { if (active) release = unlisten; else unlisten(); }).catch(report);
    return () => { active = false; release?.(); };
  }, [guard, report]);

  async function navigate(next: Screen) {
    if (next !== screen && await guard.check()) {
      setSectionId(null);
      setSelected(null);
      setComparisonOwner(null);
      setMapCenter(null);
      setScreen(next);
    }
  }

  async function refreshWorkspace() {
    const refresh = refreshCurrent.current;
    if (loading || transitioning.current || !refresh || !await guard.check() || refreshCurrent.current !== refresh) return;
    await refresh();
  }

  async function compareOwner(item:Item){
    try{
      if (!await guard.check()) return;
      setComparisonOwner(item);setSelected(null);setSectionId(null);setScreen("evaluation");
    }catch(error){report(error);}
  }

  async function openMapAt(item:Item){
    try{
      if (!await guard.check()) return;
      setMapCenter(item);setSelected(null);setSectionId(null);setScreen("map");
    }catch(error){report(error);}
  }

  async function switchWorkspace(open: () => Promise<ActiveWorkspace | null>) {
    if (starting || transitioning.current) return;
    transitioning.current = true;
    setOpening(true);
    try {
      if (!await guard.check()) return;
      setError("");
      const next = await open();
      if (next) activate(next);
    } finally {
      transitioning.current = false;
      setOpening(false);
    }
  }

  async function openWorkspace(path?: string) {
    await switchWorkspace(() => path ? openRecent(path) : pickWorkspace()).catch(report);
  }

  async function removeRecent(path: string) {
    try {
      await forgetRecentWorkspace(path);
      setRecents(rows => rows.filter(row => row.path !== path));
    } catch (error) {
      report(error);
    }
  }

  function recover(ticket: string, progressId: string, independent: boolean) {
    return switchWorkspace(() => restoreWorkspace(ticket, progressId, independent));
  }

  async function createIndependentCopy(name: string) {
    if (token) await switchWorkspace(() => cloneWorkspace(token, name));
  }

  async function openItem(item: Item, revealArchived = false): Promise<boolean> {
    if (!token || !await guard.check()) return false;
    if (item.kind === "category" || item.kind === "topic") {
      if (revealArchived || item.archived_at) setIncludeArchived(true);
      setSelected(item.id); setSectionId(null); setScreen("library");
    } else if (item.kind === "reference" || item.kind === "prompt") {
      setSelected(item.id); setSectionId(null); setScreen(item.kind);
    } else if (item.kind === "attachment" || item.kind === "resource") {
      setMaterial(item);
    } else if (item.kind === "section" && item.scope_id) {
      try {
        const owner = await request<Item>(token, "record get", { id: item.scope_id });
        setSelected(owner.id);
        setSectionId(item.id);
        setSectionVisit(current=>current+1);
        if (revealArchived || item.archived_at || owner.archived_at) setIncludeArchived(true);
        setScreen(owner.kind === "reference" ? "reference" : "library");
      } catch (error) {
        report(error);return false;
      }
    } else {
      return false;
    }
    rememberVisit(item);
    setSearch(false);
    return true;
  }

  const selectedItem = tree.find(({record}) => record.id === selected)?.record;
  return <ImportRecoveryContext.Provider value={workspace ? importRecoveryKey(workspace.info.workspace_id, workspace.path) : null}>
  <div className="app-shell">
    <header className="topbar">
      <div className="product">
        <span className="product-icon"><Compass size={21} strokeWidth={1.75}/></span>
        <span>ResearchAtlas</span>
      </div>
      {workspace && <WorkspaceSwitcher workspace={workspace} recents={recents} disabled={opening}
        onOpen={() => void openWorkspace()} onCreate={() => setCreate("create")}
        onRecent={path => void openWorkspace(path)} onRemoveRecent={removeRecent} />}
      <div className="topbar-fill"/>
      {workspace && <button type="button" className="global-search" onClick={() => setSearch(true)} disabled={opening || workspace.recovery_required}>
        <Search size={17}/><span>搜索工作区</span><kbd>Ctrl K</kbd>
      </button>}
      {workspace && <Button icon={ArrowDownToLine} disabled={opening || workspace.recovery_required} onClick={() => {
        void (async () => { if (await guard.check()) setImporting(true); })();
      }}>导入</Button>}
      {workspace && <Button icon={Download} disabled={opening || workspace.recovery_required} onClick={() => {
        void (async () => { if (await guard.check()) setExporting(true); })();
      }}>导出</Button>}
    </header>
    {error && <div className="application-error" role="alert"><span>{error}</span>
      <Button icon={X} variant="ghost" aria-label="关闭提示" onClick={() => setError("")}/></div>}
    {starting ? <main className="workspace-startup" aria-busy="true" />
      : !workspace ? <Welcome rows={recents} opening={opening} onCreate={() => setCreate("create")}
      onSample={() => setCreate("sample")} onRestore={() => setRestore(true)}
      onOpen={() => void openWorkspace()} onRecent={path => void openWorkspace(path)}
      onRemoveRecent={path => void removeRecent(path)} />
      : <div className="app-content" key={workspace.token} inert={opening}>
        <nav className="navigation" aria-label="主导航">
          {NAVIGATION.map(([value, name, Icon]) => <button type="button" key={value} title={name}
            aria-current={screen === value ? "page" : undefined} disabled={workspace.recovery_required && value !== "settings"}
            onClick={() => void navigate(value)}><Icon size={20} strokeWidth={1.65}/><span>{name}</span></button>)}
        </nav>
        <Suspense fallback={<main className="general-page" role="status">正在加载页面</main>}>
        {screen === "home" && <Home workspace={workspace} tree={tree} visitedIds={visitedIds} epoch={epoch} loading={loading}
          onLibrary={() => void navigate("library")} onReferences={() => void navigate("reference")}
          onMap={() => void navigate("map")} onPrompts={()=>void navigate("prompt")} onImport={()=>setImporting(true)}
          onSample={() => setCreate("sample")}
          onCreate={setHomeCreate} onSelect={item => void openItem(item)} />}
        {screen === "library" && <Library key={workspace.token} token={workspace.token} workspaceId={workspace.info.workspace_id}
          tree={tree} selected={selected} sectionId={sectionId} sectionVisit={sectionVisit} epoch={epoch}
          guard={guard} archived={includeArchived} onArchiveToggle={()=>setIncludeArchived(value=>!value)}
          onSelect={openItem} onCompare={item=>void compareOwner(item)} onMap={item=>void openMapAt(item)}
          onVisit={rememberVisit} onChanged={changed} onError={report} />}
        {(screen === "reference" || screen === "prompt") && <Catalogue key={screen} token={workspace.token} workspaceId={workspace.info.workspace_id}
          group={screen} selected={selected} sectionId={sectionId} sectionVisit={sectionVisit} epoch={epoch} guard={guard} tree={tree} includeArchived={includeArchived}
          onVisit={rememberVisit} onOpenItem={openItem} onChanged={changed} onError={report}/>}
        {screen === "evaluation" && <Evaluations token={workspace.token} workspaceId={workspace.info.workspace_id}
          tree={tree} epoch={epoch} initialOwner={comparisonOwner} initialArchived={!!comparisonOwner&&includeArchived}
          onSelect={item => void openItem(item)} />}
        {screen === "map" && <ResearchMap token={workspace.token} workspaceId={workspace.info.workspace_id} workspaceName={workspace.info.name} epoch={epoch}
          initialRoot={mapCenter} initialArchived={!!mapCenter&&includeArchived}
          onSelect={(item,archived)=>void openItem(item,archived)} />}
        {screen === "settings" && <Settings workspace={workspace}
          onOpen={() => void openWorkspace()} onRestore={() => setRestore(true)} onClone={() => setClone(true)}
          onOpenItem={openItem}
          onImport={() => setImporting(true)} onExport={() => setExporting(true)} onChanged={changed} onError={report}/>}
        </Suspense>
      </div>}
    <footer className="statusbar">
      <Status state={starting || opening || loading || synchronizing ? "pending" : workspace?.recovery_required ? "warning" : ""}>
        {starting || opening ? "正在打开工作区" : loading ? "正在读取数据" : synchronizing ? "正在同步外部正文" : workspace?.schema_repair_required ? "需要修复数据库结构" : workspace?.recovery_required ? pendingRecoveryCheck ? "待完成恢复后的完整性复查" : "需要处置事务日志" : "本地运行"}
      </Status>
      {workspace && <><span className="statusbar-workspace" title={workspace.info.name}>{workspace.info.name}</span>
        <EditorSaveStatus guard={guard}/>
        {!workspace.recovery_required && "indexes_available" in workspace.info && workspace.info.indexes_available === false &&
          <button type="button" className="statusbar-index" onClick={() => void navigate("settings")}>索引待重建</button>}
        <span className="statusbar-right">工作区修订 {workspace.info.workspace_revision ?? "不可用"}</span>
        {!workspace.recovery_required && <button type="button" className="statusbar-refresh" data-updated={workspaceUpdated || undefined}
          disabled={opening || loading || synchronizing} onClick={() => void refreshWorkspace().catch(report)}
          title="刷新工作区" aria-label={workspaceUpdated ? "有外部更新，刷新工作区" : "刷新工作区"}>
          <RefreshCw size={14} aria-hidden="true"/>{workspaceUpdated && <span>有外部更新</span>}
        </button>}
      </>}
    </footer>
    {create && <CreateWorkspace operation={create} busy={opening} onClose={() => setCreate(null)}
      onCreate={name => switchWorkspace(() => pickWorkspace(name, create === "sample"))} />}
    {restore && <DeferredDialog onClose={()=>setRestore(false)}>
      <RestoreWorkspace token={workspace?.token ?? null} onClose={()=>setRestore(false)} onRestore={recover}
        onReopen={ticket=>switchWorkspace(()=>openRestoredWorkspace(ticket))}/>
    </DeferredDialog>}
    {clone && <CreateWorkspace operation="clone" busy={opening} onClose={() => setClone(false)} onCreate={createIndependentCopy} />}
    {workspace&&homeCreate&&<DeferredDialog onClose={()=>setHomeCreate(null)}>
      <CreateForm token={workspace.token} target={{kind:homeCreate}} tree={visibleResearchTree(tree)}
        onCancel={()=>setHomeCreate(null)} onCreated={item=>{setHomeCreate(null);changed();void openItem(item);}}/>
    </DeferredDialog>}
    {search && workspace && <DeferredDialog onClose={()=>setSearch(false)}>
      <GlobalSearch key={workspace.token} token={workspace.token} epoch={epoch} tree={tree} treeIncludesArchived={treeIncludesArchived}
        onClose={()=>setSearch(false)}
        onChanged={changed} onSelect={hit=>void openItem(hit.record,hit.archived)}/>
    </DeferredDialog>}
    {importing && workspace && <DeferredDialog onClose={()=>setImporting(false)}>
      <ImportDialog token={workspace.token} tree={tree} onClose={()=>setImporting(false)} onChanged={changed} onOpen={openItem}/>
    </DeferredDialog>}
    {exporting && workspace && <DeferredDialog onClose={()=>setExporting(false)}>
      <ExportDialog token={workspace.token} workspaceId={workspace.info.workspace_id}
        tree={tree} item={screen!=="settings"&&selectedItem ? {id:selectedItem.id,name:label(selectedItem)} : undefined}
        onClose={()=>setExporting(false)}/>
    </DeferredDialog>}
    {workspace && material?.kind === "attachment" && <DeferredDialog onClose={()=>setMaterial(null)}>
      <AttachmentPreview token={workspace.token} item={material} onClose={()=>setMaterial(null)} onChanged={changed}/>
    </DeferredDialog>}
    {workspace && material?.kind === "resource" && <DeferredDialog onClose={()=>setMaterial(null)}>
      <ResourceForm key={workspace.token+material.id} token={workspace.token} item={material}
        guard={guard} onClose={()=>setMaterial(null)} onChanged={changed}>
        <Links token={workspace.token} owner={material} types={["attachment"]} epoch={epoch}
          guard={guard} onVisit={rememberVisit} onChanged={changed} onError={report}/>
      </ResourceForm>
    </DeferredDialog>}
  </div></ImportRecoveryContext.Provider>;
}

function DeferredDialog({onClose,children}: {onClose:()=>void;children:ReactNode}) {
  return <Suspense fallback={<Modal title="正在加载窗口" onClose={onClose}><p role="status" className="muted">正在读取界面</p></Modal>}>
    {children}
  </Suspense>;
}

function WorkspaceSwitcher({workspace, recents, disabled, onOpen, onCreate, onRecent, onRemoveRecent}: {
  workspace: ActiveWorkspace; recents: RecentWorkspace[]; disabled: boolean;
  onOpen: () => void; onCreate: () => void; onRecent: (path: string) => void;
  onRemoveRecent: (path: string) => Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const [removing, setRemoving] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const recentHeading = useRef<HTMLElement>(null);

  async function removeRecent(path: string) {
    if (removing) return;
    recentHeading.current?.focus();
    setRemoving(true);
    try { await onRemoveRecent(path); }
    finally { setRemoving(false); }
  }

  useEffect(() => {
    if (!open) return;
    function dismissOutside(event: PointerEvent) {
      if (event.target instanceof Node && !root.current?.contains(event.target)) setOpen(false);
    }
    document.addEventListener("pointerdown", dismissOutside, true);
    return () => document.removeEventListener("pointerdown", dismissOutside, true);
  }, [open]);

  return <div className="workspace-switch" ref={root} onKeyDown={event => {
    if (!open || event.key !== "Escape") return;
    event.preventDefault();
    setOpen(false);
    trigger.current?.focus();
  }} onBlur={event => {
    if (!event.currentTarget.contains(event.relatedTarget)) setOpen(false);
  }}>
    <button type="button" className="workspace-button" ref={trigger} aria-expanded={open} disabled={disabled}
      onClick={() => setOpen(value => !value)}>
      <HardDrive size={16}/><span>{workspace.info.name}</span><ChevronDown size={15}/>
    </button>
    {open && <div className="workspace-menu">
      <Button icon={FolderOpen} variant="ghost" disabled={disabled || removing} onClick={() => { setOpen(false); onOpen(); }}>打开其他工作区</Button>
      <Button icon={Compass} variant="ghost" disabled={disabled || removing} onClick={() => { setOpen(false); onCreate(); }}>新建工作区</Button>
      <details className="workspace-recents">
        <summary ref={recentHeading} className="button button-ghost"><History size={16}/>最近工作区<ChevronDown size={14} className="workspace-recents-arrow"/></summary>
        <div className="workspace-recents-list">
          {recents.length === 0 && <p className="muted">没有最近工作区</p>}
          {recents.map(row => {
            const path = displayPath(row.path);
            const current = path === displayPath(workspace.path);
            return <div className="workspace-recent-row" key={row.path}>
              <Button icon={HardDrive} variant="ghost" className="workspace-recent-entry" title={path}
                disabled={disabled || removing} onClick={() => {
                  setOpen(false);
                  if (!current) onRecent(row.path);
                }}>
                <span><strong>{row.name}{current && "（当前）"}</strong><small>{path}</small></span>
              </Button>
              <Button icon={Trash2} variant="ghost" className="workspace-recent-remove" disabled={disabled || removing}
                aria-label={`移除最近工作区记录 ${row.name}，${path}`} title="移除最近记录"
                onClick={() => void removeRecent(row.path)}/>
            </div>;
          })}
        </div>
      </details>
    </div>}
  </div>;
}

function EditorSaveStatus({guard}: {guard: NavigationGuard}) {
  const status = useSyncExternalStore(guard.subscribeEditorStatus, guard.getEditorStatus);
  return <span role="status">{status && <Status state={EDITOR_STATUS[status].tone}>{EDITOR_STATUS[status].text}</Status>}</span>;
}

function CreateWorkspace({busy, onClose, onCreate, operation = "create"}: {
  busy: boolean; onClose: () => void; onCreate: (name: string) => Promise<void>; operation?: "create" | "clone" | "sample";
}) {
  const [name, setName] = useState(operation === "sample" ? "示例科研工作区" : "");
  const [failure, setFailure] = useState("");
  const copy = {
    create: { title: "新建工作区", field: "工作区名称", detail: "选择存放位置后，应用会在其中创建同名文件夹。", action: "选择位置" },
    clone: { title: "克隆独立工作区", field: "副本目录名称", detail: "副本使用新工作区 ID。原有资料和历史会复制，调研任务需要在副本中重新建立。", action: "选择位置并克隆" },
    sample: { title: "创建示例工作区", field: "工作区名称", detail: "在所选位置创建一个独立工作区，包含合成方向、选题、文献、附件和评估。", action: "选择位置并创建" },
  }[operation];
  return <Modal title={copy.title} onClose={() => { if (!busy) onClose(); }}>
    <form onSubmit={event => {
      event.preventDefault();
      if (busy || !name.trim()) return;
      setFailure("");
      void onCreate(name.trim()).catch(error => setFailure(errorText(error)));
    }}>
      <label>{copy.field}<input value={name} onChange={event => { setName(event.target.value); setFailure(""); }} required autoFocus placeholder="我的科研选题库" disabled={busy}/></label>
      <p className="muted">{copy.detail}</p>
      {failure && <p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
        <Button type="submit" variant="primary" icon={FolderOpen} disabled={busy || !name.trim()}>{copy.action}</Button></div>
    </form>
  </Modal>;
}

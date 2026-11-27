import { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import { ArrowDownToLine, BookOpen, ChevronDown, Compass, Download, FolderOpen, GitFork, HardDrive, Home as HomeIcon, Search, Settings as SettingsIcon, Sparkles, Target, X } from "lucide-react";
import { cloneWorkspace, errorCode, errorText, itemType, label, openRecent, pickWorkspace, recentWorkspaces, request, restoreWorkspace, synchronizeWorkspace, type ActiveWorkspace, type Info, type Item, type List, type RecentWorkspace, type SearchHit, type TreeEntry } from "./api";
import { Button, Empty, Modal, Status } from "./components";
import { Library } from "./Library";
import { ImportDialog } from "./ImportDialog";
import { ExportDialog } from "./WorkspaceTools";
import { Catalogue, Evaluations, Home, Settings, Welcome } from "./Views";
import { ResearchMap } from "./ResearchMap";
import type { NavigationGuard } from "./Editor";
import { AttachmentPreview, ResourceForm } from "./Materials";

type Screen = "home" | "library" | "reference" | "evaluation" | "map" | "prompt" | "settings";
const NAVIGATION = [
  ["home", "首页", HomeIcon], ["library", "选题库", Compass], ["reference", "文献库", BookOpen],
  ["evaluation", "评估", Target], ["map", "科研地图", GitFork], ["prompt", "提示词", Sparkles],
  ["settings", "设置", SettingsIcon],
] as const;

export function App() {
  const [workspace, setWorkspace] = useState<ActiveWorkspace | null>(null);
  const [recents, setRecents] = useState<RecentWorkspace[]>([]);
  const [screen, setScreen] = useState<Screen>("home");
  const [selected, setSelected] = useState<string | null>(null);
  const [sectionId, setSectionId] = useState<string | null>(null);
  const [epoch, setEpoch] = useState(0);
  const [tree, setTree] = useState<TreeEntry[]>([]);
  const [includeArchived,setIncludeArchived]=useState(false);
  const [loading, setLoading] = useState(false);
  const [synchronizing, setSynchronizing] = useState(false);
  const [error, setError] = useState("");
  const [opening, setOpening] = useState(false);
  const [openMenu, setOpenMenu] = useState(false);
  const [create, setCreate] = useState(false);
  const [restore, setRestore] = useState(false);
  const [clone, setClone] = useState(false);
  const [search, setSearch] = useState(false);
  const [importing, setImporting] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [material, setMaterial] = useState<Item | null>(null);
  const [theme, setTheme] = useState(() => localStorage.getItem("researchatlas.theme.v1") ?? "light");
  const guard: NavigationGuard = useRef(null);
  const token = workspace?.token;
  const recoveryRequired = workspace?.recovery_required;

  const changed = useCallback(() => setEpoch(current => current + 1), []);
  const report = useCallback((error: unknown) => setError(errorText(error)), []);

  useEffect(() => {
    let active = true;
    void recentWorkspaces().then(rows => { if (active) setRecents(rows); })
      .catch(error => { if (active) report(error); });
    return () => { active = false; };
  }, [report]);

  useEffect(() => {
    if (!token) return;
    let active = true;
    setLoading(true);
    void Promise.all([
      request<Info>(token, "workspace info"),
      request<TreeEntry[]>(token, "category tree", {include_archived:includeArchived}),
    ]).then(([info, tree]) => {
      if (!active) return;
      setWorkspace(current => current?.token === token ? { ...current, info, recovery_required: false } : current);
      setTree(tree);
    }).catch(error => {
      if (!active) return;
      if (errorCode(error) === "RECOVERY_REQUIRED") {
        setWorkspace(current => current?.token === token ? { ...current, recovery_required: true } : current);
        setScreen("settings");
      } else {
        report(error);
      }
    })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [epoch, includeArchived, report, token]);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    localStorage.setItem("researchatlas.theme.v1", theme);
  }, [theme]);

  useEffect(() => {
    if (!token) return;
    function keyboard(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setSearch(true);
      }
    }
    window.addEventListener("keydown", keyboard);
    return () => window.removeEventListener("keydown", keyboard);
  }, [token]);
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
    if (!token || recoveryRequired) { setSynchronizing(false); return; }
    let active = true;
    setSynchronizing(true);
    void synchronizeWorkspace(token).then(count => {
      if (active && count > 0) changed();
    }).catch(error => {
      if (active && errorCode(error) !== "WORKSPACE_LOCKED") report(error);
    }).finally(() => { if (active) setSynchronizing(false); });
    return () => { active = false; };
  }, [changed, recoveryRequired, report, token]);

  useEffect(() => {
    let active = true;
    let release: (() => void) | undefined;
    const window = getCurrentWindow();
    void window.onCloseRequested(async event => {
      if (!guard.current) return;
      event.preventDefault();
      if (await guard.current()) await window.destroy();
    }).then(unlisten => { if (active) release = unlisten; else unlisten(); }).catch(report);
    return () => { active = false; release?.(); };
  }, [report]);

  async function navigate(next: Screen) {
    if (next !== screen && (!guard.current || await guard.current())) {
      setSectionId(null);
      setSelected(null);
      setScreen(next);
    }
  }

  async function changeWorkspace(name?: string, path?: string) {
    if (opening || (guard.current && !await guard.current())) return;
    setOpening(true); setError(""); setOpenMenu(false);
    try {
      const next = path ? await openRecent(path) : await pickWorkspace(name);
      if (!next) return;
      activate(next);
    } catch (failure) {
      report(failure);
    } finally {
      setOpening(false);
    }
  }

  function activate(next: ActiveWorkspace) {
    setTree([]); setSelected(null); setSectionId(null); setIncludeArchived(false);setScreen(next.recovery_required ? "settings" : "home");
    setWorkspace(next); setCreate(false); setRestore(false); setClone(false); setSearch(false); setImporting(false); setExporting(false); setMaterial(null);
    void recentWorkspaces().then(setRecents).catch(report);
  }

  async function recover(name: string) {
    if (opening || (guard.current && !await guard.current())) return;
    setOpening(true); setError("");
    try {
      const next = await restoreWorkspace(name);
      if (next) activate(next);
    } catch (failure) {
      report(failure);
    } finally { setOpening(false); }
  }

  async function createIndependentCopy(name: string) {
    if (!token || opening || (guard.current && !await guard.current())) return;
    setOpening(true); setError("");
    try {
      const next = await cloneWorkspace(token, name);
      if (next) activate(next);
    } catch (failure) {
      report(failure);
    } finally { setOpening(false); }
  }

  async function openItem(item: Item) {
    if (!token || (guard.current && !await guard.current())) return;
    if (item.kind === "category" || item.kind === "topic") {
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
        setScreen(owner.kind === "reference" ? "reference" : "library");
      } catch (error) {
        report(error);
      }
    } else {
      return;
    }
    setSearch(false);
  }

  const selectedItem = tree.find(({record}) => record.id === selected)?.record;
  return <div className="app-shell">
    <header className="topbar">
      <div className="product">
        <span className="product-icon"><Compass size={21} strokeWidth={1.75}/></span>
        <span>ResearchAtlas</span>
      </div>
      {workspace && <div className="workspace-switch">
        <button type="button" className="workspace-button" aria-expanded={openMenu} onClick={() => setOpenMenu(value => !value)}>
          <HardDrive size={16}/><span>{workspace.info.name}</span><ChevronDown size={15}/>
        </button>
        {openMenu && <div className="workspace-menu">
          <Button icon={FolderOpen} variant="ghost" onClick={() => void changeWorkspace()} disabled={opening}>打开其他工作区</Button>
          <Button icon={Compass} variant="ghost" onClick={() => { setCreate(true); setOpenMenu(false); }}>新建工作区</Button>
          {recents.filter(row => row.path !== workspace.path).map(row => <Button key={row.path} icon={HardDrive} variant="ghost"
            onClick={() => void changeWorkspace(undefined, row.path)}>{row.name}</Button>)}
        </div>}
      </div>}
      <div className="topbar-fill"/>
      {workspace && <button type="button" className="global-search" onClick={() => setSearch(true)} disabled={workspace.recovery_required}>
        <Search size={17}/><span>搜索工作区</span><kbd>Ctrl K</kbd>
      </button>}
      {workspace && <Button icon={ArrowDownToLine} disabled={workspace.recovery_required} onClick={() => {
        void (async () => { if (!guard.current || await guard.current()) setImporting(true); })();
      }}>导入</Button>}
      {workspace && <Button icon={Download} disabled={workspace.recovery_required} onClick={() => {
        void (async () => { if (!guard.current || await guard.current()) setExporting(true); })();
      }}>导出</Button>}
    </header>
    {error && <div className="application-error" role="alert"><span>{error}</span>
      <Button icon={X} variant="ghost" aria-label="关闭提示" onClick={() => setError("")}/></div>}
    {!workspace ? <Welcome rows={recents} onCreate={() => setCreate(true)} onRestore={() => setRestore(true)}
      onOpen={() => void changeWorkspace()} onRecent={path => void changeWorkspace(undefined, path)} />
      : <div className="app-content" key={workspace.token}>
        <nav className="navigation" aria-label="主导航">
          {NAVIGATION.map(([value, name, Icon]) => <button type="button" key={value} title={name}
            aria-current={screen === value ? "page" : undefined} disabled={workspace.recovery_required && value !== "settings"}
            onClick={() => void navigate(value)}><Icon size={20} strokeWidth={1.65}/><span>{name}</span></button>)}
        </nav>
        {screen === "home" && <Home workspace={workspace} tree={tree} onLibrary={() => void navigate("library")}
          onReferences={() => void navigate("reference")} onMap={() => void navigate("map")} onSelect={item => void openItem(item)} />}
        {screen === "library" && <Library key={workspace.token} token={workspace.token} workspaceId={workspace.info.workspace_id}
          tree={tree} selected={selected} sectionId={sectionId} epoch={epoch}
          guard={guard} archived={includeArchived} onArchiveToggle={()=>setIncludeArchived(value=>!value)}
          onSelect={item => void openItem(item)} onChanged={changed} onError={report} />}
        {(screen === "reference" || screen === "prompt") && <Catalogue key={screen} token={workspace.token}
          group={screen} selected={selected} sectionId={sectionId} epoch={epoch} guard={guard} tree={tree} onChanged={changed} onError={report}/>}
        {screen === "evaluation" && <Evaluations token={workspace.token} workspaceId={workspace.info.workspace_id}
          tree={tree} epoch={epoch} onSelect={item => void openItem(item)} />}
        {screen === "map" && <ResearchMap token={workspace.token} workspaceId={workspace.info.workspace_id} tree={tree} onSelect={item => void openItem(item)} />}
        {screen === "settings" && <Settings workspace={workspace} theme={theme} onTheme={setTheme}
          onOpen={() => void changeWorkspace()} onRestore={() => setRestore(true)} onClone={() => setClone(true)} onChanged={changed} onError={report}/>}
      </div>}
    <footer className="statusbar">
      <Status state={opening || loading || synchronizing ? "pending" : workspace?.recovery_required ? "warning" : ""}>
        {opening ? "正在打开工作区" : loading ? "正在读取数据" : synchronizing ? "正在同步外部正文" : workspace?.recovery_required ? "需要处置事务日志" : "本地运行"}
      </Status>
      {workspace && <><span>{workspace.info.name}</span><span className="statusbar-right">工作区修订 {workspace.info.workspace_revision}</span></>}
    </footer>
    {create && <CreateWorkspace busy={opening} onClose={() => setCreate(false)} onCreate={name => void changeWorkspace(name)} />}
    {restore && <CreateWorkspace operation="restore" busy={opening} onClose={() => setRestore(false)} onCreate={name => void recover(name)} />}
    {clone && <CreateWorkspace operation="clone" busy={opening} onClose={() => setClone(false)} onCreate={name => void createIndependentCopy(name)} />}
    {search && workspace && <GlobalSearch token={workspace.token} epoch={epoch} onClose={() => setSearch(false)} onSelect={item => void openItem(item)} />}
    {importing && workspace && <ImportDialog token={workspace.token} tree={tree} onClose={() => setImporting(false)} onChanged={changed} />}
    {exporting && workspace && <ExportDialog token={workspace.token} workspaceId={workspace.info.workspace_id}
      tree={tree} item={selectedItem ? {id:selectedItem.id,name:label(selectedItem)} : undefined}
      onClose={() => setExporting(false)} />}
    {workspace && material?.kind === "attachment" && <AttachmentPreview token={workspace.token} item={material} onClose={() => setMaterial(null)}/>}
    {workspace && material?.kind === "resource" && <ResourceForm token={workspace.token} item={material} guard={guard} onClose={() => setMaterial(null)} onChanged={changed}/>}
  </div>;
}

function CreateWorkspace({busy, onClose, onCreate, operation = "create"}: {
  busy: boolean; onClose: () => void; onCreate: (name: string) => void; operation?: "create" | "restore" | "clone";
}) {
  const [name, setName] = useState("");
  const copy = {
    create: { title: "新建工作区", field: "工作区名称", detail: "选择存放位置后，应用会在其中创建同名文件夹。", action: "选择位置" },
    restore: { title: "从完整备份恢复", field: "目标目录名称", detail: "选择备份文件和上级目录后，应用会把备份恢复到新位置。", action: "选择备份及位置" },
    clone: { title: "克隆独立工作区", field: "副本目录名称", detail: "副本使用新工作区 ID。原有资料和历史会复制，调研任务需要在副本中重新建立。", action: "选择位置并克隆" },
  }[operation];
  return <Modal title={copy.title} onClose={() => { if (!busy) onClose(); }}>
    <form onSubmit={event => { event.preventDefault(); if (name.trim()) onCreate(name.trim()); }}>
      <label>{copy.field}<input value={name} onChange={event => setName(event.target.value)} required autoFocus placeholder="我的科研选题库" disabled={busy}/></label>
      <p className="muted">{copy.detail}</p>
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
        <Button type="submit" variant="primary" icon={FolderOpen} disabled={busy || !name.trim()}>{copy.action}</Button></div>
    </form>
  </Modal>;
}

function GlobalSearch({token, epoch, onClose, onSelect}: {token: string; epoch: number; onClose: () => void; onSelect: (item: Item) => void}) {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SearchHit[]>([]);
  const [failure, setFailure] = useState("");
  const [loading, setLoading] = useState(false);
  useEffect(() => {
    let active = true;
    if (!query.trim()) {
      setResults([]); setLoading(false); setFailure("");
      return;
    }
    setLoading(true);
    const timer = window.setTimeout(() => {
      void request<List<SearchHit>>(token, "search query", { query, limit: 50 })
        .then(data => { if (active) { setResults(data.items); setFailure(""); } })
        .catch(error => { if (active) setFailure(errorText(error)); })
        .finally(() => { if (active) setLoading(false); });
    }, 180);
    return () => { active = false; window.clearTimeout(timer); };
  }, [epoch, query, token]);
  return <Modal title="搜索工作区" wide onClose={onClose}>
    <div className="toolbar"><Search size={19}/><input autoFocus aria-label="搜索关键词" placeholder="搜索名称、关键词和 Markdown 正文"
      value={query} onChange={event => setQuery(event.target.value)}/></div>
    {failure && <p className="form-error" role="alert">{failure}</p>}
    <div className="search-results">
      {loading && <p className="muted" role="status">正在搜索</p>}
      {!loading && query.trim() && results.length === 0 && !failure && <Empty icon={Search} title="未找到匹配记录"/>}
      {results.map(({record, path, excerpt}) => <button key={record.id} type="button" className="recent-row" onClick={() => onSelect(record)}>
        <Search size={15}/><span><strong>{label(record)} <small>{itemType(record)}</small></strong>
          <small>{path.join(" / ")}</small>{excerpt && <small>{excerpt}</small>}</span>
      </button>)}
    </div>
  </Modal>;
}

import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import { ArrowRight, BookOpen, Clipboard, Copy, Database, Download, FileText, FolderOpen, HardDrive, History, Layers, Link2, Plus, Search, Sparkles, Target, Upload } from "lucide-react";
import { decisionStatus, displayPath, errorCode, errorText, exportResearch, field, itemType, label, openResearchLink, readTreeSnapshot, request, researchStatus, words, type ActiveWorkspace, type BatchResult, type Item, type List, type Markdown, type SearchHit, type Template, type TreeEntry } from "./api";
import { Button, Empty, Modal } from "./components";
import { Links, Sections } from "./Library";
import type { NavigationGuard } from "./NavigationGuard";
import { ExportDialog, ResearchPreferences, WorkspaceMaintenance, WorkspaceSpecifications } from "./WorkspaceTools";
import { PromptPreview, TaskHistory } from "./ResearchActions";
import { ComparisonDialog, EvaluationScopeDialog, displayScore, type EvaluationOverview } from "./Evaluation";
import { filterEvaluations, type EvaluationFilters } from "./evaluationFilters";
import { RecordHistory, RecordManagement, TrashDialog } from "./RecordManagement";
import { AttachmentReclaimDialog } from "./AttachmentTools";
import { EditTemplateVersion, TemplateVersionDetails } from "./TemplateTools";
import { WorkspacePresets } from "./WorkspacePresets";
import { LocationPicker } from "./LocationPicker";
import { treeLocationChoices, treePathLabels, visibleResearchTree } from "./treePaths";
import { BibliographyExport, BibliographyImport } from "./BibliographyDialogs";
import { ExchangeHistory } from "./ExchangeHistory";
import { InterfaceSettings } from "./InterfacePreferences";
import { About } from "./About";
import { candidateReasons, IdentifierFields, identifiersChanged, identifierSummary, identifierValues, readIdentifiers,
  type ReferenceCandidate, type ReferenceCandidatePage } from "./ReferenceIdentifiers";
import { ImportDialog } from "./ImportDialog";
import { PROMPT_ROLES, PromptProperties, promptVariables } from "./PromptTools";
import { BatchReferenceStatus, DEFAULT_REFERENCE_FILTERS, LinkReferences, ReferenceConnections, ReferenceList, referenceList, referenceSource, referenceType,
  REFERENCE_TYPES, READING_STATUS, VERIFICATION_STATUS, type ReferenceFilters } from "./ReferenceCatalogue";

const Editor = lazy(() => import("./Editor").then(module => ({ default: module.Editor })));
const ReferenceForm = lazy(() => import("./MaterialPicker").then(module => ({default:module.ReferenceForm})));

export function Catalogue({ token, workspaceId, group, selected, sectionId, sectionVisit, epoch, guard, tree, includeArchived, onError, onChanged, onVisit, onOpenItem }: {
  token: string; workspaceId: string; group: "reference" | "prompt"; selected: string | null; sectionId: string | null;
  sectionVisit:number; epoch: number; guard: NavigationGuard; tree: TreeEntry[]; includeArchived:boolean;
  onError: (error: unknown) => void; onChanged: () => void; onVisit: (item:Item)=>void;
  onOpenItem: (item:Item, revealArchived?:boolean)=>Promise<boolean>;
}) {
  const [records, setRecords] = useState<Item[] | null>(null);
  const [cursor, setCursor] = useState<string | null>(null);
  const [active, setActive] = useState<Item | null>(null);
  const [adding, setAdding] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const [history, setHistory] = useState(false);
  const [promptProperties,setPromptProperties]=useState<Item|null>(null);
  const [importingPrompts, setImportingPrompts] = useState(false);
  const [promptGroup,setPromptGroup]=useState("");
  const [promptRole,setPromptRole]=useState("");
  const [promptArchived,setPromptArchived]=useState(false);
  const [query, setQuery] = useState("");
  const [editing, setEditing] = useState(false);
  const [referenceTab, setReferenceTab] = useState<"notes"|"attachments"|"connections">("notes");
  const [bibliography, setBibliography] = useState<"import" | "export" | null>(null);
  const [exchange, setExchange] = useState<{mode:"import"|"export";item:Item} | null>(null);
  const [filters,setFilters]=useState(DEFAULT_REFERENCE_FILTERS);
  const [referenceArchivedTree,setReferenceArchivedTree] = useState<TreeEntry[]|null>(null);
  const [referenceTreeFailure,setReferenceTreeFailure] = useState("");
  const [pages,setPages]=useState<(string|null)[]>([null]);
  const [table,setTable]=useState(false);
  const [checked,setChecked]=useState(()=>new Map<string,Item>());
  const [editingStatuses,setEditingStatuses]=useState<Item[]|null>(null);
  const [linking,setLinking]=useState<Item[]|null>(null);
  const [recordHistory,setRecordHistory]=useState(false);
  const [recordManagement,setRecordManagement]=useState<Item|null>(null);
  const [loadFailure,setLoadFailure]=useState("");
  const [retry,setRetry]=useState(0);
  const [notice,setNotice]=useState("");
  const listCursor=pages.at(-1)??null;
  const Icon = group === "reference" ? BookOpen : Sparkles;
  const name = group === "reference" ? "参考文献" : "提示词";
  const referenceOwnerTree = useMemo(() => filters.include_archived && referenceArchivedTree
    ? referenceArchivedTree : visibleResearchTree(tree), [filters.include_archived, referenceArchivedTree, tree]);
  useEffect(() => {
    if (group !== "reference" || !filters.include_archived) {
      setReferenceArchivedTree(null);
      setReferenceTreeFailure("");
      return;
    }
    let active = true;
    setReferenceTreeFailure("");
    void readTreeSnapshot(token,true,null).then(result => {
      if (active) setReferenceArchivedTree(result.items ?? []);
    }).catch(error => {
      if (active) setReferenceTreeFailure(errorText(error));
    });
    return () => { active = false; };
  }, [token, group, filters.include_archived, epoch, retry]);
  useEffect(() => { if (sectionId) setReferenceTab("notes"); }, [sectionId,sectionVisit]);
  useEffect(() => {
    let running = true;
    setLoadFailure("");
    const timer = window.setTimeout(() => {
      const read = group==="reference" ? referenceList(token,query,filters,listCursor)
        : readPrompts(token,query,promptGroup,promptRole,promptArchived,listCursor);
      void read.then(page => {
        if (!running) return;
        setRecords(page.items); setCursor(page.next_cursor);
        setActive(previous => page.items.find(record => record.id === (previous?.id ?? selected)) ?? previous);
        if(group==="reference")setChecked(previous=>{
          const changes=page.items.filter(item=>previous.has(item.id)&&previous.get(item.id)?.revision!==item.revision);
          if(!changes.length)return previous;
          const next=new Map(previous);
          for(const item of changes)next.set(item.id,item);
          return next;
        });
      }).catch(error => { if (running) setLoadFailure(errorText(error)); });
    }, query.trim() ? 160 : 0);
    return () => { running = false;window.clearTimeout(timer); };
  }, [token, group, query, filters, listCursor, epoch, selected, retry, promptGroup, promptRole, promptArchived]);
  useEffect(() => {
    if (!selected) return;
    let running = true;
    void request<Item>(token, "record get", { id: selected }).then(item => {
      if (running && item.kind === group) setActive(item);
    }).catch(error => { if (running) onError(error); });
    return () => { running = false; };
  }, [token, selected, group, onError]);

  async function duplicatePrompt(item: Item) {
    if (!await guard.check()) return;
    try {
      const source = await request<Markdown>(token, "prompt get", {id: item.id});
      if (source.body === null) throw new Error("原提示词无法读取");
      const result = await request<BatchResult>(token, "prompt create", {
        fields: {...source.record.fields, title: label(source.record) + "（副本）", group: "自定义"}, body: source.body,
      });
      const created = result.data.results[0];
      if (created) { setActive(created); onChanged(); onVisit(created); }
    } catch (error) { onError(error); }
  }

  async function openBibliography(mode: "import" | "export") {
    if (await guard.check()) setBibliography(mode);
  }

  async function openExchange(mode: "import" | "export", item: Item) {
    try { if (await guard.check()) setExchange({mode,item}); }
    catch (error) { onError(error); }
  }
  async function editPrompt(item:Item) {
    try{
      if (!await guard.check()) return;
      const latest=await request<Item>(token,"record get",{id:item.id});
      setPromptProperties(latest);
    }catch(error){onError(error);}
  }
  async function afterDraft(action:()=>void) {
    try { if (await guard.check()) action(); }
    catch(error){onError(error);}
  }

  function resetReferencePage() {
    setPages([null]);setRecords(null);setCursor(null);
  }

  function applyFilters(next:ReferenceFilters) {
    setFilters(next);resetReferencePage();
  }

  function updateChecked(items:Item[],included:boolean) {
    setChecked(previous=>{
      const next=new Map(previous);
      for(const item of items){
        if(included)next.set(item.id,item);
        else next.delete(item.id);
      }
      return next;
    });
  }

  function statusesSaved(updated:Item[]) {
    const byId=new Map(updated.map(item=>[item.id,item]));
    setChecked(previous=>new Map([...previous].map(([id,item])=>[id,byId.get(id)??item])));
    setActive(previous=>previous?byId.get(previous.id)??previous:null);
    setEditingStatuses(null);
    setNotice(`已更新 ${updated.length.toLocaleString()} 篇文献的状态`);
    resetReferencePage();
    onChanged();
  }

  function selectRow(item:Item) {
    void afterDraft(()=>{setActive(item);setReferenceTab("notes");onVisit(item);});
  }

  function refreshManagedRecord(item:Item) {
    onChanged();
    void request<Item>(token,"record get",{id:item.id}).then(current=>{
      setActive(previous=>previous?.id===current.id ? current.deleted_at?null:current : previous);
      setChecked(previous=>{
        const next=new Map(previous);
        if(current.deleted_at) next.delete(current.id);
        else if(next.has(current.id)) next.set(current.id,current);
        return next;
      });
    }).catch(onError);
  }

  return <main className="general-page catalogue">
    <header className="page-header"><div><h1>{name}库</h1></div>
      <div className="page-actions">
        {group === "prompt" && <>
          <Button icon={Upload} onClick={() => void afterDraft(() => setImportingPrompts(true))}>导入模板</Button>
          <Button icon={History} onClick={() => setHistory(true)}>调研任务历史</Button>
        </>}
        {group === "reference" && <>
          <Button onClick={() => void openBibliography("import")}>批量导入文献</Button>
          <Button onClick={() => void openBibliography("export")}>导出文献</Button>
          {checked.size>0&&<>
            <Button icon={Link2} onClick={()=>void afterDraft(()=>setLinking([...checked.values()]))}>关联已选 {checked.size} 篇</Button>
            <Button onClick={()=>void afterDraft(()=>setEditingStatuses([...checked.values()]))}>批量修改状态</Button>
            <Button variant="ghost" onClick={()=>setChecked(new Map())}>清空选择</Button>
          </>}
        </>}
        <Button icon={Plus} variant="primary" onClick={() => setAdding(true)}>新建{name}</Button>
      </div>
    </header>
    {notice&&<p className="muted" role="status">{notice}</p>}
    <div className={group==="reference"&&table?"catalogue-grid reference-table-mode":"catalogue-grid"}>
      <div className="surface catalogue-list">
        <div className="toolbar"><Search size={16}/><input aria-label={"搜索" + name} placeholder={group === "reference" ? "题名、作者、关键词、DOI 等" : "搜索提示词"}
          value={query} onChange={event => {setQuery(event.target.value);resetReferencePage();}}/></div>
        {group==="prompt"&&<div className="prompt-filters">
          <label>分组<input list="prompt-groups" value={promptGroup}
            onChange={event=>{setPromptGroup(event.target.value);resetReferencePage();}}/>
            <datalist id="prompt-groups">{[...new Set(["领域","方向","选题","文献","评估","更新","学习","自定义",
              ...(records??[]).map(record=>field(record,"group")).filter(Boolean)])].map(group=><option value={group} key={group}/>)}</datalist>
          </label>
          <label>适用对象<select value={promptRole} onChange={event=>{setPromptRole(event.target.value);resetReferencePage();}}>
            <option value="">全部对象</option>
            {Object.entries(PROMPT_ROLES).map(([id,name])=><option key={id} value={id}>{name}</option>)}
          </select></label>
          <label className="check-field"><input type="checkbox" checked={promptArchived}
            onChange={event=>{setPromptArchived(event.target.checked);resetReferencePage();}}/>包含归档</label>
        </div>}
        {group==="reference"?<ReferenceList token={token} epoch={epoch} rows={records} active={active} tree={referenceOwnerTree} table={table} filters={filters}
          selected={new Set(checked.keys())} onFilters={applyFilters} onTable={setTable} onSelect={selectRow}
          onCheck={(item,included)=>updateChecked([item],included)} onCheckPage={updateChecked}/>
          : records?.map(item => <button type="button" className={"recent-row" + (active?.id === item.id ? " selected" : "")}
          key={item.id} onClick={()=>selectRow(item)}>
          <Icon size={17}/><span><strong>{label(item)}</strong><small>
            {[field(item,"group","提示词"),...words(item,"applicable_to").map(role=>PROMPT_ROLES[role]??role),
              item.archived_at?"已归档":new Date(item.updated_at).toLocaleDateString()].join(" · ")}
          </small></span>
          <ArrowRight size={15}/>
        </button>)}
        {group === "reference" && filters.include_archived && (referenceTreeFailure
          ? <div className="inline-alert" role="alert"><p>{referenceTreeFailure}</p><Button onClick={()=>setRetry(value=>value+1)}>重新读取关联对象</Button></div>
          : !referenceArchivedTree && <p className="muted" role="status">正在读取归档的关联对象</p>)}
        {loadFailure&&<div className="inline-alert" role="alert"><p>{loadFailure}</p><Button onClick={()=>setRetry(value=>value+1)}>重新读取</Button></div>}
        {!records&&!loadFailure&&<p className="muted" role="status">正在读取{name}</p>}
        {records?.length===0&&!loadFailure&&<Empty icon={Icon}
          title={query||promptGroup||promptRole||group==="reference"&&filters!==DEFAULT_REFERENCE_FILTERS?"未找到匹配记录":"还没有"+name}/>}
        {records&&(pages.length>1||cursor)&&<div className="evaluation-controls">
          <Button disabled={pages.length===1} onClick={()=>{setRecords(null);setPages(pages.slice(0,-1));}}>上一页</Button>
          <span className="muted">第 {pages.length} 页</span>
          <Button disabled={!cursor} onClick={()=>{setRecords(null);setPages([...pages,cursor]);}}>下一页</Button>
        </div>}
      </div>
      <div className="surface catalogue-detail">
        {active ? group === "reference" ? <>
          <div className="section-title"><h2>{label(active)}</h2>
            <div className="page-actions">
              <Button onClick={() => void (async () => {if (await guard.check()) setEditing(true);})()}>编辑文献属性</Button>
              <Button icon={Download} onClick={()=>void openExchange("export",active)}>导出此文献</Button>
              <Button icon={Link2} onClick={()=>void afterDraft(()=>setLinking([active]))}>关联到科研对象</Button>
              <Button icon={History} onClick={()=>setRecordHistory(true)}>历史</Button>
              <Button onClick={()=>void afterDraft(()=>setRecordManagement(active))}>管理</Button>
            </div></div>
          <dl className="metadata-grid">
            <div><dt>作者</dt><dd>{words(active,"authors").join("、") || "未填写"}</dd></div>
            <div><dt>出版年份</dt><dd>{String(active.fields.year ?? "未填写")}</dd></div>
            <div><dt>DOI</dt><dd>{field(active, "doi", "未填写")}</dd></div>
            <div><dt>其他标识</dt><dd>{identifierSummary(active.fields.identifiers) || "未填写"}</dd></div>
            <div><dt>类型</dt><dd>{referenceType(active)}</dd></div>
            <div><dt>刊物或会议</dt><dd>{field(active,"venue","未填写")}</dd></div>
            <div><dt>阅读状态</dt><dd>{READING_STATUS[field(active,"reading_status") as keyof typeof READING_STATUS]??READING_STATUS.unread}</dd></div>
            <div><dt>核验状态</dt><dd>{VERIFICATION_STATUS[field(active,"verification_status") as keyof typeof VERIFICATION_STATUS]??VERIFICATION_STATUS.unverified}</dd></div>
            <div><dt>录入来源</dt><dd>{referenceSource(active)}</dd></div>
            {field(active,"source_note")&&<div><dt>来源说明及核验依据</dt><dd>{field(active,"source_note")}</dd></div>}
          </dl>
          {field(active, "abstract") && <p className="quiet-note">{field(active, "abstract")}</p>}
          {field(active, "url") && <Button icon={ArrowRight} onClick={() => void openResearchLink(field(active, "url")).catch(onError)}>打开来源</Button>}
          <div className="segmented reference-tabs" role="group" aria-label="文献详情">
            {([["notes","阅读笔记"],["attachments","文献附件"],["connections","关联对象"]] as const).map(([tab,title])=>
              <button key={tab} type="button" aria-pressed={referenceTab===tab}
                onClick={()=>void afterDraft(()=>setReferenceTab(tab))}>{title}</button>)}
          </div>
          {referenceTab==="connections"?<ReferenceConnections key={active.id} token={token} reference={active} epoch={epoch} guard={guard}
            onOpen={onOpenItem} onChanged={onChanged}/>:referenceTab==="attachments"? <Links key={active.id} token={token} owner={active} types={["attachment"]} epoch={epoch} guard={guard}
            onChanged={onChanged} onError={onError} onVisit={onVisit}/>
            : <Sections key={active.id} token={token} owner={active} chosen={selected === active.id ? sectionId : null} chosenVersion={sectionVisit} epoch={epoch} guard={guard} includeArchived={includeArchived}
              onChanged={onChanged} onError={onError} onVisit={onVisit}
              onImport={item=>void openExchange("import",item)} onExport={item=>void openExchange("export",item)}/>}
        </> : <>
          <div className="page-actions catalogue-actions">
            {active.source === "builtin" && <Button icon={Copy} onClick={() => void duplicatePrompt(active)}>复制为自定义模板</Button>}
            {active.source!=="builtin"&&<>
              <Button onClick={()=>void editPrompt(active)}>模板属性</Button>
              <Button icon={History} onClick={()=>setRecordHistory(true)}>历史</Button>
              <Button onClick={()=>void afterDraft(()=>setRecordManagement(active))}>管理</Button>
              <Button icon={Download} onClick={()=>void openExchange("export",active)}>导出此模板</Button>
            </>}
            <Button icon={Clipboard} onClick={() => setPreviewing(true)}>预览和复制提示词</Button>
          </div>
          {field(active,"description")&&<p className="quiet-note">{field(active,"description")}</p>}
          {promptVariables(active).length>0&&<details className="task-sections"><summary>模板变量</summary>
            <ul>{promptVariables(active).map(variable=><li key={variable.key}>
              <code>{variable.key}</code> {variable.label}{variable.required?" · 必填":""}
              {variable.source?" · "+variable.source:""}</li>)}</ul>
          </details>}
          <Suspense fallback={<div className="muted">正在加载编辑器</div>}>
            <Editor key={active.id} token={token} item={active} guard={guard} onSaved={onChanged} />
          </Suspense>
        </> : <Empty icon={Icon} title={records ? "选择一条记录" : "正在读取记录"} />}
      </div>
    </div>
    {adding && (group==="reference"
      ? <Suspense fallback={<p className="muted" role="status">正在加载文献表单</p>}>
          <ReferenceForm token={token} guard={guard} onClose={()=>setAdding(false)}
            onCreated={item=>{setAdding(false);setActive(item);onChanged();onVisit(item);}}/>
        </Suspense>
      : <PromptProperties token={token} onClose={()=>setAdding(false)}
          onSaved={item=>{setAdding(false);setActive(item);onChanged();onVisit(item);}}/>)}
    {promptProperties&&<PromptProperties token={token} item={promptProperties} onClose={()=>setPromptProperties(null)}
      onSaved={item=>{setActive(item);setPromptProperties(null);onChanged();}}/>}
    {editing && active?.kind === "reference" && <EditReference key={active.id} token={token} item={active}
      onClose={() => setEditing(false)} onSave={item => {setActive(item);setEditing(false);onChanged();}}/>}
    {previewing && active && group === "prompt" && <PromptPreview token={token} prompt={active} onClose={() => setPreviewing(false)}/>}
    {history && <TaskHistory token={token} tree={tree} onClose={() => setHistory(false)} onChanged={onChanged} onOpenTarget={onOpenItem}/>}
    {bibliography === "import" && <BibliographyImport token={token} onClose={() => setBibliography(null)} onChanged={onChanged}/>}
    {bibliography === "export" && <BibliographyExport token={token} rows={records ?? []} active={active}
      chosen={[...checked.values()]} onClose={()=>setBibliography(null)}/>}
    {linking&&<LinkReferences token={token} tree={tree} items={linking} onClose={()=>setLinking(null)}
      onSaved={message=>{setLinking(null);setNotice(message);onChanged();}}/>}
    {editingStatuses&&<BatchReferenceStatus token={token} records={editingStatuses} onClose={()=>setEditingStatuses(null)}
      onSaved={statusesSaved} onConflict={onChanged}/>}
    {recordHistory&&active&&<RecordHistory token={token} record={active} onChanged={onChanged} onClose={()=>setRecordHistory(false)}/>}
    {recordManagement&&<RecordManagement token={token} tree={tree} item={recordManagement} initialMode="archive"
      onClose={()=>setRecordManagement(null)} onChanged={()=>refreshManagedRecord(recordManagement)}/>}
    {exchange?.mode==="import"&&<ImportDialog token={token} tree={tree} context={exchange.item}
      onClose={()=>setExchange(null)} onChanged={onChanged} onOpen={onOpenItem}/>}
    {importingPrompts && <ImportDialog token={token} tree={tree} promptsOnly
      onClose={() => setImportingPrompts(false)} onChanged={onChanged} onOpen={onOpenItem}/>}
    {exchange?.mode==="export"&&<ExportDialog token={token} workspaceId={workspaceId} tree={tree}
      item={{id:exchange.item.id,name:label(exchange.item),kind:exchange.item.kind,scopeId:exchange.item.scope_id}}
      onClose={()=>setExchange(null)}/>}
  </main>;
}

async function readPrompts(token:string,query:string,group:string,role:string,archived:boolean,cursor:string|null):Promise<List<Item>> {
  const items:Item[]=[];
  const groupText=group.trim().normalize("NFKC").toLocaleLowerCase();
  const limit=40;
  do {
    const options={limit:100,cursor,include_archived:archived};
    const page:List<Item>=query.trim()
      ? await request<List<SearchHit>>(token,"search query",{...options,kind:"prompt",query})
        .then(result=>({items:result.items.map(hit=>hit.record),next_cursor:result.next_cursor}))
      : await request<List<Item>>(token,"prompt list",options);
    for(const record of page.items){
      if(groupText&&!field(record,"group","自定义").normalize("NFKC").toLocaleLowerCase().includes(groupText))continue;
      if(role&&!words(record,"applicable_to").includes(role))continue;
      const last=items.at(-1);
      if(items.length===limit&&last)return {items,next_cursor:last.id};
      items.push(record);
    }
    cursor=page.next_cursor;
  } while(cursor);
  return {items,next_cursor:null};
}

type ReferenceEditReview={fields:Record<string,unknown>;candidateFields:Record<string,unknown>;
  items:ReferenceCandidate[];next:string|null;revision:number};

function EditReference({token, item, onClose, onSave}: {token: string; item: Item; onClose: () => void; onSave: (record: Item) => void}) {
  const [base]=useState(item);
  const [initialIdentifiers]=useState(()=>readIdentifiers(base.fields.identifiers));
  const [identifiers,setIdentifiers]=useState(initialIdentifiers.rows);
  const [initialLegacyIdentifiers]=useState(()=>initialIdentifiers.editable?"":JSON.stringify(base.fields.identifiers,null,2)??"");
  const [legacyIdentifiers,setLegacyIdentifiers]=useState(initialLegacyIdentifiers);
  const [initialFields] = useState({title: label(base), type:field(base,"type","other"),
    authors: words(base, "authors").join("\n"), year: String(base.fields.year ?? ""), venue:field(base,"venue"),
    publisher:field(base,"publisher"), keywords:words(base,"keywords").join("\n"), tags:words(base,"tags").join("\n"),
    source_note:field(base,"source_note"),
    doi: field(base,"doi"), url: field(base,"url"), abstract: field(base,"abstract"), reading_status: field(base,"reading_status","unread"),
    verification_status: field(base,"verification_status","unverified")});
  const [fields,setFields]=useState(initialFields);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [review,setReview]=useState<ReferenceEditReview|null>(null);
  const submitting=useRef(false);
  const invalidate=()=>{setReview(null);setError("");};
  const change = (key: keyof typeof fields, value: string) => {setFields(current => ({...current,[key]:value}));invalidate();};
  const lines=(text:string)=>text.split(/\r?\n/).map(value=>value.trim()).filter(Boolean);
  function fail(failure:unknown) {
    if(errorCode(failure)==="PLAN_STALE") {setReview(null);setError("工作区已变化，请重新保存并核对候选文献。");}
    else if(errorCode(failure)==="REVISION_CONFLICT") {setReview(null);setError("这条文献已被其他操作修改，请保留当前输入并重新打开后核对。");}
    else setError(errorText(failure));
  }
  async function apply(updated:Record<string,unknown>,revision?:number) {
    const operation=crypto.randomUUID();
    let result:BatchResult;
    try {
      result=await request<BatchResult>(token,"reference update",{id:base.id,expect_revision:base.revision,
        expect_workspace_revision:revision,operation_id:operation,fields:updated});
    } catch(failure) {
      const committed=await request<BatchResult|null>(token,"batch status",{operation_id:operation}).catch(()=>null);
      if(!committed)throw failure;
      result=committed;
    }
    const saved=result.data.results[0];
    if(!saved)throw new Error("更新结果缺少文献");
    onSave(saved);
  }
  async function save() {
    if(submitting.current||review||!fields.title.trim())return;
    submitting.current=true;setBusy(true);setError("");
    try {
      const year=fields.year.trim()?Number(fields.year):null;
      if(year!==null&&(!Number.isInteger(year)||year<1||year>9999))throw new Error("出版年份应为 1 到 9999 的整数。");
      const changed=(key:keyof typeof fields)=>fields[key]!==initialFields[key];
      const updated:Record<string,unknown>={};
      if(changed("title"))updated.title=fields.title.trim();
      if(changed("year"))updated.year=year;
      for(const key of ["type","reading_status","verification_status"] as const)
        if(changed(key))updated[key]=fields[key];
      for(const key of ["authors","keywords","tags"] as const)
        if(changed(key))updated[key]=lines(fields[key]);
      for(const key of ["venue","publisher","doi","url","abstract","source_note"] as const)
        if(changed(key))updated[key]=fields[key].trim()||null;
      if(initialIdentifiers.editable && identifiersChanged(identifiers,initialIdentifiers.rows)) {
        const values=identifierValues(identifiers);
        if(JSON.stringify(values)!==JSON.stringify(base.fields.identifiers??{}))updated.identifiers=values;
      }
      if(!initialIdentifiers.editable && legacyIdentifiers!==initialLegacyIdentifiers) {
        let parsed:unknown;
        try{parsed=JSON.parse(legacyIdentifiers);}
        catch{throw new Error("原有标识的 JSON 格式无效。");}
        if(!parsed || typeof parsed!=="object")throw new Error("原有标识应为 JSON 对象或数组。");
        updated.identifiers=parsed;
      }
      if(!Object.keys(updated).length){onClose();return;}
      const identityChanged=(["title","authors","year","doi","url"] as const).some(changed)||"identifiers" in updated;
      if(!identityChanged) {await apply(updated);return;}
      const candidateFields:Record<string,unknown>={title:updated.title??base.fields.title??fields.title.trim()};
      for(const key of ["authors","year","doi","url","identifiers"] as const) {
        const value=key in updated?updated[key]:base.fields[key];
        if(value!==undefined&&value!==null)candidateFields[key]=value;
      }
      const page=await request<ReferenceCandidatePage>(token,"reference candidates",{fields:candidateFields,exclude_id:base.id,limit:20});
      if(page.items.length)setReview({fields:updated,candidateFields,items:page.items,next:page.next_cursor,revision:page.workspace_revision});
      else await apply(updated,page.workspace_revision);
    } catch (failure) {fail(failure);}
    finally {submitting.current=false;setBusy(false);}
  }
  async function more() {
    if(submitting.current||!review?.next)return;
    submitting.current=true;setBusy(true);setError("");
    try {
      const page=await request<ReferenceCandidatePage>(token,"reference candidates",{
        fields:review.candidateFields,exclude_id:base.id,cursor:review.next,limit:20,
      });
      if(page.workspace_revision!==review.revision) {setReview(null);throw new Error("工作区已变化，请重新保存并核对候选文献。");}
      setReview({...review,items:[...review.items,...page.items],next:page.next_cursor});
    } catch(failure) {fail(failure);}
    finally {submitting.current=false;setBusy(false);}
  }
  async function saveDespiteMatch() {
    if(submitting.current||!review)return;
    submitting.current=true;setBusy(true);setError("");
    try {await apply(review.fields,review.revision);}
    catch(failure) {fail(failure);}
    finally {submitting.current=false;setBusy(false);}
  }
  return <Modal title="编辑文献属性" wide onClose={() => {if (!busy) onClose();}}>
    <form onSubmit={event => {event.preventDefault();void save();}}>
      <fieldset className="edit-reference-fields" disabled={busy}>
      <label>标题<input required value={fields.title} onChange={event => change("title",event.target.value)} autoFocus/></label>
      <div className="form-columns">
        <label>类型<select value={fields.type} onChange={event=>change("type",event.target.value)}>
          {Object.entries(REFERENCE_TYPES).map(([key,title])=><option key={key} value={key}>{title}</option>)}
        </select></label>
        <label>作者（每行一人）<textarea rows={3} value={fields.authors} onChange={event => change("authors",event.target.value)}/></label>
        <label>出版年份<input type="number" min={1} max={9999} value={fields.year} onChange={event => change("year",event.target.value)}/></label>
        <label>刊物或会议<input value={fields.venue} onChange={event=>change("venue",event.target.value)}/></label>
        <label>出版机构<input value={fields.publisher} onChange={event=>change("publisher",event.target.value)}/></label>
        <label>DOI<input value={fields.doi} onChange={event => change("doi",event.target.value)}/></label>
        <label>来源网址<input type="url" value={fields.url} onChange={event => change("url",event.target.value)}/></label>
        <label>阅读状态<select value={fields.reading_status} onChange={event => change("reading_status",event.target.value)}>
          {Object.entries(READING_STATUS).map(([key,title])=><option key={key} value={key}>{title}</option>)}</select></label>
        <label>核验状态<select value={fields.verification_status} onChange={event => change("verification_status",event.target.value)}>
          {Object.entries(VERIFICATION_STATUS).map(([key,title])=><option key={key} value={key}>{title}</option>)}</select></label>
      </div>
      <label>摘要<textarea value={fields.abstract} onChange={event => change("abstract",event.target.value)} rows={4}/></label>
      <div className="form-columns">
        <label>关键词（每行一个）<textarea rows={2} value={fields.keywords} onChange={event=>change("keywords",event.target.value)}/></label>
        <label>标签（每行一个）<textarea rows={2} value={fields.tags} onChange={event=>change("tags",event.target.value)}/></label>
      </div>
      <label>来源说明及核验依据<textarea rows={3} value={fields.source_note} onChange={event=>change("source_note",event.target.value)}/></label>
      {initialIdentifiers.editable
        ? <IdentifierFields rows={identifiers} onChange={rows=>{setIdentifiers(rows);invalidate();}} disabled={busy}/>
        : <><p className="inline-alert">现有其他标识的格式无法使用普通表单，保存其他属性时会保留原有内容。</p>
          <details><summary>查看或编辑原有标识（JSON）</summary>
            <label>标识数据<textarea rows={4} value={legacyIdentifiers} disabled={busy}
              onChange={event=>{setLegacyIdentifiers(event.target.value);invalidate();}}/></label>
          </details></>}
      </fieldset>
      {review&&<section className="output-result" aria-label="可能重复的文献">
        <h3>发现可能重复的文献</h3>
        <p className="muted">请核对后选择返回修改，或继续保存并保留两条文献。继续保存不会合并已有的附件和关联。</p>
        <div className="reference-candidates">{review.items.map(candidate=><div className="record-row static reference-candidate" key={candidate.record.id}>
          <span><strong>{label(candidate.record)}</strong><small>{[words(candidate.record,"authors").join("、"),candidate.record.fields.year,
            field(candidate.record,"venue"),field(candidate.record,"doi"),identifierSummary(candidate.record.fields.identifiers),
            ...candidate.reasons.map(reason=>candidateReasons[reason]??reason)].filter(Boolean).join(" · ")}</small>
            {field(candidate.record,"url")&&<small>{field(candidate.record,"url")}</small>}
            <small>记录 ID · {candidate.record.id}{candidate.record.archived_at?" · 已归档":""}</small></span>
        </div>)}</div>
        {review.next&&<Button disabled={busy} onClick={()=>void more()}>加载更多候选</Button>}
        <div className="inline-actions"><Button disabled={busy} onClick={()=>setReview(null)}>返回修改</Button>
          <Button variant="primary" disabled={busy} onClick={()=>void saveDespiteMatch()}>仍然保存</Button></div>
      </section>}
      {error && <p className="form-error" role="alert">{error}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
        <Button variant="primary" type="submit" disabled={busy || !fields.title.trim() || !!review}>保存文献</Button></div>
    </form>
  </Modal>;
}


export function Evaluations({token, workspaceId, tree, epoch, initialOwner, initialArchived, onSelect}: {
  token: string; workspaceId: string; tree: TreeEntry[]; epoch: number;
  initialOwner:Item|null; initialArchived:boolean; onSelect: (item: Item) => void;
}) {
  const [scope, setScope] = useState<"direction" | "topic">(initialOwner?.kind==="topic"?"topic":"direction");
  const [scopeIds,setScopeIds]=useState<string[]>([]);
  const [scopeDialog,setScopeDialog]=useState(false);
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
  const [includeArchived, setIncludeArchived] = useState(initialArchived || !!initialOwner?.archived_at);
  const [archivedTree, setArchivedTree] = useState<TreeEntry[] | null>(null);
  const [columns, setColumns] = useState<string[]>(["category", "status", "updated"]);
  const [nameWidth, setNameWidth] = useState(235);
  const [order, setOrder] = useState("title");
  const [overview, setOverview] = useState<EvaluationOverview[]>([]);
  const [failure, setFailure] = useState("");
  const [loading, setLoading] = useState(false);
  const [chosen, setChosen] = useState<string[]>(initialOwner?[initialOwner.id]:[]);
  const [saveComparison, setSaveComparison] = useState(false);
  const [compare, setCompare] = useState<string[] | null>(null);
  const [page, setPage] = useState(0);
  const [exporting, setExporting] = useState(false);
  const [exportNote, setExportNote] = useState("");
  const [readFailure,setReadFailure]=useState("");
  const [refresh,setRefresh]=useState(0);
  useEffect(() => {
    let active = true;
    setLoading(true); setReadFailure("");
    void request<EvaluationOverview[]>(token, "evaluation overview", {role: scope}).then(rows => { if (active) setOverview(rows); })
      .catch(error => { if (active) {setOverview([]);setReadFailure(errorText(error));} }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [epoch, scope, token, refresh]);
  useEffect(() => {
    setArchivedTree(null);
    if (!includeArchived) return;
    let current = true;
    void request<TreeEntry[]>(token, "category tree", { include_archived: true }).then(rows => { if (current) setArchivedTree(rows); })
      .catch(error => { if (current) { setFailure(errorText(error)); setIncludeArchived(false); } });
    return () => { current = false; };
  }, [token, epoch, includeArchived]);
  const sourceTree = includeArchived && archivedTree ? archivedTree : tree;
  const categoryChoices = useMemo(() => {
    const categories = sourceTree.filter(({record}) => record.kind === "category");
    return treeLocationChoices(categories, treePathLabels(categories));
  }, [sourceTree]);
  const categoryVisible = !category || categoryChoices.some(choice => choice.id === category);
  const filters = useMemo<EvaluationFilters>(() => ({
    scope, query, rating, category, status, decision, attention, verification, template, minimum, maximum, updatedAfter, includeArchived, order,
  }), [scope, query, rating, category, status, decision, attention, verification, template, minimum, maximum, updatedAfter, includeArchived, order]);
  const {rows: choices, templates, comparable, invalidRange} = useMemo(
    () => filterEvaluations(sourceTree, overview, filters,scopeIds), [sourceTree, overview, filters, scopeIds]);
  const visible = new Set(choices.map(({record}) => record.id));
  const selected = chosen.filter(id => visible.has(id));
  const dataLoading = loading || (includeArchived && !archivedTree);
  const canExport = choices.length > 0 && !dataLoading && !readFailure && !invalidRange && !exporting;
  const columnOptions = [["category", "分类"], ["status", "调研状态"], ["attention", "关注度"],
    ["template","评分模板"],["verification","评估核验"],["coverage","覆盖率"],["researchDate","调研截止日期"],["updated", "最近更新"]] as const;
  function applyPreset(preset: {filters: EvaluationFilters; comparison: string[]; scopeIds?:string[]}) {
    const next = preset.filters;
    if (!next || (next.scope !== "direction" && next.scope !== "topic") || !Array.isArray(preset.comparison)
      || preset.comparison.some(id=>typeof id!=="string") || preset.scopeIds!==undefined&&
        (!Array.isArray(preset.scopeIds)||preset.scopeIds.some(id=>typeof id!=="string"))
      || Object.entries(filters).some(([key, value]) => typeof next[key as keyof EvaluationFilters] !== typeof value)) {
      throw new Error("评估预设格式无效");
    }
    setScope(next.scope); setQuery(next.query); setRating(next.rating); setCategory(next.category);
    setStatus(next.status); setDecision(next.decision); setAttention(next.attention); setVerification(next.verification);
    setTemplate(next.template); setMinimum(next.minimum); setMaximum(next.maximum); setUpdatedAfter(next.updatedAfter);
    setIncludeArchived(next.includeArchived); setOrder(next.order); setPage(0);
    setScopeIds(preset.scopeIds??[]);
    setChosen(preset.comparison); setSaveComparison(preset.comparison.length >= 2);
    setExportNote("");
  }
  async function exportList(format: "markdown" | "csv") {
    if (!canExport) return;
    const selectedIds = new Set(selected);
    const roots = choices.map(({record}) => record.id).filter(id => !selectedIds.size || selectedIds.has(id));
    setExporting(true); setFailure(""); setExportNote("");
    try {
      const result = await exportResearch(token, format, {roots, title: "科研评估清单",
        references: false, archived: includeArchived, evaluation_details: true, evaluation_list: true}, null);
      if (result) setExportNote("已保存到 " + displayPath(result.path));
    } catch (error) { setFailure(errorText(error)); } finally { setExporting(false); }
  }
  const pageSize = 35;
  const currentPage = Math.min(page,Math.max(0,Math.ceil(choices.length / pageSize) - 1));
  return <main className="general-page">
    <header className="page-header"><div><h1>选题评估</h1><p>查看方向和具体选题的评估记录</p></div>
      <div className="segmented">{([["direction", "方向"], ["topic", "具体选题"]] as const).map(([value, name]) =>
        <button type="button" key={value} aria-pressed={scope === value} onClick={() => {
          if(value!==scope){setScope(value);setScopeIds([]);setChosen([]);setPage(0);setTemplate("");}
        }}>{name}</button>)}</div>
    </header>
    <div className="evaluation-controls">
      <div className="toolbar"><Search size={17}/><input value={query} onChange={event => {setQuery(event.target.value);setPage(0);}}
        placeholder="查找研究对象" aria-label="查找研究对象"/></div>
      <label className="toolbar-label">评估状态<select value={rating} onChange={event => {setRating(event.target.value);setPage(0);}}>
        <option value="all">全部</option><option value="scored">已有评估</option><option value="complete">完整评分</option>
        <option value="partial">评估未完成</option><option value="empty">尚未选择</option>
      </select></label>
      <Button onClick={()=>setScopeDialog(true)}>{scopeIds.length?"指定对象 · "+scopeIds.length+" 项":"指定对象"}</Button>
      {chosen.length>0&&<Button variant="ghost" onClick={()=>setChosen([])}>清空比较选择</Button>}
      <Button variant="primary" disabled={selected.length < 2 || dataLoading} onClick={() => setCompare(selected)}>比较已选 {selected.length} 项</Button>
      <Button disabled={!canExport} onClick={() => void exportList("csv")}>导出 CSV</Button>
      <Button disabled={!canExport} onClick={() => void exportList("markdown")}>导出 Markdown</Button>
    </div>
    <div className="evaluation-controls">
      <label className="toolbar-label">调研状态<select value={status} onChange={event => {setStatus(event.target.value);setPage(0);}}>
        <option value="">全部</option>{Object.entries(researchStatus).map(([value, name]) => <option key={value} value={value}>{name}</option>)}
      </select></label>
      <div className="location-filter">
        <LocationPicker name="分类" choices={categoryChoices} value={category} onChange={value => {setCategory(value);setPage(0);}}>
          <option value="">全部</option>
          {!categoryVisible && <option value={category}>已选分类当前不可见</option>}
        </LocationPicker>
      </div>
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
      capture={() => ({filters,scopeIds,comparison:saveComparison?selected:[]})} apply={applyPreset}>
      <label className="check-field"><input type="checkbox" checked={saveComparison}
        disabled={!saveComparison && selected.length < 2} onChange={event => setSaveComparison(event.target.checked)} />同时保存已选比较对象</label>
    </WorkspacePresets>
    {!dataLoading && selected.length < chosen.length &&
      <p className="muted" role="status">{chosen.length - selected.length} 个已选对象当前不可见</p>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {readFailure&&<div className="inline-alert" role="alert"><p>{readFailure}</p><Button onClick={()=>setRefresh(value=>value+1)}>重试读取评估</Button></div>}
    {exportNote && <p className="muted" role="status">{exportNote}</p>}
    {invalidRange && <p className="form-error" role="alert">请输入 0 到 10 之间的评分区间。</p>}
    {!comparable && <p className="muted">选择同一评分模板版本后可按综合分筛选与排序。</p>}
    {dataLoading && <p className="muted" role="status">正在读取评估列表</p>}
    {choices.length ? <div className="compare-table"><table className="data-table"><thead><tr><th>选择</th><th style={{minWidth:nameWidth,width:nameWidth}}>研究对象</th><th>当前评估</th>
      {columnOptions.filter(([key]) => columns.includes(key)).map(([key, title]) => <th key={key}>{title}</th>)}</tr></thead>
      <tbody>{choices.slice(currentPage*pageSize,(currentPage+1)*pageSize).map(({record, evaluation, path}) => <tr key={record.id}>
        <td><input type="checkbox" checked={selected.includes(record.id)} disabled={!selected.includes(record.id) && chosen.length>=50}
          aria-label={"比较 " + label(record)} onChange={event=>{
            const checked=event.target.checked;
            setChosen(previous=>checked?[...previous,record.id]:previous.filter(id=>id!==record.id));
          }}/></td>
        <td><button type="button" onClick={() => onSelect(record)}>{label(record)}</button></td>
        <td>{evaluation ? displayScore(evaluation.summary) : record.fields.current_evaluation_id ? loading?"正在读取":"评分暂不可读" : "未评分"}</td>
        {columns.includes("category") && <td>{path.join(" / ") || "根目录"}</td>}
        {columns.includes("status") && <td>{researchStatus[field(record,"research_status")] ?? "—"}</td>}
        {columns.includes("attention") && <td>{{low:"低",normal:"普通",high:"高"}[field(record,"attention")] ?? "—"}</td>}
        {columns.includes("template") && <td>{evaluation?templates.get(evaluation.template_key):"—"}</td>}
        {columns.includes("verification") && <td>{evaluation?VERIFICATION_STATUS[evaluation.verification_status as keyof typeof VERIFICATION_STATUS]??"待核验":"—"}</td>}
        {columns.includes("coverage") && <td>{evaluation?Math.round(evaluation.summary.coverage*100)+"%":"—"}</td>}
        {columns.includes("researchDate") && <td>{field(record,"research_as_of")||"—"}</td>}
        {columns.includes("updated") && <td>{new Date(record.updated_at).toLocaleDateString()}</td>}</tr>)}</tbody></table></div>
      : !dataLoading && !readFailure && !invalidRange && <Empty icon={Target} title="当前范围没有可评估对象"/>}
    {choices.length > pageSize && <div className="evaluation-controls">
      <Button onClick={() => setPage(currentPage-1)} disabled={currentPage===0}>上一页</Button>
      <span className="muted">第 {currentPage+1} 页 / {Math.ceil(choices.length/pageSize)} 页</span>
      <Button onClick={() => setPage(currentPage+1)} disabled={(currentPage+1)*pageSize>=choices.length}>下一页</Button>
    </div>}
    {scopeDialog&&<EvaluationScopeDialog tree={sourceTree} role={scope} current={scopeIds} onClose={()=>setScopeDialog(false)}
      onApply={ids=>{setScopeIds(ids);setPage(0);setScopeDialog(false);}}/>}
    {compare && <ComparisonDialog token={token} ids={compare} onSelect={item => {setCompare(null);onSelect(item);}} onClose={() => setCompare(null)}/>}
  </main>;
}

export function Settings({workspace, onOpen, onRestore, onClone, onImport, onExport, onChanged, onError, onOpenItem}: {
  workspace: ActiveWorkspace; onOpen: () => void;
  onRestore: () => void; onClone: () => void; onImport: () => void; onExport: () => void;
  onChanged: () => void; onError: (error: unknown) => void;
  onOpenItem: (item:Item, revealArchived?:boolean) => Promise<boolean>;
}) {
  const [templates, setTemplates] = useState<Template[]>([]);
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
  return <main className="general-page settings">
    <header className="page-header"><div><h1>设置</h1><p>工作区、模板与界面</p></div></header>
    <section className="surface settings-section">
      <div className="section-title"><h2><HardDrive size={18}/> 工作区</h2><Button icon={FolderOpen} onClick={onOpen}>切换工作区</Button></div>
      <dl className="metadata-grid"><div><dt>显示名称</dt><dd>{workspace.info.name}</dd></div><div><dt>数据版本</dt><dd>{workspace.info.schema_version}</dd></div>
        <div className="path-field"><dt>本地位置</dt><dd>{displayPath(workspace.path)}</dd></div></dl>
      <Button disabled={workspace.recovery_required} onClick={()=>setTrash(true)}>打开回收站</Button>
      <Button disabled={workspace.recovery_required} onClick={()=>setReclaim(true)}>清理附件空间</Button>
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
      <WorkspaceSpecifications token={workspace.token} disabled={workspace.recovery_required} onChanged={onChanged}/>
    </section>
    <InterfaceSettings/>
    <About workspace={workspace}/>
    {details && <TemplateVersionDetails token={workspace.token} template={details} onClose={()=>setDetails(null)}
      onEdit={()=>{setEditingTemplate(details);setDetails(null);}}/>}
    {editingTemplate&&<EditTemplateVersion token={workspace.token} source={editingTemplate}
      nextVersion={Math.max(editingTemplate.version,...templates.filter(template=>template.id===editingTemplate.id).map(template=>template.version))+1}
      onClose={()=>setEditingTemplate(null)} onSaved={()=>{setEditingTemplate(null);setTemplateEpoch(value=>value+1);onChanged();}}/>}
    {trash&&<TrashDialog token={workspace.token} onClose={()=>setTrash(false)} onChanged={onChanged}/>}
    {reclaim&&<AttachmentReclaimDialog token={workspace.token} onClose={()=>setReclaim(false)} onChanged={onChanged}/>}
    {exchangeHistory&&<ExchangeHistory key={workspace.token} token={workspace.token} onClose={()=>setExchangeHistory(false)} onChanged={onChanged} onOpenItem={onOpenItem}/>}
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

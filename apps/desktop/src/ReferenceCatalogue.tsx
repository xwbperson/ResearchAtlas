import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowRight, BookOpen, Link2 } from "lucide-react";
import { applyRecordFieldBatch, errorCode, errorText, field, itemType, label, request, words, type Info, type Item, type List, type TreeEntry } from "./api";
import { Button, Empty, Modal, Pagination } from "./components";
import { ReferenceView } from "./Materials";
import { LocationPicker } from "./LocationPicker";
import type { NavigationGuard } from "./NavigationGuard";
import { treePathLabels, visibleResearchTree } from "./treePaths";

export const REFERENCE_TYPES = {
  article: "期刊论文", conference: "会议论文", book: "书籍", preprint: "预印本", standard: "标准",
  thesis: "学位论文", report: "报告", other: "其他",
} as const;
export const READING_STATUS = {unread:"未读", reading:"阅读中", read:"已读"} as const;
export const VERIFICATION_STATUS = {unverified:"待核验", partially_verified:"部分核验", verified:"已核验"} as const;
const REFERENCE_SOURCES: Record<string, string> = {manual:"手动录入", import:"数据包或题录导入", ai:"AI 调研导入"};

export interface ReferenceFilters {
  type: string;
  year: string;
  reading_status: string;
  verification_status: string;
  source: string;
  owner_id: string;
  section_id: string;
  include_related: boolean;
  include_archived: boolean;
}

export const DEFAULT_REFERENCE_FILTERS: ReferenceFilters = {
  type:"", year:"", reading_status:"", verification_status:"", source:"", owner_id:"", section_id:"", include_related:false, include_archived:false,
};

export function referenceList(token:string, query:string, filters:ReferenceFilters, cursor:string|null) {
  return request<List<Item>>(token,"reference catalogue",{
    query, type:filters.type||null, year:filters.year?Number(filters.year):null,
    reading_status:filters.reading_status||null, verification_status:filters.verification_status||null,
    source:filters.source||null, owner_id:filters.section_id||filters.owner_id||null,
    include_related:!filters.section_id&&filters.include_related,
    include_archived:filters.include_archived, cursor, limit:40,
  });
}

const COLUMNS = [
  ["authors","作者"],["year","年份"],["type","类型"],["venue","刊物或会议"],["doi","DOI"],
  ["keywords","关键词"],["source","录入来源"],["reading_status","阅读状态"],
  ["verification_status","核验状态"],["updated","更新时间"],
] as const;

export function referenceType(record:Item) {
  return REFERENCE_TYPES[field(record,"type") as keyof typeof REFERENCE_TYPES] ?? "其他";
}

export function referenceSource(record:Item) {
  return REFERENCE_SOURCES[record.source] ?? record.source;
}

function columnValue(record: Item, key: typeof COLUMNS[number][0]) {
  if (key==="authors"||key==="keywords") return words(record,key).join("、") || "—";
  if (key==="year") return String(record.fields.year??"—");
  if (key==="type") return referenceType(record);
  if (key==="source") return referenceSource(record);
  if (key==="reading_status") return READING_STATUS[field(record,key) as keyof typeof READING_STATUS] ?? READING_STATUS.unread;
  if (key==="verification_status") return VERIFICATION_STATUS[field(record,key) as keyof typeof VERIFICATION_STATUS] ?? VERIFICATION_STATUS.unverified;
  if (key==="updated") return new Date(record.updated_at).toLocaleDateString();
  return field(record,key)||"—";
}

export function ReferenceList({token, epoch, rows, active, tree, filters, table, selected, onFilters, onTable, onSelect, onCheck, onCheckPage}: {
  token:string; epoch:number; rows:Item[]|null; active:Item|null; tree:TreeEntry[]; filters:ReferenceFilters; table:boolean; selected:ReadonlySet<string>;
  onFilters:(filters:ReferenceFilters)=>void; onTable:(table:boolean)=>void; onSelect:(record:Item)=>void;
  onCheck:(record:Item,checked:boolean)=>void;
  onCheckPage:(records:Item[],checked:boolean)=>void;
}) {
  const [columns,setColumns]=useState<ReadonlySet<string>>(()=>new Set(["authors","year","type","doi","reading_status","verification_status"]));
  const [ownerQuery,setOwnerQuery]=useState("");
  const [ownerPage,setOwnerPage]=useState(0);
  const paths=useMemo(()=>treePathLabels(tree),[tree]);
  const ownerTerm=ownerQuery.trim().normalize("NFKC").toLocaleLowerCase();
  const owners=tree.filter(({record})=>(paths.get(record.id)??label(record)).normalize("NFKC").toLocaleLowerCase().includes(ownerTerm));
  const ownerPages=Math.max(1,Math.ceil(owners.length/200));
  const ownerIndex=Math.min(ownerPage,ownerPages-1);
  const ownerChoices=owners.slice(ownerIndex*200,(ownerIndex+1)*200);
  const shown=COLUMNS.filter(([key])=>columns.has(key));
  const choices=([
    ["type","类型",REFERENCE_TYPES],["reading_status","阅读状态",READING_STATUS],
    ["verification_status","核验状态",VERIFICATION_STATUS],["source","录入来源",REFERENCE_SOURCES],
  ] as const);
  const owner = tree.find(({record}) => record.id === filters.owner_id)?.record;
  const checkbox=(record:Item)=><input type="checkbox" aria-label={"选择 "+label(record)} checked={selected.has(record.id)}
    onChange={event=>onCheck(record,event.target.checked)}/>;
  const allOnPage=rows?.every(record=>selected.has(record.id))??false;

  return <>
    <div className="evaluation-controls">
      {choices.map(([key,title,options])=><label key={key} className="toolbar-label">{title}<select value={filters[key]}
        onChange={event=>onFilters({...filters,[key]:event.target.value})}>
        <option value="">全部</option>{Object.entries(options).map(([id,text])=><option key={id} value={id}>{text}</option>)}
      </select></label>)}
      <label className="toolbar-label">发表年份<input className="reference-year" type="number" min={1} max={9999}
        value={filters.year} onChange={event=>onFilters({...filters,year:event.target.value})}/></label>
      <label className="toolbar-label">查找关联对象<input type="search" value={ownerQuery} placeholder="名称或路径" onChange={event=>{
        setOwnerQuery(event.target.value);setOwnerPage(0);
      }}/></label>
      <label className="toolbar-label">关联到<select className="path-select" value={filters.owner_id}
        onChange={event=>onFilters({...filters,owner_id:event.target.value,section_id:"",include_related:!!event.target.value&&filters.include_related})}>
        <option value="">全部对象</option>
        {filters.owner_id&&!ownerChoices.some(({record})=>record.id===filters.owner_id)&&
          <option value={filters.owner_id}>{paths.get(filters.owner_id)??"已选对象当前不可见"}</option>}
        {ownerChoices.map(({record})=><option key={record.id} value={record.id}>{paths.get(record.id)??label(record)}</option>)}
      </select></label>
      {owner&&<ReferenceSectionFilter key={owner.id} token={token} epoch={epoch} ownerId={owner.id}
        archived={filters.include_archived} value={filters.section_id}
        onChange={section_id=>onFilters({...filters,section_id})}/>}
      {filters.owner_id&&!filters.section_id&&<label className="check-field"><input type="checkbox" checked={filters.include_related}
        onChange={event=>onFilters({...filters,include_related:event.target.checked})}/>
        {owner&&field(owner,"role")==="direction"?"包含直属选题及板块引用":"包含板块引用"}</label>}
      {ownerPages>1&&<Pagination page={ownerIndex} pages={ownerPages} label="文献关联对象筛选分页" onChange={setOwnerPage}/>}
      {ownerTerm&&!owners.length&&<span className="muted" role="status">没有匹配的对象，已选筛选条件会保留。</span>}
      <label className="check-field"><input type="checkbox" checked={filters.include_archived}
        onChange={event=>onFilters({...filters,include_archived:event.target.checked})}/>包含归档</label>
    </div>
    <div className="evaluation-controls">
      <div className="segmented" role="group" aria-label="文献列表布局">
        <button type="button" aria-pressed={!table} onClick={()=>onTable(false)}>列表</button>
        <button type="button" aria-pressed={table} onClick={()=>onTable(true)}>表格</button>
      </div>
      {!!rows?.length&&<Button aria-pressed={allOnPage} onClick={()=>onCheckPage(rows,!allOnPage)}>
        {allOnPage?"取消选中本页":"选中本页"}
      </Button>}
      {table&&<details className="research-columns"><summary>显示列</summary>
        <div className="evaluation-controls">{COLUMNS.map(([key,title])=><label key={key}>
          <input type="checkbox" checked={columns.has(key)} onChange={event=>{
            const checked=event.target.checked;
            setColumns(previous=>new Set(checked?[...previous,key]:[...previous].filter(value=>value!==key)));
          }}/>{title}</label>)}</div>
      </details>}
    </div>
    {!!rows?.length&&(table?<div className="compare-table reference-list-scroll"><table className="data-table reference-table">
      <thead><tr><th>选择</th><th>题名</th>{shown.map(([key,title])=><th key={key}>{title}</th>)}</tr></thead>
      <tbody>{rows.map(record=><tr key={record.id} aria-selected={active?.id===record.id}>
        <td>{checkbox(record)}</td>
        <td><button type="button" onClick={()=>onSelect(record)}>{label(record)}</button>{record.archived_at&&<small>已归档</small>}</td>
        {shown.map(([key])=><td key={key}>{columnValue(record,key)}</td>)}
      </tr>)}</tbody>
    </table></div>:<div className="reference-list-scroll">
      {rows.map(record=><div className={"reference-compact-row"+(active?.id===record.id?" selected":"")} key={record.id}>
        {checkbox(record)}<button className="recent-row" onClick={()=>onSelect(record)} type="button">
          <BookOpen size={17}/><span><strong>{label(record)}</strong><small>
            {[record.archived_at&&"已归档",record.fields.year,columnValue(record,"verification_status"),field(record,"doi")].filter(Boolean).join(" · ")}
          </small></span><ArrowRight size={15}/>
        </button>
      </div>)}
    </div>)}
  </>;
}

function ReferenceSectionFilter({token, epoch, ownerId, archived, value, onChange}: {
  token:string; epoch:number; ownerId:string; archived:boolean; value:string; onChange:(id:string)=>void;
}) {
  const [sections,setSections] = useState<{archived:boolean; choices:{id:string;title:string}[]}|null>(null);
  const [failure,setFailure] = useState("");
  const [retry,setRetry] = useState(0);
  const choices = sections?.archived === archived ? sections.choices : [];
  useEffect(() => {
    let active = true;
    setFailure("");
    async function read() {
      const items:Item[] = [];
      let cursor:string|null = null;
      do {
        const page:List<Item> = await request(token,"section list",{scope_id:ownerId, include_archived:archived, limit:100, cursor});
        if (!active) return;
        items.push(...page.items);
        cursor = page.next_cursor;
      } while (cursor);
      items.sort((a,b)=>Number(a.fields.sort_order??0)-Number(b.fields.sort_order??0) || label(a).localeCompare(label(b),"zh-CN"));
      setSections({archived, choices:items.map(item=>({id:item.id,title:label(item)}))});
    }
    void read().catch(error=>{ if (active) setFailure(errorText(error)); });
    return () => { active = false; };
  }, [token, epoch, ownerId, archived, retry]);
  if (failure) return <div className="inline-alert" role="alert"><p>{failure}</p>
    <Button onClick={()=>setRetry(count=>count+1)}>重新读取板块</Button></div>;
  if (!choices.length && !value) return null;
  return <div className="location-filter">
    <LocationPicker name="调研板块" choices={choices} value={value} onChange={onChange}>
      <option value="">按科研对象筛选</option>
      {value&&!choices.some(section=>section.id===value)&&<option value={value}>已选板块当前不可见</option>}
    </LocationPicker>
  </div>;
}

export function BatchReferenceStatus({token,records,onClose,onSaved,onConflict}: {
  token:string;records:Item[];onClose:()=>void;onSaved:(records:Item[])=>void;onConflict:()=>void;
}) {
  const [reading,setReading] = useState("");
  const [verification,setVerification] = useState("");
  const [page,setPage] = useState(0);
  const [busy,setBusy] = useState(false);
  const [failure,setFailure] = useState("");
  const [stale,setStale] = useState(false);
  const submitting=useRef(false);
  const pageSize=20;

  async function save() {
    if(submitting.current || stale || !(reading||verification))return;
    submitting.current=true;
    setBusy(true);setFailure("");
    const fields:Record<string,string>={};
    if(reading)fields.reading_status=reading;
    if(verification)fields.verification_status=verification;
    try {
      const result=await applyRecordFieldBatch(token,records,fields);
      onSaved(result.data.results);
    } catch(error) {
      if(["REVISION_CONFLICT","RECORD_NOT_FOUND","RECORD_DELETED"].includes(errorCode(error))){
        setStale(true);
        setFailure("有选中的文献已变更。请返回列表，核对最新记录后重新打开批量修改。");
        onConflict();
      }else setFailure(errorText(error));
    } finally {submitting.current=false;setBusy(false);}
  }

  return <Modal title={`批量修改文献状态 · ${records.length.toLocaleString()} 篇`} wide onClose={()=>{if(!busy)onClose();}}>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      <div className="form-columns">
        <label>阅读状态<select value={reading} disabled={busy||stale} onChange={event=>setReading(event.target.value)}>
          <option value="">保持各自原值</option>
          {Object.entries(READING_STATUS).map(([key,title])=><option key={key} value={key}>{title}</option>)}
        </select></label>
        <label>核验状态<select value={verification} disabled={busy||stale} onChange={event=>setVerification(event.target.value)}>
          <option value="">保持各自原值</option>
          {Object.entries(VERIFICATION_STATUS).map(([key,title])=><option key={key} value={key}>{title}</option>)}
        </select></label>
      </div>
      <div className="compare-table"><table className="data-table">
        <thead><tr><th scope="col">题名</th><th scope="col">当前阅读状态</th><th scope="col">当前核验状态</th></tr></thead>
        <tbody>{records.slice(page*pageSize,(page+1)*pageSize).map(record=><tr key={record.id}>
          <th scope="row">{label(record)}</th><td>{columnValue(record,"reading_status")}</td><td>{columnValue(record,"verification_status")}</td>
        </tr>)}</tbody>
      </table></div>
      <Pagination page={page} pages={Math.ceil(records.length/pageSize)} onChange={setPage} label="已选文献分页" disabled={busy}/>
      {failure&&<p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button disabled={busy} onClick={onClose}>{stale?"返回列表":"取消"}</Button>
        <Button type="submit" variant="primary" disabled={busy||stale||!(reading||verification)}>{busy?"正在保存":"保存修改"}</Button></div>
    </form>
  </Modal>;
}

interface Connection {link:Item;owner:Item;path:string[];archived_path:boolean;evidence_count:number}

export function ReferenceConnections({token,reference,epoch,guard,onOpen,onChanged}: {
  token:string;reference:Item;epoch:number;guard:NavigationGuard;onOpen:(owner:Item,revealArchived?:boolean)=>void;onChanged:()=>void;
}) {
  const [page,setPage]=useState<List<Connection>|null>(null);
  const [pages,setPages]=useState<(string|null)[]>([null]);
  const [failure,setFailure]=useState("");
  const [attempt,setAttempt]=useState(0);
  const [active,setActive]=useState<Connection|null>(null);
  const cursor=pages.at(-1)??null;
  useEffect(()=>{
    let live=true;
    setPage(null); setFailure("");
    void request<List<Connection>>(token,"reference connections",{id:reference.id,cursor,limit:30})
      .then(result=>{if(live)setPage(result);})
      .catch(error=>{if(live)setFailure(errorText(error));});
    return()=>{live=false;};
  },[token,reference.id,cursor,epoch,attempt]);

  return <section aria-label="文献关联对象">
    {!page&&!failure&&<p className="muted" role="status">正在读取关联</p>}
    {failure&&<div className="inline-alert" role="alert"><p>{failure}</p><Button onClick={()=>setAttempt(value=>value+1)}>重试</Button></div>}
    {page?.items.length===0&&<Empty icon={Link2} title={cursor?"此页没有关联":"尚未关联科研对象"}/>}
    {page?.items.map(row=><div className="record-row static" key={row.link.id}>
      <button type="button" className="record-detail-button" onClick={()=>onOpen(row.owner,row.archived_path)}>{row.path.join(" / ")}</button>
      <small>{itemType(row.owner)}{row.archived_path||row.link.archived_at?" · 已归档":""}</small>
      <Button onClick={()=>setActive(row)}>证据与关联 · {row.evidence_count}</Button>
    </div>)}
    {page&&(pages.length>1||page.next_cursor)&&<div className="evaluation-controls">
      <Button disabled={pages.length===1} onClick={()=>setPages(pages.slice(0,-1))}>上一页</Button>
      <Button disabled={!page.next_cursor} onClick={()=>setPages([...pages,page.next_cursor])}>下一页</Button>
    </div>}
    {active&&<ReferenceView token={token} item={reference} link={active.link} ownerPath={active.path}
      guard={guard} onClose={()=>setActive(null)} onChanged={onChanged}/>}
  </section>;
}

export function LinkReferences({token,tree,items,onClose,onSaved}: {
  token:string;tree:TreeEntry[];items:Item[];onClose:()=>void;onSaved:(message:string)=>void;
}) {
  const [ownerId,setOwnerId]=useState("");
  const [search,setSearch]=useState("");
  const [ownerPage,setOwnerPage]=useState(0);
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const submitting=useRef(false);
  const targets = useMemo(() => visibleResearchTree(tree), [tree]);
  const byId = useMemo(() => new Map(targets.map(({record}) => [record.id, record])), [targets]);
  const paths=useMemo(()=>treePathLabels(tree),[tree]);
  const term=search.trim().normalize("NFKC").toLocaleLowerCase();
  const candidates=targets.filter(({record})=>
    (paths.get(record.id)??label(record)).normalize("NFKC").toLocaleLowerCase().includes(term));
  const pages=Math.max(1,Math.ceil(candidates.length/200));
  const page=Math.min(ownerPage,pages-1);
  const visible=candidates.slice(page*200,(page+1)*200);

  async function link() {
    const owner=byId.get(ownerId);
    if(submitting.current)return;
    if(!owner||owner.archived_at){setFailure("所选对象已归档或不可用，请重新选择。");return;}
    submitting.current=true;setBusy(true);setFailure("");
    try {
      const {workspace_revision}=await request<Info>(token,"workspace info");
      const linked=new Map<string, Item>();
      let cursor:string|null=null;
      do {
        const page:List<Item>=await request(token,"relation list",{scope_id:owner.id,cursor,include_archived:true,limit:200});
        for(const record of page.items) if(field(record,"relation_type")==="reference_link") linked.set(field(record,"to_id"), record);
        cursor=page.next_cursor;
      } while(cursor);
      const operations=items.filter(reference=>!linked.has(reference.id)).map(reference=>({
        action:"create",kind:"relation",fields:{relation_type:"reference_link",
          from_id:owner.id,from_type:owner.kind,to_id:reference.id,to_type:"reference"},
      }));
      if(operations.length)await request(token,"batch apply",{expect_workspace_revision:workspace_revision,operations});
      const archived = items.filter(item => linked.get(item.id)?.archived_at).length;
      const existing = items.length - operations.length - archived;
      onSaved(`新增 ${operations.length} 条关联 · 已有关联 ${existing} 条` + (archived ? ` · 已归档关联 ${archived} 条` : ""));
    } catch(error){setFailure(errorText(error));}
    finally{submitting.current=false;setBusy(false);}
  }

  return <Modal title="关联文献到科研对象" onClose={()=>{if(!busy)onClose();}}>
    <p className="muted">{items.length===1&&items[0] ? label(items[0]) : `已选 ${items.length} 篇文献`}</p>
    <label>查找对象<input type="search" value={search} disabled={busy} placeholder="输入名称或上级路径" onChange={event=>{
      setSearch(event.target.value);setOwnerPage(0);
    }} autoFocus/></label>
    <label>关联到<select value={ownerId} disabled={busy} onChange={event=>setOwnerId(event.target.value)}>
      <option value="">请选择分类、方向或选题</option>
      {ownerId&&!visible.some(({record})=>record.id===ownerId)&&<option value={ownerId}>{paths.get(ownerId)??ownerId}</option>}
      {visible.map(({record})=><option key={record.id} value={record.id}>{paths.get(record.id)??label(record)}</option>)}
    </select></label>
    <p className="muted" role="status">匹配 {candidates.length.toLocaleString()} 个对象</p>
    <Pagination page={page} pages={pages} label="文献关联目标分页" onChange={setOwnerPage} disabled={busy}/>
    {ownerId&&<p className="quiet-note path-hint">关联到 · {paths.get(ownerId)??ownerId}</p>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button disabled={busy} onClick={onClose}>取消</Button>
      <Button variant="primary" icon={Link2} disabled={busy||!ownerId} onClick={()=>void link()}>{busy?"正在保存关联":"关联"}</Button>
    </div>
  </Modal>;
}

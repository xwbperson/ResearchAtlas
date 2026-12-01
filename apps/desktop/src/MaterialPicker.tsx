import { useEffect, useRef, useState } from "react";
import { BookOpen, Link2, Plus } from "lucide-react";
import { errorCode, errorText, field, label, linkReferences, request, words, type BatchResult, type Info, type Item, type List, type SearchHit } from "./api";
import { Button, Empty, Modal } from "./components";
import type { NavigationGuard } from "./NavigationGuard";
import { ResourceForm, resourceType } from "./Materials";
import { candidateReasons, IdentifierFields, identifierSummary, identifierValues,
  type IdentifierRow, type ReferenceCandidate, type ReferenceCandidatePage } from "./ReferenceIdentifiers";

export type MaterialKind = "reference" | "resource" | "attachment";
const materialNames: Record<MaterialKind, string> = {reference: "文献", resource: "科研资源", attachment: "附件"};

function materialDetails(record: Item) {
  if (record.kind === "reference") {
    return [...words(record, "authors"), record.fields.year, field(record, "doi")].filter(Boolean).join(" · ");
  }
  if (record.kind === "resource") return [resourceType(record), field(record, "organization"), field(record, "url")].filter(Boolean).join(" · ");
  return field(record, "original_name");
}

export function MaterialPicker({token, owner, types, folderId, guard, onClose, onSaved}: {
  token: string; owner: Item; types: readonly MaterialKind[]; folderId?: string; guard: NavigationGuard;
  onClose: () => void; onSaved: () => void;
}) {
  const [kind, setKind] = useState<MaterialKind>(types[0] ?? "reference");
  const [query, setQuery] = useState("");
  const [pages, setPages] = useState<(string | null)[]>([null]);
  const [results, setResults] = useState<List<Item> | null>(null);
  const [linked, setLinked] = useState<Map<string, boolean> | null>(null);
  const [choice, setChoice] = useState<Item | null>(null);
  const [creating, setCreating] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const [readFailure, setReadFailure] = useState("");
  const [linksFailure, setLinksFailure] = useState("");
  const [attempt, setAttempt] = useState(0);
  const cursor = pages.at(-1) ?? null;

  useEffect(() => {
    let active = true;
    setLinked(null); setLinksFailure("");
    async function readLinks() {
      const ids = new Map<string, boolean>();
      let next: string | null = null;
      do {
        const page: List<Item> = await request(token, "relation list", {
          scope_id: owner.id, include_archived: true, limit: 200, cursor: next,
        });
        for (const link of page.items) {
          if (field(link, "relation_type") === field(link, "to_type") + "_link") {
            ids.set(field(link, "to_id"), Boolean(link.archived_at));
          }
        }
        next = page.next_cursor;
      } while (active && next);
      if (active) setLinked(ids);
    }
    void readLinks().catch(error=>{ if (active) setLinksFailure(errorText(error)); });
    return () => { active = false; };
  }, [token, owner.id, attempt]);

  useEffect(() => {
    let active = true;
    const term = query.trim();
    setResults(null); setReadFailure("");
    const timer = window.setTimeout(() => {
      const requestPage = term
        ? request<List<SearchHit>>(token, "search query", {kind, query: term, limit: 40, cursor})
            .then(page=>({items: page.items.map(hit=>hit.record), next_cursor: page.next_cursor}))
        : request<List<Item>>(token, kind + " list", {limit: 40, cursor});
      void requestPage.then(page=>{ if (active) setResults(page); })
        .catch(error=>{ if (active) setReadFailure(errorText(error)); });
    }, term ? 160 : 0);
    return () => { active = false; window.clearTimeout(timer); };
  }, [token, kind, query, cursor, attempt]);

  function changePage(next: (string | null)[]) {
    setChoice(null); setFailure(""); setResults(null); setPages(next);
  }

  async function link() {
    if (!choice || !linked || linked.has(choice.id) || busy) return;
    setBusy(true); setFailure("");
    try {
      if (!await guard.check()) return;
      if (kind === "reference") {
        const result=await linkReferences(token,owner.id,[choice.id]);
        if (result.archived_references.length || result.archived_links.length || result.unavailable.length) {
          setAttempt(count=>count+1);setChoice(null);
          setFailure(result.archived_references.length ? "文献已归档，请先取消归档。"
            : result.archived_links.length ? "此处的文献关联已归档，请先取消归档。" : "所选文献已不可用。");
          return;
        }
      } else await request(token, kind+" link", {
        owner_id: owner.id, id: choice.id,
        ...(kind === "attachment" && folderId ? {fields: {folder_id: folderId}} : {}),
      });
      onSaved(); onClose();
    } catch (error) {
      setFailure(errorText(error));
    } finally { setBusy(false); }
  }

  if (creating && kind === "reference") return <ReferenceForm token={token} owner={owner}
    guard={guard} onClose={()=>setCreating(false)} onCreated={()=>{onSaved();onClose();}}/>;
  if (creating && kind === "resource") return <ResourceForm token={token} owner={owner} guard={guard}
    onClose={()=>setCreating(false)} onChanged={()=>{onSaved();onClose();}}/>;

  return <Modal title={"关联资料到「"+label(owner)+"」"} wide onClose={()=>{if (!busy) onClose();}}>
    {types.length > 1 && <div className="segmented" role="group" aria-label="资料类型">
      {types.map(type=><button type="button" key={type} aria-pressed={kind===type} disabled={busy}
        onClick={()=>{if (kind!==type) {setKind(type);setQuery("");changePage([null]);}}}>{materialNames[type]}</button>)}
    </div>}
    <label>搜索{materialNames[kind]}<input type="search" value={query} autoFocus disabled={busy}
      placeholder={kind==="reference"?"题名、作者、年份或 DOI":"名称或关键词"}
      onChange={event=>{if(query!==event.target.value){setQuery(event.target.value);changePage([null]);}}}/></label>
    {(readFailure || linksFailure) && <div className="inline-alert" role="alert">
      <p>{readFailure || linksFailure}</p><Button disabled={busy} onClick={()=>{
        setChoice(null);setFailure("");setAttempt(count=>count+1);
      }}>重新读取</Button>
    </div>}
    {!results && !readFailure && <p role="status" className="muted">正在读取{materialNames[kind]}</p>}
    {!!results?.items.length && !linked && !linksFailure && <p role="status" className="muted">正在核对已有的关联</p>}
    {!!results?.items.length && <fieldset className="material-picker-results" disabled={busy || !linked}>
      <legend>选择一项</legend>
      {results.items.map(record=>{
        const exists = linked?.has(record.id);
        const details = materialDetails(record);
        return <label className="material-picker-option" key={record.id}>
          <input type="radio" name="material-link-target" checked={choice?.id===record.id} disabled={exists}
            onChange={()=>{setChoice(record);setFailure("");}}/>
          <span><strong>{label(record)}</strong>{details&&<small>{details}</small>}</span>
          {exists&&<small>{linked?.get(record.id)?"关联已归档":"已关联"}</small>}
        </label>;
      })}
    </fieldset>}
    {results?.items.length===0 && <Empty icon={BookOpen} title={query.trim()?"未找到匹配资料":"库中暂无此类资料"}/>}
    {results && (pages.length > 1 || results.next_cursor) && <div className="evaluation-controls">
      <Button disabled={busy || pages.length===1} onClick={()=>changePage(pages.slice(0,-1))}>上一页</Button>
      <span className="muted">第 {pages.length} 页</span>
      <Button disabled={busy || !results.next_cursor} onClick={()=>changePage([...pages,results.next_cursor])}>下一页</Button>
    </div>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions">
      {kind!=="attachment" && <Button icon={Plus} disabled={busy} onClick={()=>setCreating(true)}>新建{materialNames[kind]}并关联</Button>}
      <Button disabled={busy} onClick={onClose}>取消</Button>
      <Button variant="primary" icon={Link2} disabled={busy || !linked || !choice || linked.has(choice.id)}
        onClick={()=>void link()}>{busy?"正在关联":"关联所选"}</Button>
    </div>
  </Modal>;
}

type ReferenceReview={fields:Record<string,unknown>;items:ReferenceCandidate[];next:string|null;revision:number};

export function ReferenceForm({token,owner,guard,onClose,onCreated}: {
  token: string; owner?: Item; guard?: NavigationGuard;
  onClose: () => void; onCreated: (record: Item) => void;
}) {
  const [title, setTitle] = useState("");
  const [doi, setDoi] = useState("");
  const [type, setType] = useState("article");
  const [authors,setAuthors]=useState("");
  const [year,setYear]=useState("");
  const [venue,setVenue]=useState("");
  const [publisher,setPublisher]=useState("");
  const [url,setUrl]=useState("");
  const [identifiers,setIdentifiers]=useState<IdentifierRow[]>([]);
  const [review,setReview]=useState<ReferenceReview|null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const submitting=useRef(false);

  function invalidate() {setReview(null);setFailure("");}
  function inputFields():Record<string,unknown> {
    const number=year.trim()?Number(year):null;
    if(number!==null&&(!Number.isInteger(number)||number<1||number>9999)) throw new Error("发表年份应为 1 到 9999 的整数。");
    return {title:title.trim(),type,doi:doi.trim()||null,authors:authors.split(/\r?\n/).map(value=>value.trim()).filter(Boolean),
      year:number,venue:venue.trim()||null,publisher:publisher.trim()||null,url:url.trim()||null,
      identifiers:identifierValues(identifiers)};
  }
  async function apply(operations:Record<string,unknown>[],revision:number):Promise<BatchResult> {
    const operation=crypto.randomUUID();
    try {
      return await request<BatchResult>(token,"batch apply",{operation_id:operation,expect_workspace_revision:revision,operations});
    } catch(error) {
      const committed=await request<BatchResult|null>(token,"batch status",{operation_id:operation}).catch(()=>null);
      if(!committed)throw error;
      return committed;
    }
  }
  function fail(error:unknown) {
    if(errorCode(error)==="PLAN_STALE") {setReview(null);setFailure("工作区已变化，请重新核对候选文献。");}
    else setFailure(errorText(error));
  }
  async function create(fields:Record<string,unknown>,revision:number) {
    const id=crypto.randomUUID();
    const operations:Record<string,unknown>[]=[{action:"create",kind:"reference",id,fields}];
    if(owner)operations.push({action:"create",kind:"relation",fields:{
      relation_type:"reference_link",from_id:owner.id,from_type:owner.kind,to_id:id,to_type:"reference",
    }});
    const result=await apply(operations,revision);
    const created=result.data.results.find(record=>record.id===id);
    if(!created)throw new Error("创建结果缺少文献");
    onCreated(created);
  }
  async function begin() {
    if(submitting.current||review||!title.trim())return;
    submitting.current=true;setBusy(true);setFailure("");
    try {
      const fields=inputFields();
      if (guard && !await guard.check()) return;
      const page=await request<ReferenceCandidatePage>(token,"reference candidates",{fields,owner_id:owner?.id??null,limit:20});
      if(page.items.length)setReview({fields,items:page.items,next:page.next_cursor,revision:page.workspace_revision});
      else await create(fields,page.workspace_revision);
    } catch(error) {fail(error);}
    finally {submitting.current=false;setBusy(false);}
  }
  async function more() {
    if(submitting.current||!review?.next)return;
    submitting.current=true;setBusy(true);setFailure("");
    try {
      const page=await request<ReferenceCandidatePage>(token,"reference candidates",{
        fields:review.fields,owner_id:owner?.id??null,cursor:review.next,limit:20,
      });
      if(page.workspace_revision!==review.revision){setReview(null);throw new Error("工作区已变化，请重新核对候选文献。");}
      setReview({...review,items:[...review.items,...page.items],next:page.next_cursor});
    } catch(error) {fail(error);}
    finally {submitting.current=false;setBusy(false);}
  }
  async function choose(candidate?:ReferenceCandidate) {
    if(submitting.current||!review)return;
    submitting.current=true;setBusy(true);setFailure("");
    try {
      if(!candidate) {await create(review.fields,review.revision);return;}
      const operations:Record<string,unknown>[]=[];
      if(candidate.record.archived_at)operations.push({action:"archive",id:candidate.record.id,expect_revision:candidate.record.revision,archived:false});
      if(candidate.link?.archived_at)operations.push({action:"archive",id:candidate.link.id,expect_revision:candidate.link.revision,archived:false});
      else if(owner&&!candidate.link)operations.push({action:"create",kind:"relation",fields:{
        relation_type:"reference_link",from_id:owner.id,from_type:owner.kind,to_id:candidate.record.id,to_type:"reference",
      }});
      if(operations.length)await apply(operations,review.revision);
      else {
        const info=await request<Info>(token,"workspace info");
        if(info.workspace_revision!==review.revision){setReview(null);throw new Error("工作区已变化，请重新核对候选文献。");}
      }
      const current=await request<Item>(token,"record get",{id:candidate.record.id});
      if(current.deleted_at)throw new Error("所选文献已移入回收站，请重新核对。");
      onCreated(current);
    } catch(error) {fail(error);}
    finally {submitting.current=false;setBusy(false);}
  }

  return <Modal title={owner?"新建关联文献":"新建参考文献"} wide onClose={()=>{if(!busy)onClose();}}>
    <form onSubmit={event=>{event.preventDefault();void begin();}}>
      {owner&&<p className="muted">关联到 {label(owner)}</p>}
      <label>标题<input required autoFocus value={title} disabled={busy} onChange={event=>{setTitle(event.target.value);invalidate();}}/></label>
      <label>类型<select value={type} disabled={busy} onChange={event=>{setType(event.target.value);invalidate();}}>
        <option value="article">期刊论文</option><option value="conference">会议论文</option>
        <option value="preprint">预印本</option><option value="book">书籍</option>
        <option value="standard">标准</option><option value="thesis">学位论文</option>
        <option value="report">报告</option><option value="other">其他</option>
      </select></label>
      <label>作者（每行一位）<textarea rows={2} value={authors} disabled={busy} onChange={event=>{setAuthors(event.target.value);invalidate();}}/></label>
      <div className="form-columns">
        <label>发表年份<input type="number" min={1} max={9999} step={1} value={year} disabled={busy} onChange={event=>{setYear(event.target.value);invalidate();}}/></label>
        <label>DOI（选填）<input value={doi} disabled={busy} onChange={event=>{setDoi(event.target.value);invalidate();}}/></label>
      </div>
      <details><summary>其他标识与出处</summary>
        <label>原始网页链接<input type="url" value={url} disabled={busy} placeholder="https://…" onChange={event=>{setUrl(event.target.value);invalidate();}}/></label>
        <div className="form-columns"><label>刊物或会议<input value={venue} disabled={busy} onChange={event=>{setVenue(event.target.value);invalidate();}}/></label>
          <label>出版机构<input value={publisher} disabled={busy} onChange={event=>{setPublisher(event.target.value);invalidate();}}/></label></div>
        <IdentifierFields rows={identifiers} disabled={busy} onChange={rows=>{setIdentifiers(rows);invalidate();}}/>
      </details>
      {review&&<section className="output-result" aria-label="可能重复的文献">
        <h3>发现可能重复的文献</h3><p className="muted">请选择复用已有文献或另建条目。复用会保留现有书目和阅读笔记。</p>
        <div className="reference-candidates">{review.items.map(candidate=><div className="record-row static reference-candidate" key={candidate.record.id}>
          <span><strong>{label(candidate.record)}</strong><small>{[words(candidate.record,"authors").join("、"),candidate.record.fields.year,
            field(candidate.record,"venue"),field(candidate.record,"publisher"),field(candidate.record,"doi"),identifierSummary(candidate.record.fields.identifiers),
            ...candidate.reasons.map(reason=>candidateReasons[reason]??reason)].filter(Boolean).join(" · ")}</small>
            {field(candidate.record,"url")&&<small>{field(candidate.record,"url")}</small>}
            <small>记录 ID · {candidate.record.id}</small>
            {(candidate.record.archived_at||candidate.link?.archived_at)&&<small>已归档，复用时会恢复</small>}</span>
          <Button disabled={busy} onClick={()=>void choose(candidate)}>{candidate.record.archived_at||candidate.link?.archived_at?"恢复并复用":candidate.link?"已关联 · 选用":"复用"}</Button>
        </div>)}</div>
        {review.next&&<Button disabled={busy} onClick={()=>void more()}>加载更多候选</Button>}
        <Button disabled={busy} onClick={()=>void choose()}>另建文献条目</Button>
      </section>}
      {failure&&<p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button disabled={busy} onClick={onClose}>取消</Button>
        <Button type="submit" variant="primary" disabled={busy || !title.trim() || !!review}>{owner?"创建并关联":"创建"}</Button></div>
    </form>
  </Modal>;
}

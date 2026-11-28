import { useEffect, useState } from "react";
import { BookOpen, Link2, Plus } from "lucide-react";
import { errorText, field, label, request, words, type BatchResult, type Item, type List, type SearchHit } from "./api";
import { Button, Empty, Modal } from "./components";
import type { NavigationGuard } from "./Editor";
import { ResourceForm, resourceType } from "./Materials";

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
  const [linked, setLinked] = useState<Set<string> | null>(null);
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
      const ids = new Set<string>();
      let next: string | null = null;
      do {
        const page: List<Item> = await request(token, "relation list", {
          scope_id: owner.id, include_archived: true, limit: 200, cursor: next,
        });
        for (const link of page.items) {
          if (field(link, "relation_type") === field(link, "to_type") + "_link") ids.add(field(link, "to_id"));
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
      if (guard.current && !await guard.current()) return;
      await request(token, kind+" link", {
        owner_id: owner.id, id: choice.id,
        ...(kind === "attachment" && folderId ? {fields: {folder_id: folderId}} : {}),
      });
      onSaved(); onClose();
    } catch (error) {
      setFailure(errorText(error));
    } finally { setBusy(false); }
  }

  if (creating && kind === "reference") return <ReferenceForm token={token} owner={owner} linked={linked}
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
          {exists&&<small>已关联</small>}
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

export function ReferenceForm({token,owner,linked,guard,onClose,onCreated}: {
  token: string; owner?: Item; linked?: Set<string> | null; guard?: NavigationGuard;
  onClose: () => void; onCreated: (record: Item) => void;
}) {
  const [title, setTitle] = useState("");
  const [doi, setDoi] = useState("");
  const [type, setType] = useState("article");
  const [duplicate, setDuplicate] = useState<Item | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");

  async function save(reuse?: Item) {
    if (busy || (!reuse && !title.trim())) return;
    setBusy(true); setFailure("");
    try {
      if (guard?.current && !await guard.current()) return;
      if (reuse) {
        if (owner && !linked?.has(reuse.id)) await request(token, "reference link", {owner_id: owner.id, id: reuse.id});
        onCreated(reuse);
        return;
      }
      const fields = {title: title.trim(), doi: doi.trim() || null, type};
      const existing = fields.doi ? await request<Item | null>(token, "reference duplicate", {fields}) : null;
      if (existing) { setDuplicate(existing); return; }
      const id = crypto.randomUUID();
      const result = owner
        ? await request<BatchResult>(token, "batch apply", {operations: [
            {action: "create", kind: "reference", id, fields},
            {action: "create", kind: "relation", fields: {
              relation_type: "reference_link", from_id: owner.id, from_type: owner.kind, to_id: id, to_type: "reference",
            }},
          ]})
        : await request<BatchResult>(token, "reference create", {fields});
      const created = result.data.results.find(record=>record.kind==="reference");
      if (!created) throw new Error("创建结果缺少文献");
      onCreated(created);
    } catch (error) { setFailure(errorText(error)); }
    finally { setBusy(false); }
  }

  return <Modal title={owner?"新建关联文献":"新建参考文献"} onClose={()=>{if(!busy)onClose();}}>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      {owner&&<p className="muted">关联到 {label(owner)}</p>}
      <label>标题<input required autoFocus value={title} disabled={busy} onChange={event=>setTitle(event.target.value)}/></label>
      <label>类型<select value={type} disabled={busy} onChange={event=>setType(event.target.value)}>
        <option value="article">期刊论文</option><option value="conference">会议论文</option>
        <option value="preprint">预印本</option><option value="book">书籍</option>
        <option value="standard">标准</option><option value="thesis">学位论文</option>
        <option value="report">报告</option><option value="other">其他</option>
      </select></label>
      <label>DOI<input value={doi} disabled={busy} onChange={event=>{setDuplicate(null);setDoi(event.target.value);}}/></label>
      {duplicate&&<div className="output-result"><p>工作区已有同 DOI 文献。</p>
        <Button disabled={busy} onClick={()=>void save(duplicate)}>{linked?.has(duplicate.id)?"已关联 · ":"复用 "}{label(duplicate)}</Button>
      </div>}
      {failure&&<p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button disabled={busy} onClick={onClose}>取消</Button>
        <Button type="submit" variant="primary" disabled={busy || !title.trim() || !!duplicate}>{owner?"创建并关联":"创建"}</Button></div>
    </form>
  </Modal>;
}

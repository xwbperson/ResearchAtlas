import { useCallback, useDeferredValue, useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { listen } from "@tauri-apps/api/event";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import rehypeHighlight from "rehype-highlight";
import rehypeKatex from "rehype-katex";
import { Clipboard, Columns2, FileDown, FilePenLine, FileText, FileUp, History, Save, Search, Settings2, Undo2 } from "lucide-react";
import { chooseMarkdown, errorCode, errorText, exportResearch, field, label, openResearchLink, request, saveRescue, type BatchResult, type Draft, type Item, type Markdown } from "./api";
import { Button, Empty, Modal, Status } from "./components";
import { AssetImage, AttachmentPreview, ReferenceView } from "./Materials";
import { useInterfacePreferences, type EditorMode } from "./InterfacePreferences";
import { MarkdownFindReplace } from "./MarkdownFindReplace";
import { RecordHistory } from "./RecordManagement";
import { EDITOR_STATUS, type EditorStatus, type NavigationGuard } from "./NavigationGuard";
import "katex/dist/katex.min.css";

const LOGICAL_URL=/^(attachment|ref):([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/i;

function sameDraft(left: Draft | null, right: Draft | null) {
  return left === right || Boolean(left && right && left.id === right.id && left.body === right.body &&
    left.base_revision === right.base_revision && left.base_hash === right.base_hash && left.saved_at === right.saved_at);
}

async function retryOnWorkspaceLock<T>(write: () => Promise<T>): Promise<T> {
  for (const delay of [80, 160, 320, 500, 500]) {
    try {
      return await write();
    } catch (error) {
      if (errorCode(error) !== "WORKSPACE_LOCKED") throw error;
      await new Promise(resolve => window.setTimeout(resolve, delay));
    }
  }
  return write();
}

type DraftBaseline = { revision: number; hash: string | null; body: string | null };
type BodyConflict = { disk: Markdown; baseline: DraftBaseline };

function draftBaseline(markdown: Markdown, draft?: Draft): DraftBaseline {
  const hash = draft ? draft.base_hash : markdown.record.body_hash;
  return {
    revision: draft?.base_revision ?? markdown.record.revision,
    hash,
    body: hash && hash === markdown.actual_hash ? markdown.body : null,
  };
}

interface CitationConnection {link:Item;path:string[]}

interface BodySaveRequest {
  id:string;
  body:string;
  expect_revision:number;
  expect_body_hash:string|null;
  operation_id:string;
}

export function MarkdownView({ text, token, guard, citationOwnerId, onChanged }: {
  text:string; token:string; guard?:NavigationGuard; citationOwnerId?:string; onChanged:()=>void;
}) {
  const id = useId();
  const content = useRef<HTMLDivElement>(null);
  const [headings, setHeadings] = useState<Array<{id: string; anchor: string; title: string; level: number}>>([]);
  const [preview,setPreview]=useState<{record:Item;connection?:CitationConnection}|null>(null);
  const openRequest=useRef(0);
  const [failure,setFailure]=useState("");
  const [attachmentRefresh,setAttachmentRefresh]=useState(0);
  useEffect(() => {
    const counts = new Map<string, number>();
    const outline = Array.from(content.current?.querySelectorAll("h1,h2,h3,h4,h5,h6") ?? []).map((heading, index) => {
      const title = heading.textContent?.trim() ?? "";
      const slug = title.normalize("NFKC").toLowerCase().replace(/[^\p{L}\p{N}_-]+/gu, "-").replace(/^-+|-+$/g, "") || "section";
      const seen = counts.get(slug) ?? 0;
      counts.set(slug, seen + 1);
      const anchor = seen ? `${slug}-${seen}` : slug;
      const headingId = `${id}-markdown-${index}`;
      heading.id = headingId;
      return {id: headingId, anchor, title, level: Number(heading.tagName.slice(1))};
    });
    setHeadings(outline);
  }, [id, text]);
  function scrollToHeading(href: string) {
    const value = href.slice(1);
    let destination = value;
    try { destination = decodeURIComponent(value); } catch { /* Keep the literal anchor. */ }
    const heading = headings.find(item => item.anchor === destination || item.id === destination);
    if (heading) document.getElementById(heading.id)?.scrollIntoView({block: "start"});
  }
  async function open(href:string) {
    const current=++openRequest.current;
    setFailure("");
    try{
      const match=LOGICAL_URL.exec(href);
      if(match?.[2]){
        const expected=match[1]?.toLowerCase()==="ref"?"reference":"attachment";
        const record=await request<Item>(token,"record get",{id:match[2]});
        if(record.kind!==expected||record.deleted_at)throw new Error("引用的工作区对象不可访问");
        const connection=expected==="reference"&&citationOwnerId
          ? (await request<{items:CitationConnection[]}>(token,"reference connections",{
            id:record.id,owner_id:citationOwnerId,limit:1,
          })).items[0] : undefined;
        if(current===openRequest.current)setPreview({record,connection});
      }else await openResearchLink(href);
    }catch(error){if(current===openRequest.current)setFailure(errorText(error));}
  }
  return <article className="prose">
    {headings.length > 0 && <details className="markdown-outline"><summary>正文目录</summary>
      <ul>{headings.map(heading => <li key={heading.id} style={{paddingInlineStart: (heading.level - 1) * 12}}>
        <a href={`#${heading.id}`} onClick={event => {event.preventDefault();scrollToHeading(`#${heading.id}`);}}>{heading.title || "章节"}</a>
      </li>)}</ul></details>}
    <div ref={content}>
    {text.trim() ? <ReactMarkdown skipHtml remarkPlugins={[remarkGfm, remarkMath]}
      rehypePlugins={[[rehypeKatex, { trust: false, strict: "warn" }], rehypeHighlight]}
      urlTransform={(url, key) => (
        key === "src" && /^data:image\/(?:png|jpeg|gif|webp);base64,[A-Za-z0-9+/]+=*$/.test(url)
          ? url
          : LOGICAL_URL.test(url) || (key === "href" && (url.startsWith("#")||/^https?:\/\//i.test(url))) ? url : ""
      )}
      components={{
        img: ({ node: _node, ...props }) => {
          const target=props.src?LOGICAL_URL.exec(props.src):null;
          if(target?.[1]?.toLowerCase()==="attachment"&&target[2])return <AssetImage key={target[2]+":"+attachmentRefresh} token={token} id={target[2]} alt={props.alt??""}/>;
          return props.src?.startsWith("data:image/")?<img {...props} alt={props.alt??""} loading="lazy"/>:
            <span className="unloaded-image">{props.alt||"未加载的图片"}</span>;
        },
        a: ({ node: _node, href, children }) => href
          ? <a href={href} onClick={event=>{event.preventDefault();if(href.startsWith("#"))scrollToHeading(href);else void open(href);}}>{children}</a>
          : <span className="muted">{children}</span>,
      }}>{text}</ReactMarkdown> : <p className="muted">这个板块还没有正文。</p>}
    </div>
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    {preview?.record.kind==="attachment"&&<AttachmentPreview token={token} item={preview.record} onClose={()=>setPreview(null)}
      onChanged={()=>{setAttachmentRefresh(value=>value+1);onChanged();}}/>}
    {preview?.record.kind==="reference"&&<ReferenceView key={preview.record.id} token={token} item={preview.record}
      link={preview.connection?.link} ownerPath={preview.connection?.path} guard={guard}
      onClose={()=>setPreview(null)} onChanged={onChanged}/>}
  </article>;
}

export function Editor({ token, item, guard, onSaved, onDeleted }: {
  token: string;
  item: Item;
  guard: NavigationGuard;
  onSaved: () => void;
  onDeleted?: (item: Item) => void;
}) {
  const {preferences} = useInterfacePreferences();
  const [loaded, setLoaded] = useState<Markdown | null>(null);
  const [text, setText] = useState("");
  const [mode, setMode] = useState<EditorMode>(preferences.editorMode);
  const [note, setNote] = useState("");
  const [failure, setFailure] = useState("");
  const [rescueFailure, setRescueFailure] = useState("");
  const [draftStored, setDraftStored] = useState(false);
  const [saved, setSaved] = useState(false);
  const [conflict, setConflict] = useState<BodyConflict | null>(null);
  const [historyBaseline, setHistoryBaseline] = useState<{ hash: string; body: string | null; error?: string } | null>(null);
  const [pendingResolution, setPendingResolution] = useState<DraftBaseline | null>(null);
  const [saving, setSaving] = useState(false);
  const [discarding, setDiscarding] = useState(false);
  const [properties, setProperties] = useState(false);
  const [history, setHistory] = useState(false);
  const [diskBody, setDiskBody] = useState<{path:string;sha256:string;revision:number;body:string}|null>(null);
  const [fileBusy, setFileBusy] = useState(false);
  const fileBusyRef = useRef(false);
  const [findOpen, setFindOpen] = useState(false);
  const active = useRef(true);
  const latestText = useRef("");
  const rescuedText = useRef<string | null>(null);
  const rescueAttempt = useRef(0);
  const savedPromise = useRef<Promise<boolean> | null>(null);
  const pendingSave = useRef<BodySaveRequest | null>(null);
  const knownDraft = useRef<Draft | null>(null);
  const draftWrite = useRef<Promise<boolean> | null>(null);
  const discardingRef = useRef(false);
  const generation = useRef(0);
  const editorRoot = useRef<HTMLElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const searchField = useRef<HTMLInputElement>(null);
  const shown = useDeferredValue(text);
  const group = item.kind === "resource" || item.kind === "prompt" ? item.kind : "section";
  const id = item.id;
  const dirty = loaded !== null && (conflict !== null || pendingResolution !== null || text !== (loaded.body ?? ""));
  const bodyAvailable = loaded?.state === "available" || loaded?.state === "unregistered";
  const canEdit = (bodyAvailable || conflict !== null) && item.source !== "builtin" &&
    !(conflict?.disk.record ?? loaded?.record)?.deleted_at;
  const currentMode = canEdit ? mode : "read";
  const statusId = useId();
  let status: EditorStatus | null = null;
  if (discarding) status = "discarding";
  else if (saving) status = "saving";
  else if (conflict) status = "conflict";
  else if (dirty && draftStored) status = "draft";
  else if (dirty && rescuedText.current === text) status = "rescued";
  else if (dirty) status = failure ? "memory" : "dirty";
  else if (failure) status = "failed";
  else if (!loaded) status = "loading";
  else if (loaded.state === "external_edit") status = "syncPending";
  else if (!bodyAvailable) status = "unavailable";
  else if (saved) status = "saved";

  useLayoutEffect(() => { guard.setEditorStatus(statusId, status); }, [guard, statusId, status]);
  useLayoutEffect(() => () => guard.setEditorStatus(statusId, null), [guard, statusId]);

  const setDraftText = useCallback((value: string) => {
    if (value !== latestText.current) {
      rescuedText.current = null;
      rescueAttempt.current += 1;
      setRescueFailure("");
    }
    latestText.current = value;
    setText(value);
  }, []);

  const storeDraft = useCallback((draft: Draft) => {
    const previous = draftWrite.current;
    const writing = (async () => {
      await previous;
      let stored = false;
      let note = "仅在内存，尚未持久化";
      try {
        const payload = { ...draft, expected_draft: knownDraft.current };
        knownDraft.current = await retryOnWorkspaceLock(() => request<Draft>(token, "section draft-save", payload));
        stored = latestText.current === draft.body;
        if (stored) note = "草稿已保存在工作区";
      } catch (error) {
        if (errorCode(error) === "DRAFT_CONFLICT") {
          note = "工作区已有另一份草稿。当前文字仅在内存，可复制全文或另存草稿。";
        }
      }
      if (active.current && !discardingRef.current) {
        setDraftStored(stored);
        setNote(note);
      }
      return stored;
    })();
    draftWrite.current = writing;
    void writing.then(() => {
      if (draftWrite.current === writing) draftWrite.current = null;
    });
    return writing;
  }, [token]);

  const load = useCallback(async () => {
    const run = ++generation.current;
    rescueAttempt.current += 1;
    setRescueFailure("");
    setFailure("");
    setNote("");
    const data = await request<Markdown>(token, group + " get", { id, check_unregistered:true });
    const draft = await request<Draft | null>(token, "section draft-load", { id });
    if (run !== generation.current || !active.current) return;
    knownDraft.current = draft;
    pendingSave.current = null;
    setLoaded(data);
    setSaved(false);
    setPendingResolution(null);
    setConflict(null);
    setHistoryBaseline(null);
    setDraftText(draft?.body ?? data.body ?? "");
    setDraftStored(Boolean(draft));
    if (draft) {
      const diskChanged = draft.base_hash !== data.record.body_hash || Boolean(data.unregistered_file) ||
        (data.state !== "available" && data.state !== "unregistered");
      if (draft.body !== data.body || diskChanged) {
        setMode("edit");
        setNote("已从工作区恢复草稿");
      }
      if (diskChanged) {
        setConflict({disk:data, baseline:draftBaseline(data, draft)});
        setFailure("草稿保存后，磁盘正文已有变化。");
      }
    }
  }, [group, id, setDraftText, token]);

  useEffect(() => {
    active.current = true;
    void load().catch(error => { if (active.current) setFailure(errorText(error)); });
    return () => { active.current = false; ++generation.current; };
  }, [load]);

  const baseline = conflict?.baseline;
  useEffect(() => {
    if (!baseline?.hash || baseline.body !== null) return;
    const hash = baseline.hash;
    let current = true;
    setHistoryBaseline(null);
    void request<string|null>(token, "history body-by-hash", {record_id:id, body_hash:hash}).then(body => {
      if (current) setHistoryBaseline({hash,body});
    }).catch(error => {
      if (current) setHistoryBaseline({hash,body:null,error:errorText(error)});
    });
    return () => { current = false; };
  }, [baseline, id, token]);

  const save = useCallback((explicit = false): Promise<boolean> => {
    if (discardingRef.current) return Promise.resolve(false);
    if (!loaded || !canEdit) return Promise.resolve(!dirty);
    if (savedPromise.current) return savedPromise.current;
    if (!dirty) return Promise.resolve(true);
    if (conflict) {
      if (explicit) setFailure("请先查看磁盘正文，再决定如何合并。");
      if (draftStored) return Promise.resolve(false);
      return storeDraft({id, body:latestText.current, base_revision:conflict.baseline.revision,
        base_hash:conflict.baseline.hash}).then(() => false);
    }
    const body = latestText.current;
    const previous = pendingSave.current;
    const attempt = previous?.id === id && previous.body === body &&
      previous.expect_revision === loaded.record.revision && previous.expect_body_hash === loaded.record.body_hash
      ? previous : {id,body,expect_revision:loaded.record.revision,expect_body_hash:loaded.record.body_hash,
        operation_id:crypto.randomUUID()};
    pendingSave.current = attempt;
    setSaving(true);
    const run = (async () => {
      try {
        await draftWrite.current;
        const savedDraft = knownDraft.current;
        const result = await retryOnWorkspaceLock(() => request<BatchResult>(token, group + " set-content", {...attempt})).catch(async error=>{
          const receipt=await request<BatchResult|null>(token,"batch status",{
            operation_id:attempt.operation_id,
          }).catch(()=>null);
          if(!receipt)throw error;
          return receipt;
        });
        const saved = result.data.results.find(record=>record.id===id);
        if (!saved) throw new Error("保存结果缺少对象");
        pendingSave.current = null;
        if (active.current) {
          setLoaded({ record: saved, actual_hash: saved.body_hash, body, state: "available" });
          setSaved(true);
          setPendingResolution(null);
          setFailure("");
          setNote("正文已保存");
          setDraftStored(false);
          onSaved();
        }
        if (savedDraft) {
          try {
            const cleared = await request<boolean>(token, "section draft-clear", { id, expected_draft: savedDraft });
            if (cleared && knownDraft.current === savedDraft) knownDraft.current = null;
            if (!cleared && await request<Draft | null>(token, "section draft-load", { id }) && active.current) {
              setNote("正文已保存；另有草稿未自动清除，请重新打开后处理");
            }
          } catch {
            if (active.current) setNote("正文已保存，但旧草稿未能清除，请重新打开后处理");
          }
        }
        return latestText.current === body;
      } catch (error) {
        if (!active.current) return false;
        setFailure(errorText(error));
        const original = pendingResolution ?? draftBaseline(loaded);
        const draftBody = latestText.current;
        await storeDraft({
          id, body: draftBody, base_revision: original.revision, base_hash: original.hash,
        });
        if (["BODY_CONFLICT", "REVISION_CONFLICT"].includes(errorCode(error))) {
          const current = await request<Markdown>(token, group + " get", { id, check_unregistered:true }).catch(() => null);
          if (active.current && current) {
            setConflict({disk:current,baseline:original});
            setPendingResolution(null);
          }
        }
        return false;
      } finally {
        savedPromise.current = null;
        if (active.current) setSaving(false);
      }
    })();
    savedPromise.current = run;
    return run;
  }, [canEdit, conflict, dirty, draftStored, group, id, loaded, onSaved, pendingResolution, storeDraft, token]);

  useEffect(() => {
    if (!preferences.autoSave || !dirty || !canEdit || (conflict ? draftStored : failure || pendingResolution)) return;
    const timer = window.setTimeout(() => { void save(); }, 1500);
    return () => window.clearTimeout(timer);
  }, [canEdit, conflict, dirty, draftStored, failure, pendingResolution, preferences.autoSave, save, text]);

  const checkNavigation = useRef<() => Promise<boolean>>(async () => true);
  const saveShortcut = useRef<() => void>(() => {});
  useLayoutEffect(() => {
    saveShortcut.current = () => { void save(true); };
    checkNavigation.current = async () => {
      if (discardingRef.current || fileBusyRef.current) return false;
      if (savedPromise.current) return savedPromise.current;
      if (!dirty || rescuedText.current === latestText.current) return true;
      const base = conflict?.baseline ?? pendingResolution;
      if (base) {
        await draftWrite.current;
        const body = latestText.current;
        const stored = await request<Draft | null>(token, "section draft-load", {id}).catch(()=>null);
        if (stored?.body === body && stored.base_hash === base.hash && stored.base_revision === base.revision &&
            latestText.current === body) return true;
        const saved = await storeDraft({id,body,base_revision:base.revision,base_hash:base.hash});
        if (saved && latestText.current === body) return true;
        setFailure("未能保留当前草稿。请复制或另存后再离开。");
      } else if (await save(true)) return true;
      input.current?.focus();
      return false;
    };
  }, [conflict, dirty, id, pendingResolution, save, storeDraft, token]);
  useLayoutEffect(() => guard.register({
    container:()=>editorRoot.current,
    save:()=>saveShortcut.current(),
    check:()=>checkNavigation.current(),
  }), [guard]);

  useEffect(() => {
    let subscribed=true;
    let check=0;
    function checkDisk() {
      if (saving || discardingRef.current || !loaded) return;
      const run = ++check;
      void request<Markdown>(token, group + " get", { id, check_unregistered:true }).then(current => {
        if (!subscribed || check!==run || !active.current || savedPromise.current || fileBusyRef.current || discardingRef.current ||
          current.record.revision<loaded.record.revision) return;
        if (conflict) {
          const disk = conflict.disk;
          if (current.record.revision >= disk.record.revision &&
              (current.actual_hash !== disk.actual_hash || current.state !== disk.state ||
                current.record.revision !== disk.record.revision || current.unregistered_file !== disk.unregistered_file)) {
            setConflict({disk:current,baseline:conflict.baseline});
          }
          return;
        }
        if (current.actual_hash===loaded.actual_hash && current.state===loaded.state &&
            current.unregistered_file===loaded.unregistered_file) {
          if (current.record.revision>loaded.record.revision) setLoaded(current);
          return;
        }
        if (pendingResolution || latestText.current !== (loaded.body ?? "")) {
          const original = pendingResolution ?? draftBaseline(loaded);
          const draftBody = latestText.current;
          setConflict({disk:current,baseline:original});
          setPendingResolution(null);
          setFailure("编辑期间检测到磁盘正文变化。");
          void storeDraft({
            id,body:draftBody,base_revision:original.revision,base_hash:original.hash,
          });
          return;
        }
        setLoaded(current);
        setDraftText(current.body ?? "");
        setSaved(false);
        setPendingResolution(null);
        setFailure(""); setConflict(null); setDraftStored(false);
        setNote("已读取磁盘上的新版本");
      }).catch(error => { if (subscribed && active.current && check===run) setFailure(errorText(error)); });
    }
    window.addEventListener("focus", checkDisk);
    let unlisten:(()=>void)|undefined;
    void listen<{token:string;ids:string[]}>("researchatlas-markdown",event=>{
      if(subscribed&&event.payload.token===token&&event.payload.ids.includes(id))checkDisk();
    }).then(stop=>{if(subscribed)unlisten=stop;else stop();}).catch(()=>{});
    const current = conflict?.disk ?? loaded;
    if (current && item.revision>current.record.revision) checkDisk();
    return () => {
      subscribed=false;unlisten?.();
      window.removeEventListener("focus", checkDisk);
    };
  }, [conflict, group, id, item.revision, loaded, pendingResolution, saving, setDraftText, storeDraft, token]);

  async function rescue(copy: boolean) {
    const body = latestText.current;
    const attempt = ++rescueAttempt.current;
    setRescueFailure("");
    const isCurrent = () => active.current && rescueAttempt.current === attempt;
    try {
      if (copy) await navigator.clipboard.writeText(body);
      else if (!await saveRescue(body)) return;
      if (!isCurrent()) return;
      rescuedText.current = body;
      setNote(copy ? "已复制全文" : "已另存草稿全文");
    } catch (error) {
      if (isCurrent()) setRescueFailure(errorText(error));
    }
  }

  async function discardChanges() {
    if (discardingRef.current || savedPromise.current || fileBusyRef.current) return;
    if (!window.confirm("放弃当前草稿并重新读取磁盘正文？")) return;
    const discardedBody = latestText.current;
    discardingRef.current = true;
    setDiscarding(true);
    setFindOpen(false);
    try {
      await draftWrite.current;
      const draft = await request<Draft | null>(token, "section draft-load", { id });
      if (!sameDraft(draft, knownDraft.current)) throw new Error("工作区草稿已被其他操作更改，当前编辑内容已保留，请重新打开后处理。");
      const disk = await request<Markdown>(token, group + " get", { id, check_unregistered:true });
      if (disk.body === null && disk.state !== "unregistered") throw new Error("磁盘正文不可读取，当前草稿已保留。");
      if (draft) {
        const cleared = await request<boolean>(token, "section draft-clear", { id, expected_draft: draft });
        if (!cleared) throw new Error("工作区草稿刚刚发生变化，当前编辑内容已保留，请重新打开后处理。");
        knownDraft.current = null;
      }
      if (active.current) {
        setDraftStored(false);
        setNote("编辑内容仍在内存，可以复制或另存草稿");
      }
      const data = await request<Markdown>(token, group + " get", { id, check_unregistered:true });
      if (data.body === null && data.state !== "unregistered") throw new Error("磁盘正文不可读取，当前编辑内容已保留。");
      const newerDraft = await request<Draft | null>(token, "section draft-load", { id });
      if (newerDraft) throw new Error("工作区出现了新草稿，当前编辑内容已保留，请重新打开后处理。");
      if (!active.current) return;
      if (latestText.current !== discardedBody) throw new Error("编辑内容已改变，新内容已保留。");
      pendingSave.current = null;
      setLoaded(data);
      setDraftText(data.body ?? "");
      setSaved(false);
      setPendingResolution(null);
      setDraftStored(false);
      setConflict(null);
      setFailure("");
      setNote("已放弃草稿并读取磁盘正文");
    } catch (error) {
      if (active.current) setFailure(errorText(error));
    } finally {
      discardingRef.current = false;
      if (active.current) setDiscarding(false);
    }
  }

  async function reviewDiskBody() {
    if (fileBusyRef.current || savedPromise.current || dirty || discardingRef.current) return;
    fileBusyRef.current = true;
    setFileBusy(true);
    setFailure("");
    try {
      const review = await request<NonNullable<typeof diskBody>>(token, group + " review-disk-body", {id});
      if (active.current) setDiskBody(review);
    } catch (error) { if (active.current) setFailure(errorText(error)); }
    finally { fileBusyRef.current = false; if (active.current) setFileBusy(false); }
  }

  async function adoptDiskBody() {
    if (!diskBody || fileBusyRef.current || dirty) return;
    fileBusyRef.current = true;
    setFileBusy(true);
    setFailure("");
    try {
      const {data:{record}} = await request<{data:{record:Item}}>(token, group + " adopt-disk-body", {
        id,expect_revision:diskBody.revision,sha256:diskBody.sha256,
      });
      if (!active.current) return;
      const body = diskBody.body.replace(/^\uFEFF/, "");
      setLoaded({record,body,state:"available",actual_hash:record.body_hash});
      setDraftText(body); setSaved(true); setConflict(null); setDiskBody(null); setNote("已登记磁盘正文");
      onSaved();
    } catch (error) { if (active.current) { setDiskBody(null); setFailure(errorText(error)); } }
    finally { fileBusyRef.current = false; if (active.current) setFileBusy(false); }
  }

  async function importBody() {
    if (fileBusyRef.current) return;
    fileBusyRef.current = true;
    setFileBusy(true);
    try {
      if (dirty && !await save(true)) return;
      const baseline = latestText.current;
      const body = await chooseMarkdown(token);
      if (body === null || !active.current) return;
      if (latestText.current !== baseline) {
        setFailure("选择文件期间编辑内容发生变化，当前内容已保留。请确认后重新导入文件。");
        return;
      }
      setDraftText(body); setDraftStored(false); setMode("edit"); setFailure(""); setNote("正文已读入编辑区");
    } catch (error) { if (active.current) setFailure(errorText(error)); }
    finally { fileBusyRef.current = false; if (active.current) setFileBusy(false); }
  }

  async function exportBody() {
    if (fileBusyRef.current) return;
    fileBusyRef.current = true;
    setFileBusy(true);
    try {
      if (dirty && !await save(true)) return;
      const result = await exportResearch(token, "markdown", {roots: [id], personal: true}, null);
      if (result && active.current) setNote("已导出到 " + result.path);
    } catch (error) { if (active.current) setFailure(errorText(error)); }
    finally { fileBusyRef.current = false; if (active.current) setFileBusy(false); }
  }

  function openFindReplace() {
    if (!canEdit || discardingRef.current) return;
    if (currentMode === "read") setMode("edit");
    setFindOpen(true);
    searchField.current?.focus();
  }

  function closeFindReplace() {
    setFindOpen(false);
    input.current?.focus();
  }

  function findShortcut(event: ReactKeyboardEvent<HTMLElement>) {
    if (event.nativeEvent.isComposing || discardingRef.current) return;
    if (event.key === "Escape" && findOpen) {
      event.preventDefault();
      closeFindReplace();
      return;
    }
    if (!canEdit || (!findOpen && event.target !== input.current) || !(event.ctrlKey || event.metaKey)) return;
    const key = event.key.toLowerCase();
    if (key === "f" || key === "h") {
      event.preventDefault();
      openFindReplace();
    }
  }

  if (!loaded) return <Empty icon={FileText} title={failure || "正在读取正文"}>
    {failure && <Button onClick={() => void load().catch(error => setFailure(errorText(error)))}>重新读取</Button>}
  </Empty>;

  return <section ref={editorRoot} className="editor" onKeyDown={findShortcut}>
    <div className="editor-heading">
      <div>
        <h2>{label(loaded.record)}</h2>
        <div className="editor-meta">修订 {loaded.record.revision} · {VERIFICATION_STATUS[field(loaded.record,"verification_status") as keyof typeof VERIFICATION_STATUS] ?? "待核验"}</div>
      </div>
      <div className="segmented" aria-label="正文视图">
        {([["read", "阅读", FileText], ["edit", "编辑", FilePenLine], ["split", "分栏", Columns2]] as const)
          .map(([value, title, Icon]) => <button type="button" key={value} aria-pressed={currentMode === value} disabled={discarding || (!canEdit && value !== "read")}
            onClick={() => {if (value === "read") setFindOpen(false); setMode(value);}} title={title}><Icon size={15}/>{title}</button>)}
      </div>
    </div>
    {(group !== "prompt" || canEdit) && <div className="editor-tools">
      {group === "section" && <>
        <Button icon={Settings2} disabled={!canEdit || saving || discarding || pendingResolution !== null} onClick={() => { void (async () => {
          if (!dirty || await save(true)) setProperties(true);
        })(); }}>板块属性</Button>
        <Button icon={FileUp} disabled={!canEdit || fileBusy || saving || discarding || pendingResolution !== null} onClick={() => void importBody()}>导入 Markdown</Button>
        <Button icon={FileDown} disabled={!bodyAvailable || fileBusy || saving || discarding || pendingResolution !== null} onClick={() => void exportBody()}>导出板块</Button>
      </>}
      {group !== "prompt" && <Button icon={History} disabled={saving || fileBusy || discarding || pendingResolution !== null} onClick={() => { void (async () => {
        if (!dirty || await save(true)) setHistory(true);
      })(); }}>历史记录</Button>}
      {loaded.unregistered_file && <Button disabled={dirty || fileBusy || saving || discarding} onClick={() => void reviewDiskBody()}>核对磁盘正文</Button>}
      {canEdit && <Button icon={Search} disabled={discarding} aria-expanded={findOpen} onClick={openFindReplace}>查找替换</Button>}
    </div>}
    {failure && <div className="inline-alert" role="alert">
      <div><strong>{failure}</strong>{note && <p>{note}</p>}{rescueFailure && <p>{rescueFailure}</p>}</div>
      {dirty && <div className="inline-actions">
        <Button icon={Clipboard} disabled={discarding} onClick={() => void rescue(true)}>复制全文</Button>
        <Button icon={FileDown} disabled={discarding} onClick={() => void rescue(false)}>另存草稿</Button>
        <Button icon={Undo2} disabled={discarding || saving || fileBusy} onClick={() => void discardChanges()}>放弃草稿</Button>
      </div>}
    </div>}
    {conflict && <section className="version-conflict" aria-label="正文版本比较">
      <p>在编辑区保留或合并草稿。核对磁盘正文后，采用当前磁盘版本作为保存基线。</p>
      <div className="version-conflict-columns">
        <div>
          <h3>草稿原始基线</h3>
          <p className="muted">修订 {conflict.baseline.revision}{conflict.baseline.hash && <> · <code>{conflict.baseline.hash}</code></>}</p>
          {conflict.baseline.hash === null ? <p>当时尚未登记正文。</p> :
            conflict.baseline.body !== null ? <pre>{conflict.baseline.body || "（空正文）"}</pre> :
            historyBaseline?.hash !== conflict.baseline.hash ? <p role="status">正在查找历史正文</p> :
            historyBaseline.body !== null ? <pre>{historyBaseline.body || "（空正文）"}</pre> :
            <p>{historyBaseline.error || "未找到与原始基线散列一致的历史正文。"}</p>}
        </div>
        <div>
          <h3>当前磁盘正文</h3>
          <p className="muted">修订 {conflict.disk.record.revision}{conflict.disk.actual_hash && <> · <code>{conflict.disk.actual_hash}</code></>}</p>
          {conflict.disk.body !== null ? <pre>{conflict.disk.body || "（空正文）"}</pre> :
            <p>{conflict.disk.unregistered_file ? <>预定正文位置已有未登记文件：{conflict.disk.unregistered_file}</> :
              conflict.disk.state === "unregistered" ? "尚未登记正文。" : "当前正文不可读取。"}</p>}
        </div>
      </div>
      <Button disabled={discarding || saving || !canEdit || (conflict.disk.state !== "available" &&
          !(conflict.disk.state === "unregistered" && !conflict.disk.unregistered_file))} onClick={() => {
        pendingSave.current = null;
        setLoaded(conflict.disk); setConflict(null); setFailure(""); setDraftStored(false); setSaved(false);
        setPendingResolution(conflict.baseline);
      }}>采用磁盘基线</Button>
    </section>}
    {pendingResolution && dirty && !conflict && <p className="quiet-note" role="status">已采用磁盘基线，编辑区保留当前草稿。合并完成后点「保存」。</p>}
    {diskBody && <Modal title="登记磁盘正文" wide onClose={() => { if (!fileBusy) setDiskBody(null); }}>
      <p className="path-hint">{diskBody.path}</p>
      <label>当前磁盘正文<textarea className="prompt-preview" readOnly value={diskBody.body}/></label>
      <p className="muted">登记后，此文件将作为当前对象的正式正文。</p>
      <div className="modal-actions">
        <Button onClick={() => setDiskBody(null)} disabled={fileBusy}>取消</Button>
        <Button variant="primary" onClick={() => void adoptDiskBody()} disabled={fileBusy}>登记正文</Button>
      </div>
    </Modal>}
    {!bodyAvailable && <div className="inline-alert">
      {loaded.state === "external_edit" ? "磁盘正文有外部改动，等待工作区同步后可编辑。"
        : loaded.state === "missing" ? "正文文件缺失，需从工作区诊断处理。" : "正文当前无法作为 UTF-8 Markdown 使用。"}
    </div>}
    {findOpen && currentMode !== "read" && <MarkdownFindReplace text={text} editor={input} searchField={searchField} onClose={closeFindReplace}/>}
    <div className={"writing-area view-" + currentMode}>
      {currentMode !== "read" && <textarea ref={input} className="markdown-input" aria-label="Markdown 正文" value={text} disabled={discarding}
        spellCheck={false} wrap={preferences.wrapMarkdown ? "soft" : "off"} onChange={event => {
          setDraftText(event.target.value);
          setDraftStored(false);
          if (!conflict) setFailure("");
        }} />}
      {currentMode !== "edit" && <MarkdownView text={shown} token={token} guard={guard}
        citationOwnerId={item.kind==="section"?item.id:undefined} onChanged={onSaved} />}
    </div>
    <footer className="editor-footer">
      <Status state={status ? EDITOR_STATUS[status].tone : ""}>
        {note && (!status || status === "saved" || status === "draft" || status === "rescued") ? note
          : status ? EDITOR_STATUS[status].text : "已读取正文"}
      </Status>
      <span className="muted">{text.length.toLocaleString()} 字符</span>
      <Button icon={Save} variant="primary" disabled={!dirty || !canEdit || saving || discarding}
        onClick={() => void save(true)}>保存</Button>
    </footer>
    {properties && <SectionProperties token={token} record={loaded.record} onClose={() => setProperties(false)}
      onSaved={record => {
        setProperties(false);
        if (record.deleted_at && onDeleted) { onDeleted(record); return; }
        setLoaded({...loaded, record});
        setNote(record.deleted_at ? "板块已移入回收站" : "板块属性已保存");
        onSaved();
      }}/>}
    {history && <RecordHistory token={token} record={loaded.record} onClose={() => setHistory(false)}
      onChanged={() => { void load().catch(error => setFailure(errorText(error))); onSaved(); }}/>}
  </section>;
}

const CONTENT_STATUS = { empty: "空白", draft: "草稿", organized: "已整理", needs_update: "待更新" };
const VERIFICATION_STATUS = { unverified: "待核验", partially_verified: "部分核验", verified: "已核验" };

function SectionProperties({token, record, onClose, onSaved}: {
  token: string; record: Item; onClose: () => void; onSaved: (record: Item) => void;
}) {
  const [title, setTitle] = useState(label(record));
  const [order, setOrder] = useState(String(record.fields.sort_order ?? 0));
  const [status, setStatus] = useState(field(record, "content_status", "empty"));
  const [verification, setVerification] = useState(field(record, "verification_status", "unverified"));
  const [date, setDate] = useState(field(record, "research_as_of"));
  const [personal, setPersonal] = useState(record.fields.personal === true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function save() {
    setBusy(true); setError("");
    try {
      const result = await request<BatchResult>(token, "section update", { id: record.id, expect_revision: record.revision,
        fields: { title: title.trim(), sort_order: Number(order), content_status: status,
          verification_status: verification, research_as_of: date || null, personal } });
      const changed = result.data.results[0];
      if (!changed) throw new Error("未取得更新后的板块");
      onSaved(changed);
    } catch (failure) { setError(errorText(failure)); }
    finally { setBusy(false); }
  }
  async function moveToTrash() {
    if (busy) return;
    setBusy(true); setError("");
    try {
      const operation = {action: "delete", id: record.id, expect_revision: record.revision};
      const checked = await request<{workspace_revision: number}>(token, "batch preview", {operations: [operation]});
      const result = await request<BatchResult<Item[]>>(token, "batch apply", {expect_workspace_revision: checked.workspace_revision,
        operations: [{...operation, confirmed: true}]});
      const deleted = result.data.results[0]?.find(item => item.id === record.id);
      if (!deleted?.deleted_at) throw new Error("未取得已移除的板块");
      onSaved(deleted);
    } catch (failure) { setError(errorText(failure)); }
    finally { setBusy(false); }
  }
  return <Modal title="板块属性" onClose={() => { if (!busy) onClose(); }}>
    <form onSubmit={event => { event.preventDefault(); void save(); }}>
      <label>名称<input required value={title} onChange={event => setTitle(event.target.value)} autoFocus/></label>
      <label>顺序<input required type="number" step="1" value={order} onChange={event => setOrder(event.target.value)}/></label>
      <label>内容状态<select value={status} onChange={event => setStatus(event.target.value)}>
        {Object.entries(CONTENT_STATUS).map(([value, description]) => <option key={value} value={value}>{description}</option>)}
      </select></label>
      <label>核验状态<select value={verification} onChange={event => setVerification(event.target.value)}>
        {Object.entries(VERIFICATION_STATUS).map(([value, description]) => <option key={value} value={value}>{description}</option>)}
      </select></label>
      <label>调研截止日期<input type="date" value={date} onChange={event => setDate(event.target.value)}/></label>
      <label className="check-field"><input type="checkbox" checked={personal} onChange={event => setPersonal(event.target.checked)}/>个人笔记</label>
      <p className="muted">移入回收站后可在设置中恢复。仍在模板中跟踪的板块会继续计入调研完整度分母。</p>
      {error && <p className="form-error" role="alert">{error}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
        <Button variant="danger" disabled={busy} onClick={() => void moveToTrash()}>移入回收站</Button>
        <Button variant="primary" type="submit" disabled={busy || !title.trim()}>保存属性</Button></div>
    </form>
  </Modal>;
}

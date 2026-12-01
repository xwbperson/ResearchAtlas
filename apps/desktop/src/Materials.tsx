import { lazy, Suspense, useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ArrowUpRight, Download, FileText, FileUp, FolderOpen, History, Link2, Link2Off, Paperclip, Pencil, Plus, Save } from "lucide-react";
import { chooseAttachments, errorText, field, label, openAssociatedAttachment, openResearchLink, previewPdfPage, request, saveAttachment, words, type BatchResult, type Item, type List } from "./api";
import { Button, Empty, Modal, Status } from "./components";
import { NavigationGuard } from "./NavigationGuard";
import { AttachmentFolderSelect, AttachmentLocationDialog, AttachmentRecordForm, AttachmentUsageDialog, AttachmentVersionDialog, useAttachmentDropTarget } from "./AttachmentTools";
import { RecordHistory, type BatchPreview } from "./RecordManagement";

const Editor=lazy(()=>import("./Editor").then(module=>({default:module.Editor})));
const MaterialPicker=lazy(()=>import("./MaterialPicker").then(module=>({default:module.MaterialPicker})));
export const RESOURCE_TYPES=[
  ["dataset","数据集"],["repository","开源仓库"],["software","软件工具"],["course","课程"],
  ["website","网站"],["benchmark","基准"],["lab","研究团队"],["other","其他"],
] as const;
export function resourceType(item:Item){
  return RESOURCE_TYPES.find(([value])=>value===field(item,"type"))?.[1]??"其他";
}
interface Preview {format:"image"|"text"|"pdf"|"pending"|"fault"|"other";data_url?:string;text?:string;size_bytes?:number;system_open?:boolean}

export function AssetImage({token,id,alt}:{token:string;id:string;alt:string}){
  const [source,setSource]=useState<string|null>(null);
  const [failure,setFailure]=useState(false);
  useEffect(()=>{
    let active=true;
    void request<Preview>(token,"attachment preview",{id}).then(asset=>{
      if(active){
        if(asset.format==="image"&&asset.data_url) setSource(asset.data_url); else setFailure(true);
      }
    }).catch(()=>{if(active)setFailure(true);});
    return()=>{active=false;};
  },[id,token]);
  return source?<img src={source} alt={alt} loading="lazy"/>:<span className="unloaded-image">{alt|| (failure?"图片暂不可用":"正在读取图片")}</span>;
}

export function AttachmentPreview({token,item,link,folders,folderOwner,ownerPath,onClose,onChanged}: {
  token:string;item:Item;link?:Item;folders?:Item[];folderOwner?:string;ownerPath?:string[];
  onClose:()=>void;onChanged?:()=>void;
}){
  const [preview,setPreview]=useState<Preview|null>(null);
  const [record,setRecord]=useState(item);
  const [editRecord,setEditRecord]=useState(false);
  const [showLocation,setShowLocation]=useState(false);
  const [showUsage,setShowUsage]=useState(false);
  const [showVersion,setShowVersion]=useState(false);
  const [showHistory,setShowHistory]=useState(false);
  const [name,setName]=useState(link?field(link,"display_name_override"):"");
  const [purpose,setPurpose]=useState(link?field(link,"purpose"):"");
  const [note,setNote]=useState(link?field(link,"note"):"");
  const [folder,setFolder]=useState(link?field(link,"folder_id"):"");
  const [ownerFolders,setOwnerFolders]=useState<Item[]|undefined>();
  const [notice,setNotice]=useState("");
  const [failure,setFailure]=useState("");
  const [unlink,setUnlink]=useState(false);
  const contentHash=field(record,"sha256");
  useEffect(()=>{
    let active=true;
    setPreview(null);
    void request<Preview>(token,"attachment preview",{id:item.id}).then(asset=>{if(active)setPreview(asset);})
      .catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[contentHash,item.id,token]);
  useEffect(()=>{
    if(!folderOwner)return;
    let active=true;
    void request<Item[]>(token,"attachment folders",{owner_id:folderOwner})
      .then(items=>{if(active)setOwnerFolders(items);})
      .catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[folderOwner,token]);
  const folderChoices=folders??ownerFolders;
  async function update(){
    if(!link)return;
    setFailure("");
    try{
      await request(token,"relation update",{id:link.id,expect_revision:link.revision,fields:{
        display_name_override:name.trim()||null,purpose:purpose.trim()||null,note:note.trim()||null,
        ...(folderChoices ? {folder_id:folder||null} : {}),
      }});
      onChanged?.();onClose();
    }catch(error){setFailure(errorText(error));}
  }
  const available=preview&&!["pending","fault"].includes(preview.format);
  const title=name.trim()||label(record);
  const metadata=[
    ["附件通用名称",title===label(record)?"":label(record)],
    ["原始文件名",field(record,"original_name")===title?"":field(record,"original_name")],
    ["说明",field(record,"description")],
    ["来源",field(record,"source_note")],
    ["标签",words(record,"tags").join("、")],
  ].filter(([_,value])=>value);
  return <Modal title={title} wide onClose={onClose}>
    {ownerPath&&<p className="muted">所属对象 · {ownerPath.join(" / ")}</p>}
    {preview?.format==="image"&&preview.data_url&&<img className="attachment-image" alt={label(item)} src={preview.data_url}/>}
    {preview?.format==="text"&&<pre className="attachment-text">{preview.text}</pre>}
    {preview?.format==="pdf"&&<PdfReader key={token+item.id+contentHash} token={token} id={item.id}/>}
    <div className="page-actions attachment-preview-actions">
      {preview?.system_open&&<Button icon={ArrowUpRight} onClick={()=>void openAssociatedAttachment(token,item.id).catch(error=>setFailure(errorText(error)))}>
        {preview.format==="pdf"?"用系统程序打开 PDF":"用系统程序打开副本"}</Button>}
      {available&&<Button icon={FolderOpen} onClick={()=>setShowLocation(true)}>打开存储位置</Button>}
      <Button icon={Pencil} onClick={()=>setEditRecord(true)}>编辑附件资料</Button>
      <Button icon={Paperclip} onClick={()=>setShowUsage(true)}>查看引用</Button>
      {available&&<Button icon={FileUp} onClick={()=>setShowVersion(true)}>导入新版本</Button>}
      <Button icon={History} onClick={()=>setShowHistory(true)}>版本历史</Button>
    </div>
    {preview?.format==="pending"&&<Status state="pending">附件待补齐字节</Status>}
    {preview?.format==="fault"&&<Status state="warning">附件字节故障</Status>}
    {preview?.format==="other"&&!preview.system_open&&<Empty icon={Paperclip} title="可另存至本地查看"/>}
    {metadata.length>0&&<dl className="attachment-metadata">
      {metadata.map(([key,value])=><div key={key}><dt>{key}</dt><dd>{value}</dd></div>)}
    </dl>}
    {link&&<div className="form-columns">
      <label>此处附件名称<input placeholder={label(record)} value={name} onChange={event=>setName(event.target.value)}/></label>
      <label>此处用途<input value={purpose} onChange={event=>setPurpose(event.target.value)}/></label>
      {folderChoices&&<AttachmentFolderSelect folders={folderChoices} value={folder} onChange={setFolder} labelText="此处文件夹"/>}
      <label>此处备注<input value={note} onChange={event=>setNote(event.target.value)}/></label>
    </div>}
    {notice&&<p className="muted" role="status">{notice}</p>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose}>关闭</Button>
      {link&&<>
        <Button icon={Link2Off} onClick={()=>setUnlink(true)}>解除此处关联</Button>
        <Button icon={Save} onClick={()=>void update()}>保存关联属性</Button>
      </>}
      {available&&<Button icon={Download} variant="primary" onClick={()=>void saveAttachment(token,item.id)
        .then(done=>{if(done)setNotice("附件已另存");}).catch(error=>setFailure(errorText(error)))}>另存</Button>}
    </div>
    {unlink&&link&&<UnlinkDialog token={token} link={link} ownerPath={ownerPath}
      onClose={()=>setUnlink(false)} onChanged={()=>{onChanged?.();onClose();}}/>}
    {editRecord&&<AttachmentRecordForm token={token} item={record} onClose={()=>setEditRecord(false)}
      onSaved={saved=>{setRecord(saved);setEditRecord(false);setNotice("附件资料已保存");onChanged?.();}}/>}
    {showLocation&&<AttachmentLocationDialog token={token} id={item.id} onClose={()=>setShowLocation(false)}/>}
    {showUsage&&<AttachmentUsageDialog token={token} item={record} onClose={()=>setShowUsage(false)}
      onDeleted={()=>{onChanged?.();onClose();}}/>}
    {showVersion&&<AttachmentVersionDialog token={token} item={record} onClose={()=>setShowVersion(false)}
      onSaved={saved=>{setRecord(saved);setShowVersion(false);setNotice("附件新版本已保存");onChanged?.();}}/>}
    {showHistory&&<RecordHistory token={token} record={record} onClose={()=>setShowHistory(false)} onChanged={()=>{
      onChanged?.();
      void request<Item>(token,"record get",{id:item.id}).then(current=>{
        if(current.deleted_at){onClose();return;}
        setRecord(current);setNotice("附件已按历史记录恢复");
      }).catch(error=>setFailure(errorText(error)));
    }}/>}
  </Modal>;
}

function PdfReader({token,id}: {token:string; id:string}) {
  const [page,setPage]=useState(1);
  const [pageNumber,setPageNumber]=useState("1");
  const [pageCount,setPageCount]=useState(0);
  const [source,setSource]=useState("");
  const [failure,setFailure]=useState("");
  const [loading,setLoading]=useState(true);
  const [fullWidth,setFullWidth]=useState(false);

  useEffect(()=>{
    let active=true;
    void previewPdfPage(token,id,page).then(result=>{
      if(active){setPageCount(result.page_count);setSource(result.data_url);}
    }).catch(error=>{if(active)setFailure(errorText(error));})
      .finally(()=>{if(active)setLoading(false);});
    return()=>{active=false;};
  },[token,id,page]);

  function goTo(next:number) {
    if(!Number.isInteger(next)||next<1||next>pageCount) return;
    setPageNumber(String(next));
    if(next===page) return;
    setFailure("");setSource("");setLoading(true);setPage(next);
  }
  const validJump=Number.isInteger(Number(pageNumber))&&Number(pageNumber)>=1&&Number(pageNumber)<=pageCount;

  return <section aria-label="PDF 预览">
    {pageCount>0&&<div className="pdf-toolbar">
      <Button disabled={loading||page<=1} onClick={()=>goTo(page-1)}>上一页</Button>
      <label>页码<input aria-label="PDF 页码" type="number" min={1} max={pageCount} step={1} value={pageNumber}
        disabled={loading} onChange={event=>setPageNumber(event.target.value)}
        onKeyDown={event=>{if(event.key==="Enter"){event.preventDefault();goTo(Number(pageNumber));}}}/></label>
      <span className="muted">共 {pageCount} 页</span>
      <Button disabled={loading||!validJump||Number(pageNumber)===page} onClick={()=>goTo(Number(pageNumber))}>跳转</Button>
      <Button disabled={loading||page>=pageCount} onClick={()=>goTo(page+1)}>下一页</Button>
      <Button aria-pressed={fullWidth} onClick={()=>setFullWidth(value=>!value)}>{fullWidth?"适应宽度":"放大阅读"}</Button>
    </div>}
    {loading&&<p role="status" className="muted">正在渲染 PDF 第 {page} 页</p>}
    {source&&<div key={page} className={fullWidth?"pdf-sheet pdf-sheet-full":"pdf-sheet"} tabIndex={0} aria-label={`PDF 第 ${page} 页滚动区域`}>
      <img alt={`PDF 第 ${page} 页，共 ${pageCount} 页`} src={source}/>
    </div>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
  </section>;
}

export function ReferenceView({token,item,link,ownerPath,guard,onClose,onChanged}:{
  token:string;item:Item;link?:Item;ownerPath?:string[];guard?:NavigationGuard;onClose:()=>void;onChanged?:()=>void;
}){
  const [failure,setFailure]=useState("");
  const [unlink,setUnlink]=useState(false);
  const [fileBusy,setFileBusy]=useState(false);
  const [linkNote,setLinkNote]=useState(link?field(link,"note"):"");
  const [editingNote,setEditingNote]=useState(false);
  const close=()=>{if(!fileBusy)onClose();};
  const authors=words(item,"authors").join("、");
  const identifiers=item.fields.identifiers;
  const otherIds=identifiers&&typeof identifiers==="object"&&!Array.isArray(identifiers)
    ? Object.entries(identifiers).flatMap(([key,value])=>typeof value==="string"&&value.trim()?[`${key}: ${value}`]:[]).join(" · ") : "";
  const details=[
    ["作者",authors],["年份",item.fields.year==null?"":String(item.fields.year)],
    ["刊物或会议",field(item,"venue")],["出版机构",field(item,"publisher")],
    ["DOI",field(item,"doi")],["其他标识",otherIds],["类型",field(item,"type")],
  ].filter(([,value])=>value);
  return <Modal title={label(item)} wide onClose={close}>
    {ownerPath&&<p className="muted">所属对象 · {ownerPath.join(" / ")}</p>}
    {details.length>0&&<dl className="metadata-grid">{details.map(([name,value])=><div key={name}><dt>{name}</dt><dd>{value}</dd></div>)}</dl>}
    {field(item,"abstract")&&<p className="quiet-note">{field(item,"abstract")}</p>}
    {field(item,"url")&&<Button icon={ArrowUpRight} onClick={()=>void openResearchLink(field(item,"url")).catch(error=>setFailure(errorText(error)))}>打开来源网页</Button>}
    {link&&<div className="reference-link-note">
      <p>本处文献说明：{linkNote||"未填写"}</p>
      <Button icon={Pencil} disabled={fileBusy} onClick={()=>setEditingNote(true)}>编辑本处说明</Button>
    </div>}
    {link&&<EvidenceRows token={token} ownerLink={link.id} onChanged={onChanged}/>}
    <ReferenceFiles key={item.id} token={token} reference={item} guard={guard} onBusy={setFileBusy} onChanged={onChanged}/>
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={close} disabled={fileBusy}>关闭</Button>
      {link&&<Button icon={Link2Off} disabled={fileBusy} onClick={()=>setUnlink(true)}>解除此处关联</Button>}
    </div>
    {unlink&&link&&<UnlinkDialog token={token} link={link} ownerPath={ownerPath}
      onClose={()=>setUnlink(false)} onChanged={()=>{onChanged?.();onClose();}}/>}
    {editingNote&&link&&<ReferenceLinkNote token={token} link={link} initial={linkNote} onClose={()=>setEditingNote(false)}
      onSaved={value=>{setLinkNote(value);setEditingNote(false);onChanged?.();}}/>}
  </Modal>;
}

function ReferenceLinkNote({token,link,initial,onClose,onSaved}:{
  token:string;link:Item;initial:string;onClose:()=>void;onSaved:(value:string)=>void;
}) {
  const [value,setValue]=useState(initial);
  const [baseline,setBaseline]=useState(initial);
  const [conflict,setConflict]=useState<string|null>(null);
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const submitting=useRef(false);
  async function save(){
    if(submitting.current||conflict!==null)return;
    submitting.current=true;setBusy(true);setFailure("");
    try {
      const current=await request<Item>(token,"record get",{id:link.id});
      if(current.deleted_at || field(current,"from_id")!==field(link,"from_id") ||
        field(current,"to_id")!==field(link,"to_id") || field(current,"relation_type")!=="reference_link") {
        throw new Error("文献关联已改变，请重新打开后编辑。");
      }
      const next=value.trim();
      const existing=field(current,"note");
      if(existing!==baseline && existing!==next) {
        setConflict(existing);
        setFailure("此处说明已被其他操作修改，请选择如何处理。");
        return;
      }
      if(existing!==next)await request(token,"relation update",{
        id:current.id,expect_revision:current.revision,fields:{note:next||null},
      });
      onSaved(next);
    } catch(error) {setFailure(errorText(error));}
    finally {submitting.current=false;setBusy(false);}
  }
  return <Modal title="编辑此处文献说明" onClose={()=>{if(!busy)onClose();}}>
    <p className="muted">只修改当前对象与文献之间的说明。</p>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      <label>说明<textarea value={value} disabled={busy} rows={4} onChange={event=>setValue(event.target.value)} autoFocus/></label>
      {failure&&<p role="alert" className="form-error">{failure}</p>}
      {conflict!==null&&<div className="output-result">
        <strong>工作区中的最新说明</strong><p className="reference-note-conflict">{conflict||"（空）"}</p>
        <div className="inline-actions">
          <Button disabled={busy} onClick={()=>{setValue(conflict);setBaseline(conflict);setConflict(null);setFailure("");}}>采用最新说明</Button>
          <Button disabled={busy} onClick={()=>{setBaseline(conflict);setConflict(null);setFailure("");}}>保留我的输入</Button>
        </div>
      </div>}
      <div className="modal-actions"><Button disabled={busy} onClick={onClose}>取消</Button>
        <Button type="submit" variant="primary" disabled={busy||conflict!==null}>保存说明</Button></div>
    </form>
  </Modal>;
}

interface ReferenceFile {link:Item;to:Item;availability:string|null}

function ReferenceFiles({token,reference,guard,onBusy,onChanged}:{
  token:string;reference:Item;guard?:NavigationGuard;onBusy:(busy:boolean)=>void;onChanged?:()=>void;
}) {
  const [page,setPage]=useState<List<ReferenceFile>|null>(null);
  const [pages,setPages]=useState<(string|null)[]>([null]);
  const [active,setActive]=useState<ReferenceFile|null>(null);
  const [picking,setPicking]=useState(false);
  const [attempt,setAttempt]=useState(0);
  const [working,setWorking]=useState(false);
  const [loadFailure,setLoadFailure]=useState("");
  const [actionFailure,setActionFailure]=useState("");
  const [includeArchived,setIncludeArchived]=useState(false);
  const [notice,setNotice]=useState("");
  const choosing=useRef(false);
  const [fallbackGuard] = useState(() => new NavigationGuard());
  const cursor=pages.at(-1)??null;
  useEffect(()=>{
    let live=true;
    setPage(null);setLoadFailure("");
    void request<List<ReferenceFile>>(token,"relation materials",{
      owner_id:reference.id,to_types:["attachment"],direct_only:true,include_archived:includeArchived,cursor,limit:30,
    }).then(result=>{if(live)setPage(result);})
      .catch(error=>{if(live)setLoadFailure(errorText(error));});
    return()=>{live=false;};
  },[token,reference.id,cursor,attempt,includeArchived]);

  const refresh = useCallback(() => {
    setPages([null]);setAttempt(value=>value+1);onChanged?.();
  },[onChanged]);
  const reportDropError=useCallback((error:unknown)=>{setNotice("");setActionFailure(errorText(error));},[]);
  const onDropAdded=useCallback((count:number)=>{
    setActionFailure("");setNotice(`已添加 ${count} 个文献附件`);refresh();
  },[refresh]);
  const dropArea=useAttachmentDropTarget(token,reference.id,null,true,reportDropError,onDropAdded);
  async function add() {
    if(choosing.current)return;
    choosing.current=true;setWorking(true);onBusy(true);setActionFailure("");setNotice("");
    try {
      const result=await chooseAttachments(token,reference.id,false);
      if(result){setNotice(`已添加 ${result.data.results.length} 个文献附件`);refresh();}
    } catch(error) {setActionFailure(errorText(error));}
    finally {choosing.current=false;setWorking(false);onBusy(false);}
  }
  return <section ref={dropArea} className="reference-attachments" aria-label="文献附件"
    data-drop-owner={!working&&!active&&!picking?reference.id:undefined} data-drop-folder="">
    <div className="section-title"><h3>文献附件</h3><div className="page-actions">
      <Button icon={Link2} disabled={working} onClick={()=>setPicking(true)}>关联已有附件</Button>
      <Button icon={Plus} disabled={working} onClick={()=>void add()}>添加文件</Button>
    </div></div>
    <p className="muted">可将文件或文件夹拖入此处。引用该文献的其他选题也能使用这些文件。</p>
    <label className="check-field"><input type="checkbox" checked={includeArchived} disabled={working} onChange={event=>{
      setPage(null);setPages([null]);setIncludeArchived(event.target.checked);
    }}/>包含归档附件</label>
    {notice&&<p role="status" className="muted">{notice}</p>}
    {actionFailure&&<p role="alert" className="form-error">{actionFailure}</p>}
    {!page&&!loadFailure&&<p role="status" className="muted">正在读取文献附件</p>}
    {loadFailure&&<div className="inline-alert" role="alert"><p>{loadFailure}</p><Button disabled={working} onClick={()=>setAttempt(value=>value+1)}>重新读取</Button></div>}
    {page?.items.length===0&&<p className="muted">{cursor?"此页没有附件":"该文献暂无附件"}</p>}
    {page?.items.map(row=><div className="record-row static" key={row.link.id}>
      <Paperclip size={17}/><button type="button" className="record-detail-button" disabled={working} onClick={()=>setActive(row)}>
        {field(row.link,"display_name_override")||label(row.to)}
      </button>
      {(row.link.archived_at||row.to.archived_at)&&<small>已归档</small>}
      {row.availability&&row.availability!=="available"&&<small>{row.availability==="pending"?"待补齐":"故障"}</small>}
    </div>)}
    {page&&(pages.length>1||page.next_cursor)&&<div className="evaluation-controls">
      <Button disabled={working||pages.length===1} onClick={()=>{setPage(null);setPages(pages.slice(0,-1));}}>上一页</Button>
      <Button disabled={working||!page.next_cursor} onClick={()=>{setPage(null);setPages([...pages,page.next_cursor]);}}>下一页</Button>
    </div>}
    {active&&<AttachmentPreview token={token} item={active.to} link={active.link} folderOwner={reference.id}
      ownerPath={[label(reference)]} onClose={()=>setActive(null)} onChanged={refresh}/>}
    {picking&&<Suspense fallback={<p role="status" className="muted">正在加载附件选择器</p>}>
      <MaterialPicker token={token} owner={reference} types={["attachment"]} guard={guard??fallbackGuard}
        onClose={()=>setPicking(false)} onSaved={()=>{setNotice("已关联已有附件");refresh();}}/>
    </Suspense>}
  </section>;
}

const LOCATORS = [["page","页码"],["section","章节"],["figure","图"],["table","表"],["paragraph","段落"],["anchor","网页锚点"]] as const;
const locatorNames:Map<string,string>=new Map(LOCATORS);

function evidenceLocator(record:Item) {
  const value=record.fields.locator;
  return value&&typeof value==="object"&&!Array.isArray(value)?Object.fromEntries(
    Object.entries(value).filter((entry):entry is [string,string]=>typeof entry[1]==="string"),
  ):{};
}

export function EvidenceRows({token,ownerLink,onChanged,readOnly=false,includeArchived=false}:{
  token:string;ownerLink:string;onChanged?:()=>void;readOnly?:boolean;includeArchived?:boolean;
}){
  const [page,setPage]=useState<List<Item>|null>(null);
  const [pages,setPages]=useState<(string|null)[]>([null]);
  const [chosen,setChosen]=useState<Item|"new"|null>(null);
  const [refresh,setRefresh]=useState(0);
  const [failure,setFailure]=useState("");
  const cursor=pages.at(-1)??null;
  useEffect(()=>{
    let active=true;
    setPage(null);setFailure("");
    void request<List<Item>>(token,"reference_evidence list",{
      scope_id:ownerLink,include_archived:includeArchived,limit:30,cursor,
    }).then(result=>{
      if(active)setPage(result);
    }).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[ownerLink,refresh,token,cursor,includeArchived]);
  return <section className="evidence-list" aria-label="关联证据">
    {!readOnly&&<div className="section-title"><h2>关联证据</h2><Button icon={Plus} onClick={()=>setChosen("new")}>新增证据</Button></div>}
    {page?.items.map(row=>{
      const content=<>
        <FileText size={16}/><span><strong>{field(row,"purpose")}</strong><small>{field(row,"note")}</small></span>
        <small>{Object.entries(evidenceLocator(row)).map(([key,value])=>(locatorNames.get(key)??key)+" "+value).join(" · ")}
          {row.archived_at&&"（已归档）"}</small>
      </>;
      return readOnly ? <div key={row.id} className="recent-row">{content}</div>
        : <button type="button" key={row.id} className="recent-row" onClick={()=>setChosen(row)}>{content}</button>;
    })}
    {!page&&!failure&&<p className="muted" role="status">正在读取关联证据</p>}
    {page?.items.length===0&&<p className="muted">{cursor?"此页没有证据":"暂无证据"}</p>}
    {page&&(pages.length>1||page.next_cursor)&&<div className="evaluation-controls">
      <Button disabled={pages.length===1} onClick={()=>setPages(pages.slice(0,-1))}>上一页</Button>
      <Button disabled={!page.next_cursor} onClick={()=>setPages([...pages,page.next_cursor])}>下一页</Button>
    </div>}
    {failure&&<div className="inline-alert" role="alert"><p>{failure}</p><Button onClick={()=>setRefresh(value=>value+1)}>重新读取</Button></div>}
    {chosen&&<EvidenceForm token={token} linkId={ownerLink} record={chosen==="new"?null:chosen}
      onClose={()=>setChosen(null)} onChanged={()=>{setChosen(null);setRefresh(value=>value+1);onChanged?.();}}/>}
  </section>;
}

function EvidenceForm({token,linkId,record,onClose,onChanged}:{
  token:string;linkId:string;record:Item|null;onClose:()=>void;onChanged:()=>void;
}){
  const [purpose,setPurpose]=useState(record?field(record,"purpose"):"");
  const [note,setNote]=useState(record?field(record,"note"):"");
  const [locator,setLocator]=useState(()=>record?evidenceLocator(record):{});
  const [failure,setFailure]=useState("");
  const [removing,setRemoving]=useState(false);
  const [busy,setBusy]=useState(false);
  async function save(){
    if(busy||!purpose.trim())return;
    setBusy(true);setFailure("");
    try{
      const values=Object.entries(locator).map(([key,value])=>[key,value.trim()]);
      const fields={purpose:purpose.trim(),note:note.trim()||null,locator:Object.fromEntries(values.filter(([,value])=>value))};
      await request(token,record?"reference_evidence update":"reference_evidence add",record?
        {id:record.id,expect_revision:record.revision,fields}:{fields:{...fields,relation_id:linkId}});
      onChanged();
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  const locatorKeys=[...new Set<string>([...locatorNames.keys(),...Object.keys(locator)])];
  return <Modal title={record?"编辑文献证据":"新增文献证据"} onClose={()=>{if(!busy)onClose();}}>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      <label>证据用途<input required value={purpose} onChange={event=>setPurpose(event.target.value)} autoFocus/></label>
      <div className="form-columns">{locatorKeys.map(key=><label key={key}>{locatorNames.get(key)??key}
        <input value={locator[key]??""} disabled={busy}
          onChange={event=>setLocator(previous=>({...previous,[key]:event.target.value}))}/></label>)}</div>
      <label>证据说明<textarea rows={4} value={note} onChange={event=>setNote(event.target.value)}/></label>
      {failure&&<p role="alert" className="form-error">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
        {record&&<Button variant="danger" disabled={busy} onClick={()=>setRemoving(true)}>移除此条证据</Button>}
        <Button variant="primary" type="submit" disabled={busy}>保存证据</Button></div>
    </form>
    {removing&&record&&<UnlinkDialog token={token} link={record} onClose={()=>setRemoving(false)} onChanged={onChanged}/>}
  </Modal>;
}

export function UnlinkDialog({token,link,ownerPath,onClose,onChanged}:{
  token:string;link:Item;ownerPath?:string[];onClose:()=>void;onChanged:()=>void;
}){
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  const isReferenceLink=field(link,"relation_type")==="reference_link";
  async function remove(){
    if(busy)return;
    setBusy(true);setFailure("");
    try{
      const current=await request<Item>(token,"record get",{id:link.id});
      const action={action:"delete",id:link.id,expect_revision:current.revision};
      const checked=await request<BatchPreview>(token,"batch preview",{operations:[action]});
      await request(token,"batch apply",{expect_workspace_revision:checked.workspace_revision,
        operations:[{...action,confirmed:true}]});
      onChanged();
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  return <Modal title={link.kind==="reference_evidence"?"移除证据":"解除关联"} onClose={()=>{if(!busy)onClose();}}>
    <p className="muted">{link.kind==="reference_evidence"?"移除选中的一条独立证据。":"解除当前对象对这条资料的引用。"}</p>
    {ownerPath&&<p>所属对象 · {ownerPath.join(" / ")}</p>}
    {isReferenceLink&&<p>此处关联及其证据将一起移到回收站。其他对象可以继续引用该文献。</p>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
      <Button variant="danger" onClick={()=>void remove()} disabled={busy}>
        {link.kind==="reference_evidence"?"移除证据":"解除关联"}
      </Button></div>
  </Modal>;
}

function resourceDraft(item?:Item){
  const text=(key:string,fallback="")=>item?field(item,key,fallback):fallback;
  const list=(key:string)=>item?words(item,key).join("\n"):"";
  return {
    title:text("title"),type:text("type","dataset"),url:text("url"),version:text("version"),
    release_date:text("release_date"),organization:text("organization"),license:text("license"),
    verification_status:text("verification_status","unverified"),summary:text("summary"),source_note:text("source_note"),
    keywords:list("keywords"),tags:list("tags"),
  };
}

export function ResourceForm({token,owner,item,link,ownerPath,guard,onClose,onChanged,children}:{
  token:string;owner?:Item;item?:Item;link?:Item;ownerPath?:string[];guard:NavigationGuard;
  onClose:()=>void;onChanged:()=>void;children?:ReactNode;
}){
  const [initial]=useState(()=>resourceDraft(item));
  const [fields,setFields]=useState(initial);
  const [note,setNote]=useState(link?field(link,"note"):"");
  const [view,setView]=useState<"properties"|"attachments">("properties");
  const [unlink,setUnlink]=useState(false);
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  const showError=useCallback((error:unknown)=>setFailure(errorText(error)),[]);
  useAttachmentDropTarget(token,null,null,true,showError);
  const keys=Object.keys(fields) as (keyof typeof fields)[];
  const edited=keys.filter(key=>fields[key]!==initial[key]);
  const noteChanged=!!link&&note!==field(link,"note");
  const change=(key:keyof typeof fields,value:string)=>setFields(current=>({...current,[key]:value}));
  const serialize=(key:keyof typeof fields)=>key==="keywords"||key==="tags"
    ? [...new Set(fields[key].split(/\r?\n/).map(word=>word.trim()).filter(Boolean))]
    : fields[key].trim()||null;

  async function save(){
    if(busy||!fields.title.trim())return;
    setBusy(true);setFailure("");
    try{
      if (!await guard.check()) return;
      if(item){
        const operations:Record<string,unknown>[]=[];
        if(edited.length){
          const current=await request<Item>(token,"record get",{id:item.id});
          const currentFields=resourceDraft(current);
          if(edited.some(key=>currentFields[key]!==initial[key]&&currentFields[key]!==fields[key])) {
            throw new Error("资源属性已变化，请重新打开后编辑。");
          }
          operations.push({action:"update",id:item.id,expect_revision:current.revision,
            fields:Object.fromEntries(edited.map(key=>[key,serialize(key)]))});
        }
        if(link&&noteChanged){
          const current=await request<Item>(token,"relation get",{id:link.id});
          const currentNote=field(current,"note");
          if(currentNote!==field(link,"note")&&currentNote!==note.trim())throw new Error("本处备注已变化，请重新打开后编辑。");
          operations.push({action:"update",id:link.id,expect_revision:current.revision,fields:{note:note.trim()||null}});
        }
        if(operations.length)await request(token,"batch apply",{operations});
      }else{
        if(!owner)throw new Error("请选择关联该资源的科研对象");
        const target=crypto.randomUUID();
        await request<BatchResult>(token,"batch apply",{operations:[
          {action:"create",kind:"resource",id:target,fields:Object.fromEntries(keys.map(key=>[key,serialize(key)]))},
          {action:"create",kind:"relation",fields:{relation_type:"resource_link",from_id:owner.id,from_type:owner.kind,to_id:target,to_type:"resource"}},
        ]});
      }
      onChanged();onClose();
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  async function leave(action:()=>void){
    try{if (!busy && await guard.check()) action();}catch(error){showError(error);}
  }
  const close=()=>void leave(onClose);
  const changeView=(next:typeof view)=>{if(next!==view)void leave(()=>setView(next));};
  return <Modal title={item?"科研资源详情":"新建关联科研资源"} wide onClose={close}>
    {item&&children&&<div className="segmented resource-tabs" role="group" aria-label="科研资源详情视图">
      <button type="button" aria-pressed={view==="properties"} onClick={()=>changeView("properties")} disabled={busy}>资料与说明</button>
      <button type="button" aria-pressed={view==="attachments"} onClick={()=>changeView("attachments")} disabled={busy}>附件</button>
    </div>}
    {view==="properties"&&<><form onSubmit={event=>{event.preventDefault();void save();}}>
      <fieldset className="resource-fields" disabled={busy}>
      <div className="form-columns">
        <label>名称<input required value={fields.title} onChange={event=>change("title",event.target.value)}/></label>
        <label>类型<select value={fields.type} onChange={event=>change("type",event.target.value)}>
          {RESOURCE_TYPES.map(([value,name])=><option value={value} key={value}>{name}</option>)}</select></label>
      </div>
      <label>来源地址<input type="url" value={fields.url} onChange={event=>change("url",event.target.value)} placeholder="https://"/></label>
      {fields.url&&item&&<Button icon={ArrowUpRight} onClick={()=>void openResearchLink(fields.url).catch(showError)}>打开来源网页</Button>}
      <label>简介<textarea rows={2} value={fields.summary} onChange={event=>change("summary",event.target.value)}/></label>
      <details className="resource-properties"><summary>版本、来源与标签</summary>
        <div className="form-columns">
          <label>版本<input value={fields.version} onChange={event=>change("version",event.target.value)}/></label>
          <label>发布日期<input type="date" value={fields.release_date} onChange={event=>change("release_date",event.target.value)}/></label>
          <label>来源或机构<input value={fields.organization} onChange={event=>change("organization",event.target.value)}/></label>
          <label>许可证或使用条件<input value={fields.license} onChange={event=>change("license",event.target.value)}/></label>
          <label>关键词（每行一个）<textarea rows={2} value={fields.keywords} onChange={event=>change("keywords",event.target.value)}/></label>
          <label>标签（每行一个）<textarea rows={2} value={fields.tags} onChange={event=>change("tags",event.target.value)}/></label>
          <label>核验状态<select value={fields.verification_status} onChange={event=>change("verification_status",event.target.value)}>
            <option value="unverified">待核验</option><option value="partially_verified">部分核验</option><option value="verified">已核验</option>
          </select></label>
        </div>
        <label>来源说明<textarea rows={2} value={fields.source_note} onChange={event=>change("source_note",event.target.value)}/></label>
      </details>
      {link&&<label>本处关联备注<textarea rows={2} value={note} onChange={event=>setNote(event.target.value)}/></label>}
      {link&&ownerPath&&<p className="muted">所属对象 · {ownerPath.join(" / ")}</p>}
      <div className="modal-actions"><Button onClick={close}>关闭</Button>
        {link&&<Button icon={Link2Off} onClick={()=>void leave(()=>setUnlink(true))}>解除此处关联</Button>}
        <Button variant="primary" type="submit" disabled={busy||!fields.title.trim()}>{item?"保存属性":"新建并关联"}</Button></div>
      </fieldset>
    </form>
    {item&&<Suspense fallback={<p className="muted">正在加载使用说明</p>}>
      <Editor token={token} item={item} guard={guard} onSaved={onChanged}/>
    </Suspense>}</>}
    {view==="attachments"&&children}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    {unlink&&link&&<UnlinkDialog token={token} link={link} ownerPath={ownerPath} onClose={()=>setUnlink(false)}
      onChanged={()=>{onChanged();onClose();}}/>}
  </Modal>;
}

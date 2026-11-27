import { lazy, Suspense, useEffect, useState } from "react";
import { ArrowUpRight, Download, FileText, FolderOpen, Link2Off, Paperclip, Pencil, Plus, Save } from "lucide-react";
import { errorText, field, label, openAssociatedAttachment, openResearchLink, previewPdfPage, request, saveAttachment, words, type BatchResult, type Item, type List } from "./api";
import { Button, Empty, Modal, Status } from "./components";
import type { NavigationGuard } from "./Editor";
import { AttachmentFolderSelect, AttachmentLocationDialog, AttachmentRecordForm } from "./AttachmentTools";

const Editor=lazy(()=>import("./Editor").then(module=>({default:module.Editor})));
const RESOURCE_TYPES=[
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
  const [name,setName]=useState(link?field(link,"display_name_override"):"");
  const [purpose,setPurpose]=useState(link?field(link,"purpose"):"");
  const [note,setNote]=useState(link?field(link,"note"):"");
  const [folder,setFolder]=useState(link?field(link,"folder_id"):"");
  const [ownerFolders,setOwnerFolders]=useState<Item[]|undefined>();
  const [notice,setNotice]=useState("");
  const [failure,setFailure]=useState("");
  const [unlink,setUnlink]=useState(false);
  useEffect(()=>{
    let active=true;
    void request<Preview>(token,"attachment preview",{id:item.id}).then(asset=>{if(active)setPreview(asset);})
      .catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[item.id,token]);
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
    {preview?.format==="pdf"&&<PdfReader key={token+item.id} token={token} id={item.id}/>}
    <div className="page-actions attachment-preview-actions">
      {preview?.system_open&&<Button icon={ArrowUpRight} onClick={()=>void openAssociatedAttachment(token,item.id).catch(error=>setFailure(errorText(error)))}>
        {preview.format==="pdf"?"用系统程序打开 PDF":"用系统程序打开副本"}</Button>}
      {available&&<Button icon={FolderOpen} onClick={()=>setShowLocation(true)}>打开存储位置</Button>}
      <Button icon={Pencil} onClick={()=>setEditRecord(true)}>编辑附件资料</Button>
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

export function ReferenceView({token,item,link,ownerPath,onClose,onChanged}:{
  token:string;item:Item;link?:Item;ownerPath?:string[];onClose:()=>void;onChanged?:()=>void;
}){
  const [failure,setFailure]=useState("");
  const [unlink,setUnlink]=useState(false);
  return <Modal title={label(item)} wide onClose={onClose}>
    {ownerPath&&<p className="muted">所属对象 · {ownerPath.join(" / ")}</p>}
    <p className="muted">{field(item,"doi")? "DOI "+field(item,"doi") : field(item,"type")}</p>
    {field(item,"abstract")&&<p className="quiet-note">{field(item,"abstract")}</p>}
    {field(item,"url")&&<Button icon={ArrowUpRight} onClick={()=>void openResearchLink(field(item,"url")).catch(error=>setFailure(errorText(error)))}>打开来源网页</Button>}
    {link&&<EvidenceRows token={token} ownerLink={link.id} onChanged={onChanged}/>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose}>关闭</Button>
      {link&&<Button icon={Link2Off} onClick={()=>setUnlink(true)}>解除此处关联</Button>}
    </div>
    {unlink&&link&&<UnlinkDialog token={token} link={link} ownerPath={ownerPath}
      onClose={()=>setUnlink(false)} onChanged={()=>{onChanged?.();onClose();}}/>}
  </Modal>;
}

function EvidenceRows({token,ownerLink,onChanged}:{token:string;ownerLink:string;onChanged?:()=>void}){
  const [rows,setRows]=useState<Item[]>([]);
  const [chosen,setChosen]=useState<Item|"new"|null>(null);
  const [refresh,setRefresh]=useState(0);
  const [failure,setFailure]=useState("");
  useEffect(()=>{
    let active=true;
    void request<List<Item>>(token,"reference_evidence list",{scope_id:ownerLink,limit:500}).then(page=>{
      if(active)setRows(page.items);
    }).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[ownerLink,refresh,token]);
  return <section className="evidence-list">
    <div className="section-title"><h2>关联证据</h2><Button icon={Plus} onClick={()=>setChosen("new")}>新增证据</Button></div>
    {rows.map(row=><button type="button" key={row.id} className="recent-row" onClick={()=>setChosen(row)}>
      <FileText size={16}/><span><strong>{field(row,"purpose")}</strong><small>{field(row,"note")}</small></span>
      <small>{typeof row.fields.locator==="object"&&row.fields.locator!==null&&"page" in row.fields.locator?String(row.fields.locator.page):""}</small>
    </button>)}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    {chosen&&<EvidenceForm token={token} linkId={ownerLink} record={chosen==="new"?null:chosen}
      onClose={()=>setChosen(null)} onChanged={()=>{setChosen(null);setRefresh(value=>value+1);onChanged?.();}}/>}
  </section>;
}

function EvidenceForm({token,linkId,record,onClose,onChanged}:{
  token:string;linkId:string;record:Item|null;onClose:()=>void;onChanged:()=>void;
}){
  const [purpose,setPurpose]=useState(record?field(record,"purpose"):"");
  const [note,setNote]=useState(record?field(record,"note"):"");
  const locator=record?.fields.locator as Record<string,string>|null|undefined;
  const [page,setPage]=useState(locator?.page??"");
  const [chapter,setChapter]=useState(locator?.section??"");
  const [failure,setFailure]=useState("");
  const [removing,setRemoving]=useState(false);
  async function save(){
    try{
      const fields={purpose:purpose.trim(),note:note.trim()||null,locator:{
        ...(page.trim()?{page:page.trim()}:{}),...(chapter.trim()?{section:chapter.trim()}:{}),
      }};
      await request(token,record?"reference_evidence update":"reference_evidence add",record?
        {id:record.id,expect_revision:record.revision,fields}:{fields:{...fields,relation_id:linkId}});
      onChanged();
    }catch(error){setFailure(errorText(error));}
  }
  return <Modal title={record?"编辑文献证据":"新增文献证据"} onClose={onClose}>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      <label>证据用途<input required value={purpose} onChange={event=>setPurpose(event.target.value)} autoFocus/></label>
      <div className="form-columns"><label>页码<input value={page} onChange={event=>setPage(event.target.value)}/></label>
      <label>章节<input value={chapter} onChange={event=>setChapter(event.target.value)}/></label></div>
      <label>证据说明<textarea rows={4} value={note} onChange={event=>setNote(event.target.value)}/></label>
      {failure&&<p role="alert" className="form-error">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose}>取消</Button>
        {record&&<Button variant="danger" onClick={()=>setRemoving(true)}>移除此条证据</Button>}
        <Button variant="primary" type="submit">保存证据</Button></div>
    </form>
    {removing&&record&&<UnlinkDialog token={token} link={record} onClose={()=>setRemoving(false)} onChanged={onChanged}/>}
  </Modal>;
}

export function UnlinkDialog({token,link,ownerPath,onClose,onChanged}:{
  token:string;link:Item;ownerPath?:string[];onClose:()=>void;onChanged:()=>void;
}){
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  async function remove(){
    setBusy(true);
    try{
      const action={action:"delete",id:link.id,expect_revision:link.revision};
      const plan=await request<{workspace_revision:number}>(token,"batch preview",{operations:[action]});
      await request(token,"batch apply",{expect_workspace_revision:plan.workspace_revision,operations:[{...action,confirmed:true}]});
      onChanged();
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  return <Modal title={link.kind==="reference_evidence"?"移除证据":"解除关联"} onClose={onClose}>
    <p className="muted">{link.kind==="reference_evidence"?"移除选中的一条独立证据。":"解除当前对象对这条资料的引用。"}</p>
    {ownerPath&&<p>所属对象 · {ownerPath.join(" / ")}</p>}
    {failure&&<p role="alert" className="form-error">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
      <Button variant="danger" onClick={()=>void remove()} disabled={busy}>确认</Button></div>
  </Modal>;
}

export function ResourceForm({token,owner,item,guard,onClose,onChanged}:{
  token:string;owner?:Item;item?:Item;guard:NavigationGuard;onClose:()=>void;onChanged:()=>void;
}){
  const [title,setTitle]=useState(item?label(item):"");
  const [type,setType]=useState(item?field(item,"type","dataset"):"dataset");
  const [url,setUrl]=useState(item?field(item,"url"):"");
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  async function save(){
    if(guard.current && !await guard.current())return;
    setBusy(true);setFailure("");
    try{
      const fields={title:title.trim(),type,url:url.trim()||null};
      if(item){
        const current=await request<Item>(token,"record get",{id:item.id});
        const patch=Object.fromEntries(Object.entries(fields).filter(([key,value]) => (item.fields[key]??null)!==value));
        if(Object.keys(patch).some(key => (current.fields[key]??null)!==(item.fields[key]??null) && (current.fields[key]??null)!==patch[key])) {
          throw new Error("资源属性已变化，请重新打开后编辑。");
        }
        if(Object.keys(patch).length)await request(token,"resource update",{id:item.id,expect_revision:current.revision,fields:patch});
      }else{
        if(!owner)throw new Error("请选择关联该资源的科研对象");
        const target=crypto.randomUUID();
        await request<BatchResult>(token,"batch apply",{operations:[
          {action:"create",kind:"resource",id:target,fields},
          {action:"create",kind:"relation",fields:{relation_type:"resource_link",from_id:owner.id,from_type:owner.kind,to_id:target,to_type:"resource"}},
        ]});
      }
      onChanged();onClose();
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  function close(){void (async()=>{if(!guard.current||await guard.current())onClose();})();}
  return <Modal title={item?"科研资源详情":"新建关联科研资源"} wide onClose={close}>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      <div className="form-columns">
        <label>名称<input required value={title} onChange={event=>setTitle(event.target.value)}/></label>
        <label>类型<select value={type} onChange={event=>setType(event.target.value)}>
          {RESOURCE_TYPES.map(([value,name])=><option value={value} key={value}>{name}</option>)}</select></label>
      </div>
      <label>来源地址<input type="url" value={url} onChange={event=>setUrl(event.target.value)} placeholder="https://"/></label>
      {url&&item&&<Button icon={ArrowUpRight} onClick={()=>void openResearchLink(url).catch(error=>setFailure(errorText(error)))}>打开来源网页</Button>}
      {failure&&<p role="alert" className="form-error">{failure}</p>}
      <div className="modal-actions"><Button onClick={close}>关闭</Button>
        <Button variant="primary" type="submit" disabled={busy||!title.trim()}>{item?"保存属性":"新建并关联"}</Button></div>
    </form>
    {item&&<Suspense fallback={<p className="muted">正在加载使用说明</p>}>
      <Editor token={token} item={item} guard={guard} onSaved={onChanged}/>
    </Suspense>}
  </Modal>;
}

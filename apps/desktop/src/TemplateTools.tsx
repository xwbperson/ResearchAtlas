import { useEffect, useState } from "react";
import { Copy, Download, Layers, Plus } from "lucide-react";
import { errorCode, errorText, field, label, request, saveTemplateJson, type Item, type Template } from "./api";
import { Button, Modal } from "./components";

export function TemplateVersionDetails({token, template, onClose, onEdit}: {
  token: string; template: Template; onClose: () => void; onEdit?: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const [notice, setNotice] = useState("");
  const json = JSON.stringify(template, null, 2);

  async function save() {
    setBusy(true);
    setFailure("");
    setNotice("");
    try {
      if (await saveTemplateJson(token, template.id, template.version)) setNotice("已导出模板 JSON");
    } catch (error) {
      setFailure(errorText(error));
    } finally {
      setBusy(false);
    }
  }

  async function copy() {
    setFailure("");
    setNotice("");
    try {
      await navigator.clipboard.writeText(json);
      setNotice("已复制模板 JSON");
    } catch (error) {
      setFailure(errorText(error));
    }
  }

  return <Modal title={`${template.title} · v${template.version}`} wide onClose={() => { if (!busy) onClose(); }}>
    <pre className="template-json">{json}</pre>
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {notice && <p className="muted" role="status">{notice}</p>}
    <div className="modal-actions">
      <Button icon={Copy} disabled={busy} onClick={() => void copy()}>复制 JSON</Button>
      <Button icon={Download} disabled={busy} onClick={() => void save()}>导出 JSON</Button>
      {onEdit && <Button variant="primary" disabled={busy} onClick={onEdit}>
        {template.builtin ? "复制并修改" : "创建新版本"}
      </Button>}
    </div>
  </Modal>;
}

interface Progress { tracked:number;organized:number;ratio:number|null;version:number }

interface TemplateApplication {
  workspace_revision:number;
  owner_revision:number;
  current_template:{title:string;version:number};
  sections:Array<{key:string;title:string;action:"created"|"updated"|"kept"|"unchanged";
    previous_title?:string;order_changed?:boolean;personal_changed?:boolean;archived?:boolean}>;
  progress_before:Progress;
  progress_after:Progress;
}

export function ContentProgress({token,owner,epoch}: {token:string;owner:string;epoch:number}){
  const [result,setResult]=useState<Progress|null>(null);
  useEffect(()=>{
    let active=true;
    void request<Progress>(token,"section progress",{id:owner}).then(value=>{if(active)setResult(value);}).catch(()=>{});
    return()=>{active=false;};
  },[epoch,owner,token]);
  if(!result)return null;
  return <div className="content-progress">
    <span>{result.tracked?result.organized+" / "+result.tracked+" 个跟踪板块已整理":"没有可跟踪板块"}</span>
    {result.ratio!==null&&<progress max={1} value={result.ratio} aria-label="调研完成度"/>}
    <small>内容模板 v{result.version}</small>
  </div>;
}

export function ApplyContentTemplate({token,item,preferredSectionKey,onClose,onChanged}:{
  token:string;item:Item;preferredSectionKey?:string;onClose:()=>void;onChanged:()=>void;
}){
  const [templates,setTemplates]=useState<Template[]>([]);
  const [key,setKey]=useState("");
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const [preview,setPreview]=useState<{key:string;data:TemplateApplication}|null>(null);
  const [retry,setRetry]=useState(0);
  const role=field(item,"role",item.kind);
  useEffect(()=>{
    let active=true;
    void request<Template[]>(token,"template list").then(list=>{
      if(!active)return;
      const candidates=list.filter(template=>template.kind==="content"&&template.applicable_to.includes(role));
      setTemplates(candidates);
      const preferred = preferredSectionKey ? candidates.filter(template => {
        const sections = template.definition.sections;
        return Array.isArray(sections) && sections.some(section => section?.key === preferredSectionKey && section.personal !== true);
      }).sort((left, right) => Number(right.builtin) - Number(left.builtin) || right.version - left.version)[0] : undefined;
      const selected = preferred ?? candidates.find(template=>template.id===item.fields.content_template_id&&template.version===item.fields.content_template_version) ?? candidates[0];
      if(selected)setKey(previous=>candidates.some(candidate=>candidate.id+"/"+candidate.version===previous)
        ? previous : selected.id+"/"+selected.version);
      else setFailure("没有适用的内容模板。");
    }).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[item.fields.content_template_id,item.fields.content_template_version,preferredSectionKey,role,token,retry]);
  const template=templates.find(candidate=>candidate.id+"/"+candidate.version===key);
  const application=preview?.key===key?preview.data:null;
  useEffect(()=>{
    if(!template)return;
    let active=true;
    setPreview(null);
    void request<TemplateApplication>(token,"template application-preview",{
      owner_id:item.id,template_id:template.id,template_version:template.version,
    }).then(data=>{if(active)setPreview({key,data});})
      .catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[token,item.id,key,template,retry]);

  async function apply(){
    if(!template||!application||busy)return;
    setBusy(true);setFailure("");
    try{
      await request(token,"template apply-version",{
        owner_id:item.id,expect_revision:application.owner_revision,template_id:template.id,template_version:template.version,
        expect_workspace_revision:application.workspace_revision,confirmed:true,
      });
      onChanged();onClose();
    }catch(error){
      if(["PLAN_STALE","REVISION_CONFLICT"].includes(errorCode(error))) {
        setPreview(null);setFailure("工作区已变化，请重新查看模板影响。");
      }else setFailure(errorText(error));
    }finally{setBusy(false);}
  }
  return <Modal title={"应用内容模板 · "+label(item)} wide onClose={()=>{if(!busy)onClose();}}>
    <label>绑定版本<select value={key} disabled={busy||!templates.length} onChange={event=>{setKey(event.target.value);setFailure("");}}>
      {templates.map(template=><option key={template.id+"/"+template.version} value={template.id+"/"+template.version}>{template.title} · v{template.version}</option>)}
    </select></label>
    {!application&&!failure&&<p className="muted" role="status">{template?"正在读取模板影响":"正在读取适用模板"}</p>}
    {application&&<TemplateChanges preview={application}/>}
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
      {failure&&!application&&<Button disabled={busy} onClick={()=>{setFailure("");setRetry(value=>value+1);}}>重新读取</Button>}
      <Button icon={Layers} variant="primary" onClick={()=>void apply()} disabled={!application||busy}>应用版本</Button></div>
  </Modal>;
}

function TemplateChanges({preview}:{preview:TemplateApplication}) {
  const count=(action:TemplateApplication["sections"][number]["action"])=>preview.sections.filter(row=>row.action===action).length;
  const progress=(value:Progress)=>value.tracked?`${value.organized} / ${value.tracked} 已整理`:"没有可跟踪板块";
  const affected=preview.sections.filter(row=>row.action!=="unchanged");
  return <div className="quiet-note">
    <p>当前模板 · {preview.current_template.title} v{preview.current_template.version}</p>
    <p>调研进度 · {progress(preview.progress_before)} → {progress(preview.progress_after)}</p>
    <p>新增空板块 {count("created")} 个 · 更新属性 {count("updated")} 个 · 保留 {count("kept")+count("unchanged")} 个。已有正文保留。</p>
    {affected.length>0&&<details open><summary>板块变化</summary><ul className="task-list">
      {affected.map(row=><li key={row.key}>
        <strong>{row.previous_title&&row.previous_title!==row.title?`${row.previous_title} → ${row.title}`:row.title}</strong>
        <small>{[row.action==="created"?"新增空板块":row.action==="kept"?"保留模板之外的板块":"更新模板属性",
          row.order_changed&&"调整顺序",row.personal_changed&&"标记为个人笔记",row.archived&&"已归档"].filter(Boolean).join(" · ")}</small>
      </li>)}
    </ul></details>}
  </div>;
}

export function EditTemplateVersion({token,source,nextVersion,onClose,onSaved}:{
  token:string;source:Template;nextVersion:number;onClose:()=>void;onSaved:()=>void;
}){
  const [title,setTitle]=useState(source.title+(source.builtin?"（副本）":""));
  const [definition,setDefinition]=useState(JSON.stringify(source.definition,null,2));
  const [failure,setFailure]=useState("");
  const [busy,setBusy]=useState(false);
  async function save(){
    setBusy(true);setFailure("");
    try{
      const parsed=JSON.parse(definition);
      await request(token,"template create-version",{template:{
        id:source.builtin?crypto.randomUUID():source.id,version:source.builtin?1:nextVersion,title,
        kind:source.kind,applicable_to:source.applicable_to,definition:parsed,builtin:false,
      }});
      onSaved();
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  return <Modal title={source.builtin?"复制内置模板":"创建模板新版本"} wide onClose={onClose}>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      <label>模板名称<input required value={title} onChange={event=>setTitle(event.target.value)}/></label>
      <label>定义<textarea className="prompt-preview" required value={definition} onChange={event=>setDefinition(event.target.value)}/></label>
      {failure&&<p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose}>取消</Button>
        <Button variant="primary" icon={Plus} type="submit" disabled={busy}>保存新版本</Button></div>
    </form>
  </Modal>;
}

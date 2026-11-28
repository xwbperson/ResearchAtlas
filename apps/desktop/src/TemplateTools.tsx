import { useEffect, useState } from "react";
import { Layers, Plus } from "lucide-react";
import { errorText, field, label, request, type Item, type Template } from "./api";
import { Button, Modal } from "./components";

interface Progress { tracked:number;organized:number;ratio:number|null;version:number }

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

export function ApplyContentTemplate({token,item,onClose,onChanged}:{
  token:string;item:Item;onClose:()=>void;onChanged:()=>void;
}){
  const [templates,setTemplates]=useState<Template[]>([]);
  const [key,setKey]=useState("");
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const role=field(item,"role",item.kind);
  useEffect(()=>{
    let active=true;
    void request<Template[]>(token,"template list").then(list=>{
      if(!active)return;
      const candidates=list.filter(template=>template.kind==="content"&&template.applicable_to.includes(role));
      setTemplates(candidates);
      const selected=candidates.find(template=>template.id===item.fields.content_template_id&&template.version===item.fields.content_template_version)??candidates[0];
      if(selected)setKey(selected.id+"/"+selected.version);
    }).catch(error=>{if(active)setFailure(errorText(error));});
    return()=>{active=false;};
  },[item.fields.content_template_id,item.fields.content_template_version,role,token]);
  async function apply(){
    const template=templates.find(candidate=>candidate.id+"/"+candidate.version===key);
    if(!template||busy)return;
    setBusy(true);setFailure("");
    try{
      const fresh=await request<Item>(token,"record get",{id:item.id});
      const options={owner_id:item.id,expect_revision:fresh.revision,template_id:template.id,template_version:template.version};
      const checked=await request<{workspace_revision:number}>(token,"template apply-version",{...options,preview:true});
      await request(token,"template apply-version",{...options,expect_workspace_revision:checked.workspace_revision,confirmed:true});
      onChanged();onClose();
    }catch(error){setFailure(errorText(error));}finally{setBusy(false);}
  }
  return <Modal title={"应用内容模板 · "+label(item)} wide onClose={()=>{if(!busy)onClose();}}>
    <label>绑定版本<select value={key} disabled={busy} onChange={event=>{setKey(event.target.value);setFailure("");}}>
      {templates.map(template=><option key={template.id+"/"+template.version} value={template.id+"/"+template.version}>{template.title} · v{template.version}</option>)}
    </select></label>
    {failure&&<p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
      <Button icon={Layers} variant="primary" onClick={()=>void apply()} disabled={!key||busy}>应用版本</Button></div>
  </Modal>;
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

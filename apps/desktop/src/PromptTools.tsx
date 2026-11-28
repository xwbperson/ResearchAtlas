import { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { errorText, field, label, request, words, type BatchResult, type Item } from "./api";
import { Button, Modal } from "./components";

export const PROMPT_ROLES:Record<string,string> = {
  workspace:"工作区",branch:"普通分类",direction:"方向",topic:"选题",section:"板块",reference:"参考文献",comparison:"比较",
};
const OUTPUTS:Record<string,string>={text:"纯文本",markdown:"Markdown",data_package:"标准数据包",update_package:"增量更新包"};
const VARIABLE_TYPES:Record<string,string>={text:"文本",multiline:"多行文本",number:"数字",date:"日期",boolean:"是或否"};
const SOURCES = ["workspace_name","target_title","category_path","direction_title","topic_title","topic_id",
  "section_title","section_key","keywords","existing_topics","topic_count","research_as_of","research_goal",
  "constraints","section_contents","content_template","score_template","package_spec"];

export interface PromptVariable {
  key:string;label?:string;description?:string;type?:string;default?:unknown;required?:boolean;source?:string;
}

export function promptVariables(item?:Item) {
  const raw=item?.fields.variables;
  if(!Array.isArray(raw))return [];
  return raw.flatMap((value):PromptVariable[]=>{
    if(!value||typeof value!=="object")return [];
    const key=value.key??value.name;
    return typeof key==="string"?[{...value,key}]:[];
  });
}

export interface PromptContextChoices {
  include_topics:boolean; sections:string[]; include_content_template:boolean;include_score_template:boolean;include_specifications:boolean;
}
export const EMPTY_PROMPT_CONTEXT:PromptContextChoices={include_topics:false,sections:[],
  include_content_template:false,include_score_template:false,include_specifications:false};
const CONTEXT_OPTIONS=[
  ["include_topics","附上现有选题清单"],["include_content_template","附上绑定的内容模板"],
  ["include_score_template","附上评分规则"],["include_specifications","附上交换包规范"],
] as const;

export function promptDefaults(item?:Item) {
  const value=item?.fields.include_defaults;
  const selected=value&&typeof value==="object"&&!Array.isArray(value)?value as Record<string,unknown>:{};
  return {...EMPTY_PROMPT_CONTEXT, ...Object.fromEntries(CONTEXT_OPTIONS.map(([key])=>[key,selected[key]===true]))};
}

export function PromptProperties({token,item,onClose,onSaved}:{
  token:string;item?:Item;onClose:()=>void;onSaved:(item:Item)=>void;
}){
  const [title,setTitle]=useState(item?label(item):"");
  const [description,setDescription]=useState(item?field(item,"description"):"");
  const [group,setGroup]=useState(item?field(item,"group","自定义"):"自定义");
  const [tags,setTags]=useState(item?words(item,"tags").join("、"):"");
  const [roles,setRoles]=useState(item?words(item,"applicable_to"):["direction","topic"]);
  const [format,setFormat]=useState(item?field(item,"output_mode","markdown"):"markdown");
  const [defaults,setDefaults]=useState(()=>promptDefaults(item));
  const [body,setBody]=useState("");
  const [rows,setRows]=useState(()=>promptVariables(item).map(variable=>({id:crypto.randomUUID(),variable})));
  const [busy,setBusy]=useState(false);
  const [failure,setFailure]=useState("");
  const keys=new Set(rows.map(({variable})=>variable.key.trim()));
  const implicit=[...new Set(Array.from(body.matchAll(/\{\{\s*([A-Za-z0-9_]+)\s*\}\}/g),match=>match[1]??""))]
    .filter(key=>!keys.has(key));

  function updateVariable(id:string,patch:Partial<PromptVariable>) {
    setRows(previous=>previous.map(row=>row.id===id?{...row,variable:{...row.variable,...patch}}:row));
  }

  function addVariable(key="") {
    setRows(previous=>[...previous,{id:crypto.randomUUID(),variable:{key,type:"text",required:false}}]);
  }

  async function save() {
    if(busy||!title.trim()||!roles.length||(!item&&!body.trim()))return;
    setFailure("");
    if(keys.size!==rows.length||[...keys].some(key=>!/^\w+$/.test(key))) {
      setFailure("请给每个变量填写唯一名称，只使用字母、数字和下划线。");return;
    }
    if(implicit.length) {setFailure("请先声明正文里的变量 · "+implicit.join("、"));return;}
    setBusy(true);
    try {
      const storedDefaults=item?.fields.include_defaults;
      const defaultFields={
        ...(storedDefaults&&typeof storedDefaults==="object"&&!Array.isArray(storedDefaults)?storedDefaults:{}),
        ...Object.fromEntries(CONTEXT_OPTIONS.map(([key])=>[key,defaults[key]])),
      };
      const fields={title:title.trim(),description:description.trim()||null,group:group.trim()||"自定义",
        tags:tags.split(/[、，,\n]/).map(value=>value.trim()).filter(Boolean),applicable_to:roles,output_mode:format,
        variables:rows.map(({variable})=>({...variable,key:variable.key.trim()})),include_defaults:defaultFields};
      const result=await request<BatchResult>(token,item?"prompt update":"prompt create",
        item?{id:item.id,expect_revision:item.revision,fields}:{fields,body});
      const saved=result.data.results[0];
      if(!saved)throw new Error("未取得保存后的提示词模板");
      onSaved(saved);
    } catch(error){setFailure(errorText(error));} finally{setBusy(false);}
  }

  return <Modal title={item?"编辑提示词属性":"新建提示词模板"} wide onClose={()=>{if(!busy)onClose();}}>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      <fieldset className="task-options" disabled={busy}>
        <div className="form-columns">
          <label>标题<input autoFocus required value={title} onChange={event=>setTitle(event.target.value)}/></label>
          <label>分组<input value={group} onChange={event=>setGroup(event.target.value)}/></label>
          <label>标签<input value={tags} onChange={event=>setTags(event.target.value)} placeholder="用顿号分隔"/></label>
          <label>输出格式<select value={format} onChange={event=>setFormat(event.target.value)}>
            {Object.entries(OUTPUTS).map(([key,name])=><option value={key} key={key}>{name}</option>)}
          </select></label>
        </div>
        <label>描述<textarea rows={2} value={description} onChange={event=>setDescription(event.target.value)}/></label>
        <fieldset><legend>适用范围</legend><div className="export-options">
          {Object.entries(PROMPT_ROLES).map(([key,name])=><label className="check-field" key={key}>
            <input type="checkbox" checked={roles.includes(key)} onChange={event=>{
              const enabled=event.target.checked;
              setRoles(previous=>enabled?[...previous,key]:previous.filter(value=>value!==key));
            }}/>{name}</label>)}
        </div></fieldset>
        {!item&&<label>提示词 Markdown<textarea required rows={6} value={body} onChange={event=>setBody(event.target.value)}/></label>}
        <fieldset><legend>变量</legend>
          {rows.map(({id,variable})=><div className="prompt-variable" key={id}>
            <div className="form-columns">
              <label>名称<input value={variable.key} onChange={event=>updateVariable(id,{key:event.target.value})}/></label>
              <label>说明<input value={variable.label??""} onChange={event=>updateVariable(id,{label:event.target.value})}/></label>
              <label>类型<select value={variable.type??"text"} onChange={event=>updateVariable(id,{type:event.target.value})}>
                {Object.entries(VARIABLE_TYPES).map(([key,name])=><option value={key} key={key}>{name}</option>)}
                {variable.type&&!Object.hasOwn(VARIABLE_TYPES,variable.type)&&<option value={variable.type}>{variable.type}</option>}
              </select></label>
              <label>默认值<input value={String(variable.default??"")} onChange={event=>updateVariable(id,{default:event.target.value})}/></label>
              <label>取值来源<select value={variable.source??""} onChange={event=>updateVariable(id,{source:event.target.value})}>
                <option value="">按变量名匹配或手动填写</option>
                {SOURCES.map(key=><option value={key} key={key}>{key}</option>)}
                {variable.source&&!SOURCES.includes(variable.source)&&<option value={variable.source}>{variable.source}</option>}
              </select></label>
              <label className="check-field"><input type="checkbox" checked={!!variable.required}
                onChange={event=>updateVariable(id,{required:event.target.checked})}/>必填</label>
            </div>
            <Button icon={Trash2} onClick={()=>setRows(previous=>previous.filter(row=>row.id!==id))}>移除此变量</Button>
          </div>)}
          <div className="page-actions">
            <Button icon={Plus} onClick={()=>addVariable()}>添加变量</Button>
            {implicit.map(key=><Button key={key} onClick={()=>addVariable(key)}>声明 {key}</Button>)}
          </div>
        </fieldset>
        <fieldset><legend>默认上下文</legend><div className="export-options">
          {CONTEXT_OPTIONS.map(([key,name])=><label className="check-field" key={key}><input type="checkbox" checked={defaults[key]}
            onChange={event=>setDefaults({...defaults,[key]:event.target.checked})}/>{name}</label>)}
        </div></fieldset>
      </fieldset>
      {failure&&<p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
        <Button type="submit" variant="primary" disabled={busy||!roles.length||!title.trim()}>{item?"保存属性":"创建模板"}</Button></div>
    </form>
  </Modal>;
}

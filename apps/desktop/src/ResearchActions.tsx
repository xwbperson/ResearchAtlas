import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowDownToLine, Clipboard, Eye, FileArchive, History, Sparkles } from "lucide-react";
import { errorCode, errorText, exportTask, field, label, request, words, type Item, type List, type ResearchTask,
  type TaskPayload, type TaskPreview, type Template, type TreeEntry } from "./api";
import { Button, Empty, Modal, Pagination, Status } from "./components";
import { ImportBatchHistory } from "./ExchangeHistory";
import { ImportDialog } from "./ImportDialog";
import { locateImportResult } from "./ImportResults";
import { promptDefaults, promptVariables, type PromptContextChoices } from "./PromptTools";
import { treePathLabels } from "./treePaths";

async function readAll(token:string, command:string, fields:Record<string,unknown>={}) {
  const items:Item[]=[];
  let cursor:string|null=null;
  do {
    const page:List<Item>=await request(token,command,{...fields,cursor,limit:200});
    items.push(...page.items);cursor=page.next_cursor;
  } while (cursor);
  return items;
}

export function PromptPreview({token, target, prompt, onClose}: {
  token: string; target?: Item; prompt?: Item; onClose: () => void;
}) {
  const [templates, setTemplates] = useState<Item[]>(prompt ? [prompt] : []);
  const [picked, setPicked] = useState(prompt?.id ?? "");
  const [values, setValues] = useState<Record<string, string>>({});
  const [include, setInclude] = useState(false);
  const [context,setContext]=useState(()=>promptDefaults(prompt));
  const [available,setAvailable]=useState<{sections:Item[];topics:boolean;score:boolean;content:boolean}|null>(null);
  const [tree,setTree]=useState<TreeEntry[]>([]);
  const paths=useMemo(()=>treePathLabels(tree),[tree]);
  const [subjectId,setSubjectId]=useState("");
  const [readingContext,setReadingContext]=useState(false);
  const [included,setIncluded]=useState<string[]>([]);
  const [text, setText] = useState("");
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  const [copyStatus, setCopyStatus] = useState<"copied" | "unavailable" | null>(null);
  const copyAttempt = useRef(0);
  const renderedPrompt = useRef<HTMLTextAreaElement>(null);
  const subject=target??tree.find(({record})=>record.id===subjectId)?.record;
  useEffect(() => {
    if (prompt) return;
    let active = true;
    const role = target ? field(target, "role", target.kind) : "workspace";
    void readAll(token,"prompt list").then(items => {
      if (!active) return;
      const candidates = items.filter(item => words(item, "applicable_to").includes(role));
      candidates.sort((left, right) => label(left).localeCompare(label(right)));
      setTemplates(candidates); setPicked(candidates[0]?.id ?? "");setContext(promptDefaults(candidates[0]));
    }).catch(error => { if (active) setFailure(errorText(error)); });
    return () => { active = false; };
  }, [prompt, target, token]);
  useEffect(()=>{
    if(!prompt||target)return;
    let reading=true;
    void request<TreeEntry[]>(token,"category tree").then(rows=>{if(reading)setTree(rows);})
      .catch(error=>{if(reading)setFailure(errorText(error));});
    return()=>{reading=false;};
  },[token,prompt,target]);
  useEffect(()=>{
    setAvailable(null);
    if(!subject){setReadingContext(false);return;}
    setReadingContext(true);
    let reading=true;
    async function details(item:Item){
      const owner=item.kind==="section"&&item.scope_id
        ?await request<Item>(token,"record get",{id:item.scope_id}):item;
      const role=field(owner,"role",owner.kind);
      const sections=item.kind==="section"?[item]:await readAll(token,"section list",{scope_id:item.id});
      if(reading)setAvailable({sections:sections.filter(section=>section.fields.personal!==true&&!section.deleted_at),
        topics:role==="direction"||role==="topic",score:role==="direction"||role==="topic",
        content:owner.kind==="category"||owner.kind==="topic"||owner.kind==="reference"});
    }
    void details(subject).catch(error=>{if(reading)setFailure(errorText(error));})
      .finally(()=>{if(reading)setReadingContext(false);});
    return()=>{reading=false;};
  },[token,subject]);
  const active = templates.find(template => template.id === picked);
  const definitions=promptVariables(active);

  function resetPreview() {
    copyAttempt.current += 1;
    setText("");
    setIncluded([]);
    setCopyStatus(null);
  }
  function updateContext(patch:Partial<PromptContextChoices>){
    setContext(previous=>({...previous,...patch}));resetPreview();
  }
  async function preview() {
    if (!picked || busy || readingContext) return;
    setFailure(""); resetPreview(); setBusy(true);
    try {
      const response = await request<{text: string;included_context:string[]}>(token, "prompt render", {
        id: picked, target_id: subject?.id ?? null,
        values: Object.fromEntries(Object.entries(values).filter(([, value]) => value.trim())),
        include_constraints: include,
        context:{...context,include_topics:!!available?.topics&&context.include_topics,
          include_content_template:!!available?.content&&context.include_content_template,
          include_score_template:!!available?.score&&context.include_score_template,
          sections:context.sections.filter(id=>available?.sections.some(section=>section.id===id))},
      });
      setText(response.text);setIncluded(response.included_context);
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(false); }
  }
  async function copy() {
    const attempt = ++copyAttempt.current;
    setCopyStatus(null);
    try {
      await navigator.clipboard.writeText(text);
      if (attempt === copyAttempt.current) setCopyStatus("copied");
    } catch {
      const preview = renderedPrompt.current;
      if (attempt !== copyAttempt.current || !preview) return;
      preview.focus();
      preview.select();
      setCopyStatus("unavailable");
    }
  }
  return <Modal title="预览并复制提示词" wide onClose={()=>{if(!busy)onClose();}}>
    <fieldset className="task-options" disabled={busy}>
    {!prompt && <label>模板<select value={picked} onChange={event => {
      setPicked(event.target.value); resetPreview(); setValues({});
      setContext(promptDefaults(templates.find(item=>item.id===event.target.value)));
    }}>
      {!templates.length && <option value="">没有匹配的模板</option>}
      {templates.map(item => <option value={item.id} key={item.id}>{label(item)}</option>)}
    </select></label>}
    {prompt&&!target&&<label>研究对象<select value={subjectId} onChange={event=>{
      setSubjectId(event.target.value);setContext(previous=>({...previous,sections:[]}));resetPreview();
    }}>
      <option value="">工作区或手动填写对象</option>
      {tree.filter(({record})=>words(prompt,"applicable_to").includes(field(record,"role",record.kind))).map(({record})=>
        <option key={record.id} value={record.id}>{paths.get(record.id)??label(record)}</option>)}
    </select></label>}
    <div className="form-columns">{definitions.map(variable => <label key={variable.key}>
      {variable.label ?? variable.key}{variable.required ? "（必填）" : ""}
      {variable.type==="multiline"?<textarea rows={2} value={values[variable.key]??""}
        placeholder={String(variable.default??"")}
        onChange={event=>{setValues(previous=>({...previous,[variable.key]:event.target.value}));resetPreview();}}/>:
        variable.type==="boolean"?<select value={values[variable.key]??""}
          onChange={event=>{setValues(previous=>({...previous,[variable.key]:event.target.value}));resetPreview();}}>
          <option value="">自动或默认值</option><option value="true">是</option><option value="false">否</option>
        </select>:
        <input type={variable.type==="date"?"date":variable.type==="number"?"number":"text"} step={variable.type==="number"?"any":undefined}
          value={values[variable.key] ?? ""} placeholder={variable.key==="target_title"&&subject?label(subject):String(variable.default??"")}
          onChange={event => { setValues(previous => ({ ...previous, [variable.key]: event.target.value })); resetPreview(); }}/>}
      {variable.source&&<small className="muted">来源 · {variable.source}</small>}
    </label>)}</div>
    <label className="check-field"><input type="checkbox" checked={include} onChange={event => {
      setInclude(event.target.checked); resetPreview();
    }}/>带入工作区的个人科研约束</label>
    <details className="task-sections"><summary>选择附带的上下文</summary>
      {readingContext&&<p className="muted" role="status">正在读取可带入的上下文</p>}
      {available?.topics&&<label className="check-field"><input type="checkbox" checked={context.include_topics}
        onChange={event=>updateContext({include_topics:event.target.checked})}/>附上现有选题及 ID</label>}
      {available?.content&&<label className="check-field"><input type="checkbox" checked={context.include_content_template}
        onChange={event=>updateContext({include_content_template:event.target.checked})}/>附上内容模板</label>}
      {available?.score&&<label className="check-field"><input type="checkbox" checked={context.include_score_template}
        onChange={event=>updateContext({include_score_template:event.target.checked})}/>附上评分规则</label>}
      <label className="check-field"><input type="checkbox" checked={context.include_specifications}
        onChange={event=>updateContext({include_specifications:event.target.checked})}/>附上交换包规范</label>
      {available?.sections.map(section=><label key={section.id} className="check-field">
        <input type="checkbox" checked={context.sections.includes(section.id)}
          onChange={event=>updateContext({sections:chooseId(context.sections,section.id,event.target.checked)})}/>带入正文 · {label(section)}
      </label>)}
    </details>
    </fieldset>
    {!!included.length&&<p className="muted">预览已包含 {included.join("、")}</p>}
    {text && <textarea ref={renderedPrompt} className="prompt-preview" value={text} readOnly aria-label="已渲染提示词"/>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {copyStatus === "unavailable" && <p className="form-error" role="alert">未能自动复制。已选中预览全文，请按 Ctrl+C 复制。</p>}
    {copyStatus === "copied" && <p role="status" className="muted">已复制预览中的完整提示词</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={busy}>关闭</Button>
      <Button onClick={() => void preview()} disabled={busy || !picked || readingContext}>生成预览</Button>
      <Button variant="primary" icon={Clipboard} onClick={() => void copy()} disabled={!text}>复制提示词</Button></div>
  </Modal>;
}

function chooseId(current: string[], id: string, include: boolean) {
  return include ? [...current, id] : current.filter(value => value !== id);
}

const TASK_KINDS:Record<string,string>={category:"方向",topic:"选题",section:"调研板块",reference:"参考文献",
  reference_evidence:"文献证据",resource:"科研资源",attachment:"新文献的附件",evaluation:"候选评估",relation:"关联"};
const TASK_RESEARCH_FIELDS: Readonly<Record<string, string>> = {
  title_en: "英文名称", summary: "简介", keywords: "关键词", research_as_of: "调研截止日期",
};

function TaskScopeSummary({payload, showFiles = false}:{payload:TaskPayload; showFiles?:boolean}) {
  const {scope}=payload;
  const kinds=scope.create_rules.map(rule=>TASK_KINDS[rule.kind]??rule.kind);
  const targetFields = scope.update_rules[payload.target.id]?.fields ?? [];
  const sectionCount = Object.keys(scope.update_rules).filter(id => id !== payload.target.id).length;
  return <>
    <dl className="metadata-grid">
      <div><dt>新增范围</dt><dd>{kinds.length?kinds.join("、"):"无新增授权"}</dd></div>
      {targetFields.length > 0 && <div><dt>可更新属性</dt><dd>{targetFields.map(key => TASK_RESEARCH_FIELDS[key] ?? key).join("、")}</dd></div>}
      <div><dt>可更新板块</dt><dd>{sectionCount} 个</dd></div>
      <div><dt>只读资料</dt><dd>{scope.read_only_refs.length} 项</dd></div>
      {scope.topic_limit!==null&&<div><dt>新增选题上限</dt><dd>{scope.topic_limit}</dd></div>}
    </dl>
    <details className="task-sections" open={showFiles || undefined}><summary>任务包文件 · {payload.context_files.length+2} 项</summary>
      <div className="task-context-files">
        <p>task.json · 任务身份及授权</p><p>prompt.md · 渲染后的提示词</p>
        {payload.context_files.map(file=><p key={file.path} title={file.sha256}>
          {file.path} · {file.size_bytes.toLocaleString()} 字节</p>)}
      </div>
    </details>
  </>;
}

export function TaskDialog({ token, target, epoch, onClose, onChanged, onApplyTemplate }: {
  token: string; target: Item; epoch: number; onClose: () => void; onChanged: () => void;
  onApplyTemplate: (preferredSectionKey: string) => void;
}) {
  const role = field(target, "role", target.kind);
  const [sections, setSections] = useState<Item[] | null>(null);
  const [sectionAttempt, setSectionAttempt] = useState(0);
  const [sectionFailure, setSectionFailure] = useState("");
  const [materials, setMaterials] = useState<{ item: Item; sources: Set<string> }[] | null>(null);
  const [materialAttempt, setMaterialAttempt] = useState(0);
  const [materialFailure, setMaterialFailure] = useState("");
  const [scoreTemplates, setScoreTemplates] = useState<Template[] | null>(null);
  const [scoreTemplateFailure, setScoreTemplateFailure] = useState("");
  const [scoreTemplateAttempt, setScoreTemplateAttempt] = useState(0);
  const [scoreOptions, setScoreOptions] = useState({direction:"", topic:""});
  const taskTypes = role === "topic" ? ["具体选题调研", "研究方案与创新点分析", "补充文献", "重新评估"] :
    role === "branch" ? ["科研方向探索", "领域文献调研"] : ["方向调研", "具体选题挖掘", "方向前沿更新", "补充文献", "重新评估"];
  const [taskType, setTaskType] = useState(taskTypes[0]);
  const [options, setOptions] = useState({
    create_topics: role === "direction", create_directions: role === "branch",
    topic_markdown: false, include_references: false, include_reference_attachments: false, include_resources: false, include_evaluations: false, include_constraints: false,
  });
  const [limit, setLimit] = useState("5");
  const [authorizedFields, setAuthorizedFields] = useState<string[]>([]);
  const [sectionSelection, setSectionSelection] = useState<string[] | null>([]);
  const [providedSections, setProvidedSections] = useState<string[]>([]);
  const [providedMaterials, setProvidedMaterials] = useState<string[]>([]);
  const [reviewed, setReviewed] = useState<TaskPreview | null>(null);
  const [task, setTask] = useState<ResearchTask | null>(null);
  const [busy, setBusy] = useState("");
  const [failure, setFailure] = useState("");
  const [note, setNote] = useState("");
  const frontier = sections?.find(item => field(item, "key") === "frontier");
  const authorizedSections = sectionSelection ?? (frontier ? [frontier.id] : []);
  const needsFrontier = taskType === "方向前沿更新" && !frontier;
  const waitingForFrontier = sectionSelection === null && !sections && !sectionFailure;
  const newTopics=options.create_topics&&(role==="direction"||options.create_directions);
  const canEvaluate = role !== "branch" || options.create_directions;
  const includeEvaluations = canEvaluate && options.include_evaluations;
  const scoreRoles = ([
    ["direction", "方向评分模板", role === "direction" || options.create_directions],
    ["topic", "具体选题评分模板", role === "topic" || newTopics],
  ] as const).filter(([, , applicable]) => applicable);
  const scoreBindings = Object.fromEntries((includeEvaluations ? scoreRoles : []).flatMap(([scoreRole]) => {
    const template = scoreTemplates?.find(item => `${item.id}/${item.version}` === scoreOptions[scoreRole]);
    return template ? [[scoreRole, {id:template.id, version:template.version}]] : [];
  }));
  const hasAuthority = options.create_topics || options.create_directions || options.include_references || options.include_resources
    || includeEvaluations || authorizedFields.length > 0 || authorizedSections.length > 0;
  const max=newTopics&&limit.trim()?Number(limit):null;
  const payload={...options,target_id:target.id,task_type:taskType,create_topics:newTopics,
    include_evaluations:includeEvaluations,score_templates:scoreBindings,
    topic_markdown:options.topic_markdown&&(newTopics||options.create_directions),
    topic_limit:max,update_target_fields:authorizedFields,update_sections:authorizedSections,
    context_sections:providedSections,read_only_refs:providedMaterials};
  useEffect(() => {
    if (task) return;
    let active = true;
    setSectionFailure("");
    void readAll(token,"section list",{scope_id:target.id}).then(items => {
      if (!active) return;
      const eligible = items.filter(item => item.fields.personal !== true)
        .sort((left, right) => Number(left.fields.sort_order ?? 0) - Number(right.fields.sort_order ?? 0));
      const ids = new Set(eligible.map(item => item.id));
      setSections(eligible);
      setSectionSelection(current => current?.filter(id => ids.has(id)) ?? null);
      setProvidedSections(current => current.filter(id => ids.has(id)));
    }).catch(error => { if (active) setSectionFailure(errorText(error)); });
    return () => { active = false; };
  }, [target.id, task, token, epoch, sectionAttempt]);
  useEffect(() => {
    if (!includeEvaluations || task) return;
    let active = true;
    setScoreTemplateFailure("");
    void request<Template[]>(token, "template list").then(items => {
      if (active) setScoreTemplates(items.filter(item => item.kind === "score"));
    }).catch(error => { if (active) setScoreTemplateFailure(errorText(error)); });
    return () => { active = false; };
  }, [includeEvaluations, task, token, scoreTemplateAttempt]);
  useEffect(() => {
    if (!materialAttempt || task) return;
    let active = true;
    setMaterialFailure("");
    async function loadMaterials() {
      type Link = { to: Item; owner: Item; owner_path: string[] };
      const unique = new Map<string, { item: Item; sources: Set<string> }>();
      let cursor: string | null = null;
      let revision: number | null = null;
      do {
        const page: List<Link> & { workspace_revision: number } = await request(token, "relation materials", {
          owner_id: target.id, to_types: ["reference", "resource"], cursor, limit: 200,
        });
        if (!active) return;
        if (revision !== null && revision !== page.workspace_revision) {
          throw new Error("工作区在读取期间发生变化，请重新读取资料。");
        }
        revision = page.workspace_revision;
        cursor = page.next_cursor;
        for (const { to, owner, owner_path } of page.items) {
          if (owner.kind === "section" && owner.fields.personal === true) continue;
          const material = unique.get(to.id) ?? { item: to, sources: new Set<string>() };
          material.sources.add(owner_path.join(" / "));
          unique.set(to.id, material);
        }
      } while (cursor);
      setMaterials([...unique.values()].sort((a, b) => label(a.item).localeCompare(label(b.item), "zh-CN")));
    }
    void loadMaterials().catch(error => { if (active) setMaterialFailure(errorText(error)); });
    return () => { active = false; };
  }, [materialAttempt, target.id, task, token]);
  function chooseType(type:string) {
    setTaskType(type);
    setOptions(previous=>({...previous,
      create_topics:role==="direction"&&(type==="方向调研"||type==="具体选题挖掘"),
      create_directions:type==="科研方向探索",
      include_evaluations:type==="重新评估",
      include_references:type==="补充文献"||type==="领域文献调研",
      include_resources:false,include_reference_attachments:false,topic_markdown:false,
    }));
    setAuthorizedFields([]);
    setSectionSelection(type === "方向前沿更新" ? null : []);
  }
  async function prepareTask(register: boolean) {
    if (busy || !hasAuthority || waitingForFrontier) return;
    setFailure(""); setNote("");
    if (max !== null && (!Number.isInteger(max) || max < 1 || max > 1000)) {
      setFailure("新增选题上限应为 1 到 1000 的整数。"); return;
    }
    setBusy(register ? "正在登记调研任务" : "正在生成任务预览");
    let checked = reviewed;
    try {
      checked ??= await request<TaskPreview>(token, "task preview", { ...payload, operation_id: crypto.randomUUID() });
      if (!register) {
        setReviewed(checked);
        return;
      }
      const result = await request<ResearchTask>(token, "task create", {
        ...payload, operation_id: checked.operation_id, plan: checked.plan,
      });
      setTask(result); setReviewed(null); onChanged();
    } catch (error) {
      // Reuse the operation ID if registration succeeded before the response failed.
      setReviewed(errorCode(error) === "PLAN_STALE" ? null : checked);
      setFailure(errorText(error));
    } finally { setBusy(""); }
  }
  async function publish() {
    if (!task) return;
    setBusy("正在导出原任务"); setFailure(""); setNote("");
    try {
      const result = await exportTask(token, task.payload.task_id);
      if (result) { setTask(result); setNote("任务包已保存。"); }
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(""); }
  }
  return <Modal title={"生成调研任务 · " + label(target)} wide onClose={() => { if (!busy) onClose(); }}>
    {task ? <>
      <Status>任务已登记</Status>
      <TaskScopeSummary payload={task.payload}/>
      <textarea className="prompt-preview" value={task.prompt} readOnly aria-label="调研任务提示词"/>
      {task.output_path && <p className="output-result">{task.output_path}</p>}
    </> : reviewed ? <>
      <Status>任务尚未登记</Status>
      <TaskScopeSummary payload={reviewed.payload} showFiles/>
      <textarea className="prompt-preview" value={reviewed.prompt} readOnly aria-label="待登记任务的提示词预览"/>
    </> : <>
      <fieldset className="task-options" disabled={!!busy}>
      <p className="quiet-note">任务包会带上当前对象的简介、关键词、分类路径和直属子节点清单。板块正文与文献可按需选取。</p>
      <label>任务类型<select value={taskType} onChange={event => chooseType(event.target.value)}>
        {taskTypes.map(type => <option key={type}>{type}</option>)}
      </select></label>
      <div className="export-options">
        {([
          ["create_directions", "新增下属方向", role === "branch"],
          ["create_topics", "新增候选选题", role === "direction" || options.create_directions],
          ["topic_markdown", "填充新对象的调研板块", options.create_topics || options.create_directions],
          ["include_references", "补充文献、引用和证据", true],
          ["include_reference_attachments", "允许新文献附带文件", options.include_references],
          ["include_resources", "补充科研资源", true],
          ["include_evaluations", "生成候选评估", canEvaluate],
          ["include_constraints", "附上个人科研约束", true],
        ] as const).filter(([, , enabled]) => enabled).map(([key, title]) =>
          <label key={key} className="check-field"><input type="checkbox" checked={options[key]}
            onChange={event => setOptions(current => ({ ...current, [key]: event.target.checked,
              ...(key === "create_directions" && !event.target.checked ? {create_topics:false} : {}),
              ...(key === "include_references" && !event.target.checked ? {include_reference_attachments:false} : {}),
            }))}/>{title}</label>)}
      </div>
      {includeEvaluations && <div className="form-columns">
        {scoreRoles.map(([scoreRole, title]) => <label key={scoreRole}>{title}
          <select value={scoreOptions[scoreRole]} onChange={event => setScoreOptions(current => ({...current, [scoreRole]:event.target.value}))}>
            <option value="">内置默认版本</option>
            {scoreTemplates?.filter(template => template.applicable_to.includes(scoreRole)).map(template =>
              <option key={`${template.id}/${template.version}`} value={`${template.id}/${template.version}`}>{template.title} · v{template.version}</option>)}
          </select>
        </label>)}
        {!scoreTemplates && !scoreTemplateFailure && <p className="muted" role="status">正在读取评分模板</p>}
        {scoreTemplateFailure && <div className="inline-actions">
          <span className="form-error" role="alert">{scoreTemplateFailure}</span>
          <Button onClick={() => setScoreTemplateAttempt(attempt => attempt + 1)}>重新读取评分模板</Button>
        </div>}
      </div>}
      {options.include_reference_attachments && <p className="quiet-note">附件仅随本次新建的文献导入。复用已有文献时保留已有附件；需要带入新附件可选择另建文献。</p>}
      {options.create_topics && <label>新增选题上限<input type="number" min="1" max="1000" value={limit} onChange={event => setLimit(event.target.value)}/></label>}
      {(role === "direction" || role === "topic") && <details className="task-sections">
        <summary>允许更新当前{role === "direction" ? "方向" : "选题"}的属性{authorizedFields.length > 0 && ` · 已选 ${authorizedFields.length} 项`}</summary>
        <div>{Object.entries(TASK_RESEARCH_FIELDS).map(([key, title]) => <label key={key} className="check-field">
          <input type="checkbox" checked={authorizedFields.includes(key)}
            onChange={event => setAuthorizedFields(current => chooseId(current, key, event.target.checked))}/>{title}
        </label>)}</div>
      </details>}
      {sectionFailure ? <div className="task-sections">
        <p className="form-error" role="alert">{sectionFailure}</p>
        <Button onClick={() => setSectionAttempt(attempt => attempt + 1)}>重新读取板块</Button>
      </div> : !sections ? <p className="muted" role="status">正在读取可授权的板块</p> : null}
      {!sectionFailure && sections && role === "direction" && (!sections.length || needsFrontier) && <div className="quiet-note">
        <p>{needsFrontier ? "此方向还没有可更新的前沿进展板块。" : "此方向还没有可更新的调研板块。"}应用模板后可继续选择要回写的板块。</p>
        <Button onClick={() => onApplyTemplate(needsFrontier ? "frontier" : "overview")}>应用内容模板</Button>
      </div>}
      {!!sections?.length && <details className="task-sections"><summary>选择现有板块的授权与上下文{authorizedSections.length > 0 && ` · 允许更新 ${authorizedSections.length} 项`}</summary>
        <div>{sections.map(item => <div className="task-section-row" key={item.id}>
          <span>{label(item)}</span>
          <label className="check-field"><input type="checkbox" checked={authorizedSections.includes(item.id)}
            onChange={event => setSectionSelection(chooseId(authorizedSections, item.id, event.target.checked))}/>允许更新</label>
          <label className="check-field"><input type="checkbox" checked={providedSections.includes(item.id)}
            onChange={event => setProvidedSections(current => chooseId(current,item.id,event.target.checked))}/>附上正文</label>
        </div>)}</div>
      </details>}
      <details className="task-sections" onToggle={event => {
        if (event.currentTarget.open) setMaterialAttempt(attempt => attempt || 1);
      }}>
        <summary>附上现有关联的文献与资源{providedMaterials.length > 0 && ` · 已选 ${providedMaterials.length} 项`}</summary>
        {materialFailure ? <>
          <p className="form-error" role="alert">{materialFailure}</p>
          <Button onClick={() => setMaterialAttempt(attempt => attempt + 1)}>重新读取资料</Button>
        </> : !materials ? <p className="muted" role="status">正在读取关联资料</p>
          : !materials.length ? <p className="muted">没有可附带的关联资料</p>
          : <div>{materials.map(({ item, sources }) => <label key={item.id} className="check-field">
            <input type="checkbox" checked={providedMaterials.includes(item.id)}
              onChange={event => setProvidedMaterials(current => chooseId(current, item.id, event.target.checked))}/>
            <span>{label(item)}<br/><small className="muted">{[...sources].join("、")}</small></span>
          </label>)}</div>}
      </details>
      </fieldset>
    </>}
    {busy && <p role="status" className="quiet-note">{busy}</p>}
    {failure && <p role="alert" className="form-error">{failure}</p>}
    {note && <p role="status" className="muted">{note}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={Boolean(busy)}>关闭</Button>
      {task ? <>
        <Button icon={Clipboard} onClick={() => void navigator.clipboard.writeText(task.prompt)
          .then(() => setNote("已复制任务提示词")).catch(error => setFailure(errorText(error)))}>复制提示词</Button>
        <Button icon={FileArchive} variant="primary" onClick={() => void publish()} disabled={Boolean(busy)}>导出任务包</Button>
      </> : <>
        {reviewed ? <Button onClick={() => { setReviewed(null); setFailure(""); }} disabled={Boolean(busy)}>返回设置</Button>
          : <Button icon={Eye} onClick={() => void prepareTask(false)} disabled={Boolean(busy) || !hasAuthority || waitingForFrontier}>预览任务</Button>}
        <Button icon={Sparkles} variant="primary" onClick={() => void prepareTask(true)} disabled={Boolean(busy) || !hasAuthority || waitingForFrontier}>登记任务</Button>
      </>}
    </div>
  </Modal>;
}

interface TaskHistoryRow {
  task_id: string;
  target_title: string;
  task_type: string;
  created_at: string;
  status: ResearchTask["status"];
  return_count: number;
}

export function TaskHistory({token, tree, onClose, onChanged,onOpenTarget}: {
  token: string; tree: TreeEntry[]; onClose: () => void; onChanged: () => void;
  onOpenTarget:(item:Item,revealArchived?:boolean)=>Promise<boolean>;
}) {
  const [page, setPage] = useState<List<TaskHistoryRow> | null>(null);
  const [cursors, setCursors] = useState<(string | null)[]>([null]);
  const [selected, setSelected] = useState<string | null>(null);
  const [target, setTarget] = useState<ResearchTask | null>(null);
  const [returning, setReturning] = useState<string | null>(null);
  const [returnBatch, setReturnBatch] = useState<string | null>(null);
  const [returnPage, setReturnPage] = useState(0);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const [listFailure, setListFailure] = useState("");
  const [note, setNote] = useState("");
  const [filter,setFilter]=useState("");
  const [statusFilter,setStatusFilter]=useState("");
  const [attempt,setAttempt]=useState(0);
  const cursor = cursors.at(-1);
  const returnPageSize = 20;
  const returnPages = Math.max(1,Math.ceil((target?.returns.length ?? 0)/returnPageSize));
  const returnIndex = Math.min(returnPage,returnPages-1);
  useEffect(() => {
    let active = true;
    setPage(null); setListFailure("");
    void request<List<TaskHistoryRow>>(token, "task history", {
      query: filter, status: statusFilter || null, cursor: cursor ?? null,
    }).then(result => { if (active) setPage(result); })
      .catch(error => { if (active) setListFailure(errorText(error)); });
    return () => { active = false; };
  }, [token, attempt, cursor, filter, statusFilter]);
  useEffect(() => {
    if (!selected) return;
    let active = true;
    setTarget(null); setFailure("");
    void request<ResearchTask>(token, "task get", { id: selected })
      .then(task => { if (active) setTarget(task); })
      .catch(error => { if (active) setFailure(errorText(error)); });
    return () => { active = false; };
  }, [token, selected, attempt]);
  async function openTarget(){
    if(!target||busy)return;
    setFailure("");setBusy(true);
    try{
      const {record,archived}=await locateImportResult(token,target.payload.target.id);
      if(await onOpenTarget(record,archived))onClose();
    }catch(error){setFailure(errorText(error));}
    finally{setBusy(false);}
  }
  function refreshHistory() {
    onChanged();setAttempt(value => value + 1);
  }
  async function update(action: "close" | "cancel" | "export") {
    if (!target) return;
    setBusy(true); setFailure(""); setNote("");
    const id = target.payload.task_id;
    try {
      if (action === "export") {
        const result = await exportTask(token, id);
        if (result) setNote("任务包已保存。");
      } else {
        await request(token, "task " + action, { id });
        setNote(action === "close" ? "任务已关闭" : "任务已取消");
        onChanged();
      }
      setAttempt(value => value + 1);
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(false); }
  }
  return <>
    <Modal title="调研任务历史" wide onClose={() => { if (!busy) onClose(); }}>
      <div className="form-columns">
        <label>查找任务<input type="search" value={filter} onChange={event=>{setFilter(event.target.value); setCursors([null]);}} placeholder="对象、任务类型或任务 ID"/></label>
        <label>状态<select value={statusFilter} onChange={event=>{setStatusFilter(event.target.value); setCursors([null]);}}>
          <option value="">全部</option><option value="open">开放</option><option value="closed">关闭</option><option value="cancelled">取消</option>
        </select></label>
      </div>
      <div className="task-list">
        {page?.items.map(item => <button key={item.task_id} className={"recent-row" + (selected === item.task_id ? " selected" : "")}
          type="button" disabled={busy} onClick={() => {setSelected(item.task_id);setReturnPage(0);setNote("");}}>
          <History size={16}/><span><strong>{item.target_title} · {item.task_type}</strong>
            <small>{new Date(item.created_at).toLocaleString()} · 已回写 {item.return_count} 批</small></span>
          <Status state={item.status === "open" ? "" : "pending"}>{item.status === "open" ? "开放" : item.status === "closed" ? "关闭" : "取消"}</Status>
        </button>)}
        {!page&&!listFailure&&<p role="status" className="muted">正在读取调研任务</p>}
        {page?.items.length === 0 && <Empty icon={History} title={filter.trim() || statusFilter || cursor ? "此页没有符合条件的任务" : "还没有结构化调研任务"}/>}
      </div>
      {(cursors.length > 1 || page?.next_cursor) && <div className="page-actions">
        <Button disabled={busy || cursors.length === 1} onClick={() => setCursors(items => items.slice(0, -1))}>上一页</Button>
        <span className="muted">第 {cursors.length} 页</span>
        <Button disabled={busy || !page?.next_cursor} onClick={() => {
          if (page?.next_cursor) setCursors([...cursors, page.next_cursor]);
        }}>下一页</Button>
      </div>}
      {selected && !target && !failure && <p role="status" className="muted">正在读取任务详情</p>}
      {target && target.payload.task_id === selected && <>
        <dl className="metadata-grid">
          <div><dt>任务 ID</dt><dd>{target.payload.task_id}</dd></div>
          <div><dt>创建时间</dt><dd>{new Date(target.payload.created_at).toLocaleString()}</dd></div>
          <div><dt>最近输出</dt><dd>{target.output_status==="exported"?"已导出":target.output_status==="failed"?"导出失败":"尚未导出"}
            {target.output_path&&<div className="muted">{target.output_path}</div>}</dd></div>
        </dl>
        <TaskScopeSummary payload={target.payload}/>
        {target.returns.length>0&&<details className="task-sections"><summary>成功回写批次 · {target.returns.length} 批</summary>
          <ul>{target.returns.slice(returnIndex*returnPageSize,(returnIndex+1)*returnPageSize).map(id=>
            <li key={id} className="diagnostic-row"><code>{id}</code>
              <Button icon={Eye} disabled={busy} onClick={()=>setReturnBatch(id)} aria-label={`查看回写批次 ${id}`}>查看结果</Button>
            </li>)}</ul>
          <Pagination page={returnIndex} pages={returnPages} label="回写批次分页" disabled={busy} onChange={setReturnPage}/>
        </details>}
        <textarea className="prompt-preview" value={target.prompt} readOnly aria-label="历史任务提示词"/>
        <div className="page-actions">
          <Button onClick={()=>void openTarget()} disabled={busy}>定位原对象</Button>
          <Button icon={Clipboard} onClick={() => void navigator.clipboard.writeText(target.prompt)
            .then(() => setNote("已复制任务提示词")).catch(error => setFailure(errorText(error)))}>复制提示词</Button>
          <Button icon={FileArchive} onClick={() => void update("export")} disabled={busy}>再次导出</Button>
          {target.status === "open" && <>
            <Button onClick={() => void update("close")} disabled={busy}>关闭任务</Button>
            <Button onClick={() => void update("cancel")} disabled={busy}>取消任务</Button>
            <Button icon={ArrowDownToLine} variant="primary" onClick={() => setReturning(target.payload.task_id)}>回写结果</Button>
          </>}
        </div>
      </>}
      {listFailure && <p className="form-error" role="alert">{listFailure}</p>}
      {failure && <p className="form-error" role="alert">{failure}</p>}
      {(listFailure || (selected && !target && failure)) && <Button onClick={()=>setAttempt(value=>value+1)}>重试读取任务</Button>}
      {note && <p className="quiet-note" role="status">{note}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>关闭窗口</Button></div>
    </Modal>
    {returnBatch && <ImportBatchHistory operationId={returnBatch} token={token} onClose={()=>setReturnBatch(null)}
      onChanged={refreshHistory} onOpenItem={async (item,archived)=>{
        if (!await onOpenTarget(item,archived)) return false;
        onClose();return true;
      }}/>}
    {returning && <ImportDialog token={token} tree={tree} expectedTaskId={returning} onClose={() => setReturning(null)}
      onChanged={refreshHistory}
      onOpen={async (item,archived)=>{if(await onOpenTarget(item,archived))onClose();}}/>}
  </>;
}

import { useEffect, useState } from "react";
import { ArrowDownToLine, Clipboard, FileArchive, History, Sparkles } from "lucide-react";
import { errorText, exportTask, field, label, request, words, type Item, type List, type ResearchTask, type TreeEntry } from "./api";
import { Button, Empty, Modal, Status } from "./components";
import { ImportDialog } from "./ImportDialog";

interface Variable { key: string; label?: string; required?: boolean }

export function PromptPreview({token, target, prompt, onClose}: {
  token: string; target?: Item; prompt?: Item; onClose: () => void;
}) {
  const [templates, setTemplates] = useState<Item[]>(prompt ? [prompt] : []);
  const [picked, setPicked] = useState(prompt?.id ?? "");
  const [values, setValues] = useState<Record<string, string>>({});
  const [include, setInclude] = useState(false);
  const [text, setText] = useState("");
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (prompt) return;
    let active = true;
    const role = target ? field(target, "role", target.kind) : "workspace";
    void request<List<Item>>(token, "prompt list", { limit: 1000 }).then(page => {
      if (!active) return;
      const candidates = page.items.filter(item => words(item, "applicable_to").includes(role));
      candidates.sort((left, right) => label(left).localeCompare(label(right)));
      setTemplates(candidates); setPicked(candidates[0]?.id ?? "");
    }).catch(error => { if (active) setFailure(errorText(error)); });
    return () => { active = false; };
  }, [prompt, target, token]);
  const active = templates.find(template => template.id === picked);
  const definitions = Array.isArray(active?.fields.variables)
    ? active.fields.variables.filter((value): value is Variable =>
      value !== null && typeof value === "object" && "key" in value && typeof value.key === "string")
    : [];

  function resetPreview() { setText(""); setCopied(false); }
  async function preview() {
    if (!picked) return;
    setFailure(""); resetPreview(); setBusy(true);
    try {
      const response = await request<{text: string}>(token, "prompt render", {
        id: picked, target_id: target?.id ?? null,
        values: Object.fromEntries(Object.entries(values).filter(([, value]) => value.trim())),
        include_constraints: include,
      });
      setText(response.text);
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(false); }
  }
  async function copy() {
    try { await navigator.clipboard.writeText(text); setCopied(true); }
    catch (error) { setFailure(errorText(error)); }
  }
  return <Modal title="预览并复制提示词" wide onClose={onClose}>
    {!prompt && <label>模板<select value={picked} onChange={event => {
      setPicked(event.target.value); resetPreview(); setValues({});
    }}>
      {!templates.length && <option value="">没有匹配的模板</option>}
      {templates.map(item => <option value={item.id} key={item.id}>{label(item)}</option>)}
    </select></label>}
    <div className="form-columns">{definitions.map(variable => <label key={variable.key}>
      {variable.label ?? variable.key}{variable.required ? "（必填）" : ""}
      <input value={values[variable.key] ?? ""} placeholder={variable.key === "target_title" && target ? label(target) : undefined}
        onChange={event => { setValues(previous => ({ ...previous, [variable.key]: event.target.value })); resetPreview(); }}/>
    </label>)}</div>
    <label className="check-field"><input type="checkbox" checked={include} onChange={event => {
      setInclude(event.target.checked); resetPreview();
    }}/>带入工作区的个人科研约束</label>
    {text && <textarea className="prompt-preview" value={text} readOnly aria-label="已渲染提示词"/>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {copied && <p role="status" className="muted">已复制预览中的完整提示词</p>}
    <div className="modal-actions"><Button onClick={onClose}>关闭</Button>
      <Button onClick={() => void preview()} disabled={busy || !picked}>生成预览</Button>
      <Button variant="primary" icon={Clipboard} onClick={() => void copy()} disabled={!text}>复制提示词</Button></div>
  </Modal>;
}

function chooseId(current: string[], id: string, include: boolean) {
  return include ? [...current, id] : current.filter(value => value !== id);
}

export function TaskDialog({ token, target, onClose, onChanged }: {
  token: string; target: Item; onClose: () => void; onChanged: () => void;
}) {
  const role = field(target, "role", target.kind);
  const [sections, setSections] = useState<Item[]>([]);
  const [materials, setMaterials] = useState<Item[]>([]);
  const taskTypes = role === "topic" ? ["具体选题调研", "研究方案与创新点分析", "补充文献", "重新评估"] :
    role === "branch" ? ["科研方向探索", "领域文献调研"] : ["方向调研", "具体选题挖掘", "方向前沿更新", "补充文献", "重新评估"];
  const [taskType, setTaskType] = useState(taskTypes[0]);
  const [options, setOptions] = useState({
    create_topics: role === "direction", create_directions: role === "branch",
    topic_markdown: false, include_references: false, include_resources: false, include_evaluations: false, include_constraints: false,
  });
  const [limit, setLimit] = useState("5");
  const [authorizedSections, setAuthorizedSections] = useState<string[]>([]);
  const [providedSections, setProvidedSections] = useState<string[]>([]);
  const [providedMaterials, setProvidedMaterials] = useState<string[]>([]);
  const [task, setTask] = useState<ResearchTask | null>(null);
  const [busy, setBusy] = useState("");
  const [failure, setFailure] = useState("");
  const [note, setNote] = useState("");
  const hasAuthority = options.create_topics || options.create_directions || options.include_references || options.include_resources
    || options.include_evaluations || authorizedSections.length > 0;
  useEffect(() => {
    if (task) return;
    let active = true;
    void request<List<Item>>(token, "section list", { scope_id: target.id, limit: 1000 }).then(page => {
      if (active) setSections(page.items.filter(item => item.fields.personal !== true)
        .sort((left, right) => Number(left.fields.sort_order ?? 0) - Number(right.fields.sort_order ?? 0)));
    }).catch(error => { if (active) setFailure(errorText(error)); });
    void request<List<Item>>(token, "relation list", { scope_id: target.id, limit: 1000 }).then(page => {
      const ids = new Set(page.items.filter(link => ["reference_link", "resource_link"].includes(field(link, "relation_type")))
        .map(link => field(link, "to_id")));
      return Promise.all([...ids].map(id => request<Item>(token, "record get", { id })));
    }).then(items => {
      if (active) setMaterials(items.filter(item => item.deleted_at === null)
        .sort((left, right) => label(left).localeCompare(label(right))));
    }).catch(error => { if (active) setFailure(errorText(error)); });
    return () => { active = false; };
  }, [target.id, task, token]);
  async function create() {
    setBusy("正在登记调研任务"); setFailure(""); setNote("");
    const max = options.create_topics && limit.trim() ? Number(limit) : null;
    if (max !== null && (!Number.isInteger(max) || max < 1 || max > 1000)) {
      setFailure("新增选题上限应为 1 到 1000 的整数。"); setBusy(""); return;
    }
    try {
      const result = await request<ResearchTask>(token, "task create", {
        ...options, target_id: target.id, task_type: taskType,
        topic_limit: max, update_sections: authorizedSections, context_sections: providedSections,
        read_only_refs: providedMaterials,
      });
      setTask(result); onChanged();
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(""); }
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
      <textarea className="prompt-preview" value={task.prompt} readOnly aria-label="调研任务提示词"/>
      {task.output_path && <p className="output-result">{task.output_path}</p>}
    </> : <>
      <label>任务类型<select value={taskType} onChange={event => setTaskType(event.target.value)}>
        {taskTypes.map(type => <option key={type}>{type}</option>)}
      </select></label>
      <div className="export-options">
        {([
          ["create_directions", "新增下属方向", role === "branch"],
          ["create_topics", "新增候选选题", role === "direction" || options.create_directions],
          ["topic_markdown", "填充新对象的调研板块", options.create_topics || options.create_directions],
          ["include_references", "补充文献、引用和证据", true],
          ["include_resources", "补充科研资源", true],
          ["include_evaluations", "生成候选评估", role !== "branch"],
          ["include_constraints", "附上个人科研约束", true],
        ] as const).filter(([, , enabled]) => enabled).map(([key, title]) =>
          <label key={key} className="check-field"><input type="checkbox" checked={options[key]}
            onChange={event => setOptions(current => ({ ...current, [key]: event.target.checked,
              ...(key === "create_directions" && !event.target.checked ? {create_topics:false} : {}),
            }))}/>{title}</label>)}
      </div>
      {options.create_topics && <label>新增选题上限<input type="number" min="1" max="1000" value={limit} onChange={event => setLimit(event.target.value)}/></label>}
      {!!sections.length && <details className="task-sections"><summary>选择现有板块的授权与上下文</summary>
        <div>{sections.map(item => <div className="task-section-row" key={item.id}>
          <span>{label(item)}</span>
          <label className="check-field"><input type="checkbox" checked={authorizedSections.includes(item.id)}
            onChange={event => setAuthorizedSections(current => chooseId(current,item.id,event.target.checked))}/>允许更新</label>
          <label className="check-field"><input type="checkbox" checked={providedSections.includes(item.id)}
            onChange={event => setProvidedSections(current => chooseId(current,item.id,event.target.checked))}/>附上正文</label>
        </div>)}</div>
      </details>}
      {!!materials.length && <details className="task-sections"><summary>附上现有关联的文献与资源</summary>
        {materials.map(item => <label key={item.id} className="check-field"><input type="checkbox" checked={providedMaterials.includes(item.id)}
          onChange={event => setProvidedMaterials(current => chooseId(current, item.id, event.target.checked))}/>{label(item)}</label>)}
      </details>}
    </>}
    {busy && <p role="status" className="quiet-note">{busy}</p>}
    {failure && <p role="alert" className="form-error">{failure}</p>}
    {note && <p role="status" className="muted">{note}</p>}
    <div className="modal-actions"><Button onClick={onClose} disabled={Boolean(busy)}>关闭</Button>
      {task ? <>
        <Button icon={Clipboard} onClick={() => void navigator.clipboard.writeText(task.prompt)
          .then(() => setNote("已复制任务提示词")).catch(error => setFailure(errorText(error)))}>复制提示词</Button>
        <Button icon={FileArchive} variant="primary" onClick={() => void publish()} disabled={Boolean(busy)}>导出任务包</Button>
      </> : <Button icon={Sparkles} variant="primary" onClick={() => void create()} disabled={Boolean(busy) || !hasAuthority}>登记并预览</Button>}
    </div>
  </Modal>;
}

export function TaskHistory({token, tree, onClose, onChanged}: {token: string; tree: TreeEntry[]; onClose: () => void; onChanged: () => void}) {
  const [tasks, setTasks] = useState<ResearchTask[] | null>(null);
  const [target, setTarget] = useState<ResearchTask | null>(null);
  const [returning, setReturning] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const [note, setNote] = useState("");
  async function reload() {
    const current = await request<ResearchTask[]>(token, "task list");
    setTasks(current);
    setTarget(previous => current.find(item => item.payload.task_id === previous?.payload.task_id) ?? previous);
  }
  useEffect(() => {
    let active = true;
    void request<ResearchTask[]>(token, "task list")
      .then(items => { if (active) setTasks(items); }).catch(error => { if (active) setFailure(errorText(error)); });
    return () => { active = false; };
  }, [token]);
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
      await reload();
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(false); }
  }
  return <>
    <Modal title="调研任务历史" wide onClose={() => { if (!busy) onClose(); }}>
      <div className="task-list">
        {tasks?.map(item => <button key={item.payload.task_id} className={"recent-row" + (target?.payload.task_id === item.payload.task_id ? " selected" : "")}
          type="button" onClick={() => {setTarget(item); setNote("");}}>
          <History size={16}/><span><strong>{item.payload.target.title} · {item.payload.task_type}</strong>
            <small>{new Date(item.payload.created_at).toLocaleString()} · 已回写 {item.returns.length} 批</small></span>
          <Status state={item.status === "open" ? "" : "pending"}>{item.status === "open" ? "开放" : item.status === "closed" ? "关闭" : "取消"}</Status>
        </button>)}
        {tasks?.length === 0 && <Empty icon={History} title="还没有结构化调研任务"/>}
      </div>
      {target && <>
        <textarea className="prompt-preview" value={target.prompt} readOnly aria-label="历史任务提示词"/>
        <div className="page-actions">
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
      {failure && <p className="form-error" role="alert">{failure}</p>}
      {note && <p className="quiet-note" role="status">{note}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>关闭窗口</Button></div>
    </Modal>
    {returning && <ImportDialog token={token} tree={tree} expectedTaskId={returning} onClose={() => setReturning(null)}
      onChanged={() => { onChanged(); void reload().catch(error => setFailure(errorText(error))); }}/>}
  </>;
}

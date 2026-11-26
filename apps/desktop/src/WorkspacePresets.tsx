import { useState, type ReactNode } from "react";
import { Button } from "./components";

export interface Preset<T> {
  name: string;
  value: T;
}

export function workspacePresetKey(workspaceId: string, kind: "evaluation" | "export") {
  return `researchatlas.presets.v1.${workspaceId}.${kind}`;
}

export function readPresets<T>(storage: Pick<Storage, "getItem">, key: string): Preset<T>[] {
  const raw = storage.getItem(key);
  if (!raw) return [];
  const rows: unknown = JSON.parse(raw);
  if (!Array.isArray(rows) || rows.some(row => !row || typeof row.name !== "string"
    || !row.name.trim() || !row.value || typeof row.value !== "object")) {
    throw new Error("预设数据格式无效");
  }
  return rows;
}

export function changePreset<T>(presets: Preset<T>[], name: string, value: T, previous?: string) {
  const cleanName = name.trim();
  if (!cleanName) throw new Error("请输入预设名称");
  const normalizedName = cleanName.normalize("NFKC").toLocaleLowerCase();
  if (presets.some(preset => preset.name !== previous
    && preset.name.normalize("NFKC").toLocaleLowerCase() === normalizedName)) {
    throw new Error("这个预设名称已存在");
  }
  const next = [...presets];
  const index = previous === undefined ? -1 : next.findIndex(preset => preset.name === previous);
  const preset = {name: cleanName, value};
  if (index === -1) next.push(preset);
  else next[index] = preset;
  return next;
}

export function WorkspacePresets<T>({workspaceId, kind, title, disabled = false, canSave = true, capture, apply, children}: {
  workspaceId: string; kind: "evaluation" | "export"; title: string; disabled?: boolean; canSave?: boolean;
  capture: () => T; apply: (value: T) => void; children?: ReactNode;
}) {
  const key = workspacePresetKey(workspaceId, kind);
  const [stored] = useState(() => {
    try { return {rows: readPresets<T>(localStorage, key), error: ""}; }
    catch { return {rows: [], error: "无法读取本机的预设数据"}; }
  });
  const [presets, setPresets] = useState(stored.rows);
  const [selected, setSelected] = useState("");
  const [name, setName] = useState("");
  const [message, setMessage] = useState("");
  const [failure, setFailure] = useState(stored.error);
  const current = presets.find(preset => preset.name === selected);

  function change(action: "add" | "update" | "delete") {
    setFailure(""); setMessage("");
    try {
      const rows = action === "delete" ? presets.filter(preset => preset.name !== selected)
        : changePreset(presets, name, capture(), action === "update" ? selected : undefined);
      localStorage.setItem(key, JSON.stringify(rows));
      setPresets(rows);
      setSelected(action === "delete" ? "" : name.trim());
      if (action === "delete") setName("");
      setMessage(action === "delete" ? "已删除预设" : "已保存到本机");
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "无法保存预设");
    }
  }

  function applySelected() {
    if (!current) return;
    setFailure(""); setMessage("");
    try { apply(current.value); setMessage("已应用预设"); }
    catch { setFailure("无法应用此预设"); }
  }

  return <details>
    <summary>{title}</summary>
    <fieldset className="import-options" disabled={disabled || Boolean(stored.error)}>
      <div className="evaluation-controls">
        <label className="toolbar-label">已保存的预设<select value={selected} onChange={event => {
          setSelected(event.target.value); setName(event.target.value); setMessage(""); setFailure("");
        }}>
          <option value="">选择预设</option>{presets.map(preset => <option key={preset.name}>{preset.name}</option>)}
        </select></label>
        <Button disabled={!current} onClick={applySelected}>应用</Button>
        <Button disabled={!current} onClick={() => change("delete")}>删除预设</Button>
      </div>
      <div className="evaluation-controls">
        <label className="toolbar-label">预设名称<input value={name} onChange={event => setName(event.target.value)} /></label>
        {children}
        <Button disabled={!canSave || !name.trim()} onClick={() => change("add")}>保存为新预设</Button>
        <Button disabled={!canSave || !current || !name.trim()} onClick={() => change("update")}>更新所选预设</Button>
      </div>
    </fieldset>
    {failure && <p role="alert" className="form-error">{failure}</p>}
    {message && <p role="status" className="muted">{message}</p>}
  </details>;
}

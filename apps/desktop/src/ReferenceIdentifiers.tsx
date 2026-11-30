import { Plus, Trash2 } from "lucide-react";
import { Button } from "./components";
import type { Item, List } from "./api";

export type IdentifierRow = { id: string; type: string; value: string; existing: boolean };
export type ReferenceCandidate = {record:Item;reasons:string[];link:Item|null};
export type ReferenceCandidatePage = List<ReferenceCandidate>&{workspace_revision:number};
export const candidateReasons:Record<string,string>={identifier:"相同 DOI 或其他标识",url:"相同来源链接",title_author:"题名和作者相同",title_year:"题名和年份相同"};

export function readIdentifiers(value: unknown): { editable: boolean; rows: IdentifierRow[] } {
  if (value == null) return {editable: true, rows: []};
  if (typeof value !== "object" || Array.isArray(value) ||
      Object.values(value).some(entry => typeof entry !== "string")) {
    return {editable: false, rows: []};
  }
  return {editable: true, rows: Object.entries(value).map(([type, entry]) => ({
    id: crypto.randomUUID(), type, value: entry as string, existing: true,
  }))};
}

export function identifiersChanged(rows: IdentifierRow[], initial: IdentifierRow[]): boolean {
  return rows.length !== initial.length || rows.some((row, index) =>
    row.type !== initial[index]?.type || row.value !== initial[index]?.value);
}

export function identifierValues(rows: IdentifierRow[]): Record<string, string> {
  const entries: [string, string][] = [];
  const types = new Set<string>();
  for (const row of rows) {
    const type = row.type.trim();
    const value = row.value.trim();
    if (!type && !value && !row.existing) continue;
    if (!type || !value) throw new Error("请同时填写每个其他标识的类型和值，或移除该项。");
    const normalized = Array.from(type.normalize("NFKC"), character => character.toLowerCase()).join("");
    if (types.has(normalized)) throw new Error("其他标识的类型不能重复，请合并或修改重复项。");
    types.add(normalized);
    entries.push(row.existing ? [row.type, row.value] : [type, value]);
  }
  return Object.fromEntries(entries);
}

export function identifierSummary(value: unknown): string {
  if (value == null) return "";
  if (typeof value !== "object" || Array.isArray(value)) return "格式不支持显示";
  const entries = Object.entries(value);
  const texts = entries.flatMap(([type, entry]) =>
    typeof entry === "string" && entry.trim() ? [`${type}: ${entry}`] : []);
  if (entries.some(([, entry]) => typeof entry !== "string")) texts.push("部分标识格式不支持显示");
  return texts.join(" · ");
}

export function IdentifierFields({ rows, onChange, disabled = false }: {
  rows: IdentifierRow[]; onChange: (rows: IdentifierRow[]) => void; disabled?: boolean;
}) {
  return <fieldset className="identifier-editor">
    <legend>其他标识</legend>
    <p className="muted">可填写 arXiv、ISBN 或标准编号等；每种类型填写一项。</p>
    {rows.map((row, index) => <div className="identifier-row" key={row.id}>
      <label>类型<input value={row.type} disabled={disabled} placeholder="例如 arxiv 或 isbn"
        onChange={event => onChange(rows.map(entry => entry.id === row.id ? {...entry, type: event.target.value} : entry))}/></label>
      <label>标识值<input value={row.value} disabled={disabled}
        onChange={event => onChange(rows.map(entry => entry.id === row.id ? {...entry, value: event.target.value} : entry))}/></label>
      <Button icon={Trash2} variant="ghost" disabled={disabled} aria-label={`移除第 ${index + 1} 个标识`}
        onClick={() => onChange(rows.filter(entry => entry.id !== row.id))}/>
    </div>)}
    <Button icon={Plus} disabled={disabled} onClick={() => onChange([...rows, {
      id: crypto.randomUUID(), type: "", value: "", existing: false,
    }])}>添加标识</Button>
  </fieldset>;
}

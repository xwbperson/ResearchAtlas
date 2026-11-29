import { useEffect, useState } from "react";
import { Button, Pagination } from "./components";

export interface ArchivedReferenceRecord {
  id: string;
  kind: "reference" | "attachment" | "relation";
  revision: number;
}

interface Pdf {
  name: string;
  sha256: string;
  archived_records?: ArchivedReferenceRecord[];
}

interface Citation {
  title?: string | null;
  authors?: string[] | null;
  year?: number | null;
  doi?: string | null;
  identifiers?: Record<string, string> | null;
  venue?: string | null;
  publisher?: string | null;
  url?: string | null;
}

export interface ReferenceConflict {
  record_key: string;
  source: Citation;
  pdfs: Pdf[];
  can_separate: boolean;
  read_only_reuse?: boolean;
  candidates: {id: string; reference: Citation; pdfs: Pdf[]; pdf_differs: boolean; archived_records?: ArchivedReferenceRecord[]}[];
  package_candidates?: {record_key: string; reference: Citation; pdfs: Pdf[]; pdf_differs: boolean; read_only_reuse: boolean}[];
}

export type ReferenceChoice =
  | {action: "reuse"; id: string; keep_incoming_pdfs: boolean}
  | {action: "reuse_package"; record_key: string; keep_incoming_pdfs: boolean}
  | {action: "separate"}
  | {action: "skip"};

function Publication({title, citation, pdfs, onRestore, disabled}: {
  title: string; citation: Citation; pdfs: Pdf[]; onRestore?: (records: ArchivedReferenceRecord[]) => void; disabled?: boolean;
}) {
  const identifiers = Object.entries(citation.identifiers ?? {}).map(([kind, value]) => kind + " " + value);
  return <div className="output-result">
    <small>{title}</small>
    <strong>{citation.title}</strong>
    <p className="muted">{[Array.isArray(citation.authors) ? citation.authors.join("、") : null, citation.year, citation.venue, citation.publisher]
      .filter(Boolean).join(" · ") || "未填写作者或出处"}</p>
    {(citation.doi || identifiers.length > 0) && <p>{[citation.doi && "DOI " + citation.doi, ...identifiers].filter(Boolean).join(" · ")}</p>}
    {citation.url && <p className="muted">{citation.url}</p>}
    {pdfs.map((file,index) => <div key={file.name + file.sha256 + index} title={"SHA-256 " + file.sha256}>
      <p>{file.name} <small>SHA-256 {file.sha256.slice(0, 12)}…{file.archived_records?.length ? " · 附件或关联已归档" : ""}</small></p>
      {!!file.archived_records?.length && onRestore && <Button disabled={disabled} onClick={()=>onRestore(file.archived_records!)}>取消归档此附件</Button>}
    </div>)}
  </div>;
}

export function ReferenceImportReview({conflicts, choices, onChange, onRestore, disabled}: {
  conflicts: ReferenceConflict[];
  choices: Record<string, ReferenceChoice>;
  onChange: (key: string, choice?: ReferenceChoice) => void;
  onRestore: (records: ArchivedReferenceRecord[]) => void;
  disabled?: boolean;
}) {
  const [page, setPage] = useState(0);
  const pageSize = 20;
  const pages = Math.max(1, Math.ceil(conflicts.length / pageSize));
  const currentPage = Math.min(page, pages - 1);
  const selected = conflicts.reduce((total, conflict)=>total + (choices[conflict.record_key] ? 1 : 0), 0);
  useEffect(()=>setPage(0), [conflicts]);
  return <section aria-label="文献及附件冲突">
    <h3>确认文献及附件</h3>
    <p className="muted" role="status">已选择 {selected} / {conflicts.length}</p>
    {conflicts.slice(currentPage * pageSize, (currentPage + 1) * pageSize).map(conflict => {
      const choice = choices[conflict.record_key];
      const value = choice?.action === "reuse"
        ? (choice.keep_incoming_pdfs ? "versions:" : "reuse:") + choice.id
        : choice?.action === "reuse_package"
        ? (choice.keep_incoming_pdfs ? "package_versions:" : "package_reuse:") + choice.record_key
        : choice?.action ?? "";
      return <div key={conflict.record_key}>
        <Publication title="来源文献" citation={conflict.source} pdfs={conflict.pdfs}/>
        {(conflict.package_candidates?.length ?? 0) > 0 && <p className="muted">复用包内文献时使用候选文献的书目信息，所关联的选题仍会保留。</p>}
        {conflict.candidates.map((row, index) => <div key={row.id}>
          <Publication title={"本地候选 " + (index + 1) + (row.archived_records?.some(record=>record.kind==="reference") ? " · 已归档" : "")}
            citation={row.reference} pdfs={row.pdfs} onRestore={onRestore} disabled={disabled}/>
          {!!row.archived_records?.length && <div className="inline-alert">
            <p>复用所需的文献、相同文件或文件关联已归档。可先取消归档，再重新导入；也可选择另建或跳过。</p>
            <p>取消归档是独立操作，关闭导入窗口后仍然生效。</p>
            <Button disabled={disabled} onClick={()=>onRestore(row.archived_records!)}>取消归档并继续</Button>
          </div>}
        </div>)}
        {(conflict.package_candidates ?? []).map((row, index) =>
          <Publication key={row.record_key} title={"同一数据包中的候选 " + (index + 1)} citation={row.reference} pdfs={row.pdfs}/>)}
        <label>处理「{conflict.source.title}」<select value={value} disabled={disabled} onChange={event => {
          const selected = event.target.value;
          if (selected === "separate" || selected === "skip") onChange(conflict.record_key, {action:selected});
          else if (selected) {
            const separator = selected.indexOf(":");
            const mode = selected.slice(0, separator), id = selected.slice(separator + 1);
            if (id && mode?.startsWith("package_")) onChange(conflict.record_key, {action:"reuse_package", record_key:id, keep_incoming_pdfs:mode === "package_versions"});
            else if (id) onChange(conflict.record_key, {action:"reuse", id, keep_incoming_pdfs:mode === "versions"});
          } else onChange(conflict.record_key);
        }}>
          <option value="">请选择</option>
          {conflict.candidates.map((row, index) => <optgroup key={row.id} disabled={!!row.archived_records?.length}
            label={"本地候选 " + (index + 1) + " · " + row.reference.title + (row.archived_records?.length ? "（需先取消归档）" : "")}>
            {conflict.read_only_reuse ? <option value={"reuse:" + row.id}>复用文献，只保留已有附件</option> : row.pdf_differs ? <>
              <option value={"reuse:" + row.id}>复用文献，只保留已有附件</option>
              <option value={"versions:" + row.id}>复用文献，保留双方附件</option>
            </> : <option value={"versions:" + row.id}>{conflict.pdfs.length ? "复用文献及其附件" : "复用文献，保留本地资料"}</option>}
          </optgroup>)}
          {(conflict.package_candidates ?? []).map((row, index) => <optgroup key={row.record_key} label={"包内候选 " + (index + 1) + " · " + row.reference.title}>
            {row.read_only_reuse ? <option value={"package_reuse:" + row.record_key}>复用文献，只保留已有附件</option> : row.pdf_differs ? <>
              <option value={"package_reuse:" + row.record_key}>复用包内文献，只保留候选附件</option>
              <option value={"package_versions:" + row.record_key}>复用包内文献，保留双方附件</option>
            </> : <option value={"package_versions:" + row.record_key}>{conflict.pdfs.length ? "复用包内文献及其附件" : "复用文件中的文献"}</option>}
          </optgroup>)}
          {conflict.can_separate && <option value="separate">另建文献条目</option>}
          <option value="skip">跳过这篇文献及其关联</option>
        </select></label>
      </div>;
    })}
    <Pagination page={currentPage} pages={pages} onChange={setPage} disabled={disabled} label="文献冲突分页"/>
  </section>;
}

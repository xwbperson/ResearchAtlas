import { useMemo, useRef, useState } from "react";
import { chooseBibliography, errorCode, errorText, exportBibliography, label, request, type BibliographyFormat, type Item } from "./api";
import { Button, Modal } from "./components";
import { ReferenceImportReview, type ArchivedReferenceRecord, type ReferenceChoice, type ReferenceConflict } from "./ReferenceImportReview";

type CitationSource = {ticket: string; name: string};
type PreviewRow = {key: string; title: string; doi: string | null; authors: string[]};
type ImportAction = "create" | "reuse" | "already_applied" | "already_modified" | "skip";
type ImportReport = {records: {record_key: string; action: ImportAction}[]};
type CitationPreview = {plan: string; source_fingerprint: string; report: ImportReport; references: PreviewRow[]};
const labels: Record<ImportAction, string> = {create: "新增", reuse: "复用本地记录", already_applied: "此前已导入", already_modified: "已导入，后续已修改", skip: "跳过"};

function counts(report: ImportReport) {
  return {
    created: report.records.filter(row => row.action === "create").length,
    reused: report.records.filter(row => row.action === "reuse").length,
    applied: report.records.filter(row => row.action === "already_applied").length,
    modified: report.records.filter(row => row.action === "already_modified").length,
  };
}

export function BibliographyImport({token, onClose, onChanged}: {token: string; onClose: () => void; onChanged: () => void}) {
  const [source, setSource] = useState<CitationSource | null>(null);
  const [preview, setPreview] = useState<CitationPreview | null>(null);
  const [page, setPage] = useState(0);
  const [result, setResult] = useState<ImportReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const [notice, setNotice] = useState("");
  const [fingerprint, setFingerprint] = useState<string | null>(null);
  const [reviewedRevision, setReviewedRevision] = useState<number | null>(null);
  const [conflicts, setConflicts] = useState<ReferenceConflict[]>([]);
  const [missingMapping, setMissingMapping] = useState<string | null>(null);
  const [choices, setChoices] = useState<Record<string, ReferenceChoice>>({});
  const submitting = useRef(false);
  const actions = useMemo(() => new Map(preview?.report.records.map(row => [row.record_key, row.action])), [preview]);
  const skipped = preview?.references.filter(row=>!actions.has(row.key) || actions.get(row.key) === "skip").length ?? 0;
  const pageSize = 25;

  async function choose() {
    if (submitting.current) return;
    submitting.current = true; setBusy(true); setFailure(""); setNotice("");
    try {
      const selected = await chooseBibliography(token);
      if (!selected) return;
      setSource(selected); setPreview(null); setResult(null); setPage(0);
      setFingerprint(null); setReviewedRevision(null); setConflicts([]); setMissingMapping(null); setChoices({});
    } catch (error) {
      setFailure(errorText(error));
    } finally { submitting.current = false; setBusy(false); }
  }

  async function apply() {
    if (!source || submitting.current) return;
    submitting.current = true; setBusy(true); setFailure(""); setNotice("");
    try {
      const options = {ticket:source.ticket, reference_choices:choices, source_fingerprint:fingerprint, reviewed_revision:reviewedRevision};
      const checked = await request<CitationPreview>(token, "reference bibliography-preview", options);
      const operation = crypto.randomUUID();
      let applied: {data: {report: ImportReport}};
      try {
        applied = await request(token, "reference bibliography-import", {
          ...options, source_fingerprint:checked.source_fingerprint, plan:checked.plan, operation_id:operation,
        });
      } catch (error) {
        const committed = await request<{data: {report: ImportReport}} | null>(token, "import status", {operation_id:operation}).catch(()=>null);
        if (!committed) throw error;
        applied = committed;
      }
      setPreview(checked);
      setResult(applied.data.report);
      setConflicts([]); setMissingMapping(null);
      onChanged();
    } catch (error) {
      setFailure(errorText(error));
      if (errorCode(error) === "SOURCE_CHANGED") {
        setFingerprint(null); setReviewedRevision(null); setConflicts([]); setMissingMapping(null); setChoices({});
      } else if (errorCode(error) === "REFERENCE_REVIEW_REQUIRED" && error && typeof error === "object" &&
          "details" in error && error.details && typeof error.details === "object" &&
          "conflicts" in error.details && Array.isArray(error.details.conflicts) &&
          "source_fingerprint" in error.details && typeof error.details.source_fingerprint === "string" &&
          "workspace_revision" in error.details && typeof error.details.workspace_revision === "number") {
        setFingerprint(error.details.source_fingerprint);
        setReviewedRevision(error.details.workspace_revision);
        const nextConflicts = error.details.conflicts as ReferenceConflict[];
        setConflicts(nextConflicts); setMissingMapping(null);
        setChoices(current=>{
          const next = {...current};
          for (const conflict of nextConflicts) delete next[conflict.record_key];
          return next;
        });
      } else if (errorCode(error) === "IMPORT_MAPPING_CONFLICT" && error && typeof error === "object" &&
          "details" in error && error.details && typeof error.details === "object" &&
          "reference_skip_supported" in error.details && error.details.reference_skip_supported === true &&
          "record_key" in error.details && typeof error.details.record_key === "string" &&
          "source_fingerprint" in error.details && typeof error.details.source_fingerprint === "string" &&
          "workspace_revision" in error.details && typeof error.details.workspace_revision === "number") {
        setFingerprint(error.details.source_fingerprint);
        setReviewedRevision(error.details.workspace_revision);
        setConflicts([]); setMissingMapping(error.details.record_key);
      } else if (["INVALID_IMPORT_OPTIONS", "PLAN_STALE"].includes(errorCode(error))) {
        setReviewedRevision(null); setConflicts([]); setMissingMapping(null); setChoices({});
        setFailure("工作区状态或文献选择已变化，请再次点击导入并重新核对。");
      }
    } finally { submitting.current = false; setBusy(false); }
  }

  async function restoreReferences(records: ArchivedReferenceRecord[]) {
    if (submitting.current || !records.length) return;
    submitting.current = true; setBusy(true); setFailure(""); setNotice("");
    const operation = crypto.randomUUID();
    try {
      try {
        await request(token, "batch apply", {operation_id:operation, operations:records.map(record=>({
          action:"archive", id:record.id, expect_revision:record.revision, archived:false,
        }))});
      } catch (error) {
        const committed = await request<unknown | null>(token, "batch status", {operation_id:operation}).catch(()=>null);
        if (!committed) throw error;
      }
      setReviewedRevision(null); setConflicts([]); setChoices({}); onChanged();
      setNotice("已单独取消归档。请再次点击导入，重新核对文献。");
    } catch (error) {
      if (["REVISION_CONFLICT", "RECORD_DELETED", "RECORD_NOT_FOUND"].includes(errorCode(error))) {
        setReviewedRevision(null); setConflicts([]); setChoices({});
        setFailure("文献状态已变化，请再次点击导入后重新核对。");
      } else setFailure(errorText(error));
    } finally { submitting.current = false; setBusy(false); }
  }

  const report = result ?? preview?.report;
  const totals = report && counts(report);
  return <Modal title="批量导入参考文献" wide onClose={() => {if (!busy) onClose();}}>
    <div className="evaluation-controls">
      <Button onClick={() => void choose()} disabled={busy}>选择 BibTeX 或 RIS</Button>
      {source && <span className="muted">{source.name}</span>}
    </div>
    {busy && <p role="status">正在处理文献文件</p>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {notice && <p role="status">{notice}</p>}
    {missingMapping && <div className="inline-alert">
      <p>此文件曾导入的文献已删除或不可用，可以跳过该文献并继续导入其余条目。</p>
      <Button disabled={busy} onClick={()=>{
        setChoices(current=>({...current,[missingMapping]:{action:"skip"}}));
        setMissingMapping(null); setFailure(""); setNotice("已选择跳过该文献，请再次点击导入。");
      }}>跳过该文献</Button>
    </div>}
    {conflicts.length > 0 && <ReferenceImportReview conflicts={conflicts} choices={choices} disabled={busy}
      onRestore={records=>void restoreReferences(records)} onChange={(key, choice)=>{
        setChoices(current=>{
          const next = {...current};
          if (choice) next[key] = choice; else delete next[key];
          return next;
        });
      }}/>}
    {totals && <p role="status">导入完成 · 新增 {totals.created} 条 · 复用 {totals.reused} 条
      {skipped > 0 && ` · 跳过 ${skipped} 条`}
      {totals.applied > 0 && ` · 此前已导入 ${totals.applied} 条`}
      {totals.modified > 0 && ` · 已导入且后续修改 ${totals.modified} 条，已保留本地内容`}</p>}
    {preview && result && <>
      <div className="compare-table">
        <table className="data-table"><thead><tr><th>标题</th><th>作者</th><th>DOI</th><th>操作</th></tr></thead>
          <tbody>{preview.references.slice(page * pageSize, (page + 1) * pageSize).map(row => <tr key={row.key}>
            <td>{row.title}</td><td>{row.authors.join("、") || "—"}</td><td>{row.doi || "—"}</td>
            <td>{labels[actions.get(row.key) ?? "skip"]}</td>
          </tr>)}</tbody>
        </table>
      </div>
      {preview.references.length > pageSize && <div className="evaluation-controls">
        <Button disabled={page === 0 || busy} onClick={() => setPage(page - 1)}>上一页</Button>
        <span>第 {page + 1} 页 / {Math.ceil(preview.references.length / pageSize)} 页</span>
        <Button disabled={(page + 1) * pageSize >= preview.references.length || busy} onClick={() => setPage(page + 1)}>下一页</Button>
      </div>}
    </>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={busy}>{result ? "完成" : "关闭"}</Button>
      {source && !result && <Button variant="primary" onClick={() => void apply()}
        disabled={busy || !!missingMapping || conflicts.some(conflict=>!choices[conflict.record_key])}>导入文献</Button>}
    </div>
  </Modal>;
}

export function BibliographyExport({token, rows, active, chosen, onClose}: {
  token: string; rows: Item[]; active: Item | null; chosen: Item[]; onClose: () => void;
}) {
  const [format, setFormat] = useState<BibliographyFormat>("bibtex");
  const initial=chosen.length?chosen:active?[active]:[];
  const [range, setRange] = useState(initial.length ? "selected" : "all");
  const [selected, setSelected] = useState(()=>new Set(initial.map(record=>record.id)));
  const [archived, setArchived] = useState(()=>initial.some(record=>record.archived_at));
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const [output, setOutput] = useState<{path: string; records: number} | null>(null);
  const options = [...new Map([...initial,...rows].map(record=>[record.id,record])).values()];

  async function save() {
    setBusy(true); setFailure(""); setOutput(null);
    try {
      const result = await exportBibliography(token, format, range === "all" ? null : [...selected], archived);
      if (result) setOutput(result);
    } catch (error) { setFailure(errorText(error)); } finally { setBusy(false); }
  }

  return <Modal title="导出参考文献" onClose={() => {if (!busy) onClose();}}>
    <label>格式<select value={format} disabled={busy} onChange={event => {setFormat(event.target.value as BibliographyFormat);setOutput(null);}}>
      <option value="bibtex">BibTeX (.bib)</option><option value="ris">RIS (.ris)</option><option value="csv">文献清单 (.csv)</option>
    </select></label>
    <label>范围<select value={range} disabled={busy} onChange={event => {setRange(event.target.value);setOutput(null);}}>
      <option value="all">全部文献</option><option value="selected">已选文献</option>
    </select></label>
    <label className="check-field"><input type="checkbox" checked={archived} disabled={busy}
      onChange={event => {setArchived(event.target.checked);setOutput(null);}}/>包含归档文献</label>
    {range === "selected"&&<div className="export-choices">
        {options.map(row => <label key={row.id} className="check-field"><input type="checkbox" checked={selected.has(row.id)} disabled={busy}
          onChange={event => {
            const next = new Set(selected);
            if (event.target.checked) next.add(row.id); else next.delete(row.id);
            setSelected(next); setOutput(null);
          }}/>{label(row)}{row.archived_at?"（已归档）":""}</label>)}
      </div>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {output && <p className="output-result" role="status">已导出 {output.records} 条文献 · {output.path}</p>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={busy}>{output ? "完成" : "关闭"}</Button>
      <Button variant="primary" disabled={busy || (range === "selected" && !selected.size)} onClick={() => void save()}>选择位置并导出</Button>
    </div>
  </Modal>;
}

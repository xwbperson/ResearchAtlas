import { useMemo, useState } from "react";
import { chooseBibliography, errorText, exportBibliography, label, request, type BibliographyFormat, type Item } from "./api";
import { Button, Modal } from "./components";

type CitationSource = {ticket: string; name: string};
type PreviewRow = {key: string; title: string; doi: string | null; authors: string[]};
type ImportAction = "create" | "reuse" | "already_applied" | "skip";
type ImportReport = {records: {record_key: string; action: ImportAction}[]};
type CitationPreview = {plan: string; report: ImportReport; references: PreviewRow[]};
const labels: Record<ImportAction, string> = {create: "新增", reuse: "复用本地记录", already_applied: "此前已导入", skip: "跳过"};

function counts(report: ImportReport) {
  return {
    created: report.records.filter(row => row.action === "create").length,
    reused: report.records.filter(row => row.action === "reuse").length,
    applied: report.records.filter(row => row.action === "already_applied").length,
  };
}

export function BibliographyImport({token, onClose, onChanged}: {token: string; onClose: () => void; onChanged: () => void}) {
  const [source, setSource] = useState<CitationSource | null>(null);
  const [preview, setPreview] = useState<CitationPreview | null>(null);
  const [operation, setOperation] = useState("");
  const [page, setPage] = useState(0);
  const [result, setResult] = useState<ImportReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  const actions = useMemo(() => new Map(preview?.report.records.map(row => [row.record_key, row.action])), [preview]);
  const pageSize = 25;

  async function inspect(pick: boolean) {
    setBusy(true); setFailure("");
    try {
      const selected = pick ? await chooseBibliography(token) : source;
      if (!selected) return;
      setSource(selected); setPreview(null); setResult(null); setPage(0);
      const plan = await request<CitationPreview>(token, "reference bibliography-preview", {ticket: selected.ticket});
      setPreview(plan); setOperation(crypto.randomUUID());
    } catch (error) {
      setFailure(errorText(error));
    } finally { setBusy(false); }
  }

  async function apply() {
    if (!source || !preview || busy) return;
    setBusy(true); setFailure("");
    try {
      const applied = await request<{data: {report: ImportReport}}>(token, "reference bibliography-import", {
        ticket: source.ticket, plan: preview.plan, operation_id: operation,
      });
      setResult(applied.data.report);
      onChanged();
    } catch (error) {
      setFailure(errorText(error));
    } finally { setBusy(false); }
  }

  const report = result ?? preview?.report;
  const totals = report && counts(report);
  return <Modal title="批量导入参考文献" wide onClose={() => {if (!busy) onClose();}}>
    <div className="evaluation-controls">
      <Button onClick={() => void inspect(true)} disabled={busy}>选择 BibTeX 或 RIS</Button>
      {source && <span className="muted">{source.name}</span>}
      {source && !result && <Button onClick={() => void inspect(false)} disabled={busy}>重新预览</Button>}
    </div>
    {busy && <p role="status">正在处理文献文件</p>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {totals && <p role="status">{result ? "导入完成" : "预览结果"} · 新增 {totals.created} 条 · 复用 {totals.reused} 条
      {totals.applied > 0 && ` · 此前已导入 ${totals.applied} 条`}</p>}
    {preview && !result && <>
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
      {preview && !result && <Button variant="primary" onClick={() => void apply()} disabled={busy}>确认导入</Button>}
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

interface Pdf {
  name: string;
  sha256: string;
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
  candidates: {id: string; reference: Citation; pdfs: Pdf[]; pdf_differs: boolean}[];
}

export type ReferenceChoice =
  | {action: "reuse"; id: string; keep_incoming_pdfs: boolean}
  | {action: "separate"}
  | {action: "skip"};

function Publication({title, citation, pdfs}: {title: string; citation: Citation; pdfs: Pdf[]}) {
  const identifiers = Object.entries(citation.identifiers ?? {}).map(([kind, value]) => kind + " " + value);
  return <div className="output-result">
    <small>{title}</small>
    <strong>{citation.title}</strong>
    <p className="muted">{[Array.isArray(citation.authors) ? citation.authors.join("、") : null, citation.year, citation.venue, citation.publisher]
      .filter(Boolean).join(" · ") || "未填写作者或出处"}</p>
    {(citation.doi || identifiers.length > 0) && <p>{[citation.doi && "DOI " + citation.doi, ...identifiers].filter(Boolean).join(" · ")}</p>}
    {citation.url && <p className="muted">{citation.url}</p>}
    {pdfs.map(file => <p key={file.name + file.sha256} title={"SHA-256 " + file.sha256}>
      {file.name} <small>SHA-256 {file.sha256.slice(0, 12)}…</small>
    </p>)}
  </div>;
}

export function ReferenceImportReview({conflicts, choices, onChange}: {
  conflicts: ReferenceConflict[];
  choices: Record<string, ReferenceChoice>;
  onChange: (key: string, choice?: ReferenceChoice) => void;
}) {
  return <section aria-label="文献及附件冲突">
    <h3>确认文献及附件</h3>
    {conflicts.map(conflict => {
      const choice = choices[conflict.record_key];
      const value = choice?.action === "reuse"
        ? (choice.keep_incoming_pdfs ? "versions:" : "reuse:") + choice.id
        : choice?.action ?? "";
      return <div key={conflict.record_key}>
        <Publication title="来源文献" citation={conflict.source} pdfs={conflict.pdfs}/>
        {conflict.candidates.map((row, index) =>
          <Publication key={row.id} title={"本地候选 " + (index + 1)} citation={row.reference} pdfs={row.pdfs}/>)}
        <label>处理「{conflict.source.title}」<select value={value} onChange={event => {
          const selected = event.target.value;
          if (selected === "separate" || selected === "skip") onChange(conflict.record_key, {action:selected});
          else if (selected) {
            const [mode, id] = selected.split(":");
            if (id) onChange(conflict.record_key, {action:"reuse", id, keep_incoming_pdfs:mode === "versions"});
          } else onChange(conflict.record_key);
        }}>
          <option value="">请选择</option>
          {conflict.candidates.map((row, index) => <optgroup key={row.id} label={"本地候选 " + (index + 1) + " · " + row.reference.title}>
            {conflict.read_only_reuse ? <option value={"reuse:" + row.id}>复用文献，只保留已有附件</option> : row.pdf_differs ? <>
              <option value={"reuse:" + row.id}>复用文献，保留本地 PDF</option>
              <option value={"versions:" + row.id}>复用文献，保留两版 PDF</option>
            </> : <option value={"versions:" + row.id}>复用文献及其附件</option>}
          </optgroup>)}
          {conflict.can_separate && <option value="separate">另建文献条目</option>}
          <option value="skip">跳过这篇文献及其关联</option>
        </select></label>
      </div>;
    })}
  </section>;
}

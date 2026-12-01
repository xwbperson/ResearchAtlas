import { useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Check, FileArchive, FolderOpen, RotateCcw } from "lucide-react";
import { beginExchangeJob, cancelExchangeJob, chooseImport, DEFAULT_PACKAGE_LIMITS, endExchangeJob, errorCode, errorText, importRequest, label, request, type ImportProgressEvent, type Item, type List, type ResearchTask, type SearchHit, type TreeEntry } from "./api";
import { Button, Modal, Pagination, Status } from "./components";
import { PackageLimitFields } from "./WorkspaceTools";
import { ImportReportView, ImportReviewDialog, ImportUndo, locateImportResult, type ImportOutcome, type ImportReport, type ImportResult } from "./ImportResults";
import { ReferenceImportReview, type ArchivedReferenceRecord, type ReferenceChoice, type ReferenceConflict } from "./ReferenceImportReview";
import { isUnclassifiedRoot, UNCLASSIFIED_PARENT } from "./TreeOperations";
import { LocationPicker } from "./LocationPicker";
import { treeLocationChoices, treePathLabels } from "./treePaths";
import { clearPendingImport, ImportRecoveryContext, readPendingImport, savePendingImport, type PendingImport } from "./importRecovery";

type Source = { ticket: string; name: string; directory: boolean };
type WireRoot = { local: string } | { id: string };
type PackageRecord = { key: string; id: string | null; kind: string; title: string | null; role: string | null; operation: string;
  parent?: WireRoot | null;
  source_revision: number | null;
  current_evaluation_state: "clear" | "selected" | "omitted" };
type PackageDetails = {
  manifest: { title: string; package_type: string; source: {kind: string; task_id?: string}; roots: WireRoot[]; source_workspace_id: string | null };
  fingerprint: string;
  records: PackageRecord[];
  only_create: boolean;
  supports_topic_import: boolean;
  supports_prompt_import: boolean;
  total_bytes: number;
};
type Preview = { plan: string; report: ImportReport; entries:number;bytes:number;package_id:string;workspace_revision:number };
type PreparedImport = { plan: Preview; options: Record<string, unknown>; operation: string };
type TemplateMapping = {id: string; version: number};
type TemplateConflict = {key:string;title:string;version:number;equivalents:(TemplateMapping&{title:string})[]};
function byteCount(value: number) {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let scaled = value;
  let unit = 0;
  while (scaled >= 1024 && unit < units.length - 1) { scaled /= 1024; unit++; }
  return `${scaled.toLocaleString(undefined, {maximumFractionDigits: unit ? 1 : 0})} ${units[unit]}`;
}
function mountRole(details: PackageDetails, recordsByKey: ReadonlyMap<string, PackageRecord>, selected: readonly string[] = []): "direction" | "branch" | null {
  if (selected.length) {
    const kinds = new Set(selected.map(key => recordsByKey.get(key)?.kind));
    if (kinds.size !== 1) return null;
    if (kinds.has("topic")) return "direction";
    if (kinds.has("category")) return "branch";
    return null;
  }
  const roots = details.manifest.roots;
  const {package_type} = details.manifest;
  if (package_type === "topic") return "direction";
  if (package_type === "direction" && roots.some(root => "id" in root && !details.records.some(row=>row.id===root.id))) {
    return "direction";
  }
  if (package_type === "selection" || package_type === "workspace_exchange") {
    const byId = new Map(details.records.filter(row=>row.id).map(row=>[row.id,row]));
    const kinds = new Set(roots.map(root=>("local" in root ? recordsByKey.get(root.local) : byId.get(root.id))?.kind));
    if (kinds.has("topic")) return kinds.has("category") || kinds.has(undefined) ? null : "direction";
    if (!kinds.has("category")) return null;
  }
  return package_type === "update" ? null : "branch";
}

function packageSelection(records: PackageRecord[], roots: readonly WireRoot[]) {
  const candidates = records.filter(record => record.kind === "category" || record.kind === "topic");
  const byKey = new Map(candidates.map(record => [record.key, record]));
  const byId = new Map(candidates.filter(record => record.id).map(record => [record.id, record]));
  const parents = new Map(candidates.map(record => {
    const parent = record.parent;
    return [record.key, parent && typeof parent === "object"
      ? ("local" in parent ? byKey.get(parent.local) : byId.get(parent.id)) : undefined];
  }));
  const rootKeys = new Set(roots.flatMap(root => {
    const key = "local" in root ? root.local : byId.get(root.id)?.key;
    return key ? [key] : [];
  }));
  const ordered = [...candidates.filter(record => rootKeys.has(record.key)),
    ...candidates.filter(record => !rootKeys.has(record.key))];
  const rows = ordered.map(record => {
    const names = [record.title ?? record.key];
    const visited = new Set([record.key]);
    let parent = parents.get(record.key);
    while (parent && names.length < 32 && !visited.has(parent.key)) {
      visited.add(parent.key);
      names.push(parent.title ?? parent.key);
      parent = parents.get(parent.key);
    }
    if (parent && names.length === 32) names.push("…");
    const path = names.reverse().join(" / ");
    return {record, path, searchText:path.normalize("NFKC").toLocaleLowerCase()};
  });
  return {rows, parents};
}

function hasSelectedAncestor(key: string, parents: ReturnType<typeof packageSelection>["parents"], selected: ReadonlySet<string>) {
  const seen = new Set([key]);
  let parent = parents.get(key);
  while (parent && !seen.has(parent.key)) {
    if (selected.has(parent.key)) return true;
    seen.add(parent.key);
    parent = parents.get(parent.key);
  }
  return false;
}

export function ImportDialog({token, tree, expectedTaskId, context, unclassifiedContext = false, promptsOnly = false, onClose, onChanged, onOpen}: {
  token: string; tree: TreeEntry[]; expectedTaskId?: string; context?: Item; unclassifiedContext?: boolean;
  promptsOnly?: boolean;
  onClose: () => void; onChanged: () => void;
  onOpen?: (item:Item, revealArchived?:boolean)=>void;
}) {
  const recoveryKey = useContext(ImportRecoveryContext);
  const [source, setSource] = useState<Source | null>(null);
  const [details, setDetails] = useState<PackageDetails | null>(null);
  const [chosenParent, setParent] = useState<string|null>(null);
  const [portable, setPortable] = useState(false);
  const [selectedRoots, setSelectedRoots] = useState<string[]>([]);
  const [scopeQuery, setScopeQuery] = useState("");
  const [scopePage, setScopePage] = useState(0);
  const [onlySelectedRoots, setOnlySelectedRoots] = useState(false);
  const [adoptTemplate, setAdoptTemplate] = useState(false);
  const [adoptEvaluation, setAdoptEvaluation] = useState(false);
  const [ready, setReady] = useState<PreparedImport | null>(null);
  const [unconfirmed, setUnconfirmed] = useState(() => readPendingImport(recoveryKey));
  const [initialRecoveryOperation] = useState(() => unconfirmed?.operation);
  const [checkingReceipt, setCheckingReceipt] = useState(Boolean(initialRecoveryOperation));
  const [summary, setSummary] = useState<ImportResult | null>(null);
  const [reviewing,setReviewing]=useState<string|null>(null);
  const [undo,setUndo]=useState(false);
  const [undone,setUndone]=useState(false);
  const [failure, setFailure] = useState("");
  const [busy, setBusy] = useState("");
  const [notice, setNotice] = useState("");
  const [progress, setProgress] = useState<ImportProgressEvent | null>(null);
  const [importJob, setImportJob] = useState<string | null>(null);
  const [cancelPending, setCancelPending] = useState(false);
  const [cancelRequested, setCancelRequested] = useState(false);
  const [cancelNote, setCancelNote] = useState("");
  const activeJob = useRef<string | null>(null);
  const submitting = useRef(false);
  const retrySource = useRef<{operation: string; source: Source}|null>(null);
  const [mapping, setMapping] = useState<Record<string, string>>({});
  const [missing, setMissing] = useState<string | null>(null);
  const [missingMapped, setMissingMapped] = useState<{key:string;kind:string;referenceSkip:boolean}|null>(null);
  const [blockedRecord, setBlockedRecord] = useState<{key: string; dependency?: string} | null>(null);
  const [externalItems, setExternalItems] = useState<Item[]>([]);
  const [externalQuery,setExternalQuery]=useState("");
  const [externalTerm,setExternalTerm]=useState<string|null>(null);
  const [externalPages,setExternalPages]=useState<(string|null)[]>([null]);
  const [externalNext,setExternalNext]=useState<string|null>(null);
  const [mappedLabels,setMappedLabels]=useState<Record<string,string>>({});
  const [limits, setLimits] = useState(DEFAULT_PACKAGE_LIMITS);
  const [task, setTask] = useState<ResearchTask | null>(null);
  const [taskError, setTaskError] = useState("");
  const [skip, setSkip] = useState<string[]>([]);
  const [skipQuery, setSkipQuery] = useState("");
  const [skipPage, setSkipPage] = useState(0);
  const [onlySkipped, setOnlySkipped] = useState(false);
  const [rename, setRename] = useState<Record<string, string>>({});
  const [renamesNeedReview, setRenamesNeedReview] = useState(false);
  const [merge, setMerge] = useState<Record<string, string[]>>({});
  const [decisions, setDecisions] = useState<ImportOutcome[]>([]);
  const [snapshotRevision, setSnapshotRevision] = useState<number | null>(null);
  const [decisionSearch,setDecisionSearch]=useState("");
  const [decisionPage,setDecisionPage]=useState(0);
  const [templateMap, setTemplateMap] = useState<Record<string, TemplateMapping>>({});
  const [copyTemplates,setCopyTemplates]=useState<string[]>([]);
  const [templateConflict, setTemplateConflict] = useState<TemplateConflict | null>(null);
  const [personal, setPersonal] = useState<string[]>([]);
  const [personalConflict, setPersonalConflict] = useState<string | null>(null);
  const [referenceChoices, setReferenceChoices] = useState<Record<string, ReferenceChoice>>({});
  const [referenceConflicts, setReferenceConflicts] = useState<ReferenceConflict[]>([]);
  const [referenceRevision, setReferenceRevision] = useState<number | null>(null);
  const [referenceMetadataKey, setReferenceMetadataKey] = useState<string | null>(null);
  const [archivedReferenceLink,setArchivedReferenceLink]=useState<(ArchivedReferenceRecord&{key:string})|null>(null);
  const recordByKey = useMemo(() => new Map(details?.records.map(record => [record.key, record])), [details]);
  const titles=useMemo(()=>new Map(details?.records.map(record=>[record.key,record.title])),[details]);
  const topicTarget = context?.kind === "category" && context.fields.role === "direction" ? context : null;
  const unclassifiedEntry = unclassifiedContext || Boolean(context && isUnclassifiedRoot(context));
  const internalIds = useMemo(() => new Set(details?.records.map(record => record.id)), [details]);
  const externalRoots = selectedRoots.length ? []
    : details?.manifest.roots.flatMap(root => "id" in root && !internalIds.has(root.id) ? [root.id] : []) ?? [];
  const type = details?.manifest.package_type;
  const sourceTask = Boolean(details?.manifest.source.task_id);
  const sourceSnapshot = details?.records.some(record => record.operation === "snapshot");
  const returning = sourceTask && !portable;
  const targetFieldCount = task?.payload.scope.update_rules[task.payload.target.id]?.fields.length ?? 0;
  const parentRole = useMemo(() => details ? mountRole(details, recordByKey, selectedRoots) : null,
    [details, recordByKey, selectedRoots]);
  const topicScope = parentRole === "direction";
  const candidates = useMemo(() => tree.filter(({record}) => record.kind === "category" && record.fields.role === parentRole),
    [parentRole, tree]);
  const paths = useMemo(() => treePathLabels(tree), [tree]);
  const locations = useMemo(() => treeLocationChoices(candidates, paths), [candidates, paths]);
  const canUseUnclassified = Boolean(details?.only_create && parentRole && !topicTarget && !returning);
  const contextParent = details?.only_create && context?.kind === "topic" && topicScope
    ? context.scope_id : context?.id;
  const defaultParent = canUseUnclassified && unclassifiedEntry
    ? UNCLASSIFIED_PARENT : candidates.find(({record}) => record.id === contextParent)?.record.id ?? "";
  const canMountAtRoot = parentRole === "branch" && !externalRoots.length;
  const parent = chosenParent !== null && (chosenParent === "" ||
    (chosenParent === "root" && canMountAtRoot) || (chosenParent === UNCLASSIFIED_PARENT && canUseUnclassified)
    || candidates.some(({record}) => record.id === chosenParent))
    ? chosenParent : defaultParent;
  const mountAtRoot = parent === "root";
  const mountUnclassified = parent === UNCLASSIFIED_PARENT;
  const unclassifiedBlocked = unclassifiedEntry && Boolean(details) && (returning || parentRole === null);
  const scopeRows = useMemo(() => details?.records.filter(record => record.role === "direction" || record.kind === "topic") ?? [], [details]);
  const canChooseScope = !promptsOnly && (Boolean(topicTarget) || type === "field" || type === "direction" || type === "selection" || type === "workspace_exchange");
  const scope = useMemo(() => canChooseScope && details
    ? packageSelection(details.records, details.manifest.roots) : packageSelection([], []), [canChooseScope, details]);
  const eligibleScopePaths = useMemo(() => topicTarget ? scope.rows.filter(({record}) => record.kind === "topic") : scope.rows,
    [scope, topicTarget]);
  const scopeHasTopics = eligibleScopePaths.some(({record}) => record.kind === "topic");
  const scopeHasCategories = eligibleScopePaths.some(({record}) => record.kind === "category");
  const scopeName = scopeHasTopics ? scopeHasCategories ? "分类、方向或选题" : "选题" : "分类或方向";
  const scopeKeys = useMemo(() => new Set(selectedRoots), [selectedRoots]);
  const singleRoot = selectedRoots.length === 1 ? eligibleScopePaths.find(({record}) => record.key === selectedRoots[0]) : undefined;
  const selectedDestination = topicTarget ? paths.get(topicTarget.id) ?? label(topicTarget)
    : mountUnclassified ? topicScope ? "未分类 / 待归类选题" : "未分类"
    : mountAtRoot ? "" : parent ? paths.get(parent) ?? parent : null;
  const scopeTerm = scopeQuery.trim().normalize("NFKC").toLocaleLowerCase();
  const scopeMatches = useMemo(() => eligibleScopePaths.filter(({record, searchText}) =>
    (!onlySelectedRoots || scopeKeys.has(record.key)) && searchText.includes(scopeTerm)),
    [eligibleScopePaths, onlySelectedRoots, scopeKeys, scopeTerm]);
  const scopePages = Math.max(1, Math.ceil(scopeMatches.length / 40));
  const scopeIndex = Math.min(scopePage, scopePages - 1);
  const skipped = useMemo(()=>new Set(skip),[skip]);
  const skipTerm = skipQuery.trim().normalize("NFKC").toLocaleLowerCase();
  const skipMatches = details?.records.filter(record => (!onlySkipped || skipped.has(record.key)) &&
    `${record.key} ${record.title ?? ""} ${record.kind}`.normalize("NFKC").toLocaleLowerCase().includes(skipTerm)) ?? [];
  const skipPages = Math.max(1, Math.ceil(skipMatches.length / 40));
  const skipIndex = Math.min(skipPage, skipPages - 1);
  const clearChoices = scopeRows.filter(record => record.operation === "snapshot" && record.current_evaluation_state === "clear").length;
  const omittedChoices = scopeRows.filter(record => record.operation === "snapshot" && record.current_evaluation_state === "omitted").length;
  const term=decisionSearch.trim().normalize("NFKC").toLocaleLowerCase();
  const decisionRows=decisions.filter(row=>[row.record_key,titles.get(row.record_key)??""]
    .some(name=>name.normalize("NFKC").toLocaleLowerCase().includes(term)));
  const lastDecisionPage=Math.max(0,Math.ceil(decisionRows.length/25)-1);
  const decisionIndex=Math.min(decisionPage,lastDecisionPage);
  const externalOptions=[...new Map([...externalItems,...(externalTerm===null?tree.slice(0,100).map(({record})=>record):[])]
    .map(record=>[record.id,record])).values()];
  const hasMergedFields = Object.values(merge).some(fields=>fields.length > 0);

  function clearSnapshotReview() {
    const hasRenames = Object.values(rename).some(value=>value.trim());
    if (hasMergedFields || hasRenames) {
      setNotice(hasRenames ? `导入范围或状态变化，已保留另建名称，请重新查看差异${hasMergedFields ? "；旧的字段选择已清除" : ""}。` :
        "导入范围或状态变化，已清除此前的差异选择，请重新查看差异。");
    }
    if (hasRenames) setRenamesNeedReview(true);
    setReady(null); setDecisions([]); setMerge({}); setSnapshotRevision(null);
  }

  function clearReferenceReview() {
    setReferenceChoices({});
    setReferenceConflicts([]);
    setReferenceRevision(null);
    setReferenceMetadataKey(null);
    setArchivedReferenceLink(null);
  }

  function changeImportScope() {
    setFailure("");
    setBlockedRecord(null);
    setNotice(referenceRevision !== null ? "导入范围或挂载已变化，请重新核对文献与附件。" : "");
    clearSnapshotReview();
    clearReferenceReview();
  }

  useEffect(()=>{setArchivedReferenceLink(null);setReferenceMetadataKey(null);},[source?.ticket,context?.id,parent,portable,selectedRoots,skip,
    mapping,rename,referenceChoices,limits,merge,templateMap,copyTemplates,personal,adoptTemplate,adoptEvaluation]);
  useEffect(()=>{if(!Object.values(rename).some(value=>value.trim()))setRenamesNeedReview(false);},[rename]);

  async function withImportJob<T>(work: (job: string) => Promise<T>): Promise<T> {
    setProgress(null); setCancelNote(""); setCancelRequested(false);
    const job = crypto.randomUUID();
    let registered = false;
    let stop: (() => void) | undefined;
    try {
      stop = await listen<ImportProgressEvent>("researchatlas-import-progress", event => {
        if (activeJob.current === job && event.payload.token === token && event.payload.job === job) setProgress(event.payload);
      });
      await beginExchangeJob(token, job, "import");
      registered = true; activeJob.current = job; setImportJob(job);
      return await work(job);
    } finally {
      if (activeJob.current === job) activeJob.current = null;
      setImportJob(null);
      stop?.();
      if (registered) await endExchangeJob(token, job).catch(() => {});
      setProgress(null); setCancelNote(""); setCancelPending(false); setCancelRequested(false);
    }
  }

  async function choose(directory?: boolean) {
    if (busy || submitting.current || unconfirmed) return;
    submitting.current = true;
    setBusy("正在读取数据包");
    setFailure(""); setNotice("");setArchivedReferenceLink(null);setReferenceMetadataKey(null);
    try {
      const selected = directory === undefined ? source : await pickSource(directory);
      if (!selected) return;
      setSource(selected); setDetails(null); setReady(null); setSummary(null);
      setUndone(false);setReviewing(null);
      setSelectedRoots([]); setPortable(false); setParent(null); setMapping({}); setMissing(null); setMissingMapped(null);
      setBlockedRecord(null);
      setScopeQuery(""); setScopePage(0); setOnlySelectedRoots(false);
      setAdoptTemplate(false); setAdoptEvaluation(false);
      setSkip([]); setSkipQuery(""); setSkipPage(0); setOnlySkipped(false);
      setRename({}); setRenamesNeedReview(false); setMerge({}); setDecisions([]); setSnapshotRevision(null); setTemplateMap({}); setTemplateConflict(null);setCopyTemplates([]);
      setDecisionSearch("");setDecisionPage(0);
      setPersonal([]); setPersonalConflict(null); setTask(null); setTaskError(""); setExternalItems([]);setExternalQuery("");
      setExternalTerm(null);setExternalPages([null]);setExternalNext(null);setMappedLabels({});
      clearReferenceReview();
      const result = await withImportJob(job => importRequest<PackageDetails>(token, "import inspect", { ticket: selected.ticket, limits }, job));
      if (typeof result.fingerprint !== "string" || !result.fingerprint) {
        setFailure("无法确认数据包内容，请重新读取。"); return;
      }
      if (expectedTaskId && result.manifest.source.task_id !== expectedTaskId) {
        setFailure("所选结果包与当前任务 ID 不匹配。"); return;
      }
      if (topicTarget && !result.supports_topic_import) {
        setFailure("此入口接收以具体选题为根的新增包。请用右上角「导入」处理目录、方向或快照。"); return;
      }
      if (promptsOnly && !result.supports_prompt_import) {
        setFailure("请选择仅含提示词模板的新增包或快照包。"); return;
      }
      if (unclassifiedEntry && !result.only_create) {
        setFailure("未分类入口只接收纯新增的分类、方向或选题；更新、快照请从右上角「导入」处理。"); return;
      }
      setDetails(result);
      if (result.manifest.source.task_id) {
        try { setTask(await request<ResearchTask>(token, "task get", {id: result.manifest.source.task_id})); }
        catch (error) { setTaskError(errorText(error)); }
      }
    } catch (error) {
      if (errorCode(error) === "IMPORT_CANCELLED") setNotice("已取消读取数据包。");
      else setFailure(errorText(error));
    } finally {
      setBusy("");
      submitting.current = false;
    }
  }

  async function pickSource(directory: boolean): Promise<Source|null> {
    const selected = await chooseImport(token, directory);
    return selected ? {...selected, directory} : null;
  }

  const showResult = useCallback((result: ImportResult) => {
    clearPendingImport(recoveryKey, result.operation_id);
    retrySource.current = null;
    setSummary(result);
    setUnconfirmed(null);
    setReady(null);
    setFailure("");
    setNotice("");
    onChanged();
  }, [onChanged, recoveryKey]);

  const readResult = useCallback((operation: string) => {
    return request<ImportResult|null>(token, "import status", {operation_id:operation});
  }, [token]);

  const awaitingOperation = unconfirmed?.operation;
  useEffect(() => {
    if (!checkingReceipt || !initialRecoveryOperation || awaitingOperation !== initialRecoveryOperation) return;
    let active = true;
    async function recover(operation: string) {
      try {
        const result = await readResult(operation);
        if (!active) return;
        if (result) showResult(result);
        else setNotice("暂未查到回执。可以继续查询，或用原数据包重试。");
      } catch (error) {
        if (active) setFailure(errorText(error));
      } finally {
        if (active) setCheckingReceipt(false);
      }
    }
    void recover(initialRecoveryOperation);
    return () => { active = false; };
  }, [awaitingOperation, checkingReceipt, initialRecoveryOperation, readResult, showResult]);

  async function applyPending(pending: PendingImport, selection: Source, job: string, recovering: boolean) {
    let result: ImportResult;
    try {
      result = await importRequest<ImportResult>(token, "import apply", {
        ...pending.options, ticket: selection.ticket, plan: pending.plan, operation_id: pending.operation,
      }, job);
    } catch (error) {
      const code = errorCode(error);
      if (code === "IMPORT_CANCELLED") {
        if (!recovering) clearPendingImport(recoveryKey, pending.operation);
        throw error;
      }
      const committed = await readResult(pending.operation).catch(()=>undefined);
      if (committed) { showResult(committed); return; }
      if (committed === undefined || !code) {
        setUnconfirmed(pending);
        setReady(null);
        const saved = readPendingImport(recoveryKey, pending.operation) !== null;
        setFailure(`暂时无法确认本次导入是否已提交。${errorText(error)}${saved ? "" : " 批次信息暂时只能保留在当前窗口。"}`);
        return;
      }
      if (!recovering || code === "PLAN_STALE") {
        clearPendingImport(recoveryKey, pending.operation);
        setUnconfirmed(null);
      }
      if (code === "SOURCE_CHANGED" || code === "INPUT_SELECTION_REQUIRED") retrySource.current = null;
      throw error;
    }
    showResult(result);
  }

  async function resumeImport(action: "check" | "retry" | "forget") {
    if (!unconfirmed || submitting.current || busy || checkingReceipt) return;
    const pending = unconfirmed;
    submitting.current = true;
    setBusy("正在核对原批次");setFailure("");setNotice("");
    try {
      const committed = await readResult(pending.operation);
      if (committed) { showResult(committed); return; }
      if (action === "check") {
        setNotice("暂未查到回执。可以继续查询，或用原数据包重试。");
        return;
      }
      if (action === "forget") {
        clearPendingImport(recoveryKey, pending.operation);
        retrySource.current = null;
        setUnconfirmed(null);setReady(null);setSource(null);setDetails(null);
        setNotice("已结束跟踪此批次。");
        return;
      }
      const remembered = retrySource.current?.operation === pending.operation ? retrySource.current.source : null;
      const selected = remembered ?? await pickSource(pending.directory);
      if (!selected) return;
      setBusy("正在重试原批次");
      await withImportJob(async job => {
        if (!remembered) {
          const loaded = await importRequest<PackageDetails>(token, "import inspect", {
            ticket:selected.ticket, limits:pending.options.limits,
          }, job);
          if (loaded.fingerprint !== pending.options.expected_package_fingerprint) {
            setFailure("所选数据包的内容与原批次不一致，请选择原包。");
            return;
          }
          setDetails(loaded);
          retrySource.current = {operation:pending.operation, source:selected};
        }
        await applyPending(pending, selected, job, true);
      });
    } catch (error) {
      const code = errorCode(error);
      if (code === "IMPORT_CANCELLED") setNotice("已取消重试，仍可核对原批次。");
      else if (code === "SOURCE_CHANGED") setFailure("原数据包已变化。请重新选择与原批次一致的数据包。");
      else if (code === "PLAN_STALE") {
        setSource(null);setDetails(null);
        setFailure("工作区已变化，原计划已失效。请重新选择数据包并核对导入范围。");
      } else setFailure(errorText(error));
    } finally {
      setBusy("");
      submitting.current = false;
    }
  }

  async function runImport(write: boolean) {
    if (!source || !details || busy || submitting.current || unclassifiedBlocked || unconfirmed) return;
    if (write && renamesNeedReview && !returning) {
      setFailure("请先重新查看差异，确认已填写的另建名称。"); return;
    }
    if (Object.keys(referenceChoices).length && referenceRevision === null) {
      clearReferenceReview();
      setFailure("文献核对依据已失效，请重新导入并核对候选。"); return;
    }
    if (hasMergedFields && snapshotRevision === null) {
      clearSnapshotReview(); setFailure("差异核对依据已失效，请重新查看差异。"); return;
    }
    submitting.current = true;
    setBusy(write ? "正在校验并导入" : "正在核对数据差异");
    setFailure(""); setNotice("");setArchivedReferenceLink(null);setReferenceMetadataKey(null);setBlockedRecord(null);
    try {
      await withImportJob(async job => {
        const links = returning ? {} : Object.fromEntries(Object.entries(mapping).filter(([, value]) => value));
        if (mountUnclassified) for (const root of externalRoots) delete links[root];
        else if (!returning && parent && !mountAtRoot) for (const root of externalRoots) if (!links[root]) links[root] = parent;
        const options = {
          ticket: source.ticket,
          expected_package_fingerprint: details.fingerprint,
          reviewed_reference_revision: Object.keys(referenceChoices).length ? referenceRevision : null,
          reviewed_snapshot_revision: hasMergedFields || (snapshotRevision !== null && (adoptTemplate || adoptEvaluation))
            ? snapshotRevision : null,
          intent: portable ? "portable-create" : null,
          topics_only: Boolean(topicTarget),
          prompts_only: promptsOnly,
          target_parent_id: topicTarget?.id ?? (returning || mountAtRoot || mountUnclassified || externalRoots.length > 0 ? null : parent || null),
          unclassified_kind: !returning && mountUnclassified ? (topicScope ? "topic" : "category") : null,
          mount_at_root: !returning && mountAtRoot,
          external_map: links,
          selected_roots: selectedRoots.length ? selectedRoots : null,
          adopt_content_template: !returning && adoptTemplate,
          adopt_current_evaluation: !returning && adoptEvaluation,
          skip_records: skip,
          rename: returning ? {} : Object.fromEntries(Object.entries(rename).filter(([, title]) => title.trim())),
          reference_choices: referenceChoices,
          snapshot_fields: returning ? {} : merge,
          template_map: returning ? {} : templateMap,
          copy_templates: returning ? [] : copyTemplates,
          allow_personal_updates: returning ? [] : personal,
          limits,
        };
        const prepared = (write && ready) || {
          plan: await importRequest<Preview>(token, "import preview", options, job),
          options,
          operation: crypto.randomUUID(),
        };
        setMissing(null);
        setMissingMapped(null);
        setTemplateConflict(null); setPersonalConflict(null);
        setReferenceConflicts([]);setArchivedReferenceLink(null);
        if (!write) {
          if (!Number.isSafeInteger(prepared.plan.workspace_revision)) {
            throw new Error("无法确认工作区修订，请重新查看差异。");
          }
          setReady(prepared);
          setRenamesNeedReview(false);
          setSnapshotRevision(prepared.plan.workspace_revision);
          setDecisions(prepared.plan.report.records.filter(record => record.selectable_fields.length > 0 ||
            (details.only_create && (record.action === "reuse" || Boolean(rename[record.record_key]?.trim())))));
          return;
        }
        const unresolved = readPendingImport(recoveryKey);
        if (unresolved) { setUnconfirmed(unresolved);setReady(null);return; }
        const retryOptions = {...prepared.options};
        delete retryOptions.ticket;
        const pending = {operation:prepared.operation, plan:prepared.plan.plan, options:retryOptions,
          name:source.name, directory:source.directory};
        savePendingImport(recoveryKey, pending);
        retrySource.current = {operation:pending.operation, source};
        await applyPending(pending, source, job, false);
      });
    } catch (error) {
      if (errorCode(error) === "IMPORT_CANCELLED") setNotice("本次操作已取消，没有提交变更。");
      else if (errorCode(error) === "SOURCE_CHANGED") {
        setDetails(null); clearReferenceReview();
        clearSnapshotReview();
        setFailure("数据包已变化，请重新读取并选择导入范围。");
      } else if (errorCode(error) === "PLAN_STALE" ||
          (errorCode(error) === "INVALID_IMPORT_OPTIONS" && (Object.keys(referenceChoices).length || hasMergedFields))) {
        clearReferenceReview();
        if (snapshotRevision !== null || hasMergedFields) {
          clearSnapshotReview(); setAdoptTemplate(false); setAdoptEvaluation(false);
        }
        setFailure("工作区状态或导入选择已变化，请重新核对后导入。");
      } else setFailure(errorText(error));
      setReady(null);
      if (error && typeof error === "object" && "details" in error && error.details && typeof error.details === "object") {
        const detail = error.details;
        if ("record_key" in detail && typeof detail.record_key === "string" && recordByKey.has(detail.record_key)) {
          if (errorCode(error) === "TASK_SCOPE_VIOLATION") {
            setBlockedRecord({key:detail.record_key});
          } else if (errorCode(error) === "INVALID_PACKAGE" && "excluded_dependency_key" in detail &&
            typeof detail.excluded_dependency_key === "string") {
            setBlockedRecord({key:detail.record_key, dependency:detail.excluded_dependency_key});
          }
        }
        if (errorCode(error) === "REFERENCE_METADATA_REQUIRED" && "record_key" in detail && typeof detail.record_key === "string") {
          if ("workspace_revision" in detail && typeof detail.workspace_revision === "number") {
            setReferenceRevision(detail.workspace_revision);
            setReferenceMetadataKey(detail.record_key);
          }
        }
        if (errorCode(error) === "TARGET_MAPPING_REQUIRED" && "source_id" in detail) {
          setMissing(String(detail.source_id));
          setExternalQuery("");setExternalTerm(null);setExternalPages([null]);setExternalNext(null);
          try {
            const kinds = ["reference", "resource", "section", "attachment"];
            const rows = await Promise.all(kinds.map(kind => request<List<Item>>(token, "record list", {kind, limit: 30})));
            setExternalItems(rows.flatMap(row => row.items));
          } catch { setExternalItems([]); }
        }
        if (errorCode(error) === "TEMPLATE_CONFLICT" && "record_key" in detail) {
          setTemplateConflict({key:String(detail.record_key),title:"title" in detail?String(detail.title):String(detail.record_key),
            version:"version" in detail?Number(detail.version):0,
            equivalents:"equivalent_templates" in detail&&Array.isArray(detail.equivalent_templates)?detail.equivalent_templates:[]});
        }
        if (errorCode(error) === "PERSONAL_UPDATE_REQUIRED" && "id" in detail) setPersonalConflict(String(detail.id));
        if (errorCode(error) === "IMPORT_MAPPING_CONFLICT" && "record_key" in detail && "kind" in detail &&
            "reason" in detail && ["in_trash","missing"].includes(String(detail.reason))) {
          setMissingMapped({key:String(detail.record_key),kind:String(detail.kind),
            referenceSkip:"reference_skip_supported" in detail && detail.reference_skip_supported === true});
          if ("workspace_revision" in detail && typeof detail.workspace_revision === "number")
            setReferenceRevision(detail.workspace_revision);
        }
        if (errorCode(error) === "REFERENCE_REVIEW_REQUIRED" && "conflicts" in detail && Array.isArray(detail.conflicts) && detail.conflicts.length) {
          const conflicts = detail.conflicts as ReferenceConflict[];
          setFailure("");
          setReferenceConflicts(conflicts);
          if ("workspace_revision" in detail && typeof detail.workspace_revision === "number")
            setReferenceRevision(detail.workspace_revision);
          setReferenceChoices(current=>{
            const next = {...current};
            for (const conflict of conflicts) delete next[conflict.record_key];
            return next;
          });
        }
        if(errorCode(error)==="REFERENCE_LINK_ARCHIVED" && "id" in detail && "revision" in detail && "record_key" in detail &&
          typeof detail.id==="string" && typeof detail.revision==="number" && typeof detail.record_key==="string") {
          setArchivedReferenceLink({id:detail.id,revision:detail.revision,kind:"relation",key:detail.record_key});
        }
      }
    } finally {
      setBusy("");
      submitting.current = false;
    }
  }

  async function cancelImport() {
    const job = activeJob.current;
    if (!job || cancelPending || cancelRequested) return;
    setCancelPending(true);
    try {
      const accepted = await cancelExchangeJob(token, job);
      if (activeJob.current !== job) return;
      if (accepted) {
        setCancelRequested(true);
        setCancelNote("已请求取消，正在等待安全检查点。");
      } else {
        setCancelNote("已进入事务提交，请等待导入结果。");
        setProgress(current => current ? {...current, cancellable:false} : current);
      }
    } catch (error) {
      if (activeJob.current === job) setFailure(errorText(error));
    } finally {
      if (activeJob.current === job) setCancelPending(false);
    }
  }

  async function restoreReferences(records:ArchivedReferenceRecord[]) {
    if(submitting.current||!records.length)return;
    submitting.current=true;setBusy("正在取消归档");setFailure("");setNotice("");
    const operation=crypto.randomUUID();
    try {
      try {
        await request(token,"batch apply",{operation_id:operation,operations:records.map(record=>({
          action:"archive",id:record.id,expect_revision:record.revision,archived:false,
        }))});
      } catch(error) {
        const committed=await request<unknown|null>(token,"batch status",{operation_id:operation}).catch(()=>null);
        if(!committed)throw error;
      }
      clearReferenceReview();
      if (snapshotRevision !== null) {clearSnapshotReview();setAdoptTemplate(false);setAdoptEvaluation(false);}
      setReady(null);onChanged();
      setNotice("已作为独立操作取消归档。请再次点击导入或回写结果，重新核对数据。");
    } catch(error) {
      if(["REVISION_CONFLICT","RECORD_DELETED","RECORD_NOT_FOUND"].includes(errorCode(error))) {
        clearReferenceReview();
        if (snapshotRevision !== null) {clearSnapshotReview();setAdoptTemplate(false);setAdoptEvaluation(false);}
        setReady(null);
        setFailure("文献或附件的状态已变化，请重新点击导入或回写结果后处理。");
      } else setFailure(errorText(error));
    }
    finally {submitting.current=false;setBusy("");}
  }

  const progressText = progress && (() => {
    const action = progress.mode === "preview" ? "核对" : "导入";
    const count = `${progress.processed.toLocaleString()} / ${progress.total.toLocaleString()}`;
    const bytes = `${byteCount(progress.processed)} / ${byteCount(progress.total)}`;
    switch (progress.stage) {
      case "loading": return "正在读取并校验数据包";
      case "zip_entries": return `正在检查压缩包条目 · ${count}`;
      case "unpacking": return `正在解压数据包 · ${bytes}`;
      case "checking_files": return `正在校验文件 · 已处理 ${progress.processed.toLocaleString()} 项`;
      case "reading_json": return `正在读取数据文件 · ${bytes}`;
      case "decoding": return "正在解析数据包";
      case "validating_records": return `正在检查数据记录 · ${count}`;
      case "validating_files": return `正在核对文件引用 · ${count}`;
      case "inspecting_records": return `正在整理数据包信息 · ${count}`;
      case "preparing": return progress.mode === "inspect" ? "正在整理数据包信息" : `正在准备${action}范围`;
      case "snapshot": return progress.total > 0 ? `正在复制预览数据库 · ${count} 页` : "正在准备预览数据库";
      case "records": return `正在${action}记录 · ${count}`;
      case "finishing": return progress.mode === "inspect" ? "正在整理数据包信息" : `正在整理${action}结果`;
      case "history": return `正在${progress.mode === "preview" ? "核对" : "记录"}变更与索引 · ${count}`;
      case "committing": return "正在提交事务，请等待结果";
    }
  })();

  async function searchExternal(pages:(string|null)[]=[null]) {
    if(!externalQuery.trim()||busy)return;
    setBusy("正在查找工作区对象");setFailure("");
    try{
      const result=await request<List<SearchHit>>(token,"search query",{query:externalQuery.trim(),include_archived:true,
        limit:100,cursor:pages.at(-1)??null});
      setExternalItems(result.items.map(hit=>hit.record).filter(record=>
        ["category","topic","reference","resource","section","attachment"].includes(record.kind)));
      setExternalTerm(externalQuery.trim());setExternalPages(pages);setExternalNext(result.next_cursor);
    }catch(error){setFailure(errorText(error));}finally{setBusy("");}
  }

  async function openResult(id:string) {
    if(!onOpen||busy)return;
    setBusy("正在定位工作区对象");setFailure("");
    try {
      const {record,archived}=await locateImportResult(token,id);
      onClose();onOpen(record,archived);
    }catch(error){setFailure(errorText(error));}
    finally{setBusy("");}
  }

  const shown = summary?.data.report ?? ready?.plan.report;
  const allowedParent = !topicTarget && parentRole !== null && !returning;
  const optionsLocked = !!busy;
  return <Modal title={promptsOnly ? "导入提示词模板" : topicTarget ? "导入具体选题" : "导入科研数据"} wide className="import-dialog" onClose={() => { if (!busy) onClose(); }}>
    <div className="import-scroll">
    {unconfirmed ? <>
      <p className="quiet-note">待核对导入批次 {unconfirmed.operation} · {unconfirmed.name}。</p>
      {checkingReceipt && <p role="status">正在查询原批次回执</p>}
    </> : <>
    {promptsOnly ? <p className="quiet-note">支持提示词库导出的模板包。遇到相同模板 ID 时保留本地版本。</p>
      : topicTarget ? <p className="quiet-note path-hint">目标方向 · {paths.get(topicTarget.id) ?? label(topicTarget)}</p>
      : unclassifiedContext && !details ? <p className="quiet-note">默认位置 · 未分类</p>
      : context?.kind === "topic" ? <p className="quiet-note">当前选题 · {paths.get(context.id) ?? label(context)}。新增选题默认挂到其主方向，更新目标按包内记录匹配。</p>
      : context && !details && <p className="quiet-note">{context.kind === "category" ? "默认上级分类" : "当前板块"} · {label(context)}</p>}
    <div className="import-files">
      <Button icon={FileArchive} onClick={() => void choose(false)} disabled={optionsLocked}>选择 JSON 或 ZIP</Button>
      {!topicTarget && <Button icon={FolderOpen} onClick={() => void choose(true)} disabled={optionsLocked}>选择包文件夹</Button>}
      {source && <span className="muted">{source.name}</span>}
      {source && !details && <Button onClick={() => void choose()} disabled={!!busy}>按当前限额读取</Button>}
    </div>
    {topicTarget && !source && <p className="muted">无附件时选择 JSON，含附件时选择包含 JSON 和附件的 ZIP。</p>}
    {!summary && <PackageLimitFields limits={limits} disabled={optionsLocked} onChange={value => {
      setLimits(value); setDetails(null); setReady(null);
    }}/>}
    </>}
    {!unconfirmed && details && <div className="import-details">
      <h3>{details.manifest.title}</h3>
      <p className="muted">{topicTarget && `${eligibleScopePaths.length.toLocaleString()} 个具体选题 · `}
        {details.records.length.toLocaleString()} 条包内记录 · {(details.total_bytes / 1024).toLocaleString(undefined, { maximumFractionDigits: 1 })} KiB</p>
      {!summary && <fieldset disabled={optionsLocked} className="import-options">
        {sourceTask && details.only_create && !expectedTaskId && (
          <label className="check-field"><input type="checkbox" checked={portable} onChange={event => {
            setPortable(event.target.checked); changeImportScope();
          }}/> 作为普通新增包导入</label>
        )}
        {unclassifiedBlocked && <p className="inline-alert">{returning
          ? "原任务回写使用任务目标。要导入未分类，请选择「作为普通新增包导入」。"
          : "请选择同类型的方向或选题作为导入范围；其他数据请从右上角导入。"}</p>}
        {returning && <div className="output-result">
          <strong>原任务 {details.manifest.source.task_id}</strong>
          <p>来源工作区 {details.manifest.source_workspace_id ?? "未声明"}</p>
          {task && <p>{task.payload.target.title} · 可新增 {task.payload.scope.create_rules.map(rule => rule.kind).join("、") || "无"}
            {task.payload.scope.topic_limit !== null && ` · 选题上限 ${task.payload.scope.topic_limit}`}
            {targetFieldCount > 0 && ` · 授权更新目标的 ${targetFieldCount} 项属性`}
            {` · 授权更新 ${Object.keys(task.payload.scope.update_rules).filter(id => id !== task.payload.target.id).length} 个板块`}
            {task.status !== "open" && " · 任务已关闭或取消"}</p>}
          {taskError && <p className="form-error">{taskError}</p>}
        </div>}
        {allowedParent && <LocationPicker key={source?.ticket} name={topicScope ? "目标方向" : "上级分类"}
          choices={locations} value={parent} disabled={!!busy} onChange={id => {
          setParent(id); changeImportScope();
        }}>
          <option value="">{topicScope ? "依据包内容或显式映射" : "保留包内层级，根记录可直接挂在工作区"}</option>
          {canMountAtRoot&&<option value="root">把选中根记录挂到工作区根目录</option>}
          {canUseUnclassified&&<option value={UNCLASSIFIED_PARENT}>未分类</option>}
        </LocationPicker>}
        {allowedParent && parent && parent !== "root" && !singleRoot && <p className="quiet-note path-hint">所选位置 · {mountUnclassified?"未分类":paths.get(parent) ?? parent}</p>}
        {singleRoot && !returning && selectedDestination !== null && <dl className="metadata-grid">
          <div><dt>来源路径</dt><dd className="path-hint">{singleRoot.path}</dd></div>
          <div><dt>拟挂载路径</dt><dd className="path-hint">{[selectedDestination, rename[singleRoot.record.key]?.trim() || singleRoot.record.title || singleRoot.record.key].filter(Boolean).join(" / ")}</dd></div>
        </dl>}
        {selectedRoots.length > 1 && parentRole === null && !returning && <p className="quiet-note">所选节点包含分类或方向和具体选题，将沿用包内层级。</p>}
        {missing && !returning && <div className="output-result">
          <h4>映射包外引用</h4><p className="muted">来源 ID {missing}</p>
          <label>查找本地对象<input type="search" value={externalQuery} onChange={event=>{
            setExternalQuery(event.target.value);setExternalTerm(null);setExternalItems([]);setExternalPages([null]);setExternalNext(null);
          }}/></label>
          <Button disabled={!externalQuery.trim()} onClick={()=>void searchExternal()}>搜索工作区</Button>
          {externalTerm===null&&<p className="muted">初始只列出部分记录；可搜索整个工作区并翻页选择。</p>}
          <label>选择本地记录<select value={mapping[missing] ?? ""}
            onChange={event => {
              const id=event.target.value;
              const record=externalOptions.find(item=>item.id===id);
              if(record)setMappedLabels(current=>({...current,[id]:`${paths.get(id)??label(record)} · ${record.kind}`}));
              setMapping(previous => ({ ...previous, [missing]: id })); changeImportScope();
            }}>
            <option value="">请选择本地目标</option>
            {!!mapping[missing]&&<option value={mapping[missing]}>{mappedLabels[mapping[missing]]??mapping[missing]}</option>}
            {externalOptions
              .filter(record=>record.id!==mapping[missing])
              .map(record => <option key={record.id} value={record.id}>{paths.get(record.id) ?? label(record)} · {record.kind}</option>)}
          </select></label>
          {externalTerm!==null&&<div className="inline-actions">
            <Button disabled={externalPages.length===1} onClick={()=>void searchExternal(externalPages.slice(0,-1))}>上一页</Button>
            <span className="muted" role="status">第 {externalPages.length} 页 · 本页 {externalOptions.length} 项</span>
            <Button disabled={!externalNext} onClick={()=>void searchExternal([...externalPages,externalNext])}>下一页</Button>
          </div>}
          <label>或指定本地 UUID<input value={mapping[missing]??""} onChange={event=>{
            setMapping(previous=>({...previous,[missing]:event.target.value.trim()}));changeImportScope();
          }}/></label>
        </div>}
        {canChooseScope && eligibleScopePaths.length > 0 &&
          <details><summary>选择部分{scopeName}{selectedRoots.length ? " · 已选 " + selectedRoots.length + " 项" : ""}</summary>
          <label>搜索{scopeName}<input type="search" value={scopeQuery} placeholder="输入名称或包内路径" onChange={event => {
            setScopeQuery(event.target.value); setScopePage(0);
          }}/></label>
          <label className="check-field"><input type="checkbox" checked={onlySelectedRoots}
            disabled={!onlySelectedRoots && !selectedRoots.length} onChange={event=>{
              setOnlySelectedRoots(event.target.checked);setScopePage(0);
            }}/>仅看已选</label>
          <p className="muted">{selectedRoots.length ? "导入已选节点、下级和所需依赖。" : "未勾选时按包内原范围导入。"}</p>
          {scopeMatches.slice(scopeIndex * 40, (scopeIndex + 1) * 40).map(({record,path}) => {
            const covered = hasSelectedAncestor(record.key, scope.parents, scopeKeys);
            return <label key={record.key} className="check-field"><input type="checkbox" disabled={covered}
              checked={covered || scopeKeys.has(record.key)}
              onChange={event => {
                const checked = event.target.checked;
                const added = new Set([record.key]);
                setSelectedRoots(current => checked
                  ? [...current.filter(key => !hasSelectedAncestor(key, scope.parents, added)), record.key]
                  : current.filter(key => key !== record.key));
                changeImportScope();
              }}/><span>{path}{covered && <small className="muted">（随已选上级导入）</small>}</span></label>;
          })}
          {!scopeMatches.length && <p className="muted">没有匹配项</p>}
          <Pagination page={scopeIndex} pages={scopePages} label="导入选区分页" onChange={setScopePage}/>
        </details>}
        {sourceSnapshot && !returning && !promptsOnly && <>
          <label className="check-field"><input type="checkbox" checked={adoptTemplate} onChange={event => {
            setAdoptTemplate(event.target.checked); setReady(null);
          }}/> 采用来源内容模板</label>
          <label className="check-field"><input type="checkbox" checked={adoptEvaluation} onChange={event => {
            setAdoptEvaluation(event.target.checked); setReady(null);
          }}/> 采用来源的当前评估选择</label>
          {(clearChoices > 0 || omittedChoices > 0) && <p className="muted">来源明确清空 {clearChoices} 项 · 来源省略当前选择 {omittedChoices} 项</p>}
        </>}
        {templateConflict && !returning && <div className="output-result">
          <p>来源模板 · {templateConflict.title}{templateConflict.version>0?" · v"+templateConflict.version:""}</p>
          <label>选择本地等价版本或另存来源
          <select value={copyTemplates.includes(templateConflict.key)?"copy":
            templateMap[templateConflict.key]?`${templateMap[templateConflict.key]?.id}/${templateMap[templateConflict.key]?.version}`:""}
            onChange={event => {
              const choice=event.target.value;
              const selected=templateConflict.equivalents.find(template=>`${template.id}/${template.version}`===choice);
              setTemplateMap(current=>{
                const next={...current};
                if(selected)next[templateConflict.key]={id:selected.id,version:selected.version};
                else delete next[templateConflict.key];
                return next;
              });
              setCopyTemplates(current=>choice==="copy"?[...new Set([...current,templateConflict.key])]:
                current.filter(key=>key!==templateConflict.key));
              clearSnapshotReview();
            }}>
            <option value="">请选择</option><option value="copy">以独立模板另存来源版本</option>
            {templateConflict.equivalents.map(template => <option key={`${template.id}/${template.version}`}
              value={`${template.id}/${template.version}`}>{template.title} v{template.version}</option>)}
          </select></label>
        </div>}
        {personalConflict && !returning && <label className="check-field"><input type="checkbox" checked={personal.includes(personalConflict)}
          onChange={event => { setPersonal(current => event.target.checked ? [...current, personalConflict] : current.filter(id => id !== personalConflict)); setReady(null); }}/>允许更新此个人板块 {personalConflict}</label>}
        {missingMapped && <div className="output-result">
          <p>{titles.get(missingMapped.key) || missingMapped.key} 已删除或不可用。可先恢复该对象，或排除相关记录后继续。</p>
          {(missingMapped.kind !== "reference" || missingMapped.referenceSkip) && <Button onClick={() => {
            if (missingMapped.kind === "reference") setReferenceChoices(current => ({...current,[missingMapped.key]:{action:"skip"}}));
            else {setSkip(current => [...new Set([...current,missingMapped.key])]); changeImportScope();}
            setMissingMapped(null);setFailure("");setReady(null);
          }}>跳过此记录并继续</Button>}
        </div>}
        {blockedRecord && <div className="inline-alert">
          {blockedRecord.dependency ? <p>「{titles.get(blockedRecord.key) || blockedRecord.key}」仍依赖已排除的「{titles.get(blockedRecord.dependency) || blockedRecord.dependency}」。</p>
            : <p>「{titles.get(blockedRecord.key) || blockedRecord.key}」超出了任务授权。可排除此记录后重新回写。</p>}
          <Button onClick={() => {
            setSkip(current => [...new Set([...current, blockedRecord.key])]);
            changeImportScope();
            setNotice(`已排除「${titles.get(blockedRecord.key) || blockedRecord.key}」，请重新${returning ? "回写结果" : "导入"}。`);
          }}>{blockedRecord.dependency ? "排除这条依赖记录" : "排除此记录"}</Button>
        </div>}
        {referenceMetadataKey && <div className="inline-alert">
          <p><strong>{titles.get(referenceMetadataKey) || referenceMetadataKey}</strong> 缺少可核对的书目信息。</p>
          <p>可在来源包补充 DOI、其他标准标识、原始链接，或作者（或发布机构）和年份（或刊物），然后重新读取。</p>
          <Button onClick={() => {
            setReferenceChoices(current => ({...current,[referenceMetadataKey]:{action:"skip"}}));
            setRename(current => { const next = {...current}; delete next[referenceMetadataKey]; return next; });
            clearSnapshotReview();setReferenceMetadataKey(null);setFailure("");
            setNotice(`已选择跳过「${titles.get(referenceMetadataKey) || referenceMetadataKey}」，请重新点击导入。`);
          }}>跳过这篇文献及其关联</Button>
        </div>}
        {archivedReferenceLink && <div className="inline-alert">
          <p>复用的文献关联已归档。可单独取消归档后继续，也可排除此关联；取消归档不会随取消导入而撤销。</p>
          <div className="inline-actions"><Button onClick={()=>void restoreReferences([archivedReferenceLink])}>取消归档关联</Button>
            <Button onClick={()=>{setSkip(current=>[...new Set([...current,archivedReferenceLink.key])]);changeImportScope();
              setArchivedReferenceLink(null);setFailure("");setReady(null);}}>排除此关联</Button></div>
        </div>}
        {referenceConflicts.length > 0 && <ReferenceImportReview conflicts={referenceConflicts} choices={referenceChoices}
          onRestore={records=>void restoreReferences(records)}
          onChange={(key, choice) => {
            setReferenceChoices(current => {
              const next = {...current};
              if (choice) next[key] = choice;
              else delete next[key];
              return next;
            });
            if(choice)setRename(current=>{const next={...current};delete next[key];return next;});
            setReady(null);
          }}/>}
        <details open={promptsOnly || undefined}><summary>{promptsOnly ? "模板清单" : "排除指定记录"}{skip.length ? `（已排除 ${skip.length} 项）` : ""}</summary>
          <label>查找记录<input type="search" value={skipQuery} onChange={event => {
            setSkipQuery(event.target.value);setSkipPage(0);
          }}/></label>
          <label className="check-field"><input type="checkbox" checked={onlySkipped} onChange={event=>{
            setOnlySkipped(event.target.checked);setSkipPage(0);
          }}/>只看已排除的记录</label>
          <p className="muted" role="status">匹配 {skipMatches.length.toLocaleString()} 条 · 已排除 {skip.length.toLocaleString()} 条</p>
          <div className="export-choices">{skipMatches.slice(skipIndex*40,(skipIndex+1)*40).map(record =>
            <label key={record.key} className="check-field"><input type="checkbox" checked={skipped.has(record.key)}
              onChange={event => {setSkip(current => event.target.checked ? [...current, record.key] : current.filter(key => key !== record.key));
                changeImportScope();}}/>
              {record.title || record.key}
              {promptsOnly
                ? record.source_revision !== null && ` · 来源修订 ${record.source_revision}`
                : ` · ${record.kind}${record.title ? ` · ${record.key}` : ""}`}</label>)}</div>
          {!skipMatches.length&&<p className="muted">没有匹配的记录</p>}
          <Pagination page={skipIndex} pages={skipPages} label="排除记录分页" onChange={setSkipPage}/>
        </details>
        {!returning && decisions.length > 0 && <details><summary>处理数据差异 · {decisions.length} 项</summary>
          <label>查找有差异的记录<input type="search" value={decisionSearch}
            onChange={event=>{setDecisionSearch(event.target.value);setDecisionPage(0);}}/></label>
          {decisionRows.length===0&&<p className="muted">没有匹配的记录</p>}
          {decisionRows.slice(decisionIndex*25,(decisionIndex+1)*25).map(record => <div key={record.record_key} className="output-result">
            <strong>{recordByKey.get(record.record_key)?.title ?? record.record_key}</strong>
            {ready&&<Button variant="ghost" onClick={()=>setReviewing(record.record_key)}>核对本地与来源</Button>}
            {record.selectable_fields.map(field => <label key={field} className="check-field"><input type="checkbox" checked={Boolean(merge[record.record_key]?.includes(field))}
              onChange={event => {
                const checked=event.target.checked;
                setMerge(current=>{
                  const next={...current};
                  const fields=checked ? [...new Set([...(current[record.record_key] ?? []),field])] :
                    (current[record.record_key] ?? []).filter(value=>value!==field);
                  if(fields.length)next[record.record_key]=fields;else delete next[record.record_key];
                  return next;
                });
                setReady(null);
              }}/>采用来源 {field}</label>)}
            {details.only_create && ["category", "topic", "reference", "resource"].includes(record.kind) &&
              !(topicTarget && record.kind === "reference") &&
              <label>新名称（另建）<input value={rename[record.record_key] ?? ""} onChange={event => {
                const value=event.target.value;
                setRename(current => ({...current, [record.record_key]: value}));
                if(record.kind==="reference" && value.trim())setReferenceChoices(current=>{
                  const next={...current};delete next[record.record_key];return next;
                });
                setReady(null);
              }}/></label>}
          </div>)}
          {lastDecisionPage>0&&<div className="evaluation-controls">
            <Button disabled={decisionIndex===0} onClick={()=>setDecisionPage(decisionIndex-1)}>上一页</Button>
            <span className="muted">第 {decisionIndex+1} 页 / {lastDecisionPage+1} 页</span>
            <Button disabled={decisionIndex>=lastDecisionPage} onClick={()=>setDecisionPage(decisionIndex+1)}>下一页</Button>
          </div>}
        </details>}
      </fieldset>}
    </div>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    {notice && <p role="status" className="quiet-note">{notice}</p>}
    {busy && <div role="status" className="quiet-note exchange-progress">
      <p>{progressText || busy}</p>
      {progress && progress.total > 0 && <progress max={progress.total} value={progress.processed} aria-label="当前阶段进度"/>}
      {cancelNote && <p>{cancelNote}</p>}
    </div>}
    {shown && <section className="import-preview" aria-label="导入影响">
      <h3>{summary ? "导入已提交" : "数据差异"}</h3>
      {ready&&!summary&&<p className="muted">{ready.plan.entries.toLocaleString()} 个包内条目 · {ready.plan.bytes.toLocaleString()} 字节</p>}
      {summary&&<p className="muted">导入批次 {summary.operation_id} · 工作区修订 {summary.workspace_revision}</p>}
      <ImportReportView key={summary?.operation_id??ready?.plan.plan} report={shown} titles={titles}
        onReview={ready&&!busy?row=>setReviewing(row.record_key):undefined}
        onOpen={summary&&!undone&&onOpen&&!busy?id=>void openResult(id):undefined}/>
      {summary&&<Status>{undone?"此批次已撤销":summary.changed?"当前工作区已更新":"本次无需写入业务变更"}</Status>}
    </section>}
    </div>
    <div className="modal-actions">
      {importJob && <Button onClick={() => void cancelImport()} disabled={cancelPending || cancelRequested || progress?.cancellable === false}>
        {cancelRequested ? "正在取消" : busy === "正在读取数据包" ? "取消读取" : busy === "正在核对数据差异" ? "取消核对" : "取消导入"}
      </Button>}
      <Button onClick={onClose} disabled={!!busy}>{summary ? "完成" : "关闭"}</Button>
      {unconfirmed && <>
        <Button onClick={()=>void resumeImport("forget")} disabled={!!busy||checkingReceipt}>结束跟踪</Button>
        <Button onClick={()=>void resumeImport("check")} disabled={!!busy||checkingReceipt}>查询回执</Button>
        <Button icon={Check} variant="primary" onClick={()=>void resumeImport("retry")} disabled={!!busy||checkingReceipt}>核对并重试</Button>
      </>}
      {summary?.changed&&!undone&&<Button icon={RotateCcw} onClick={()=>setUndo(true)} disabled={!!busy}>撤销导入</Button>}
      {details && !summary && !unconfirmed && !returning && !topicTarget && <Button onClick={() => void runImport(false)}
        disabled={!!busy || unclassifiedBlocked || referenceConflicts.some(conflict=>!referenceChoices[conflict.record_key])}>查看差异</Button>}
      {details && !summary && !unconfirmed && <Button icon={Check} variant="primary" onClick={() => void runImport(true)}
        disabled={!!busy || unclassifiedBlocked || (!returning && renamesNeedReview) || referenceConflicts.some(conflict=>!referenceChoices[conflict.record_key])}>
        {returning ? "回写结果" : "导入"}
      </Button>}
    </div>
    {reviewing&&ready&&<ImportReviewDialog token={token} keyToReview={reviewing} options={ready.options} plan={ready.plan.plan}
      onClose={()=>setReviewing(null)} onStale={code=>{
        setReviewing(null);clearSnapshotReview();clearReferenceReview();
        if(code==="SOURCE_CHANGED") {setDetails(null);setFailure("数据包已变化，请重新读取并选择导入范围。");}
        else {setAdoptTemplate(false);setAdoptEvaluation(false);setFailure("工作区已变化，请重新查看差异。");}
      }}/>}
    {undo&&summary&&<ImportUndo token={token} batchId={summary.operation_id} onClose={()=>setUndo(false)}
      onDone={()=>{setUndo(false);setUndone(true);onChanged();}}/>}
  </Modal>;
}

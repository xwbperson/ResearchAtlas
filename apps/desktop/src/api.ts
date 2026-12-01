import { invoke } from "@tauri-apps/api/core";

export type RecordKind =
  | "category" | "topic" | "section" | "reference" | "resource"
  | "attachment" | "attachment_folder" | "relation" | "reference_evidence"
  | "evaluation" | "prompt";

export interface Item {
  id: string;
  kind: RecordKind;
  scope_id: string | null;
  fields: Record<string, unknown>;
  body_hash: string | null;
  body_path: string | null;
  revision: number;
  created_at: string;
  updated_at: string;
  archived_at: string | null;
  deleted_at: string | null;
  delete_batch_id: string | null;
  source: string;
}

export interface TrashPurgePreview {
  batch_id: string;
  workspace_revision: number;
  items: { id: string; title: string; kind: RecordKind; parent: string | null; deleted_at: string | null; is_root: boolean }[];
  blockers: { reason: string; related_id: string }[];
}

export function previewTrashPurge(token: string, batch: string) {
  return invoke<TrashPurgePreview>("preview_trash_purge", { token, batch });
}

export function applyTrashPurge(token: string, operation: string, preview: TrashPurgePreview, confirmation: string) {
  return invoke<{ data: { purged_records: number } }>("apply_trash_purge", {
    token, operation, batch: preview.batch_id, expectedRevision: preview.workspace_revision, confirmation,
  });
}

export interface Info {
  workspace_id: string;
  workspace_revision: number;
  schema_version: number;
  name: string;
  category_count: number;
  topic_count: number;
  reference_count: number;
  indexes_available?: boolean;
  recovery_check_pending?: boolean;
}

export interface ActiveWorkspace {
  token: string;
  path: string;
  info: Info | (Pick<Info, "workspace_id" | "schema_version" | "name"> & { workspace_revision: number | null });
  recovery_required: boolean;
  schema_repair_required?: boolean;
}

export interface RecentWorkspace { name: string; path: string }
export interface TreeEntry { depth: number; record: Item }

export function readTreeSnapshot(token:string, includeArchived:boolean, knownStamp:string|null) {
  return request<{stamp:string;items:TreeEntry[]|null}>(token,"category tree-snapshot",{
    include_archived:includeArchived,known_stamp:knownStamp,
  });
}
export interface GraphEdge {
  id: string; from: string; to: string; kind: string; note: string | null;
  source?: string; source_note?: string | null; revision?: number;
  updated_at?: string; archived_at?: string | null;
}
export interface ResearchGraph { nodes: TreeEntry[]; edges: GraphEdge[]; hidden: number }
export interface SearchHit { record: Item; path: string[]; excerpt: string | null; archived: boolean }
export interface List<T> { items: T[]; next_cursor: string | null }
export interface ExportReceipt {
  id: string;
  exported_at: string;
  format: string;
  path: string;
  records: number | null;
  package_id: string | null;
}

export function listExportHistory(token: string, before: string | null = null) {
  return invoke<List<ExportReceipt>>("list_export_history", { token, before });
}
export interface BatchResult<T = Item> { data: { results: T[] }; workspace_revision: number }

export async function applyRecordFieldBatch(token:string, records:readonly Item[], fields:Record<string,string|null>) {
  const operationId=crypto.randomUUID();
  try {
    return await request<BatchResult>(token,"batch apply",{operation_id:operationId,operations:records.map(record=>({
      action:"update",id:record.id,expect_revision:record.revision,fields,
    }))});
  } catch(error) {
    const committed=await request<BatchResult|null>(token,"batch status",{operation_id:operationId}).catch(()=>null);
    if(!committed)throw error;
    return committed;
  }
}
export interface Markdown {
  record: Item;
  body: string | null;
  actual_hash: string | null;
  state: "available" | "unregistered" | "missing" | "external_edit" | "invalid_utf8";
  unregistered_file?: string | null;
}
export interface Draft { id: string; body: string; base_revision: number; base_hash: string | null; saved_at?: string }
export interface Template {
  id: string;
  version: number;
  kind: "content" | "score";
  title: string;
  applicable_to: string[];
  definition: Record<string, unknown>;
  builtin: boolean;
}
export interface DoctorReport {
  healthy: boolean;
  pending_assets: number;
  registered_bodies: number;
  active_journals: string[];
  recovery_check_pending?: boolean;
  search_index_needs_rebuild?: boolean | null;
  issues: {code: string; record_id: string | null; path: string | null; message: string; details: Record<string, unknown> | null}[];
}
export interface RepairPlan {
  recovery_id: string;
  capture: string;
  capture_sha256: string;
  backup: string;
  repair:
    | {kind: "blocked_journal"; original: {operation_id: string; entries: RepairJournalEntry[]}; committed: boolean; paths: RepairPath[]}
    | {kind: "body"; id: string; source: string; target: RepairPath}
    | {kind: "asset"; sha256: string; source: string; target: RepairPath};
}
interface RepairPath { path: string; current: string | null; target: string | null }
interface RepairJournalEntry { path: string; before: string | null; after: string | null }
export interface TaskPayload {
  task_id: string; workspace_id: string; target: {id: string; title: string; kind: string; role: string};
  task_type: string; created_at: string;
  context_files: {path:string;size_bytes:number;sha256:string}[];
  scope: {topic_limit: number | null; create_rules: {kind: string}[];
    update_rules: Record<string, {fields: string[]; allow_body: boolean}>; read_only_refs: string[]};
}
export interface TaskPreview {operation_id:string;plan:string;payload:TaskPayload;prompt:string}
export interface ResearchTask {
  payload: TaskPayload;
  prompt: string;
  status: "open" | "closed" | "cancelled";
  output_status: string;
  output_path: string | null;
  returns: string[];
}
export type ExportFormat =
  | "zip" | "directory" | "markdown" | "markdown_objects" | "markdown_sections"
  | "html" | "json" | "csv";
export interface PackageLimits { entries: number; single_bytes: number; total_bytes: number; compression_ratio: number; records: number }
export const DEFAULT_PACKAGE_LIMITS: PackageLimits = { entries: 250000, single_bytes: 2 * 1024 ** 3, total_bytes: 10 * 1024 ** 3, compression_ratio: 1000, records: 250000 };

export function request<T>(token: string, command: string, payload: Record<string, unknown> = {}): Promise<T> {
  return invoke<T>("research_request", { token, command, payload });
}

export async function rebuildSearchIndex(token: string) {
  const {data} = await request<{data: {indexed: number; unavailable_bodies: string[]}}>(token, "workspace rebuild-index");
  return data;
}
export interface ImportProgressEvent {
  token: string; job: string; mode: "inspect" | "preview" | "apply";
  stage: "loading" | "zip_entries" | "unpacking" | "checking_files" | "reading_json" | "decoding" |
    "validating_records" | "validating_files" | "inspecting_records" | "preparing" | "snapshot" | "records" | "finishing" | "history" | "committing";
  processed: number; total: number; cancellable: boolean;
}
export interface ExportProgressEvent {
  token:string; job:string;
  stage:"reading"|"selecting"|"gathering"|"history"|"rendering"|"writing"|"finalizing"|"publishing";
  processed:number; total:number; cancellable:boolean;
}
export function beginExchangeJob(token:string|null, job:string, kind:"import"|"export"|"backup"|"restore") {
  return invoke<void>("begin_exchange_job", {token, job, kind});
}
export function cancelExchangeJob(token:string|null, job:string) {
  return invoke<boolean>("cancel_exchange_job", {token, job});
}
export function endExchangeJob(token:string|null, job:string) {
  return invoke<void>("end_exchange_job", {token, job});
}
export function importRequest<T>(token: string, command: "import inspect" | "import preview" | "import apply", payload: Record<string, unknown>, progressId: string) {
  return invoke<T>("research_request", {token, command, payload, progressId});
}
export function previewExport<T>(token:string, payload:Record<string, unknown>, progressId:string) {
  return invoke<T>("research_request", {token, command:"export preview", payload, progressId});
}
export function pickWorkspace(name?: string, sample = false) {
  return invoke<ActiveWorkspace | null>("select_workspace", { createName: name ?? null, sample });
}
export function recentWorkspaces() { return invoke<RecentWorkspace[]>("recent_workspaces"); }
export function forgetRecentWorkspace(path: string) { return invoke<void>("forget_recent_workspace", { path }); }
export function openRecent(path: string) { return invoke<ActiveWorkspace>("open_recent", { path }); }
export function openLastWorkspace() { return invoke<ActiveWorkspace|null>("open_last_workspace"); }
export function saveRescue(body: string) { return invoke<boolean>("save_rescue_markdown", { body }); }
export function saveTemplateJson(token: string, id: string, version: number) {
  return invoke<boolean>("save_template_json", { token, id, version });
}
export async function saveMapImage(token: string, format: "svg" | "png", image: Blob) {
  return invoke<boolean>("save_map_image", await image.arrayBuffer(), {
    headers: { "x-researchatlas-token": token, "x-researchatlas-format": format },
  });
}
export function chooseMarkdown(token: string) { return invoke<string | null>("choose_markdown", { token }); }
export function chooseImport(token: string, directory: boolean) {
  return invoke<{ ticket: string; name: string } | null>("choose_import", { token, directory });
}
export type BibliographyFormat = "bibtex" | "ris" | "csv";
export function chooseBibliography(token: string) {
  return invoke<{ticket: string; name: string} | null>("choose_bibliography", {token});
}
export function exportBibliography(token: string, format: BibliographyFormat, ids: string[] | null, includeArchived: boolean) {
  return invoke<{path: string; records: number} | null>("export_bibliography", {token, format, ids, includeArchived});
}
export function chooseAttachments(token: string, owner: string, directory: boolean, folderId: string | null = null) {
  return invoke<BatchResult | null>("choose_attachments", { token, owner, directory, folderId });
}
export function chooseAttachmentVersion(token: string) {
  return invoke<{ticket:string;name:string}|null>("choose_attachment_version", {token});
}
export function saveAttachment(token: string, attachment: string) {
  return invoke<boolean>("save_attachment", { token, attachment });
}

export function saveAttachmentLinks(token: string, owner: string, linkIds: string[], directoryName: string) {
  return invoke<{path:string;records:number} | null>("save_attachment_links", {token, owner, linkIds, directoryName});
}
export function exportResearch(token: string, format: ExportFormat, scope: Record<string, unknown>, directoryName: string | null, limits: Partial<PackageLimits> = {}, plan?:string, progressId?:string) {
  return invoke<{path: string; index_path?: string; report_files?: number; attachment_directory?: string | null; attachment_files?: number} | null>(
    "export_research", { token, format, scope, limits, directoryName, plan:plan??null, progressId:progressId??null });
}
export function backupWorkspace(token: string, progressId?:string) {
  return invoke<{path: string; draft_files: number} | null>("back_up_workspace", { token, progressId });
}
export interface RestoreSource {
  ticket:string;path:string;
  preview:{plan:string;name:string;workspace_id:string;workspace_schema_version:number;workspace_revision:number;
    created_at:string;files:number;bytes:number;body_files:number;asset_files:number;history_files:number;draft_files:number};
}
export interface RestoreDestination {path:string;existing_empty:boolean}
export function inspectRestoreBackup(progressId?:string) {
  return invoke<RestoreSource|null>("inspect_restore_backup", {progressId});
}
export function chooseRestoreDestination(ticket:string,name:string) {
  return invoke<RestoreDestination|null>("choose_restore_destination",{ticket,name});
}
export function restoreWorkspace(ticket:string, progressId?:string, independent = false) {
  return invoke<ActiveWorkspace>("restore_workspace", {ticket,progressId,independent});
}
export function openRestoredWorkspace(ticket:string) {
  return invoke<ActiveWorkspace>("open_restored_workspace", {ticket});
}
export function cloneWorkspace(token: string, name: string) {
  return invoke<ActiveWorkspace | null>("clone_workspace", { token, name });
}
export function synchronizeWorkspace(token: string) {
  return invoke<number>("synchronize_workspace", { token });
}
export function chooseRepair(token: string, recordId: string | null, assetSha256: string | null) {
  return invoke<RepairPlan | null>("choose_repair_plan", { token, recordId, assetSha256 });
}
export function applyRepair(token: string, id: string) {
  return invoke<{doctor: DoctorReport; backup: {status: string; result?: {path?: string}; error?: {message: string}}}>(
    "apply_repair_plan", { token, id },
  );
}
export function exportTask(token: string, id: string) {
  return invoke<ResearchTask | null>("export_task_archive", { token, id });
}
export function setAttachmentDropTarget(token: string, registration: string, owner: string | null,
  folderId: string | null, release = false) {
  return invoke<void>("set_attachment_drop_target", { token, registration, owner, folderId, release });
}
export function acceptAttachmentDrop(token: string, registration: string, ticket: string) {
  return invoke<void>("accept_attachment_drop", {token, registration, ticket});
}
export async function linkReferences(token:string, ownerId:string, referenceIds:string[]) {
  const operation_id=crypto.randomUUID();
  type Selection = {data:{
    created:string[];existing:string[];archived_links:string[];archived_references:string[];unavailable:string[];
  }};
  try {
    return (await request<Selection>(token,"reference link-many",{
      owner_id:ownerId,reference_ids:referenceIds,operation_id,
    })).data;
  } catch(error) {
    const receipt=await request<Selection|null>(token,"batch status",{operation_id}).catch(()=>null);
    if(receipt)return receipt.data;
    throw error;
  }
}
export function openResearchLink(url: string) {
  return invoke<void>("open_research_link", { url });
}
export function openAssociatedAttachment(token: string, id: string) {
  return invoke<void>("open_associated_attachment", { token, id });
}
export function revealAttachment(token: string, id: string) {
  return invoke<void>("reveal_attachment", { token, id });
}
export function previewPdfPage(token: string, id: string, page: number) {
  return invoke<{page_count: number; data_url: string}>("preview_pdf_page", { token, id, page });
}

export function errorText(error: unknown) {
  if (typeof error === "object" && error !== null && "message" in error) {
    return String(error.message);
  }
  return error instanceof Error ? error.message : String(error);
}

export function errorCode(error: unknown) {
  return typeof error === "object" && error !== null && "code" in error ? String(error.code) : "";
}

export function displayPath(path: string) {
  return path.replace(/^\\\\\?\\UNC\\/i, "\\\\").replace(/^\\\\\?\\(?=[a-z]:\\)/i, "");
}

export function label(item: Item) {
  return field(item, "title", field(item, "display_name", field(item, "purpose", item.id)));
}

export function field(item: Item, key: string, fallback = "") {
  const value = item.fields[key];
  return typeof value === "string" ? value : fallback;
}

export function words(item: Item, key: string): string[] {
  const value = item.fields[key];
  return Array.isArray(value) ? value.filter((word): word is string => typeof word === "string") : [];
}

export function itemType(item: Item) {
  switch (item.kind) {
    case "category": return item.fields.role === "direction" ? "选题方向" : "普通分类";
    case "topic": return "具体选题";
    case "section": return "调研板块";
    case "reference": return "参考文献";
    case "resource": return "科研资源";
    case "attachment": return "附件";
    case "attachment_folder": return "附件文件夹";
    case "evaluation": return "评估记录";
    case "prompt": return "提示词";
    case "reference_evidence": return "文献证据";
    default: return "关联";
  }
}

export const researchStatus: Record<string, string> = {
  unresearched: "未调研", researching: "调研中", researched: "已整理", needs_update: "待更新",
};
export const decisionStatus: Record<string, string> = {
  candidate: "候选", watching: "继续观察", prioritized: "优先研究", rejected: "暂不考虑",
};

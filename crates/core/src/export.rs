use crate::archive::{
    ArchiveProgress, BundleEntry, preflight, write_bundle_observed, write_report_observed,
};
use crate::assets::{asset_by_hash, inspect_asset_observed, outside_workspace};
use crate::domain::is_content_owner;
use crate::history::record_changes;
use crate::package::{
    BODY_BYTES, ExchangeManifest, ExchangeSource, MANIFEST_BYTES, PackageLimits, PackageType,
    RECORDS_BYTES, WireRef, check_decoded_size,
};
use crate::records::{describe_markdown, field_id, record_page, require_record, required_string};
use crate::report_html::{HtmlSection, render_html};
use crate::templates::{Template, template_by_version};
use crate::workspace::now;
use crate::{Error, Fields, Kind, Record, RecordQuery, Result, Workspace};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    #[default]
    Zip,
    Directory,
    Markdown,
    MarkdownObjects,
    MarkdownSections,
    Html,
    Json,
    Csv,
}

impl ExportFormat {
    fn is_split_markdown(self) -> bool {
        matches!(self, Self::MarkdownObjects | Self::MarkdownSections)
    }

    fn is_reading_output(self) -> bool {
        self.is_split_markdown()
            || matches!(self, Self::Markdown | Self::Html | Self::Json | Self::Csv)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExportScope {
    pub roots: Vec<Uuid>,
    pub title: Option<String>,
    pub update_bodies: bool,
    pub history: bool,
    pub specifications: bool,
    pub descendants: bool,
    pub sections: bool,
    pub personal: bool,
    pub references: bool,
    pub resources: bool,
    pub attachments: bool,
    pub asset_bytes: bool,
    pub evaluations: bool,
    pub evaluation_details: bool,
    pub evaluation_list: bool,
    pub archived: bool,
    pub prompts: bool,
}

impl Default for ExportScope {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            title: None,
            update_bodies: false,
            history: false,
            specifications: false,
            descendants: true,
            sections: true,
            personal: false,
            references: true,
            resources: true,
            attachments: true,
            asset_bytes: true,
            evaluations: true,
            evaluation_details: false,
            evaluation_list: false,
            archived: true,
            prompts: true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExportRequest {
    pub path: PathBuf,
    #[serde(default)]
    pub format: ExportFormat,
    #[serde(default)]
    pub scope: ExportScope,
    #[serde(default)]
    pub limits: PackageLimits,
}

#[derive(Clone, Copy, Debug)]
pub enum ExportProgress {
    Reading { records: usize },
    Selecting,
    Gathering { records: usize, total: usize },
    History { records: usize },
    Rendering,
    Writing { bytes: u64, total: u64 },
    Finalizing,
    Publishing,
}

pub type ExportObserver<'a> = dyn Fn(ExportProgress) -> Result<()> + 'a;

fn progress(observer: Option<&ExportObserver<'_>>, state: ExportProgress) -> Result<()> {
    observer.map_or(Ok(()), |notify| notify(state))
}

fn archive_progress(observer: Option<&ExportObserver<'_>>, state: ArchiveProgress) -> Result<()> {
    progress(
        observer,
        match state {
            ArchiveProgress::Writing { bytes, total } => ExportProgress::Writing { bytes, total },
            ArchiveProgress::Finalizing => ExportProgress::Finalizing,
            ArchiveProgress::Publishing => ExportProgress::Publishing,
        },
    )
}

#[derive(Serialize)]
struct ExportPreview {
    package_type: PackageType,
    roots: Vec<Uuid>,
    records: usize,
    entries: u64,
    bytes: u64,
    largest_file_bytes: u64,
    attachment_files: usize,
    attachment_bytes: u64,
    files: Vec<ExportFilePreview>,
    omitted: Vec<Value>,
    includes_personal_notes: bool,
    default_limits_supported: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    update_targets: Vec<UpdateTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    history: Option<HistoryExportSummary>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    includes_specifications: bool,
}

#[derive(Serialize)]
struct ExportFilePreview {
    path: String,
    size_bytes: u64,
}

fn file_previews(entries: &[BundleEntry]) -> impl Iterator<Item = ExportFilePreview> {
    entries.iter().map(|entry| ExportFilePreview {
        path: entry.path.clone(),
        size_bytes: entry.size,
    })
}

#[derive(Serialize, Default)]
struct HistoryExportSummary {
    changes: usize,
    body_versions: usize,
    omitted: usize,
}

#[derive(Serialize)]
struct ExportedChange {
    record_id: Uuid,
    kind: Kind,
    operation_id: Uuid,
    committed_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_source: Option<String>,
    previous_revision: Option<i64>,
    revision: i64,
    archived: bool,
    deleted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_body: Option<crate::package::FileDeclaration>,
}

#[derive(Serialize)]
struct UpdateTarget {
    id: Uuid,
    kind: Kind,
    title: String,
    owner_title: Option<String>,
    expect_revision: i64,
    expect_body_hash: Option<String>,
    body_file: String,
}

struct ExportData {
    manifest: ExchangeManifest,
    records: Vec<Value>,
    files: BTreeMap<String, BundleEntry>,
    included: BTreeSet<Uuid>,
    report: Vec<ReportRecord>,
    personal: bool,
    evaluation_details: bool,
    evaluation_roots: Vec<Uuid>,
    update_targets: Vec<UpdateTarget>,
    history: Option<HistoryExportSummary>,
    includes_specifications: bool,
}

struct ReportRecord {
    record: Record,
    path: String,
    body: Option<String>,
}

impl Workspace {
    pub fn preview_export(&self, scope: ExportScope, limits: PackageLimits) -> Result<Value> {
        self.preview_export_format(ExportFormat::Zip, scope, limits)
    }

    pub fn preview_export_format(
        &self,
        format: ExportFormat,
        scope: ExportScope,
        limits: PackageLimits,
    ) -> Result<Value> {
        self.preview_export_observed(format, scope, limits, None)
    }

    pub fn preview_export_observed(
        &self,
        format: ExportFormat,
        scope: ExportScope,
        limits: PackageLimits,
        observer: Option<&ExportObserver<'_>>,
    ) -> Result<Value> {
        progress(observer, ExportProgress::Reading { records: 0 })?;
        self.read(|db, manifest| {
            let scope = output_scope(scope, format)?;
            let data = gather(
                self,
                db,
                manifest.workspace_id,
                &manifest.name,
                &scope,
                format.is_reading_output(),
                observer,
            )?;
            progress(observer, ExportProgress::Rendering)?;
            let plan = export_plan(&data, format, &scope, &limits)?;
            let mut preview = if format.is_split_markdown() {
                markdown_directory(data, format, &limits)?.details
            } else if format.is_reading_output() {
                reading_artifact(data, format, "preview.assets", true)?.details
            } else {
                let (_, preview) = package_contents(data, &limits)?;
                json!(preview)
            };
            preview["format"] = json!(format);
            preview["plan"] = json!(plan);
            progress(observer, ExportProgress::Finalizing)?;
            Ok(preview)
        })
    }

    pub fn export_data(&self, request: ExportRequest) -> Result<Value> {
        self.export_reviewed(request, None)
    }

    pub fn export_reviewed(&self, request: ExportRequest, plan: Option<&str>) -> Result<Value> {
        self.export_observed(request, plan, None)
    }

    pub fn export_observed(
        &self,
        request: ExportRequest,
        plan: Option<&str>,
        observer: Option<&ExportObserver<'_>>,
    ) -> Result<Value> {
        progress(observer, ExportProgress::Reading { records: 0 })?;
        let output = outside_workspace(self, &request.path)?;
        self.read(|db, workspace| {
            let reader_output = request.format.is_reading_output();
            let scope=output_scope(request.scope,request.format)?;
            let data = gather(self, db, workspace.workspace_id, &workspace.name, &scope, reader_output, observer)?;
            progress(observer, ExportProgress::Rendering)?;
            if let Some(expected)=plan {
                if export_plan(&data,request.format,&scope,&request.limits)?!=expected {
                    return Err(Error::new("PLAN_STALE","所选内容或导出配置已变化，请重新预览"));
                }
            }
            let mut observe_archive = |state| archive_progress(observer, state);
            if request.format.is_split_markdown() {
                let report = markdown_directory(data, request.format, &request.limits)?;
                write_bundle_observed(&report.entries, &output, true, report.bytes, &mut observe_archive)?;
                let mut details = report.details;
                details["path"] = json!(output);
                details["index_path"] = json!(output.join("index.md"));
                if details["attachment_files"].as_u64().is_some_and(|count| count > 0) {
                    details["attachment_directory"] = json!(output.join("assets"));
                }
                return Ok(details);
            }
            if reader_output {
                return export_reading_report(data, &output, request.format, &mut observe_archive);
            }
            let package_id = data.manifest.package_id;
            let (files, preview) = package_contents(data, &request.limits)?;
            write_bundle_observed(&files, &output, request.format == ExportFormat::Directory, preview.bytes, &mut observe_archive)?;
            Ok(json!({"path": output, "format": request.format, "package_id": package_id, "preview": preview}))
        })
    }
}

fn output_scope(mut scope: ExportScope, format: ExportFormat) -> Result<ExportScope> {
    if scope.evaluation_list {
        if !matches!(format, ExportFormat::Markdown | ExportFormat::Csv)
            || scope.roots.is_empty()
            || !scope.evaluations
            || scope.update_bodies
        {
            return Err(Error::new(
                "INVALID_EXPORT",
                "评估清单需要选择研究对象、包含评估并导出为 Markdown 或 CSV",
            ));
        }
        scope.descendants = false;
        scope.sections = false;
        scope.resources = false;
        scope.attachments = false;
        scope.asset_bytes = false;
        scope.prompts = false;
    }
    if matches!(format, ExportFormat::Csv | ExportFormat::Json) {
        scope.asset_bytes = false;
    }
    Ok(scope)
}

fn export_plan(
    data: &ExportData,
    format: ExportFormat,
    scope: &ExportScope,
    limits: &PackageLimits,
) -> Result<String> {
    let records = crate::journal::digest(&serde_json::to_vec(&data.records)?);
    let files = data
        .files
        .values()
        .map(BundleEntry::declaration)
        .collect::<Vec<_>>();
    let report_paths = data
        .report
        .iter()
        .map(|row| (row.record.id, &row.path))
        .collect::<Vec<_>>();
    Ok(crate::journal::digest(&serde_json::to_vec(&json!({
        "format":format,"scope":scope,"limits":limits,"workspace_id":data.manifest.source_workspace_id,
        "title":data.manifest.title,"type":data.manifest.package_type,"roots":data.manifest.roots,
        "omitted":data.manifest.omitted,"records":records,"files":files,"report_paths":report_paths,
    }))?))
}

fn all_records(
    db: &Connection,
    observer: Option<&ExportObserver<'_>>,
) -> Result<BTreeMap<Uuid, Record>> {
    let mut records = BTreeMap::new();
    let mut cursor = None;
    loop {
        let page = record_page(
            db,
            RecordQuery {
                include_archived: true,
                limit: Some(1000),
                cursor,
                ..Default::default()
            },
        )?;
        for record in page.items {
            records.insert(record.id, record);
        }
        progress(
            observer,
            ExportProgress::Reading {
                records: records.len(),
            },
        )?;
        cursor = page.next_cursor;
        if cursor.is_none() {
            return Ok(records);
        }
    }
}

struct Selection {
    roots: BTreeSet<Uuid>,
    included: BTreeSet<Uuid>,
    expanded: HashSet<Uuid>,
    children: HashMap<Uuid, Vec<Uuid>>,
    omitted: Vec<Value>,
    whole: bool,
}

fn select(
    records: &BTreeMap<Uuid, Record>,
    scope: &ExportScope,
    include_evaluation_details: bool,
) -> Result<Selection> {
    let whole = scope.roots.is_empty();
    let roots: BTreeSet<Uuid> = if whole {
        records
            .values()
            .filter(|record| {
                eligible(record, scope)
                    && (matches!(
                        record.kind,
                        Kind::Reference | Kind::Resource | Kind::Attachment | Kind::Prompt
                    ) || (record.kind == Kind::Category && record.scope_id.is_none()))
            })
            .map(|record| record.id)
            .collect()
    } else {
        scope.roots.iter().copied().collect()
    };
    let mut children: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for record in records.values() {
        if let Some(owner) = export_owner(record)? {
            children.entry(owner).or_default().push(record.id);
        }
    }
    let mut included = BTreeSet::new();
    let mut expanded = HashSet::new();
    let mut omitted = Vec::new();
    let mut excluded = HashSet::new();
    let mut queue: VecDeque<_> = roots.iter().map(|id| (*id, true)).collect();
    while let Some((id, descend)) = queue.pop_front() {
        let Some(record) = records.get(&id) else {
            if roots.contains(&id) {
                return Err(
                    Error::new("RECORD_NOT_FOUND", "所选导出对象不存在或在回收站中")
                        .with_details(json!({"id": id})),
                );
            }
            continue;
        };
        if !eligible(record, scope) {
            if excluded.insert(id) {
                omitted.push(omission(record, "excluded_by_selection"));
            }
            continue;
        }
        let first = included.insert(id);
        if descend && expanded.insert(id) {
            for &child in children.get(&id).into_iter().flatten() {
                if matches!(records[&child].kind, Kind::Category | Kind::Topic)
                    && !scope.descendants
                {
                    continue;
                }
                queue.push_back((child, true));
            }
        }
        if !first {
            continue;
        }
        if let Some(owner) = export_owner(record)? {
            let detach_category_root =
                record.kind == Kind::Category && !whole && roots.contains(&id);
            if !detach_category_root {
                queue.push_back((owner, false));
            }
        }
        if record.kind == Kind::AttachmentFolder {
            if let Some(parent) = record.scope_id {
                queue.push_back((parent, false));
            }
        }
        if record.kind == Kind::Relation {
            if let Some(target) = record.identifier("to_id")? {
                if records.get(&target).is_some_and(|item| {
                    matches!(
                        item.kind,
                        Kind::Reference | Kind::Resource | Kind::Attachment
                    )
                }) {
                    queue.push_back((target, true));
                }
            }
            if let Some(folder) = record.identifier("folder_id")? {
                queue.push_back((folder, false));
            }
        }
        if record.kind == Kind::Evaluation && scope.references && include_evaluation_details {
            for evidence in evidence_ids(record)? {
                queue.push_back((evidence, true));
            }
        }
    }
    // Drop edges and evidence that cannot be restored within the selected scope.
    loop {
        let mut invalid = Vec::new();
        for &id in &included {
            let record = &records[&id];
            let detached = record.kind == Kind::Category && !whole && roots.contains(&id);
            let missing_owner =
                !detached && export_owner(record)?.is_some_and(|owner| !included.contains(&owner));
            let missing_endpoint = record.kind == Kind::Relation
                && record
                    .identifier("to_id")?
                    .is_some_and(|id| !included.contains(&id));
            if missing_owner || missing_endpoint {
                invalid.push(id);
            }
        }
        if invalid.is_empty() {
            break;
        }
        for id in invalid {
            included.remove(&id);
            omitted.push(omission(&records[&id], "dependency_outside_scope"));
        }
    }
    if roots.iter().any(|id| !included.contains(id)) {
        return Err(Error::new(
            "INVALID_EXPORT",
            "至少一个选中的根对象或其必要所有者被排除",
        ));
    }
    Ok(Selection {
        roots,
        included,
        expanded,
        children,
        omitted,
        whole,
    })
}

fn gather(
    workspace: &Workspace,
    db: &Connection,
    workspace_id: Uuid,
    name: &str,
    scope: &ExportScope,
    for_report: bool,
    observer: Option<&ExportObserver<'_>>,
) -> Result<ExportData> {
    if (scope.history || scope.specifications) && (for_report || scope.update_bodies) {
        return Err(Error::new(
            "INVALID_EXPORT",
            "历史记录和接口规范选项适用于常规 ZIP 或目录包",
        ));
    }
    if scope.update_bodies {
        if for_report {
            return Err(Error::new(
                "INVALID_EXPORT",
                "AI 增量更新包需要使用 ZIP 或目录格式",
            ));
        }
        return gather_updates(workspace, db, workspace_id, name, scope, observer);
    }
    let records = all_records(db, observer)?;
    progress(observer, ExportProgress::Selecting)?;
    let mut evaluation_roots = Vec::new();
    if scope.evaluation_list {
        let mut seen = HashSet::new();
        for &id in &scope.roots {
            if !records
                .get(&id)
                .is_some_and(|record| matches!(record.role(), "direction" | "topic"))
            {
                return Err(
                    Error::new("INVALID_EXPORT", "评估清单只接受选题方向和具体选题")
                        .with_details(json!({"id":id})),
                );
            }
            if seen.insert(id) {
                evaluation_roots.push(id);
            }
        }
    }
    let include_evaluation_details = !for_report || scope.evaluation_details;
    let mut selection = select(&records, scope, include_evaluation_details)?;
    let one_root = selection
        .roots
        .first()
        .copied()
        .filter(|_| selection.roots.len() == 1);
    let package_type = if selection.whole {
        PackageType::WorkspaceExchange
    } else {
        match one_root.map(|id| records[&id].role()) {
            Some("branch") => PackageType::Field,
            Some("direction") => PackageType::Direction,
            Some("topic") => PackageType::Topic,
            _ => PackageType::Selection,
        }
    };
    let title = scope
        .title
        .as_deref()
        .filter(|title| !title.trim().is_empty())
        .or_else(|| {
            one_root
                .filter(|_| !selection.whole)
                .map(|id| records[&id].title())
                .filter(|title| !title.is_empty())
        })
        .unwrap_or(name);
    let mut manifest = ExchangeManifest {
        format: "research-topic-package".into(),
        schema_version: "1.0".into(),
        package_id: Uuid::new_v4(),
        package_type,
        title: title.to_owned(),
        created_at: now(),
        source: ExchangeSource {
            kind: "export".into(),
            note: None,
            task_id: None,
        },
        source_workspace_id: Some(workspace_id),
        roots: selection
            .roots
            .iter()
            .map(|&id| WireRef::Id { id })
            .collect(),
        target_hint: None,
        records_file: "records.json".into(),
        files: None,
        omitted: selection.omitted.clone(),
    };
    let mut wire_records = Vec::with_capacity(selection.included.len());
    let mut files = BTreeMap::new();
    let mut templates = BTreeMap::new();
    let mut report = Vec::new();
    let mut includes_personal = false;
    let mut metadata_only = BTreeSet::new();
    let mut unavailable_body_links = BTreeSet::new();
    let mut queue = VecDeque::from_iter(selection.included.iter().copied());
    let mut processed = 0;
    while let Some(id) = queue.pop_front() {
        let gathering = ExportProgress::Gathering {
            records: processed,
            total: processed + queue.len() + 1,
        };
        progress(observer, gathering)?;
        processed += 1;
        let record = &records[&id];
        let mut fields = wire_fields(record, &selection, scope, include_evaluation_details)?;
        let minimal = metadata_only.contains(&id);
        if minimal {
            let keys: &[&str] = if record.kind == Kind::Reference {
                &[
                    "title",
                    "type",
                    "authors",
                    "year",
                    "venue",
                    "publisher",
                    "doi",
                    "identifiers",
                    "url",
                    "archived",
                ]
            } else {
                &[
                    "display_name",
                    "sha256",
                    "size_bytes",
                    "extension",
                    "mime_type",
                    "archived",
                ]
            };
            fields.retain(|key, _| keys.contains(&key.as_str()));
        }
        if is_content_owner(record.kind) {
            let binding = read_binding(
                db,
                &mut templates,
                record,
                "content_template_id",
                "content_template_version",
            )?
            .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "导出对象没有已登记内容模板"))?;
            fields.insert(
                "content_template".into(),
                json!({"template":{"id":binding.0},"version":binding.1}),
            );
            let complete = selection.expanded.contains(&id)
                && scope.sections
                && selection
                    .children
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .all(|child| {
                        records[child].kind != Kind::Section || selection.included.contains(child)
                    });
            fields.insert("sections_complete".into(), json!(complete));
            if !complete {
                manifest.omitted.push(
                    json!({"object":{"id":id}, "field":"sections", "reason":"partial_selection"}),
                );
            }
            if matches!(record.role(), "direction" | "topic") {
                let current = record.identifier("current_evaluation_id")?;
                if selection.expanded.contains(&id)
                    && scope.evaluations
                    && current.is_none_or(|id| selection.included.contains(&id))
                {
                    fields.insert(
                        "current_evaluation".into(),
                        current.map(wire_ref).unwrap_or(Value::Null),
                    );
                } else {
                    manifest.omitted.push(json!({"object":{"id":id}, "field":"current_evaluation", "reason":"partial_selection"}));
                }
            }
        }
        if record.kind == Kind::Evaluation {
            if let Some(binding) = read_binding(
                db,
                &mut templates,
                record,
                "template_id",
                "template_version",
            )? {
                fields.insert("template".into(), wire_ref(binding.0));
                fields.insert("template_version".into(), json!(binding.1));
            }
        }
        let mut report_body = None;
        if let (Some(path), Some(hash)) = (&record.body_path, &record.body_hash) {
            let source = workspace.resolve(path)?;
            let name = format!("content/{}.md", record.id);
            let byte_count = fs::metadata(&source)?.len();
            check_decoded_size(&name, byte_count, BODY_BYTES)?;
            let mut bytes = Vec::new();
            fs::File::open(&source)?
                .take(BODY_BYTES + 1)
                .read_to_end(&mut bytes)?;
            check_decoded_size(&name, bytes.len() as u64, BODY_BYTES)?;
            if crate::journal::digest(&bytes) != *hash {
                return Err(
                    Error::new("BODY_CONFLICT", "导出期间，正文与已登记版本不同")
                        .with_details(json!({"id": id})),
                );
            }
            let body = String::from_utf8(bytes)
                .map_err(|_| Error::new("INVALID_UTF8", "导出包含无法解码的正文"))?;
            if for_report {
                report_body = Some(body);
            } else {
                for link in crate::links::logical_links(&body) {
                    let WireRef::Id { id: target } = link.reference else {
                        continue;
                    };
                    let Some(dependency) = records.get(&target).filter(|record| {
                        record.kind == link.kind && (scope.archived || record.archived_at.is_none())
                    }) else {
                        unavailable_body_links.insert((id, target));
                        continue;
                    };
                    if selection.included.insert(target) {
                        if !eligible(dependency, scope) {
                            metadata_only.insert(target);
                        }
                        queue.push_back(target);
                    }
                }
            }
            files.insert(
                name.clone(),
                BundleEntry::file(&name, source, hash.clone(), byte_count)?,
            );
            fields.insert("body_file".into(), json!(name));
            includes_personal |= record.kind == Kind::Section && personal_record(record);
        }
        if record.kind == Kind::Attachment {
            let hash = required_string(&record.fields, "sha256")?;
            let asset = asset_by_hash(db, hash)?
                .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "附件没有资产登记"))?;
            let include_bytes = scope.asset_bytes && !minimal;
            let asset = if include_bytes {
                inspect_asset_observed(workspace, asset, || progress(observer, gathering))?
            } else {
                asset
            };
            match (include_bytes, asset.availability.as_str()) {
                (true, "available") => {
                    let name = format!("assets/{}", asset.sha256);
                    if !files.contains_key(&name) {
                        files.insert(
                            name.clone(),
                            BundleEntry::file(
                                &name,
                                workspace.resolve(&asset.relative_path)?,
                                asset.sha256,
                                asset.size_bytes as u64,
                            )?,
                        );
                    }
                    fields.insert("asset_file".into(), json!(name));
                }
                (true, "fault") => {
                    return Err(Error::new(
                        "ASSET_FAULT",
                        "附件字节有故障，可排除附件字节或先诊断",
                    )
                    .with_details(json!({"id":id,"sha256":hash})));
                }
                _ => {
                    fields.insert("omitted".into(), json!(true));
                    if !minimal {
                        manifest.omitted.push(json!({
                            "object": {"id":id}, "field":"asset_bytes", "sha256":hash,
                            "reason":if include_bytes { "pending" } else { "excluded_by_selection" }
                        }));
                    }
                }
            }
        }
        wire_records.push(json!({"record_key":format!("record_{id}"), "kind":record.kind,"op":"snapshot","id":id,
            "fields":fields, "provenance":{"revision":record.revision,"updated_at":record.updated_at}}));
        if for_report {
            report.push(ReportRecord {
                record: record.clone(),
                path: local_title_path(&records, record),
                body: report_body,
            });
        }
    }
    progress(
        observer,
        ExportProgress::Gathering {
            records: processed,
            total: processed,
        },
    )?;
    if !metadata_only.is_empty() {
        manifest.omitted.retain(|entry| {
            entry["reason"] != "excluded_by_selection"
                || !entry["object"]["id"]
                    .as_str()
                    .and_then(|id| Uuid::parse_str(id).ok())
                    .is_some_and(|id| metadata_only.contains(&id))
        });
    }
    manifest
        .omitted
        .extend(unavailable_body_links.into_iter().map(|(id, target)| {
            json!({"object":{"id":id},"field":"body_link",
               "target_id":target,"reason":"dependency_outside_scope"})
        }));
    for id in metadata_only {
        manifest
            .omitted
            .push(json!({"object":{"id":id},"kind":records[&id].kind,
            "field":"details","reason":"metadata_required_by_body"}));
    }
    for ((id, version), template) in templates {
        wire_records.push(json!({"record_key":format!("template_{id}_{version}"),"kind":"template","op":"snapshot","id":id,
            "fields":{"title":template.title,"kind":template.kind,"applicable_to":template.applicable_to,
              "version":version,"definition":template.definition,"description":template.description}}));
    }
    let history = if scope.history {
        let (summary, private_history) = append_history(
            workspace,
            db,
            workspace_id,
            &selection,
            scope,
            &mut files,
            observer,
        )?;
        includes_personal |= private_history;
        Some(summary)
    } else {
        None
    };
    if scope.specifications {
        for (name, bytes) in crate::specifications::exchange_specifications() {
            let path = format!("specifications/{name}");
            files.insert(path.clone(), BundleEntry::bytes(path, bytes.to_vec()));
        }
    }
    Ok(ExportData {
        manifest,
        records: wire_records,
        files,
        included: selection.included,
        report,
        personal: includes_personal,
        evaluation_details: scope.evaluation_details,
        evaluation_roots,
        update_targets: Vec::new(),
        history,
        includes_specifications: scope.specifications,
    })
}

fn append_history(
    workspace: &Workspace,
    db: &Connection,
    workspace_id: Uuid,
    selection: &Selection,
    scope: &ExportScope,
    files: &mut BTreeMap<String, BundleEntry>,
    observer: Option<&ExportObserver<'_>>,
) -> Result<(HistoryExportSummary, bool)> {
    let mut summary = HistoryExportSummary::default();
    let mut history = Vec::new();
    let mut includes_personal = false;
    for (index, &record_id) in selection
        .included
        .iter()
        .filter(|id| selection.expanded.contains(*id))
        .enumerate()
    {
        progress(observer, ExportProgress::History { records: index })?;
        let recorded = record_changes(db, record_id)?;
        // A board can become public without the old body being edited. Its previously private
        // bytes cannot be included in a later public revision's history unless explicitly selected.
        let private_hashes: HashSet<_> = recorded
            .iter()
            .flat_map(|change| {
                change
                    .entry
                    .before
                    .iter()
                    .chain(std::iter::once(&change.entry.after))
            })
            .filter(|record| personal_record(record))
            .filter_map(|record| record.body_hash.clone())
            .collect();
        for change in recorded {
            let change_was_private = change.entry.before.as_ref().is_some_and(personal_record)
                || personal_record(&change.entry.after);
            if change_was_private && !scope.personal {
                summary.omitted += 1;
                continue;
            }
            includes_personal |= change_was_private;
            let before = change.entry.before.as_ref();
            let mut previous_body = None;
            if let Some(relative) = change.entry.before_body_path.as_ref() {
                let original = before
                    .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "历史正文缺少原始记录"))?;
                let hash = original
                    .body_hash
                    .as_ref()
                    .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "历史正文缺少登记散列"))?;
                let private_body = private_hashes.contains(hash);
                let outside_scope = original
                    .scope_id
                    .is_some_and(|parent| !selection.included.contains(&parent));
                if (!scope.personal && private_body) || outside_scope {
                    summary.omitted += 1;
                } else {
                    let basename = format!("{}/{record_id}.md", change.operation_id);
                    if *relative != format!("history/{basename}") {
                        return Err(Error::new("WORKSPACE_CORRUPT", "历史正文路径与原批次不符"));
                    }
                    let source = workspace.resolve(relative)?;
                    let size = fs::metadata(&source)?.len();
                    let path = format!("reports/history/{basename}");
                    check_decoded_size(&path, size, BODY_BYTES)?;
                    let entry = BundleEntry::file(&path, source, hash.clone(), size)?;
                    previous_body = Some(entry.declaration());
                    files.insert(path, entry);
                    summary.body_versions += 1;
                    includes_personal |= private_body;
                }
            }
            history.push(ExportedChange {
                record_id,
                kind: change.entry.after.kind,
                operation_id: change.operation_id,
                committed_at: change.committed_at,
                operation_source: change.operation_source,
                previous_revision: before.map(|record| record.revision),
                revision: change.entry.after.revision,
                archived: change.entry.after.archived_at.is_some(),
                deleted: change.entry.after.deleted_at.is_some(),
                previous_body,
            });
        }
    }
    summary.changes = history.len();
    let path = "reports/history.json";
    files.insert(
        path.into(),
        BundleEntry::bytes(
            path,
            serde_json::to_vec(&json!({
                "workspace_id":workspace_id,"changes":history,
            }))?,
        ),
    );
    Ok((summary, includes_personal))
}

fn personal_record(record: &Record) -> bool {
    record.fields.get("personal") == Some(&Value::Bool(true))
}

fn gather_updates(
    workspace: &Workspace,
    db: &Connection,
    workspace_id: Uuid,
    name: &str,
    scope: &ExportScope,
    observer: Option<&ExportObserver<'_>>,
) -> Result<ExportData> {
    let included = scope.roots.iter().copied().collect::<BTreeSet<_>>();
    if included.is_empty() {
        return Err(Error::new("INVALID_EXPORT", "请选择至少一个需要更新的正文"));
    }
    let mut update_targets = Vec::with_capacity(included.len());
    let mut files = BTreeMap::new();
    let mut records = Vec::with_capacity(included.len());
    let mut includes_personal = false;
    let total = included.len();
    for (index, &id) in included.iter().enumerate() {
        progress(
            observer,
            ExportProgress::Gathering {
                records: index,
                total,
            },
        )?;
        let record = require_record(db, id)?;
        if !matches!(record.kind, Kind::Section | Kind::Resource | Kind::Prompt)
            || record.deleted_at.is_some()
            || (!scope.archived && record.archived_at.is_some())
            || record.source == "builtin"
        {
            return Err(Error::new("INVALID_EXPORT", "所选条目没有可更新的正文")
                .with_details(json!({"id":id,"kind":record.kind})));
        }
        let personal = personal_record(&record);
        if personal && !scope.personal {
            return Err(
                Error::new("PERSONAL_EXPORT_REQUIRED", "导出个人板块需要显式确认")
                    .with_details(json!({"id":id})),
            );
        }
        includes_personal |= personal;

        let owner = record
            .scope_id
            .map(|owner| require_record(db, owner))
            .transpose()?;
        if owner
            .as_ref()
            .is_some_and(|owner| owner.deleted_at.is_some())
        {
            return Err(Error::new("INVALID_EXPORT", "所选正文的所属对象已删除")
                .with_details(json!({"id":id})));
        }
        let expected_path = record
            .kind
            .body_path(id, owner.as_ref().map(|owner| (owner.kind, owner.id)))?;
        let source = workspace.resolve(&expected_path)?;
        let body_file = format!("content/{id}.md");
        let entry = if let Some(hash) = &record.body_hash {
            if record.body_path.as_deref() != Some(expected_path.as_str()) {
                return Err(
                    Error::new("WORKSPACE_CORRUPT", "正文登记路径与对象所有者不一致")
                        .with_details(json!({"id":id})),
                );
            }
            let size = match fs::metadata(&source) {
                Ok(metadata) => metadata.len(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(Error::new("BODY_CONFLICT", "所选正文缺失，请先修复")
                        .with_details(json!({"id":id})));
                }
                Err(error) => return Err(error.into()),
            };
            check_decoded_size(&body_file, size, BODY_BYTES)?;
            let markdown = describe_markdown(workspace, record.clone())?;
            if markdown.state != "available" {
                return Err(Error::new("BODY_CONFLICT", "请先同步或修复所选正文")
                    .with_details(json!({"id":id,"state":markdown.state})));
            }
            BundleEntry::file(&body_file, source, hash.clone(), size)?
        } else {
            if crate::journal::current_hash(&source)?.is_some() {
                return Err(
                    Error::new("BODY_CONFLICT", "首次正文的存储位置已有未登记文件")
                        .with_details(json!({"id":id})),
                );
            }
            BundleEntry::bytes(&body_file, Vec::new())
        };
        files.insert(body_file.clone(), entry);
        records.push(json!({
            "record_key":format!("update_{id}"),"kind":record.kind,"op":"update","id":id,
            "expect_revision":record.revision,"expect_body_hash":record.body_hash,"fields":{},
        }));
        update_targets.push(UpdateTarget {
            id,
            kind: record.kind,
            title: record.title().to_owned(),
            owner_title: owner.map(|owner| owner.title().to_owned()),
            expect_revision: record.revision,
            expect_body_hash: record.body_hash,
            body_file,
        });
    }
    progress(
        observer,
        ExportProgress::Gathering {
            records: total,
            total,
        },
    )?;
    let baseline = "specifications/update-targets.json";
    files.insert(
        baseline.into(),
        BundleEntry::bytes(
            baseline,
            serde_json::to_vec_pretty(
                &json!({"workspace_id":workspace_id,"targets":update_targets}),
            )?,
        ),
    );
    for name in ["manifest", "records"] {
        let path = format!("specifications/{name}.schema.json");
        files.insert(
            path.clone(),
            BundleEntry::bytes(
                &path,
                serde_json::to_vec_pretty(&crate::public_schema(Some(name))?)?,
            ),
        );
    }
    files.insert(
        "README.md".into(),
        BundleEntry::bytes("README.md", UPDATE_GUIDE.as_bytes().to_vec()),
    );
    Ok(ExportData {
        manifest: ExchangeManifest {
            format: "research-topic-package".into(),
            schema_version: "1.0".into(),
            package_id: Uuid::new_v4(),
            package_type: PackageType::Update,
            title: scope
                .title
                .clone()
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| format!("{name} · AI 增量更新包")),
            created_at: now(),
            source: ExchangeSource {
                kind: "export".into(),
                note: Some("正文更新底稿".into()),
                task_id: None,
            },
            source_workspace_id: Some(workspace_id),
            roots: included.iter().map(|&id| WireRef::Id { id }).collect(),
            target_hint: None,
            records_file: "records.json".into(),
            files: None,
            omitted: Vec::new(),
        },
        records,
        files,
        included,
        report: Vec::new(),
        personal: includes_personal,
        evaluation_details: false,
        evaluation_roots: Vec::new(),
        update_targets,
        history: None,
        includes_specifications: true,
    })
}

const UPDATE_GUIDE: &str = "# AI 增量更新包

在 specifications/update-targets.json 核对板块、来源工作区、修订号和当前正文散列。content/ 下是所选正文的副本；未登记过正文的条目提供空文件，原散列为 null。

1. 编辑需要更新的 Markdown 文件。在 records.json 的相应记录中设置 fields.body_file，填入该文件相对于包根的路径。初始 fields 为空，因此仅导入底稿不会覆盖正文。
2. 移除未更新的记录及 manifest.json 中相应的 roots。保留原工作区 ID、目标 ID、expect_revision 和 expect_body_hash。不要刷新旧基线。
3. 为修改后的结果生成新的 package_id。将 source.kind 标记为 ai 并移除旧 files 清单，让导入器重新计算；也可以重新生成逐文件散列及字节数。
4. 在原工作区选择导入并预览，核对改动后确认。来源工作区错配或基线过期时，回写会被拒绝。此包没有任务 ID，作为一般数据交换处理。
";

fn eligible(record: &Record, scope: &ExportScope) -> bool {
    if record.deleted_at.is_some() || (!scope.archived && record.archived_at.is_some()) {
        return false;
    }
    match record.kind {
        Kind::Section => scope.sections && (scope.personal || !personal_record(record)),
        Kind::Reference | Kind::ReferenceEvidence => scope.references,
        Kind::Resource => scope.resources,
        Kind::Attachment | Kind::AttachmentFolder => scope.attachments,
        Kind::Evaluation => scope.evaluations,
        Kind::Prompt => scope.prompts,
        Kind::Relation => match record.fields.get("relation_type").and_then(Value::as_str) {
            Some("reference_link") => scope.references,
            Some("resource_link") => scope.resources,
            Some("attachment_link") => scope.attachments,
            _ => true,
        },
        _ => true,
    }
}

fn export_owner(record: &Record) -> Result<Option<Uuid>> {
    if record.kind == Kind::AttachmentFolder {
        return record.identifier("owner_id");
    }
    Ok(record.scope_id)
}

fn omission(record: &Record, reason: &str) -> Value {
    json!({"object":{"id":record.id}, "kind":record.kind, "reason":reason})
}

fn wire_ref(id: Uuid) -> Value {
    json!({"id": id})
}

fn wire_fields(
    record: &Record,
    selection: &Selection,
    scope: &ExportScope,
    include_evaluation_details: bool,
) -> Result<Fields> {
    let mut fields = record.fields.clone();
    for (internal, external) in [
        ("parent_id", "parent"),
        ("direction_id", "direction"),
        ("owner_id", "owner"),
        ("parent_folder_id", "parent_folder"),
        ("from_id", "from"),
        ("to_id", "to"),
        ("folder_id", "folder"),
        ("relation_id", "relation"),
        ("supersedes_id", "supersedes"),
    ] {
        if let Some(value) = fields.remove(internal) {
            let binding = value
                .as_str()
                .and_then(|value| Uuid::parse_str(value).ok())
                .filter(|id| selection.included.contains(id));
            if matches!(external, "supersedes" | "folder") && binding.is_none() {
                continue;
            }
            fields.insert(
                external.into(),
                binding.map(wire_ref).unwrap_or(Value::Null),
            );
        }
    }
    if record.kind == Kind::Category
        && !selection.whole
        && selection.roots.contains(&record.id)
        && record
            .scope_id
            .is_some_and(|id| !selection.included.contains(&id))
    {
        fields.insert("parent".into(), Value::Null);
    }
    for field in [
        "content_template_id",
        "content_template_version",
        "current_evaluation_id",
        "template_id",
        "template_version",
    ] {
        fields.remove(field);
    }
    if record.archived_at.is_some() {
        fields.insert("archived".into(), json!(true));
    }
    if record.kind == Kind::Evaluation && !include_evaluation_details {
        fields.remove("conclusion");
    }
    if let Some(scores) = fields.get_mut("scores").and_then(Value::as_array_mut) {
        for score in scores {
            let score = score
                .as_object_mut()
                .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "评分数据不是对象"))?;
            let evidence = score
                .remove("evidence_reference_ids")
                .and_then(|value| value.as_array().cloned())
                .unwrap_or_default();
            if !include_evaluation_details {
                score.remove("reason");
                continue;
            }
            let refs = evidence
                .into_iter()
                .filter_map(|id| id.as_str().and_then(|id| Uuid::parse_str(id).ok()))
                .filter(|id| scope.references && selection.included.contains(id))
                .map(wire_ref)
                .collect::<Vec<_>>();
            score.insert("evidence_refs".into(), json!(refs));
        }
    }
    Ok(fields)
}

fn evidence_ids(record: &Record) -> Result<Vec<Uuid>> {
    let Some(scores) = record.fields.get("scores").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    scores
        .iter()
        .flat_map(|score| {
            score
                .get("evidence_reference_ids")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .map(|value| serde_json::from_value(value.clone()).map_err(Into::into))
        .collect()
}

fn read_binding(
    db: &Connection,
    templates: &mut BTreeMap<(Uuid, u32), Template>,
    record: &Record,
    id_field: &str,
    version_field: &str,
) -> Result<Option<(Uuid, u32)>> {
    let id = field_id(&record.fields, id_field)?;
    let version = record
        .fields
        .get(version_field)
        .and_then(Value::as_u64)
        .and_then(|version| u32::try_from(version).ok());
    match (id, version) {
        (None, None) => Ok(None),
        (Some(id), Some(version)) => {
            if let std::collections::btree_map::Entry::Vacant(entry) =
                templates.entry((id, version))
            {
                let template = template_by_version(db, id, version)?
                    .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "导出绑定的模板版本不存在"))?;
                entry.insert(template);
            }
            Ok(Some((id, version)))
        }
        _ => Err(Error::new("WORKSPACE_CORRUPT", "模板绑定缺少版本或 ID")),
    }
}

fn package_contents(
    mut data: ExportData,
    limits: &PackageLimits,
) -> Result<(Vec<BundleEntry>, ExportPreview)> {
    if data.records.len() > limits.records {
        return Err(
            Error::new("PACKAGE_LIMIT_EXCEEDED", "所选记录数超过本次交换限制")
                .with_details(json!({"records": data.records.len(), "limit": limits.records})),
        );
    }
    let records = BundleEntry::bytes(
        "records.json",
        serde_json::to_vec(&json!({"records":data.records}))?,
    );
    check_decoded_size(&records.path, records.size, RECORDS_BYTES)?;
    data.files.insert("records.json".into(), records);
    for file in data
        .files
        .values()
        .filter(|file| file.path.starts_with("content/"))
    {
        check_decoded_size(&file.path, file.size, BODY_BYTES)?;
    }
    data.manifest.files = Some(data.files.values().map(BundleEntry::declaration).collect());
    let header = BundleEntry::bytes("manifest.json", serde_json::to_vec_pretty(&data.manifest)?);
    check_decoded_size(&header.path, header.size, MANIFEST_BYTES)?;
    let files = std::iter::once(header)
        .chain(data.files.into_values())
        .collect::<Vec<_>>();
    let (entries, bytes) = preflight(&files, limits)?;
    let default = PackageLimits::default();
    let preview = ExportPreview {
        package_type: data.manifest.package_type,
        roots: data
            .manifest
            .roots
            .iter()
            .filter_map(|root| match root {
                WireRef::Id { id } => Some(*id),
                _ => None,
            })
            .collect(),
        records: data.records.len(),
        entries,
        bytes,
        largest_file_bytes: files.iter().map(|file| file.size).max().unwrap_or(0),
        attachment_files: files
            .iter()
            .filter(|file| file.path.starts_with("assets/"))
            .count(),
        attachment_bytes: files
            .iter()
            .filter(|file| file.path.starts_with("assets/"))
            .map(|file| file.size)
            .sum(),
        files: file_previews(&files).take(100).collect(),
        omitted: data.manifest.omitted,
        includes_personal_notes: data.personal,
        default_limits_supported: data.records.len() <= default.records
            && preflight(&files, &default).is_ok(),
        update_targets: data.update_targets,
        history: data.history,
        includes_specifications: data.includes_specifications,
    };
    Ok((files, preview))
}

fn local_title_path(records: &BTreeMap<Uuid, Record>, record: &Record) -> String {
    let mut found = vec![record.title()];
    let mut next = record.scope_id;
    let mut seen = HashSet::from([record.id]);
    while let Some(id) = next.filter(|id| seen.insert(*id)) {
        let Some(parent) = records.get(&id) else {
            break;
        };
        found.push(parent.title());
        next = parent.scope_id;
    }
    found.reverse();
    found.join(" / ")
}

fn export_reading_report(
    data: ExportData,
    output: &Path,
    format: ExportFormat,
    observe: &mut dyn FnMut(ArchiveProgress) -> Result<()>,
) -> Result<Value> {
    let companion_name = match format {
        ExportFormat::Html => output.file_name(),
        _ => output.file_stem(),
    }
    .and_then(|part| part.to_str())
    .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "报告需要合法文件名"))?;
    let companion = output.with_file_name(format!("{companion_name}.assets"));
    let companion_uri = uri_segment(&format!("{companion_name}.assets"));
    let ReadingArtifact {
        entry,
        assets,
        mut details,
    } = reading_artifact(data, format, &companion_uri, false)?;
    let companion = (!assets.is_empty()).then_some(companion);
    write_report_observed(
        &entry,
        output,
        companion.as_deref().map(|path| (path, assets.as_slice())),
        observe,
    )?;
    details["path"] = json!(output);
    details["size_bytes"] = json!(entry.size);
    details["sha256"] = json!(entry.sha256);
    details["attachment_directory"] = json!(companion);
    Ok(details)
}

struct ReadingArtifact {
    entry: BundleEntry,
    assets: Vec<BundleEntry>,
    details: Value,
}

fn reading_artifact(
    mut data: ExportData,
    format: ExportFormat,
    asset_uri: &str,
    preview: bool,
) -> Result<ReadingArtifact> {
    let (filename, bytes, assets, extra) = match format {
        ExportFormat::Markdown | ExportFormat::Html => {
            let (assets, links) = take_report_assets(&mut data, asset_uri)?;
            let content = if format == ExportFormat::Html {
                html_report(&data, &links)?
            } else {
                markdown_report(&data, &links)?
            };
            // A Windows component has at most 255 UTF-16 units. Percent-encoding each unit
            // takes no more than nine bytes, so the final companion prefix cannot exceed this bound.
            let max_prefix: usize = 9 * 255;
            let count = if preview && !assets.is_empty() {
                content.matches(asset_uri).count()
            } else {
                0
            };
            let extra =
                (count as u64).saturating_mul(max_prefix.saturating_sub(asset_uri.len()) as u64);
            (
                if format == ExportFormat::Html {
                    "report.html"
                } else {
                    "report.md"
                },
                content.into_bytes(),
                assets,
                extra,
            )
        }
        ExportFormat::Csv => ("report.csv", csv_report(&data)?.into_bytes(), Vec::new(), 0),
        ExportFormat::Json => {
            for record in &mut data.records {
                if let Some(fields) = record["fields"].as_object_mut() {
                    fields.remove("body_file");
                }
            }
            let bytes = serde_json::to_vec_pretty(&json!({
                "workspace_id":data.manifest.source_workspace_id,"title":data.manifest.title,
                "records":data.records,"omitted":data.manifest.omitted,
                "markdown":data.report.iter().filter_map(|row|row.body.as_ref().map(|body|(row.record.id,body))).collect::<BTreeMap<_,_>>(),
            }))?;
            ("records.json", bytes, Vec::new(), 0)
        }
        _ => return Err(Error::new("INVALID_EXPORT", "请选择单文件阅读格式")),
    };
    let entry = BundleEntry::bytes(filename, bytes);
    let attachment_bytes = assets.iter().map(|asset| asset.size).sum::<u64>();
    let main_size = entry.size.saturating_add(extra);
    let details = json!({
        "format":format,"records":if data.evaluation_roots.is_empty() {data.included.len()} else {data.evaluation_roots.len()},
        "entries":assets.len()+1,"report_files":1,
        "bytes":main_size.saturating_add(attachment_bytes),"largest_file_bytes":assets.iter().map(|asset|asset.size).fold(main_size,u64::max),
        "attachment_files":assets.len(),"attachment_bytes":attachment_bytes,"approximate":extra>0,
        "omitted":data.manifest.omitted,"includes_personal_notes":data.personal,
        "files":std::iter::once(ExportFilePreview{path:filename.into(),size_bytes:main_size})
            .chain(file_previews(&assets)).take(100).collect::<Vec<_>>(),
    });
    Ok(ReadingArtifact {
        entry,
        assets,
        details,
    })
}

fn take_report_assets(
    data: &mut ExportData,
    uri_base: &str,
) -> Result<(Vec<BundleEntry>, HashMap<Uuid, String>)> {
    let mut filenames = BTreeMap::new();
    let mut links = HashMap::new();
    for row in &data.report {
        let record = &row.record;
        if record.kind != Kind::Attachment {
            continue;
        }
        let hash = required_string(&record.fields, "sha256")?;
        if !data.files.contains_key(&format!("assets/{hash}")) {
            continue;
        }
        let filename = filenames.entry(hash.to_owned()).or_insert_with(|| {
            let extension = record
                .fields
                .get("extension")
                .and_then(Value::as_str)
                .filter(|extension| {
                    !extension.is_empty()
                        && extension.len() <= 16
                        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
                });
            extension.map_or_else(
                || hash.to_owned(),
                |ext| format!("{hash}.{}", ext.to_ascii_lowercase()),
            )
        });
        links.insert(record.id, format!("{uri_base}/{filename}"));
    }
    let assets = filenames
        .into_iter()
        .map(|(hash, filename)| {
            let mut entry = data
                .files
                .remove(&format!("assets/{hash}"))
                .ok_or_else(|| Error::new("INVALID_EXPORT", "报告缺少已选择的附件"))?;
            entry.path = filename;
            Ok(entry)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((assets, links))
}

struct MarkdownDirectory {
    entries: Vec<BundleEntry>,
    details: Value,
    bytes: u64,
}

fn markdown_directory(
    mut data: ExportData,
    format: ExportFormat,
    limits: &PackageLimits,
) -> Result<MarkdownDirectory> {
    let (mut entries, asset_links) = take_report_assets(&mut data, "../assets")?;
    let attachment_files = entries.len();
    let attachment_bytes = entries.iter().map(|entry| entry.size).sum::<u64>();
    for entry in &mut entries {
        entry.path = format!("assets/{}", entry.path);
    }
    let records = data
        .report
        .iter()
        .map(|row| (row.record.id, &row.record))
        .collect();
    let ordered = ordered_report_rows(&data);
    let visible: HashMap<_, _> = ordered.iter().map(|row| (row.record.id, *row)).collect();
    let mut groups: BTreeMap<Uuid, Vec<&ReportRecord>> = BTreeMap::new();
    for row in ordered {
        let record = &row.record;
        let group_id = if format == ExportFormat::MarkdownObjects && record.kind == Kind::Section {
            record
                .scope_id
                .filter(|owner| visible.contains_key(owner))
                .unwrap_or(record.id)
        } else {
            record.id
        };
        groups.entry(group_id).or_default().push(row);
    }
    let name = |id: Uuid| format!("{}-{id}.md", visible[&id].record.kind.name());
    let mut page_links = HashMap::new();
    for (&id, rows) in &groups {
        let filename = name(id);
        for row in rows {
            page_links.insert(row.record.id, filename.clone());
        }
    }

    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_cached_key(|(id, _)| (visible[id].path.clone(), *id));
    let mut index = format!("# {}\n\n", markdown_label(&data.manifest.title));
    let report_files = groups.len() + 1;
    if groups.is_empty() {
        index.push_str("当前选区没有可阅读条目。\n");
    }
    for (id, rows) in groups {
        let title = markdown_label(&visible[&id].path);
        let path = format!("pages/{}", name(id));
        index.push_str(&format!("- [{title}](<{path}>)\n"));
        let mut page = format!("# {title}\n\n[返回目录](<../index.md>)\n\n");
        for row in rows {
            if row.record.id != id {
                page.push_str(&format!("## {}\n\n", markdown_label(row.record.title())));
            }
            page.push_str(&report_row_content(
                row,
                &records,
                &asset_links,
                Some(&page_links),
                data.evaluation_details,
            )?);
        }
        entries.push(BundleEntry::bytes(path, page.into_bytes()));
    }
    entries.push(BundleEntry::bytes("index.md", index.into_bytes()));
    let (entry_count, bytes) = preflight(&entries, limits)?;
    Ok(MarkdownDirectory {
        details: json!({
            "format":format, "records":data.included.len(), "entries":entry_count,
            "report_files":report_files, "attachment_files":attachment_files, "bytes":bytes,
            "attachment_bytes":attachment_bytes,"largest_file_bytes":entries.iter().map(|entry|entry.size).max().unwrap_or(0),
            "files":file_previews(&entries).take(100).collect::<Vec<_>>(),
            "omitted":data.manifest.omitted, "includes_personal_notes":data.personal,
        }),
        entries,
        bytes,
    })
}

fn markdown_label(text: &str) -> String {
    let mut result = String::new();
    for character in text.chars() {
        match character {
            '\r' | '\n' => result.push(' '),
            '\\' | '[' | ']' | '<' | '>' | '*' | '_' | '`' => {
                result.push('\\');
                result.push(character);
            }
            _ => result.push(character),
        }
    }
    result
}

fn uri_segment(name: &str) -> String {
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(&mut encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn evaluation_report_rows(data: &ExportData) -> Option<Vec<&ReportRecord>> {
    if data.evaluation_roots.is_empty() {
        return None;
    }
    let rows: HashMap<_, _> = data.report.iter().map(|row| (row.record.id, row)).collect();
    Some(data.evaluation_roots.iter().map(|id| rows[id]).collect())
}

fn ordered_report_rows(data: &ExportData) -> Vec<&ReportRecord> {
    if let Some(rows) = evaluation_report_rows(data) {
        return rows;
    }
    let mut rows = data
        .report
        .iter()
        .filter(|row| {
            !row.record.title().is_empty()
                && !matches!(
                    row.record.kind,
                    Kind::Relation | Kind::Evaluation | Kind::AttachmentFolder
                )
        })
        .collect::<Vec<_>>();
    rows.sort_by_cached_key(|row| (row.path.clone(), row.record.id));
    rows
}

fn markdown_report(data: &ExportData, links: &HashMap<Uuid, String>) -> Result<String> {
    let mut text = format!("# {}\n\n", data.manifest.title.replace(['\r', '\n'], " "));
    let records = data
        .report
        .iter()
        .map(|row| (row.record.id, &row.record))
        .collect();
    for row in ordered_report_rows(data) {
        let record = &row.record;
        if matches!(record.kind, Kind::Reference | Kind::Attachment) {
            text.push_str(&format!(
                "<a id=\"{}-{}\"></a>\n\n",
                record.kind.name(),
                record.id
            ));
        }
        text.push_str(&format!("## {}\n\n", row.path.replace(['\r', '\n'], " ")));
        text.push_str(&report_row_content(
            row,
            &records,
            links,
            None,
            data.evaluation_details,
        )?);
    }
    Ok(text)
}

fn html_report(data: &ExportData, links: &HashMap<Uuid, String>) -> Result<String> {
    let records = data
        .report
        .iter()
        .map(|row| (row.record.id, &row.record))
        .collect();
    let sections = ordered_report_rows(data)
        .into_iter()
        .map(|row| {
            Ok(HtmlSection {
                id: format!("{}-{}", row.record.kind.name(), row.record.id),
                title: &row.path,
                markdown: report_row_content(row, &records, links, None, data.evaluation_details)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(render_html(
        &data.manifest.title,
        &sections,
        links.values().map(String::as_str).collect(),
    ))
}

fn report_row_content(
    row: &ReportRecord,
    records: &HashMap<Uuid, &Record>,
    links: &HashMap<Uuid, String>,
    page_links: Option<&HashMap<Uuid, String>>,
    include_evaluation_details: bool,
) -> Result<String> {
    let mut text = String::new();
    let record = &row.record;
    if let Some(summary) = row
        .record
        .fields
        .get("summary")
        .or_else(|| row.record.fields.get("note"))
        .and_then(Value::as_str)
    {
        text.push_str(summary);
        text.push_str("\n\n");
    }
    if let Some(doi) = row.record.fields.get("doi").and_then(Value::as_str) {
        text.push_str(&format!("DOI {doi}\n\n"));
    }
    if let Some(evaluation) = record
        .identifier("current_evaluation_id")?
        .and_then(|id| records.get(&id))
    {
        let summary = crate::evaluation::evaluation_summary(&evaluation.fields)?;
        match summary.score {
            Some(score) => text.push_str(&format!("当前评分 {score:.2} / 10\n\n")),
            None => text.push_str("当前评分未完成\n\n"),
        }
        if include_evaluation_details {
            for detail in evaluation_details(evaluation, records) {
                text.push_str("- ");
                text.push_str(&detail);
                text.push('\n');
            }
            text.push('\n');
            if let Some(conclusion) = evaluation.fields.get("conclusion").and_then(Value::as_str) {
                text.push_str(conclusion);
                text.push_str("\n\n");
            }
        }
    }
    if record.kind == Kind::Attachment {
        match links.get(&record.id) {
            Some(path) => text.push_str(&format!("[附件文件](<{path}>)\n\n")),
            None => text.push_str("本报告未附附件文件。\n\n"),
        }
    }
    if let Some(body) = &row.body {
        text.push_str(&report_body(
            body.trim_start_matches('\u{feff}'),
            records,
            links,
            page_links,
        )?);
        text.push_str("\n\n");
    }
    Ok(text)
}

fn report_body(
    body: &str,
    records: &HashMap<Uuid, &Record>,
    assets: &HashMap<Uuid, String>,
    pages: Option<&HashMap<Uuid, String>>,
) -> Result<String> {
    let mut text = String::with_capacity(body.len());
    let mut start = 0;
    for link in crate::links::logical_links(body) {
        let WireRef::Id { id } = link.reference else {
            continue;
        };
        let Some(target) = records.get(&id).filter(|record| record.kind == link.kind) else {
            continue;
        };
        let range = link
            .destination
            .ok_or_else(crate::links::unsupported_destination)?;
        if range.start < start {
            return Err(crate::links::unsupported_destination());
        }
        let uri = assets
            .get(&id)
            .or_else(|| pages.and_then(|pages| pages.get(&id)))
            .cloned()
            .unwrap_or_else(|| format!("#{}-{id}", target.kind.name()));
        if link.autolink {
            let opening = range
                .start
                .checked_sub(1)
                .ok_or_else(crate::links::unsupported_destination)?;
            if opening < start
                || body.as_bytes().get(opening) != Some(&b'<')
                || body.as_bytes().get(range.end) != Some(&b'>')
            {
                return Err(crate::links::unsupported_destination());
            }
            text.push_str(&body[start..opening]);
            let label = if link.kind == Kind::Attachment {
                "附件"
            } else {
                "文献"
            };
            text.push_str(&format!("[{label}](<{uri}>)"));
            start = range.end + 1;
        } else {
            text.push_str(&body[start..range.start]);
            text.push_str(&uri);
            start = range.end;
        }
    }
    text.push_str(&body[start..]);
    Ok(text)
}

fn evaluation_details(evaluation: &Record, records: &HashMap<Uuid, &Record>) -> Vec<String> {
    let snapshot = &evaluation.fields["template_snapshot"];
    let scores: HashMap<_, _> = evaluation.fields["scores"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|score| Some((score.get("dimension_key")?.as_str()?, score)))
        .collect();
    snapshot["dimensions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|dimension| {
            let score = dimension["key"].as_str().and_then(|key| scores.get(key));
            let value = score
                .and_then(|score| score["value"].as_f64())
                .map_or_else(|| "未知".to_owned(), |value| value.to_string());
            let title = dimension["title"].as_str().unwrap_or_default();
            let mut detail = format!("{title} · {value}");
            if let Some(reason) = score
                .and_then(|score| score["reason"].as_str())
                .filter(|reason| !reason.trim().is_empty())
            {
                detail.push_str(" · ");
                detail.push_str(&reason.split_whitespace().collect::<Vec<_>>().join(" "));
            }
            let evidence = score
                .and_then(|score| score["evidence_reference_ids"].as_array())
                .into_iter()
                .flatten()
                .filter_map(|id| records.get(&Uuid::parse_str(id.as_str()?).ok()?))
                .filter(|record| record.kind == Kind::Reference)
                .map(|record| record.title().replace(['\n', '\r'], " "))
                .collect::<Vec<_>>();
            if !evidence.is_empty() {
                detail.push_str(" · 依据 ");
                detail.push_str(&evidence.join("、"));
            }
            detail
        })
        .collect()
}

fn csv_report(data: &ExportData) -> Result<String> {
    let records: HashMap<_, _> = data
        .report
        .iter()
        .map(|row| (row.record.id, &row.record))
        .collect();
    let mut text =
        String::from("\u{feff}类型,路径,标题,摘要,修订号,当前评分,评分模板,评分结论,正文");
    if data.evaluation_details {
        text.push_str(",评分维度与依据");
    }
    text.push_str("\r\n");
    let rows = evaluation_report_rows(data).unwrap_or_else(|| data.report.iter().collect());
    for row in rows {
        let revision = row.record.revision.to_string();
        let summary = row
            .record
            .fields
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let evaluation = row
            .record
            .identifier("current_evaluation_id")?
            .and_then(|id| records.get(&id));
        let (score, template, conclusion) = if let Some(evaluation) = evaluation {
            let answer = crate::evaluation::evaluation_summary(&evaluation.fields)?;
            let score = answer
                .score
                .map_or_else(|| "未完成".to_owned(), |value| format!("{value:.2}"));
            let snapshot = &evaluation.fields["template_snapshot"];
            let template = format!(
                "{} v{}",
                snapshot["title"].as_str().unwrap_or_default(),
                snapshot["version"]
            );
            let conclusion = if data.evaluation_details {
                evaluation
                    .fields
                    .get("conclusion")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            } else {
                ""
            };
            (score, template, conclusion)
        } else {
            (String::new(), String::new(), "")
        };
        let fields = [
            row.record.kind.name(),
            &row.path,
            row.record.title(),
            summary,
            &revision,
            &score,
            &template,
            conclusion,
            row.body.as_deref().unwrap_or_default(),
        ];
        text.push_str(
            &fields
                .into_iter()
                .map(csv_cell)
                .collect::<Vec<_>>()
                .join(","),
        );
        if data.evaluation_details {
            let details = evaluation
                .map(|evaluation| evaluation_details(evaluation, &records).join("\n"))
                .unwrap_or_default();
            text.push(',');
            text.push_str(&csv_cell(&details));
        }
        text.push_str("\r\n");
    }
    Ok(text)
}

pub(crate) fn csv_cell(text: &str) -> String {
    let dangerous =
        text.starts_with(['\t', '\r', '\n']) || text.trim_start().starts_with(['=', '+', '-', '@']);
    format!(
        "\"{}{}\"",
        if dangerous { "'" } else { "" },
        text.replace('"', "\"\"")
    )
}

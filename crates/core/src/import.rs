use crate::assets::register_asset;
use crate::batch::{BodyBaseline, Editor, NewRecord, bound_template, mutable_field};
use crate::domain::{is_content_owner, validate_fields};
use crate::evaluation::set_current;
use crate::journal::{FileChanges, begin_operation, derived_uuid, digest};
use crate::package::{
    ExchangeRecord, Operation, Package, PackageLimits, PackageType, WireRef, format_error,
    parse_ref,
};
use crate::records::{
    field_id, find_identity, matching_reference, record_by_id, require_record, required_string,
};
use crate::task::ResearchTask;
use crate::templates::{
    DIRECTORY_TEMPLATE_ID, Template, equivalent_template, persist_template, template_by_version,
};
use crate::{Error, Fields, Kind, Record, Result, Workspace};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use uuid::Uuid;

mod papers;
pub use papers::ReferenceChoice;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ImportProgress {
    pub stage: &'static str,
    pub processed: usize,
    pub total: usize,
}

pub type ImportObserver<'a> = dyn Fn(ImportProgress) -> Result<()> + 'a;

pub(crate) fn progress(
    observer: Option<&ImportObserver<'_>>,
    stage: &'static str,
    processed: usize,
    total: usize,
) -> Result<()> {
    if let Some(observer) = observer {
        observer(ImportProgress {
            stage,
            processed,
            total,
        })?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImportIntent {
    PortableCreate,
    TaskReturn,
    Exchange,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRequest {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_package_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_reference_revision: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_snapshot_revision: Option<i64>,
    #[serde(default)]
    pub intent: Option<ImportIntent>,
    #[serde(default)]
    pub target_parent_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unclassified_kind: Option<Kind>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub topics_only: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prompts_only: bool,
    #[serde(default)]
    pub mount_at_root: bool,
    #[serde(default)]
    pub selected_roots: Option<Vec<String>>,
    #[serde(default)]
    pub external_map: BTreeMap<Uuid, Uuid>,
    #[serde(default)]
    pub template_map: BTreeMap<String, TemplateSelection>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub copy_templates: BTreeSet<String>,
    #[serde(default)]
    pub skip_records: BTreeSet<String>,
    #[serde(default)]
    pub rename: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reference_choices: BTreeMap<String, ReferenceChoice>,
    #[serde(default)]
    pub snapshot_fields: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub adopt_content_template: bool,
    #[serde(default)]
    pub adopt_current_evaluation: bool,
    #[serde(default)]
    pub allow_personal_updates: BTreeSet<Uuid>,
    #[serde(default)]
    pub limits: PackageLimits,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateSelection {
    pub id: Uuid,
    pub version: u32,
}

#[derive(Clone, Debug, Serialize)]
struct Mapping {
    id: Uuid,
    version: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
struct Outcome {
    record_key: String,
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_title: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    root: bool,
    action: &'static str,
    target: Option<Mapping>,
    differences: Vec<String>,
    selectable_fields: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ImportReport {
    intent: ImportIntent,
    records: Vec<Outcome>,
    root_count: usize,
    asset_changes: Vec<String>,
    omitted: Vec<Value>,
    additional_changes: Vec<Value>,
    inferred_links: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    review: Option<Value>,
}

impl Workspace {
    pub fn inspect_package(&self, path: &Path, limits: &PackageLimits) -> Result<Value> {
        self.inspect_package_observed(path, limits, None)
    }

    pub(crate) fn inspect_package_observed(
        &self,
        path: &Path,
        limits: &PackageLimits,
        observer: Option<&ImportObserver<'_>>,
    ) -> Result<Value> {
        progress(observer, "loading", 0, 0)?;
        let package = Package::load_observed(self, path, limits, observer)?;
        progress(observer, "preparing", 0, 0)?;
        let total = package.records.len();
        let records = package.records.iter().enumerate().map(|(processed, record)| {
            progress(observer, "inspecting_records", processed, total)?;
            Ok(json!({
                "key": record.record_key, "kind": record.kind, "operation": record.op, "id": record.id,
                "title": record.fields.get("title").or_else(|| record.fields.get("display_name")),
                "role": record.fields.get("role"),
                "parent": record.fields.get("parent").or_else(|| record.fields.get("direction")),
                "source_revision": record.provenance.as_ref()
                    .and_then(|provenance| provenance.get("revision"))
                    .and_then(Value::as_i64)
                    .filter(|revision| *revision > 0),
                "current_evaluation_state": match record.fields.get("current_evaluation") {
                    None => "omitted", Some(Value::Null) => "clear", Some(_) => "selected",
                },
            }))
        }).collect::<Result<Vec<_>>>()?;
        progress(observer, "inspecting_records", total, total)?;
        let details = json!({
            "manifest": package.manifest, "fingerprint": package.fingerprint,
            "entries": package.entries, "total_bytes": package.total_bytes,
            "only_create": package.only_create(), "contains_update": package.has_update(),
            "supports_topic_import": package.topic_import_roots().is_some(),
            "supports_prompt_import": package.supports_prompt_import(),
            "records": records
        });
        progress(observer, "finishing", 0, 0)?;
        Ok(details)
    }

    pub fn preview_import(&self, request: ImportRequest) -> Result<Value> {
        self.preview_import_observed(request, None)
    }

    pub(crate) fn preview_import_observed(
        &self,
        request: ImportRequest,
        observer: Option<&ImportObserver<'_>>,
    ) -> Result<Value> {
        progress(observer, "loading", 0, 0)?;
        let package = Package::load_observed(self, &request.path, &request.limits, observer)?;
        progress(observer, "preparing", 0, 0)?;
        self.preview_import_inner(package, request, None, observer)
    }

    pub(crate) fn preview_loaded_import(
        &self,
        package: Package,
        request: ImportRequest,
    ) -> Result<Value> {
        self.preview_import_inner(package, request, None, None)
    }

    pub(crate) fn preview_import_record(
        &self,
        request: ImportRequest,
        key: &str,
        confirmed_plan: &str,
    ) -> Result<Value> {
        let package = Package::load(self, &request.path, &request.limits)?;
        self.preview_import_inner(package, request, Some((key, confirmed_plan)), None)
    }

    fn preview_import_inner(
        &self,
        package: Package,
        request: ImportRequest,
        review: Option<(&str, &str)>,
        observer: Option<&ImportObserver<'_>>,
    ) -> Result<Value> {
        verify_package_fingerprint(&package, &request)?;
        self.read(|db, manifest| {
            let intent = import_intent(&package, &request, manifest.workspace_id)?;
            let revision = revision(db)?;
            verify_reviewed_revision(&request, revision)?;
            let plan = plan_fingerprint(&package, &request, manifest.workspace_id, revision, false)?;
            if let Some((_, expected)) = review
                && expected != plan
                && expected != plan_fingerprint(&package, &request, manifest.workspace_id, revision, true)?
            {
                return Err(Error::new("PLAN_STALE","导入依据已变化，请重新预览"));
            }
            let graph = Graph::new(&package)?;
            let mut simulation = Connection::open_in_memory()?;
            crate::backup::copy_sqlite_snapshot(db, &mut simulation, |processed, total| {
                progress(observer, "snapshot", processed, total)
            })?;
            simulation.pragma_update(None, "foreign_keys", true)?;
            simulation.pragma_update(None, "trusted_schema", false)?;
            crate::workspace::require_workspace_tables(&simulation)?;
            let tx = simulation.transaction()?;
            let mut files = FileChanges::default();
            let operation = Uuid::new_v4();
            begin_operation(&tx, operation, "preview")?;
            let (report, _) = execute_import(self, &tx, &mut files, operation, &graph, &request, intent, manifest.workspace_id,
                review.map(|(key,_)|key), observer).map_err(|mut error| {
                    if matches!(error.code, "REFERENCE_REVIEW_REQUIRED" | "REFERENCE_METADATA_REQUIRED" | "IMPORT_MAPPING_CONFLICT") && error.details.is_object() {
                        error.details["workspace_revision"] = json!(revision);
                        error.details["package_fingerprint"] = json!(package.fingerprint);
                    }
                    error
                })?;
            progress(observer, "finishing", 0, 0)?;
            if let Some((key,_))=review {
                let record=report.records.iter().find(|record|record.record_key==key)
                    .ok_or_else(||Error::new("INVALID_INPUT","所选记录不在预览范围内"))?;
                return Ok(json!({"plan":plan,"record":record,"review":report.review}));
            }
            Ok(json!({
                "plan": plan, "workspace_id": manifest.workspace_id, "workspace_revision": revision,
                "package_id": package.manifest.package_id, "package_fingerprint": package.fingerprint,
                "entries": package.entries, "bytes": package.total_bytes, "report": report
            }))
        })
    }

    pub fn apply_import(
        &self,
        operation: Uuid,
        request: ImportRequest,
        confirmed_plan: String,
    ) -> Result<Value> {
        self.apply_import_observed(operation, request, confirmed_plan, None)
    }

    pub(crate) fn apply_import_observed(
        &self,
        operation: Uuid,
        request: ImportRequest,
        confirmed_plan: String,
        observer: Option<&ImportObserver<'_>>,
    ) -> Result<Value> {
        progress(observer, "loading", 0, 0)?;
        let package = Package::load_observed(self, &request.path, &request.limits, observer)?;
        progress(observer, "preparing", 0, 0)?;
        self.apply_loaded_import_observed(operation, package, request, confirmed_plan, observer)
    }

    pub(crate) fn apply_loaded_import(
        &self,
        operation: Uuid,
        package: Package,
        request: ImportRequest,
        confirmed_plan: String,
    ) -> Result<Value> {
        self.apply_loaded_import_observed(operation, package, request, confirmed_plan, None)
    }

    fn apply_loaded_import_observed(
        &self,
        operation: Uuid,
        package: Package,
        request: ImportRequest,
        confirmed_plan: String,
        observer: Option<&ImportObserver<'_>>,
    ) -> Result<Value> {
        verify_package_fingerprint(&package, &request)?;
        let request_hash = json!({"import": request, "plan": confirmed_plan, "package_fingerprint": package.fingerprint});
        self.write_transaction(operation, &request_hash, |db, files| {
            let identity: String = db.query_row(
                "SELECT workspace_id FROM workspace_meta WHERE singleton=1",
                [],
                |row| row.get(0),
            )?;
            let identity = Uuid::parse_str(&identity)
                .map_err(|_| Error::new("WORKSPACE_CORRUPT", "工作区身份无效"))?;
            let intent = import_intent(&package, &request, identity)?;
            let current_revision = revision(db)?;
            verify_reviewed_revision(&request, current_revision)?;
            if plan_fingerprint(&package, &request, identity, current_revision, false)?
                != confirmed_plan
                && plan_fingerprint(&package, &request, identity, current_revision, true)?
                    != confirmed_plan
            {
                return Err(Error::new(
                    "PLAN_STALE",
                    "工作区、数据包或导入选项已变化，请重新预览",
                ));
            }
            let graph = Graph::new(&package)?;
            let (report, changed) = execute_import(
                self, db, files, operation, &graph, &request, intent, identity, None, observer,
            )?;
            let target_parent_id = match request.unclassified_kind {
                Some(kind) => crate::organize::existing_unclassified_destination(db, kind)?,
                None => request.target_parent_id,
            };
            // After this checkpoint the journal may publish files and commit the database.
            progress(observer, "committing", 0, 0)?;
            Ok((
                changed,
                json!({
                    "package_id": package.manifest.package_id,
                    "package_title": package.manifest.title,
                    "source_name": request.path.file_name().and_then(|name| name.to_str()),
                    "target_parent_id": target_parent_id,
                    "unclassified_kind": request.unclassified_kind,
                    "mounted_at_root": request.mount_at_root,
                    "report": report,
                }),
            ))
        })
    }
}

fn verify_package_fingerprint(package: &Package, request: &ImportRequest) -> Result<()> {
    if request
        .expected_package_fingerprint
        .as_deref()
        .is_some_and(|expected| expected != package.fingerprint)
    {
        return Err(Error::new(
            "SOURCE_CHANGED",
            "数据包已变化，请重新读取并核对导入范围",
        ));
    }
    Ok(())
}

fn verify_reviewed_revision(request: &ImportRequest, current: i64) -> Result<()> {
    if [
        request.reviewed_reference_revision,
        request.reviewed_snapshot_revision,
    ]
    .into_iter()
    .flatten()
    .any(|reviewed| reviewed != current)
    {
        return Err(Error::new("PLAN_STALE", "工作区已变化，请重新核对导入选择"));
    }
    Ok(())
}

fn revision(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT revision FROM workspace_meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?)
}

fn plan_fingerprint(
    package: &Package,
    request: &ImportRequest,
    workspace_id: Uuid,
    revision: i64,
    legacy_with_path: bool,
) -> Result<String> {
    let mut options = serde_json::to_value(request)?;
    if !legacy_with_path {
        // The loaded contents identify the source even if the file has moved.
        options
            .as_object_mut()
            .expect("serialized import request")
            .remove("path");
    }
    Ok(digest(&serde_json::to_vec(&json!([
        workspace_id,
        revision,
        package.fingerprint,
        options
    ]))?))
}

fn import_intent(
    package: &Package,
    request: &ImportRequest,
    workspace: Uuid,
) -> Result<ImportIntent> {
    if request.prompts_only {
        if !package.supports_prompt_import() {
            return Err(Error::new(
                "PROMPT_IMPORT_SCOPE",
                "此入口仅接收自定义提示词模板的新增包或快照包",
            ));
        }
        if request.topics_only
            || request.target_parent_id.is_some()
            || request.unclassified_kind.is_some()
            || request.mount_at_root
            || !request.snapshot_fields.is_empty()
        {
            return Err(Error::new(
                "INVALID_IMPORT_OPTIONS",
                "导入提示词模板时保留已有模板及其内容",
            ));
        }
    }
    let task = package.manifest.source.task_id;
    let intent = request.intent.unwrap_or_else(|| {
        if task.is_some() {
            ImportIntent::TaskReturn
        } else if package.only_create() {
            ImportIntent::PortableCreate
        } else {
            ImportIntent::Exchange
        }
    });
    if package.has_update() || intent == ImportIntent::TaskReturn {
        if package.manifest.source_workspace_id != Some(workspace) {
            return Err(
                Error::new("WORKSPACE_MISMATCH", "数据包来源工作区与当前工作区不同").with_details(
                    json!({"source": package.manifest.source_workspace_id, "target": workspace}),
                ),
            );
        }
    }
    if intent == ImportIntent::PortableCreate && !package.only_create() {
        return Err(format_error("普通新增入口只接受纯新增包"));
    }
    if intent == ImportIntent::PortableCreate
        && (request.adopt_content_template
            || request.adopt_current_evaluation
            || !request.snapshot_fields.is_empty()
            || !request.allow_personal_updates.is_empty())
    {
        return Err(Error::new(
            "INVALID_IMPORT_OPTIONS",
            "普通新增计划只允许复用、跳过或另建对象",
        ));
    }
    if task.is_some() && intent == ImportIntent::Exchange {
        return Err(Error::new(
            "TASK_MISMATCH",
            "任务结果须使用原任务回写或纯新增入口",
        ));
    }
    if intent == ImportIntent::TaskReturn && task.is_none() {
        return Err(Error::new("TASK_MISMATCH", "任务回写缺少任务 ID"));
    }
    Ok(intent)
}

struct Graph<'a> {
    package: &'a Package,
    keys: HashMap<&'a str, usize>,
    ids: HashMap<(Uuid, Option<u32>), usize>,
    markdown_refs: HashMap<usize, Vec<(WireRef, Kind)>>,
}

impl<'a> Graph<'a> {
    fn new(package: &'a Package) -> Result<Self> {
        let keys = package
            .records
            .iter()
            .enumerate()
            .map(|(index, record)| (record.record_key.as_str(), index))
            .collect();
        let ids = package
            .records
            .iter()
            .enumerate()
            .filter_map(|(index, record)| record.id.map(|id| ((id, record_version(record)), index)))
            .collect();
        let mut markdown_refs = HashMap::new();
        for (index, record) in package.records.iter().enumerate() {
            if !package.has_nonempty_body(record) {
                continue;
            }
            if let Some(body) = package.record_body(record)? {
                let refs = crate::links::logical_links(&body)
                    .into_iter()
                    .map(|link| (link.reference, link.kind))
                    .collect::<Vec<_>>();
                if !refs.is_empty() {
                    markdown_refs.insert(index, refs);
                }
            }
        }
        Ok(Self {
            package,
            keys,
            ids,
            markdown_refs,
        })
    }

    fn dependencies(&self, index: usize, selecting: bool) -> Result<Vec<(WireRef, Option<u32>)>> {
        let mut needs = references(&self.package.records[index], selecting)?;
        needs.extend(
            self.markdown_refs
                .get(&index)
                .into_iter()
                .flatten()
                .map(|(reference, _)| (reference.clone(), None)),
        );
        Ok(needs)
    }

    fn internal(&self, reference: &WireRef, version: Option<u32>) -> Result<Option<usize>> {
        match reference {
            WireRef::Local { local } => {
                let index = *self
                    .keys
                    .get(local.as_str())
                    .ok_or_else(|| format_error(format!("找不到包内引用 {local}")))?;
                if version.is_some() && version != record_version(&self.package.records[index]) {
                    return Err(format_error(format!("包内模板 {local} 的版本与引用不一致")));
                }
                Ok(Some(index))
            }
            WireRef::Id { id } => Ok(self.ids.get(&(*id, version)).copied()),
        }
    }

    fn key_for(&self, reference: &WireRef) -> Result<WireRef> {
        if let Some(index) = self.internal(reference, None)? {
            return Ok(WireRef::Local {
                local: self.package.records[index].record_key.clone(),
            });
        }
        Ok(reference.clone())
    }

    fn selected(
        &self,
        request: &ImportRequest,
    ) -> Result<(Vec<usize>, HashSet<usize>, Vec<WireRef>)> {
        let mut adjacency: HashMap<WireRef, Vec<usize>> = HashMap::new();
        for (index, record) in self.package.records.iter().enumerate() {
            if let Some(owner) = owner_ref(record)? {
                adjacency
                    .entry(self.key_for(&owner)?)
                    .or_default()
                    .push(index);
            }
        }
        let roots = if let Some(keys) = &request.selected_roots {
            keys.iter()
                .map(|key| WireRef::Local { local: key.clone() })
                .collect()
        } else {
            self.package.manifest.roots.clone()
        };
        let root_indices = roots
            .iter()
            .map(|reference| self.internal(reference, None))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect::<HashSet<_>>();
        let mut included = HashSet::new();
        let mut expanded = HashSet::new();
        let mut queued: VecDeque<_> = roots.iter().cloned().map(|root| (root, true)).collect();
        while let Some((item, descend)) = queued.pop_front() {
            let position = self.internal(&item, None)?;
            let owner = position.map(|index| &self.package.records[index]);
            if owner.is_some_and(|record| request.skip_records.contains(&record.record_key)) {
                continue;
            }
            if descend {
                let key = owner.map_or(item, |record| WireRef::Local {
                    local: record.record_key.clone(),
                });
                if expanded.insert(key.clone()) {
                    queued.extend(adjacency.get(&key).into_iter().flatten().map(|&child| {
                        (
                            WireRef::Local {
                                local: self.package.records[child].record_key.clone(),
                            },
                            true,
                        )
                    }));
                }
            }
            let Some(index) = position else { continue };
            if !included.insert(index) {
                continue;
            }
            let record = &self.package.records[index];
            for (dependency, version) in self.dependencies(index, true)? {
                if root_indices.contains(&index)
                    && override_parent(record, request)
                    && record
                        .reference("parent")?
                        .or(record.reference("direction")?)
                        .as_ref()
                        == Some(&dependency)
                {
                    continue;
                }
                if let Some(position) = self.internal(&dependency, version)? {
                    let linked = &self.package.records[position];
                    if request.skip_records.contains(&linked.record_key) {
                        return Err(format_error(format!(
                            "{} 仍依赖已跳过的 {}",
                            record.record_key, linked.record_key
                        ))
                        .with_details(json!({"record_key":record.record_key,
                            "excluded_dependency_key":linked.record_key})));
                    }
                    // A supporting item brings its owned notes and evidence. A required
                    // ancestor supplies only its own record, leaving unrelated branches out.
                    let descend = matches!(
                        linked.kind.as_str(),
                        "reference" | "resource" | "attachment"
                    );
                    if descend || !included.contains(&position) {
                        queued.push_back((
                            WireRef::Local {
                                local: linked.record_key.clone(),
                            },
                            descend,
                        ));
                    }
                }
            }
        }
        let mut edges: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut indegree = HashMap::new();
        let mut ready = BinaryHeap::new();
        for &index in &included {
            let record = &self.package.records[index];
            let mut needs = HashSet::new();
            for (dependency, version) in self.dependencies(index, false)? {
                if root_indices.contains(&index)
                    && override_parent(record, request)
                    && record
                        .reference("parent")?
                        .or(record.reference("direction")?)
                        .as_ref()
                        == Some(&dependency)
                {
                    continue;
                }
                if let Some(position) = self.internal(&dependency, version)? {
                    if included.contains(&position) {
                        needs.insert(position);
                    }
                }
            }
            if needs.is_empty() {
                ready.push(Reverse((priority(record), index)));
            }
            indegree.insert(index, needs.len());
            for dependency in needs {
                edges.entry(dependency).or_default().push(index);
            }
        }
        let mut sorted = Vec::new();
        while let Some(Reverse((_, index))) = ready.pop() {
            sorted.push(index);
            for neighbor in edges.remove(&index).unwrap_or_default() {
                let count = indegree
                    .get_mut(&neighbor)
                    .expect("known package dependency");
                *count -= 1;
                if *count == 0 {
                    ready.push(Reverse((
                        priority(&self.package.records[neighbor]),
                        neighbor,
                    )));
                }
            }
        }
        if sorted.len() != included.len() {
            return Err(format_error("数据包包含循环的父子、所有者或评估依赖"));
        }
        Ok((sorted, root_indices, roots))
    }
}

fn owner_ref(record: &ExchangeRecord) -> Result<Option<WireRef>> {
    let field = match record.kind.as_str() {
        "category" => "parent",
        "topic" => "direction",
        "section" | "attachment_folder" | "evaluation" => "owner",
        "relation" => "from",
        "reference_evidence" => "relation",
        _ => return Ok(None),
    };
    record.reference(field)
}

fn references(record: &ExchangeRecord, selecting: bool) -> Result<Vec<(WireRef, Option<u32>)>> {
    let mut result = Vec::new();
    for field in [
        "parent",
        "direction",
        "owner",
        "parent_folder",
        "from",
        "to",
        "folder",
        "relation",
        "supersedes",
    ] {
        if selecting
            && field == "to"
            && record.kind == "relation"
            && record
                .fields
                .get("to_type")
                .and_then(Value::as_str)
                .is_some_and(|kind| matches!(kind, "category" | "topic"))
        {
            continue;
        }
        if let Some(reference) = record.reference(field)? {
            result.push((reference, None));
        }
    }
    if let Some(template) = record.fields.get("content_template") {
        let reference = parse_ref(template.get("template"))?
            .ok_or_else(|| format_error("内容模板引用不完整"))?;
        let version = template
            .get("version")
            .and_then(Value::as_u64)
            .and_then(|version| u32::try_from(version).ok())
            .filter(|version| *version > 0)
            .ok_or_else(|| format_error("内容模板未指定确切版本"))?;
        result.push((reference, Some(version)));
    }
    let reference = record.reference("template")?;
    let version = record
        .fields
        .get("template_version")
        .and_then(Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .filter(|version| *version > 0);
    match (reference, version) {
        (Some(reference), Some(version)) => result.push((reference, Some(version))),
        (None, None) => {}
        _ => return Err(format_error("评分绑定的模板引用与版本必须成对提供")),
    }
    if selecting {
        if let Some(reference) = record.reference("current_evaluation")? {
            result.push((reference, None));
        }
    }
    if let Some(scores) = record.fields.get("scores").and_then(Value::as_array) {
        for score in scores {
            if let Some(references) = score.get("evidence_refs").and_then(Value::as_array) {
                for reference in references {
                    result.push((
                        parse_ref(Some(reference))?
                            .ok_or_else(|| format_error("评估证据缺少文献引用"))?,
                        None,
                    ));
                }
            }
        }
    }
    Ok(result)
}

fn priority(record: &ExchangeRecord) -> u8 {
    match record.kind.as_str() {
        "template" => 0,
        "category" | "topic" | "reference" | "resource" | "attachment" | "prompt" => 1,
        "section" | "attachment_folder" => 2,
        "relation" => 3,
        "reference_evidence" | "evaluation" => 4,
        _ => 5,
    }
}

fn record_version(record: &ExchangeRecord) -> Option<u32> {
    (record.kind == "template")
        .then(|| record.fields["version"].as_u64().unwrap_or_default() as u32)
}

fn override_parent(record: &ExchangeRecord, request: &ImportRequest) -> bool {
    matches!(record.kind.as_str(), "category" | "topic")
        && (request.mount_at_root || request.target_parent_id.is_some())
}

struct Importer<'a, 'b> {
    editor: Editor<'a>,
    graph: &'b Graph<'b>,
    request: &'b ImportRequest,
    intent: ImportIntent,
    workspace_id: Uuid,
    mapping: HashMap<usize, Mapping>,
    modified_mappings: HashSet<String>,
    report: ImportReport,
    template_changed: bool,
    instantiate: Vec<Uuid>,
    current: Vec<(Uuid, Option<WireRef>)>,
    root_indices: HashSet<usize>,
    external_roots: HashSet<Uuid>,
    inferred: Vec<(Uuid, Kind, Uuid)>,
    review_key: Option<String>,
    review_topic_papers: HashSet<usize>,
    papers: papers::Plan,
}

fn execute_import(
    workspace: &Workspace,
    db: &Connection,
    files: &mut FileChanges,
    operation: Uuid,
    graph: &Graph<'_>,
    request: &ImportRequest,
    intent: ImportIntent,
    workspace_id: Uuid,
    review_key: Option<&str>,
    observer: Option<&ImportObserver<'_>>,
) -> Result<(ImportReport, bool)> {
    let package = graph.package;
    let mut editor = Editor::new(
        workspace,
        db,
        files,
        operation,
        if package.manifest.source.kind == "ai" || intent == ImportIntent::TaskReturn {
            "ai"
        } else {
            "import"
        },
    );
    let unclassified_kind = request.unclassified_kind;
    let resolved_request = if let Some(kind) = unclassified_kind {
        if !matches!(kind, Kind::Category | Kind::Topic)
            || intent != ImportIntent::PortableCreate
            || request.target_parent_id.is_some()
            || request.mount_at_root
            || (request.topics_only && kind != Kind::Topic)
        {
            return Err(Error::new(
                "INVALID_IMPORT_OPTIONS",
                "未分类仅接收纯新增分类、方向或选题，不能同时指定其他挂载位置",
            ));
        }
        // A preview and its eventual commit must describe the same new destination IDs.
        // The plan is tied to this workspace revision and package, so any intervening
        // change invalidates the preview before the IDs can be reused.
        let revision_bytes = revision(db)?.to_le_bytes();
        let root_id = derived_uuid(&[
            b"unclassified-import-root",
            workspace_id.as_bytes(),
            package.manifest.package_id.as_bytes(),
            &revision_bytes,
        ]);
        let direction_id = derived_uuid(&[
            b"unclassified-import-direction",
            workspace_id.as_bytes(),
            package.manifest.package_id.as_bytes(),
            &revision_bytes,
        ]);
        let target = crate::organize::unclassified_destination_with_ids(
            &mut editor,
            kind,
            root_id,
            direction_id,
        )?;
        let mut resolved = request.clone();
        resolved.unclassified_kind = None;
        resolved.target_parent_id = Some(target);
        if request.selected_roots.is_none() {
            for root in &package.manifest.roots {
                if let WireRef::Id { id } = root
                    && graph.internal(root, None)?.is_none()
                {
                    if resolved
                        .external_map
                        .get(id)
                        .is_some_and(|mapped| *mapped != target)
                    {
                        return Err(Error::new(
                            "INVALID_IMPORT_OPTIONS",
                            "未分类目标与包外根对象的映射冲突",
                        ));
                    }
                    resolved.external_map.insert(*id, target);
                }
            }
        }
        Some(resolved)
    } else {
        None
    };
    let request = resolved_request.as_ref().unwrap_or(request);
    if request.topics_only {
        verify_topic_import(db, graph, request, intent)?;
    } else if !package.only_create()
        && intent != ImportIntent::TaskReturn
        && !request.reference_choices.is_empty()
    {
        return Err(Error::new(
            "INVALID_IMPORT_OPTIONS",
            "文献及附件冲突处理适用于新增选题或调研任务回写",
        ));
    }
    for key in request.snapshot_fields.keys() {
        if graph
            .keys
            .get(key.as_str())
            .is_none_or(|&position| package.records[position].op != Operation::Snapshot)
        {
            return Err(
                Error::new("INVALID_IMPORT_OPTIONS", "字段合并只能用于包内快照记录")
                    .with_details(json!({"record_key": key})),
            );
        }
    }
    for key in &request.copy_templates {
        if request.template_map.contains_key(key)
            || graph
                .keys
                .get(key.as_str())
                .is_none_or(|&index| package.records[index].kind != "template")
        {
            return Err(
                Error::new("INVALID_IMPORT_OPTIONS", "请选择要另存的包内模板版本")
                    .with_details(json!({"record_key":key})),
            );
        }
    }
    let task = if intent == ImportIntent::TaskReturn {
        let task_id = package
            .manifest
            .source
            .task_id
            .ok_or_else(|| format_error("回写数据缺少任务 ID"))?;
        let task = crate::task::authenticate_task(db, task_id, workspace_id)?;
        if package.contains_file("task.json") {
            crate::task::verify_task_copy(&task, &package.file("task.json")?)?;
        }
        if request.target_parent_id.is_some()
            || request.mount_at_root
            || request.adopt_content_template
            || request.adopt_current_evaluation
            || !request.external_map.is_empty()
            || !request.template_map.is_empty()
            || !request.copy_templates.is_empty()
            || !request.allow_personal_updates.is_empty()
        {
            return Err(crate::task::scope_error(
                task.payload.target.id,
                "原任务回写不能重选挂载、映射或授权范围",
            ));
        }
        Some(task)
    } else {
        None
    };
    let previous: Option<String> = db
        .query_row(
            "SELECT fingerprint FROM imported_packages WHERE package_id = ?1",
            [package.manifest.package_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    if previous
        .as_ref()
        .is_some_and(|fingerprint| fingerprint != &package.fingerprint)
    {
        return Err(Error::new(
            "PACKAGE_ID_REUSED",
            "相同包 ID 的内容已改变，请为新包分配新 ID",
        ));
    }
    db.execute(
        "INSERT INTO imported_packages (package_id, fingerprint, last_operation_id) VALUES (?1, ?2, ?3)
         ON CONFLICT(package_id) DO UPDATE SET last_operation_id=excluded.last_operation_id",
        params![package.manifest.package_id.to_string(), package.fingerprint, operation.to_string()],
    )?;
    let (mut order, mut root_indices, mut roots) = graph.selected(request)?;
    if let Some(kind) = unclassified_kind {
        validate_unclassified_roots(graph, &order, &roots, kind)?;
    }
    let read_only_reuse = task.is_some();
    if let Some(task) = &task
        && !task.permits_reference_attachments()
        && let Some(attachment) = order
            .iter()
            .map(|&index| &package.records[index])
            .find(|record| record.kind == "attachment")
    {
        let mut error =
            crate::task::scope_error(task.payload.target.id, "原任务未授权导入文献附件");
        error.details["record_key"] = json!(attachment.record_key);
        return Err(error);
    }
    let mut strict_papers = HashSet::new();
    let paper_order = if request.topics_only
        || (task.is_some()
            && order
                .iter()
                .any(|&index| package.records[index].kind == "reference"))
    {
        strict_papers.extend(order.iter().filter_map(|&index| {
            let row = &package.records[index];
            (row.kind == "reference").then(|| row.record_key.clone())
        }));
        Some(order.clone())
    } else if package.only_create() {
        let topics: Vec<_> = order
            .iter()
            .filter_map(|&index| {
                let record = &package.records[index];
                (record.kind == "topic").then(|| record.record_key.clone())
            })
            .collect();
        let has_topics = !topics.is_empty();
        if has_topics {
            // Topic-linked papers retain the stricter identifying-metadata requirement.
            // The root override avoids pulling their ancestor classifications into scope.
            let mut topic_scope = request.clone();
            topic_scope.selected_roots = Some(topics);
            topic_scope.target_parent_id = Some(Uuid::nil());
            topic_scope.mount_at_root = false;
            strict_papers.extend(graph.selected(&topic_scope)?.0.iter().filter_map(|&index| {
                let row = &package.records[index];
                (row.kind == "reference").then(|| row.record_key.clone())
            }));
        }
        if has_topics
            || order
                .iter()
                .any(|&index| package.records[index].kind == "reference")
        {
            Some(order.clone())
        } else {
            None
        }
    } else {
        None
    };
    if paper_order.is_none() && !request.reference_choices.is_empty() {
        return Err(Error::new(
            "INVALID_IMPORT_OPTIONS",
            "当前范围没有可处理的文献",
        ));
    }
    let mut review_topic_papers: HashSet<_> = paper_order
        .as_ref()
        .into_iter()
        .flatten()
        .copied()
        .collect();
    let materials: HashSet<_> = review_topic_papers
        .iter()
        .copied()
        .filter(|&index| {
            matches!(
                package.records[index].kind.as_str(),
                "reference" | "attachment"
            )
        })
        .collect();
    // A shared paper can also have links and evidence owned outside the topic subtree.
    if !materials.is_empty() {
        for &index in &order {
            let record = &package.records[index];
            if record.kind == "relation" {
                for field in ["from", "to"] {
                    if let Some(reference) = record.reference(field)?
                        && let Some(position) = graph.internal(&reference, None)?
                        && materials.contains(&position)
                    {
                        review_topic_papers.insert(index);
                    }
                }
            }
        }
        for &index in &order {
            let record = &package.records[index];
            if record.kind == "reference_evidence"
                && let Some(reference) = record.reference("relation")?
                && let Some(position) = graph.internal(&reference, None)?
                && review_topic_papers.contains(&position)
            {
                review_topic_papers.insert(index);
            }
        }
    }
    let mut papers = match paper_order {
        Some(paper_order) => papers::plan(
            db,
            graph,
            &paper_order,
            &order,
            request,
            read_only_reuse,
            &strict_papers,
        )?,
        None => papers::Plan::default(),
    };
    let effective_request;
    let request = if papers.skipped.is_empty() {
        request
    } else {
        let mut effective = request.clone();
        effective
            .skip_records
            .extend(papers.skipped.iter().cloned());
        let (remaining, selected_roots, selected_refs) = graph.selected(&effective)?;
        let retained: HashSet<_> = remaining.iter().copied().collect();
        for position in order.iter().filter(|position| !retained.contains(position)) {
            let key = package.records[*position].record_key.clone();
            effective.skip_records.insert(key.clone());
            papers.skipped.insert(key);
        }
        order = remaining;
        root_indices = selected_roots;
        roots = selected_refs;
        effective_request = effective;
        &effective_request
    };
    let selected: HashSet<_> = order.iter().copied().collect();
    let mut external_roots = HashSet::new();
    for root in &roots {
        if let WireRef::Id { id } = root
            && graph.internal(root, None)?.is_none()
        {
            external_roots.insert(*id);
        }
    }
    if let Some(task) = &task {
        if request.selected_roots.is_none() {
            if let Some((_, unexpected)) =
                package.records.iter().enumerate().find(|(index, record)| {
                    !selected.contains(index) && !request.skip_records.contains(&record.record_key)
                })
            {
                let mut error = crate::task::scope_error(
                    task.payload.target.id,
                    format!("原任务结果包含根范围外的记录 {}", unexpected.record_key),
                );
                error.details["record_key"] = json!(unexpected.record_key);
                return Err(error);
            }
        }
    }
    let modified_mappings = modified_import_mappings(db, package.manifest.package_id)?;
    let mut importer = Importer {
        editor,
        graph,
        request,
        intent,
        workspace_id,
        mapping: HashMap::new(),
        modified_mappings,
        template_changed: false,
        report: ImportReport {
            intent,
            records: Vec::new(),
            root_count: 0,
            asset_changes: Vec::new(),
            omitted: package.manifest.omitted.clone(),
            additional_changes: Vec::new(),
            inferred_links: Vec::new(),
            review: None,
        },
        instantiate: Vec::new(),
        current: Vec::new(),
        root_indices,
        external_roots,
        inferred: Vec::new(),
        review_key: review_key.map(str::to_owned),
        review_topic_papers,
        papers,
    };
    for root in roots {
        if graph.internal(&root, None)?.is_none() {
            let mapping = importer.resolve(&root, None)?;
            let record = require_record(db, mapping.id)?;
            importer.check_root(&record.kind.to_string(), record.role())?;
            if let Some(task) = &task {
                if !task.permits_root(record.id) {
                    return Err(Error::new(
                        "TASK_MISMATCH",
                        "结果包的根对象与原任务目标不符",
                    ));
                }
            }
        }
    }
    let mut task_effects = Vec::new();
    let total = order.len();
    progress(observer, "records", 0, total)?;
    for (processed, position) in order.into_iter().enumerate() {
        progress(observer, "records", processed, total)?;
        let raw = &package.records[position];
        if raw.kind == "relation" {
            let cross = raw
                .fields
                .get("to_type")
                .and_then(Value::as_str)
                .is_some_and(|kind| matches!(kind, "category" | "topic"));
            if cross
                && raw
                    .reference("to")?
                    .map(|reference| graph.internal(&reference, None))
                    .transpose()?
                    .flatten()
                    .is_some_and(|internal| !selected.contains(&internal))
            {
                importer
                    .report
                    .omitted
                    .push(json!({"record_key": raw.record_key, "reason":"cross_scope_relation"}));
                importer.add_outcome(position, raw, "skip", None, vec!["to".into()]);
                continue;
            }
        }
        let (mapping, action, differences) = importer.record(position, task.as_ref())?;
        if request.topics_only {
            importer.verify_topic_mapping(raw, mapping.id)?;
        }
        if let Some(task) = &task {
            if raw.kind == "template" {
                if action == "create"
                    || !task.permits_template(mapping.id, mapping.version.unwrap_or_default())
                {
                    let mut error =
                        crate::task::scope_error(mapping.id, "结果试图创建或选用未授权的模板版本");
                    error.details["record_key"] = json!(raw.record_key);
                    return Err(error);
                }
            } else {
                task_effects.push((
                    raw.entity_kind()?,
                    mapping.id,
                    action.to_owned(),
                    if raw.kind == "attachment" {
                        package.attachment_fields(raw)?
                    } else {
                        raw.fields.clone()
                    },
                ));
            }
        }
        importer.mapping.insert(position, mapping.clone());
        importer.add_outcome(position, raw, action, Some(mapping.clone()), differences);
        if !matches!(action, "already_applied" | "already_modified") {
            db.execute(
                "INSERT INTO import_mappings (package_id, record_key, target_id, template_version, operation_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![package.manifest.package_id.to_string(), raw.record_key, mapping.id.to_string(), mapping.version, operation.to_string()],
            )?;
        }
    }
    progress(observer, "records", total, total)?;
    progress(observer, "finishing", 0, 0)?;
    for id in std::mem::take(&mut importer.instantiate) {
        progress(observer, "finishing", 0, 0)?;
        let owner = require_record(db, id)?;
        let template = bound_template(db, &owner)?;
        importer.editor.instantiate_sections(&owner, &template)?;
    }
    importer.create_inferred_links(observer)?;
    for (id, source) in std::mem::take(&mut importer.current) {
        progress(observer, "finishing", 0, 0)?;
        let owner = require_record(db, id)?;
        let mapped = source
            .as_ref()
            .map(|source| importer.resolve(source, None).map(|mapping| mapping.id))
            .transpose()?;
        set_current(&mut importer.editor, owner, mapped)?;
    }
    if let Some(task) = &task {
        if importer.template_changed {
            return Err(crate::task::scope_error(
                task.payload.target.id,
                "该任务未授权创建模板",
            ));
        }
        let matched_references = importer
            .papers
            .references
            .values()
            .filter_map(|id| *id)
            .chain(importer.papers.package_references.keys().filter_map(|key| {
                importer
                    .graph
                    .keys
                    .get(key.as_str())
                    .and_then(|index| importer.mapping.get(index))
                    .map(|mapping| mapping.id)
            }))
            .collect();
        crate::task::validate_task_effects(
            &importer.editor,
            task,
            &task_effects,
            &matched_references,
            &importer.report.asset_changes,
        )
        .map_err(|mut error| {
            if error.code == "TASK_SCOPE_VIOLATION"
                && error.details["aggregate"] != true
                && let Some(id) = error.details["id"]
                    .as_str()
                    .and_then(|id| Uuid::parse_str(id).ok())
            {
                let mut matches = importer
                    .mapping
                    .iter()
                    .filter(|(_, mapping)| mapping.id == id);
                if let Some((&position, _)) = matches.next()
                    && matches.next().is_none()
                {
                    error.details["record_key"] = json!(package.records[position].record_key);
                }
            }
            error
        })?;
    }
    importer.report.additional_changes = importer
        .editor
        .finish_observed(|processed, total| progress(observer, "history", processed, total))?;
    for record in package
        .records
        .iter()
        .enumerate()
        .filter(|(index, _)| !selected.contains(index))
        .map(|(_, record)| record)
    {
        importer
            .report
            .omitted
            .push(json!({"record_key": record.record_key,
                "reason": if importer.papers.skipped.contains(&record.record_key) { "reference_conflict_skipped" }
                    else if request.skip_records.contains(&record.record_key) { "explicitly_excluded" }
                    else { "outside_selection" }
            }));
    }
    let changed = importer.template_changed
        || !importer.report.asset_changes.is_empty()
        || !importer.report.additional_changes.is_empty();
    if let Some(task) = task.filter(|_| changed) {
        crate::task::note_return(
            db,
            task.payload.task_id,
            operation,
            package.manifest.package_id,
        )?;
    }
    Ok((importer.report, changed))
}

fn validate_unclassified_roots(
    graph: &Graph<'_>,
    order: &[usize],
    roots: &[WireRef],
    kind: Kind,
) -> Result<()> {
    let expected = if kind == Kind::Topic {
        "topic"
    } else {
        "category"
    };
    let selected: HashSet<_> = order.iter().copied().collect();
    let mut by_owner: HashMap<WireRef, (usize, bool)> = HashMap::new();
    for &index in order {
        let row = &graph.package.records[index];
        if matches!(row.kind.as_str(), "category" | "topic")
            && let Some(owner) = owner_ref(row)?
        {
            let counts = by_owner.entry(graph.key_for(&owner)?).or_default();
            if row.kind == expected {
                counts.0 += 1;
            } else {
                counts.1 = true;
            }
        }
    }
    let mut found = false;
    for root in roots {
        if let Some(index) = graph.internal(root, None)? {
            if !selected.contains(&index) {
                continue;
            }
            if graph.package.records[index].kind != expected {
                return Err(Error::new(
                    "INVALID_TARGET",
                    "未分类不能同时接收不同类型的根对象",
                ));
            }
            found = true;
        } else {
            let (count, wrong_kind) = by_owner
                .get(&graph.key_for(root)?)
                .copied()
                .unwrap_or_default();
            if count == 0 || wrong_kind {
                return Err(Error::new(
                    "INVALID_TARGET",
                    "未分类目标需要分类、方向或具体选题根对象",
                ));
            }
            found = true;
        }
    }
    if !found {
        return Err(Error::new("INVALID_TARGET", "没有选中可放入未分类的对象"));
    }
    Ok(())
}

fn verify_topic_import(
    db: &Connection,
    graph: &Graph<'_>,
    request: &ImportRequest,
    intent: ImportIntent,
) -> Result<()> {
    if request.path.is_dir() {
        return Err(Error::new(
            "INVALID_TOPIC_PACKAGE",
            "导入具体选题请选择 JSON 或 ZIP 文件",
        ));
    }
    let package = graph.package;
    let roots = package.topic_import_roots().ok_or_else(|| {
        Error::new(
            "INVALID_TOPIC_PACKAGE",
            "请选择以具体选题为根的新增包。目录、方向、快照及任务结果请从对应入口导入。",
        )
    })?;
    if intent != ImportIntent::PortableCreate
        || request.mount_at_root
        || request.selected_roots.as_ref().is_some_and(|keys| {
            keys.is_empty() || keys.iter().any(|key| !roots.contains(key.as_str()))
        })
    {
        return Err(Error::new(
            "INVALID_IMPORT_OPTIONS",
            "当前方向导入仅允许选中包内具体选题",
        ));
    }
    let direction = request
        .target_parent_id
        .ok_or_else(|| Error::new("INVALID_TARGET", "请指定接收选题的方向"))?;
    let target = require_record(db, direction)?;
    if target.kind != Kind::Category || target.role() != "direction" || target.deleted_at.is_some()
    {
        return Err(Error::new(
            "INVALID_TARGET",
            "选题导入目标必须是有效的选题方向",
        ));
    }
    for row in &package.records {
        if row.kind != "topic"
            && let Some(owner) = owner_ref(row)?
            && graph.internal(&owner, None)?.is_none()
        {
            return Err(Error::new(
                "INVALID_TOPIC_PACKAGE",
                "选题包内的板块和关联须归属于包内对象",
            )
            .with_details(json!({"record_key":row.record_key})));
        }
    }
    Ok(())
}

impl Importer<'_, '_> {
    fn verify_topic_mapping(&self, raw: &ExchangeRecord, id: Uuid) -> Result<()> {
        if raw.kind == "template" {
            return Ok(());
        }
        let expected_owner = if raw.kind == "topic" {
            self.request.target_parent_id
        } else if let Some(owner) = owner_ref(raw)? {
            Some(self.resolve(&owner, None)?.id)
        } else {
            return Ok(());
        };
        let record = require_record(self.editor.db, id)?;
        let actual_owner = if record.kind == Kind::AttachmentFolder {
            record.identifier("owner_id")?
        } else {
            record.scope_id
        };
        if record.kind != raw.entity_kind()?
            || record.deleted_at.is_some()
            || actual_owner != expected_owner
        {
            return Err(Error::new(
                "TOPIC_IMPORT_TARGET_MISMATCH",
                "已有同身份对象的归属与此次选题导入不一致",
            )
            .with_details(
                json!({"record_key":raw.record_key,"id":id,"expected_owner":expected_owner}),
            ));
        }
        Ok(())
    }
    fn resolve(&self, reference: &WireRef, version: Option<u32>) -> Result<Mapping> {
        if let Some(index) = self.graph.internal(reference, version)? {
            return self.mapping.get(&index).cloned().ok_or_else(|| {
                format_error(format!(
                    "所选范围缺少已解析的依赖 {}",
                    self.graph.package.records[index].record_key
                ))
            });
        }
        let WireRef::Id { id } = reference else {
            return Err(format_error("缺少包内对象引用"));
        };
        let same_workspace =
            self.graph.package.manifest.source_workspace_id == Some(self.workspace_id);
        let mapped = self
            .request
            .external_map
            .get(id)
            .copied()
            .or_else(|| {
                (same_workspace && self.intent != ImportIntent::PortableCreate).then_some(*id)
            })
            .ok_or_else(|| {
                Error::new("TARGET_MAPPING_REQUIRED", "包外引用需要明确选择本地对象")
                    .with_details(json!({"source_id": id, "version": version}))
            })?;
        if let Some(version) = version {
            if template_by_version(self.editor.db, mapped, version)?.is_none() {
                return Err(Error::new("TEMPLATE_NOT_FOUND", "包外映射的模板版本不存在"));
            }
        } else if record_by_id(self.editor.db, mapped)?.is_none() {
            return Err(Error::new("TARGET_MAPPING_REQUIRED", "包外映射目标不存在")
                .with_details(json!({"source_id": id, "mapped": mapped})));
        }
        Ok(Mapping {
            id: mapped,
            version,
        })
    }

    fn record(
        &mut self,
        index: usize,
        task: Option<&ResearchTask>,
    ) -> Result<(Mapping, &'static str, Vec<String>)> {
        let package = self.graph.package;
        let raw = &package.records[index];
        let previous: Option<(String, Option<u32>)> = self.editor.db.query_row(
            "SELECT target_id, template_version FROM import_mappings WHERE package_id = ?1 AND record_key = ?2",
            params![package.manifest.package_id.to_string(), raw.record_key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        if let Some((id, version)) = previous {
            let id = Uuid::parse_str(&id)
                .map_err(|_| Error::new("WORKSPACE_CORRUPT", "已记录的导入映射无效"))?;
            self.validate_previous_mount(index, raw, id)?;
            if raw.kind == "template" {
                let stored_version = version
                    .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "已记录的模板映射缺少版本"))?;
                if template_by_version(self.editor.db, id, stored_version)?.is_none() {
                    return Err(Error::new("IMPORT_MAPPING_CONFLICT", "此数据包对应的模板版本已不可用")
                        .with_details(json!({"record_key":raw.record_key,"target_id":id,"version":stored_version})));
                }
                let requested = self
                    .request
                    .template_map
                    .get(&raw.record_key)
                    .map(|selection| (selection.id, Some(selection.version)))
                    .or_else(|| {
                        self.request
                            .copy_templates
                            .contains(&raw.record_key)
                            .then(|| (self.copied_template_id(raw), record_version(raw)))
                    });
                if requested.is_some_and(|mapping| mapping != (id, version)) {
                    return Err(Error::new(
                        "IMPORT_MAPPING_CONFLICT",
                        "该模板已导入并绑定本地版本",
                    )
                    .with_details(json!({"record_key":raw.record_key,"id":id,"version":version})));
                }
            }
            let action = if self.modified_mappings.contains(&raw.record_key) {
                "already_modified"
            } else {
                "already_applied"
            };
            return Ok((Mapping { id, version }, action, Vec::new()));
        }
        if raw.kind == "template" {
            return self.template(raw);
        }
        let kind = raw.entity_kind()?;
        if self.root_indices.contains(&index) && self.request.selected_roots.is_none() {
            self.check_root(
                &raw.kind,
                raw.fields
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or(&raw.kind),
            )?;
        }
        let mut fields = self.fields(index, raw, kind)?;
        validate_fields(kind, &fields)?;
        if kind == Kind::ReferenceEvidence && raw.op == Operation::Create {
            let link = require_record(
                self.editor.db,
                crate::records::required_id(&fields, "relation_id")?,
            )?;
            if link.kind == Kind::Relation && link.archived_at.is_some() {
                return Err(Error::new(
                    "REFERENCE_LINK_ARCHIVED",
                    "添加文献证据前请先处理已归档的关联",
                )
                .with_details(json!({"record_key":raw.record_key,"id":link.id,
                        "revision":link.revision,"kind":"relation"})));
            }
        }
        let original_id = raw.id.unwrap_or_else(|| {
            derived_uuid(&[
                b"exchange",
                self.workspace_id.as_bytes(),
                package.manifest.package_id.as_bytes(),
                raw.record_key.as_bytes(),
            ])
        });
        let mut id = original_id;
        let renamed = if let Some(name) = self.request.rename.get(&raw.record_key) {
            if raw.op != Operation::Create
                || name.trim().is_empty()
                || !matches!(
                    kind,
                    Kind::Category
                        | Kind::Topic
                        | Kind::Section
                        | Kind::Reference
                        | Kind::Resource
                        | Kind::Prompt
                )
            {
                return Err(format_error("只有新增名称型记录才能改名后另建"));
            }
            fields.insert("title".into(), json!(name));
            id = derived_uuid(&[b"renamed", original_id.as_bytes(), name.as_bytes()]);
            true
        } else {
            false
        };
        let read_body = || package.record_body(raw);
        let package_target = self
            .papers
            .package_references
            .get(&raw.record_key)
            .or_else(|| self.papers.package_attachments.get(&raw.record_key));
        let candidate = if let Some(target) = package_target {
            let position = self
                .graph
                .keys
                .get(target.as_str())
                .ok_or_else(|| format_error("文献或附件的包内复用目标不存在"))?;
            let mapped = self
                .mapping
                .get(position)
                .ok_or_else(|| format_error("文献或附件的包内复用目标尚未解析"))?;
            Some(require_record(self.editor.db, mapped.id)?)
        } else if let Some(choice) = self.papers.references.get(&raw.record_key) {
            if let Some(target) = choice {
                Some(require_record(self.editor.db, *target)?)
            } else {
                id = derived_uuid(&[
                    b"separate-reference",
                    id.as_bytes(),
                    package.manifest.package_id.as_bytes(),
                ]);
                record_by_id(self.editor.db, id)?
            }
        } else if let Some(target) = self.papers.attachments.get(&raw.record_key) {
            Some(require_record(self.editor.db, *target)?)
        } else {
            let mut candidate = record_by_id(self.editor.db, id)?;
            if self.review_topic_papers.contains(&index)
                && let Some(existing) = candidate.as_ref()
                && existing.kind == kind
                && existing.deleted_at.is_none()
            {
                let changed_asset = kind == Kind::Attachment
                    && (existing.fields.get("sha256") != fields.get("sha256")
                        || existing.archived_at.is_some());
                let remapped_link = kind == Kind::Relation
                    && matches!(
                        fields.get("relation_type").and_then(Value::as_str),
                        Some("attachment_link" | "reference_link")
                    )
                    && ["from_id", "to_id", "relation_type"]
                        .iter()
                        .any(|field| existing.fields.get(*field) != fields.get(*field));
                let remapped_evidence = kind == Kind::ReferenceEvidence
                    && existing.fields.get("relation_id") != fields.get("relation_id");
                if changed_asset || remapped_link || remapped_evidence {
                    id = derived_uuid(&[
                        b"scoped-topic-import",
                        id.as_bytes(),
                        package.manifest.package_id.as_bytes(),
                    ]);
                    candidate = record_by_id(self.editor.db, id)?;
                }
            }
            if candidate.is_none() && raw.op != Operation::Update {
                if kind == Kind::Reference
                    && self.papers.unmatched_references.contains(&raw.record_key)
                {
                    // The shared-paper planner has already checked the whole workspace and
                    // the package; repeating a legacy-index lookup here scales quadratically.
                    None
                } else {
                    self.semantic_match(kind, &fields, renamed)?
                }
            } else {
                candidate
            }
        };
        if let Some(existing) = &candidate {
            if existing.kind != kind || existing.deleted_at.is_some() {
                return Err(
                    Error::new("IMPORT_CONFLICT", "匹配的本地对象已删除或类型不同").with_details(
                        json!({"record_key": raw.record_key, "local_id": existing.id}),
                    ),
                );
            }
            id = existing.id;
            let reference_link = kind == Kind::Relation
                && raw.op == Operation::Create
                && (fields.get("relation_type") == Some(&json!("reference_link"))
                    || (fields.get("relation_type") == Some(&json!("attachment_link"))
                        && fields.get("from_type") == Some(&json!("reference"))));
            if reference_link
                && ["from_id", "to_id", "relation_type"]
                    .iter()
                    .any(|field| existing.fields.get(*field) != fields.get(*field))
            {
                return Err(
                    Error::new("IMPORT_MAPPING_CONFLICT", "已有文献关联 ID 指向其他对象")
                        .with_details(json!({"record_key":raw.record_key,"id":existing.id})),
                );
            }
            if reference_link && existing.archived_at.is_some() {
                return Err(Error::new(
                    "REFERENCE_LINK_ARCHIVED",
                    "复用前请先处理已归档的文献关联",
                )
                .with_details(json!({"record_key":raw.record_key,"id":existing.id,
                        "revision":existing.revision,"kind":"relation"})));
            }
        }
        if raw.op == Operation::Update {
            let existing = self.editor.check_baseline(
                id,
                raw.expect_revision
                    .ok_or_else(|| format_error("缺少更新基线"))?,
            )?;
            let body = read_body()?
                .map(|text| self.rewrite_links(&text))
                .transpose()?;
            if existing.fields.get("personal") == Some(&Value::Bool(true))
                && !self.request.allow_personal_updates.contains(&id)
            {
                return Err(Error::new(
                    "PERSONAL_UPDATE_REQUIRED",
                    "修改个人板块需要在预览中单独确认",
                )
                .with_details(json!({"record_key": raw.record_key, "id": id})));
            }
            let baseline = match &raw.expect_body_hash {
                BodyBaseline::Provided(hash) => BodyBaseline::Provided(hash.clone()),
                BodyBaseline::Omitted => BodyBaseline::Omitted,
            };
            let differences = differences(&existing, &fields, body.as_deref());
            self.capture_review(raw, &existing, &fields, body.as_deref(), &differences)?;
            let provided_body = body.is_some();
            self.editor.update(existing, fields, body, baseline)?;
            if provided_body {
                self.infer_links(index, id)?;
            }
            return Ok((Mapping { id, version: None }, "update", differences));
        }
        if kind == Kind::Attachment
            && candidate
                .as_ref()
                .is_none_or(|existing| existing.fields.get("sha256") == fields.get("sha256"))
        {
            self.asset(raw, &fields)?;
        }
        if let Some(mut existing) = candidate {
            let incoming_body = read_body()?
                .map(|text| self.rewrite_links(&text))
                .transpose()?;
            let diff = differences(&existing, &fields, incoming_body.as_deref());
            self.capture_review(raw, &existing, &fields, incoming_body.as_deref(), &diff)?;
            if raw.op == Operation::Create || self.request.prompts_only {
                return Ok((Mapping { id, version: None }, "reuse", diff));
            }
            let selected = self
                .request
                .snapshot_fields
                .get(&raw.record_key)
                .cloned()
                .unwrap_or_default();
            let mut patch = Fields::new();
            let mut body = None;
            for field in selected {
                if field == "body" {
                    body = incoming_body.clone();
                } else if mutable_field(kind, &field) {
                    if let Some(value) = fields.get(&field) {
                        patch.insert(field, value.clone());
                    }
                } else {
                    return Err(format_error(format!("不能直接合并字段 {field}")));
                }
            }
            if !patch.is_empty() || body.is_some() {
                if existing.fields.get("personal") == Some(&Value::Bool(true))
                    && !self.request.allow_personal_updates.contains(&id)
                {
                    return Err(Error::new(
                        "PERSONAL_UPDATE_REQUIRED",
                        "修改个人板块需要单独确认",
                    ));
                }
                let expected = BodyBaseline::Provided(existing.body_hash.clone());
                let provided_body = body.is_some();
                existing = self.editor.update(existing, patch, body, expected)?;
                if provided_body {
                    self.infer_links(index, id)?;
                }
            }
            if self.request.adopt_content_template && is_content_owner(kind) {
                for key in ["content_template_id", "content_template_version"] {
                    if let Some(value) = fields.get(key) {
                        existing.fields.insert(key.into(), value.clone());
                    }
                }
                bound_template(self.editor.db, &existing)?;
                self.editor.save(existing, false)?;
                self.instantiate.push(id);
            }
            self.queue_current(raw, id);
            return Ok((Mapping { id, version: None }, "merge", diff));
        }
        let body = read_body()?
            .map(|text| self.rewrite_links(&text))
            .transpose()?;
        let implicit_template =
            raw.op == Operation::Create && !raw.fields.contains_key("content_template");
        if implicit_template
            && is_content_owner(kind)
            && let Some(task) = task
        {
            let role = if kind == Kind::Category {
                fields
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            } else {
                kind.name()
            };
            if let Some((template_id, version)) = task.content_template_choice(role)
                && template_id != DIRECTORY_TEMPLATE_ID
            {
                fields.insert("content_template_id".into(), json!(template_id));
                fields.insert("content_template_version".into(), json!(version));
            }
        }
        let created = self.editor.create(NewRecord {
            kind,
            id,
            fields,
            body,
            instantiate: false,
        })?;
        self.infer_links(index, id)?;
        if raw.op == Operation::Snapshot && raw.fields.get("archived") == Some(&Value::Bool(true)) {
            let mut item = created;
            item.archived_at = Some(self.editor.timestamp.clone());
            self.editor.save(item, false)?;
        }
        let bare_category = kind == Kind::Category
            && implicit_template
            && !task.is_some_and(ResearchTask::permits_new_direction_sections);
        if is_content_owner(kind)
            && !bare_category
            && raw.fields.get("sections_complete") != Some(&Value::Bool(true))
        {
            self.instantiate.push(id);
        }
        self.queue_current(raw, id);
        Ok((Mapping { id, version: None }, "create", Vec::new()))
    }

    fn capture_review(
        &mut self,
        raw: &ExchangeRecord,
        existing: &Record,
        incoming: &Fields,
        body: Option<&str>,
        diff: &[String],
    ) -> Result<()> {
        if self.review_key.as_deref() != Some(&raw.record_key) {
            return Ok(());
        }
        let selected = self.request.snapshot_fields.get(&raw.record_key);
        let uses_source = |field: &str| {
            raw.op == Operation::Update
                || raw.op == Operation::Snapshot
                    && (selected.is_some_and(|selected| selected.iter().any(|name| name == field))
                        || self.request.adopt_content_template
                            && matches!(field, "content_template_id" | "content_template_version"))
        };
        let fields=diff.iter().filter(|key|key.as_str()!="body").map(|key| json!({
            "field":key,"local":review_value(existing.fields.get(key)),"incoming":review_value(incoming.get(key)),
            "uses_source":uses_source(key),
        })).collect::<Vec<_>>();
        let body = body
            .filter(|_| diff.iter().any(|key| key == "body"))
            .map(|value| {
                let before = existing
                    .body_path
                    .as_ref()
                    .and_then(|path| self.editor.files.markdown(self.editor.workspace, path).ok());
                json!({"field":"body","local":before.as_deref().map(|body|review_text(body,800)),
                "incoming":review_text(value,800),"local_hash":existing.body_hash,
                "incoming_hash":digest(value.as_bytes()),"uses_source":uses_source("body")})
            });
        let mut assessment = None;
        if raw.op == Operation::Snapshot && matches!(existing.role(), "direction" | "topic") {
            let current = crate::evaluation::current_evaluation(self.editor.db, existing)?;
            let local = current
                .map(|record| evaluation_review(record.id, &record.fields))
                .transpose()?;
            let incoming = match raw.reference("current_evaluation")? {
                Some(source) => {
                    if let Some(index) = self.graph.internal(&source, None)? {
                        let record = &self.graph.package.records[index];
                        json!({"state":"selected","reference":source,"summary":crate::evaluation::evaluation_summary(&record.fields).ok(),
                            "evaluated_at":record.fields.get("evaluated_at"),"template":record.fields["template_snapshot"].get("title"),
                            "version":record.fields["template_snapshot"].get("version")})
                    } else {
                        json!({"state":"selected","reference":source})
                    }
                }
                None => {
                    json!({"state":if raw.fields.contains_key("current_evaluation"){"clear"}else{"omitted"}})
                }
            };
            assessment = Some(json!({"local":local,"incoming":incoming,
                "uses_source":self.request.adopt_current_evaluation&&raw.fields.contains_key("current_evaluation")}));
        }
        self.report.review = Some(json!({"record_key":raw.record_key,"target_id":existing.id,
            "title":existing.title(),"fields":fields,"body":body,"assessment":assessment}));
        Ok(())
    }

    fn add_outcome(
        &mut self,
        position: usize,
        raw: &ExchangeRecord,
        action: &'static str,
        target: Option<Mapping>,
        differences: Vec<String>,
    ) {
        let selectable_fields = if action == "merge" && self.intent == ImportIntent::Exchange {
            raw.entity_kind()
                .ok()
                .map(|kind| {
                    differences
                        .iter()
                        .filter(|field| field.as_str() == "body" || mutable_field(kind, field))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let root = self.root_indices.contains(&position);
        self.report.root_count += usize::from(root);
        self.report.records.push(Outcome {
            record_key: raw.record_key.clone(),
            kind: raw.kind.clone(),
            role: raw
                .fields
                .get("role")
                .and_then(Value::as_str)
                .map(str::to_owned),
            source_title: raw
                .fields
                .get("title")
                .or_else(|| raw.fields.get("display_name"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            root,
            action,
            target,
            differences,
            selectable_fields,
        });
    }

    fn fields(&self, index: usize, raw: &ExchangeRecord, kind: Kind) -> Result<Fields> {
        for field in [
            "parent_id",
            "direction_id",
            "owner_id",
            "parent_folder_id",
            "from_id",
            "to_id",
            "folder_id",
            "relation_id",
            "supersedes_id",
            "content_template_id",
            "content_template_version",
            "template_id",
            "current_evaluation_id",
        ] {
            if raw.fields.contains_key(field) {
                return Err(format_error(format!(
                    "数据包必须使用结构化引用，不能提供 {field}"
                )));
            }
        }
        if raw.op == Operation::Update {
            for path in [
                "role",
                "parent",
                "direction",
                "owner",
                "from",
                "to",
                "relation",
                "content_template",
                "current_evaluation",
                "sections_complete",
                "archived",
                "asset_file",
                "omitted",
                "template",
            ] {
                if raw.fields.contains_key(path) {
                    return Err(format_error(format!("增量更新不能改变 {path}")));
                }
            }
        }
        if raw.op == Operation::Create
            && raw.fields.keys().any(|key| {
                matches!(
                    key.as_str(),
                    "current_evaluation"
                        | "current_evaluation_id"
                        | "sections_complete"
                        | "archived"
                )
            })
        {
            return Err(format_error("普通新增不能指定当前评估或快照状态"));
        }
        if raw.op == Operation::Snapshot
            && is_content_owner(kind)
            && (!raw.fields.contains_key("content_template")
                || !raw
                    .fields
                    .get("sections_complete")
                    .is_some_and(Value::is_boolean))
        {
            return Err(format_error("所有者快照需要实际内容模板版本及板块完整标志"));
        }
        let mut fields = if kind == Kind::Attachment {
            self.graph.package.attachment_fields(raw)?
        } else {
            raw.fields.clone()
        };
        for (wire, internal) in [
            ("parent", "parent_id"),
            ("direction", "direction_id"),
            ("owner", "owner_id"),
            ("parent_folder", "parent_folder_id"),
            ("from", "from_id"),
            ("to", "to_id"),
            ("folder", "folder_id"),
            ("relation", "relation_id"),
            ("supersedes", "supersedes_id"),
        ] {
            let root_override = self.root_indices.contains(&index)
                && override_parent(raw, self.request)
                && ((wire == "parent" && kind == Kind::Category)
                    || (wire == "direction" && kind == Kind::Topic));
            if root_override {
                fields.remove(wire);
                fields.insert(internal.into(), json!(self.request.target_parent_id));
            } else if let Some(value) = fields.remove(wire) {
                let mapped = parse_ref(Some(&value))?
                    .as_ref()
                    .map(|value| self.resolve(value, None).map(|mapped| mapped.id))
                    .transpose()?;
                fields.insert(internal.into(), json!(mapped));
            }
        }
        if let Some(binding) = fields.remove("content_template") {
            let reference = parse_ref(binding.get("template"))?
                .ok_or_else(|| format_error("内容模板没有目标引用"))?;
            let version = binding
                .get("version")
                .and_then(Value::as_u64)
                .map(|value| value as u32);
            let mapped = self.resolve(&reference, version)?;
            fields.insert("content_template_id".into(), json!(mapped.id));
            fields.insert("content_template_version".into(), json!(mapped.version));
        }
        if let Some(binding) = fields.remove("template") {
            let reference =
                parse_ref(Some(&binding))?.ok_or_else(|| format_error("评估没有目标评分模板"))?;
            let version = fields
                .get("template_version")
                .and_then(Value::as_u64)
                .map(|value| value as u32);
            let mapped = self.resolve(&reference, version)?;
            fields.insert("template_id".into(), json!(mapped.id));
            fields.insert("template_version".into(), json!(mapped.version));
        }
        if let Some(scores) = fields.get_mut("scores").and_then(Value::as_array_mut) {
            for score in scores {
                let score = score
                    .as_object_mut()
                    .ok_or_else(|| format_error("每项评分须为对象"))?;
                if score.contains_key("evidence_reference_ids") {
                    return Err(format_error("数据包评分证据必须使用 evidence_refs"));
                }
                if let Some(references) = score.remove("evidence_refs") {
                    let mut mapped = Vec::new();
                    for reference in references
                        .as_array()
                        .ok_or_else(|| format_error("评分的文献依据须为数组"))?
                    {
                        let reference = parse_ref(Some(reference))?
                            .ok_or_else(|| format_error("文献依据缺少引用"))?;
                        mapped.push(self.resolve(&reference, None)?.id);
                    }
                    score.insert("evidence_reference_ids".into(), json!(mapped));
                }
                if self.graph.package.manifest.source.kind == "ai"
                    && score.get("dimension_key") == Some(&json!("interest"))
                {
                    score.insert("value".into(), Value::Null);
                }
            }
        }
        if let Some(current) = fields.remove("current_evaluation") {
            if !matches!(kind, Kind::Category | Kind::Topic)
                || (fields.get("role") == Some(&json!("branch")) && !current.is_null())
            {
                return Err(format_error("当前评估只能属于方向或具体选题"));
            }
        }
        for key in [
            "sections_complete",
            "body_file",
            "asset_file",
            "omitted",
            "archived",
            "suggest_current",
        ] {
            fields.remove(key);
        }
        if fields.contains_key("verification_status")
            && matches!(
                kind,
                Kind::Section | Kind::Reference | Kind::Resource | Kind::Evaluation
            )
        {
            fields.insert("verification_status".into(), json!("unverified"));
        }
        Ok(fields)
    }

    fn semantic_match(&self, kind: Kind, fields: &Fields, renamed: bool) -> Result<Option<Record>> {
        if kind == Kind::Reference && !renamed {
            return matching_reference(self.editor.db, fields);
        }
        let scope = kind
            .scoped_field()
            .map(|field| field_id(fields, field))
            .transpose()?
            .flatten();
        let key = match kind {
            Kind::Category | Kind::Topic => {
                crate::records::normalize(required_string(fields, "title")?)
            }
            Kind::Section => required_string(fields, "key")?.to_owned(),
            Kind::AttachmentFolder => format!(
                "{}:{}",
                crate::records::required_id(fields, "owner_id")?,
                crate::records::normalize(required_string(fields, "title")?)
            ),
            Kind::Relation => {
                let kind = required_string(fields, "relation_type")?;
                let target = crate::records::required_id(fields, "to_id")?;
                let from = scope.ok_or_else(|| format_error("关联缺少所有者"))?;
                if kind == "related_to" && from > target {
                    return find_identity(
                        self.editor.db,
                        Kind::Relation,
                        Some(target),
                        &format!("{kind}:{from}"),
                    );
                }
                format!("{kind}:{target}")
            }
            _ => return Ok(None),
        };
        let matched = find_identity(self.editor.db, kind, scope, &key)?;
        if renamed && matched.is_some() {
            return Err(Error::new("IMPORT_CONFLICT", "另建名称仍与本地对象冲突"));
        }
        Ok(matched)
    }

    fn asset(&mut self, raw: &ExchangeRecord, fields: &Fields) -> Result<()> {
        let hash = required_string(fields, "sha256")?;
        let size = fields
            .get("size_bytes")
            .and_then(Value::as_u64)
            .ok_or_else(|| format_error("附件需要有效字节数"))?;
        let file = raw.fields.get("asset_file").and_then(Value::as_str);
        if file.is_none() == (raw.fields.get("omitted") != Some(&Value::Bool(true))) {
            return Err(format_error("附件必须包含实际字节或标记为省略字节"));
        }
        let path = file.map(|name| self.graph.package.file(name)).transpose()?;
        if register_asset(&mut self.editor, hash, size, path.as_deref())? {
            self.report.asset_changes.push(hash.into());
        }
        Ok(())
    }

    fn template(&mut self, raw: &ExchangeRecord) -> Result<(Mapping, &'static str, Vec<String>)> {
        let version = record_version(raw).ok_or_else(|| format_error("模板缺少版本"))?;
        let source_id = raw.id.unwrap_or_else(|| {
            derived_uuid(&[
                self.graph.package.manifest.package_id.as_bytes(),
                raw.record_key.as_bytes(),
            ])
        });
        let copy = self.request.copy_templates.contains(&raw.record_key);
        let id = if copy {
            self.copied_template_id(raw)
        } else {
            source_id
        };
        let mut fields = raw.fields.clone();
        fields.insert("id".into(), json!(id));
        if copy {
            fields.insert("builtin".into(), json!(false));
        }
        let template: Template = serde_json::from_value(Value::Object(fields))
            .map_err(|error| format_error(error.to_string()))?;
        crate::templates::validate_template(&template)?;
        if let Some(selection) = self.request.template_map.get(&raw.record_key) {
            let existing = template_by_version(self.editor.db, selection.id, selection.version)?
                .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "指定映射的模板版本不存在"))?;
            if !equivalent_template(&template, &existing) {
                return Err(Error::new(
                    "INVALID_TEMPLATE",
                    "所选本地版本与来源模板定义不同",
                ));
            }
            return Ok((
                Mapping {
                    id: existing.id,
                    version: Some(existing.version),
                },
                "reuse",
                Vec::new(),
            ));
        }
        if let Some(existing) = template_by_version(self.editor.db, id, version)? {
            if !equivalent_template(&template, &existing) {
                let equivalent: Vec<_> = crate::templates::list_templates(self.editor.db)?
                    .iter()
                    .filter(|local| equivalent_template(&template, local))
                    .map(|local| json!({"id":local.id,"version":local.version,"title":local.title}))
                    .collect();
                return Err(Error::new(
                    "TEMPLATE_CONFLICT",
                    "同 ID 和版本的模板定义不同，请选择等价版本或另存来源模板",
                )
                .with_details(
                    json!({"record_key": raw.record_key, "id": id, "version": version,
                        "title":template.title,"equivalent_templates":equivalent}),
                ));
            }
            return Ok((
                Mapping {
                    id,
                    version: Some(version),
                },
                "reuse",
                Vec::new(),
            ));
        }
        persist_template(self.editor.db, &template)?;
        self.template_changed = true;
        Ok((
            Mapping {
                id,
                version: Some(version),
            },
            "create",
            Vec::new(),
        ))
    }

    fn copied_template_id(&self, raw: &ExchangeRecord) -> Uuid {
        derived_uuid(&[
            b"import-template-copy",
            self.graph.package.manifest.package_id.as_bytes(),
            raw.record_key.as_bytes(),
        ])
    }

    fn queue_current(&mut self, raw: &ExchangeRecord, id: Uuid) {
        if self.request.adopt_current_evaluation
            && raw.op == Operation::Snapshot
            && raw.fields.contains_key("current_evaluation")
            && raw.fields.get("role") != Some(&json!("branch"))
        {
            if let Ok(reference) = raw.reference("current_evaluation") {
                self.current.push((id, reference));
            }
        }
    }

    fn check_root(&self, kind: &str, role: &str) -> Result<()> {
        let valid = match self.graph.package.manifest.package_type {
            PackageType::Field => kind == "category" && role == "branch",
            PackageType::Direction => kind == "category" && role == "direction",
            PackageType::Topic => kind == "topic",
            _ => true,
        };
        if !valid {
            return Err(format_error("包类型与根节点的类别或角色不一致"));
        }
        Ok(())
    }

    fn validate_previous_mount(&self, index: usize, raw: &ExchangeRecord, id: Uuid) -> Result<()> {
        if raw.kind == "template" {
            return Ok(());
        }
        let item = require_previous_record(self.editor.db, raw, id)?;
        if self.root_indices.contains(&index) && override_parent(raw, self.request) {
            if item.scope_id != self.request.target_parent_id {
                return Err(Error::new(
                    "IMPORT_MAPPING_CONFLICT",
                    "已经导入的对象与新的挂载位置不同",
                )
                .with_details(json!({"record_key": raw.record_key, "target_id": id})));
            }
        }
        let source_parent = match raw.kind.as_str() {
            "category" => raw.reference("parent")?,
            "topic" => raw.reference("direction")?,
            _ => None,
        };
        if let Some(WireRef::Id { id: source_id }) = source_parent
            && self.external_roots.contains(&source_id)
        {
            let target = self.resolve(&WireRef::Id { id: source_id }, None)?.id;
            if item.scope_id != Some(target) {
                return Err(Error::new(
                    "IMPORT_MAPPING_CONFLICT",
                    "已经导入的对象与包外根对象的新映射位置不同",
                )
                .with_details(
                    json!({"record_key":raw.record_key,"target_id":id,"requested_parent":target}),
                ));
            }
        }
        Ok(())
    }

    fn infer_links(&mut self, index: usize, owner: Uuid) -> Result<()> {
        for (reference, kind) in self.graph.markdown_refs.get(&index).into_iter().flatten() {
            let target = self.resolve(reference, None)?.id;
            self.inferred.push((owner, *kind, target));
        }
        Ok(())
    }

    fn create_inferred_links(&mut self, observer: Option<&ImportObserver<'_>>) -> Result<()> {
        let mut seen = HashSet::new();
        for (owner, kind, target) in std::mem::take(&mut self.inferred) {
            progress(observer, "finishing", 0, 0)?;
            if !seen.insert((owner, kind, target)) {
                continue;
            }
            if let Some(outcome) = crate::links::connect(&mut self.editor, owner, kind, target)? {
                self.report.inferred_links.push(json!({"id":outcome.id,"from":owner,"to":target,"type":outcome.fields.get("relation_type")}));
            }
        }
        Ok(())
    }

    fn rewrite_links(&self, body: &str) -> Result<String> {
        let mut rewritten = String::with_capacity(body.len());
        let mut from = 0;
        for link in crate::links::logical_links(body) {
            let target = self.resolve(&link.reference, None)?;
            let range = link
                .destination
                .ok_or_else(crate::links::unsupported_destination)?;
            if range.start < from {
                return Err(crate::links::unsupported_destination());
            }
            let (scheme, token) = body[range.clone()]
                .split_once(':')
                .ok_or_else(crate::links::unsupported_destination)?;
            if matches!(link.reference, WireRef::Id {id} if id == target.id) && token.len() == 36 {
                continue;
            }
            rewritten.push_str(&body[from..range.start]);
            rewritten.push_str(scheme);
            rewritten.push(':');
            rewritten.push_str(&target.id.to_string());
            from = range.end;
        }
        rewritten.push_str(&body[from..]);
        Ok(rewritten)
    }
}

fn require_previous_record(db: &Connection, raw: &ExchangeRecord, id: Uuid) -> Result<Record> {
    let item = record_by_id(db, id)?.ok_or_else(|| {
        Error::new(
            "IMPORT_MAPPING_CONFLICT",
            "此数据包对应的对象已永久清理或不可用，不能自动重新创建",
        )
        .with_details(
            json!({"record_key":raw.record_key,"target_id":id,"kind":raw.kind,"reason":"missing"}),
        )
    })?;
    if item.deleted_at.is_some() {
        return Err(Error::new(
            "IMPORT_MAPPING_CONFLICT",
            "此数据包对应的对象在回收站，请先恢复对象，或排除该记录",
        )
        .with_details(
            json!({"record_key":raw.record_key,"target_id":id,"kind":raw.kind,"reason":"in_trash"}),
        ));
    }
    if item.kind != raw.entity_kind()? {
        return Err(Error::new(
            "IMPORT_MAPPING_CONFLICT",
            "此数据包原来的映射目标类型已改变",
        )
        .with_details(
            json!({"record_key":raw.record_key,"target_id":id,"reason":"kind_mismatch"}),
        ));
    }
    Ok(item)
}

fn modified_import_mappings(db: &Connection, package_id: Uuid) -> Result<HashSet<String>> {
    let mut statement = db.prepare(
        "SELECT DISTINCT mapping.record_key
         FROM import_mappings mapping
         JOIN committed_operations original ON original.operation_id=mapping.operation_id
         JOIN change_entries change ON change.record_id=mapping.target_id
         JOIN committed_operations later ON later.operation_id=change.operation_id
         WHERE mapping.package_id=?1 AND change.before_json IS NOT NULL
           AND json_extract(later.result_json,'$.workspace_revision') > json_extract(original.result_json,'$.workspace_revision')
           AND json_remove(change.before_json,'$.revision','$.updated_at')
             <> json_remove(change.after_json,'$.revision','$.updated_at')",
    )?;
    Ok(statement
        .query_map([package_id.to_string()], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn differences(existing: &Record, fields: &Fields, body: Option<&str>) -> Vec<String> {
    let mut result: Vec<String> = fields
        .iter()
        .filter(|(name, value)| existing.fields.get(*name) != Some(*value))
        .map(|(name, _)| name.clone())
        .collect();
    if let Some(body) = body {
        if existing.body_hash.as_ref() != Some(&digest(body.as_bytes())) {
            result.push("body".into());
        }
    }
    result
}

fn review_text(value: &str, limit: usize) -> Value {
    let mut chars = value.chars();
    let text = chars.by_ref().take(limit).collect::<String>();
    json!({"text":text,"truncated":chars.next().is_some()})
}

fn review_value(value: Option<&Value>) -> Option<Value> {
    value.map(|value| match value {
        Value::String(text) => review_text(text, 280),
        value => review_text(&value.to_string(), 280),
    })
}

fn evaluation_review(id: Uuid, fields: &Fields) -> Result<Value> {
    Ok(
        json!({"id":id,"summary":crate::evaluation::evaluation_summary(fields)?,"evaluated_at":fields.get("evaluated_at"),
        "template":fields["template_snapshot"].get("title"),"version":fields["template_snapshot"].get("version")}),
    )
}

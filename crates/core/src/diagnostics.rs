use crate::assets::{asset_by_hash, asset_path, file_state, inspect_asset};
use crate::domain::{ensure_structure, is_content_owner};
use crate::journal::{Journal, active_operations, current_hash};
use crate::records::{record_page, required_string};
use crate::templates::template_by_version;
use crate::workspace::{DB_PATH, check_settings_repair, workspace_schema_issue};
use crate::{Error, Kind, Record, RecordQuery, Result, Workspace};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize)]
pub struct Diagnostic {
    pub code: String,
    pub record_id: Option<Uuid>,
    pub path: Option<String>,
    pub message: String,
    pub details: Value,
}

impl Diagnostic {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            record_id: None,
            path: None,
            message: message.into(),
            details: Value::Null,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub healthy: bool,
    pub workspace_id: Uuid,
    pub issues: Vec<Diagnostic>,
    pub pending_assets: usize,
    pub registered_bodies: usize,
    pub active_journals: Vec<Uuid>,
    pub recovery_check_pending: bool,
    pub search_index_needs_rebuild: Option<bool>,
}

#[derive(Clone)]
pub(crate) struct BoundFile {
    pub(crate) record: Option<Uuid>,
    pub(crate) path: String,
    pub(crate) hash: String,
}

pub(crate) fn parse_id(text: &str) -> Result<Uuid> {
    Uuid::parse_str(text).map_err(|_| Error::new("WORKSPACE_CORRUPT", "登记的对象身份无效"))
}

pub(crate) fn body_files(db: &Connection) -> Result<Vec<BoundFile>> {
    read_body_files(db, false)
}

pub(crate) fn editable_body_files(db: &Connection) -> Result<Vec<BoundFile>> {
    read_body_files(db, true)
}

fn read_body_files(db: &Connection, editable_only: bool) -> Result<Vec<BoundFile>> {
    let mut statement = db.prepare(
        "SELECT id, body_path, body_hash FROM records WHERE body_path IS NOT NULL
         AND (NOT ?1 OR (deleted_at IS NULL AND source != 'builtin')) ORDER BY id",
    )?;
    let rows = statement.query_map([editable_only], |row| {
        Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?))
    })?;
    rows.map(|row| {
        let (id, path, hash) = row?;
        Ok(BoundFile {
            record: Some(parse_id(&id)?),
            path,
            hash,
        })
    })
    .collect()
}

pub(crate) fn history_files(db: &Connection) -> Result<Vec<BoundFile>> {
    let mut statement = db.prepare(
        "SELECT ce.record_id,ce.before_body_path,json_extract(ce.before_json,'$.body_hash')
         FROM change_entries ce JOIN committed_operations op USING(operation_id)
         WHERE ce.before_body_path IS NOT NULL ORDER BY op.committed_at DESC, ce.operation_id,ce.record_id"
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?))
    })?;
    rows.map(|row| {
        let (id, path, hash) = row?;
        Ok(BoundFile {
            record: Some(parse_id(&id)?),
            path,
            hash,
        })
    })
    .collect()
}

pub(crate) fn asset_hashes(db: &Connection) -> Result<Vec<String>> {
    let mut statement = db.prepare("SELECT sha256 FROM asset_blobs ORDER BY sha256")?;
    Ok(statement
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?)
}

pub(crate) fn records_for_doctor(db: &Connection) -> Result<BTreeMap<Uuid, Record>> {
    let mut result = BTreeMap::new();
    let mut cursor = None;
    loop {
        let page = record_page(
            db,
            RecordQuery {
                include_archived: true,
                include_deleted: true,
                limit: Some(1000),
                cursor,
                ..Default::default()
            },
        )?;
        for record in page.items {
            result.insert(record.id, record);
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            return Ok(result);
        }
    }
}

impl Workspace {
    pub fn doctor(&self) -> Result<DoctorReport> {
        let _lock = self.lock(false)?;
        let db = self.connect(false)?;
        let (manifest, _) = self.diagnostic_manifest(&db)?;
        scan(self, &db, manifest.workspace_id)
    }
}

pub(crate) fn scan(
    workspace: &Workspace,
    db: &Connection,
    workspace_id: Uuid,
) -> Result<DoctorReport> {
    scan_observed(workspace, db, workspace_id, |_, _, _| Ok(()))
}

pub(crate) fn scan_observed(
    workspace: &Workspace,
    db: &Connection,
    workspace_id: Uuid,
    observe: impl Fn(&'static str, usize, usize) -> Result<()>,
) -> Result<DoctorReport> {
    observe("database", 0, 0)?;
    let active_journals = active_operations(workspace)?;
    let repairs = crate::repair::special_operations(workspace)?;
    let recovery_check_pending = workspace.recovery_check_pending()?;
    if let Some(error) = workspace_schema_issue(db)? {
        let settings_only = error.details["missing_tables"] == json!(["workspace_settings"]);
        let repair_blocker = settings_only
            .then(|| check_settings_repair(db, !active_journals.is_empty() || !repairs.is_empty()))
            .and_then(Result::err);
        let repairable = settings_only && repair_blocker.is_none();
        let message = if repairable {
            "数据库缺少 workspace_settings，可保全数据库后补齐。".to_owned()
        } else if let Some(blocker) = &repair_blocker {
            format!("数据库缺少 workspace_settings。{}", blocker.message)
        } else if let Some(missing) = error.details["missing_tables"]
            .as_array()
            .filter(|tables| !tables.is_empty())
        {
            let names = missing
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("、");
            format!("数据库缺少必要表 {names}。请从正常完整备份恢复。")
        } else {
            error.message
        };
        let mut issue = Diagnostic::new(error.code, message);
        issue.path = Some(DB_PATH.into());
        issue.details = error.details;
        issue.details["repairable"] = json!(repairable);
        if let Some(blocker) = repair_blocker {
            issue.details["repair_blocker"] = json!(blocker);
        }
        return Ok(DoctorReport {
            healthy: false,
            workspace_id,
            issues: vec![issue],
            pending_assets: 0,
            registered_bodies: 0,
            active_journals,
            recovery_check_pending,
            search_index_needs_rebuild: None,
        });
    }
    let mut issues = Vec::new();
    let mut integrity = db.prepare("PRAGMA integrity_check")?;
    for message in integrity.query_map([], |row| row.get::<_, String>(0))? {
        let message = message?;
        if message != "ok" {
            issues.push(Diagnostic::new("SQLITE_INTEGRITY", message));
        }
    }
    let violations: i64 =
        db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })?;
    if violations != 0 {
        let mut issue = Diagnostic::new("FOREIGN_KEY", "数据库存在外键异常");
        issue.details = json!({"count":violations});
        issues.push(issue);
    }
    for id in repairs {
        let mut issue = Diagnostic::new("RECOVERY_REQUIRED", "有已确认且尚未结束的专用恢复操作");
        issue.details = json!({"recovery_id":id});
        issues.push(issue);
    }
    for &operation in &active_journals {
        let mut issue = Diagnostic::new("RECOVERY_REQUIRED", "有未完成的文件事务");
        issue.details = match Journal::load(workspace, operation) {
            Ok(journal) => {
                json!({"operation_id":operation, "committed":journal.committed(db)?, "files":journal.entries})
            }
            Err(error) => json!({"operation_id":operation,"error":error}),
        };
        issues.push(issue);
    }
    let bodies = body_files(db)?;
    let history = history_files(db)?;
    let assets = asset_hashes(db)?;
    let files = bodies.len() + history.len() + assets.len();
    for (index, file) in bodies.iter().chain(&history).enumerate() {
        observe("scan_files", index, files)?;
        check_bound_file(workspace, file, &mut issues);
    }
    let mut pending_assets = 0;
    for (index, hash) in assets.into_iter().enumerate() {
        observe("scan_files", bodies.len() + history.len() + index, files)?;
        let asset = asset_by_hash(db, &hash)?
            .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "附件资产登记缺失"))?;
        match inspect_asset(workspace, asset.clone()) {
            Ok(observed) if observed.availability == "pending" => {
                pending_assets += 1;
            }
            Ok(observed) if observed.availability == "fault" => {
                let mut issue = Diagnostic::new("ASSET_FAULT", "共享附件字节缺失或不符");
                issue.path = Some(observed.relative_path);
                issue.details = json!({"expected_sha256":hash,"size_bytes":observed.size_bytes});
                issues.push(issue);
            }
            Err(error) => {
                let mut issue = Diagnostic::new(error.code, error.message);
                issue.path = Some(asset.relative_path);
                issues.push(issue);
            }
            _ => {}
        }
    }
    observe("scan_files", files, files)?;
    observe("scan_records", 0, 0)?;
    let records = records_for_doctor(db)?;
    let mut cache = HashSet::new();
    for (index, record) in records.values().enumerate() {
        observe("scan_records", index, records.len())?;
        if let Err(error) = check_record(db, record, &records, &mut cache) {
            let mut issue = Diagnostic::new(error.code, error.message);
            issue.record_id = Some(record.id);
            issue.details = error.details;
            issues.push(issue);
        }
    }
    let mut task_ids = db.prepare("SELECT task_id FROM research_tasks ORDER BY task_id")?;
    for task in task_ids.query_map([], |row| row.get::<_, String>(0))? {
        observe("scan_records", records.len(), records.len())?;
        let id = parse_id(&task?)?;
        if let Err(error) = crate::task::inspect_task(db, id, workspace_id) {
            let mut issue = Diagnostic::new(error.code, error.message);
            issue.details = json!({"task_id":id});
            issues.push(issue);
        }
    }
    observe("scan_records", records.len(), records.len())?;
    Ok(DoctorReport {
        healthy: issues.is_empty(),
        workspace_id,
        issues,
        pending_assets,
        registered_bodies: bodies.len(),
        active_journals,
        recovery_check_pending,
        search_index_needs_rebuild: Some(crate::queries::search_index_needs_rebuild(db)?),
    })
}

fn check_bound_file(workspace: &Workspace, file: &BoundFile, issues: &mut Vec<Diagnostic>) {
    let state = workspace
        .resolve(&file.path)
        .and_then(|path| current_hash(&path));
    let mut issue = match state {
        Ok(Some(actual)) if actual == file.hash => return,
        Ok(Some(actual)) => {
            let mut issue = Diagnostic::new("BODY_HASH_MISMATCH", "文件与数据库登记散列不一致");
            issue.details = json!({"expected":file.hash,"actual":actual});
            issue
        }
        Ok(None) => {
            let mut issue = Diagnostic::new("BODY_MISSING", "已登记的 Markdown 或历史文件缺失");
            issue.details = json!({"expected":file.hash});
            issue
        }
        Err(error) => Diagnostic::new(error.code, error.message),
    };
    issue.path = Some(file.path.clone());
    issue.record_id = file.record;
    issues.push(issue);
}

fn check_record(
    db: &Connection,
    record: &Record,
    records: &BTreeMap<Uuid, Record>,
    templates: &mut HashSet<(Uuid, u32, String)>,
) -> Result<()> {
    if let Some(path) = &record.body_path {
        let parent = record
            .scope_id
            .and_then(|id| records.get(&id))
            .map(|owner| (owner.kind, owner.id));
        let in_trash =
            record.deleted_at.is_some() && record.trashed_topic_body_path().as_ref() == Some(path);
        if record.kind.body_path(record.id, parent)? != *path && !in_trash {
            return Err(Error::new(
                "BODY_PATH_MISMATCH",
                "正文路径与登记的对象身份不符",
            ));
        }
    }
    if record.kind == Kind::Attachment {
        let sha = required_string(&record.fields, "sha256")?;
        let valid = asset_by_hash(db, sha)?.is_some_and(|asset| {
            asset.relative_path == asset_path(sha).unwrap_or_default()
                && Some(asset.size_bytes) == record.fields.get("size_bytes").and_then(Value::as_i64)
        });
        if !valid {
            return Err(Error::new("ASSET_MISMATCH", "附件元数据与共享资产登记不符"));
        }
    }
    if record.deleted_at.is_some() {
        return Ok(());
    }
    if is_content_owner(record.kind) {
        let id = record
            .identifier("content_template_id")?
            .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "内容所有者缺少模板 ID"))?;
        let version = record
            .fields
            .get("content_template_version")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "内容所有者缺少模板版本"))?;
        if !templates.contains(&(id, version, record.role().into())) {
            let template = template_by_version(db, id, version)?
                .ok_or_else(|| Error::new("TEMPLATE_NOT_FOUND", "内容模板版本不存在"))?;
            if template.kind != "content"
                || !template
                    .applicable_to
                    .iter()
                    .any(|role| role == record.role())
            {
                return Err(Error::new("INVALID_TEMPLATE", "内容模板版本与对象角色不符"));
            }
            templates.insert((id, version, record.role().into()));
        }
        if let Some(id) = record.identifier("current_evaluation_id")? {
            if !matches!(record.role(), "direction" | "topic")
                || !records.get(&id).is_some_and(|score| {
                    score.kind == Kind::Evaluation
                        && score.scope_id == Some(record.id)
                        && score.deleted_at.is_none()
                })
            {
                return Err(Error::new("INVALID_EVALUATION", "当前评估指针无效"));
            }
        }
    }
    if matches!(record.kind, Kind::Relation) {
        for field in ["from_id", "to_id"] {
            let target = record.identifier(field)?.and_then(|id| records.get(&id));
            let Some(target) = target else {
                return Err(Error::new("ORPHAN_RELATION", "关联缺少端点"));
            };
            if target.deleted_at.is_some() {
                return Ok(());
            }
        }
    }
    if record.kind == Kind::ReferenceEvidence {
        if let Some(link) = record.scope_id.and_then(|id| records.get(&id)) {
            if link.deleted_at.is_some() {
                return Err(Error::new("ORPHAN_EVIDENCE", "文献证据的父关联已删除"));
            }
        }
    }
    let mut checked = record.clone();
    ensure_structure(db, &mut checked)?;
    if checked.scope_id != record.scope_id {
        return Err(Error::new(
            "STRUCTURAL_MISMATCH",
            "结构索引与对象所有权不一致",
        ));
    }
    Ok(())
}

pub(crate) fn observed_file(
    workspace: &Workspace,
    relative: &str,
) -> Result<Option<(String, u64)>> {
    file_state(&workspace.resolve(relative)?)
}

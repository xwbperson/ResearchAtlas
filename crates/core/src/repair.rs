use crate::archive::{BundleEntry, preflight, write_bundle};
use crate::assets::{asset_by_hash, outside_workspace};
use crate::backup::{backup_limits, database_snapshot, directory_files};
use crate::batch::Editor;
use crate::diagnostics::{history_files, observed_file};
use crate::journal::{
    Bytes, Journal, active_operations, current_hash, derived_uuid, digest, failure_point,
    file_digest,
};
use crate::paths::durable_rename;
use crate::records::require_record;
use crate::workspace::{DB_PATH, now, write_new};
use crate::{Error, Kind, Result, Workspace};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const SPECIAL: &str = ".workspace/journal/recovery";
const FOLLOW_UP_CHECK: &str = ".workspace/journal/recovery/verify-workspace";
const CAPTURE_FORMAT: &str = "research-topic-repair-capture";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairOptions {
    pub capture: PathBuf,
    pub backup: Option<PathBuf>,
    pub record_id: Option<Uuid>,
    pub asset_sha256: Option<String>,
    pub source_file: Option<PathBuf>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairPlan {
    pub recovery_id: Uuid,
    pub workspace_id: Uuid,
    pub workspace_revision: i64,
    capture: PathBuf,
    capture_sha256: String,
    backup: PathBuf,
    repair: Repair,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Repair {
    BlockedJournal {
        original: Journal,
        committed: bool,
        paths: Vec<PathState>,
    },
    Body {
        id: Uuid,
        revision: i64,
        source: String,
        target: PathState,
    },
    Asset {
        sha256: String,
        size_bytes: u64,
        revision: i64,
        source: PathBuf,
        target: PathState,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PathState {
    path: String,
    current: Option<String>,
    target: Option<String>,
}

impl Workspace {
    pub fn preview_repair(&self, options: RepairOptions) -> Result<RepairPlan> {
        let capture = outside_workspace(self, &options.capture)?;
        if capture.starts_with(self.root()) {
            return Err(Error::new(
                "INVALID_OUTPUT_PATH",
                "请将故障现场副本保存在工作区外",
            ));
        }
        let backup = if let Some(backup) = &options.backup {
            outside_workspace(self, backup)?
        } else {
            let stem = capture
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("ResearchAtlas");
            capture.with_file_name(format!("{stem}-修复后备份.zip"))
        };
        if capture == backup || capture.exists() || backup.exists() {
            return Err(Error::new(
                "OUTPUT_EXISTS",
                "请选择两个不同且尚未使用的输出位置",
            ));
        }
        let _lock = self.lock(true)?;
        let db = self.connect(false)?;
        let manifest = self.verify(&db)?;
        let revision = database_revision(&db)?;
        let active = active_operations(self)?;
        let (recovery_id, repair) = if let [operation] = active.as_slice() {
            if options.record_id.is_some() || options.asset_sha256.is_some() {
                return Err(Error::new("RECOVERY_REQUIRED", "请先处置阻塞的原事务"));
            }
            verify_recovery_database(&db)?;
            let original = Journal::load(self, *operation)?;
            let committed = original.committed(&db)?;
            let mut paths = Vec::new();
            for (index, entry) in original.entries.iter().enumerate() {
                let target = if committed {
                    entry.after.clone()
                } else {
                    entry.before.clone()
                };
                let current = current_hash(&self.resolve(&entry.path)?)?;
                if current != target {
                    if let Some(expected) = &target {
                        let actual =
                            current_hash(&original.recovery_material(self, index, committed)?)?;
                        if actual.as_ref() != Some(expected) {
                            return Err(original
                                .blocked(format!("{} 缺少可验证的事务恢复材料", entry.path)));
                        }
                    }
                }
                paths.push(PathState {
                    path: entry.path.clone(),
                    current,
                    target,
                });
            }
            (
                derived_uuid(&[b"journal-recovery", operation.as_bytes()]),
                Repair::BlockedJournal {
                    original,
                    committed,
                    paths,
                },
            )
        } else if !active.is_empty() || !special_operations(self)?.is_empty() {
            return Err(Error::new(
                "RECOVERY_REQUIRED",
                "现有恢复日志尚待验证，请保留现场",
            ));
        } else if let Some(id) = options.record_id {
            if options.asset_sha256.is_some() || options.source_file.is_some() {
                return Err(Error::new("INVALID_INPUT", "请选择一个正文历史恢复目标"));
            }
            let record = require_record(&db, id)?;
            let path = record
                .body_path
                .ok_or_else(|| Error::new("INVALID_INPUT", "对象没有已登记正文"))?;
            let current = current_hash(&self.resolve(&path)?)?;
            if current == record.body_hash {
                return Err(Error::new("NO_REPAIR_NEEDED", "当前正文完整"));
            }
            let mut source = None;
            let mut candidates = history_files(&db)?
                .into_iter()
                .filter(|file| file.record == Some(id))
                .collect::<Vec<_>>();
            candidates
                .sort_by_key(|file| file.hash != record.body_hash.as_deref().unwrap_or_default());
            for candidate in candidates {
                if current_hash(&self.resolve(&candidate.path)?)?.as_ref() == Some(&candidate.hash)
                {
                    source = Some(candidate);
                    break;
                }
            }
            let source = source
                .ok_or_else(|| Error::new("RECOVERY_MATERIAL_MISSING", "没有可验证的历史正文"))?;
            (
                Uuid::new_v4(),
                Repair::Body {
                    id,
                    revision: record.revision,
                    source: source.path,
                    target: PathState {
                        path,
                        current,
                        target: Some(source.hash),
                    },
                },
            )
        } else if let Some(sha256) = options.asset_sha256 {
            let asset = asset_by_hash(&db, &sha256)?
                .ok_or_else(|| Error::new("RECORD_NOT_FOUND", "找不到共享资产"))?;
            let source = options
                .source_file
                .ok_or_else(|| Error::new("INVALID_INPUT", "请选择补齐附件的实际文件"))?;
            let metadata = fs::symlink_metadata(&source)?;
            if crate::paths::is_reparse_point(&metadata) || !metadata.is_file() {
                return Err(Error::new("UNSAFE_PATH", "请选择普通恢复文件"));
            }
            let source = source.canonicalize()?;
            let size = asset.size_bytes as u64;
            if file_digest(&source)? != (sha256.clone(), size) {
                return Err(Error::new(
                    "ASSET_HASH_MISMATCH",
                    "恢复文件与共享资产登记散列或大小不一致",
                ));
            }
            let path = crate::assets::asset_path(&sha256)?;
            let current = current_hash(&self.resolve(&path)?)?;
            if current.as_ref() == Some(&sha256) && asset.availability == "available" {
                return Err(Error::new("NO_REPAIR_NEEDED", "当前附件资产完整"));
            }
            (
                Uuid::new_v4(),
                Repair::Asset {
                    sha256: sha256.clone(),
                    size_bytes: size,
                    revision: asset.revision,
                    source,
                    target: PathState {
                        path,
                        current,
                        target: Some(sha256),
                    },
                },
            )
        } else {
            return Err(Error::new(
                "INVALID_INPUT",
                "请选择缺失正文、附件资产或待处置日志",
            ));
        };
        let capture_sha256 = preserve(
            self,
            &db,
            manifest.workspace_id,
            recovery_id,
            &repair,
            &capture,
        )?;
        let mut plan = RepairPlan {
            recovery_id,
            workspace_id: manifest.workspace_id,
            workspace_revision: revision,
            capture,
            capture_sha256,
            backup,
            repair,
            fingerprint: String::new(),
        };
        plan.fingerprint = plan_fingerprint(&plan)?;
        Ok(plan)
    }

    pub fn apply_repair(&self, plan: RepairPlan, confirmed: bool) -> Result<Value> {
        if !confirmed {
            return Err(Error::new(
                "CONFIRMATION_REQUIRED",
                "请检查故障现场副本及影响范围并确认修复",
            ));
        }
        verify_plan(&plan)?;
        if self.inspect_info()?.workspace_id != plan.workspace_id {
            return Err(Error::new("WORKSPACE_MISMATCH", "修复计划属于另一工作区"));
        }
        let repair_result = match &plan.repair {
            Repair::BlockedJournal { original, committed, paths } => {
                let _lock=self.lock(true)?;
                let db=self.connect(true)?;
                self.verify(&db)?;
                verify_recovery_database(&db)?;
                if !audit_exists(&db,plan.recovery_id)? {
                    if database_revision(&db)? != plan.workspace_revision {
                        return Err(stale());
                    }
                    let on_disk=Journal::load(self,original.operation_id)?;
                    if journal_fingerprint(original)?!=journal_fingerprint(&on_disk)? || on_disk.committed(&db)?!=*committed {
                        return Err(stale());
                    }
                    let path = self.resolve(&format!("{SPECIAL}/{}.json", plan.recovery_id))?;
                    let already_authorized = path.is_file()
                        && serde_json::from_reader::<_,RepairPlan>(File::open(&path)?).ok()
                            .is_some_and(|previous| previous.fingerprint==plan.fingerprint);
                    if !already_authorized {
                        verify_initial(self,paths)?;
                        let temporary=self.resolve(&format!("{SPECIAL}/{}.writing",Uuid::new_v4()))?;
                        write_new(&temporary,&serde_json::to_vec(&plan)?)?;
                        durable_rename(&temporary,&path,true)?;
                        failure_point("recovery_prepared")?;
                    }
                    resume_special_recovery(self,&db)?;
                } else {
                    resume_special_recovery(self,&db)?;
                    verify_final(self,paths)?;
                }
                json!({"original_operation_id":original.operation_id,"committed":committed,"paths_recovered":paths.len()})
            }
            Repair::Body { id,revision,source,target } => {
                self.write_repair_transaction(plan.recovery_id,&json!({"repair":plan.fingerprint}),|db,files| {
                    if database_revision(db)? != plan.workspace_revision { return Err(stale()); }
                    verify_initial(self,std::slice::from_ref(target))?;
                    let mut editor=Editor::new(self,db,files,plan.recovery_id,"repair");
                    let mut record=editor.check_baseline(*id,*revision)?;
                    let history=history_files(db)?.into_iter().find(|file| file.record==Some(*id)&&file.path==*source)
                        .ok_or_else(|| Error::new("RECOVERY_MATERIAL_MISSING","原记录的历史正文无法找到"))?;
                    let input=self.resolve(source)?;
                    let hash=history.hash;
                    if record.body_path.as_deref()!=Some(&target.path) || target.target.as_ref()!=Some(&hash)
                        || current_hash(&input)?.as_ref()!=Some(&hash)
                    { return Err(stale()); }
                    let text=fs::read_to_string(&input).map_err(|error| Error::new("INVALID_UTF8",error.to_string()))?;
                    if digest(text.as_bytes())!=hash { return Err(stale()); }
                    editor.files.replace(target.path.clone(),target.current.clone(),hash.clone(),Bytes::Utf8(text))?;
                    record.body_hash=Some(hash);
                    if matches!(record.kind,Kind::Section|Kind::Resource) {
                        record.fields.insert("verification_status".into(),json!("unverified"));
                    }
                    let repaired=editor.save(record,true)?;
                    editor.touch_owner(&repaired)?;
                    let changes=editor.finish()?;
                    audit(db,&plan,None)?;
                    Ok((true,json!({"record_id":id,"changes":changes})))
                })?
            }
            Repair::Asset { sha256,size_bytes,revision,source,target } => {
                self.write_repair_transaction(plan.recovery_id,&json!({"repair":plan.fingerprint}),|db,files| {
                    if database_revision(db)?!=plan.workspace_revision { return Err(stale()); }
                    verify_initial(self,std::slice::from_ref(target))?;
                    let asset=asset_by_hash(db,sha256)?.ok_or_else(stale)?;
                    if asset.revision!=*revision || asset.relative_path!=target.path || asset.size_bytes as u64!=*size_bytes
                        || target.target.as_ref()!=Some(sha256) || file_digest(source)? != (sha256.clone(),*size_bytes)
                    { return Err(stale()); }
                    files.replace(target.path.clone(),target.current.clone(),sha256.clone(),Bytes::File(source.clone()))?;
                    db.execute("UPDATE asset_blobs SET availability='available', revision=revision+1 WHERE sha256=?1",[sha256])?;
                    db.execute("INSERT INTO asset_history (operation_id,sha256,before_state,after_state) VALUES (?1,?2,?3,'available')",
                        params![plan.recovery_id.to_string(),sha256,asset.availability])?;
                    audit(db,&plan,None)?;
                    Ok((true,json!({"sha256":sha256})))
                })?
            }
        };
        let diagnostic = self.verify_recovery()?;
        let backup = if diagnostic.healthy {
            match self.backup(&plan.backup) {
                Ok(result) => json!({"status":"complete","result":result}),
                Err(error) => json!({"status":"failed","error":error}),
            }
        } else {
            json!({"status":"waiting_for_diagnostics"})
        };
        Ok(
            json!({"recovery_id":plan.recovery_id,"repair":repair_result,"doctor":diagnostic,"backup":backup}),
        )
    }

    pub fn verify_recovery(&self) -> Result<crate::diagnostics::DoctorReport> {
        let _lock = self.lock(true)?;
        let db = self.connect(false)?;
        let manifest = self.verify(&db)?;
        let mut report = crate::diagnostics::scan(self, &db, manifest.workspace_id)?;
        if report.healthy && report.recovery_check_pending {
            fs::remove_file(self.resolve(FOLLOW_UP_CHECK)?)?;
            report.recovery_check_pending = false;
        }
        Ok(report)
    }

    pub(crate) fn recovery_check_pending(&self) -> Result<bool> {
        Ok(self.resolve(FOLLOW_UP_CHECK)?.try_exists()?)
    }
}

fn database_revision(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT revision FROM workspace_meta WHERE singleton=1",
        [],
        |row| row.get(0),
    )?)
}

pub(crate) fn verify_recovery_database(db: &Connection) -> Result<()> {
    let result: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    let foreign_key_errors: bool = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_foreign_key_check)",
        [],
        |row| row.get(0),
    )?;
    if result != "ok" || foreign_key_errors {
        return Err(Error::new("WORKSPACE_CORRUPT", "数据库提交状态无法验证"));
    }
    Ok(())
}

fn stale() -> Error {
    Error::new(
        "PLAN_STALE",
        "文件、工作区或恢复材料在预览后变化，请重新保全现场",
    )
}

fn plan_fingerprint(plan: &RepairPlan) -> Result<String> {
    let mut unsigned = plan.clone();
    unsigned.fingerprint.clear();
    Ok(digest(&serde_json::to_vec(&unsigned)?))
}

fn journal_fingerprint(journal: &Journal) -> Result<String> {
    Ok(digest(&serde_json::to_vec(journal)?))
}

fn verify_plan(plan: &RepairPlan) -> Result<()> {
    if plan_fingerprint(plan)? != plan.fingerprint
        || current_hash(&plan.capture)?.as_ref() != Some(&plan.capture_sha256)
    {
        return Err(stale());
    }
    let mut archive = zip::ZipArchive::new(File::open(&plan.capture)?).map_err(|_| stale())?;
    let header = archive.by_name("capture.json").map_err(|_| stale())?;
    let header: Value = serde_json::from_reader(header)?;
    if header["format"] != CAPTURE_FORMAT
        || header["workspace_id"] != json!(plan.workspace_id)
        || header["recovery_id"] != json!(plan.recovery_id)
        || header["repair"] != json!(plan.repair)
    {
        return Err(stale());
    }
    Ok(())
}

fn verify_initial(workspace: &Workspace, paths: &[PathState]) -> Result<()> {
    for state in paths {
        if current_hash(&workspace.resolve(&state.path)?)? != state.current {
            return Err(stale());
        }
    }
    Ok(())
}

fn verify_final(workspace: &Workspace, paths: &[PathState]) -> Result<()> {
    for state in paths {
        if current_hash(&workspace.resolve(&state.path)?)? != state.target {
            return Err(Error::new(
                "RECOVERY_REQUIRED",
                format!("{} 尚未恢复到确定状态", state.path),
            ));
        }
    }
    Ok(())
}

fn audit_exists(db: &Connection, id: Uuid) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM recovery_audit WHERE recovery_id=?1)",
        [id.to_string()],
        |row| row.get(0),
    )?)
}

fn audit(db: &Connection, plan: &RepairPlan, operation: Option<Uuid>) -> Result<()> {
    db.execute("INSERT OR IGNORE INTO recovery_audit (recovery_id,operation_id,capture_sha256,repaired_at,details) VALUES (?1,?2,?3,?4,?5)",
        params![plan.recovery_id.to_string(),operation.map(|id| id.to_string()),plan.capture_sha256,now(),serde_json::to_string(&plan.repair)?])?;
    Ok(())
}

pub(crate) fn special_operations(workspace: &Workspace) -> Result<Vec<Uuid>> {
    let mut operations = Vec::new();
    for entry in fs::read_dir(workspace.resolve(SPECIAL)?)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".json")) {
            operations.push(
                Uuid::parse_str(stem)
                    .map_err(|_| Error::new("RECOVERY_REQUIRED", "专用恢复日志名称无效"))?,
            );
        }
    }
    operations.sort_unstable();
    Ok(operations)
}

pub(crate) fn resume_special_recovery(workspace: &Workspace, db: &Connection) -> Result<()> {
    for id in special_operations(workspace)? {
        verify_recovery_database(db)?;
        let path = workspace.resolve(&format!("{SPECIAL}/{id}.json"))?;
        let plan: RepairPlan = serde_json::from_reader(File::open(&path)?)
            .map_err(|_| Error::new("RECOVERY_REQUIRED", "专用恢复日志无法解析"))?;
        verify_plan(&plan)
            .map_err(|_| Error::new("RECOVERY_REQUIRED", "专用恢复日志或现场副本不再有效"))?;
        if id != plan.recovery_id || database_revision(db)? != plan.workspace_revision {
            return Err(Error::new(
                "RECOVERY_REQUIRED",
                "专用恢复日志身份或数据库状态变化",
            ));
        }
        let Repair::BlockedJournal {
            original,
            committed,
            paths,
        } = &plan.repair
        else {
            return Err(Error::new(
                "RECOVERY_REQUIRED",
                "专用恢复日志不适用于该修复类型",
            ));
        };
        let logged = original.path(workspace)?.is_file();
        if logged {
            let read = Journal::load(workspace, original.operation_id)?;
            if journal_fingerprint(&read)? != journal_fingerprint(original)?
                || original.committed(db)? != *committed
                || original.entries.len() != paths.len()
            {
                return Err(original.blocked("原事务判定或日志发生变化"));
            }
            for state in paths {
                let actual = current_hash(&workspace.resolve(&state.path)?)?;
                if actual != state.current && actual != state.target {
                    return Err(original.blocked(format!("{} 出现了尚未保全的新版本", state.path)));
                }
            }
            for (index, state) in paths.iter().enumerate() {
                let entry = &original.entries[index];
                let expected = if *committed {
                    &entry.after
                } else {
                    &entry.before
                };
                if state.path != entry.path || &state.target != expected {
                    return Err(original.blocked("专用恢复目标与原事务的决定不同"));
                }
                original.apply_file(workspace, index, *committed, Some(&state.current))?;
                if index == 0 {
                    failure_point("recovery_first_file")?;
                }
            }
            verify_final(workspace, paths)?;
            verify_recovered_workspace(workspace, db, &plan, original.operation_id, paths)?;
            audit(db, &plan, Some(original.operation_id))?;
            failure_point("recovery_audit_saved")?;
            original.finish(workspace)?;
            failure_point("recovery_original_removed")?;
        } else {
            if !audit_exists(db, id)? || original.committed(db)? != *committed {
                return Err(original.blocked("原日志和已保存的处置记录不完整"));
            }
            verify_final(workspace, paths)?;
            verify_recovered_workspace(workspace, db, &plan, original.operation_id, paths)?;
            original.finish(workspace)?;
        }
        verify_final(workspace, paths)?;
        fs::remove_file(path)?;
    }
    Ok(())
}

fn verify_recovered_workspace(
    workspace: &Workspace,
    db: &Connection,
    plan: &RepairPlan,
    original: Uuid,
    paths: &[PathState],
) -> Result<()> {
    let report = crate::diagnostics::scan(workspace, db, plan.workspace_id)?;
    let original_id = json!(original);
    let recovery_id = json!(plan.recovery_id);
    let still_open: Vec<_> = report
        .issues
        .into_iter()
        .filter(|issue| {
            issue.code != "RECOVERY_REQUIRED"
                || (issue.details.get("operation_id") != Some(&original_id)
                    && issue.details.get("recovery_id") != Some(&recovery_id))
        })
        .collect();
    // A separate file fault can be repaired only after the original transaction is resolved.
    if still_open.iter().any(|issue| {
        !matches!(
            issue.code.as_str(),
            "BODY_MISSING" | "BODY_HASH_MISMATCH" | "ASSET_FAULT"
        ) || issue
            .path
            .as_ref()
            .is_none_or(|path| paths.iter().any(|state| &state.path == path))
    }) {
        return Err(Error::new(
            "RECOVERY_REQUIRED",
            "工作区尚未通过完整性检查，恢复日志仍有效",
        )
        .with_details(json!({"recovery_id":plan.recovery_id,"issues":still_open})));
    }
    if !still_open.is_empty() {
        let marker = workspace.resolve(FOLLOW_UP_CHECK)?;
        if !marker.try_exists()? {
            let temporary = workspace.resolve(&format!("{SPECIAL}/{}.writing", Uuid::new_v4()))?;
            write_new(&temporary, b"doctor\n")?;
            durable_rename(&temporary, &marker, false)?;
        }
    }
    Ok(())
}

pub(crate) fn check_after_recovery(workspace: &Workspace, db: &Connection, id: Uuid) -> Result<()> {
    if workspace.recovery_check_pending()? {
        let report = crate::diagnostics::scan(workspace, db, id)?;
        if !report.healthy {
            return Err(
                Error::new("RECOVERY_REQUIRED", "请先修复完整性检查发现的独立故障")
                    .with_details(json!({"issues": report.issues})),
            );
        }
        fs::remove_file(workspace.resolve(FOLLOW_UP_CHECK)?)?;
    }
    Ok(())
}

fn preserve(
    workspace: &Workspace,
    db: &Connection,
    workspace_id: Uuid,
    recovery_id: Uuid,
    repair: &Repair,
    output: &Path,
) -> Result<String> {
    let parent = output
        .parent()
        .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "找不到现场副本目录"))?;
    let stage = tempfile::Builder::new()
        .prefix(".researchatlas-capture-")
        .tempdir_in(parent)?;
    let snapshot = stage.path().join("snapshot.sqlite");
    database_snapshot(db, &snapshot)?;
    let (hash, size) = file_digest(&snapshot)?;
    let mut entries = BTreeMap::from([(
        DB_PATH.to_owned(),
        BundleEntry::file(DB_PATH, snapshot, hash, size)?,
    )]);
    let mut paths: BTreeSet<String> = ["workspace.json", "AGENTS.md"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    if observed_file(workspace, "AGENTS.local.md")?.is_some() {
        paths.insert("AGENTS.local.md".to_owned());
    }
    let mut expected = BTreeMap::new();
    for folder in [".workspace/journal", ".workspace/staging", "history"] {
        for file in directory_files(&workspace.resolve(folder)?)? {
            paths.insert(format!("{folder}/{file}"));
        }
    }
    for file in history_files(db)? {
        expected.insert(file.path.clone(), file.hash);
        paths.insert(file.path);
    }
    let touched = match repair {
        Repair::BlockedJournal { paths, .. } => paths.as_slice(),
        Repair::Body { target, .. } | Repair::Asset { target, .. } => std::slice::from_ref(target),
    };
    let touched_by_path: BTreeMap<_, _> = touched
        .iter()
        .map(|item| (item.path.as_str(), item))
        .collect();
    for item in touched {
        paths.insert(item.path.clone());
        if let Some(target) = &item.target {
            expected.insert(item.path.clone(), target.clone());
        }
    }
    let mut manifest = Vec::new();
    for relative in paths {
        let state = observed_file(workspace, &relative)?;
        if let Some(path) = touched_by_path.get(relative.as_str()) {
            if state.as_ref().map(|(hash, _)| hash) != path.current.as_ref() {
                return Err(stale());
            }
        }
        let observed = match &state {
            Some((hash, size)) => {
                entries.insert(
                    relative.clone(),
                    BundleEntry::file(
                        &relative,
                        workspace.resolve(&relative)?,
                        hash.clone(),
                        *size,
                    )?,
                );
                json!({"state":"copied","sha256":hash,"size_bytes":size})
            }
            None => json!({"state":"missing"}),
        };
        manifest.push(
            json!({"path":relative,"expected_sha256":expected.get(&relative),"observed":observed}),
        );
    }
    let header = json!({"format":CAPTURE_FORMAT,"version":1,"workspace_id":workspace_id,"recovery_id":recovery_id,
        "repair":repair,"files":entries.values().map(BundleEntry::declaration).collect::<Vec<_>>(),"observations":manifest});
    let header = BundleEntry::bytes("capture.json", serde_json::to_vec_pretty(&header)?);
    let entries = std::iter::once(header)
        .chain(entries.into_values())
        .collect::<Vec<_>>();
    let (_, bytes) = preflight(&entries, &backup_limits())?;
    write_bundle(&entries, output, false, bytes)?;
    Ok(file_digest(output)?.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Record, RecordQuery};

    fn sample(workspace: &Workspace) -> Record {
        let id = Uuid::new_v4();
        let section = Uuid::new_v4();
        workspace.apply_batch(Uuid::new_v4(),json!({"operations":[
            {"action":"create","id":id,"kind":"category","fields":{"role":"direction","title":"恢复测试"}},
            {"action":"create","id":section,"kind":"section","fields":{"owner_id":id,"owner_type":"category","key":"overview","title":"概述"},"body":""}
        ]})).unwrap();
        workspace.record(section).unwrap()
    }

    fn change(item: &Record, text: &str) -> Value {
        json!({"operations":[{"action":"update","id":item.id,"expect_revision":item.revision,"expect_body_hash":item.body_hash,"body":text}]})
    }

    #[test]
    fn exhausted_storage_preserves_the_original_body_and_the_previous_durable_draft() {
        let temporary = tempfile::tempdir().unwrap();
        let workspace = Workspace::create(temporary.path().join("空间耗尽"), "存储验收").unwrap();
        let item = sample(&workspace);
        workspace
            .apply_batch(Uuid::new_v4(), change(&item, "工作区原正文"))
            .unwrap();
        let item = workspace.record(item.id).unwrap();
        let draft = crate::Draft {
            id: item.id,
            body: "先前已落盘的草稿".into(),
            base_revision: item.revision,
            base_hash: item.body_hash.clone(),
            saved_at: String::new(),
        };
        let previous = workspace.save_draft(draft.clone()).unwrap();
        let mut current = draft;
        current.body = "编辑中的新内容\n第二行与完整基线".into();
        let baseline = workspace.info().unwrap();
        let operation = Uuid::new_v4();
        crate::journal::inject_failure("staged_body_storage_full");
        assert_eq!(
            workspace
                .apply_batch(operation, change(&item, &current.body))
                .unwrap_err()
                .code,
            "STORAGE_FULL"
        );
        crate::journal::inject_failure("draft_storage_full");
        assert_eq!(
            workspace.save_draft(current.clone()).unwrap_err().code,
            "STORAGE_FULL"
        );
        assert_eq!(workspace.info().unwrap(), baseline);
        assert_eq!(workspace.record(item.id).unwrap(), item);
        assert!(workspace.operation_status(operation).unwrap().is_none());
        assert!(active_operations(&workspace).unwrap().is_empty());
        let reopened = Workspace::open(workspace.root()).unwrap();
        assert_eq!(reopened.draft(item.id).unwrap(), Some(previous));
        assert_eq!(
            reopened.markdown(item.id).unwrap().body.as_deref(),
            Some("工作区原正文")
        );
        reopened
            .apply_batch(operation, change(&item, &current.body))
            .unwrap();
        assert_eq!(
            reopened.markdown(item.id).unwrap().body.as_deref(),
            Some(current.body.as_str())
        );
        assert!(reopened.doctor().unwrap().healthy);
    }

    #[test]
    fn interrupted_normal_writes_restore_the_original_or_committed_file() {
        for (phase, committed) in [
            ("journal_prepared", false),
            ("journal_first_file", false),
            ("before_database_commit", false),
            ("after_database_commit", true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let location = root.path().join("科研");
            let ws = Workspace::create(&location, "恢复").unwrap();
            let item = sample(&ws);
            let op = Uuid::new_v4();
            crate::journal::inject_failure(phase);
            assert_eq!(
                ws.apply_batch(op, change(&item, "需要恢复的正文"))
                    .unwrap_err()
                    .code,
                "INJECTED_FAILURE"
            );
            assert!(!ws.doctor().unwrap().healthy);
            drop(ws);
            let ws = Workspace::open(&location).unwrap();
            assert_eq!(ws.operation_status(op).unwrap().is_some(), committed);
            assert_eq!(
                ws.markdown(item.id).unwrap().body.as_deref(),
                Some(if committed {
                    "需要恢复的正文"
                } else {
                    ""
                })
            );
            assert!(ws.doctor().unwrap().healthy);
        }
    }

    #[test]
    fn blocked_unknown_versions_are_preserved_and_recovery_resumes_for_both_commit_states() {
        for (phase, committed) in [
            ("journal_first_file", false),
            ("after_database_commit", true),
        ] {
            for recovery_phase in [
                "recovery_prepared",
                "recovery_first_file",
                "recovery_audit_saved",
                "recovery_original_removed",
            ] {
                let temp = tempfile::tempdir().unwrap();
                let location = temp.path().join("含外部修改");
                let ws = Workspace::create(&location, "恢复").unwrap();
                let item = sample(&ws);
                let op = Uuid::new_v4();
                crate::journal::inject_failure(phase);
                assert_eq!(
                    ws.apply_batch(op, change(&item, "已提交候选"))
                        .unwrap_err()
                        .code,
                    "INJECTED_FAILURE"
                );
                let path = item.body_path.as_deref().unwrap();
                fs::write(location.join(path), "外部编辑器的独有版本").unwrap();
                assert_eq!(
                    Workspace::open(&location).unwrap_err().code,
                    "RECOVERY_REQUIRED"
                );
                let capture = temp.path().join("故障现场.zip");
                let copy = temp.path().join("恢复后完整备份.zip");
                let plan = ws
                    .preview_repair(RepairOptions {
                        capture: capture.clone(),
                        backup: Some(copy),
                        record_id: None,
                        asset_sha256: None,
                        source_file: None,
                    })
                    .unwrap();
                assert_eq!(
                    ws.apply_repair(plan.clone(), false).unwrap_err().code,
                    "CONFIRMATION_REQUIRED"
                );
                crate::journal::inject_failure(recovery_phase);
                assert_eq!(
                    ws.apply_repair(plan, true).unwrap_err().code,
                    "INJECTED_FAILURE"
                );
                let mut capture = zip::ZipArchive::new(File::open(capture).unwrap()).unwrap();
                let captured: String =
                    std::io::read_to_string(capture.by_name(path).unwrap()).unwrap();
                assert_eq!(captured, "外部编辑器的独有版本");
                drop(ws);
                let ws = Workspace::open(&location).unwrap();
                assert_eq!(ws.operation_status(op).unwrap().is_some(), committed);
                assert_eq!(
                    ws.markdown(item.id).unwrap().body.as_deref(),
                    Some(if committed { "已提交候选" } else { "" })
                );
                assert!(ws.doctor().unwrap().healthy);
                assert!(special_operations(&ws).unwrap().is_empty());
            }
        }
    }

    #[test]
    fn a_recovery_plan_cannot_overwrite_changes_since_capture_or_create_missing_material() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("现场核验");
        let ws = Workspace::create(&root, "恢复边界").unwrap();
        let item = sample(&ws);
        let original = Uuid::new_v4();
        crate::journal::inject_failure("after_database_commit");
        assert_eq!(
            ws.apply_batch(original, change(&item, "数据库已提交的正文"))
                .unwrap_err()
                .code,
            "INJECTED_FAILURE"
        );
        let path = root.join(item.body_path.as_deref().unwrap());
        fs::write(&path, "第一次外部编辑").unwrap();
        let baseline = ws.inspect_info().unwrap();
        assert_eq!(
            ws.apply_batch(Uuid::new_v4(), change(&item, "普通写入"))
                .unwrap_err()
                .code,
            "RECOVERY_REQUIRED"
        );
        let config = |capture: PathBuf| RepairOptions {
            capture,
            backup: None,
            record_id: None,
            asset_sha256: None,
            source_file: None,
        };
        assert!(
            ws.preview_repair(config(temp.path().join("不存在").join("现场.zip")))
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "第一次外部编辑");
        let capture = temp.path().join("已验证现场.zip");
        let plan = ws.preview_repair(config(capture.clone())).unwrap();
        fs::write(&path, "第二次外部编辑").unwrap();
        assert_eq!(ws.apply_repair(plan, true).unwrap_err().code, "PLAN_STALE");
        assert_eq!(fs::read_to_string(&path).unwrap(), "第二次外部编辑");
        assert!(capture.exists());
        assert_eq!(ws.inspect_info().unwrap(), baseline);
        let active = Journal::load(&ws, original).unwrap();
        let index = active
            .entries
            .iter()
            .position(|entry| Some(entry.path.as_str()) == item.body_path.as_deref())
            .unwrap();
        fs::remove_file(active.recovery_material(&ws, index, true).unwrap()).unwrap();
        assert_eq!(
            ws.preview_repair(config(temp.path().join("应拒绝的现场.zip")))
                .unwrap_err()
                .code,
            "RECOVERY_REQUIRED"
        );
        assert!(capture.exists());
        assert_eq!(fs::read_to_string(path).unwrap(), "第二次外部编辑");
        assert_eq!(ws.inspect_info().unwrap(), baseline);
    }

    #[test]
    fn blocked_recovery_keeps_its_capture_until_the_database_and_managed_files_are_consistent() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("数据库状态未知");
        let ws = Workspace::create(&root, "数据库恢复校验").unwrap();
        let item = sample(&ws);
        let other_id = Uuid::new_v4();
        ws.apply_batch(Uuid::new_v4(), json!({"operations":[
            {"action":"create","kind":"section","id":other_id,
             "fields":{"owner_id":item.scope_id,"owner_type":"category","key":"other","title":"另一板块"}}
        ]})).unwrap();
        let other = ws.record(other_id).unwrap();
        ws.apply_batch(Uuid::new_v4(), change(&other, "可供修复的历史正文"))
            .unwrap();
        let other = ws.record(other.id).unwrap();
        ws.apply_batch(Uuid::new_v4(), change(&other, "独立故障的现有正文"))
            .unwrap();
        let other = ws.record(other.id).unwrap();
        let operation = Uuid::new_v4();
        crate::journal::inject_failure("after_database_commit");
        assert_eq!(
            ws.apply_batch(operation, change(&item, "已提交正文"))
                .unwrap_err()
                .code,
            "INJECTED_FAILURE"
        );
        let body = root.join(item.body_path.as_deref().unwrap());
        fs::write(&body, "需保全的外部修改").unwrap();
        let capture = temp.path().join("数据库异常现场.zip");
        let backup = temp.path().join("全部校验后才能备份.zip");
        let plan = ws
            .preview_repair(RepairOptions {
                capture: capture.clone(),
                backup: Some(backup.clone()),
                record_id: None,
                asset_sha256: None,
                source_file: None,
            })
            .unwrap();
        {
            let db = ws.connect(true).unwrap();
            db.pragma_update(None, "ignore_check_constraints", true)
                .unwrap();
            db.execute(
                "UPDATE records SET revision=0 WHERE id=?1",
                [other.id.to_string()],
            )
            .unwrap();
        }
        assert_eq!(
            ws.apply_repair(plan.clone(), true).unwrap_err().code,
            "WORKSPACE_CORRUPT"
        );
        assert_eq!(fs::read_to_string(&body).unwrap(), "需保全的外部修改");
        assert!(capture.is_file());
        assert!(!backup.exists());
        {
            let db = ws.connect(true).unwrap();
            db.execute(
                "UPDATE records SET revision=?2 WHERE id=?1",
                params![other.id.to_string(), other.revision],
            )
            .unwrap();
        }
        let other_path = root.join(other.body_path.unwrap());
        fs::remove_file(&other_path).unwrap();
        let result = ws.apply_repair(plan, true).unwrap();
        assert_eq!(result["backup"]["status"], "waiting_for_diagnostics");
        assert_eq!(result["doctor"]["recovery_check_pending"], true);
        assert_eq!(fs::read_to_string(&body).unwrap(), "已提交正文");
        assert!(active_operations(&ws).unwrap().is_empty());
        assert!(special_operations(&ws).unwrap().is_empty());
        assert!(ws.resolve(FOLLOW_UP_CHECK).unwrap().is_file());
        let reopened = Workspace::open(&root).unwrap();
        assert!(reopened.info().unwrap().recovery_check_pending);
        let failed_check = reopened.verify_recovery().unwrap();
        assert!(!failed_check.healthy && failed_check.recovery_check_pending);
        let item = reopened.record(item.id).unwrap();
        assert_eq!(
            reopened
                .apply_batch(Uuid::new_v4(), change(&item, "普通写入仍需等待"))
                .unwrap_err()
                .code,
            "RECOVERY_REQUIRED"
        );
        assert!(!backup.exists());
        assert!(capture.is_file());
        let independent = reopened
            .preview_repair(RepairOptions {
                capture: temp.path().join("独立故障现场.zip"),
                backup: Some(backup.clone()),
                record_id: Some(other.id),
                asset_sha256: None,
                source_file: None,
            })
            .unwrap();
        let result = reopened.apply_repair(independent, true).unwrap();
        assert_eq!(result["backup"]["status"], "complete");
        assert_eq!(result["doctor"]["recovery_check_pending"], false);
        assert!(!reopened.info().unwrap().recovery_check_pending);
        assert_eq!(
            fs::read_to_string(other_path).unwrap(),
            "可供修复的历史正文"
        );
        reopened
            .apply_batch(Uuid::new_v4(), change(&item, "校验通过后重新开放写入"))
            .unwrap();
        assert!(!ws.resolve(FOLLOW_UP_CHECK).unwrap().exists());
        write_new(&ws.resolve(FOLLOW_UP_CHECK).unwrap(), b"doctor\n").unwrap();
        assert!(reopened.doctor().unwrap().recovery_check_pending);
        let released = reopened.verify_recovery().unwrap();
        assert!(released.healthy && !released.recovery_check_pending);
        assert!(!reopened.info().unwrap().recovery_check_pending);
        assert!(Workspace::open(&root).unwrap().doctor().unwrap().healthy);
    }

    #[test]
    fn an_interrupted_import_reopens_with_a_complete_old_or_new_snapshot() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/v0.1.4/examples/方向快照往返示例");
        for (phase, committed) in [
            ("journal_prepared", false),
            ("journal_first_file", false),
            ("before_database_commit", false),
            ("after_database_commit", true),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("交换故障");
            let ws = Workspace::create(&root, "导入故障验收").unwrap();
            let request: crate::ImportRequest = serde_json::from_value(json!({"path":fixture,
                "adopt_content_template":true,"adopt_current_evaluation":true}))
            .unwrap();
            let plan = ws.preview_import(request.clone()).unwrap()["plan"]
                .as_str()
                .unwrap()
                .to_owned();
            let operation = Uuid::new_v4();
            crate::journal::inject_failure(phase);
            assert_eq!(
                ws.apply_import(operation, request.clone(), plan.clone())
                    .unwrap_err()
                    .code,
                "INJECTED_FAILURE"
            );
            let reopened = Workspace::open(&root).unwrap();
            assert!(reopened.doctor().unwrap().healthy);
            assert_eq!(
                reopened.info().unwrap().category_count,
                i64::from(committed)
            );
            assert_eq!(
                reopened.info().unwrap().reference_count,
                i64::from(committed)
            );
            let receipt = reopened.operation_status(operation).unwrap();
            if let Some(receipt) = receipt {
                assert!(committed);
                assert_eq!(
                    reopened.apply_import(operation, request, plan).unwrap(),
                    receipt
                );
                assert_eq!(
                    reopened
                        .list_records(RecordQuery {
                            kind: Some(Kind::ReferenceEvidence),
                            ..Default::default()
                        })
                        .unwrap()
                        .items
                        .len(),
                    2
                );
            } else {
                assert!(!committed);
                assert!(
                    reopened
                        .list_records(RecordQuery {
                            kind: Some(Kind::Attachment),
                            ..Default::default()
                        })
                        .unwrap()
                        .items
                        .is_empty()
                );
            }
        }
    }
}

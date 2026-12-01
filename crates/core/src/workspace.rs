use crate::paths::path_below;
use crate::templates::{Template, insert_builtin_templates, list_templates};
use crate::{Error, Result};
use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const FORMAT: &str = "research-topic-workspace";
const SCHEMA_VERSION: u32 = 1;
pub(crate) const DB_PATH: &str = "data/workspace.sqlite";
const SETTINGS_TABLE_SQL: &str = include_str!("workspace-settings.sql");
const REQUIRED_TABLES: &[&str] = &[
    "workspace_meta",
    "workspace_settings",
    "records",
    "template_versions",
    "committed_operations",
    "change_entries",
    "asset_blobs",
    "asset_history",
    "imported_packages",
    "import_mappings",
    "research_tasks",
    "research_task_returns",
    "recovery_audit",
];
const LOCK_PATH: &str = ".workspace/locks/write.lock";
const DIRECTORIES: &[&str] = &[
    ".workspace",
    "data",
    "content",
    "assets",
    "assets/sha256",
    "prompts",
    "history",
    "specifications",
    "imports",
    "exports",
    ".workspace/locks",
    ".workspace/journal",
    ".workspace/journal/recovery",
    ".workspace/staging",
    ".workspace/drafts",
    ".workspace/cache",
];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Manifest {
    pub(crate) format: String,
    pub(crate) workspace_id: Uuid,
    pub(crate) schema_version: u32,
    pub(crate) name: String,
    pub(crate) created_at: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct WorkspaceInfo {
    pub workspace_id: Uuid,
    pub name: String,
    pub schema_version: u32,
    pub created_at: String,
    pub workspace_revision: i64,
    pub category_count: i64,
    pub topic_count: i64,
    pub reference_count: i64,
    pub indexes_available: bool,
    #[serde(default)]
    pub recovery_check_pending: bool,
}

#[derive(Debug, Serialize)]
pub struct WorkspaceRecoveryInfo {
    pub workspace_id: Uuid,
    pub name: String,
    pub schema_version: u32,
    pub workspace_revision: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    pub fn create(path: impl AsRef<Path>, name: &str) -> Result<Self> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::new("INVALID_INPUT", "请填写工作区名称"));
        }
        let path = path.as_ref();
        if !path.exists() {
            fs::create_dir(path)?;
        }
        let root = path.canonicalize()?;
        if fs::read_dir(&root)?.next().transpose()?.is_some() {
            return Err(Error::new(
                "WORKSPACE_NOT_EMPTY",
                "请选择空文件夹或新建文件夹",
            ));
        }
        let workspace = Self { root };
        workspace.ensure_layout()?;
        let _lock = workspace.lock(true)?;
        write_new(&workspace.resolve(DB_PATH)?, b"")?;
        let mut connection = workspace.connect(true)?;
        let tx = connection.transaction()?;
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.execute_batch(SETTINGS_TABLE_SQL)?;
        tx.execute_batch(crate::records::REFERENCE_IDENTIFIERS_SQL)?;
        let manifest = Manifest {
            format: FORMAT.into(),
            workspace_id: Uuid::new_v4(),
            schema_version: SCHEMA_VERSION,
            name: name.into(),
            created_at: now(),
        };
        tx.execute(
            "INSERT INTO workspace_meta (singleton, workspace_id, schema_version, name, created_at)
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                manifest.workspace_id.to_string(),
                SCHEMA_VERSION,
                name,
                manifest.created_at
            ],
        )?;
        insert_builtin_templates(&tx)?;
        crate::prompts::insert_builtin_prompts(&workspace, &tx, &manifest.created_at)?;
        tx.commit()?;
        write_new(
            &workspace.resolve("AGENTS.md")?,
            include_bytes!("workspace-guide.md"),
        )?;
        crate::specifications::initialize(&workspace)?;
        write_new(
            &workspace.resolve("workspace.json")?,
            &serde_json::to_vec_pretty(&manifest)?,
        )?;
        Ok(workspace)
    }

    pub fn create_sample(target: &Path, name: &str) -> Result<Self> {
        let parent = target
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .canonicalize()?;
        let directory = target
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| crate::paths::valid_component(name))
            .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "请选择合法的示例工作区目录名"))?;
        let target = parent.join(directory);
        for ancestor in parent.ancestors() {
            if ancestor.join("workspace.json").is_file() && ancestor.join(DB_PATH).is_file() {
                return Err(Error::new(
                    "INVALID_OUTPUT_PATH",
                    "请选择现有工作区外的示例保存位置",
                ));
            }
        }
        require_new_sample_destination(&target)?;

        let stage = tempfile::Builder::new()
            .prefix(".researchatlas-sample-")
            .tempdir_in(&parent)?;
        let workspace = Self::create(stage.path().join("workspace"), name)?;
        let request = crate::ImportRequest {
            path: workspace.resolve("specifications/examples/方向快照往返示例")?,
            adopt_content_template: true,
            adopt_current_evaluation: true,
            ..Default::default()
        };
        let preview = workspace.preview_import(request.clone())?;
        let plan = preview["plan"]
            .as_str()
            .ok_or_else(|| Error::new("IMPORT_PLAN_REQUIRED", "无法生成示例导入计划"))?;
        workspace.apply_import(Uuid::new_v4(), request, plan.to_owned())?;
        let direction = workspace
            .tree(crate::TreeQuery::default())?
            .into_iter()
            .find(|entry| entry.record.role() == "direction")
            .ok_or_else(|| Error::new("SAMPLE_WORKSPACE_INVALID", "示例包缺少选题方向"))?;
        workspace.apply_batch(
            Uuid::new_v4(),
            json!({"operations":[{
                "action":"create", "kind":"topic", "fields":{
                    "direction_id":direction.record.id,
                    "title":"合成选题示例", "summary":"试用调研板块、资料关联与评估流程。"
                }
            }]}),
        )?;

        require_new_sample_destination(&target)?;
        #[cfg(windows)]
        crate::paths::durable_rename(workspace.root(), &target, false)?;
        #[cfg(not(windows))]
        fs::rename(workspace.root(), &target)?;
        Self::open(target)
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let workspace = Self {
            root: path.as_ref().canonicalize()?,
        };
        workspace.read(|_, _| Ok(()))?;
        Ok(workspace)
    }

    pub fn inspect(path: impl AsRef<Path>) -> Result<Self> {
        Self::inspect_with_identity(path).map(|(workspace, _)| workspace)
    }

    pub fn inspect_with_identity(path: impl AsRef<Path>) -> Result<(Self, Uuid)> {
        let workspace = Self {
            root: path.as_ref().canonicalize()?,
        };
        let workspace_id = {
            let _lock = workspace.lock(false)?;
            let connection = workspace.connect(false)?;
            let (manifest, _) = workspace.diagnostic_manifest(&connection)?;
            manifest.workspace_id
        };
        Ok((workspace, workspace_id))
    }

    pub(crate) fn restored_layout(path: &Path) -> Result<Self> {
        let workspace = Self {
            root: path.canonicalize()?,
        };
        workspace.ensure_layout()?;
        Ok(workspace)
    }

    fn ensure_layout(&self) -> Result<()> {
        for &directory in DIRECTORIES {
            let path = self.resolve(directory)?;
            match fs::create_dir(&path) {
                Ok(()) => {}
                Err(error)
                    if error.kind() == std::io::ErrorKind::AlreadyExists && path.is_dir() => {}
                Err(error) => return Err(error.into()),
            }
        }
        let lock = self.resolve(LOCK_PATH)?;
        if !lock.exists() {
            write_new(&lock, b"")?;
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn info(&self) -> Result<WorkspaceInfo> {
        self.read(|db, manifest| read_info(self, db, manifest))
    }

    pub fn inspect_info(&self) -> Result<WorkspaceInfo> {
        let _lock = self.lock(false)?;
        let connection = self.connect(false)?;
        let manifest = self.verify(&connection)?;
        read_info(self, &connection, &manifest)
    }

    pub fn inspect_identity(&self) -> Result<(Uuid, i64)> {
        let _lock = self.lock(false)?;
        let db = self.connect(false)?;
        let manifest = self.verify(&db)?;
        let revision = db.query_row(
            "SELECT revision FROM workspace_meta WHERE singleton=1",
            [],
            |row| row.get(0),
        )?;
        Ok((manifest.workspace_id, revision))
    }

    pub fn inspect_recovery_info(&self) -> Result<WorkspaceRecoveryInfo> {
        let _lock = self.lock(false)?;
        let db = self.connect(false)?;
        let (manifest, workspace_revision) = self.diagnostic_manifest(&db)?;
        Ok(WorkspaceRecoveryInfo {
            workspace_id: manifest.workspace_id,
            name: manifest.name,
            schema_version: manifest.schema_version,
            workspace_revision,
        })
    }

    pub fn repair_schema(&self, confirmed: bool) -> Result<Value> {
        if !confirmed {
            return Err(Error::new(
                "CONFIRMATION_REQUIRED",
                "请确认备份数据库并补齐缺失的设置表",
            ));
        }
        let _lock = self.lock(true)?;
        let mut db = self.connect(true)?;
        let identity = self.diagnostic_manifest(&db)?;
        let missing = missing_workspace_tables(&db)?;
        if missing.is_empty() {
            require_workspace_tables(&db)?;
            return Ok(
                json!({"repaired":false,"database_backup":null,"database_backup_sha256":null}),
            );
        }
        if missing != ["workspace_settings"] {
            return Err(incomplete_schema(&missing));
        }
        let pending_recovery = !crate::journal::active_operations(self)?.is_empty()
            || !crate::repair::special_operations(self)?.is_empty();
        check_settings_repair(&db, pending_recovery)?;

        let snapshot = tempfile::Builder::new()
            .prefix("workspace-before-schema-repair-")
            .suffix(".sqlite")
            .tempfile_in(self.resolve(".workspace")?)?;
        crate::backup::database_snapshot(&db, snapshot.path())?;
        snapshot.as_file().sync_all()?;
        {
            let copy =
                Connection::open_with_flags(snapshot.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            copy.pragma_update(None, "trusted_schema", false)?;
            crate::repair::verify_recovery_database(&copy)?;
            if self.diagnostic_manifest(&copy)? != identity
                || missing_workspace_tables(&copy)? != missing
            {
                return Err(Error::new(
                    "BACKUP_MISMATCH",
                    "修复前数据库副本的身份、修订或缺表状态与原库不一致",
                ));
            }
        }
        let (backup_sha256, _) = crate::journal::file_digest(snapshot.path())?;
        let (_, backup_path) = snapshot.keep().map_err(|error| error.error)?;

        let tx = db.transaction()?;
        tx.execute_batch(SETTINGS_TABLE_SQL)?;
        require_workspace_tables(&tx)?;
        tx.commit()?;
        Ok(
            json!({"repaired":true,"database_backup":backup_path,"database_backup_sha256":backup_sha256}),
        )
    }

    pub fn templates(&self) -> Result<Vec<Template>> {
        self.read(|connection, _| list_templates(connection))
    }

    pub(crate) fn resolve(&self, relative: &str) -> Result<PathBuf> {
        path_below(&self.root, relative)
    }

    pub(crate) fn connect(&self, write: bool) -> Result<Connection> {
        let flags = if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        let connection = Connection::open_with_flags(self.resolve(DB_PATH)?, flags)?;
        connection.busy_timeout(Duration::from_secs(3))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        connection.pragma_update(None, "trusted_schema", false)?;
        if write {
            connection.pragma_update(None, "synchronous", "FULL")?;
        }
        Ok(connection)
    }

    pub(crate) fn lock(&self, write: bool) -> Result<File> {
        let path = self.resolve(LOCK_PATH)?;
        let lock = OpenOptions::new().read(true).write(write).open(path)?;
        let locked = if write {
            lock.try_lock()
        } else {
            lock.try_lock_shared()
        };
        match locked {
            Ok(()) => Ok(lock),
            Err(TryLockError::WouldBlock) => Err(Error::new(
                "WORKSPACE_LOCKED",
                "工作区正在执行另一个操作，请稍后重试",
            )),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    pub(crate) fn verify(&self, connection: &Connection) -> Result<Manifest> {
        let (manifest, revision) = self.diagnostic_manifest(connection)?;
        if revision.is_none() {
            return Err(incomplete_schema(&missing_workspace_tables(connection)?));
        }
        Ok(manifest)
    }

    pub(crate) fn diagnostic_manifest(
        &self,
        connection: &Connection,
    ) -> Result<(Manifest, Option<i64>)> {
        let manifest_path = self.resolve("workspace.json")?;
        inspect_manifest(connection, manifest_path)
    }

    pub(crate) fn read<T>(
        &self,
        read: impl FnOnce(&Connection, &Manifest) -> Result<T>,
    ) -> Result<T> {
        let lock = self.lock(false)?;
        if crate::journal::active_operations(self)?.is_empty()
            && crate::repair::special_operations(self)?.is_empty()
        {
            let connection = self.connect(false)?;
            let manifest = self.verify(&connection)?;
            require_workspace_tables(&connection)?;
            return read(&connection, &manifest);
        }
        drop(lock);
        let _lock = self.lock(true)?;
        let connection = self.connect(true)?;
        let manifest = self.verify(&connection)?;
        require_workspace_tables(&connection)?;
        self.recover_locked(&connection)?;
        read(&connection, &manifest)
    }
}

pub(crate) fn missing_workspace_tables(db: &Connection) -> Result<Vec<&'static str>> {
    let mut query =
        db.prepare("SELECT name FROM pragma_table_list WHERE schema='main' AND type='table'")?;
    let tables = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    Ok(REQUIRED_TABLES
        .iter()
        .copied()
        .filter(|table| !tables.contains(*table))
        .collect())
}

pub(crate) fn require_workspace_tables(db: &Connection) -> Result<()> {
    match workspace_schema_issue(db)? {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

pub(crate) fn workspace_schema_issue(db: &Connection) -> Result<Option<Error>> {
    let missing = missing_workspace_tables(db)?;
    if !missing.is_empty() {
        return Ok(Some(incomplete_schema(&missing)));
    }
    let valid: bool = db
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_list WHERE schema='main'
                     AND name='workspace_settings' AND strict=1)
                AND (SELECT count(*)=2 AND sum(upper(type)='TEXT' AND \"notnull\"=1 AND hidden=0
                        AND ((name='key' AND pk=1) OR (name='value' AND pk=0)))=2
                     FROM pragma_table_xinfo('workspace_settings', 'main'))",
        )?
        .query_row([], |row| row.get(0))?;
    if !valid {
        return Ok(Some(
            Error::new(
                "WORKSPACE_SCHEMA_INCOMPLETE",
                "工作区设置表 workspace_settings 的结构不完整。请从正常完整备份恢复。",
            )
            .with_details(
                json!({"missing_tables":[],"malformed_tables":["workspace_settings"],
                "schema_version":SCHEMA_VERSION}),
            ),
        ));
    }
    Ok(None)
}

pub(crate) fn incomplete_schema(missing: &[&str]) -> Error {
    Error::new(
        "WORKSPACE_SCHEMA_INCOMPLETE",
        format!(
            "工作区数据库缺少必要表 {}。请打开设置中的备份与诊断。",
            missing.join("、")
        ),
    )
    .with_details(json!({"missing_tables":missing,"schema_version":SCHEMA_VERSION}))
}

pub(crate) fn check_settings_repair(db: &Connection, pending_recovery: bool) -> Result<()> {
    if pending_recovery {
        return Err(Error::new(
            "RECOVERY_REQUIRED",
            "工作区还有未完成的事务，请从正常完整备份恢复。",
        ));
    }
    let occupied: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'workspace_settings' COLLATE NOCASE)",
        [],
        |row| row.get(0),
    )?;
    if occupied {
        return Err(Error::new(
            "WORKSPACE_SETTINGS_RECOVERY_REQUIRED",
            "设置表名称已被其他数据库对象占用，请从正常完整备份恢复。",
        ));
    }
    // Settings also retain IDs of permanently removed records. Recreating an empty
    // table is safe only when operation history shows neither kind of settings data.
    let used: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM committed_operations
         WHERE json_type(result_json, '$.data.purged_records') IS NOT NULL
            OR json_extract(result_json, '$.data.purged_history') = 1
            OR (json_extract(result_json, '$.changed') = 1
                AND json_type(result_json, '$.data.goal') = 'text'
                AND json_type(result_json, '$.data.restrictions') = 'text'))",
        [],
        |row| row.get(0),
    )?;
    if used {
        return Err(Error::new(
            "WORKSPACE_SETTINGS_RECOVERY_REQUIRED",
            "工作区曾保存科研约束或永久清理记录，请从正常完整备份恢复。",
        ));
    }
    crate::repair::verify_recovery_database(db)
}

fn require_new_sample_destination(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(Error::new(
            "WORKSPACE_ALREADY_EXISTS",
            "示例工作区需要使用尚未存在的文件夹名称",
        )
        .with_details(json!({"path":path}))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn read_info(
    workspace: &Workspace,
    connection: &Connection,
    manifest: &Manifest,
) -> Result<WorkspaceInfo> {
    let indexes_available = crate::queries::search_index_available(connection)?
        && crate::records::reference_identifier_index_available(connection)?;
    let recovery_check_pending = workspace.recovery_check_pending()?;
    Ok(connection.query_row(
        "SELECT revision,
                    (SELECT count(*) FROM records WHERE kind = 'category' AND deleted_at IS NULL),
                    (SELECT count(*) FROM records WHERE kind = 'topic' AND deleted_at IS NULL),
                    (SELECT count(*) FROM records WHERE kind = 'reference' AND deleted_at IS NULL)
                 FROM workspace_meta WHERE singleton = 1",
        [],
        |row| {
            Ok(WorkspaceInfo {
                workspace_id: manifest.workspace_id,
                name: manifest.name.clone(),
                schema_version: manifest.schema_version,
                created_at: manifest.created_at.clone(),
                workspace_revision: row.get(0)?,
                category_count: row.get(1)?,
                topic_count: row.get(2)?,
                reference_count: row.get(3)?,
                indexes_available,
                recovery_check_pending,
            })
        },
    )?)
}

fn inspect_manifest(
    connection: &Connection,
    manifest_path: PathBuf,
) -> Result<(Manifest, Option<i64>)> {
    let manifest_file = File::open(manifest_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::new("NOT_A_WORKSPACE", "所选文件夹中没有工作区清单")
        } else {
            error.into()
        }
    })?;
    let manifest: Manifest = serde_json::from_reader(manifest_file)
        .map_err(|_| Error::new("WORKSPACE_CORRUPT", "工作区清单无法解析"))?;
    ensure_manifest_supported(&manifest)?;
    let meta_present: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='workspace_meta' AND type='table')",
        [],
        |row| row.get(0),
    )?;
    if !meta_present {
        return Ok((manifest, None));
    }
    let (id, version, name, created_at, revision): (String, u32, String, String, i64) = connection.query_row(
            "SELECT workspace_id, schema_version, name, created_at, revision FROM workspace_meta WHERE singleton = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )?;
    if id != manifest.workspace_id.to_string()
        || version != manifest.schema_version
        || name != manifest.name
        || created_at != manifest.created_at
    {
        return Err(Error::new(
            "WORKSPACE_CORRUPT",
            "工作区清单与数据库身份或版本不一致",
        ));
    }
    Ok((manifest, Some(revision)))
}

pub(crate) fn ensure_manifest_supported(manifest: &Manifest) -> Result<()> {
    if manifest.format != FORMAT {
        return Err(Error::new(
            "NOT_A_WORKSPACE",
            "文件夹格式不属于 ResearchAtlas 工作区",
        ));
    }
    if manifest.schema_version != SCHEMA_VERSION {
        return Err(Error::new(
            "WORKSPACE_VERSION_UNSUPPORTED",
            "工作区数据版本不受当前程序支持",
        )
        .with_details(json!({"found": manifest.schema_version, "supported": SCHEMA_VERSION})));
    }
    Ok(())
}

pub(crate) fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written.map_err(Error::from)
}

use crate::archive::{BundleEntry, preflight, write_bundle};
use crate::assets::{asset_by_hash, inspect_asset, outside_workspace};
use crate::diagnostics::{BoundFile, asset_hashes, body_files, history_files, observed_file, scan};
use crate::domain::valid_hash;
use crate::journal::{digest, file_digest};
use crate::package::{
    FileDeclaration, PackageLimits, available_space, checked_zip, path_key, unpack_zip,
};
use crate::paths::{durable_rename, is_reparse_point, path_below};
use crate::workspace::{DB_PATH, Manifest, ensure_manifest_supported, now, write_new};
use crate::{Draft, Error, Kind, Result, Workspace};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;
use walkdir::WalkDir;

const BACKUP_FORMAT: &str = "research-topic-workspace-backup";
const BACKUP_WITH_DRAFTS: u32 = 2;
const DRAFT_PREFIX: &str = ".workspace/drafts/";
const HEADER: &str = "backup.json";
const GIB: u64 = 1 << 30;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BackupManifest {
    format: String,
    schema_version: u32,
    workspace_id: Uuid,
    workspace_schema_version: u32,
    workspace_revision: i64,
    created_at: String,
    files: Vec<FileDeclaration>,
}

impl BackupManifest {
    fn validate_format(&self) -> Result<()> {
        if self.format != BACKUP_FORMAT || !matches!(self.schema_version, 1 | BACKUP_WITH_DRAFTS) {
            return Err(Error::new(
                "INVALID_BACKUP",
                "请选择当前版本支持的完整工作区备份",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Serialize)]
pub struct BackupPreview {
    pub plan: String,
    pub name: String,
    pub workspace_id: Uuid,
    pub workspace_schema_version: u32,
    pub workspace_revision: i64,
    pub created_at: String,
    pub files: usize,
    pub bytes: u64,
    pub body_files: usize,
    pub asset_files: usize,
    pub history_files: usize,
    pub draft_files: usize,
}

#[derive(Clone, Serialize)]
pub struct RestoreDestination {
    pub path: PathBuf,
    pub existing_empty: bool,
}

pub(crate) fn backup_limits() -> PackageLimits {
    PackageLimits {
        entries: 1_000_000,
        single_bytes: 32 * GIB,
        total_bytes: 100 * GIB,
        ..Default::default()
    }
}

impl Workspace {
    pub fn backup(&self, output: &Path) -> Result<Value> {
        let output = outside_workspace(self, output)?;
        if output.exists() {
            return Err(Error::new(
                "OUTPUT_EXISTS",
                "备份文件已存在，请选择新的位置",
            ));
        }
        self.synchronize_markdown()?;
        self.read(|db, manifest| {
            let revision = db.query_row("SELECT revision FROM workspace_meta WHERE singleton=1", [], |row| row.get(0))?;
            let report = scan(self, db, manifest.workspace_id)?;
            if !report.healthy {
                return Err(Error::new("BACKUP_INCONSISTENT", "工作区完整性检查失败，备份未生成")
                    .with_details(json!({"issues": report.issues})));
            }
            let output_parent = output.parent().ok_or_else(|| Error::new("INVALID_OUTPUT_PATH","无法找到备份目录"))?;
            let stage = tempfile::Builder::new().prefix(".researchatlas-backup-").tempdir_in(output_parent)?;
            let snapshot = stage.path().join("workspace.sqlite");
            database_snapshot(db, &snapshot)?;
            let (snapshot_hash, snapshot_size) = file_digest(&snapshot)?;
            let mut entries = BTreeMap::new();
            entries.insert(DB_PATH.into(), BundleEntry::file(DB_PATH, snapshot, snapshot_hash, snapshot_size)?);
            for file in body_files(db)?.into_iter().chain(history_files(db)?) {
                add_bound(self, &mut entries, file)?;
            }
            let drafts = self.draft_files()?;
            for (id, relative) in &drafts {
                let path = self.resolve(relative)?;
                let bytes = checked_draft(db, *id, relative, &path)?;
                entries.insert(relative.clone(), BundleEntry::file(relative, path, digest(&bytes), bytes.len() as u64)?);
            }
            for hash in asset_hashes(db)? {
                let asset = asset_by_hash(db,&hash)?.ok_or_else(|| Error::new("WORKSPACE_CORRUPT","缺少资产登记"))?;
                let info = inspect_asset(self, asset)?;
                if info.availability == "pending" { continue; }
                if info.availability != "available" {
                    return Err(Error::new("BACKUP_INCONSISTENT", "共享附件在备份期间出现故障"));
                }
                entries.insert(info.relative_path.clone(), BundleEntry::file(
                    &info.relative_path, self.resolve(&info.relative_path)?, hash, info.size_bytes as u64,
                )?);
            }
            for file in ["workspace.json", "AGENTS.md"] {
                add_unbound(self, &mut entries, file)?;
            }
            if let Some((hash, size)) = observed_file(self, "AGENTS.local.md")? {
                entries.insert("AGENTS.local.md".into(), BundleEntry::file(
                    "AGENTS.local.md", self.resolve("AGENTS.local.md")?, hash, size,
                )?);
            }
            let specifications = self.resolve("specifications")?;
            for file in directory_files(&specifications)? {
                let relative = format!("specifications/{file}");
                add_unbound(self, &mut entries, &relative)?;
            }
            let backup = BackupManifest {
                format: BACKUP_FORMAT.into(), schema_version:if drafts.is_empty(){1}else{BACKUP_WITH_DRAFTS}, workspace_id:manifest.workspace_id,
                workspace_schema_version:manifest.schema_version, workspace_revision:revision, created_at:now(),
                files: entries.values().map(BundleEntry::declaration).collect(),
            };
            let header = BundleEntry::bytes(HEADER, serde_json::to_vec_pretty(&backup)?);
            let entries = std::iter::once(header).chain(entries.into_values()).collect::<Vec<_>>();
            let limits = backup_limits();
            let (count, bytes) = preflight(&entries,&limits)?;
            write_bundle(&entries,&output,false,bytes)?;
            Ok(json!({"path":output,"format":BACKUP_FORMAT,"workspace_id":manifest.workspace_id,"workspace_revision":revision,
                "entries":count,"bytes":bytes,"pending_assets":report.pending_assets,"draft_files":drafts.len()}))
        })
    }

    pub fn restore_backup(input: &Path, target: &Path) -> Result<Self> {
        Self::restore_reviewed_backup(input, target, None)
    }

    pub fn inspect_backup(input: &Path) -> Result<BackupPreview> {
        let metadata = fs::symlink_metadata(input)?;
        if !metadata.is_file() || is_reparse_point(&metadata) {
            return Err(Error::new("UNSAFE_PATH", "请选择完整备份的普通 ZIP 文件"));
        }
        let (mut archive, bytes) = checked_zip(input, &backup_limits()).map_err(|error| {
            if error.code == "INVALID_PACKAGE" {
                Error::new("INVALID_BACKUP", error.message)
            } else {
                error
            }
        })?;
        let backup = read_backup_header(&mut archive)?;
        let plan = backup_plan(&backup)?;
        let expected = archive_files(&backup)?;
        let mut actual = HashSet::new();
        for index in 0..archive.len() {
            let entry = archive
                .by_index(index)
                .map_err(|error| Error::new("INVALID_BACKUP", error.to_string()))?;
            if entry.is_dir() || entry.name() == HEADER {
                continue;
            }
            if expected.get(entry.name()).and_then(|file| file.size_bytes) != Some(entry.size()) {
                return Err(Error::new(
                    "INVALID_BACKUP",
                    "归档文件大小或路径与备份清单不符",
                ));
            }
            actual.insert(entry.name().to_owned());
        }
        if actual.len() != expected.len() {
            return Err(Error::new("INVALID_BACKUP", "归档文件集合与备份清单不一致"));
        }
        let identity = archive
            .by_name("workspace.json")
            .map_err(|error| Error::new("INVALID_BACKUP", error.to_string()))?;
        if identity.size() > (1 << 20) {
            return Err(Error::new("INVALID_BACKUP", "备份中的工作区清单过大"));
        }
        let mut raw = Vec::new();
        identity.take((1 << 20) + 1).read_to_end(&mut raw)?;
        if expected["workspace.json"].sha256.as_deref() != Some(&digest(&raw)) {
            return Err(Error::new("INVALID_BACKUP", "备份中的工作区清单散列不符"));
        }
        let manifest: Manifest = serde_json::from_slice(&raw)
            .map_err(|error| Error::new("INVALID_BACKUP", error.to_string()))?;
        ensure_manifest_supported(&manifest)?;
        if manifest.workspace_id != backup.workspace_id
            || manifest.schema_version != backup.workspace_schema_version
        {
            return Err(Error::new(
                "INVALID_BACKUP",
                "备份清单与工作区清单的身份或版本不一致",
            ));
        }
        let count = |prefix: &str| {
            expected
                .keys()
                .filter(|path| path.starts_with(prefix))
                .count()
        };
        Ok(BackupPreview {
            plan,
            name: manifest.name,
            workspace_id: backup.workspace_id,
            workspace_schema_version: backup.workspace_schema_version,
            workspace_revision: backup.workspace_revision,
            created_at: backup.created_at.clone(),
            files: expected.len() + 1,
            bytes,
            body_files: count("content/") + count("prompts/"),
            asset_files: count("assets/sha256/"),
            history_files: count("history/"),
            draft_files: count(DRAFT_PREFIX),
        })
    }

    pub fn preview_restore_destination(
        input: &Path,
        target: &Path,
        bytes: u64,
    ) -> Result<RestoreDestination> {
        let path = workspace_destination(target)?;
        let existing_empty = check_restore_target(input, &path)?;
        available_space(
            path.parent()
                .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "恢复位置缺少上级目录"))?,
            bytes,
        )?;
        Ok(RestoreDestination {
            path,
            existing_empty,
        })
    }

    pub fn restore_reviewed_backup(
        input: &Path,
        target: &Path,
        plan: Option<&str>,
    ) -> Result<Self> {
        Self::restore_into(input, &workspace_destination(target)?, false, plan)
    }

    pub fn clone_to(&self, target: &Path) -> Result<Self> {
        let target = workspace_destination(target)?;
        if target.starts_with(self.root()) {
            return Err(Error::new(
                "INVALID_OUTPUT_PATH",
                "请选择源工作区外的克隆位置",
            ));
        }
        ensure_empty_target(&target)?;
        let parent = target
            .parent()
            .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "克隆位置缺少上级目录"))?;
        let stage = tempfile::Builder::new()
            .prefix(".researchatlas-clone-")
            .tempdir_in(parent)?;
        let snapshot = stage.path().join("workspace.zip");
        self.backup(&snapshot)?;
        Self::restore_into(&snapshot, &target, true, None)
    }

    fn restore_into(
        input: &Path,
        target: &Path,
        independent: bool,
        plan: Option<&str>,
    ) -> Result<Self> {
        let parent = target
            .parent()
            .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "恢复位置缺少上级目录"))?;
        let input = input.canonicalize()?;
        check_restore_target(&input, target)?;
        precheck_format(&input, plan)?;
        let stage = tempfile::Builder::new()
            .prefix(".researchatlas-restore-")
            .tempdir_in(parent)?;
        let root = stage.path().join("workspace");
        fs::create_dir(&root)?;
        let limits = backup_limits();
        unpack_zip(&input, &root, &limits)?;
        let header = root.join(HEADER);
        let backup: BackupManifest = serde_json::from_reader(File::open(&header)?)
            .map_err(|error| Error::new("INVALID_BACKUP", error.to_string()))?;
        backup.validate_format()?;
        check_backup_plan(&backup, plan)?;
        verify_archive(&root, &backup)?;
        let workspace = Self::restored_layout(&root)?;
        let info = workspace.info()?;
        if info.workspace_id != backup.workspace_id
            || info.schema_version != backup.workspace_schema_version
            || info.workspace_revision != backup.workspace_revision
        {
            return Err(Error::new(
                "INVALID_BACKUP",
                "备份身份、版本或修订与 SQLite 快照不一致",
            ));
        }
        workspace.read(|db, manifest| {
            let unexpected: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type IN ('trigger','view') OR (type='table' AND sql LIKE 'CREATE VIRTUAL TABLE%'))", [], |row| row.get(0))?;
            if unexpected { return Err(Error::new("INVALID_BACKUP","备份数据库含应用不支持的对象")); }
            let report = scan(&workspace,db,manifest.workspace_id)?;
            if !report.healthy {
                return Err(Error::new("BACKUP_INCONSISTENT","文件清单虽可读取，工作区快照完整性校验失败")
                    .with_details(json!({"issues":report.issues})));
            }
            for (id, relative) in workspace.draft_files()? {
                checked_draft(db, id, &relative, &workspace.resolve(&relative)?)?;
            }
            Ok(())
        })?;
        if independent {
            let name = target
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "克隆位置需要合法的目录名"))?;
            let mut connection = workspace.connect(true)?;
            let mut manifest = workspace.verify(&connection)?;
            manifest.workspace_id = Uuid::new_v4();
            manifest.name = name.to_owned();
            manifest.created_at = now();
            let transaction = connection.transaction()?;
            transaction.execute("DELETE FROM research_task_returns", [])?;
            transaction.execute("DELETE FROM research_tasks", [])?;
            transaction.execute("UPDATE workspace_meta SET workspace_id=?1, name=?2, created_at=?3 WHERE singleton=1",
                rusqlite::params![manifest.workspace_id.to_string(), manifest.name, manifest.created_at])?;
            transaction.commit()?;
            let temporary = stage.path().join("identity.json");
            write_new(&temporary, &serde_json::to_vec_pretty(&manifest)?)?;
            durable_rename(&temporary, &root.join("workspace.json"), true)?;
            workspace.verify(&connection)?;
        }
        fs::remove_file(header)?;
        if ensure_empty_target(target)? {
            fs::remove_dir(target)?;
        }
        durable_rename(&root, target, false)?;
        Workspace::open(target)
    }
}

fn check_restore_target(input: &Path, target: &Path) -> Result<bool> {
    if input.canonicalize()?.starts_with(target) {
        return Err(Error::new(
            "INVALID_OUTPUT_PATH",
            "备份文件不能位于待恢复目录",
        ));
    }
    ensure_empty_target(target)
}

fn workspace_destination(path: &Path) -> Result<PathBuf> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| crate::paths::valid_component(name))
        .ok_or_else(|| Error::new("INVALID_OUTPUT_PATH", "请选择合法的新工作区目录名"))?;
    Ok(parent.join(name))
}

pub(crate) fn database_snapshot(source: &Connection, destination: &Path) -> Result<()> {
    let mut destination = Connection::open(destination)?;
    {
        let backup = rusqlite::backup::Backup::new(source, &mut destination)?;
        backup.run_to_completion(256, Duration::ZERO, None)?;
    }
    destination.pragma_update(None, "synchronous", "FULL")?;
    destination
        .close()
        .map_err(|(_, error)| Error::from(error))?;
    Ok(())
}

fn ensure_empty_target(target: &Path) -> Result<bool> {
    match fs::symlink_metadata(target) {
        Ok(metadata) => {
            if is_reparse_point(&metadata)
                || !metadata.is_dir()
                || fs::read_dir(target)?.next().transpose()?.is_some()
            {
                return Err(Error::new(
                    "OUTPUT_EXISTS",
                    "请指定尚不存在的目录或一个空的普通目录",
                ));
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn add_bound(
    workspace: &Workspace,
    entries: &mut BTreeMap<String, BundleEntry>,
    file: BoundFile,
) -> Result<()> {
    let path = workspace.resolve(&file.path)?;
    let size = fs::metadata(&path)?.len();
    let entry = BundleEntry::file(&file.path, path, file.hash, size)?;
    if entries.insert(file.path, entry).is_some() {
        return Err(Error::new("WORKSPACE_CORRUPT", "多个登记使用同一文件路径"));
    }
    Ok(())
}

fn add_unbound(
    workspace: &Workspace,
    entries: &mut BTreeMap<String, BundleEntry>,
    relative: &str,
) -> Result<()> {
    let (hash, size) = observed_file(workspace, relative)?
        .ok_or_else(|| Error::new("BACKUP_INCONSISTENT", format!("{relative} 缺失")))?;
    entries.insert(
        relative.into(),
        BundleEntry::file(relative, workspace.resolve(relative)?, hash, size)?,
    );
    Ok(())
}

fn backup_draft_id(path: &str) -> Option<Uuid> {
    let name = path.strip_prefix(DRAFT_PREFIX)?.strip_suffix(".json")?;
    let id = Uuid::parse_str(name).ok()?;
    (name == id.hyphenated().to_string()).then_some(id)
}

fn checked_draft(db: &Connection, id: Uuid, relative: &str, path: &Path) -> Result<Vec<u8>> {
    let invalid = || {
        Error::new("BACKUP_INCONSISTENT", "草稿文件的对象或基线无效")
            .with_details(json!({"path":relative,"id":id}))
    };
    if backup_draft_id(relative) != Some(id) {
        return Err(invalid());
    }
    let bytes = fs::read(path)?;
    let draft = Draft::decode(&bytes, id).map_err(|_| invalid())?;
    let record = crate::records::record_by_id(db, id)?.ok_or_else(invalid)?;
    if !matches!(record.kind, Kind::Section | Kind::Resource | Kind::Prompt)
        || !draft.has_valid_baseline()
    {
        return Err(invalid());
    }
    Ok(bytes)
}

pub(crate) fn directory_files(root: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for entry in WalkDir::new(root).min_depth(1).follow_links(false) {
        let entry = entry.map_err(|error| Error::new("IO_ERROR", error.to_string()))?;
        let metadata = fs::symlink_metadata(entry.path())?;
        if is_reparse_point(&metadata) || (!metadata.is_file() && !metadata.is_dir()) {
            return Err(Error::new("UNSAFE_PATH", "数据目录含链接或特殊文件"));
        }
        if metadata.is_file() {
            let relative = entry
                .path()
                .strip_prefix(root)
                .map_err(|_| Error::new("UNSAFE_PATH", "文件超出目录范围"))?;
            let name = relative
                .to_str()
                .ok_or_else(|| Error::new("UNSAFE_PATH", "文件路径不是 Unicode"))?;
            files.push(name.replace(std::path::MAIN_SEPARATOR, "/"));
        }
    }
    files.sort_unstable();
    Ok(files)
}

fn precheck_format(input: &Path, plan: Option<&str>) -> Result<()> {
    let archive = File::open(input)?;
    let mut archive = zip::ZipArchive::new(archive)
        .map_err(|error| Error::new("INVALID_BACKUP", error.to_string()))?;
    check_backup_plan(&read_backup_header(&mut archive)?, plan)
}

fn read_backup_header(archive: &mut zip::ZipArchive<File>) -> Result<BackupManifest> {
    let headers = archive.file_names().filter(|name| *name == HEADER).count();
    if headers != 1 {
        return Err(Error::new("INVALID_BACKUP", "只能恢复完整工作区备份"));
    }
    let file = archive
        .by_name(HEADER)
        .map_err(|error| Error::new("INVALID_BACKUP", error.to_string()))?;
    if file.size() > (256 << 20) {
        return Err(Error::new("PACKAGE_LIMIT_EXCEEDED", "备份清单过大"));
    }
    let manifest: BackupManifest = serde_json::from_reader(file)
        .map_err(|error| Error::new("INVALID_BACKUP", error.to_string()))?;
    manifest.validate_format()?;
    Ok(manifest)
}

fn backup_plan(backup: &BackupManifest) -> Result<String> {
    Ok(digest(&serde_json::to_vec(backup)?))
}

fn check_backup_plan(backup: &BackupManifest, plan: Option<&str>) -> Result<()> {
    if let Some(expected) = plan {
        if backup_plan(backup)? != expected {
            return Err(Error::new("PLAN_STALE", "备份清单已变化，请重新选择备份"));
        }
    }
    Ok(())
}

fn archive_files(backup: &BackupManifest) -> Result<BTreeMap<&str, &FileDeclaration>> {
    let mut declared = BTreeMap::new();
    let mut names = HashSet::new();
    for file in &backup.files {
        let allowed = matches!(
            file.path.as_str(),
            "workspace.json" | "AGENTS.md" | "AGENTS.local.md" | DB_PATH
        ) || [
            "content/",
            "prompts/",
            "assets/sha256/",
            "history/",
            "specifications/",
        ]
        .iter()
        .any(|prefix| file.path.starts_with(prefix))
            || (backup.schema_version == BACKUP_WITH_DRAFTS
                && backup_draft_id(&file.path).is_some());
        if !allowed
            || !names.insert(path_key(&file.path)?)
            || declared.insert(file.path.as_str(), file).is_some()
        {
            return Err(Error::new("INVALID_BACKUP", "备份包含重复或未受管的文件"));
        }
        if file.size_bytes.is_none() || !file.sha256.as_deref().is_some_and(valid_hash) {
            return Err(Error::new("INVALID_BACKUP", "备份缺少有效的文件大小或散列"));
        }
    }
    if ["workspace.json", "AGENTS.md", DB_PATH]
        .iter()
        .any(|path| !declared.contains_key(path))
    {
        return Err(Error::new("INVALID_BACKUP", "备份缺少必要的工作区文件"));
    }
    Ok(declared)
}

fn verify_archive(root: &Path, backup: &BackupManifest) -> Result<()> {
    let declared = archive_files(backup)?;
    for file in declared.values() {
        let path = path_below(root, &file.path)?;
        let (hash, size) = file_digest(&path)?;
        if file.sha256.as_deref() != Some(&hash) || file.size_bytes != Some(size) {
            return Err(Error::new(
                "INVALID_BACKUP",
                format!("{} 与备份清单不符", file.path),
            ));
        }
    }
    let actual = directory_files(root)?;
    if declared.len() + 1 != actual.len()
        || actual
            .iter()
            .any(|path| path != HEADER && !declared.contains_key(path.as_str()))
    {
        return Err(Error::new("INVALID_BACKUP", "备份实际文件集合与清单不一致"));
    }
    Ok(())
}

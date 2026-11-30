use crate::paths::durable_rename;
use crate::workspace::{now, write_new};
use crate::{Error, Result, Workspace};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const JOURNAL: &str = ".workspace/journal";

#[derive(Clone)]
pub(crate) enum Bytes {
    Utf8(String),
    File(PathBuf),
}

impl Bytes {
    fn copy_to(&self, target: &Path) -> Result<()> {
        match self {
            Self::Utf8(text) => write_new(target, text.as_bytes()),
            Self::File(source) => copy_new(source, target),
        }
    }
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn derived_uuid(parts: &[&[u8]]) -> Uuid {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.finalize()[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

pub(crate) fn file_digest(path: &Path) -> Result<(String, u64)> {
    file_digest_observed(path, || Ok(()))
}

pub(crate) fn file_digest_observed(
    path: &Path,
    mut checkpoint: impl FnMut() -> Result<()>,
) -> Result<(String, u64)> {
    let mut input = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 32 * 1024];
    let mut size = 0;
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
        checkpoint()?;
    }
    Ok((format!("{:x}", hasher.finalize()), size))
}

pub(crate) fn current_hash(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !crate::paths::is_reparse_point(&metadata) => {
            Ok(Some(file_digest(path)?.0))
        }
        Ok(_) => Err(Error::new("UNSAFE_PATH", "受管理文件的位置不是普通文件")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn copy_new(source: &Path, target: &Path) -> Result<()> {
    let mut input = File::open(source)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    Ok(())
}

#[derive(Default)]
pub(crate) struct FileChanges {
    changes: BTreeMap<String, PendingChange>,
    observed: BTreeMap<String, Option<String>>,
}

struct PendingChange {
    before: Option<String>,
    after: Option<String>,
    bytes: Option<Bytes>,
}

impl FileChanges {
    pub(crate) fn replace(
        &mut self,
        path: String,
        before: Option<String>,
        after: String,
        bytes: Bytes,
    ) -> Result<()> {
        self.change(path, before, Some(after), Some(bytes))
    }

    pub(crate) fn remove(&mut self, path: String, before: String) -> Result<()> {
        self.change(path, Some(before), None, None)
    }

    pub(crate) fn relocate(
        &mut self,
        workspace: &Workspace,
        source: String,
        destination: String,
        hash: String,
    ) -> Result<()> {
        let expected = Some(hash.clone());
        let actual = self.expected_hash(workspace, &source)?;
        if actual != expected {
            return Err(conflict(&source, &expected, &actual));
        }
        let actual = self.expected_hash(workspace, &destination)?;
        if actual.is_some() {
            return Err(conflict(&destination, &None, &actual));
        }
        let bytes = self
            .changes
            .get(&source)
            .and_then(|change| change.bytes.clone())
            .unwrap_or(Bytes::File(workspace.resolve(&source)?));
        self.replace(destination, None, hash.clone(), bytes)?;
        self.remove(source, hash)
    }

    fn change(
        &mut self,
        path: String,
        before: Option<String>,
        after: Option<String>,
        bytes: Option<Bytes>,
    ) -> Result<()> {
        let file = self
            .changes
            .entry(path.clone())
            .or_insert_with(|| PendingChange {
                before: before.clone(),
                after: before.clone(),
                bytes: None,
            });
        if file.after != before {
            return Err(conflict(&path, &before, &file.after));
        }
        file.after = after;
        file.bytes = bytes;
        Ok(())
    }

    pub(crate) fn expected_hash(
        &self,
        workspace: &Workspace,
        path: &str,
    ) -> Result<Option<String>> {
        match self.changes.get(path) {
            Some(change) => Ok(change.after.clone()),
            None => current_hash(&workspace.resolve(path)?),
        }
    }

    pub(crate) fn observe(&mut self, path: String, hash: Option<String>) {
        self.observed.insert(path, hash);
    }

    pub(crate) fn observe_unmodified(&mut self, path: String, hash: Option<String>) {
        if !self.changes.contains_key(&path) {
            self.observe(path, hash);
        }
    }

    pub(crate) fn read_observed(
        &mut self,
        workspace: &Workspace,
        path: &str,
    ) -> Result<Option<Vec<u8>>> {
        if let Some(change) = self.changes.get(path) {
            return match &change.bytes {
                Some(Bytes::Utf8(text)) => Ok(Some(text.as_bytes().to_vec())),
                Some(Bytes::File(source)) => Ok(Some(fs::read(source)?)),
                None => Ok(None),
            };
        }
        let bytes = match fs::read(workspace.resolve(path)?) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        self.observe(path.to_owned(), bytes.as_deref().map(digest));
        Ok(bytes)
    }

    pub(crate) fn markdown(&self, workspace: &Workspace, path: &str) -> Result<String> {
        if let Some(change) = self.changes.get(path) {
            return match &change.bytes {
                Some(Bytes::Utf8(text)) => Ok(text.clone()),
                Some(Bytes::File(path)) => Ok(fs::read_to_string(path)?),
                None => Ok(String::new()),
            };
        }
        Ok(fs::read_to_string(workspace.resolve(path)?)?)
    }

    fn validate_observations(&self, workspace: &Workspace) -> Result<()> {
        for (path, hash) in &self.observed {
            let actual = current_hash(&workspace.resolve(path)?)?;
            if &actual != hash {
                return Err(conflict(path, hash, &actual));
            }
        }
        Ok(())
    }

    fn prepare(&self, workspace: &Workspace, operation: Uuid) -> Result<Option<Journal>> {
        if self
            .changes
            .values()
            .all(|change| change.before == change.after)
        {
            return Ok(None);
        }
        let stage = stage_directory(workspace, operation)?;
        clean_stage(workspace, operation)?;
        fs::create_dir(&stage)?;
        let mut entries = Vec::new();
        for (path, change) in &self.changes {
            if change.before == change.after {
                continue;
            }
            let target = workspace.resolve(path)?;
            let actual = current_hash(&target)?;
            if actual != change.before {
                return Err(conflict(path, &change.before, &actual));
            }
            let index = entries.len();
            if let Some(expected) = &change.before {
                let old = stage.join(format!("{index}.old"));
                copy_new(&target, &old)?;
                verify_copy(&old, expected)?;
            }
            if let (Some(bytes), Some(expected)) = (&change.bytes, &change.after) {
                let new = stage.join(format!("{index}.new"));
                failure_point("staged_body_storage_full")?;
                bytes.copy_to(&new)?;
                verify_copy(&new, expected)?;
            }
            entries.push(Entry {
                path: path.clone(),
                before: change.before.clone(),
                after: change.after.clone(),
            });
        }
        let journal = Journal {
            version: 1,
            operation_id: operation,
            entries,
        };
        let temporary = stage.join("journal.json");
        write_new(&temporary, &serde_json::to_vec(&journal)?)?;
        durable_rename(&temporary, &journal.path(workspace)?, false)?;
        Ok(Some(journal))
    }
}

pub(crate) fn conflict(path: &str, expected: &Option<String>, actual: &Option<String>) -> Error {
    Error::new("BODY_CONFLICT", "文件与预期基线不一致")
        .with_details(json!({"path": path, "expected": expected, "actual": actual}))
}

fn verify_copy(path: &Path, hash: &str) -> Result<()> {
    if current_hash(path)?.as_deref() != Some(hash) {
        return Err(Error::new("FILE_CHANGED", "复制后的文件与已知散列不一致"));
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Journal {
    version: u32,
    pub(crate) operation_id: Uuid,
    pub(crate) entries: Vec<Entry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Entry {
    pub(crate) path: String,
    pub(crate) before: Option<String>,
    pub(crate) after: Option<String>,
}

impl Journal {
    pub(crate) fn path(&self, workspace: &Workspace) -> Result<PathBuf> {
        workspace.resolve(&format!("{JOURNAL}/{}.json", self.operation_id))
    }

    pub(crate) fn load(workspace: &Workspace, operation: Uuid) -> Result<Self> {
        let path = workspace.resolve(&format!("{JOURNAL}/{operation}.json"))?;
        let journal: Self = serde_json::from_reader(File::open(path)?).map_err(|_| {
            Error::new("RECOVERY_REQUIRED", "事务日志无法解析")
                .with_details(json!({"operation_id": operation}))
        })?;
        if journal.version != 1 || journal.operation_id != operation || journal.entries.is_empty() {
            return Err(journal.blocked("事务日志格式、版本或身份不匹配"));
        }
        let mut paths = HashSet::new();
        for entry in &journal.entries {
            let managed = [
                "content/",
                "prompts/",
                "assets/sha256/",
                "history/",
                "specifications/",
            ]
            .iter()
            .any(|prefix| entry.path.starts_with(prefix))
                || entry.path == "AGENTS.md";
            let hashes_valid = entry.before.iter().chain(&entry.after).all(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            });
            if !managed
                || !paths.insert(&entry.path)
                || !hashes_valid
                || entry.before == entry.after
            {
                return Err(journal.blocked("事务日志包含不合法的文件路径或基线"));
            }
            workspace.resolve(&entry.path)?;
        }
        Ok(journal)
    }

    pub(crate) fn committed(&self, connection: &Connection) -> Result<bool> {
        Ok(connection
            .query_row(
                "SELECT 1 FROM committed_operations WHERE operation_id = ?1",
                [self.operation_id.to_string()],
                |row| row.get::<_, i32>(0),
            )
            .optional()?
            .is_some())
    }

    pub(crate) fn recover(&self, workspace: &Workspace, committed: bool) -> Result<()> {
        let stage = stage_directory(workspace, self.operation_id)?;
        for (index, entry) in self.entries.iter().enumerate() {
            let current = current_hash(&workspace.resolve(&entry.path)?)?;
            let display = || self.blocked(format!("{} 的实际字节与事务日志不符", entry.path));
            if current != entry.before && current != entry.after {
                return Err(display());
            }
            let target = if committed {
                &entry.after
            } else {
                &entry.before
            };
            if &current != target {
                if let Some(target) = target {
                    verify_copy(&stage.join(material_name(index, committed)), target).map_err(
                        |_| self.blocked(format!("{} 缺少可验证的恢复文件", entry.path)),
                    )?;
                }
            }
        }
        for index in 0..self.entries.len() {
            self.apply_file(workspace, index, committed, None)?;
        }
        Ok(())
    }

    pub(crate) fn apply_file(
        &self,
        workspace: &Workspace,
        index: usize,
        forward: bool,
        confirmed: Option<&Option<String>>,
    ) -> Result<()> {
        let entry = &self.entries[index];
        let path = workspace.resolve(&entry.path)?;
        let current = current_hash(&path)?;
        let (expected, target) = if forward {
            (&entry.before, &entry.after)
        } else {
            (&entry.after, &entry.before)
        };
        if &current == target {
            return Ok(());
        }
        if &current != confirmed.unwrap_or(expected) {
            return Err(self.blocked(format!("{} 出现未知的外部文件版本", entry.path)));
        }
        let stage = stage_directory(workspace, self.operation_id)?;
        if let Some(target) = target {
            let source = stage.join(material_name(index, forward));
            let temporary = stage.join(format!("{index}.applying"));
            remove_if_present(&temporary)?;
            copy_new(&source, &temporary)?;
            verify_copy(&temporary, target)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            if current_hash(&path)? != current {
                return Err(self.blocked(format!("{} 在提交期间发生变化", entry.path)));
            }
            durable_rename(&temporary, &path, current.is_some())?;
            verify_copy(&path, target)?;
        } else {
            // Keep the displaced bytes in managed staging until the log is resolved.
            let displaced = stage.join(format!("{index}.displaced-{}", Uuid::new_v4()));
            durable_rename(&path, &displaced, false)?;
        }
        Ok(())
    }

    pub(crate) fn finish(&self, workspace: &Workspace) -> Result<()> {
        // Once the files and DB agree, move the active log out of the recovery scan.
        let stage = stage_directory(workspace, self.operation_id)?;
        fs::create_dir_all(&stage)?;
        let path = self.path(workspace)?;
        if path.is_file() {
            durable_rename(&path, &stage.join("resolved.json"), false)?;
        }
        clean_stage(workspace, self.operation_id)
    }

    pub(crate) fn recovery_material(
        &self,
        workspace: &Workspace,
        index: usize,
        forward: bool,
    ) -> Result<PathBuf> {
        workspace.resolve(&format!(
            ".workspace/staging/{}/{}",
            self.operation_id,
            material_name(index, forward)
        ))
    }

    pub(crate) fn blocked(&self, message: impl Into<String>) -> Error {
        Error::new("RECOVERY_REQUIRED", message)
            .with_details(json!({"operation_id": self.operation_id}))
    }
}

fn material_name(index: usize, forward: bool) -> String {
    format!("{index}.{}", if forward { "new" } else { "old" })
}

fn stage_directory(workspace: &Workspace, operation: Uuid) -> Result<PathBuf> {
    workspace.resolve(&format!(".workspace/staging/{operation}"))
}

fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn clean_stage(workspace: &Workspace, operation: Uuid) -> Result<()> {
    let path = stage_directory(workspace, operation)?;
    if path.exists() {
        let staging = workspace.resolve(".workspace/staging")?.canonicalize()?;
        let actual = path.canonicalize()?;
        if actual.parent() != Some(staging.as_path()) || actual.file_name() != path.file_name() {
            return Err(Error::new("UNSAFE_PATH", "临时事务目录不在受管理位置"));
        }
        fs::remove_dir_all(actual)?;
    }
    Ok(())
}

pub(crate) fn active_operations(workspace: &Workspace) -> Result<Vec<Uuid>> {
    let mut operations = Vec::new();
    for entry in fs::read_dir(workspace.resolve(JOURNAL)?)? {
        let entry = entry?;
        let filename = entry.file_name();
        let Some(stem) = filename
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
        else {
            continue;
        };
        let operation = Uuid::parse_str(stem)
            .map_err(|_| Error::new("RECOVERY_REQUIRED", "事务日志文件名不合法"))?;
        operations.push(operation);
    }
    operations.sort_unstable();
    Ok(operations)
}

impl Workspace {
    pub(crate) fn recover_locked(&self, connection: &Connection) -> Result<()> {
        crate::repair::resume_special_recovery(self, connection)?;
        for operation in active_operations(self)? {
            let journal = Journal::load(self, operation)?;
            journal.recover(self, journal.committed(connection)?)?;
            journal.finish(self)?;
        }
        Ok(())
    }

    pub(crate) fn write_transaction(
        &self,
        operation: Uuid,
        request: &Value,
        change: impl FnOnce(&Connection, &mut FileChanges) -> Result<(bool, Value)>,
    ) -> Result<Value> {
        self.run_transaction(operation, request, false, change)
    }

    pub(crate) fn write_repair_transaction(
        &self,
        operation: Uuid,
        request: &Value,
        change: impl FnOnce(&Connection, &mut FileChanges) -> Result<(bool, Value)>,
    ) -> Result<Value> {
        self.run_transaction(operation, request, true, change)
    }

    fn run_transaction(
        &self,
        operation: Uuid,
        request: &Value,
        repairing: bool,
        change: impl FnOnce(&Connection, &mut FileChanges) -> Result<(bool, Value)>,
    ) -> Result<Value> {
        let _guard = self.lock(true)?;
        let mut connection = self.connect(true)?;
        let manifest = self.verify(&connection)?;
        crate::workspace::require_workspace_tables(&connection)?;
        self.recover_locked(&connection)?;
        let request_hash = digest(&serde_json::to_vec(request)?);
        let replay: Option<(String, String)> = connection.query_row(
            "SELECT request_hash, result_json FROM committed_operations WHERE operation_id = ?1",
            [operation.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        if let Some((previous_hash, result)) = replay {
            if previous_hash != request_hash {
                return Err(Error::new(
                    "OPERATION_ID_REUSED",
                    "该操作 ID 已用于不同请求",
                ));
            }
            let result = workspace_operation_result(&result, manifest.workspace_id)?;
            if result["data"]["purged_history"] == true {
                return Err(Error::new(
                    "OPERATION_PURGED",
                    "此操作的对象已从回收站永久清理",
                ));
            }
            return Ok(result);
        }
        if !repairing {
            crate::repair::check_after_recovery(self, &connection, manifest.workspace_id)?;
        }

        let mut files = FileChanges::default();
        let transaction = connection.transaction()?;
        begin_operation(&transaction, operation, &request_hash)?;
        let outcome: Result<Value> = (|| {
            let (changed, data) = change(&transaction, &mut files)?;
            files.validate_observations(self)?;
            if changed {
                transaction.execute(
                    "UPDATE workspace_meta SET revision = revision + 1 WHERE singleton = 1",
                    [],
                )?;
            }
            let revision: i64 = transaction.query_row(
                "SELECT revision FROM workspace_meta WHERE singleton = 1",
                [],
                |row| row.get(0),
            )?;
            let operation_source: Option<String> = transaction.query_row(
                "SELECT json_extract(result_json, '$.operation_source') FROM committed_operations WHERE operation_id = ?1",
                [operation.to_string()],
                |row| row.get(0),
            )?;
            let result = json!({
                "operation_id": operation,
                "workspace_id": manifest.workspace_id,
                "workspace_revision": revision,
                "changed": changed,
                "operation_source": operation_source,
                "data": data,
            });
            transaction.execute(
                "UPDATE committed_operations SET committed_at=?2, result_json=?3 WHERE operation_id=?1",
                params![operation.to_string(), now(), result.to_string()],
            )?;
            Ok(result)
        })();
        let result = outcome?;
        let journal = match files.prepare(self, operation) {
            Ok(journal) => journal,
            Err(error) => {
                drop(transaction);
                if !active_operations(self)?.contains(&operation) {
                    let _ = clean_stage(self, operation);
                }
                return Err(error);
            }
        };
        failure_point("journal_prepared")?;
        if let Some(journal) = &journal {
            for index in 0..journal.entries.len() {
                if let Err(error) = journal.apply_file(self, index, true, None) {
                    drop(transaction);
                    journal.recover(self, false)?;
                    journal.finish(self)?;
                    return Err(error);
                }
                if index == 0 {
                    failure_point("journal_first_file")?;
                }
            }
        }
        if let Err(error) = files.validate_observations(self) {
            drop(transaction);
            if let Some(journal) = &journal {
                journal.recover(self, false)?;
                journal.finish(self)?;
            }
            return Err(error);
        }
        failure_point("before_database_commit")?;
        if let Err(error) = transaction.commit() {
            if let Some(journal) = &journal {
                journal.recover(self, journal.committed(&connection)?)?;
                journal.finish(self)?;
            }
            return Err(error.into());
        }
        failure_point("after_database_commit")?;
        if let Some(journal) = &journal {
            journal.recover(self, true)?;
            journal.finish(self)?;
        }
        Ok(result)
    }

    pub fn operation_status(&self, operation: Uuid) -> Result<Option<Value>> {
        self.read(|connection, manifest| {
            let result: Option<String> = connection
                .query_row(
                    "SELECT result_json FROM committed_operations WHERE operation_id = ?1",
                    [operation.to_string()],
                    |row| row.get(0),
                )
                .optional()?;
            let result = result
                .map(|result| workspace_operation_result(&result, manifest.workspace_id))
                .transpose()?;
            if result
                .as_ref()
                .is_some_and(|result| result["data"]["purged_history"] == true)
            {
                return Err(Error::new(
                    "OPERATION_PURGED",
                    "此操作的部分对象已从回收站永久清理",
                ));
            }
            Ok(result)
        })
    }
}

pub(crate) fn begin_operation(
    connection: &Connection,
    operation: Uuid,
    request_hash: &str,
) -> Result<()> {
    // History and import records can resolve their operation FK as they are inserted. The receipt
    // becomes visible to recovery and other clients only after the containing transaction commits.
    connection.execute(
        "INSERT INTO committed_operations (operation_id, request_hash, committed_at, result_json) VALUES (?1, ?2, ?3, '{}')",
        params![operation.to_string(), request_hash, now()],
    )?;
    Ok(())
}

fn workspace_operation_result(text: &str, workspace_id: Uuid) -> Result<Value> {
    let result: Value = serde_json::from_str(text)?;
    if result["workspace_id"] != json!(workspace_id) {
        return Err(Error::new("WORKSPACE_MISMATCH", "该历史操作属于另一工作区"));
    }
    Ok(result)
}

#[cfg(test)]
thread_local! {
    static FAILURE_POINT: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn inject_failure(point: &'static str) {
    FAILURE_POINT.set(Some(point));
}

pub(crate) fn failure_point(point: &str) -> Result<()> {
    #[cfg(test)]
    if FAILURE_POINT.get() == Some(point) {
        FAILURE_POINT.set(None);
        if matches!(point, "staged_body_storage_full" | "draft_storage_full") {
            return Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into());
        }
        return Err(Error::new("INJECTED_FAILURE", point));
    }
    let _ = point;
    Ok(())
}

use crate::archive::{BundleEntry, write_bundle};
use crate::batch::{Editor, NewRecord, ensure_active, into_fields};
use crate::domain::valid_hash;
use crate::journal::{Bytes, copy_new, file_digest, file_digest_observed};
use crate::paths::{durable_rename, is_reparse_point, valid_component};
use crate::records::{normalize, require_record, required_string};
use crate::{Error, Kind, Record, Result, Workspace};
use base64::Engine;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use uuid::Uuid;
use walkdir::WalkDir;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AttachmentAdd {
    pub paths: Vec<PathBuf>,
    pub owner_id: Option<Uuid>,
    pub expect_revision: Option<i64>,
    pub folder_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AssetInfo {
    pub sha256: String,
    pub size_bytes: i64,
    pub relative_path: String,
    pub availability: String,
    pub revision: i64,
}

pub(crate) fn asset_path(hash: &str) -> Result<String> {
    if !valid_hash(hash) {
        return Err(Error::new("INVALID_HASH", "附件散列不是规范的 SHA-256"));
    }
    Ok(format!("assets/sha256/{}/{hash}", &hash[..2]))
}

pub(crate) fn asset_by_hash(db: &Connection, hash: &str) -> Result<Option<AssetInfo>> {
    Ok(db.query_row(
        "SELECT sha256, size_bytes, path, availability, revision FROM asset_blobs WHERE sha256 = ?1",
        [hash],
        |row| Ok(AssetInfo {
            sha256: row.get(0)?,
            size_bytes: row.get(1)?,
            relative_path: row.get(2)?,
            availability: row.get(3)?,
            revision: row.get(4)?,
        }),
    ).optional()?)
}

pub(crate) fn inspect_asset(workspace: &Workspace, asset: AssetInfo) -> Result<AssetInfo> {
    inspect_asset_observed(workspace, asset, || Ok(()))
}

pub(crate) fn inspect_asset_observed(
    workspace: &Workspace,
    mut asset: AssetInfo,
    checkpoint: impl FnMut() -> Result<()>,
) -> Result<AssetInfo> {
    let required = asset_path(&asset.sha256)?;
    if asset.relative_path != required {
        return Err(Error::new("WORKSPACE_CORRUPT", "附件存储路径与散列不符"));
    }
    let path = workspace.resolve(&required)?;
    let syntactically_valid = asset.size_bytes >= 0 && asset.revision > 0;
    if !syntactically_valid {
        return Err(Error::new("WORKSPACE_CORRUPT", "附件大小或修订号无效"));
    }
    let actual = file_state_with(&path, |path| file_digest_observed(path, checkpoint))?;
    let expected = (asset.sha256.clone(), asset.size_bytes as u64);
    match (asset.availability.as_str(), actual) {
        ("available", Some(actual)) if actual == expected => {}
        ("pending", None) => {}
        ("pending", Some(actual)) if actual == expected => {}
        ("fault", _) => {}
        _ => asset.availability = "fault".into(),
    }
    Ok(asset)
}

pub(crate) fn file_state(path: &Path) -> Result<Option<(String, u64)>> {
    file_state_with(path, file_digest)
}

fn file_state_with(
    path: &Path,
    digest: impl FnOnce(&Path) -> Result<(String, u64)>,
) -> Result<Option<(String, u64)>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !is_reparse_point(&metadata) => {
            Ok(Some(digest(path)?))
        }
        Ok(_) => Err(Error::new("UNSAFE_PATH", "附件位置不是普通文件")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn register_asset(
    editor: &mut Editor<'_>,
    hash: &str,
    size: u64,
    input: Option<&Path>,
) -> Result<bool> {
    let path = asset_path(hash)?;
    let size_i64 =
        i64::try_from(size).map_err(|_| Error::new("FILE_TOO_LARGE", "附件大小超出存储范围"))?;
    let existing = asset_by_hash(editor.db, hash)?;
    if existing
        .as_ref()
        .is_some_and(|asset| asset.size_bytes != size_i64 || asset.relative_path != path)
    {
        return Err(Error::new(
            "ASSET_CONFLICT",
            "同一附件散列的字节数或路径不一致",
        ));
    }
    let actual_hash = editor.files.expected_hash(editor.workspace, &path)?;
    if let Some(input) = input {
        if file_state(input)?.as_ref() != Some(&(hash.to_owned(), size)) {
            return Err(Error::new(
                "ASSET_HASH_MISMATCH",
                "提供的附件与清单散列或大小不一致",
            ));
        }
    }
    let previous = existing.as_ref().map(|asset| asset.availability.as_str());
    if previous == Some("fault")
        || actual_hash.as_ref().is_some_and(|actual| actual != hash)
        || (previous == Some("available") && actual_hash.is_none())
    {
        if existing.is_some() && input.is_none() {
            return Ok(false);
        }
        return Err(
            Error::new("ASSET_FAULT", "附件存在文件故障，需要通过工作区修复处理")
                .with_details(json!({"sha256": hash, "path": path})),
        );
    }
    let next = if let Some(input) = input {
        if actual_hash.is_none() {
            editor.files.replace(
                path.clone(),
                None,
                hash.to_owned(),
                Bytes::File(input.to_path_buf()),
            )?;
        }
        "available"
    } else {
        previous.unwrap_or("pending")
    };
    // Newly staged files are covered by the journal. Existing bytes must still
    // match at commit when this operation reuses them.
    if next == "available" {
        editor
            .files
            .observe_unmodified(path.clone(), Some(hash.to_owned()));
    }
    if previous == Some(next) {
        return Ok(false);
    }
    editor.db.execute(
        "INSERT INTO asset_blobs (sha256, size_bytes, path, availability) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(sha256) DO UPDATE SET availability=excluded.availability, revision=asset_blobs.revision+1",
        params![hash, size_i64, path, next],
    )?;
    editor.db.execute(
        "INSERT INTO asset_history (operation_id, sha256, before_state, after_state) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(operation_id, sha256) DO UPDATE SET after_state=excluded.after_state",
        params![editor.operation.to_string(), hash, previous, next],
    )?;
    Ok(true)
}

pub(crate) fn info_for_attachment(
    workspace: &Workspace,
    db: &Connection,
    record: &Record,
) -> Result<AssetInfo> {
    if record.kind != Kind::Attachment || record.deleted_at.is_some() {
        return Err(Error::new("INVALID_INPUT", "请选择可用的附件记录"));
    }
    let hash = required_string(&record.fields, "sha256")?;
    let asset = asset_by_hash(db, hash)?
        .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "附件没有资产登记"))?;
    inspect_asset(workspace, asset)
}

fn association_extension(record: &Record, header: &[u8]) -> Option<String> {
    let extension = record.fields.get("extension").and_then(Value::as_str);
    if header.starts_with(b"%PDF-") {
        return Some("pdf".into());
    }
    if header.starts_with(b"MZ") || header.starts_with(b"#!") {
        return None;
    }
    let extension = extension?.to_ascii_lowercase();
    let valid = match extension.as_str() {
        "docx" | "xlsx" | "pptx" => header.starts_with(b"PK\x03\x04"),
        "parquet" => header.starts_with(b"PAR1"),
        "flac" => header.starts_with(b"fLaC"),
        "wav" => header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WAVE"),
        "mp4" => header.get(4..8) == Some(b"ftyp"),
        "csv" | "tsv" | "txt" | "md" | "json" | "log" => !header.contains(&0),
        _ => false,
    };
    valid.then_some(extension)
}

fn read_verified_preview_bytes(path: &Path, asset: &AssetInfo) -> Result<Vec<u8>> {
    // Preview callers limit the registered size before allocating the buffer.
    let size = asset.size_bytes as u64;
    let mut bytes = Vec::with_capacity(size as usize);
    fs::File::open(path)?
        .take(size + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size || crate::journal::digest(&bytes) != asset.sha256 {
        return Err(Error::new("ASSET_FAULT", "预览时附件字节发生变化"));
    }
    Ok(bytes)
}

impl Workspace {
    pub fn attachment_folders(&self, owner: Uuid) -> Result<Vec<Record>> {
        self.read(|db, _| {
            let item = require_record(db, owner)?;
            if !crate::domain::supports_attachments(item.kind) || item.deleted_at.is_some() {
                return Err(Error::new("INVALID_PARENT", "该对象不能查看附件目录"));
            }
            let mut statement = db.prepare_cached(
                "SELECT id FROM records WHERE kind='attachment_folder'
                AND deleted_at IS NULL AND json_extract(fields,'$.owner_id')=?1 ORDER BY id",
            )?;
            let rows = statement.query_map([owner.to_string()], |row| row.get::<_, String>(0))?;
            rows.map(|id| require_record(db, crate::diagnostics::parse_id(&id?)?))
                .collect()
        })
    }

    pub fn attachment_info(&self, id: Uuid) -> Result<AssetInfo> {
        self.read(|db, _| info_for_attachment(self, db, &require_record(db, id)?))
    }

    pub fn verified_attachment_location(&self, id: Uuid) -> Result<PathBuf> {
        self.read(|db, _| {
            let asset = info_for_attachment(self, db, &require_record(db, id)?)?;
            if asset.availability != "available" {
                return Err(Error::new("ASSET_UNAVAILABLE", "附件字节当前不可用"));
            }
            self.resolve(&asset.relative_path)
        })
    }

    pub fn verified_pdf_attachment(&self, id: Uuid) -> Result<Vec<u8>> {
        const MAX_BYTES: u64 = 64 * 1024 * 1024;
        self.read(|db, _| {
            let asset = info_for_attachment(self, db, &require_record(db, id)?)?;
            if asset.availability != "available" {
                return Err(Error::new("ASSET_UNAVAILABLE", "附件字节当前不可用"));
            }
            let size = asset.size_bytes as u64;
            if size > MAX_BYTES {
                return Err(Error::new(
                    "FILE_TOO_LARGE",
                    "PDF 超过 64 MiB，请使用系统程序打开",
                ));
            }
            let bytes = read_verified_preview_bytes(&self.resolve(&asset.relative_path)?, &asset)?;
            if !bytes.starts_with(b"%PDF-") {
                return Err(Error::new("INVALID_INPUT", "请选择 PDF 附件"));
            }
            Ok(bytes)
        })
    }

    pub fn attachment_preview(&self, id: Uuid) -> Result<Value> {
        self.read(|db,_|{
            let record=require_record(db,id)?;
            let asset=info_for_attachment(self,db,&record)?;
            if asset.availability!="available" {return Ok(json!({"format":asset.availability,"asset":asset}));}
            let source=self.resolve(&asset.relative_path)?;
            let mut file=fs::File::open(&source)?;
            let mut header=[0;16];
            let count=file.read(&mut header)?;
            let header=&header[..count];
            if header.starts_with(b"%PDF-") {
                return Ok(json!({"format":"pdf","size_bytes":asset.size_bytes,"system_open":true}));
            }
            let mime=if header.starts_with(b"\x89PNG\r\n\x1a\n"){Some("image/png")}
                else if header.starts_with(b"\xff\xd8\xff"){Some("image/jpeg")}
                else if header.starts_with(b"GIF87a")||header.starts_with(b"GIF89a"){Some("image/gif")}
                else if header.len()>=12&&header.starts_with(b"RIFF")&&&header[8..12]==b"WEBP"{Some("image/webp")}
                else{None};
            if let Some(mime)=mime.filter(|_|asset.size_bytes<=8*1024*1024){
                let bytes=read_verified_preview_bytes(&source,&asset)?;
                let encoded=base64::engine::general_purpose::STANDARD.encode(bytes);
                return Ok(json!({"format":"image","data_url":format!("data:{mime};base64,{encoded}"),"size_bytes":asset.size_bytes}));
            }
            let ext=record.fields.get("extension").and_then(Value::as_str).unwrap_or_default();
            if asset.size_bytes<=2*1024*1024 && matches!(ext,"md"|"txt"|"csv"|"tsv"|"json"|"xml"|"toml"|"yaml"|"yml"|"log"|"rst"|"py"|"js"|"rs"|"c"|"tex"){
                let bytes=read_verified_preview_bytes(&source,&asset)?;
                if let Ok(text)=String::from_utf8(bytes){return Ok(json!({"format":"text","text":text,"size_bytes":asset.size_bytes}));}
            }
            Ok(json!({"format":"other","size_bytes":asset.size_bytes,"system_open":association_extension(&record, header).is_some()}))
        })
    }

    pub fn associated_attachment_copy(&self, id: Uuid) -> Result<PathBuf> {
        self.read(|db, _| {
            let record = require_record(db, id)?;
            let asset = info_for_attachment(self, db, &record)?;
            if asset.availability != "available" {
                return Err(Error::new("ASSET_UNAVAILABLE", "附件字节当前不可用"));
            }
            let source = self.resolve(&asset.relative_path)?;
            let mut header = [0; 16];
            let count = fs::File::open(&source)?.read(&mut header)?;
            let extension = association_extension(&record, &header[..count]).ok_or_else(|| {
                Error::new(
                    "ATTACHMENT_OPEN_UNSUPPORTED",
                    "此附件类型请另存后使用所需程序查看",
                )
            })?;
            let folder = self.resolve(".workspace/cache/open")?;
            fs::create_dir_all(&folder)?;
            let path = folder.join(format!("{}.{extension}", asset.sha256));
            let expected = (asset.sha256, asset.size_bytes as u64);
            if file_state(&path)?.is_none() {
                let temporary = tempfile::tempdir_in(&folder)?;
                let scratch = temporary.path().join("attachment.copying");
                copy_new(&source, &scratch)?;
                if file_digest(&scratch)? != expected {
                    return Err(Error::new("ASSET_FAULT", "复制文件时原附件字节发生变化"));
                }
                if let Err(error) = durable_rename(&scratch, &path, false) {
                    if file_state(&path)?.as_ref() != Some(&expected) {
                        return Err(error);
                    }
                }
            }
            if file_state(&path)?.as_ref() != Some(&expected) {
                return Err(Error::new(
                    "ASSET_FAULT",
                    "用于打开的附件副本已变化，请使用另存",
                ));
            }
            Ok(path)
        })
    }

    pub fn add_attachments(&self, operation: Uuid, selection: AttachmentAdd) -> Result<Value> {
        if selection.paths.is_empty() {
            return Err(Error::new("INVALID_INPUT", "请选择附件文件或文件夹"));
        }
        self.write_transaction(operation, &json!({"attachment_add": selection}), |db, files| {
            let mut editor = Editor::new(self, db, files, operation, "manual");
            let owner = selection.owner_id.map(|id| {
                if let Some(expected) = selection.expect_revision {
                    editor.check_baseline(id, expected)
                } else {
                    require_record(db, id)
                }
            }).transpose()?;
            let mut imported = Vec::new();
            for selected in &selection.paths {
                let metadata = fs::symlink_metadata(selected)?;
                if is_reparse_point(&metadata) {
                    return Err(Error::new("UNSAFE_PATH", "附件来源不能为重解析点或符号链接"));
                }
                let selected = selected.canonicalize()?;
                if metadata.is_file() {
                    imported.push(add_file(&mut editor, &selected, owner.as_ref(), selection.folder_id)?);
                } else if metadata.is_dir() {
                    let owner = owner.as_ref().ok_or_else(|| Error::new("INVALID_INPUT", "导入目录需要指定所属对象"))?;
                    if self.root().starts_with(&selected) || selected.starts_with(self.root()) {
                        return Err(Error::new("INVALID_INPUT", "请选择工作区之外的附件目录"));
                    }
                    let mut folders = HashMap::new();
                    for entry in WalkDir::new(&selected).follow_links(false).sort_by_file_name() {
                        let entry = entry.map_err(|error| Error::new("IO_ERROR", error.to_string()))?;
                        let path = entry.path();
                        let metadata = fs::symlink_metadata(path)?;
                        if is_reparse_point(&metadata) {
                            return Err(Error::new("UNSAFE_PATH", "附件目录包含重解析点或符号链接"));
                        }
                        let parent = path.parent().and_then(|path| folders.get(path)).copied().or(selection.folder_id);
                        if metadata.is_file() {
                            imported.push(add_file(&mut editor, path, Some(owner), parent)?);
                        } else if metadata.is_dir() {
                            let title = filename(path)?;
                            let folder = editor.create(NewRecord {
                                kind: Kind::AttachmentFolder, id: Uuid::new_v4(), instantiate: false,
                                fields: into_fields(json!({
                                    "title": title, "owner_id": owner.id, "owner_type": owner.kind,
                                    "parent_folder_id": parent,
                                }))?, body: None,
                            })?;
                            folders.insert(path.to_path_buf(), folder.id);
                        } else {
                            return Err(Error::new("UNSAFE_PATH", "附件目录含有不受支持的文件类型"));
                        }
                    }
                } else {
                    return Err(Error::new("UNSAFE_PATH", "附件来源不是普通文件或目录"));
                }
            }
            let changes = editor.finish()?;
            Ok((!changes.is_empty(), json!({"results": imported, "changes": changes})))
        })
    }

    pub fn export_attachment(&self, id: Uuid, output: &Path) -> Result<AssetInfo> {
        self.read(|db, _| {
            let asset = info_for_attachment(self, db, &require_record(db, id)?)?;
            if asset.availability != "available" {
                return Err(Error::new("ASSET_UNAVAILABLE", "附件字节当前不可用")
                    .with_details(json!(asset)));
            }
            let output = outside_workspace(self, output)?;
            let temporary = output.with_file_name(format!(".researchatlas-{}.tmp", Uuid::new_v4()));
            let written = (|| {
                copy_new(&self.resolve(&asset.relative_path)?, &temporary)?;
                if file_digest(&temporary)? != (asset.sha256.clone(), asset.size_bytes as u64) {
                    return Err(Error::new("ASSET_HASH_MISMATCH", "导出字节校验失败"));
                }
                durable_rename(&temporary, &output, false)
            })();
            if written.is_err() {
                let _ = fs::remove_file(temporary);
            }
            written?;
            Ok(asset)
        })
    }

    pub fn attachment_export_filename(&self, id: Uuid) -> Result<String> {
        self.read(|db, _| {
            let record = require_record(db, id)?;
            ensure_active(&record)?;
            if record.kind != Kind::Attachment {
                return Err(Error::new("INVALID_INPUT", "请选择附件记录"));
            }
            Ok(attachment_export_name(
                &record,
                record.title(),
                &mut HashSet::new(),
            ))
        })
    }

    pub fn export_attachment_links(
        &self,
        owner: Uuid,
        links: Vec<Uuid>,
        output: &Path,
    ) -> Result<Value> {
        if links.is_empty() {
            return Err(Error::new("INVALID_INPUT", "请选择要另存的附件"));
        }
        let output = outside_workspace(self, output)?;
        self.read(|db, _| {
            let owner_record = require_record(db, owner)?;
            ensure_active(&owner_record)?;
            if !crate::domain::supports_attachments(owner_record.kind) {
                return Err(Error::new("INVALID_PARENT", "该对象不能拥有附件"));
            }
            let mut seen = HashSet::new();
            let mut names = HashSet::new();
            let mut entries = Vec::new();
            let mut bytes = 0u64;
            for id in links.into_iter().filter(|id| seen.insert(*id)) {
                let link = require_record(db, id)?;
                ensure_active(&link)?;
                if link.kind != Kind::Relation
                    || link.scope_id != Some(owner)
                    || link.fields.get("relation_type").and_then(Value::as_str)
                        != Some("attachment_link")
                {
                    return Err(Error::new("INVALID_TARGET", "选中项不属于当前对象的附件")
                        .with_details(json!({"id":id,"owner_id":owner})));
                }
                let record =
                    require_record(db, crate::records::required_id(&link.fields, "to_id")?)?;
                let asset = info_for_attachment(self, db, &record)?;
                if asset.availability != "available" {
                    return Err(Error::new("ASSET_UNAVAILABLE", "所选附件字节当前不可用")
                        .with_details(
                            json!({"attachment_id":record.id,"availability":asset.availability}),
                        ));
                }
                let display = link
                    .fields
                    .get("display_name_override")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| record.title());
                let name = attachment_export_name(&record, display, &mut names);
                let entry = BundleEntry::file(
                    name,
                    self.resolve(&asset.relative_path)?,
                    asset.sha256,
                    asset.size_bytes as u64,
                )?;
                bytes = bytes
                    .checked_add(entry.size)
                    .ok_or_else(|| Error::new("INVALID_EXPORT", "附件总字节数超出支持范围"))?;
                entries.push(entry);
            }
            write_bundle(&entries, &output, true, bytes)?;
            Ok(json!({"path":output,"format":"attachments","records":entries.len(),"bytes":bytes}))
        })
    }
}

fn attachment_export_name(record: &Record, title: &str, used: &mut HashSet<String>) -> String {
    let ext = record
        .fields
        .get("extension")
        .and_then(Value::as_str)
        .filter(|extension| {
            !extension.is_empty()
                && extension.len() <= 16
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        });
    let stem = match (ext, title.rsplit_once('.')) {
        (Some(ext), Some((stem, suffix))) if ext.eq_ignore_ascii_case(suffix) => stem,
        _ => title,
    };
    let cleaned: String = stem
        .chars()
        .take(96)
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    let mut stem = cleaned.trim_matches([' ', '.']).to_owned();
    if stem.is_empty() {
        stem = "附件".into();
    } else if !valid_component(&stem) {
        stem.insert(0, '_');
    }
    let extension = ext.map_or(String::new(), |ext| format!(".{ext}"));
    let original = format!("{stem}{extension}");
    if used.insert(normalize(&original)) {
        return original;
    }
    let mut number = 2u64;
    loop {
        let alternate = format!("{stem} ({number}){extension}");
        if used.insert(normalize(&alternate)) {
            return alternate;
        }
        number += 1;
    }
}

fn add_file(
    editor: &mut Editor<'_>,
    file: &Path,
    owner: Option<&Record>,
    folder_id: Option<Uuid>,
) -> Result<Record> {
    let (sha256, size_bytes) = file_digest(file)?;
    register_asset(editor, &sha256, size_bytes, Some(file))?;
    let display = filename(file)?;
    let extension = file
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_lowercase);
    let record = editor.create(NewRecord {
        kind: Kind::Attachment,
        id: Uuid::new_v4(),
        instantiate: false,
        body: None,
        fields: into_fields(json!({
            "sha256": sha256, "size_bytes": size_bytes,
            "display_name": display, "original_name": display, "extension": extension,
        }))?,
    })?;
    if let Some(owner) = owner {
        editor.create(NewRecord {
            kind: Kind::Relation,
            id: Uuid::new_v4(),
            instantiate: false,
            body: None,
            fields: into_fields(json!({
                "relation_type": "attachment_link", "from_id": owner.id, "from_type": owner.kind,
                "to_id": record.id, "to_type": record.kind, "folder_id": folder_id,
            }))?,
        })?;
    }
    Ok(record)
}

pub(crate) fn filename(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| Error::new("INVALID_INPUT", "无法读取有效的文件名"))
}

pub(crate) fn outside_workspace(workspace: &Workspace, path: &Path) -> Result<PathBuf> {
    let name = filename(path)?;
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let result = parent.canonicalize()?.join(name);
    if result.starts_with(workspace.root()) && !result.starts_with(workspace.resolve("exports")?) {
        return Err(Error::new(
            "INVALID_OUTPUT_PATH",
            "请选择工作区外或 exports 子目录中的输出位置",
        ));
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExportFormat, ExportRequest, ExportScope, ImportRequest, RecordQuery};

    #[test]
    fn attaching_shared_bytes_rechecks_the_existing_file_before_commit() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = Workspace::create(temp.path().join("workspace"), "共享附件校验").unwrap();
        let first = temp.path().join("原文件.txt");
        let renamed = temp.path().join("改名后的相同文件.txt");
        let content = b"shared attachment";
        fs::write(&first, content).unwrap();
        fs::write(&renamed, content).unwrap();
        let added = workspace
            .add_attachments(
                Uuid::new_v4(),
                AttachmentAdd {
                    paths: vec![first, renamed.clone()],
                    owner_id: None,
                    expect_revision: None,
                    folder_id: None,
                },
            )
            .unwrap();
        let records = added["data"]["results"].as_array().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(
            records[0]["fields"]["sha256"],
            records[1]["fields"]["sha256"]
        );
        let hash = records[0]["fields"]["sha256"].as_str().unwrap();
        let stored = workspace.resolve(&asset_path(hash).unwrap()).unwrap();
        assert_eq!(fs::read(&stored).unwrap(), content);

        let revision = workspace.info().unwrap().workspace_revision;
        let operation = Uuid::new_v4();
        let later = workspace.write_transaction(
            operation,
            &json!({"test":"reuse changed asset"}),
            |db, files| {
                let mut editor = Editor::new(&workspace, db, files, operation, "manual");
                add_file(&mut editor, &renamed, None, None)?;
                let changes = editor.finish()?;
                fs::write(&stored, b"external change")?;
                Ok((true, json!({"changes":changes})))
            },
        );
        assert_eq!(later.unwrap_err().code, "BODY_CONFLICT");
        assert!(workspace.operation_status(operation).unwrap().is_none());
        assert_eq!(workspace.info().unwrap().workspace_revision, revision);
        assert_eq!(
            workspace
                .list_records(RecordQuery {
                    kind: Some(Kind::Attachment),
                    ..Default::default()
                })
                .unwrap()
                .items
                .len(),
            2
        );
        assert_eq!(fs::read(stored).unwrap(), b"external change");
    }

    #[test]
    fn interrupted_cross_direction_completion_keeps_shared_asset_state_consistent() {
        let temp = tempfile::tempdir().unwrap();
        let original = Workspace::create(temp.path().join("共享资料来源"), "附件一致性").unwrap();
        let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/v0.1.4/examples/方向快照往返示例");
        let options = |path: &Path| -> ImportRequest {
            serde_json::from_value(
                json!({"path":path,"adopt_current_evaluation":true,"adopt_content_template":true}),
            )
            .unwrap()
        };
        let commit = |workspace: &Workspace, input: ImportRequest| {
            let plan = workspace.preview_import(input.clone()).unwrap()["plan"]
                .as_str()
                .unwrap()
                .to_owned();
            workspace.apply_import(Uuid::new_v4(), input, plan).unwrap();
        };
        commit(&original, options(&sample));
        let list = |workspace: &Workspace, kind: Kind| {
            workspace
                .list_records(RecordQuery {
                    kind: Some(kind),
                    ..Default::default()
                })
                .unwrap()
                .items
        };
        let earlier_direction = list(&original, Kind::Category).remove(0);
        let earlier_attachment = list(&original, Kind::Attachment).remove(0);
        let available = original.attachment_info(earlier_attachment.id).unwrap();
        let pending = temp.path().join("省略附件字节.zip");
        original
            .export_data(ExportRequest {
                path: pending.clone(),
                format: ExportFormat::Zip,
                scope: ExportScope {
                    roots: vec![earlier_direction.id],
                    asset_bytes: false,
                    ..Default::default()
                },
                limits: Default::default(),
            })
            .unwrap();

        let direction = Uuid::new_v4();
        original
            .apply_batch(
                Uuid::new_v4(),
                json!({"operations":[{"action":"create","id":direction,"kind":"category",
            "fields":{"role":"direction","title":"补齐资料的另一方向"}}]}),
            )
            .unwrap();
        let byte_file = sample.join("assets/example.txt");
        original
            .add_attachments(
                Uuid::new_v4(),
                AttachmentAdd {
                    paths: vec![byte_file.clone()],
                    owner_id: Some(direction),
                    expect_revision: None,
                    folder_id: None,
                },
            )
            .unwrap();
        let newcomer = list(&original, Kind::Relation)
            .into_iter()
            .find(|link| link.scope_id == Some(direction))
            .unwrap();
        let later_attachment = newcomer.identifier("to_id").unwrap().unwrap();
        assert_ne!(earlier_attachment.id, later_attachment);
        let supply = temp.path().join("补齐字节.zip");
        original
            .export_data(ExportRequest {
                path: supply.clone(),
                format: ExportFormat::Zip,
                scope: ExportScope {
                    roots: vec![direction],
                    ..Default::default()
                },
                limits: Default::default(),
            })
            .unwrap();
        for (phase, backed) in [
            ("journal_first_file", false),
            ("before_database_commit", false),
            ("after_database_commit", true),
        ] {
            let root = temp.path().join(phase);
            let target = Workspace::create(&root, "目标附件回写").unwrap();
            commit(&target, options(&pending));
            let earlier = target.record(earlier_direction.id).unwrap();
            let asset_path = target.root().join(&available.relative_path);
            assert_eq!(
                target
                    .attachment_info(earlier_attachment.id)
                    .unwrap()
                    .availability,
                "pending"
            );
            assert!(!asset_path.exists());
            let input = options(&supply);
            let plan = target.preview_import(input.clone()).unwrap()["plan"]
                .as_str()
                .unwrap()
                .to_owned();
            let operation = Uuid::new_v4();
            crate::journal::inject_failure(phase);
            assert_eq!(
                target
                    .apply_import(operation, input.clone(), plan.clone())
                    .unwrap_err()
                    .code,
                "INJECTED_FAILURE"
            );
            let target = Workspace::open(&root).unwrap();
            assert_eq!(
                target
                    .attachment_info(earlier_attachment.id)
                    .unwrap()
                    .availability,
                if backed { "available" } else { "pending" }
            );
            assert_eq!(asset_path.exists(), backed);
            assert_eq!(
                target.operation_status(operation).unwrap().is_some(),
                backed
            );
            assert!(target.doctor().unwrap().healthy);
            let result = target
                .apply_import(operation, input.clone(), plan.clone())
                .unwrap();
            assert_eq!(target.apply_import(operation, input, plan).unwrap(), result);
            assert_eq!(target.record(earlier_direction.id).unwrap(), earlier);
            let asset = target.attachment_info(earlier_attachment.id).unwrap();
            assert_eq!(asset, target.attachment_info(later_attachment).unwrap());
            assert_eq!(asset.availability, "available");
            assert_eq!(
                file_digest(&asset_path).unwrap(),
                file_digest(&byte_file).unwrap()
            );
            assert!(target.doctor().unwrap().healthy);
        }
    }
}

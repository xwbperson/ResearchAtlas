use crate::batch::BodyBaseline;
use crate::domain::valid_hash;
use crate::import::{ImportObserver, progress};
use crate::journal::{digest, file_digest};
use crate::paths::{is_reparse_point, path_below, valid_component};
use crate::{Error, Fields, Kind, Result, Workspace};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;
use walkdir::WalkDir;
use zip::ZipArchive;

const GIB: u64 = 1 << 30;
pub(crate) const MANIFEST_BYTES: u64 = 128 << 20;
pub(crate) const RECORDS_BYTES: u64 = 512 << 20;
pub(crate) const BODY_BYTES: u64 = 64 << 20;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PackageLimits {
    pub entries: u64,
    pub single_bytes: u64,
    pub total_bytes: u64,
    pub compression_ratio: u64,
    pub records: usize,
}

impl Default for PackageLimits {
    fn default() -> Self {
        Self {
            entries: 250_000,
            single_bytes: 2 * GIB,
            total_bytes: 10 * GIB,
            compression_ratio: 1000,
            records: 250_000,
        }
    }
}

impl PackageLimits {
    pub(crate) fn verify(&self) -> Result<()> {
        if self.entries == 0
            || self.entries > 1_000_000
            || self.single_bytes == 0
            || self.single_bytes > 32 * GIB
            || self.total_bytes == 0
            || self.total_bytes > 100 * GIB
            || !(1..=20_000).contains(&self.compression_ratio)
            || !(1..=1_000_000).contains(&self.records)
        {
            return Err(Error::new("INVALID_LIMITS", "数据包限额超出支持范围"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum WireRef {
    Local { local: String },
    Id { id: Uuid },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PackageType {
    WorkspaceExchange,
    Field,
    Direction,
    Topic,
    Update,
    Selection,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangeManifest {
    pub(crate) format: String,
    pub(crate) schema_version: String,
    pub(crate) package_id: Uuid,
    pub(crate) package_type: PackageType,
    pub(crate) title: String,
    pub(crate) created_at: String,
    pub(crate) source: ExchangeSource,
    pub(crate) source_workspace_id: Option<Uuid>,
    pub(crate) roots: Vec<WireRef>,
    pub(crate) target_hint: Option<Value>,
    pub(crate) records_file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) files: Option<Vec<FileDeclaration>>,
    #[serde(default)]
    pub(crate) omitted: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct ExchangeSource {
    pub(crate) kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) task_id: Option<Uuid>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileDeclaration {
    pub(crate) path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) size_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Operation {
    Create,
    Snapshot,
    Update,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangeRecord {
    pub(crate) record_key: String,
    pub(crate) kind: String,
    pub(crate) op: Operation,
    pub(crate) id: Option<Uuid>,
    pub(crate) expect_revision: Option<i64>,
    #[serde(default)]
    pub(crate) expect_body_hash: BodyBaseline,
    pub(crate) body: Option<String>,
    pub(crate) fields: Fields,
    #[serde(default)]
    pub(crate) provenance: Option<Value>,
}

impl ExchangeRecord {
    pub(crate) fn entity_kind(&self) -> Result<Kind> {
        serde_json::from_value(json!(self.kind))
            .map_err(|_| format_error(format!("记录 {} 的对象类型无效", self.record_key)))
    }

    pub(crate) fn reference(&self, field: &str) -> Result<Option<WireRef>> {
        parse_ref(self.fields.get(field))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordsFile {
    records: Vec<ExchangeRecord>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonPackage {
    manifest: ExchangeManifest,
    records: Vec<ExchangeRecord>,
}

#[derive(Clone, Debug)]
struct PackageFile {
    hash: String,
    size: u64,
}

pub(crate) struct Package {
    pub(crate) manifest: ExchangeManifest,
    pub(crate) records: Vec<ExchangeRecord>,
    pub(crate) fingerprint: String,
    pub(crate) total_bytes: u64,
    pub(crate) entries: usize,
    entries_by_name: BTreeMap<String, PackageFile>,
    root: PathBuf,
    _stage: Option<tempfile::TempDir>,
}

impl Package {
    pub(crate) fn from_bibliography(
        format: &str,
        fingerprint: String,
        bytes: u64,
        fields: Vec<Fields>,
    ) -> Result<Self> {
        let records: Vec<_> = fields
            .into_iter()
            .enumerate()
            .map(|(index, fields)| ExchangeRecord {
                record_key: format!("reference_{}", index + 1),
                kind: "reference".into(),
                op: Operation::Create,
                id: None,
                expect_revision: None,
                expect_body_hash: BodyBaseline::default(),
                body: None,
                fields,
                provenance: None,
            })
            .collect();
        let manifest = ExchangeManifest {
            format: "research-topic-package".into(),
            schema_version: "1.0".into(),
            package_id: crate::journal::derived_uuid(&[
                b"bibliography",
                format.as_bytes(),
                fingerprint.as_bytes(),
            ]),
            package_type: PackageType::Selection,
            title: "文献元数据".into(),
            created_at: crate::workspace::now(),
            source: ExchangeSource {
                kind: format.into(),
                note: None,
                task_id: None,
            },
            source_workspace_id: None,
            roots: records
                .iter()
                .map(|row| WireRef::Local {
                    local: row.record_key.clone(),
                })
                .collect(),
            target_hint: None,
            records_file: "records.json".into(),
            files: None,
            omitted: Vec::new(),
        };
        validate_records(&manifest, &records, &PackageLimits::default())?;
        Ok(Self {
            manifest,
            records,
            fingerprint,
            total_bytes: bytes,
            entries: 1,
            entries_by_name: BTreeMap::new(),
            root: PathBuf::new(),
            _stage: None,
        })
    }

    pub(crate) fn contains_file(&self, name: &str) -> bool {
        self.entries_by_name.contains_key(name)
    }

    pub(crate) fn has_nonempty_body(&self, record: &ExchangeRecord) -> bool {
        record.body.as_ref().is_some_and(|body| !body.is_empty())
            || record
                .fields
                .get("body_file")
                .and_then(Value::as_str)
                .and_then(|name| self.entries_by_name.get(name))
                .is_some_and(|entry| entry.size > 0)
    }
    pub(crate) fn load(workspace: &Workspace, path: &Path, limits: &PackageLimits) -> Result<Self> {
        Self::load_observed(workspace, path, limits, None)
    }

    pub(crate) fn load_observed(
        workspace: &Workspace,
        path: &Path,
        limits: &PackageLimits,
        observer: Option<&ImportObserver<'_>>,
    ) -> Result<Self> {
        limits.verify()?;
        progress(observer, "loading", 0, 0)?;
        let metadata = fs::symlink_metadata(path)?;
        if is_reparse_point(&metadata) {
            return Err(Error::new(
                "UNSAFE_PATH",
                "请选择普通 JSON、ZIP 文件或目录作为数据包",
            ));
        }
        if metadata.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            return Self::load_json(
                path,
                PathBuf::new(),
                None,
                BTreeMap::new(),
                1,
                metadata.len(),
                limits,
                observer,
            );
        }
        let (root, stage) = if metadata.is_dir() {
            (path.canonicalize()?, None)
        } else if metadata.is_file() {
            let stage = tempfile::Builder::new()
                .prefix("exchange-")
                .tempdir_in(workspace.resolve(".workspace/cache")?)?;
            unpack_zip_observed(path, stage.path(), limits, observer)?;
            (stage.path().canonicalize()?, Some(stage))
        } else {
            return Err(Error::new("UNSAFE_PATH", "数据包不是普通文件或目录"));
        };
        let (entries_by_name, entries, total_bytes) = list_files(&root, limits, observer)?;
        if entries_by_name.contains_key("package.json") {
            if entries_by_name.contains_key("manifest.json")
                || entries_by_name.contains_key("records.json")
            {
                return Err(format_error(
                    "请在数据包中使用一份 package.json 或一组 manifest.json 和 records.json",
                ));
            }
            let path = path_below(&root, "package.json")?;
            return Self::load_json(
                &path,
                root,
                stage,
                entries_by_name,
                entries,
                total_bytes,
                limits,
                observer,
            );
        }
        let manifest_path = path_below(&root, "manifest.json")?;
        let source: Value = read_json(
            &manifest_path,
            MANIFEST_BYTES.min(limits.single_bytes),
            entries_by_name.get("manifest.json"),
            observer,
        )?;
        let manifest: ExchangeManifest = serde_json::from_value(source.clone())
            .map_err(|error| format_error(format!("manifest.json：{error}")))?;
        validate_manifest(&manifest)?;
        let records_path = path_below(&root, &manifest.records_file)?;
        let records_source: RecordsFile = read_json(
            &records_path,
            RECORDS_BYTES.min(limits.single_bytes),
            entries_by_name.get(&manifest.records_file),
            observer,
        )?;
        validate_records_observed(&manifest, &records_source.records, limits, observer)?;
        validate_files(
            &manifest,
            &records_source.records,
            &entries_by_name,
            false,
            observer,
        )?;
        progress(observer, "decoding", 0, 0)?;
        let content = entries_by_name
            .iter()
            .filter(|(name, _)| name.as_str() != "manifest.json")
            .map(|(path, file)| (path, &file.hash, file.size))
            .collect::<Vec<_>>();
        let fingerprint = digest(&serde_json::to_vec(
            &json!({"manifest": source, "files": content}),
        )?);
        progress(observer, "decoding", 0, 0)?;
        Ok(Self {
            manifest,
            records: records_source.records,
            fingerprint,
            entries,
            total_bytes,
            entries_by_name,
            root,
            _stage: stage,
        })
    }

    fn load_json(
        path: &Path,
        root: PathBuf,
        stage: Option<tempfile::TempDir>,
        mut entries_by_name: BTreeMap<String, PackageFile>,
        entries: usize,
        total_bytes: u64,
        limits: &PackageLimits,
        observer: Option<&ImportObserver<'_>>,
    ) -> Result<Self> {
        let source: Value = read_json(
            path,
            RECORDS_BYTES
                .min(limits.single_bytes)
                .min(limits.total_bytes),
            entries_by_name.get("package.json"),
            observer,
        )?;
        entries_by_name.remove("package.json");
        let content = entries_by_name
            .iter()
            .map(|(path, file)| (path, &file.hash, file.size))
            .collect::<Vec<_>>();
        progress(observer, "decoding", 0, 0)?;
        let fingerprint = digest(&serde_json::to_vec(&(&source, &content))?);
        progress(observer, "decoding", 0, 0)?;
        let JsonPackage { manifest, records } = serde_json::from_value(source)
            .map_err(|error| format_error(format!("单文件数据包：{error}")))?;
        progress(observer, "decoding", 0, 0)?;
        validate_manifest(&manifest)?;
        validate_records_observed(&manifest, &records, limits, observer)?;
        validate_files(&manifest, &records, &entries_by_name, true, observer)?;
        Ok(Self {
            manifest,
            records,
            fingerprint,
            total_bytes,
            entries,
            entries_by_name,
            root,
            _stage: stage,
        })
    }

    pub(crate) fn file(&self, name: &str) -> Result<PathBuf> {
        if !self.entries_by_name.contains_key(name) {
            return Err(format_error(format!("数据包未包含 {name}")));
        }
        path_below(&self.root, name)
    }

    pub(crate) fn attachment_fields(&self, record: &ExchangeRecord) -> Result<Fields> {
        let mut fields = record.fields.clone();
        let Some(name) = fields.get("asset_file").and_then(Value::as_str) else {
            return Ok(fields);
        };
        let file = self
            .entries_by_name
            .get(name)
            .ok_or_else(|| format_error(format!("数据包未携带文件 {name}")))?;
        let hash = json!(file.hash);
        let size = json!(file.size);
        if fields.get("sha256").is_some_and(|value| value != &hash)
            || fields.get("size_bytes").is_some_and(|value| value != &size)
        {
            return Err(Error::new(
                "ASSET_HASH_MISMATCH",
                "附件的 SHA-256 或字节数与实际文件不符",
            )
            .with_details(json!({"record_key":record.record_key,"path":name})));
        }
        fields.insert("sha256".into(), hash);
        fields.insert("size_bytes".into(), size);
        Ok(fields)
    }

    pub(crate) fn markdown(&self, name: &str) -> Result<String> {
        let path = self.file(name)?;
        let entry = self
            .entries_by_name
            .get(name)
            .ok_or_else(|| format_error("正文清单缺失"))?;
        check_decoded_size(name, entry.size, BODY_BYTES)?;
        let bytes = fs::read(path)?;
        if digest(&bytes) != entry.hash || bytes.len() as u64 != entry.size {
            return Err(Error::new("PACKAGE_CHANGED", "数据包正文在读取期间变化"));
        }
        let body = String::from_utf8(bytes)
            .map_err(|_| Error::new("INVALID_UTF8", format!("{name} 不是 UTF-8 Markdown")))?;
        Ok(body)
    }

    pub(crate) fn record_body(&self, record: &ExchangeRecord) -> Result<Option<String>> {
        if let Some(body) = &record.body {
            return Ok(Some(body.clone()));
        }
        record
            .fields
            .get("body_file")
            .and_then(Value::as_str)
            .map(|path| self.markdown(path))
            .transpose()
    }

    pub(crate) fn has_update(&self) -> bool {
        self.manifest.package_type == PackageType::Update
            || self
                .records
                .iter()
                .any(|record| record.op == Operation::Update)
    }

    pub(crate) fn only_create(&self) -> bool {
        self.manifest.package_type != PackageType::Update
            && self
                .records
                .iter()
                .all(|record| record.op == Operation::Create)
    }

    pub(crate) fn topic_import_roots(&self) -> Option<HashSet<&str>> {
        if !matches!(
            self.manifest.package_type,
            PackageType::Topic | PackageType::Selection
        ) || !self.only_create()
            || self.manifest.source.task_id.is_some()
            || self
                .records
                .iter()
                .any(|row| matches!(row.kind.as_str(), "category" | "prompt"))
        {
            return None;
        }
        self.exact_roots(self.records.iter().filter(|row| row.kind == "topic"))
    }

    pub(crate) fn supports_prompt_import(&self) -> bool {
        matches!(
            self.manifest.package_type,
            PackageType::Selection | PackageType::WorkspaceExchange
        ) && self.manifest.source.task_id.is_none()
            && self.records.iter().all(|row| {
                row.kind == "prompt" && matches!(row.op, Operation::Create | Operation::Snapshot)
            })
            && self.exact_roots(self.records.iter()).is_some()
    }

    fn exact_roots<'a>(
        &self,
        records: impl Iterator<Item = &'a ExchangeRecord> + Clone,
    ) -> Option<HashSet<&'a str>> {
        let by_key: HashSet<_> = records.clone().map(|row| row.record_key.as_str()).collect();
        let by_id: BTreeMap<_, _> = records
            .filter_map(|row| row.id.map(|id| (id, row.record_key.as_str())))
            .collect();
        let roots: HashSet<_> = self
            .manifest
            .roots
            .iter()
            .map(|reference| match reference {
                WireRef::Local { local } => by_key.get(local.as_str()).copied(),
                WireRef::Id { id } => by_id.get(id).copied(),
            })
            .collect::<Option<_>>()?;
        (!roots.is_empty() && roots == by_key && roots.len() == self.manifest.roots.len())
            .then_some(roots)
    }
}

pub(crate) fn parse_ref(value: Option<&Value>) -> Result<Option<WireRef>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|_| format_error("对象引用必须且只能提供 local 或 id")),
    }
}

pub(crate) fn format_error(message: impl Into<String>) -> Error {
    Error::new("INVALID_PACKAGE", message)
}

fn byte_progress(
    observer: Option<&ImportObserver<'_>>,
    stage: &'static str,
    processed: u64,
    total: u64,
) -> Result<()> {
    progress(
        observer,
        stage,
        usize::try_from(processed).unwrap_or(usize::MAX),
        usize::try_from(total).unwrap_or(usize::MAX),
    )
}

fn read_json<T: serde::de::DeserializeOwned>(
    path: &Path,
    limit: u64,
    expected: Option<&PackageFile>,
    observer: Option<&ImportObserver<'_>>,
) -> Result<T> {
    use sha2::{Digest, Sha256};
    let input = File::open(path)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let size = input.metadata()?.len();
    check_decoded_size(&name, size, limit)?;
    let mut stream = BufReader::new(input).take(limit.saturating_add(1));
    let mut bytes = Vec::new();
    let mut buffer = vec![0; 128 * 1024];
    let mut hasher = expected.map(|_| Sha256::new());
    byte_progress(observer, "reading_json", 0, size)?;
    loop {
        let read = match stream.read(&mut buffer) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                byte_progress(
                    observer,
                    "reading_json",
                    (bytes.len() as u64).min(size),
                    size,
                )?;
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read]);
        if let Some(hasher) = &mut hasher {
            hasher.update(&buffer[..read]);
        }
        byte_progress(
            observer,
            "reading_json",
            (bytes.len() as u64).min(size),
            size,
        )?;
    }
    check_decoded_size(&name, bytes.len() as u64, limit)?;
    let actual_hash = hasher.map(|hasher| format!("{:x}", hasher.finalize()));
    if bytes.len() as u64 != size
        || expected.is_some_and(|file| {
            file.size != bytes.len() as u64 || Some(&file.hash) != actual_hash.as_ref()
        })
    {
        return Err(Error::new(
            "PACKAGE_CHANGED",
            "数据包文件在校验后发生变化，请重新选择",
        ));
    }
    progress(observer, "decoding", 0, 0)?;
    let value = serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .map_err(|error| format_error(format!("{}：{error}", name)))?;
    progress(observer, "decoding", 0, 0)?;
    Ok(value)
}

fn validate_manifest(manifest: &ExchangeManifest) -> Result<()> {
    if manifest.format != "research-topic-package"
        || manifest.schema_version != "1.0"
        || manifest.records_file != "records.json"
    {
        return Err(format_error("数据包格式、版本或记录文件名不受支持"));
    }
    if manifest.title.trim().is_empty()
        || chrono::DateTime::parse_from_rfc3339(&manifest.created_at).is_err()
    {
        return Err(format_error("数据包名称或创建时间无效"));
    }
    if manifest.source.kind.trim().is_empty()
        || manifest
            .target_hint
            .as_ref()
            .is_some_and(|hint| !hint.is_object())
    {
        return Err(format_error("数据包来源或挂载提示无效"));
    }
    let root_count = manifest.roots.len();
    match manifest.package_type {
        PackageType::Field | PackageType::Direction | PackageType::Topic if root_count != 1 => {
            return Err(format_error("该数据包类型必须提供一个根记录"));
        }
        PackageType::Update if root_count == 0 => {
            return Err(format_error("更新包必须提供目标记录"));
        }
        _ => {}
    }
    Ok(())
}

fn validate_records(
    manifest: &ExchangeManifest,
    records: &[ExchangeRecord],
    limits: &PackageLimits,
) -> Result<()> {
    validate_records_observed(manifest, records, limits, None)
}

fn validate_records_observed(
    manifest: &ExchangeManifest,
    records: &[ExchangeRecord],
    limits: &PackageLimits,
    observer: Option<&ImportObserver<'_>>,
) -> Result<()> {
    if records.len() > limits.records {
        return Err(Error::new("PACKAGE_LIMIT_EXCEEDED", "数据包记录数超出限额"));
    }
    let mut keys = HashSet::new();
    let mut entities = HashSet::new();
    let mut template_ids = HashSet::new();
    let mut template_versions = HashSet::new();
    let total = records.len();
    progress(observer, "validating_records", 0, total)?;
    for (processed, record) in records.iter().enumerate() {
        progress(observer, "validating_records", processed, total)?;
        let key = &record.record_key;
        if key.is_empty()
            || key.len() > 160
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            || !keys.insert(key.as_str())
        {
            return Err(format_error(format!("记录键无效或重复：{key}")));
        }
        if record.op != Operation::Create && record.id.is_none() {
            return Err(format_error(format!("记录 {key} 缺少持久对象 ID")));
        }
        if let Some(body) = &record.body {
            if !matches!(record.kind.as_str(), "section" | "resource" | "prompt")
                || record.fields.contains_key("body_file")
            {
                return Err(format_error(format!(
                    "记录 {key} 的内嵌正文类型或文件引用冲突"
                )));
            }
            check_decoded_size(key, body.len() as u64, BODY_BYTES.min(limits.single_bytes))?;
        }
        if record.kind == "template" {
            if record.op == Operation::Update {
                return Err(format_error("评分和内容模板版本不能原地更新"));
            }
            let version = record
                .fields
                .get("version")
                .and_then(Value::as_u64)
                .filter(|version| (1..=u32::MAX as u64).contains(version))
                .ok_or_else(|| format_error("模板版本无效"))?;
            if let Some(id) = record.id {
                if !template_versions.insert((id, version)) {
                    return Err(format_error("同一模板 ID 和版本重复"));
                }
                template_ids.insert(id);
            }
        } else {
            record.entity_kind()?;
            if let Some(id) = record.id {
                if !entities.insert(id) {
                    return Err(format_error("数据包包含重复的实体 ID"));
                }
            }
        }
        if record.op == Operation::Update {
            if record.expect_revision.is_none_or(|revision| revision < 1) {
                return Err(format_error(format!(
                    "记录 {key} 缺少有效的 expect_revision"
                )));
            }
            if (record.body.is_some() || record.fields.contains_key("body_file"))
                && matches!(record.expect_body_hash, BodyBaseline::Omitted)
            {
                return Err(format_error(format!("记录 {key} 缺少显式正文基线")));
            }
            if matches!(&record.expect_body_hash, BodyBaseline::Provided(Some(hash)) if !valid_hash(hash))
            {
                return Err(format_error(format!("记录 {key} 的正文基线无效")));
            }
        }
    }
    if !entities.is_disjoint(&template_ids) {
        return Err(format_error("模板和科研对象的 ID 冲突"));
    }
    if (manifest.package_type == PackageType::Update
        || records.iter().any(|record| record.op == Operation::Update))
        && manifest.source_workspace_id.is_none()
    {
        return Err(format_error("含更新的数据包需要声明来源工作区"));
    }
    for root in &manifest.roots {
        if let WireRef::Local { local } = root {
            if !keys.contains(local.as_str()) {
                return Err(format_error(format!("根记录 {local} 未包含在包内")));
            }
        }
    }
    progress(observer, "validating_records", total, total)?;
    Ok(())
}

fn validate_files(
    manifest: &ExchangeManifest,
    records: &[ExchangeRecord],
    files: &BTreeMap<String, PackageFile>,
    embedded: bool,
    observer: Option<&ImportObserver<'_>>,
) -> Result<()> {
    let mut declared = HashSet::new();
    let declared_count = manifest.files.as_ref().map_or(0, Vec::len);
    let total = declared_count.saturating_add(records.len());
    progress(observer, "validating_files", 0, total)?;
    if let Some(list) = &manifest.files {
        for (processed, file) in list.iter().enumerate() {
            progress(observer, "validating_files", processed, total)?;
            if matches!(file.path.as_str(), "manifest.json" | "package.json")
                || !declared.insert(file.path.as_str())
            {
                return Err(format_error("清单的文件引用重复或包含清单自身"));
            }
            let actual = files
                .get(&file.path)
                .ok_or_else(|| format_error(format!("未找到清单中声明的 {}", file.path)))?;
            if file
                .sha256
                .as_ref()
                .is_some_and(|hash| hash != &actual.hash)
                || file.size_bytes.is_some_and(|size| size != actual.size)
            {
                return Err(Error::new(
                    "PACKAGE_HASH_MISMATCH",
                    format!("{} 的散列或字节数与清单不同", file.path),
                ));
            }
            if manifest.source.kind == "export"
                && (file.sha256.is_none() || file.size_bytes.is_none())
            {
                return Err(format_error("正式快照的文件清单须包含散列和字节数"));
            }
        }
        if !embedded && !declared.contains("records.json") {
            return Err(format_error("文件清单未声明 records.json"));
        }
    }
    let expected_entries = declared.len() + usize::from(!embedded);
    if manifest.source.kind == "export" && expected_entries != files.len() {
        return Err(format_error("正式快照需在清单中列出所有实际文件"));
    }
    for (processed, record) in records.iter().enumerate() {
        progress(
            observer,
            "validating_files",
            declared_count + processed,
            total,
        )?;
        for key in ["body_file", "asset_file"] {
            let Some(name) = record.fields.get(key) else {
                continue;
            };
            let name = name.as_str().ok_or_else(|| {
                format_error(format!("{} 的 {key} 不是文件路径", record.record_key))
            })?;
            if key == "body_file" && !name.ends_with(".md") {
                return Err(format_error(format!("{name} 不是 Markdown 正文")));
            }
            let Some(file) = files
                .get(name)
                .filter(|_| manifest.files.is_none() || declared.contains(name))
            else {
                return Err(format_error(format!("数据包未携带文件 {name}")));
            };
            if key == "body_file" {
                check_decoded_size(name, file.size, BODY_BYTES)?;
            }
        }
    }
    progress(observer, "validating_files", total, total)?;
    Ok(())
}

pub(crate) fn check_decoded_size(name: &str, size: u64, limit: u64) -> Result<()> {
    if size > limit {
        return Err(
            Error::new("PACKAGE_LIMIT_EXCEEDED", format!("{name} 超出可解析大小"))
                .with_details(json!({"path": name, "size_bytes": size, "limit_bytes": limit})),
        );
    }
    Ok(())
}

pub(crate) fn count_limit(
    size: u64,
    count: u64,
    total: &mut u64,
    limits: &PackageLimits,
) -> Result<()> {
    *total = total
        .checked_add(size)
        .ok_or_else(|| Error::new("PACKAGE_LIMIT_EXCEEDED", "记录的解压体积溢出"))?;
    if size > limits.single_bytes || count > limits.entries || *total > limits.total_bytes {
        return Err(Error::new("PACKAGE_LIMIT_EXCEEDED", "数据包超出文件数量或大小限制")
            .with_details(json!({"entry_count": count, "size_bytes": size, "total_bytes": *total, "limits": limits})));
    }
    Ok(())
}

pub(crate) fn path_key(relative: &str) -> Result<String> {
    if !relative.split('/').all(valid_component) {
        return Err(Error::new(
            "UNSAFE_PATH",
            "数据包路径包含无效的文件名或目录片段",
        ));
    }
    Ok(relative
        .split('/')
        .map(crate::records::normalize)
        .collect::<Vec<_>>()
        .join("/"))
}

fn list_files(
    root: &Path,
    limits: &PackageLimits,
    observer: Option<&ImportObserver<'_>>,
) -> Result<(BTreeMap<String, PackageFile>, usize, u64)> {
    let mut files = BTreeMap::new();
    let mut paths = HashSet::new();
    let mut total = 0;
    let mut completed = 0;
    progress(observer, "checking_files", completed, 0)?;
    for entry in WalkDir::new(root).min_depth(1).follow_links(false) {
        progress(observer, "checking_files", completed, 0)?;
        let entry = entry.map_err(|error| Error::new("IO_ERROR", error.to_string()))?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(path)?;
        if is_reparse_point(&metadata) || !(metadata.is_dir() || metadata.is_file()) {
            return Err(Error::new("UNSAFE_PATH", "数据包包含链接或非普通文件"));
        }
        let relative = path
            .strip_prefix(root)
            .map_err(|_| Error::new("UNSAFE_PATH", "数据包文件位于选择范围之外"))?;
        let name = relative
            .to_str()
            .ok_or_else(|| Error::new("UNSAFE_PATH", "数据包路径不是有效 Unicode"))?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if !paths.insert(path_key(&name)?) {
            return Err(Error::new("UNSAFE_PATH", "数据包文件名规范化后发生冲突"));
        }
        let size = if metadata.is_file() {
            metadata.len()
        } else {
            0
        };
        count_limit(size, paths.len() as u64, &mut total, limits)?;
        if metadata.is_file() {
            let (hash, actual) = if observer.is_some() {
                observed_file_digest(path, observer, completed)?
            } else {
                file_digest(path)?
            };
            if size != actual {
                return Err(Error::new(
                    "PACKAGE_CHANGED",
                    "数据包文件在校验时大小发生变化",
                ));
            }
            files.insert(name, PackageFile { hash, size });
        }
        completed += 1;
    }
    progress(observer, "checking_files", completed, 0)?;
    Ok((files, paths.len(), total))
}

fn observed_file_digest(
    path: &Path,
    observer: Option<&ImportObserver<'_>>,
    completed: usize,
) -> Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    let mut input = File::open(path)?;
    let mut hash = Sha256::new();
    let mut size = 0u64;
    let mut buffer = vec![0; 128 * 1024];
    loop {
        progress(observer, "checking_files", completed, 0)?;
        let read = match input.read(&mut buffer) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        if read == 0 {
            break;
        }
        size += read as u64;
        hash.update(&buffer[..read]);
    }
    Ok((format!("{:x}", hash.finalize()), size))
}

pub(crate) fn checked_zip_observed(
    zip: &Path,
    limits: &PackageLimits,
    observer: Option<&ImportObserver<'_>>,
) -> Result<(ZipArchive<File>, u64)> {
    let mut archive = ZipArchive::new(File::open(zip)?)
        .map_err(|error| format_error(format!("不能读取 ZIP：{error}")))?;
    let mut names = HashSet::new();
    let mut total = 0;
    progress(observer, "zip_entries", 0, archive.len())?;
    for index in 0..archive.len() {
        progress(observer, "zip_entries", index, archive.len())?;
        let entry = archive
            .by_index(index)
            .map_err(|error| format_error(format!("ZIP 条目不能读取：{error}")))?;
        let name = std::str::from_utf8(entry.name_raw())
            .map_err(|_| Error::new("UNSAFE_PATH", "ZIP 路径不是 UTF-8"))?;
        let clean = if entry.is_dir() {
            name.strip_suffix('/').unwrap_or(name)
        } else {
            name
        };
        if !names.insert(path_key(clean)?)
            || (entry.is_dir() && entry.size() != 0)
            || entry
                .unix_mode()
                .is_some_and(|mode| !matches!(mode & 0o170000, 0 | 0o100000 | 0o040000))
        {
            return Err(Error::new("UNSAFE_PATH", "ZIP 包含重复路径或特殊文件类型"));
        }
        let size = entry.size();
        count_limit(size, (index + 1) as u64, &mut total, limits)?;
        if size > (10 << 20)
            && size
                > entry
                    .compressed_size()
                    .saturating_mul(limits.compression_ratio)
        {
            return Err(Error::new(
                "PACKAGE_LIMIT_EXCEEDED",
                "ZIP 压缩比超出本次允许范围",
            ));
        }
    }
    progress(observer, "zip_entries", archive.len(), archive.len())?;
    Ok((archive, total))
}

pub(crate) fn unpack_zip_observed(
    zip: &Path,
    root: &Path,
    limits: &PackageLimits,
    observer: Option<&ImportObserver<'_>>,
) -> Result<()> {
    let (mut archive, total) = checked_zip_observed(zip, limits, observer)?;
    available_space(root, total)?;
    let mut completed = 0u64;
    let mut buffer = vec![0; 128 * 1024];
    byte_progress(observer, "unpacking", completed, total)?;
    for index in 0..archive.len() {
        byte_progress(observer, "unpacking", completed, total)?;
        let entry = archive
            .by_index(index)
            .map_err(|error| format_error(format!("ZIP 条目不能读取：{error}")))?;
        let name = std::str::from_utf8(entry.name_raw())
            .map_err(|_| Error::new("UNSAFE_PATH", "ZIP 路径不是 UTF-8"))?;
        let clean = if entry.is_dir() {
            name.strip_suffix('/').unwrap_or(name)
        } else {
            name
        };
        let destination = path_below(root, clean)?;
        if entry.is_dir() {
            fs::create_dir_all(destination)?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)?;
        let size = entry.size();
        let mut reader = entry.take(size.saturating_add(1));
        let copied = if observer.is_none() {
            io::copy(&mut reader, &mut output)?
        } else {
            let mut copied = 0u64;
            loop {
                let read = match reader.read(&mut buffer) {
                    Ok(read) => read,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                        byte_progress(observer, "unpacking", completed + copied, total)?;
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                };
                if read == 0 {
                    break;
                }
                copied += read as u64;
                if copied > size {
                    return Err(format_error("ZIP 实际解压字节数与条目不符"));
                }
                output.write_all(&buffer[..read])?;
                byte_progress(observer, "unpacking", completed + copied, total)?;
            }
            copied
        };
        if copied != size {
            return Err(format_error("ZIP 实际解压字节数与条目不符"));
        }
        completed += copied;
    }
    byte_progress(observer, "unpacking", completed, total)?;
    Ok(())
}

pub(crate) fn available_space(root: &Path, bytes: u64) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let root: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
        let mut available = 0_u64;
        // The API writes available bytes to an initialized local value.
        let valid = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                root.as_ptr(),
                &mut available,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if valid == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if available < bytes {
            return Err(Error::new(
                "STORAGE_FULL",
                "数据包解压需要的空间大于当前可用容量",
            ));
        }
    }
    #[cfg(not(windows))]
    let _ = (root, bytes);
    Ok(())
}

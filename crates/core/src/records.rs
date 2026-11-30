use crate::journal::digest;
use crate::{Error, Result, Workspace};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{fmt, fs};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

pub type Fields = Map<String, Value>;
pub(crate) const REFERENCE_IDENTIFIERS_SQL: &str = include_str!("reference-identifiers.sql");
pub(crate) const ACTIVE_REFERENCE_FIELDS: &str =
    "SELECT id,fields FROM records WHERE kind='reference' AND deleted_at IS NULL
       AND (?1 IS NULL OR id>?1) AND (?2 IS NULL OR id<>?2) ORDER BY id";

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Category,
    Topic,
    Section,
    Reference,
    Resource,
    Attachment,
    AttachmentFolder,
    Relation,
    ReferenceEvidence,
    Evaluation,
    Prompt,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Category => "category",
            Self::Topic => "topic",
            Self::Section => "section",
            Self::Reference => "reference",
            Self::Resource => "resource",
            Self::Attachment => "attachment",
            Self::AttachmentFolder => "attachment_folder",
            Self::Relation => "relation",
            Self::ReferenceEvidence => "reference_evidence",
            Self::Evaluation => "evaluation",
            Self::Prompt => "prompt",
        }
    }

    pub(crate) fn body_path(self, id: Uuid, owner: Option<(Kind, Uuid)>) -> Result<String> {
        match self {
            Self::Section => {
                let (kind, owner) =
                    owner.ok_or_else(|| Error::new("INVALID_PARENT", "板块需要所有者"))?;
                let directory = match kind {
                    Self::Category => "categories",
                    Self::Topic => "topics",
                    Self::Reference => "references",
                    _ => {
                        return Err(Error::new(
                            "INVALID_PARENT",
                            "该对象类型不能容纳 Markdown 板块",
                        ));
                    }
                };
                Ok(format!("content/{directory}/{owner}/{id}.md"))
            }
            Self::Resource => Ok(format!("content/resources/{id}/description.md")),
            Self::Prompt => Ok(format!("prompts/{id}.md")),
            _ => Err(Error::new("INVALID_INPUT", "该对象类型没有 Markdown 正文")),
        }
    }

    pub(crate) fn scoped_field(self) -> Option<&'static str> {
        match self {
            Self::Category => Some("parent_id"),
            Self::Topic => Some("direction_id"),
            Self::Section | Self::Evaluation => Some("owner_id"),
            Self::AttachmentFolder => Some("parent_folder_id"),
            Self::Relation => Some("from_id"),
            Self::ReferenceEvidence => Some("relation_id"),
            _ => None,
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Record {
    pub id: Uuid,
    pub kind: Kind,
    pub scope_id: Option<Uuid>,
    pub fields: Fields,
    pub body_path: Option<String>,
    pub body_hash: Option<String>,
    pub revision: i64,
    pub created_at: String,
    pub updated_at: String,
    pub archived_at: Option<String>,
    pub deleted_at: Option<String>,
    pub delete_batch_id: Option<Uuid>,
    pub source: String,
}

impl Record {
    pub(crate) fn trashed_topic_body_path(&self) -> Option<String> {
        if self.kind != Kind::Section || self.fields.get("owner_type")?.as_str()? != "topic" {
            return None;
        }
        let owner = self.scope_id?;
        Some(format!("content/trash/topics/{owner}/{}.md", self.id))
    }

    pub fn title(&self) -> &str {
        for field in ["title", "display_name", "purpose", "relation_type"] {
            if let Some(value) = self.fields.get(field).and_then(Value::as_str) {
                return value;
            }
        }
        ""
    }

    pub(crate) fn role(&self) -> &str {
        if self.kind == Kind::Category {
            return self
                .fields
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("");
        }
        self.kind.name()
    }

    pub(crate) fn identifier(&self, field: &str) -> Result<Option<Uuid>> {
        field_id(&self.fields, field)
    }

    pub(crate) fn identity_key(&self) -> Result<Option<String>> {
        let identity = match self.kind {
            Kind::Category | Kind::Topic => Some(normalize(self.title())),
            Kind::Section => Some(required_string(&self.fields, "key")?.to_owned()),
            Kind::AttachmentFolder => Some(format!(
                "{}:{}",
                required_id(&self.fields, "owner_id")?,
                normalize(self.title()),
            )),
            Kind::Relation => {
                let relation = required_string(&self.fields, "relation_type")?;
                let target = required_id(&self.fields, "to_id")?;
                Some(format!("{relation}:{target}"))
            }
            _ => None,
        };
        Ok(identity)
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct RecordQuery {
    #[serde(default)]
    pub kind: Option<Kind>,
    #[serde(default)]
    pub scope_id: Option<Uuid>,
    #[serde(default)]
    pub root_only: bool,
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default)]
    pub include_deleted: bool,
    #[serde(default)]
    pub deleted_only: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trash_roots_only: bool,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct RecordPage {
    pub items: Vec<Record>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct Markdown {
    pub record: Record,
    pub body: Option<String>,
    pub actual_hash: Option<String>,
    pub state: &'static str,
}

const COLUMNS: &str = "id, kind, scope_id, fields, body_path, body_hash, revision, created_at, updated_at, archived_at, deleted_at, delete_batch_id, source";
pub(crate) const ACTIVE_TREE_FILTER: &str =
    "kind IN ('category','topic') AND deleted_at IS NULL AND (?1 OR archived_at IS NULL)";

pub(crate) fn active_tree_records(
    connection: &Connection,
    include_archived: bool,
) -> Result<Vec<Record>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {COLUMNS} FROM records WHERE {ACTIVE_TREE_FILTER}"
    ))?;
    Ok(statement
        .query_map([include_archived], read_record)?
        .collect::<std::result::Result<Vec<_>, _>>()?)
}

pub(crate) fn record_by_id(connection: &Connection, id: Uuid) -> Result<Option<Record>> {
    Ok(connection
        .query_row(
            &format!("SELECT {COLUMNS} FROM records WHERE id = ?1"),
            [id.to_string()],
            read_record,
        )
        .optional()?)
}

pub(crate) fn require_record(connection: &Connection, id: Uuid) -> Result<Record> {
    record_by_id(connection, id)?.ok_or_else(|| {
        Error::new("RECORD_NOT_FOUND", "未找到指定对象").with_details(json!({"id": id}))
    })
}

pub(crate) fn find_identity(
    connection: &Connection,
    kind: Kind,
    scope_id: Option<Uuid>,
    identity_key: &str,
) -> Result<Option<Record>> {
    Ok(connection
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM records
         WHERE kind = ?1 AND coalesce(scope_id, '') = ?2
             AND identity_key = ?3 AND deleted_at IS NULL"
            ),
            params![
                kind.name(),
                scope_id.map(|id| id.to_string()).unwrap_or_default(),
                identity_key
            ],
            read_record,
        )
        .optional()?)
}

pub(crate) fn record_page(connection: &Connection, query: RecordQuery) -> Result<RecordPage> {
    let limit = query.limit.unwrap_or(100).clamp(1, 1_000) as usize;
    let trash_roots = query.deleted_only && query.trash_roots_only;
    let (after_cursor, order) = if trash_roots {
        if let Some(cursor) = query.cursor {
            let present: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM records WHERE id=?1 AND deleted_at IS NOT NULL)",
                [cursor.to_string()],
                |row| row.get(0),
            )?;
            if !present {
                return Err(Error::new("PLAN_STALE", "回收站已变化，请重新读取列表"));
            }
        }
        (
            "(?6 IS NULL OR deleted_at < (SELECT deleted_at FROM records WHERE id=?6)
                OR (deleted_at = (SELECT deleted_at FROM records WHERE id=?6) AND id > ?6))",
            "deleted_at DESC, id",
        )
    } else {
        ("(?6 IS NULL OR id > ?6)", "id")
    };
    let mut statement = connection.prepare(&format!(
        "SELECT {COLUMNS} FROM records
         WHERE (?1 IS NULL OR kind = ?1)
             AND (?2 IS NULL OR scope_id = ?2)
             AND (NOT ?3 OR scope_id IS NULL)
             AND (?4 OR archived_at IS NULL)
             AND (?5 OR ?8 OR deleted_at IS NULL)
             AND (NOT ?8 OR deleted_at IS NOT NULL)
             AND (NOT ?9 OR NOT EXISTS (
                 SELECT 1 FROM records AS parent
                 WHERE parent.deleted_at IS NOT NULL
                     AND parent.delete_batch_id = records.delete_batch_id
                     AND parent.id IN (
                         records.scope_id,
                         CASE WHEN records.kind = 'attachment_folder'
                             THEN json_extract(records.fields, '$.owner_id')
                         END,
                         CASE WHEN records.kind = 'relation'
                             AND json_extract(records.fields, '$.relation_type') = 'attachment_link'
                             THEN json_extract(records.fields, '$.folder_id')
                         END
                     )
             ))
             AND {after_cursor}
         ORDER BY {order} LIMIT ?7"
    ))?;
    let rows = statement.query_map(
        params![
            query.kind.map(Kind::name),
            query.scope_id.map(|id| id.to_string()),
            query.root_only,
            query.include_archived,
            query.include_deleted,
            query.cursor.map(|id| id.to_string()),
            (limit + 1) as i64,
            query.deleted_only,
            trash_roots,
        ],
        read_record,
    )?;
    let mut items = rows.collect::<std::result::Result<Vec<_>, _>>()?;
    let next_cursor = if items.len() > limit {
        items.pop();
        items.last().map(|record| record.id)
    } else {
        None
    };
    Ok(RecordPage { items, next_cursor })
}

fn read_record(row: &Row<'_>) -> rusqlite::Result<Record> {
    Ok(Record {
        id: parse_uuid(row.get(0)?, 0)?,
        kind: parse_kind(row.get(1)?, 1)?,
        scope_id: row
            .get::<_, Option<String>>(2)?
            .map(|id| parse_uuid(id, 2))
            .transpose()?,
        fields: serde_json::from_str(&row.get::<_, String>(3)?)
            .map_err(|error| conversion_error(3, error))?,
        body_path: row.get(4)?,
        body_hash: row.get(5)?,
        revision: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
        archived_at: row.get(9)?,
        deleted_at: row.get(10)?,
        delete_batch_id: row
            .get::<_, Option<String>>(11)?
            .map(|id| parse_uuid(id, 11))
            .transpose()?,
        source: row.get(12)?,
    })
}

fn parse_uuid(value: String, column: usize) -> rusqlite::Result<Uuid> {
    Uuid::parse_str(&value).map_err(|error| conversion_error(column, error))
}

fn parse_kind(value: String, column: usize) -> rusqlite::Result<Kind> {
    serde_json::from_value(Value::String(value)).map_err(|error| conversion_error(column, error))
}

fn conversion_error(
    column: usize,
    source: impl std::error::Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(source))
}

pub(crate) fn persist_record(connection: &Connection, record: &Record) -> Result<()> {
    let identity_key = record.identity_key()?;
    if record.deleted_at.is_none() {
        if let Some(key) = &identity_key {
            if let Some(other) = find_identity(connection, record.kind, record.scope_id, key)? {
                if other.id != record.id {
                    return Err(
                        Error::new("DUPLICATE_RECORD", "此范围已存在名称或身份相同的对象")
                            .with_details(json!({"existing_id": other.id, "kind": other.kind})),
                    );
                }
            }
        }
    }
    connection.execute(
        "INSERT INTO records
            (id, kind, scope_id, fields, body_path, body_hash, revision, created_at, updated_at,
             archived_at, deleted_at, delete_batch_id, source, identity_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(id) DO UPDATE SET
             scope_id=excluded.scope_id, fields=excluded.fields, body_path=excluded.body_path,
             body_hash=excluded.body_hash, revision=excluded.revision, updated_at=excluded.updated_at,
             archived_at=excluded.archived_at, deleted_at=excluded.deleted_at,
             delete_batch_id=excluded.delete_batch_id, source=excluded.source, identity_key=excluded.identity_key",
        params![
            record.id.to_string(),
            record.kind.name(),
            record.scope_id.map(|id| id.to_string()),
            serde_json::to_string(&record.fields)?,
            record.body_path,
            record.body_hash,
            record.revision,
            record.created_at,
            record.updated_at,
            record.archived_at,
            record.deleted_at,
            record.delete_batch_id.map(|id| id.to_string()),
            record.source,
            identity_key,
        ],
    )?;
    index_reference_identifiers(connection, record)?;
    Ok(())
}

pub(crate) fn index_reference_identifiers(connection: &Connection, record: &Record) -> Result<()> {
    if record.kind == Kind::Reference && reference_identifier_index_available(connection)? {
        connection.execute(
            "DELETE FROM reference_identifiers WHERE record_id = ?1",
            [record.id.to_string()],
        )?;
        if record.deleted_at.is_none() {
            for identifier in reference_keys(&record.fields) {
                connection.execute("INSERT OR IGNORE INTO reference_identifiers (record_id, identifier) VALUES (?1, ?2)",
                    params![record.id.to_string(), identifier])?;
            }
        }
    }
    Ok(())
}

pub(crate) fn reference_identifier_index_available(db: &Connection) -> Result<bool> {
    Ok(db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='reference_identifiers')
         AND (SELECT count(*)=2 AND coalesce(sum(upper(type)='TEXT' AND \"notnull\"=1
               AND ((name='record_id' AND pk=1) OR (name='identifier' AND pk=2))),0)=2
              FROM pragma_table_info('reference_identifiers', 'main'))",
    )?.query_row([], |row| row.get(0))?)
}

fn canonical_doi(value: &str) -> Option<String> {
    let canonical = normalize(value);
    let canonical = canonical
        .strip_prefix("doi:")
        .map(str::trim)
        .unwrap_or(&canonical);
    let url = if canonical.starts_with("doi.org/") || canonical.starts_with("dx.doi.org/") {
        Some(format!("https://{canonical}"))
    } else if canonical.starts_with("http://") || canonical.starts_with("https://") {
        Some(canonical.to_owned())
    } else {
        None
    };
    if let Some(doi) = url.as_deref().and_then(doi_from_resolver_url) {
        return Some(doi);
    }
    let doi = [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi.org/",
        "dx.doi.org/",
    ]
    .iter()
    .find_map(|prefix| canonical.strip_prefix(prefix))
    .unwrap_or(canonical)
    .trim();
    (!doi.is_empty()).then(|| doi.to_owned())
}

pub(crate) fn reference_keys(fields: &Fields) -> Vec<String> {
    let mut identifiers = std::collections::BTreeSet::new();
    if let Some(doi) = fields
        .get("doi")
        .and_then(Value::as_str)
        .and_then(canonical_doi)
    {
        identifiers.insert(format!("doi:{doi}"));
    }
    if let Some(values) = fields.get("identifiers").and_then(Value::as_object) {
        for (kind, value) in values {
            if let Some(value) = value.as_str().filter(|value| !value.trim().is_empty()) {
                let kind = normalize(kind);
                if kind.is_empty() {
                    continue;
                }
                if kind == "doi" {
                    if let Some(doi) = canonical_doi(value) {
                        identifiers.insert(format!("doi:{doi}"));
                    }
                } else {
                    identifiers.insert(format!("{kind}:{}", normalize(value)));
                }
            }
        }
    }
    if let Some(doi) = fields
        .get("url")
        .and_then(Value::as_str)
        .and_then(doi_from_resolver_url)
    {
        identifiers.insert(format!("doi:{doi}"));
    }
    identifiers.into_iter().collect()
}

pub(crate) fn reference_lookup_keys(fields: &Fields) -> Vec<String> {
    let canonical = reference_keys(fields);
    let mut lookup: std::collections::BTreeSet<_> = canonical.iter().cloned().collect();
    for key in canonical {
        if let Some(doi) = key.strip_prefix("doi:") {
            // Older indexes stored the unstripped value from identifiers.doi.
            for prefix in [
                "doi:",
                "doi: ",
                "doi.org/",
                "dx.doi.org/",
                "https://doi.org/",
                "http://doi.org/",
                "https://dx.doi.org/",
                "http://dx.doi.org/",
            ] {
                lookup.insert(format!("doi:{prefix}{doi}"));
            }
        }
    }
    lookup.into_iter().collect()
}

pub(crate) const LEGACY_DOI_INDEX_CONDITION: &str = "(
    identifier GLOB 'doi:doi:*' OR identifier GLOB 'doi:doi.org/*'
    OR identifier GLOB 'doi:dx.doi.org/*' OR identifier GLOB 'doi:http://doi.org/*'
    OR identifier GLOB 'doi:https://doi.org/*' OR identifier GLOB 'doi:http://dx.doi.org/*'
    OR identifier GLOB 'doi:https://dx.doi.org/*'
    OR identifier GLOB 'doi:*%*' OR identifier GLOB 'doi:*#*')";

pub(crate) const DOI_RESOLVER_URL_CONDITION: &str = "(
    lower(json_extract(fields,'$.url')) GLOB 'http*://doi.org[/:]*'
    OR lower(json_extract(fields,'$.url')) GLOB 'http*://dx.doi.org[/:]*')";

pub(crate) fn canonical_web_url(value: &str) -> Option<String> {
    if value
        .chars()
        .any(|character| character.is_control() || character.is_whitespace() || character == '\\')
    {
        return None;
    }
    let (scheme, rest) = value.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || rest.is_empty()
        || rest.starts_with(['/', '?', '#'])
    {
        return None;
    }
    let parsed = url::Url::parse(value).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    Some(parsed.into())
}

pub(crate) fn reference_url(fields: &Fields) -> Option<String> {
    fields
        .get("url")
        .and_then(Value::as_str)
        .and_then(canonical_web_url)
}

fn doi_from_resolver_url(value: &str) -> Option<String> {
    let normalized_url = canonical_web_url(value)?;
    let url = url::Url::parse(&normalized_url).ok()?;
    if !matches!(url.host_str(), Some("doi.org" | "dx.doi.org"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
    {
        return None;
    }
    let path = url.path().strip_prefix('/')?;
    let decoded = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    let (prefix, suffix) = decoded.split_once('/')?;
    let registrant = prefix.strip_prefix("10.")?;
    if registrant.len() < 4
        || !registrant.bytes().all(|byte| byte.is_ascii_digit())
        || suffix.is_empty()
        || decoded
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    Some(normalize(&decoded))
}

pub(crate) fn doi_registrant(doi: &str) -> Option<&str> {
    let (prefix, _) = doi.split_once('/')?;
    let registrant = prefix.strip_prefix("10.")?;
    (registrant.len() >= 4 && registrant.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(prefix)
}

pub(crate) fn matching_reference(
    connection: &Connection,
    fields: &Fields,
) -> Result<Option<Record>> {
    let wanted: std::collections::BTreeSet<_> = reference_keys(fields).into_iter().collect();
    if wanted.is_empty() {
        return Ok(None);
    }
    let candidates = if reference_identifier_index_available(connection)? {
        indexed_reference_candidates(connection, fields, &wanted)?
    } else {
        let mut statement = connection.prepare_cached(ACTIVE_REFERENCE_FIELDS)?;
        let mut rows = statement.query([rusqlite::types::Null, rusqlite::types::Null])?;
        let mut candidates = std::collections::HashSet::new();
        while let Some(row) = rows.next()? {
            let raw: String = row.get(1)?;
            let fields: Fields = serde_json::from_str(&raw)?;
            if reference_keys(&fields)
                .iter()
                .any(|key| wanted.contains(key))
            {
                candidates.insert(row.get(0)?);
            }
        }
        candidates
    };
    let mut matched = None;
    for id in candidates {
        let id = Uuid::parse_str(&id)
            .map_err(|_| Error::new("WORKSPACE_CORRUPT", "文献索引 ID 无效"))?;
        let record = require_record(connection, id)?;
        if record.kind != Kind::Reference
            || record.deleted_at.is_some()
            || !reference_keys(&record.fields)
                .iter()
                .any(|key| wanted.contains(key))
        {
            continue;
        }
        if matched.is_some() {
            return Err(Error::new(
                "REFERENCE_CONFLICT",
                "文献标识匹配了多个本地记录",
            ));
        }
        matched = Some(record);
    }
    Ok(matched)
}

fn indexed_reference_candidates(
    connection: &Connection,
    fields: &Fields,
    wanted: &std::collections::BTreeSet<String>,
) -> Result<std::collections::HashSet<String>> {
    let mut candidates = std::collections::HashSet::new();
    let mut statement = connection
        .prepare_cached("SELECT record_id FROM reference_identifiers WHERE identifier = ?1")?;
    for identifier in reference_lookup_keys(fields) {
        let rows = statement.query_map([identifier], |row| row.get::<_, String>(0))?;
        for id in rows {
            candidates.insert(id?);
        }
    }
    // Legacy identifiers.doi values could include a prefix and arbitrary spaces.
    // Restrict the compatibility lookup to those old DOI key prefixes.
    let mut legacy = connection.prepare_cached(&format!(
        "SELECT record_id FROM reference_identifiers WHERE {LEGACY_DOI_INDEX_CONDITION}
           AND (instr(identifier, ?1)>0 OR instr(identifier,'%')>0 OR instr(identifier,'#')>0)"
    ))?;
    for doi in wanted.iter().filter_map(|key| key.strip_prefix("doi:")) {
        for row in legacy.query_map([doi], |row| row.get::<_, String>(0))? {
            candidates.insert(row?);
        }
    }
    let registrants: Vec<_> = wanted
        .iter()
        .filter_map(|key| key.strip_prefix("doi:"))
        .filter_map(doi_registrant)
        .collect();
    if !registrants.is_empty() {
        let mut urls = connection.prepare_cached(&format!(
            "SELECT id FROM records WHERE kind='reference' AND deleted_at IS NULL
               AND {DOI_RESOLVER_URL_CONDITION} AND (instr(json_extract(fields,'$.url'),'%')>0
                 OR EXISTS (SELECT 1 FROM json_each(?1)
                     WHERE instr(lower(json_extract(fields,'$.url')),value)>0))"
        ))?;
        for row in urls.query_map([serde_json::to_string(&registrants)?], |row| {
            row.get::<_, String>(0)
        })? {
            candidates.insert(row?);
        }
    }
    Ok(candidates)
}

pub(crate) fn active_children(
    connection: &Connection,
    kind: Kind,
    scope: Uuid,
) -> Result<Vec<Record>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {COLUMNS} FROM records WHERE kind = ?1 AND scope_id = ?2 AND deleted_at IS NULL ORDER BY id"
    ))?;
    Ok(statement
        .query_map(params![kind.name(), scope.to_string()], read_record)?
        .collect::<std::result::Result<Vec<_>, _>>()?)
}

pub(crate) fn normalize(value: &str) -> String {
    value.trim().nfkc().flat_map(char::to_lowercase).collect()
}

pub(crate) fn required_string<'a>(fields: &'a Fields, key: &str) -> Result<&'a str> {
    fields
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid_field(key, "需要非空文本"))
}

pub(crate) fn field_id(fields: &Fields, key: &str) -> Result<Option<Uuid>> {
    let value = match fields.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(value) => value,
    };
    value
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .map(Some)
        .ok_or_else(|| invalid_field(key, "需要 UUID"))
}

pub(crate) fn required_id(fields: &Fields, key: &str) -> Result<Uuid> {
    field_id(fields, key)?.ok_or_else(|| invalid_field(key, "需要 UUID"))
}

pub(crate) fn invalid_field(key: &str, message: &str) -> Error {
    Error::new("INVALID_FIELD", format!("{key}：{message}")).with_details(json!({"field": key}))
}

pub(crate) fn describe_markdown(workspace: &Workspace, record: Record) -> Result<Markdown> {
    let Some(path) = &record.body_path else {
        return Ok(Markdown {
            record,
            body: None,
            actual_hash: None,
            state: "unregistered",
        });
    };
    let bytes = match fs::read(workspace.resolve(path)?) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Markdown {
                record,
                body: None,
                actual_hash: None,
                state: "missing",
            });
        }
        Err(error) => return Err(error.into()),
    };
    let actual_hash = Some(digest(&bytes));
    let (body, state) = match String::from_utf8(bytes) {
        Ok(body) => {
            let state = if record.body_hash == actual_hash {
                "available"
            } else {
                "external_edit"
            };
            (
                Some(body.strip_prefix('\u{feff}').unwrap_or(&body).to_owned()),
                state,
            )
        }
        Err(_) => (None, "invalid_utf8"),
    };
    Ok(Markdown {
        record,
        body,
        actual_hash,
        state,
    })
}

impl Workspace {
    pub fn record(&self, id: Uuid) -> Result<Record> {
        self.read(|connection, _| require_record(connection, id))
    }

    pub fn list_records(&self, query: RecordQuery) -> Result<RecordPage> {
        self.read(|connection, _| record_page(connection, query))
    }

    pub fn markdown(&self, id: Uuid) -> Result<Markdown> {
        self.read(|connection, _| describe_markdown(self, require_record(connection, id)?))
    }
}

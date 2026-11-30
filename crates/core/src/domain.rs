use crate::records::{field_id, invalid_field, record_by_id, required_id, required_string};
use crate::{Error, Fields, Kind, Record, Result};
use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

const RESEARCH_FIELDS: &[&str] = &[
    "title",
    "title_en",
    "aliases",
    "summary",
    "keywords",
    "search_terms",
    "tags",
    "research_status",
    "attention",
    "research_as_of",
    "sort_order",
];
const TEMPLATE_FIELDS: &[&str] = &["content_template_id", "content_template_version"];

fn fields_for(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Category => &["parent_id", "role", "current_evaluation_id"],
        Kind::Topic => &["direction_id", "decision_status", "current_evaluation_id"],
        Kind::Section => &[
            "owner_id",
            "owner_type",
            "key",
            "title",
            "sort_order",
            "content_status",
            "personal",
            "research_as_of",
            "verification_status",
        ],
        Kind::Reference => &[
            "title",
            "type",
            "authors",
            "year",
            "venue",
            "publisher",
            "doi",
            "identifiers",
            "url",
            "abstract",
            "keywords",
            "tags",
            "reading_status",
            "verification_status",
        ],
        Kind::Resource => &[
            "title",
            "type",
            "url",
            "version",
            "release_date",
            "organization",
            "license",
            "summary",
            "keywords",
            "tags",
            "verification_status",
        ],
        Kind::Attachment => &[
            "display_name",
            "original_name",
            "sha256",
            "size_bytes",
            "extension",
            "mime_type",
            "description",
            "tags",
        ],
        Kind::AttachmentFolder => &[
            "title",
            "owner_id",
            "owner_type",
            "parent_folder_id",
            "sort_order",
        ],
        Kind::Relation => &[
            "relation_type",
            "from_id",
            "from_type",
            "to_id",
            "to_type",
            "folder_id",
            "note",
            "display_name_override",
            "purpose",
            "sort_order",
        ],
        Kind::ReferenceEvidence => &["relation_id", "purpose", "locator", "note", "sort_order"],
        Kind::Evaluation => &[
            "owner_id",
            "owner_type",
            "owner_role_at_evaluation",
            "template_id",
            "template_version",
            "template_snapshot",
            "scores",
            "conclusion",
            "evaluator",
            "research_as_of",
            "evaluated_at",
            "supersedes_id",
            "verification_status",
        ],
        Kind::Prompt => &[
            "title",
            "applicable_to",
            "variables",
            "output_mode",
            "group",
            "description",
            "tags",
            "include_defaults",
        ],
    }
}

pub(crate) fn is_content_owner(kind: Kind) -> bool {
    matches!(kind, Kind::Category | Kind::Topic | Kind::Reference)
}

pub(crate) fn validate_fields(kind: Kind, fields: &Fields) -> Result<()> {
    for (name, value) in fields {
        let name = name.as_str();
        let allowed = fields_for(kind).contains(&name)
            || (matches!(kind, Kind::Category | Kind::Topic) && RESEARCH_FIELDS.contains(&name))
            || (is_content_owner(kind) && TEMPLATE_FIELDS.contains(&name))
            || matches!(name, "source_note" | "extensions");
        if !allowed {
            return Err(invalid_field(name, "该对象类型不支持这个字段"));
        }
        let valid = match name {
            "aliases" | "keywords" | "search_terms" | "tags" | "authors" | "applicable_to" => value
                .as_array()
                .is_some_and(|items| items.iter().all(Value::is_string)),
            "personal" => value.is_boolean(),
            "sort_order" => value.as_i64().is_some(),
            "size_bytes" => value.as_u64().is_some_and(|size| size <= i64::MAX as u64),
            "year" => {
                value.is_null()
                    || value
                        .as_i64()
                        .is_some_and(|year| (1..=9999).contains(&year))
            }
            "content_template_version" | "template_version" => {
                value.is_null()
                    || value
                        .as_u64()
                        .is_some_and(|v| (1..=u32::MAX as u64).contains(&v))
            }
            "locator" => {
                value.is_null()
                    || value
                        .as_object()
                        .is_some_and(|parts| parts.values().all(Value::is_string))
            }
            "extensions" | "template_snapshot" => value.is_object(),
            "scores" | "variables" => value.is_array(),
            "identifiers" => value.is_object() || value.is_array(),
            "include_defaults" => value.is_boolean() || value.is_object() || value.is_array(),
            "research_as_of" | "release_date" => {
                value.is_null() || value.as_str().is_some_and(valid_date)
            }
            "evaluated_at" => {
                value.is_null()
                    || value
                        .as_str()
                        .is_some_and(|date| chrono::DateTime::parse_from_rfc3339(date).is_ok())
            }
            "role" => one_of(value, &["branch", "direction"]),
            "research_status" => one_of(
                value,
                &["unresearched", "researching", "researched", "needs_update"],
            ),
            "decision_status" => {
                one_of(value, &["candidate", "watching", "prioritized", "rejected"])
            }
            "attention" => value.is_null() || one_of(value, &["low", "normal", "high"]),
            "reading_status" => one_of(value, &["unread", "reading", "read"]),
            "content_status" => one_of(value, &["empty", "draft", "organized", "needs_update"]),
            "verification_status" => {
                one_of(value, &["unverified", "partially_verified", "verified"])
            }
            "type" if kind == Kind::Reference => one_of(
                value,
                &[
                    "article",
                    "conference",
                    "book",
                    "preprint",
                    "standard",
                    "thesis",
                    "report",
                    "other",
                ],
            ),
            "type" if kind == Kind::Resource => one_of(
                value,
                &[
                    "dataset",
                    "software",
                    "repository",
                    "course",
                    "website",
                    "benchmark",
                    "lab",
                    "other",
                ],
            ),
            "url" => value.is_null() || value.as_str().is_some_and(valid_web_url),
            "display_name_override" | "purpose" => {
                value.is_null() || value.as_str().is_some_and(|text| !text.trim().is_empty())
            }
            "sha256" => value.as_str().is_some_and(valid_hash),
            name if name.ends_with("_id") => {
                value.is_null()
                    || value
                        .as_str()
                        .is_some_and(|value| Uuid::parse_str(value).is_ok())
            }
            "title" | "display_name" | "key" => {
                value.as_str().is_some_and(|title| !title.trim().is_empty())
            }
            _ => value.is_null() || value.is_string(),
        };
        if !valid {
            return Err(invalid_field(name, "字段类型或取值不符合规范"));
        }
    }
    Ok(())
}

pub(crate) fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn valid_date(value: &str) -> bool {
    value.len() == 10 && NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
}

fn valid_web_url(value: &str) -> bool {
    crate::records::canonical_web_url(value).is_some()
}

fn one_of(value: &Value, allowed: &[&str]) -> bool {
    value.as_str().is_some_and(|text| allowed.contains(&text))
}

pub(crate) fn supply_defaults(kind: Kind, fields: &mut Fields) {
    match kind {
        Kind::Category | Kind::Topic => {
            for key in ["aliases", "keywords", "tags", "search_terms"] {
                fields.entry(key).or_insert_with(|| json!([]));
            }
            fields
                .entry("research_status")
                .or_insert_with(|| json!("unresearched"));
            if kind == Kind::Topic {
                fields
                    .entry("decision_status")
                    .or_insert_with(|| json!("candidate"));
            }
        }
        Kind::Section => {
            fields
                .entry("content_status")
                .or_insert_with(|| json!("empty"));
            let personal = fields
                .get("key")
                .is_some_and(|value| value == "personal_notes");
            fields.entry("personal").or_insert_with(|| json!(personal));
            fields
                .entry("verification_status")
                .or_insert_with(|| json!("unverified"));
        }
        Kind::Reference => {
            fields.entry("authors").or_insert_with(|| json!([]));
            fields
                .entry("reading_status")
                .or_insert_with(|| json!("unread"));
            fields
                .entry("verification_status")
                .or_insert_with(|| json!("unverified"));
        }
        Kind::Resource | Kind::Evaluation => {
            fields
                .entry("verification_status")
                .or_insert_with(|| json!("unverified"));
        }
        _ => {}
    }
}

pub(crate) fn ensure_structure(connection: &Connection, record: &mut Record) -> Result<()> {
    validate_structure(connection, record, false)
}

pub(crate) fn ensure_restored_structure(
    connection: &Connection,
    record: &mut Record,
) -> Result<()> {
    validate_structure(connection, record, true)
}

fn validate_structure(connection: &Connection, record: &mut Record, restoring: bool) -> Result<()> {
    let fields = &mut record.fields;
    if let Some(title) = fields.get_mut("title") {
        if let Some(value) = title.as_str() {
            *title = json!(value.trim());
        }
    }
    match record.kind {
        Kind::Category => {
            required_string(fields, "title")?;
            required_string(fields, "role")?;
            if let Some(parent_id) = field_id(fields, "parent_id")? {
                let parent = active_kind(connection, parent_id, Kind::Category)?;
                if parent.role() != "branch" {
                    return Err(invalid_parent("分类或方向只能挂在普通分类下"));
                }
                ensure_no_cycle(connection, record.id, parent)?;
            }
        }
        Kind::Topic => {
            required_string(fields, "title")?;
            let direction = active_kind(
                connection,
                required_id(fields, "direction_id")?,
                Kind::Category,
            )?;
            if direction.role() != "direction" {
                return Err(invalid_parent("具体选题只能挂在选题方向下"));
            }
        }
        Kind::Section => {
            require_endpoint(connection, fields, "owner_id", "owner_type", |kind| {
                is_content_owner(kind)
            })?;
            let key = required_string(fields, "key")?;
            if key.len() > 100
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            {
                return Err(invalid_field("key", "语义键须由字母、数字和下划线组成"));
            }
            required_string(fields, "title")?;
        }
        Kind::Reference | Kind::Resource => {
            required_string(fields, "title")?;
            required_string(fields, "type")?;
        }
        Kind::Prompt => {
            required_string(fields, "title")?;
            required_string(fields, "output_mode")?;
            if !fields.contains_key("applicable_to") || !fields.contains_key("variables") {
                return Err(invalid_field("variables", "需要适用范围及变量定义"));
            }
        }
        Kind::Attachment => {
            required_string(fields, "display_name")?;
            required_string(fields, "sha256")?;
            if !fields.contains_key("size_bytes") {
                return Err(invalid_field("size_bytes", "需要文件字节数"));
            }
        }
        Kind::AttachmentFolder => {
            required_string(fields, "title")?;
            let owner = require_endpoint(
                connection,
                fields,
                "owner_id",
                "owner_type",
                supports_attachments,
            )?;
            if let Some(folder_id) = field_id(fields, "parent_folder_id")? {
                let folder = active_kind(connection, folder_id, Kind::AttachmentFolder)?;
                if folder.identifier("owner_id")? != Some(owner.id) {
                    return Err(invalid_parent("父文件夹必须属于同一对象"));
                }
                ensure_no_cycle(connection, record.id, folder)?;
            }
        }
        Kind::Relation => ensure_relation(connection, fields, restoring)?,
        Kind::ReferenceEvidence => {
            required_string(fields, "purpose")?;
            let link = active_kind(
                connection,
                required_id(fields, "relation_id")?,
                Kind::Relation,
            )?;
            if link.fields.get("relation_type") != Some(&json!("reference_link")) {
                return Err(invalid_parent("证据必须挂在文献关联下"));
            }
        }
        Kind::Evaluation => {
            let owner = require_endpoint(
                connection,
                fields,
                "owner_id",
                "owner_type",
                is_research_object,
            )?;
            if owner.role() == "branch"
                && fields.get("owner_role_at_evaluation") != Some(&json!("direction"))
            {
                return Err(invalid_parent("普通分类只能保留此前作为方向时的历史评分"));
            }
            let role = fields
                .entry("owner_role_at_evaluation")
                .or_insert_with(|| json!(owner.role()));
            if role != owner.role() && !(owner.role() == "branch" && role == "direction") {
                return Err(invalid_field(
                    "owner_role_at_evaluation",
                    "历史评估角色不一致",
                ));
            }
            if !fields.contains_key("scores") || !fields.contains_key("template_snapshot") {
                return Err(invalid_field("scores", "需要评分及评分模板快照"));
            }
            crate::evaluation::validate_evaluation(connection, fields)?;
        }
    }
    record.scope_id = record
        .kind
        .scoped_field()
        .map(|name| field_id(fields, name))
        .transpose()?
        .flatten();
    Ok(())
}

fn active_kind(connection: &Connection, id: Uuid, kind: Kind) -> Result<Record> {
    let record = record_by_id(connection, id)?.ok_or_else(|| invalid_parent("目标对象不存在"))?;
    if record.kind != kind || record.deleted_at.is_some() {
        return Err(invalid_parent("目标对象类型不符或已删除"));
    }
    Ok(record)
}

fn require_endpoint(
    connection: &Connection,
    fields: &Fields,
    id_field: &str,
    type_field: &str,
    supported: impl Fn(Kind) -> bool,
) -> Result<Record> {
    let id = required_id(fields, id_field)?;
    let kind: Kind = serde_json::from_value(json!(required_string(fields, type_field)?))
        .map_err(|_| invalid_field(type_field, "对象类型无效"))?;
    if !supported(kind) {
        return Err(invalid_parent("目标对象类型不适用于这个操作"));
    }
    active_kind(connection, id, kind)
}

fn invalid_parent(message: &str) -> Error {
    Error::new("INVALID_PARENT", message)
}

fn ensure_no_cycle(connection: &Connection, id: Uuid, mut parent: Record) -> Result<()> {
    let mut seen = HashSet::new();
    loop {
        if parent.id == id || !seen.insert(parent.id) {
            return Err(Error::new("TREE_CYCLE", "不能将对象移动到自身或其后代"));
        }
        let Some(ancestor) = parent.scope_id else {
            return Ok(());
        };
        parent = active_kind(connection, ancestor, parent.kind)?;
    }
}

fn is_research_object(kind: Kind) -> bool {
    matches!(kind, Kind::Category | Kind::Topic)
}

pub(crate) fn supports_attachments(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Category | Kind::Topic | Kind::Section | Kind::Reference | Kind::Resource
    )
}

fn ensure_relation(connection: &Connection, fields: &mut Fields, restoring: bool) -> Result<()> {
    let relation = required_string(fields, "relation_type")?.to_owned();
    let from = require_endpoint(
        connection,
        fields,
        "from_id",
        "from_type",
        supports_attachments,
    )?;
    // A recovered link can remain hidden until its independently deleted target is restored.
    let target_id = required_id(fields, "to_id")?;
    let target_kind: Kind = serde_json::from_value(json!(required_string(fields, "to_type")?))
        .map_err(|_| invalid_field("to_type", "对象类型无效"))?;
    if !supports_attachments(target_kind) && target_kind != Kind::Attachment {
        return Err(invalid_parent("目标对象类型不适用于这个操作"));
    }
    let to =
        record_by_id(connection, target_id)?.ok_or_else(|| invalid_parent("目标对象不存在"))?;
    if to.kind != target_kind || (!restoring && to.deleted_at.is_some()) {
        return Err(invalid_parent("目标对象类型不符或已删除"));
    }
    let valid = match relation.as_str() {
        "reference_link" => {
            to.kind == Kind::Reference
                && matches!(from.kind, Kind::Category | Kind::Topic | Kind::Section)
        }
        "resource_link" => {
            to.kind == Kind::Resource
                && matches!(from.kind, Kind::Category | Kind::Topic | Kind::Section)
        }
        "attachment_link" => to.kind == Kind::Attachment,
        "secondary_direction" => {
            from.kind == Kind::Topic && to.role() == "direction" && from.scope_id != Some(to.id)
        }
        "secondary_category" => from.kind == Kind::Topic && to.role() == "branch",
        "related_to" | "depends_on" => is_research_object(from.kind) && is_research_object(to.kind),
        _ => false,
    };
    if !valid || from.id == to.id {
        return Err(Error::new("INVALID_RELATION", "关联类型与两端对象不匹配"));
    }
    if relation == "related_to" && from.id > to.id {
        fields.insert("from_id".into(), json!(to.id));
        fields.insert("from_type".into(), json!(to.kind));
        fields.insert("to_id".into(), json!(from.id));
        fields.insert("to_type".into(), json!(from.kind));
    }
    if relation == "attachment_link" {
        if let Some(folder_id) = field_id(fields, "folder_id")? {
            attachment_link_folder(connection, from.id, folder_id)?;
        }
        for key in ["display_name_override", "purpose"] {
            fields.entry(key).or_insert(Value::Null);
        }
    } else if ["folder_id", "display_name_override", "purpose"]
        .iter()
        .any(|key| fields.contains_key(*key))
    {
        return Err(Error::new(
            "INVALID_RELATION",
            "此关联类型不支持附件显示名、用途或文件夹",
        ));
    }
    Ok(())
}

pub(crate) fn attachment_link_folder(
    connection: &Connection,
    owner: Uuid,
    folder_id: Uuid,
) -> Result<Record> {
    let folder = active_kind(connection, folder_id, Kind::AttachmentFolder)?;
    if folder.identifier("owner_id")? != Some(owner) {
        return Err(invalid_parent("附件文件夹不属于当前对象"));
    }
    Ok(folder)
}
